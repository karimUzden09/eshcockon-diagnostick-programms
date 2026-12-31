//! Live and offline inspection. A read boundary is not a frame boundary. Keep separate
//! decoder state for each recorded direction, including the untagged stream.
use crate::{Chunk, Direction, MAX_BYTES, MAX_CHUNKS, Origin, Series, Session, Settings, counters};
use eshkakon_collector::diagnostics::{
    Fault, HOST, Packet, START, STATION, Stream, emulated_rounds, journal_packet,
};
use eshkakon_telemetry::Source;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Valid,
    Crc,
    Partial,
    Escape,
    Noise,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub direction: Direction,
    pub inferred: bool,
    pub mismatch: bool,
    pub at_us: Option<u64>,
    pub seq: Option<u8>,
    pub from: Option<u8>,
    pub to: Option<u8>,
    pub status: Status,
    pub label: String,
    pub detail: String,
    pub bytes: Vec<u8>,
    /// First offset in raw/data.bin. Interleaved traffic may split a record.
    pub offset: usize,
    pub ranges: Vec<Range<usize>>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Analysis {
    pub source: &'static str,
    pub frames: Vec<Record>,
    pub bytes: usize,
    pub valid: usize,
    /// Direction counts include only frames whose integrity check passed.
    pub tx: usize,
    pub rx: usize,
    pub inferred: usize,
    pub mismatches: usize,
    pub crc: usize,
    pub partial: usize,
    pub escape: usize,
    /// Number of *bytes* outside frames, not number of noise fragments.
    pub noise: usize,
    pub duration_us: Option<u64>,
    /// Records counted above but not kept in `frames`, e.g. on a noisy line.
    pub omitted: usize,
    /// Counter rows of DOM2000 journals. They are text, not packets.
    pub counters: Vec<Series>,
}

impl Analysis {
    pub fn errors(&self) -> usize {
        self.crc + self.partial + self.escape
    }

    pub fn quality(&self) -> &'static str {
        match () {
            _ if self.bytes == 0 && !self.counters.is_empty() => "Есть показания счётчиков",
            _ if self.bytes == 0 => "Нет данных обмена",
            _ if self.valid == 0 => "Нет кадров с верной CRC",
            _ if self.mismatches > 0 => "Конфликт направлений",
            _ if self.tx + self.rx == 0 => "Направление неизвестно",
            _ if self.tx == 0 => "Только RX",
            _ if self.rx == 0 => "Только TX",
            _ if self.errors() > 0 => "Есть ошибки",
            _ if self.noise > 0 => "Байты вне кадров",
            _ if self.inferred > 0 => "Направления по адресам",
            _ => "Оба направления",
        }
    }

    pub fn summary(&self) -> String {
        let duration = self.duration_us.map_or_else(
            || "нет общей шкалы времени".into(),
            |t| format!("{}.{:06} с", t / 1_000_000, t % 1_000_000),
        );
        let tagged = |direction| {
            self.frames
                .iter()
                .filter(|r| r.status == Status::Valid && r.direction == direction && !r.inferred)
                .count()
        };
        let mut text = format!(
            "{}\nИсточник: {}\nИнтервал между первым и последним чтением: {duration}\n\
             Байт: {}\nКадров с верной CRC: {}\nTX: {}\nRX: {}\n\
             Направление из записи: TX {}, RX {}\nНаправление по адресам: {}\n\
             Конфликт направлений: {}\nCRC: {}\nОбрывы: {}\n\
             Ошибки экранирования: {}\nБайт вне кадров: {}\n",
            self.quality(),
            self.source,
            self.bytes,
            self.valid,
            self.tx,
            self.rx,
            tagged(Direction::Tx),
            tagged(Direction::Rx),
            self.inferred,
            self.mismatches,
            self.crc,
            self.partial,
            self.escape,
            self.noise
        );
        if self.omitted > 0 {
            text.push_str(&format!(
                "Записей не показано: {}. Байты сохранены полностью.\n",
                self.omitted
            ));
        }
        for series in &self.counters {
            text.push('\n');
            text.push_str(&series.summary());
        }
        text
    }

    /// Too many records must not make a recording impossible to save or open.
    fn add(&mut self, record: Record) {
        match record.status {
            Status::Valid => {
                self.valid += 1;
                self.tx += usize::from(record.direction == Direction::Tx);
                self.rx += usize::from(record.direction == Direction::Rx);
                self.inferred += usize::from(record.inferred);
                self.mismatches += usize::from(record.mismatch);
            }
            Status::Crc => self.crc += 1,
            Status::Partial => self.partial += 1,
            Status::Escape => self.escape += 1,
            Status::Noise => self.noise += record.bytes.len(),
        }
        if self.frames.len() < MAX_CHUNKS {
            self.frames.push(record);
        } else {
            self.omitted += 1;
        }
    }
}

