//! Only the DOM2000 data link. No Modbus assumptions and no actuator commands.
use eshkakon_telemetry::Source;

pub(crate) const START: u8 = 0xaa;
pub(crate) const ESC: u8 = 0x55;
const RESERVED: [u8; 4] = [START, ESC, 0xbb, 0xcc];
pub(crate) const HOST: u8 = 0x12;
pub(crate) const STATION: u8 = 0x1a;

pub fn sensor_count(profile: Source) -> usize {
    match profile {
        Source::A => 9,
        Source::B => 8,
    }
}

// crc.pas uses the same polynomial and initial state, but an optimized byte step.
fn checksum(bytes: &[u8]) -> u16 {
    let mut sum = 0u16;
    for &byte in bytes {
        sum ^= u16::from(byte) << 8;
        for _ in 0..8 {
            sum = if sum & 0x8000 != 0 {
                (sum << 1) ^ 0x1021
            } else {
                sum << 1
            };
        }
    }
    sum
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    pub to: u8,
    pub from: u8,
    pub seq: u8,
    pub raw: Vec<u8>,
}

impl Frame {
    // Unit1.BlokW1. No user-supplied output word or arbitrary command path.
    pub fn request(profile: Source, seq: u8, ack: bool) -> Self {
        Self {
            to: STATION,
            from: HOST,
            seq,
            raw: vec![u8::from(!ack), 0, 0, 3, sensor_count(profile) as u8],
        }
    }

    pub fn reply(seq: u8, raw: Vec<u8>) -> Self {
        Self {
            to: HOST,
            from: STATION,
            seq,
            raw,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        self.serialize(false)
    }

    pub fn serialize(&self, bad_checksum: bool) -> Vec<u8> {
        let n = u8::try_from(self.raw.len()).expect("internal frame length");
        let mut bytes = vec![START, self.to, self.from, self.seq, n];
        bytes.extend(&self.raw);
        let sum = checksum(&bytes) ^ u16::from(bad_checksum);
        bytes.extend(sum.to_le_bytes());
        let mut encoded = vec![START];
        for &b in &bytes[1..] {
            if let Some(i) = RESERVED.iter().position(|&x| x == b) {
                encoded.extend([ESC, i as u8 + 1]);
            } else {
                encoded.push(b);
            }
        }
        encoded
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Crc,
    Escape,
    Partial,
}

impl Fault {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Crc => "crc",
            Self::Escape => "escape",
            Self::Partial => "partial",
        }
    }
}

/// At most 5 header + 255 payload + 2 CRC bytes, regardless of input length.
#[derive(Default)]
pub(crate) struct Decoder {
    decoded: Vec<u8>,
    escaped: bool,
}

impl Decoder {
    pub fn reset(&mut self) -> bool {
        let incomplete = !self.decoded.is_empty();
        self.escaped = false;
        self.decoded.clear();
        incomplete
    }

    /// Retains incomplete frames and escapes across arbitrary serial read boundaries.
    pub fn push(&mut self, b: u8) -> Option<Result<Frame, Fault>> {
        if b == START {
            let partial = self.reset();
            self.decoded.push(b);
            return partial.then_some(Err(Fault::Partial));
        }
        if self.decoded.is_empty() {
            return None;
        }
        let value = if self.escaped {
            self.escaped = false;
            if !(1..=4).contains(&b) {
                self.reset();
                return Some(Err(Fault::Escape));
            }
            RESERVED[b as usize - 1]
        } else if b == ESC {
            self.escaped = true;
            return None;
        } else {
            b
        };
        self.decoded.push(value);
        let bytes = &self.decoded;
        let end = usize::from(*bytes.get(4)?) + 5;
        if bytes.len() < end + 2 {
            return None;
        }
        let result = check_packet(bytes);
        self.reset();
        Some(result)
    }
}

/// One complete packet after unescaping. Shared with DOM2000 journal inspection.
pub(crate) fn check_packet(bytes: &[u8]) -> Result<Frame, Fault> {
    let end = usize::from(*bytes.get(4).ok_or(Fault::Partial)?) + 5;
    if bytes[0] != START || bytes.len() != end + 2 {
        return Err(Fault::Partial);
    }
    if checksum(&bytes[..end]) != u16::from_le_bytes([bytes[end], bytes[end + 1]]) {
        return Err(Fault::Crc);
    }
    Ok(Frame {
        to: bytes[1],
        from: bytes[2],
        seq: bytes[3],
        raw: bytes[5..end].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(bytes: &[u8]) -> Vec<Result<Frame, Fault>> {
        let mut decoder = Decoder::default();
        bytes.iter().filter_map(|&b| decoder.push(b)).collect()
    }
    #[test]
    fn precomputed_checksums_and_request() {
        assert_eq!(checksum(b"123456789"), 0x31c3);
        // Independent binascii.crc_hqx(...,0) vectors.
        assert_eq!(
            Frame::request(Source::A, 0, false).encode(),
            [0xaa, 0x1a, 0x12, 0, 5, 1, 0, 0, 3, 9, 0xa6, 0x6a]
        );
        assert_eq!(
            Frame::request(Source::B, 0, false).encode(),
            [0xaa, 0x1a, 0x12, 0, 5, 1, 0, 0, 3, 8, 0x87, 0x7a]
        );
        assert_eq!(
            Frame::request(Source::A, 1, true).encode(),
            [0xaa, 0x1a, 0x12, 1, 5, 0, 0, 0, 3, 9, 0x96, 0x78]
        );
        assert_eq!(
            run(&[0xaa, 0x12, 0x1a, 0, 2, 1, 0x55, 1, 0x80, 0xac]),
            [Ok(Frame::reply(0, vec![1, 0xaa]))]
        );
    }
    #[test]
    fn escapes_crc_and_all_lengths_in_a_stream() {
        let frames: Vec<_> = (0..=255u8)
            .map(|n| Frame::reply(n, (0..n).collect()))
            .collect();
        let data: Vec<_> = frames.iter().flat_map(Frame::encode).collect();
        assert_eq!(run(&data), frames.into_iter().map(Ok).collect::<Vec<_>>());
    }
    #[test]
    fn corruption_recovers_at_next_start() {
        let f = Frame::reply(0xcc, RESERVED.to_vec());
        let mut data = vec![0, 0x55, 1, 0xaa, 1, 0x55, 5, 0xaa, 0, 0x55];
        data.extend(f.serialize(true));
        data.extend(f.encode());
        assert_eq!(
            run(&data),
            [
                Err(Fault::Escape),
                Err(Fault::Partial),
                Err(Fault::Crc),
                Ok(f)
            ]
        );
    }
}
