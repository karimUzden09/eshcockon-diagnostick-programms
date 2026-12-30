//! Autonomous Eshkakon demonstration. No network, serial ports or device commands.
//! A and B refer to the two archived profiles, not verified field wiring.

mod reservoir;
mod simulation;
pub use reservoir::reservoir_estimates;
pub use simulation::Simulator;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Source {
    A,
    B,
}

impl Source {
    pub const fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }
}

/// Section and meter numbers are one-based as printed on the operator screen.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Channel {
    Uglovoy,
    Reservoir,
    Tank1000,
    Tank300,
    Section(u8),
    WaterTemp,
    AirTemp,
    TurbidityIn,
    TurbidityOut,
    Chlorine,
    Flow(Source, u8),
}

use Channel::*;
use Source::{A, B};

pub const CHANNELS: [Channel; 21] = [
    Uglovoy,
    Reservoir,
    Tank1000,
    Tank300,
    Section(1),
    Section(2),
    Section(3),
    Section(4),
    WaterTemp,
    AirTemp,
    TurbidityIn,
    TurbidityOut,
    Chlorine,
    Flow(A, 1),
    Flow(A, 2),
    Flow(A, 3),
    Flow(A, 4),
    Flow(B, 1),
    Flow(B, 2),
    Flow(B, 3),
    Flow(B, 4),
];

impl Channel {
    /// Both profiles have D1–D4. Use the tank levels from A and the reservoir
    /// elevation from B for this combined display. B·D9 was labelled in the
    /// files but outside the configured channel count. Quality units are illustrative.
    fn metadata(self) -> (Source, &'static str, &'static str, &'static str, usize) {
        match self {
            Uglovoy => (A, "A·D1", "Угольный", "м", 2),
            Tank1000 => (A, "A·D2", "РЧВ 1000", "м", 3),
            Reservoir => (B, "B·D3", "Водохранилище", "м", 2),
            Tank300 => (A, "A·D4", "РЧВ 300", "м", 2),
            Section(3) => (A, "A·D5", "Отсек 3", "м", 1),
            Section(4) => (A, "A·D6", "Отсек 4", "м", 1),
            Section(1) => (A, "A·D7", "Отсек 1", "м", 1),
            Section(2) => (A, "A·D8", "Отсек 2", "м", 1),
            AirTemp => (B, "B·D5", "Температура воздуха", "°C", 1),
            WaterTemp => (B, "B·D6", "Температура воды", "°C", 1),
            TurbidityIn => (B, "B·D7", "Мутность на входе", "ЕМФ", 2),
            TurbidityOut => (B, "B·D8", "Мутность на выходе", "ЕМФ", 2),
            Chlorine => (B, "B·D9", "Остаточный хлор", "мг/л", 2),
            Flow(A, 1) => (A, "A·R1", "Задвижка 22", "м³/ч", 0),
            Flow(A, 2) => (A, "A·R2", "Задвижка 21", "м³/ч", 0),
            Flow(A, 3) => (A, "A·R3", "Промывка A", "м³/ч", 0),
            Flow(A, 4) => (A, "A·R4", "Ø 800", "м³/ч", 0),
            Flow(B, 1) => (B, "B·R1", "Ø 600", "м³/ч", 0),
            Flow(B, 2) => (B, "B·R2", "Ø 700", "м³/ч", 0),
            Flow(B, 3) => (B, "B·R3", "Промывка B", "м³/ч", 0),
            Flow(B, 4) => (B, "B·R4", "Летний", "м³/ч", 0),
            Section(_) | Flow(_, _) => panic!("section and meter numbers must be 1..=4"),
        }
    }

    pub fn source(self) -> Source {
        self.metadata().0
    }
    pub fn code(self) -> &'static str {
        self.metadata().1
    }
    pub fn name(self) -> &'static str {
        self.metadata().2
    }
    pub fn unit(self) -> &'static str {
        self.metadata().3
    }
    pub fn decimals(self) -> usize {
        self.metadata().4
    }

    pub fn index(self) -> usize {
        CHANNELS
            .iter()
            .position(|&point| point == self)
            .expect("unknown channel")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum Scenario {
    #[default]
    Normal,
    Wash,
    LossA,
    LossB,
    Turbidity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Filter {
    Filtering,
    Washing,
    Standby,
}

/// Transport-independent values. A source outage only changes availability.
/// Consumers must consult online() before displaying or archiving a reading.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Seconds since midnight of the simulated day.
    pub seconds: u64,
    /// Order is the same as CHANNELS.
    pub readings: [f64; CHANNELS.len()],
    pub available: [bool; 2],
    /// In this demo filter signals belong to A. Index zero is filter 1.
    pub filters: [Filter; 12],
    pub wash_seconds: u32,
    /// Integrated A·R3 for the active wash, in cubic metres.
    pub wash_volume: f64,
    /// A·R1–R4, B·R1–R4. Each row is m³ since start of hour, day and month.
    pub totals: [[f64; 3]; 8],
    /// Reconstructed A and B volumes and interpolated 2017 volume, in m³ at the same B·D3.
    pub volumes: [f64; 3],
}

impl Snapshot {
    pub fn value(&self, c: Channel) -> f64 {
        self.readings[c.index()]
    }

    pub fn online(&self, source: Source) -> bool {
        self.available[source.index()]
    }

    pub fn total(&self, source: Source, meter: u8) -> [f64; 3] {
        self.totals[meter_index(source, meter)]
    }
}

fn meter_index(source: Source, meter: u8) -> usize {
    assert!((1..=4).contains(&meter));
    source.index() * 4 + usize::from(meter - 1)
}

/// Read-only simulation input. The elapsed time is absolute, in whole seconds
/// since session start. Repeating a time must not double-count water.
pub trait Feed {
    fn sample(&mut self, elapsed: u64, scenario: Scenario) -> Snapshot;
}