fn describe(record: &mut Record, p: Packet) {
    record.seq = Some(p.seq);
    record.from = Some(p.from);
    record.to = Some(p.to);
    let expected = match (p.from, p.to) {
        (HOST, STATION) => Direction::Tx,
        (STATION, HOST) => Direction::Rx,
        _ => Direction::Unknown,
    };
    if expected != Direction::Unknown {
        if record.direction == Direction::Unknown {
            record.inferred = true;
            record.direction = expected;
        } else {
            record.mismatch = record.direction != expected;
        }
    }
    let size = p.payload.len();
    let (label, detail) = match (expected, p.payload.first(), size) {
        (Direction::Tx, Some(1), 5) => ("Запрос", "Запрос показаний"),
        (Direction::Tx, Some(0), 5) => ("Подтверждение", "Подтверждение от ПК"),
        (Direction::Rx, Some(1), 31) => ("Показания", "Мгновенные значения, 9 аналоговых входов"),
        (Direction::Rx, Some(1), 29) => ("Показания", "Мгновенные значения, 8 аналоговых входов"),
        (Direction::Rx, Some(0x80), 19) => ("Счётчики", "Четыре накопительных счётчика"),
        (Direction::Rx, Some(0x80), 25) => (
            "Счётчики + 6",
            "Счётчики и 6 дополнительных байтов без расшифровки",
        ),
        (Direction::Unknown, _, _) => ("Другой адрес", "Неизвестная пара адресов"),
        _ => ("Другой блок", "Неизвестный тип или длина блока"),
    };
    record.label = label.into();
    record.detail = format!("{detail} · блок {size} Б");
    if record.mismatch {
        record
            .detail
            .push_str(" · направление расходится с адресами");
    } else if record.inferred {
        record.detail.push_str(" · направление по адресам");
    }
}

#[derive(Default)]
struct Pending {
    decoder: Stream,
    bytes: Vec<u8>,
    ranges: Vec<Range<usize>>,
    at_us: Option<u64>,
}

impl Pending {
    // Limit a single hex preview even if the whole input is noise.
    const PREVIEW: usize = 512;

    fn append(&mut self, b: u8, pos: usize, time: Option<u64>) {
        if self.bytes.is_empty() {
            self.at_us = time;
        }
        match self.ranges.last_mut() {
            Some(r) if r.end == pos => r.end += 1,
            _ => self.ranges.push(pos..pos + 1),
        }
        self.bytes.push(b);
    }

