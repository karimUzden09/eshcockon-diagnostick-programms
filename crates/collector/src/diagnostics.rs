//! Read-only inspection and reproducible software-only exchanges. No port access.
pub use crate::wire::Fault;
use crate::{Config, emulator::Emulator, wire};
use eshkakon_telemetry::Source;

pub const START: u8 = wire::START;
pub const HOST: u8 = wire::HOST;
pub const STATION: u8 = wire::STATION;

#[derive(Debug)]
pub struct Packet {
    pub to: u8,
    pub from: u8,
    pub seq: u8,
    pub payload: Vec<u8>,
}

fn inspect(frame: wire::Frame) -> Packet {
    Packet {
        from: frame.from,
        to: frame.to,
        seq: frame.seq,
        payload: frame.raw,
    }
}

#[derive(Default)]
pub struct Stream(wire::Decoder);

impl Stream {
    pub fn push(&mut self, byte: u8) -> Option<Result<Packet, Fault>> {
        self.0.push(byte).map(|result| result.map(inspect))
    }
}

pub fn journal_packet(bytes: &[u8]) -> Result<Packet, Fault> {
    wire::check_packet(bytes).map(inspect)
}

/// One ordinary synthetic poll and both responses. The caller cannot supply
/// a command, change outputs or direct the bytes to the serial transport.
pub fn emulated_rounds(
    profile: Source,
    fault_every: Option<u32>,
) -> impl Iterator<Item = (Vec<u8>, Vec<u8>)> {
    let mut device = Emulator::new(&Config {
        profile,
        fault_every: fault_every.filter(|&n| n > 0).map(u64::from),
        ..Config::default()
    });
    (0..=u8::MAX).cycle().map(move |seq| {
        let request = wire::Frame::request(profile, seq, false).encode();
        let reply = device.exchange(&request);
        (request, reply)
    })
}
