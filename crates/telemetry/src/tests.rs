use super::*;
use Scenario::*;

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-7, "expected {b}, got {a}");
}

#[test]
fn profiles_have_nonoverlapping_addresses() {
    let mut codes = std::collections::HashSet::new();
    for (index, c) in CHANNELS.iter().copied().enumerate() {
        assert!(codes.insert(c.code()));
        assert_eq!(c.index(), index);
        assert!(
            c.code()
                .starts_with(if c.source() == A { 'A' } else { 'B' })
        );
        assert!(!c.name().is_empty() && !c.unit().is_empty());
    }
    assert_eq!(Section(3).code(), "A·D5");
    assert_eq!(AirTemp.code(), "B·D5");
    assert_eq!(Chlorine.code(), "B·D9");
}

#[test]
fn all_reservoir_reference_levels_and_2017_midpoints_match() {
    let rows = include_str!("../reference/volume.csv").lines().skip(1);
    let mut previous = None;
    let mut count = 0;
    for row in rows {
        let mut fields = row.split(',').map(|s| s.parse::<f64>().unwrap());
        let level = fields.next().unwrap();
        let expected = std::array::from_fn(|_| fields.next().unwrap());
        assert_eq!(level, (11_700 + count) as f64 / 10.);
        assert_eq!(reservoir_estimates(level), expected, "{level} m");
        if let Some(left) = previous {
            let mid = ((11_700 + count) as f64 - 0.5) / 10.;
            assert_eq!(reservoir_estimates(mid)[2], (left + expected[2]) / 2.);
        }
        previous = Some(expected[2]);
        count += 1;
    }
    assert_eq!(count, 431);
}

#[test]
fn legacy_segment_changes_strictly_above_a_node() {
    let node = 1210.0_f64;
    assert_eq!(reservoir_estimates(node)[..2], [9_004_397., 7_459_188.]);
    assert_eq!(
        reservoir_estimates(node.next_up())[..2],
        [9_279_188., 7_461_295.]
    );
}

#[test]
fn legacy_volumes_between_nodes_use_formulas_on_the_unrounded_level() {
    // Independent reference results in every legacy segment,
    // plus the simulator, the screenshot's rounded level and demo archive.
    for (level, a, b, doc) in [
        (1170.05, 169_907., 129_152., 161_500.),
        (1175.05, 604_153., 367_708., 380_000.),
        (1180.05, 1_092_046., 731_127., 704_500.),
        (1185.05, 1_810_122., 1_272_013., 1_186_500.),
        (1190.05, 2_698_513., 1_986_856., 1_848_000.),
        (1195.05, 3_853_171., 2_921_909., 2_693_000.),
        (1200.05, 5_348_623., 4_137_459., 3_774_000.),
        (1205.05, 7_173_811., 5_658_009., 5_307_000.),
        (1210.05, 9_298_922., 7_481_010., 7_110_000.),
        (1211.86, 10_035_146., 8_215_429., 7_842_600.),
        (1211.95, 10_072_880., 8_253_016., 7_879_500.),
        (1211.9665, 10_079_809., 8_259_918., 7_886_265.),
        (1211.97, 10_081_280., 8_261_382., 7_887_700.),
        (1212.12, 10_093_890., 8_273_941., 7_954_800.),
        (1212.95, 10_093_890., 8_273_941., 8_497_500.),
    ] {
        let [va, vb, interpolated] = reservoir_estimates(level);
        assert_eq!([va, vb], [a, b], "{level} m");
        assert!((interpolated - doc).abs() < 1e-6, "{level} m");
    }
}

#[test]
fn startup_and_one_filter_cycle() {
    let mut sim = Simulator::default();
    let first = sim.sample(0, Normal);
    assert_eq!(first.seconds, 54317);
    assert_eq!(first.volumes[1], 8_259_918.);
    assert_eq!(first.filters[7], Filter::Washing);
    assert_eq!(first.wash_seconds, 30);
    assert_eq!(first.value(Flow(A, 1)), 1588.);
    assert_eq!(first.value(Flow(B, 1)), 1080.);
    assert_eq!(first.value(Flow(A, 4)), 0.);
    assert_eq!(first.value(Flow(B, 4)), 0.);
    let next = sim.sample(1, Normal);
    near(
        next.wash_volume - first.wash_volume,
        first.value(Flow(A, 3)) / 3600.,
    );
    let done = sim.sample(60, Normal);
    assert_eq!(done.wash_volume, 0.);
    assert_eq!(done.filters[7], Filter::Standby);
    assert_eq!(done.value(Flow(A, 3)), 0.);
    assert_eq!(done.value(Flow(B, 3)), 0.);
    assert_eq!(sim.sample(90, Normal).filters, [Filter::Filtering; 12]);
    for t in 0..12 {
        let began = sim.sample(270 + t * 300, Normal);
        assert_eq!(began.filters[(8 + t as usize) % 12], Filter::Washing);
        assert_eq!(began.wash_seconds, 0);
        assert_eq!(began.wash_volume, 0.);
    }
}