    fn finish(
        &mut self,
        out: &mut Analysis,
        direction: Direction,
        result: Option<Result<Packet, Fault>>,
    ) {
        if self.bytes.is_empty() {
            return;
        }
        let (status, label, detail) = match &result {
            Some(Ok(_)) => (Status::Valid, "", ""),
            Some(Err(Fault::Crc)) => (Status::Crc, "Ошибка CRC", "Контрольная сумма не совпадает"),
            Some(Err(Fault::Escape)) => (
                Status::Escape,
                "Экранирование",
                "Ошибочная escape-последовательность",
            ),
            Some(Err(Fault::Partial)) => (Status::Partial, "Обрыв кадра", "Получен неполный кадр"),
            None => (Status::Noise, "Вне кадра", "Байты вне границ кадра"),
        };
        let pending = std::mem::take(self);
        let mut record = Record {
            direction,
            inferred: false,
            mismatch: false,
            at_us: pending.at_us,
            seq: None,
            from: None,
            to: None,
            status,
            label: label.into(),
            detail: detail.into(),
            bytes: pending.bytes,
            offset: pending.ranges[0].start,
            ranges: pending.ranges,
        };
        if let Some(Ok(p)) = result {
            describe(&mut record, p);
        }
        out.add(record);
    }

    fn close(&mut self, out: &mut Analysis, direction: Direction) {
        let partial = self.bytes.first() == Some(&START);
        self.finish(out, direction, partial.then_some(Err(Fault::Partial)));
    }

    fn wire(&mut self, out: &mut Analysis, c: &Chunk) {
        for (i, &byte) in c.bytes.iter().enumerate() {
            if byte == START && !self.bytes.is_empty() {
                self.close(out, c.direction);
            }
            self.append(byte, out.bytes + i, c.at_us);
            if let Some(result) = self.decoder.push(byte) {
                self.finish(out, c.direction, Some(result));
            } else if self.bytes.len() == Self::PREVIEW && self.bytes[0] != START {
                self.finish(out, c.direction, None);
            }
        }
    }

    fn journal(&mut self, out: &mut Analysis, c: &Chunk) {
        // otlm prints bytes after unescaping and may print one stale byte.
        // Never join log lines or pass an unescaped payload through Stream.
        let len = if c.bytes.first() == Some(&START) {
            c.bytes
                .get(4)
                .map_or(c.bytes.len(), |n| usize::from(*n) + 7)
        } else {
            0
        };
        let (body, extra) = c.bytes.split_at(len.min(c.bytes.len()));
        for (i, &b) in body.iter().enumerate() {
            self.append(b, out.bytes + i, c.at_us);
        }
        self.finish(out, c.direction, Some(journal_packet(body)));
        for (i, &b) in extra.iter().enumerate() {
            self.append(b, out.bytes + body.len() + i, c.at_us);
            if self.bytes.len() == Self::PREVIEW {
                self.finish(out, c.direction, None);
            }
        }
        self.finish(out, c.direction, None);
    }
}

/// Decoder for one session. Pass the same initially empty `Analysis` to each
/// call. An error is terminal and means that the recording exceeds the archive limits.
pub struct StreamAnalyzer {
    origin: Origin,
    streams: [Pending; 3],
    chunks: usize,
    first_us: Option<u64>,
}

impl StreamAnalyzer {
    pub fn new(origin: Origin) -> Self {
        Self {
            origin,
            streams: Default::default(),
            chunks: 0,
            first_us: None,
        }
    }

