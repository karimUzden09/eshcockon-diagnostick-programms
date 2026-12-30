use super::*;
use std::f64::consts::TAU;
use std::sync::LazyLock;

const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
const START: u64 = 15 * HOUR + 5 * 60 + 17;
const PERIOD: u64 = 300;
const WASH: u64 = 90;
const RECOVERY: u64 = 30;
const FILTERS: u64 = 12;

/// A first snapshot corresponds to the time on the May 5, 2022 screenshot.
/// Signals, wash sequencing and flow totals are synthetic. No real thresholds
/// or control decisions are encoded here.
#[derive(Clone, Debug)]
pub struct Simulator {
    elapsed: u64,
    filter: usize,
    phase: u64,
    forced: bool,
    totals: [[f64; 3]; 8],
}

impl Default for Simulator {
    fn default() -> Self {
        let mut sim = Self {
            elapsed: 0,
            filter: 7,
            phase: 30,
            forced: false,
            totals: [[0.; 3]; 8],
        };
        // Seed all counters with the same simulated rates used after startup.
        sim.accumulate(31 * DAY);
        sim
    }
}

impl Simulator {
    fn period(&self) -> u64 {
        if self.forced { WASH } else { PERIOD }
    }

    fn meter_phase(&self, index: usize) -> (u64, u64) {
        if index == 2 || index == 6 {
            (self.phase, self.period())
        } else {
            (self.elapsed % PERIOD, PERIOD)
        }
    }

    fn advance_to(&mut self, elapsed: u64, force: bool) {
        if elapsed < self.elapsed {
            *self = Self::default();
        }
        let delta = elapsed - self.elapsed;
        if delta > 0 {
            let period = self.period();
            let position = self.phase + delta % (FILTERS * period);
            self.filter = (self.filter + (position / period) as usize) % FILTERS as usize;
            self.phase = position % period;
            self.elapsed = elapsed;
            self.accumulate(delta);
        }
        // A scenario change takes effect at this instant. Preserve an active
        // wash or start the next one immediately when demonstrating a wash.
        if force && self.phase >= WASH {
            self.filter = (self.filter + 1) % FILTERS as usize;
            self.phase = 0;
        }
        self.forced = force;
    }

    fn accumulate(&mut self, delta: u64) {
        let ages = counter_ages(self.elapsed);
        for meter in 0..8 {
            let (phase, period) = self.meter_phase(meter);
            let sum = |t: u64| CUMULATIVE[t as usize][meter];
            for (counter, age) in self.totals[meter].iter_mut().zip(ages) {
                if delta >= age {
                    *counter = 0.;
                }
                // Integrate [previous sample, now) in complete cycles plus the
                // remainder. A frame skip costs no more than a one-second tick.
                let duration = delta.min(age);
                let from = (phase + period - duration % period) % period;
                let cycles = duration / period + u64::from(from > phase);
                *counter += cycles as f64 * sum(period) + sum(phase) - sum(from);
            }
        }
    }

    fn reading(&self, channel: Channel, turbid: bool) -> f64 {
        let wave = |period: u64| (TAU * (self.elapsed % period) as f64 / period as f64).sin();
        match channel {
            Uglovoy => 3.24 + 0.12 * wave(185),
            Reservoir => 1211.9665 + 0.022 * wave(210) + 0.004 * wave(43),
            Tank1000 => 3.125 + 0.18 * wave(132),
            Tank300 => 2.10 + 0.14 * wave(167),
            Section(n) => 2.71 + 0.11 * f64::from(n) + 0.15 * wave(72 + 9 * u64::from(n)),
            WaterTemp => 6.2 + 0.22 * wave(141),
            AirTemp => 14.7 + 0.65 * wave(228),
            TurbidityIn if turbid => 2.5 + 0.24 * wave(49),
            TurbidityOut if turbid => 0.85 + 0.08 * wave(55),
            TurbidityIn => 0.07 + 0.023 * wave(58),
            TurbidityOut => 0.03 + 0.009 * wave(64),
            Chlorine => 0.26 + 0.022 * wave(92),
            Flow(source, n) => {
                let index = meter_index(source, n);
                rate(index, self.meter_phase(index).0)
            }
        }
    }
}

impl Feed for Simulator {
    fn sample(&mut self, elapsed: u64, scenario: Scenario) -> Snapshot {
        self.advance_to(elapsed, scenario == Scenario::Wash);
        let mut filters = [Filter::Filtering; FILTERS as usize];
        let washing = self.phase < WASH;
        filters[self.filter] = if washing {
            Filter::Washing
        } else if self.phase < WASH + RECOVERY {
            Filter::Standby
        } else {
            Filter::Filtering
        };

        let readings =
            CHANNELS.map(|channel| self.reading(channel, scenario == Scenario::Turbidity));
        let wash_seconds = if washing { self.phase as u32 } else { 0 };
        Snapshot {
            seconds: (START + elapsed % DAY) % DAY,
            readings,
            available: [scenario != Scenario::LossA, scenario != Scenario::LossB],
            filters,
            wash_seconds,
            wash_volume: CUMULATIVE[wash_seconds as usize][2],
            totals: self.totals,
            volumes: reservoir_estimates(readings[Reservoir.index()]),
        }
    }
}

// One reading per second, in m³/h. The two R3 meters are independent. In
// particular, the per-filter volume uses A·R3 alone. Closed lines yield zero.
fn rate(meter: usize, phase: u64) -> f64 {
    let wave = |cycles: f64| (TAU * cycles * phase as f64 / PERIOD as f64).sin();
    match meter {
        0 => 1588. + 13. * wave(3.) + 5. * wave(19.),
        1 => 1609. + 17. * wave(4.) - 6. * wave(17.),
        2 if phase < WASH => 224. + 7. * wave(5.) + 3. * wave(10.),
        4 => 1080. + 16. * wave(5.) + 3. * wave(29.),
        5 => 2074. + 19. * wave(3.) + 6. * wave(13.),
        6 if phase < WASH => 4. + 0.7 * wave(5.),
        _ => 0.,
    }
}

static CUMULATIVE: LazyLock<Vec<[f64; 8]>> = LazyLock::new(|| {
    let mut totals = vec![[0.; 8]];
    for t in 0..PERIOD {
        totals.push(std::array::from_fn(|i| {
            totals[t as usize][i] + rate(i, t) / HOUR as f64
        }));
    }
    totals
});

/// Age of the current hour, day and Gregorian month, in simulated seconds.
/// The demonstration has a fixed local clock with no time-zone transitions.
fn counter_ages(elapsed: u64) -> [u64; 3] {
    let now = START + elapsed % DAY;
    let seconds = now % DAY;
    let days = elapsed / DAY + now / DAY;
    // 5 May is day 124 when counting from day 0 of 2022. A full Gregorian
    // cycle contains 146,097 days. Reducing first also bounds arbitrary seeks.
    let mut day = (124 + days) % 146_097;
    for year in 2022..2422 {
        let leap = u64::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
        if day >= 365 + leap {
            day -= 365 + leap;
            continue;
        }
        for length in [31, 28 + leap, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
            if day < length {
                return [seconds % HOUR, seconds, day * DAY + seconds];
            }
            day -= length;
        }
    }
    unreachable!("calendar cycle has 146,097 days")
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
