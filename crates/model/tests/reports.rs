use eshkakon_model::{
    Archive, Cell, DAY, Demo, Format, HistoryAction as H,
    Intent::*,
    MINUTES, Page, ReportAction as Cmd, ReportKind as K,
    Source::{self, A, B},
    counter_volume, statement,
};
use std::{path::Path, sync::LazyLock};

const D: usize = 14 * DAY;
static DATA: LazyLock<Archive> = LazyLock::new(|| Archive::open(&fixture()).unwrap());
fn fixture() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/demo-30d.sqlite")
}
fn numeric(cell: &Cell) -> f64 {
    match cell {
        Cell::Number(n, _) => *n,
        _ => panic!("expected a number: {cell:?}"),
    }
}

#[test]
fn daily_uses_end_of_hour_and_separates_two_rounding_rules() {
    for (profile, expected, screen, paper) in [
        (A, 75922.03333333334, 75920., 75922.),
        (B, 74976.95, 74975., 74977.),
    ] {
        let d = statement(&DATA, K::Daily, profile, D..D + DAY);
        let rows = &d.doc.rows;
        assert_eq!(rows.len(), 27);
        assert_eq!(d.missing, 15);
        assert_eq!(rows[0][0].display(), "01:00");
        assert_eq!(rows[23][0].display(), "24:00");
        assert_eq!(d.times[23], D + 1380);
        assert!((numeric(&rows[24][5]) - expected).abs() < 1e-8);
        assert_eq!(numeric(&rows[25][5]), screen);
        assert_eq!(numeric(&rows[26][5]), paper);
        assert!((numeric(&rows[24][1]) + numeric(&rows[24][2]) - expected).abs() < 1e-8);
        assert!(numeric(&rows[24][3]) > 0. && numeric(&rows[24][4]) > 0.);
        for i in if profile == Source::A {
            vec![9, 15]
        } else {
            vec![7, 8, 10]
        } {
            assert!(matches!(rows[24][i], Cell::Missing));
        }
    }
}

#[test]
fn minute_rates_are_never_summed_as_volumes() {
    let s = statement(&DATA, K::Full, A, D..D + DAY);
    assert_eq!(s.doc.rows.len(), 1440);
    assert_eq!(numeric(&s.doc.rows[604][3]), 231.);
    assert_eq!(numeric(&s.doc.rows[608][3]), 0.);
    assert!(matches!(s.doc.rows[670][3], Cell::Missing));
    assert_eq!(numeric(&s.doc.rows[670][6]), 1.);
    let only_gap = statement(&DATA, K::Period, A, D + 670..D + 685);
    assert!(matches!(only_gap.doc.rows[1][5], Cell::Missing));
    assert_eq!(only_gap.missing, 15);
    let midnight = statement(&DATA, K::Period, A, D - 1..D + 1);
    assert_eq!(midnight.times, [D - 1, D]);
    assert_eq!(midnight.doc.rows[0][0].display(), "14.06");
    assert_eq!(midnight.doc.rows[1][0].display(), "15.06");
}

#[test]
fn month_covers_final_minute_and_all_filters_exactly_once() {
    let month = statement(&DATA, K::Month, A, 0..MINUTES);
    let all = statement(&DATA, K::WashStats, A, 0..MINUTES);
    assert_eq!(month.missing, 368);
    assert_eq!(all.doc.rows.len(), 13);
    let total = &all.doc.rows[12];
    assert_eq!(numeric(&total[1]), 360.);
    assert_eq!(numeric(&total[2]), 3056.);
    assert!((numeric(&total[3]) - numeric(&month.doc.rows[30][3])).abs() < 1e-7);
    for profile in [A, B] {
        let m = statement(&DATA, K::Month, profile, 0..MINUTES);
        let end = DATA.frames.last().unwrap();
        for n in 1..=4 {
            let last = end.value(eshkakon_model::Channel::Flow(profile, n));
            let expected = end.total(profile, n)[2] + last / 60.;
            assert!((numeric(&m.doc.rows[30][n as usize]) - expected).abs() < 1e-7);
        }
    }
}

#[test]
fn normalized_and_pri_counter_scales_are_distinct() {
    assert_eq!(counter_volume(20., 3620., 1100., 1000.), Some(1.1));
    assert_eq!(counter_volume(20., 3620., 3600., 1000.), Some(3.6));
    assert_eq!(counter_volume(10., 10., 1., 1.), Some(0.));
    assert_eq!(counter_volume(100., 1., 1., 1.), None);
    assert_eq!(counter_volume(1., 2., 1., 0.), None);
    assert_eq!(counter_volume(f64::NAN, 2., 1., 1.), None);
}

#[test]
fn range_picker_is_inclusive_and_export_preserves_pagination() {
    let mut m = Demo::default().with_archive(fixture());
    m.dispatch(Report(Cmd::Kind(K::Full)));
    assert_eq!(m.page(), Page::Reports);
    assert!(m.paused());
    let view = |m: &Demo| m.replay().unwrap().reports.as_ref().unwrap().page;
    assert_eq!(view(&m), 50);
    m.dispatch(Report(Cmd::Page(119)));
    m.dispatch(Report(Cmd::Export(Format::Xlsx)));
    assert_eq!(view(&m), 119);
    m.dispatch(Report(Cmd::Kind(K::Period)));
    m.dispatch(History(H::Seek(D + 600)));
    m.dispatch(Report(Cmd::StartHere));
    m.dispatch(History(H::Seek(D + 607)));
    m.dispatch(Report(Cmd::EndHere));
    let report = &m.replay().unwrap().reports.as_ref().unwrap().sheet;
    assert_eq!(report.range, D + 600..D + 608);
    assert!((numeric(&report.doc.rows[1][3]) - 26.7).abs() < 1e-8);
    m.dispatch(Report(Cmd::Kind(K::Filters)));
    m.dispatch(History(H::Shift(DAY as i32)));
    assert_eq!(
        m.replay()
            .unwrap()
            .reports
            .as_ref()
            .unwrap()
            .sheet
            .range
            .start,
        D + DAY
    );
    m.dispatch(SwitchMode);
    assert_eq!(m.page(), Page::Scheme);
    assert!(m.replay().is_none());
}