    fn source(&self) -> &'static str {
        match self.origin {
            Origin::Emulator => "Эмулятор ЭЛЕС-320, синтетическое время",
            Origin::Dom2000 => "Журнал DOM2000, записи после снятия экранирования",
            Origin::Serial => "Запись последовательного порта",
            Origin::Raw => "Двоичная запись",
            Origin::Hex => "Файл HEX",
        }
    }

    fn index(direction: Direction) -> usize {
        match direction {
            Direction::Tx => 0,
            Direction::Rx => 1,
            Direction::Unknown => 2,
        }
    }

    /// Bytes not yet assigned to a record, by original direction (before inference).
    pub fn pending(&self, direction: Direction) -> &[u8] {
        &self.streams[Self::index(direction)].bytes
    }

    /// Append completed records only. An unfinished packet may span many reads.
    pub fn push(&mut self, out: &mut Analysis, c: &Chunk) -> Result<(), String> {
        if self.chunks == MAX_CHUNKS {
            return Err("Слишком много фрагментов записи".into());
        }
        if out.bytes.saturating_add(c.bytes.len()) > MAX_BYTES {
            return Err("Запись превышает 16 МиБ".into());
        }
        if self.chunks == 0 {
            self.first_us = c.at_us;
            out.source = self.source();
        }
        let pending = &mut self.streams[Self::index(c.direction)];
        if self.origin == Origin::Dom2000 {
            pending.journal(out, c);
        } else {
            pending.wire(out, c);
        }
        self.chunks += 1;
        out.bytes += c.bytes.len();
        out.duration_us = self.first_us.and_then(|t| c.at_us?.checked_sub(t));
        Ok(())
    }

    /// Flush trailing noise and truncated packets and restore start-offset order
    /// if packets from different directions completed out of sequence.
    pub fn finish(mut self, out: &mut Analysis) {
        out.source = self.source();
        for direction in [Direction::Tx, Direction::Rx, Direction::Unknown] {
            self.streams[Self::index(direction)].close(out, direction);
        }
        out.frames.sort_unstable_by_key(|r| r.offset);
    }
}

pub fn analyze(session: &Session) -> Result<Analysis, String> {
    if session.chunks.len() > MAX_CHUNKS {
        return Err("Слишком много фрагментов записи".into());
    }
    let mut analyzer = StreamAnalyzer::new(session.settings.origin);
    let mut out = Analysis::default();
    for c in &session.chunks {
        analyzer.push(&mut out, c)?;
    }
    analyzer.finish(&mut out);
    out.counters = counters::collect(session);
    Ok(out)
}

