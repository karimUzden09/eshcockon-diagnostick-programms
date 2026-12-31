//! Generate one packet at a time. Only the UI clock controls playback.
//! Simulated times stay in the same 20-second cycle as the CLI emulator.
use super::{Chunk, Direction, Origin, Settings};
use eshkakon_collector::diagnostics::{DemoLink, START};
use eshkakon_telemetry::Source;

pub struct LiveDemo {
    link: DemoLink,
    step: u64,
    counters: Vec<u8>,
    pub fault_armed: bool,
}

impl LiveDemo {
    pub fn new(profile: char) -> (Self, Settings) {
        let source = if profile == 'B' { Source::B } else { Source::A };
        let mut settings = Settings::new(Origin::Emulator);
        settings.profile = Some(format!("{source:?}"));
        settings.baud = Some(28_800);
        settings.format = Some("8N2".into());
        settings.notes.push(
            "Учебный обмен без порта. Цикл модели занимает 20 с. Ответы показаны по отдельности."
                .into(),
        );
        (
            Self {
                link: DemoLink::new(source),
                step: 0,
                counters: vec![],
                fault_armed: false,
            },
            settings,
        )
    }

    pub fn advance(&mut self) -> Chunk {
        let cycle = self.step / 3;
        let seq = cycle as u8;
        let (direction, delay, bytes) = match self.step % 3 {
            0 => (Direction::Tx, 0, self.link.request(seq)),
            1 => {
                let mut reply = self.link.reply(seq, std::mem::take(&mut self.fault_armed));
                // START inside the encoded body is always escaped.
                let split = reply
                    .iter()
                    .rposition(|&b| b == START)
                    .expect("two emulator frames");
                self.counters = reply.split_off(split);
                (Direction::Rx, 40_000, reply)
            }
            _ => (Direction::Rx, 60_000, std::mem::take(&mut self.counters)),
        };
        self.step += 1;
        Chunk {
            at_us: Some(cycle * 20_000_000 + delay),
            direction,
            bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Session, analyze, demo};

    #[test]
    fn stepwise_matches_cli_including_escapes_sequence_wrap_and_one_shot_failure() {
        for profile in ['A', 'B'] {
            let (mut link, settings) = LiveDemo::new(profile);
            let mut session = Session {
                settings,
                ..Session::default()
            };
            for _ in 0..257 {
                let query = link.advance();
                let reading = link.advance();
                let totals = link.advance();
                assert!(query.at_us < reading.at_us && reading.at_us < totals.at_us);
                session.chunks.extend([query, reading, totals]);
            }
            let bytes = |s: &Session| {
                s.chunks
                    .iter()
                    .flat_map(|c| c.bytes.clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(bytes(&session), bytes(&demo(profile, 257, None).unwrap()));
            link.fault_armed = true;
            session.chunks.extend((0..6).map(|_| link.advance()));
            let a = analyze(&session).unwrap();
            assert_eq!((a.tx, a.rx, a.crc), (259, 517, 1));
            assert_eq!(a.frames.last().unwrap().label, "Счётчики");
        }
    }
}