#[test]
fn changing_scenario_while_paused_does_not_duplicate_totals() {
    let mut sim = Simulator::default();
    let initial = sim.sample(124, Normal);
    for (scenario, online) in [
        (LossA, [false, true]),
        (LossB, [true, false]),
        (Normal, [true, true]),
    ] {
        let frame = sim.sample(124, scenario);
        assert_eq!([frame.online(A), frame.online(B)], online);
        assert_eq!(frame.readings, initial.readings);
        assert_eq!(frame.totals, initial.totals);
    }
    let spike = sim.sample(124, Turbidity);
    assert!(spike.value(TurbidityIn) > initial.value(TurbidityIn) * 10.);
    assert!(spike.value(TurbidityOut) > initial.value(TurbidityOut) * 10.);
    let forced = sim.sample(124, Wash);
    assert_eq!(forced.filters[8], Filter::Washing);
    assert_eq!(forced.totals, initial.totals);
    assert_eq!(sim.sample(214, Wash).filters[9], Filter::Washing);
    assert_eq!(sim.sample(215, Normal).wash_seconds, 1);
    assert_eq!(sim.sample(304, Normal).filters[9], Filter::Standby);
}

#[test]
fn volume_increments_match_each_meter_at_irregular_intervals() {
    let mut regular = Simulator::default();
    let mut jumping = Simulator::default();
    let mut reference = regular.sample(0, Normal);
    let mut elapsed = 0;
    let mut previous = Normal;
    for (end, scenario) in [
        (147, Wash),
        (512, LossA),
        (922, LossB),
        (997, Normal),
        (1822, Normal),
    ] {
        let mut totals = reference.totals;
        while elapsed < end {
            for s in [A, B] {
                for n in 1..=4 {
                    let increment = reference.value(Flow(s, n)) / HOUR as f64;
                    for col in &mut totals[meter_index(s, n)] {
                        *col += increment;
                    }
                }
            }
            elapsed += 1;
            reference = regular.sample(elapsed, if elapsed == end { scenario } else { previous });
        }
        previous = scenario;
        let skipped = jumping.sample(end, scenario);
        assert_eq!(reference.filters, skipped.filters);
        assert_eq!(reference.readings, skipped.readings);
        for (i, row) in totals.iter().enumerate() {
            for (j, value) in row.iter().enumerate() {
                near(reference.totals[i][j], *value);
                near(skipped.totals[i][j], *value);
            }
        }
    }
}

#[test]
fn counters_reset_at_midnight_on_first_day_including_leap_year() {
    let mut sim = Simulator::default();
    let next_hour = 16 * HOUR - START;
    let hour = sim.sample(next_hour, Normal).total(A, 1);
    assert_eq!(hour[0], 0.);
    assert!(hour[2] > hour[1] && hour[1] > 0.);
    let next_day = DAY - START;
    let midnight = sim.sample(next_day, Normal);
    assert_eq!(midnight.seconds, 0);
    assert_eq!(midnight.total(B, 2)[0..2], [0., 0.]);
    assert!(midnight.total(B, 2)[2] > 0.);
    // June 1, 2022 and March 1, 2024 in the simulated calendar.
    for days in [27, 666] {
        let month = days * DAY - START;
        let before = sim.sample(month - 1, Normal);
        assert!(before.total(A, 1)[2] > 1_000_000.);
        let at = sim.sample(month, Normal);
        assert_eq!(at.totals, [[0.; 3]; 8]);
        let after = sim.sample(month + 1, Normal);
        assert_eq!(after.total(A, 1), [after.total(A, 1)[0]; 3]);
        near(after.total(A, 1)[0], at.value(Flow(A, 1)) / HOUR as f64);
    }
}

#[test]
fn rewinding_starts_a_fresh_demonstration() {
    let mut sim = Simulator::default();
    let initial = sim.sample(0, Wash);
    let far = sim.sample(u64::MAX, Wash);
    assert!(
        far.totals
            .iter()
            .flatten()
            .all(|v| v.is_finite() && *v >= 0.)
    );
    let reset = sim.sample(0, Normal);
    assert_eq!(initial.totals, reset.totals);
    assert_eq!(initial.readings, reset.readings);
    assert_eq!(initial.filters, reset.filters);
}
