use crate::{
    Config, Result, line,
    measure::sample_words,
    wire::{Decoder, Frame, sensor_count},
};
use eshkakon_telemetry::Source;
use std::io::{ErrorKind, Write};
use std::sync::atomic::{AtomicBool, Ordering};

/// One round of the synthetic controller represents 20 simulated seconds.
/// The test transport can be faster than the virtual clock.
pub(crate) struct Emulator {
    profile: Source,
    tick: u64,
    totals: [u32; 4],
    fault_every: Option<u64>,
    input: Decoder,
}

impl Emulator {
    pub fn new(cfg: &Config) -> Self {
        Self {
            profile: cfg.profile,
            tick: 0,
            totals: [400000, 800000, 0, 0],
            fault_every: cfg.fault_every,
            input: Decoder::default(),
        }
    }

    pub fn exchange(&mut self, data: &[u8]) -> Vec<u8> {
        self.respond(data, false)
    }

    pub(crate) fn respond(&mut self, data: &[u8], corrupt_reading: bool) -> Vec<u8> {
        let mut output = Vec::new();
        for &b in data {
            let Some(Ok(frame)) = self.input.push(b) else {
                continue;
            };
            // Only a valid, addressed, neutral read request can advance the model.
            if frame != Frame::request(self.profile, frame.seq, false) {
                continue;
            }
            let (words, analog) = sample_words(self.profile, self.tick);
            let wash: u16 = if self.tick % 12 < 4 {
                1 << ((self.tick / 12) % 12)
            } else {
                0
            };
            let mut raw = vec![1, 0, 0];
            raw.extend((!wash).to_be_bytes());
            for word in words.iter().chain(&analog[..sensor_count(self.profile)]) {
                raw.extend(word.to_le_bytes());
            }
            let mut accum = vec![0x80, 0xff, 0xff];
            for (counter, rate) in self.totals.iter_mut().zip(words) {
                *counter = counter.wrapping_add(u32::from(rate) * 20);
                accum.extend(counter.to_le_bytes());
            }
            self.tick = self.tick.wrapping_add(1);
            let bad = self
                .fault_every
                .is_some_and(|n| self.tick.is_multiple_of(n));
            output.extend(Frame::reply(frame.seq, raw).serialize(bad || corrupt_reading));
            output.extend(Frame::reply(frame.seq, accum).encode());
        }
        output
    }
}

pub fn serve(cfg: &Config, stop: &AtomicBool) -> Result<()> {
    let name = cfg.port.as_deref().ok_or("Укажите стендовый порт")?;
    let mut device = Emulator::new(cfg);
    let mut port = line::open(name)?;
    eprintln!("READY · Эмулятор {:?} · {name}", cfg.profile);
    let mut buf = [0; 512];
    while !stop.load(Ordering::Relaxed) {
        match port.read(&mut buf) {
            Ok(0) => return Err("Порт эмулятора закрыт".into()),
            Ok(n) => {
                let response = device.exchange(&buf[..n]);
                if !response.is_empty() {
                    port.write_all(&response)?;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn responds_only_to_intact_neutral_poll() {
        let cfg = Config::default();
        let mut device = Emulator::new(&cfg);
        let poll = Frame::request(Source::A, 0xbb, false);
        for f in [
            Frame::request(Source::B, 0, false),
            Frame::request(Source::A, 1, true),
            Frame::reply(2, vec![1]),
        ] {
            assert!(device.exchange(&f.encode()).is_empty());
        }
        assert!(device.exchange(&poll.serialize(true)).is_empty());
        let request = poll.encode();
        assert!(device.exchange(&request[..4]).is_empty());
        let bytes = device.exchange(&request[4..]);
        let mut decoder = Decoder::default();
        let replies: Vec<_> = bytes
            .into_iter()
            .filter_map(|b| decoder.push(b))
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(replies.len(), 2);
        assert!(replies.iter().all(|f| f.seq == 0xbb));
        assert_eq!((replies[0].raw.len(), replies[1].raw.len()), (31, 19));
    }
}