pub fn demo(profile: char, cycles: u32, fault_every: Option<u32>) -> Result<Session, String> {
    let source = match profile.to_ascii_uppercase() {
        'A' => Source::A,
        'B' => Source::B,
        _ => return Err("Профиль эмулятора должен быть A или B".into()),
    };
    if !(1..=10_000).contains(&cycles) || fault_every == Some(0) {
        return Err("Задайте 1–10 000 циклов и положительный период ошибок".into());
    }
    let mut settings = Settings::new(Origin::Emulator);
    settings.profile = Some(format!("{source:?}"));
    settings.baud = Some(28_800);
    settings.format = Some("8N2".into());
    settings
        .notes
        .push("Программный эмулятор ЭЛЕС-320. Время синтетическое, обмен без порта.".into());
    let mut session = Session {
        settings,
        ..Session::default()
    };
    for (i, (request, reply)) in emulated_rounds(source, fault_every)
        .take(cycles as usize)
        .enumerate()
    {
        let at = i as u64 * 20_000_000;
        session.chunks.push(Chunk {
            at_us: Some(at),
            direction: Direction::Tx,
            bytes: request,
        });
        session.chunks.push(Chunk {
            at_us: Some(at + 40_000),
            direction: Direction::Rx,
            bytes: reply,
        });
    }
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::{Rx, Tx, Unknown};

    // Independent wire vectors used in the collector's reference tests.
    const ESCAPED: [u8; 10] = [0xaa, 0x12, 0x1a, 0, 2, 1, 0x55, 1, 0x80, 0xac];
    const POLL: [u8; 12] = [0xaa, 0x1a, 0x12, 0, 5, 1, 0, 0, 3, 9, 0xa6, 0x6a];

    fn chunk(direction: Direction, bytes: &[u8]) -> Chunk {
        Chunk {
            at_us: None,
            direction,
            bytes: bytes.to_vec(),
        }
    }

    fn from_chunks(chunks: Vec<Chunk>) -> Analysis {
        analyze(&Session {
            chunks,
            ..Session::default()
        })
        .unwrap()
    }

    #[test]
    fn demo_matches_both_profiles_wrap_and_fault_recovery() {
        for profile in ['A', 'B'] {
            let session = demo(profile, 257, Some(4)).unwrap();
            let a = analyze(&session).unwrap();
            assert_eq!(a.frames.len(), 3 * 257);
            assert_eq!((a.tx, a.rx, a.crc, a.errors()), (257, 514 - 64, 64, 64));
            assert_eq!(a.frames[3 * 256].seq, Some(0));
            assert_eq!(a.frames[10].status, Status::Crc);
            assert_eq!(a.frames[11].label, "Счётчики");
            assert!(a.frames[1].detail.contains(if profile == 'A' {
                "9 аналоговых"
            } else {
                "8 аналоговых"
            }));
            assert_eq!(a.duration_us, Some(256 * 20_000_000 + 40_000));
            assert_eq!(a.inferred + a.mismatches + a.noise, 0);
        }
        assert!(demo('A', 0, None).is_err());
        assert!(demo('B', 1, Some(0)).is_err());
        assert!(demo('C', 1, None).is_err());
    }

    #[test]
    fn split_escape_across_interleaved_read_directions() {
        let mut live = StreamAnalyzer::new(Origin::Serial);
        let mut a = Analysis::default();
        let first = Chunk {
            at_us: Some(11),
            ..chunk(Rx, &ESCAPED[..7])
        };
        live.push(&mut a, &first).unwrap();
        assert_eq!(live.pending(Rx), &ESCAPED[..7]);
        assert_eq!(a.duration_us, Some(0));
        assert_eq!(a.bytes, 7);
        assert!(a.frames.is_empty());
        live.push(&mut a, &chunk(Tx, &POLL)).unwrap();
        assert_eq!(a.frames.len(), 1);
        assert_eq!(a.frames[0].direction, Tx);
        assert_eq!(live.pending(Rx), &ESCAPED[..7]);
        live.push(&mut a, &chunk(Rx, &ESCAPED[7..])).unwrap();
        assert!(live.pending(Rx).is_empty());
        assert_eq!(a.frames[1].direction, Rx);
        live.finish(&mut a);
        assert_eq!((a.valid, a.tx, a.rx), (2, 1, 1));
        assert_eq!(a.frames[0].at_us, Some(11));
        assert_eq!(a.frames[0].bytes, ESCAPED);
        assert_eq!(a.frames[0].ranges, [0..7, 19..22]);
        assert_eq!(a.frames[1].offset, 7);
        assert_eq!(a.frames[1].bytes, POLL);
        assert_eq!(a.duration_us, None);
        assert!(a.summary().contains("Направление из записи: TX 1, RX 1"));
        assert_eq!(a.quality(), "Оба направления");
    }

    #[test]
    fn one_byte_reads_match_whole_demo_and_faults_without_replaying() {
        for profile in ['A', 'B'] {
            let session = demo(profile, 12, Some(4)).unwrap();
            let mut live = StreamAnalyzer::new(session.settings.origin);
            let mut a = Analysis::default();
            for c in &session.chunks {
                for byte in c.bytes.chunks(1) {
                    let part = Chunk {
                        at_us: c.at_us,
                        ..chunk(c.direction, byte)
                    };
                    live.push(&mut a, &part).unwrap();
                }
                assert_eq!(a.duration_us, c.at_us);
                assert_eq!(a.partial, 0);
            }
            assert_eq!((a.tx, a.rx, a.crc), (12, 21, 3));
            let whole = analyze(&session).unwrap();
            assert_eq!(a, whole);
            live.finish(&mut a);
            assert_eq!(a, whole);
        }
    }

    #[test]
    fn truncation_needs_a_new_start_or_end_of_stream() {
        let mut live = StreamAnalyzer::new(Origin::Serial);
        let mut a = Analysis::default();
        live.push(&mut a, &chunk(Unknown, &[0xaa, 0x55])).unwrap();
        assert_eq!(a.partial, 0);
        live.push(&mut a, &chunk(Unknown, &[0xaa, 2])).unwrap();
        assert_eq!(a.partial, 1);
        assert_eq!(live.pending(Unknown), &[0xaa, 2]);
        live.finish(&mut a);
        assert_eq!(a.partial, 2);
        assert_eq!(a.frames[1].offset, 2);
    }

    #[test]
    fn live_limits_are_checked_before_accepting_a_read() {
        let mut live = StreamAnalyzer::new(Origin::Serial);
        let mut a = Analysis::default();
        live.chunks = MAX_CHUNKS - 1;
        live.push(&mut a, &chunk(Rx, &POLL)).unwrap();
        assert!(live.push(&mut a, &chunk(Rx, &POLL)).is_err());
        assert_eq!(a.bytes, POLL.len());

        let mut live = StreamAnalyzer::new(Origin::Serial);
        a.bytes = MAX_BYTES - 1;
        live.push(&mut a, &chunk(Unknown, &[0xaa])).unwrap();
        assert!(live.push(&mut a, &chunk(Unknown, &[0x55])).is_err());
        assert_eq!(a.bytes, MAX_BYTES);
        assert_eq!(live.pending(Unknown), &[0xaa]);
    }

    #[test]
    fn malformed_stream_retains_every_original_byte_without_fabricated_metadata() {
        let mut bytes = vec![3; 600];
        bytes.extend([0xaa, 0x55, 0x99, 0xaa, 0x33]);
        bytes.extend(POLL);
        bytes.extend(ESCAPED);
        *bytes.last_mut().unwrap() ^= 1;
        bytes.extend([0xaa, 0x55]);
        let a = from_chunks(bytes.chunks(1).map(|p| chunk(Unknown, p)).collect());
        assert_eq!((a.tx, a.rx, a.inferred), (1, 0, 1));
        assert!(a.summary().contains("Направление из записи: TX 0, RX 0"));
        assert_eq!((a.partial, a.escape, a.crc, a.noise), (2, 1, 1, 600));
        assert_eq!(a.duration_us, None);
        let mut recovered = Vec::new();
        for r in &a.frames {
            if r.status != Status::Valid {
                assert_eq!((r.direction, r.seq, r.inferred), (Unknown, None, false));
            }
            recovered.extend_from_slice(&r.bytes);
        }
        assert_eq!(recovered, bytes);
    }

    #[test]
    fn declared_direction_is_not_overwritten_on_conflict() {
        let a = from_chunks(vec![chunk(Rx, &POLL)]);
        assert_eq!((a.mismatches, a.inferred, a.rx), (1, 0, 1));
        assert_eq!(a.frames[0].direction, Rx);
        assert!(a.frames[0].mismatch);
    }

    #[test]
    fn dom_rows_keep_unescaped_start_and_tail_and_never_join_lines() {
        let bytes = [0xaa, 0x12, 0x1a, 0, 2, 1, 0xaa, 0x80, 0xac, 0xff];
        let a = analyze(&Session {
            settings: Settings::new(Origin::Dom2000),
            chunks: vec![
                chunk(Rx, &bytes),
                chunk(Rx, &[0xaa, 1]),
                chunk(Rx, &[0xaa, 2]),
            ],
            logs: vec![],
        })
        .unwrap();
        assert_eq!((a.rx, a.partial, a.noise), (1, 2, 1));
        assert_eq!(a.frames[0].bytes, bytes[..9]);
        assert_eq!(a.frames[1].bytes, [0xff]);
    }

    #[test]
    fn no_data_and_pathological_record_counts_are_bounded() {
        assert_eq!(from_chunks(vec![]).quality(), "Нет данных обмена");
        let too_many = Session {
            chunks: vec![chunk(Unknown, &vec![0xaa; MAX_CHUNKS + 1])],
            ..Session::default()
        };
        // The excess is counted, not refused. Otherwise it could not be saved.
        let a = analyze(&too_many).unwrap();
        assert_eq!((a.frames.len(), a.omitted), (MAX_CHUNKS, 1));
        assert_eq!((a.bytes, a.partial), (MAX_CHUNKS + 1, MAX_CHUNKS + 1));
        assert!(a.summary().contains("Записей не показано: 1"));
    }
}
