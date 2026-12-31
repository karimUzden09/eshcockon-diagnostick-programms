//! Read-only inspection and reproducible software-only exchanges. No port access.
pub use crate::wire::Fault;
use crate::{Config, emulator::Emulator, wire};
use eshkakon_telemetry::Source;

pub const START: u8 = wire::START;
pub const ESC: u8 = wire::ESC;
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

/// A software-only link. Only this link can construct its neutral read request.
pub struct DemoLink {
    profile: Source,
    device: Emulator,
}

impl DemoLink {
    pub fn new(profile: Source) -> Self {
        Self {
            profile,
            device: Emulator::new(&Config {
                profile,
                ..Config::default()
            }),
        }
    }

    pub fn request(&self, seq: u8) -> Vec<u8> {
        wire::Frame::request(self.profile, seq, false).encode()
    }

    pub fn reply(&mut self, seq: u8, corrupt_reading: bool) -> Vec<u8> {
        self.device.respond(&self.request(seq), corrupt_reading)
    }
}

/// One ordinary synthetic poll and both responses. The caller cannot supply
/// a command, change outputs or direct the bytes to the serial transport.
pub fn emulated_rounds(
    profile: Source,
    fault_every: Option<u32>,
) -> impl Iterator<Item = (Vec<u8>, Vec<u8>)> {
    let mut link = DemoLink::new(profile);
    (0_u64..).map(move |cycle| {
        let seq = cycle as u8;
        let bad = fault_every.is_some_and(|n| n != 0 && (cycle + 1).is_multiple_of(u64::from(n)));
        (link.request(seq), link.reply(seq, bad))
    })
}
