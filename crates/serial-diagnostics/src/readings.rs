//! Explain only the selected/visible frames. Keep the archived wire bytes intact.
use crate::{Direction, Origin, Record, Settings, Status};
use eshkakon_collector::{
    diagnostics::{ESC, HOST, Packet, START, STATION, Stream, journal_packet},
    measure::{self, Measurement},
};
use eshkakon_telemetry::{
    Channel, Source,
    Source::{A, B},
};

use std::ops::Range;

#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub value: String,
    /// Integer read from the payload before applying any calibration.
    pub raw: Option<u32>,
    /// Unescaped payload bytes, in packet order (not a range into the wire HEX).
    pub bytes: Vec<u8>,
    /// Half-open range in Record::bytes, including any escape markers.
    pub wire: Range<usize>,
}

// Map payload offsets to boundaries in a verified record. Both the four bytes
// following START and the payload may contain escapes. Journal bytes never do.
struct Payload<'a> {
    bytes: &'a [u8],
    offsets: Vec<usize>,
}

impl<'a> Payload<'a> {
    fn new(bytes: &'a [u8], record: &Record, origin: Origin) -> Self {
        const HEADER: usize = 5;
        let mut offsets = Vec::with_capacity(bytes.len() + 1);
        let mut pos = 0;
        for i in 0..HEADER + bytes.len() {
            if i >= HEADER {
                offsets.push(pos);
            }
            let escaped = origin != Origin::Dom2000 && record.bytes[pos] == ESC;
            pos += 1 + usize::from(escaped);
        }
        offsets.push(pos);
        Self { bytes, offsets }
    }

    fn span(&self, range: Range<usize>) -> (&[u8], Range<usize>) {
        let wire = self.offsets[range.start]..self.offsets[range.end];
        (&self.bytes[range], wire)
    }
}

#[derive(Debug)]
pub struct Explanation {
    pub title: String,
    pub message: String,
    pub fields: Vec<Field>,
}

impl Explanation {
    fn new(title: &str, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            fields: Vec::new(),
        }
    }

    fn field(
        &mut self,
        name: impl Into<String>,
        value: impl Into<String>,
        raw: Option<u32>,
        (bytes, wire): (&[u8], Range<usize>),
    ) {
        self.fields.push(Field {
            name: name.into(),
            value: value.into(),
            raw,
            bytes: bytes.to_owned(),
            wire,
        });
    }
}

fn packet(record: &Record, origin: Origin) -> Option<Packet> {
    if origin == Origin::Dom2000 {
        return journal_packet(&record.bytes).ok();
    }
    let (last, prefix) = record.bytes.split_last()?;
    let mut stream = Stream::default();
    if prefix.first() != Some(&START) || prefix.iter().any(|&b| stream.push(b).is_some()) {
        return None;
    }
    stream.push(*last)?.ok()
}

/// A damaged frame never supplies a value, even if its length and type look familiar.
pub fn explain(record: &Record, settings: &Settings) -> Explanation {
    let reject = |message: &str| Explanation::new(&record.label, message);
    match record.status {
        Status::Crc => return reject("Байты не прошли проверку CRC. Показания пропущены."),
        Status::Partial => return reject("Получена только часть пакета."),
        Status::Escape => return reject("Ошибка в кодировании служебного байта."),
        Status::Noise => return reject("Эти байты не относятся к распознанному пакету."),
        Status::Valid if record.mismatch => {
            return Explanation::new(
                "Конфликт направлений",
                "Адреса в пакете расходятся с направлением записи.",
            );
        }
        Status::Valid => {}
    }
    let Some(p) = packet(record, settings.origin) else {
        return Explanation::new(
            "Ошибка проверки",
            "Не удалось подтвердить целостность пакета.",
        );
    };
    let payload = Payload::new(&p.payload, record, settings.origin);
    match (p.from, p.to, record.direction, payload.bytes) {
        (HOST, STATION, Direction::Tx, [1, 0, 0, 3, n @ (8 | 9)]) => {
            let mut out = Explanation::new(
                "Запрос показаний",
                "Компьютер запрашивает показания и счётчики.",
            );
            out.field("Команда", "Запрос", None, payload.span(0..1));
            out.field("Аналоговые входы", n.to_string(), None, payload.span(4..5));
            out
        }
        (HOST, STATION, Direction::Tx, [0, 0, 0, 3, 8 | 9]) => {
            Explanation::new("Подтверждение", "Компьютер подтверждает приём.")
        }
        (STATION, HOST, Direction::Rx, _) => measurements(&payload, settings),
        _ => Explanation::new(
            "Неизвестный пакет",
            "Назначение пакета пока не установлено.",
        ),
    }
}

fn value(v: f64, decimals: usize, unit: &str) -> String {
    format!("{v:.decimals$} {unit}").replace('.', ",")
}

fn measurements(payload: &Payload, settings: &Settings) -> Explanation {
    let bytes = payload.bytes;
    let source = match settings.profile.as_deref() {
        Some("A") => Some(A),
        Some("B") => Some(B),
        None => None,
        Some(_) => {
            return Explanation::new("Другой профиль", "В записи указан неизвестный профиль.");
        }
    };
    let shape = match (bytes.first(), bytes.len()) {
        (Some(1), 31) => Some(A),
        (Some(1), 29) => Some(B),
        (Some(0x80), 19 | 25) => None,
        _ => return Explanation::new("Другой блок", "Этот тип или размер ответа пока неизвестен."),
    };
    if source.is_some() && shape.is_some() && source != shape {
        return Explanation::new(
            "Другой профиль",
            "Длина ответа не соответствует профилю записи.",
        );
    }
    // Both counter layouts share four identical words. With no profile,
    // use only the raw counts and discard the profile-specific conversion.
    let profile = source.or(shape).unwrap_or(A);
    match measure::decode(profile, bytes) {
        Ok(Measurement::Instant(m)) => instant(&m, payload, profile, settings),
        Ok(Measurement::Counters(c)) => counters(&c, payload, source),
        Err(e) => Explanation::new("Ошибка разбора", e),
    }
}

fn instant(
    m: &measure::Instant,
    payload: &Payload,
    profile: Source,
    settings: &Settings,
) -> Explanation {
    let rate = value(m.flows[0], 1, "м³/ч");
    let mut message = match profile {
        A => format!("Через задвижку 22 проходит {rate}."),
        B => format!("Расход по трубе Ø 600 составляет {rate}."),
    };
    if settings.profile.is_none() {
        message.push_str(&format!(" Профиль {profile:?} предполагается по длине."));
    }
    let mut out = Explanation::new("Текущие показания", message);
    for (i, flow) in m.flows.iter().enumerate() {
        let ch = Channel::Flow(profile, i as u8 + 1);
        out.field(
            ch.name(),
            value(*flow, 1, ch.unit()),
            Some(m.raw_flows[i].into()),
            payload.span(5 + i * 2..7 + i * 2),
        );
    }
    for (i, raw) in m.raw_analog.into_iter().flatten().enumerate() {
        let field = payload.span(13 + i * 2..15 + i * 2);
        if let (Some(ch), Some(scaled)) = (analog(profile, i + 1), m.analog[i]) {
            let name = match ch {
                Channel::Section(3) if settings.origin != Origin::Emulator => "Отсек 3 (шкала?)",
                _ => ch.name(),
            };
            out.field(
                name,
                value(scaled, ch.decimals(), ch.unit()),
                Some(raw.into()),
                field,
            );
        } else {
            out.field(
                format!("D{} · код", i + 1),
                raw.to_string(),
                Some(raw.into()),
                field,
            );
        }
    }
    let active = m
        .washing
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(|(i, _)| (i + 1).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    out.field(
        "Промывка фильтров",
        if active.is_empty() {
            "Нет".into()
        } else {
            active
        },
        None,
        payload.span(3..5),
    );
    let overflow = match m.overflow {
        [false, false] => "Нет",
        [true, false] => "РЧВ 1000",
        [false, true] => "РЧВ 300",
        [true, true] => "Оба РЧВ",
    };
    out.field("Перелив", overflow, None, payload.span(3..4));
    out
}

fn counters(c: &measure::Counters, payload: &Payload, source: Option<Source>) -> Explanation {
    let message = if let Some(profile) = source {
        format!(
            "{} · на счётчике {}",
            Channel::Flow(profile, 1).name(),
            value(c.volumes[0], 2, "м³")
        )
    } else {
        format!(
            "Счётчик 1 передал {}. Для перевода в м³ нужен профиль.",
            c.raw[0]
        )
    };
    let mut out = Explanation::new("Показания счётчиков", message);
    for (i, count) in c.raw.iter().enumerate() {
        let field = payload.span(3 + i * 4..7 + i * 4);
        if let Some(s) = source {
            out.field(
                Channel::Flow(s, i as u8 + 1).name(),
                value(c.volumes[i], 2, "м³"),
                Some(*count),
                field,
            );
        } else {
            out.field(
                format!("Счётчик {}", i + 1),
                count.to_string(),
                Some(*count),
                field,
            );
        }
    }
    if payload.bytes.len() > 19 {
        out.field(
            "Доп. байты",
            "Неизвестно",
            None,
            payload.span(19..payload.bytes.len()),
        );
    }
    out
}

// One-based PRI order. D3 elevation needs verification, A·D9 lacks a scale.
// Do not guess the meaning of channels omitted from the combined diagram.
fn analog(source: Source, input: usize) -> Option<Channel> {
    use Channel::*;
    Some(match (source, input) {
        (A, 1) => Uglovoy,
        (A, 2) => Tank1000,
        (A, 4) => Tank300,
        (A, 5..=8) => Section([3, 4, 1, 2][input - 5]),
        (B, 5) => AirTemp,
        (B, 6) => WaterTemp,
        (B, 7) => TurbidityIn,
        (B, 8) => TurbidityOut,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Session, analyze, demo};

    fn frames(session: &Session) -> Vec<Record> {
        analyze(session).unwrap().frames
    }

    #[test]
    fn actual_wire_bytes_and_units_match_the_two_emulated_profiles() {
        for (profile, inputs, rate, count, volume) in [
            ('A', 9, 316_u16, 406320_u32, "564,33 м³"),
            ('B', 8, 300, 406000, "406,00 м³"),
        ] {
            let session = demo(profile, 1, None).unwrap();
            let rows = frames(&session);
            let explain_at = |i: usize| explain(&rows[i], &session.settings);
            assert_eq!(explain_at(0).fields[1].bytes, [inputs]);
            assert_eq!(explain_at(0).fields[1].raw, None);
            let current = explain_at(1);
            let flow = &current.fields[0];
            assert_eq!(flow.bytes, rate.to_le_bytes());
            assert_eq!(flow.raw, Some(rate.into()));
            let level = &current.fields[4];
            assert_eq!(
                level.raw,
                Some(u16::from_le_bytes([level.bytes[0], level.bytes[1]]).into())
            );
            assert!(current.message.contains(&flow.value));
            let (name, value) = if profile == 'A' {
                ("Отсек 3", "2,9 м")
            } else {
                ("Температура воды", "7,0 °C")
            };
            assert!(
                current
                    .fields
                    .iter()
                    .any(|f| f.name == name && f.value == value)
            );
            let wash = &current.fields[current.fields.len() - 2];
            assert_eq!(wash.bytes, [0xff, 0xfe]);
            assert_eq!(wash.value, "1");
            assert_eq!(wash.raw, None);
            let totals = explain_at(2);
            assert_eq!(totals.fields[0].bytes, count.to_le_bytes());
            assert_eq!(totals.fields[0].raw, Some(count));
            assert_eq!(totals.fields[0].value, volume);
            assert!(totals.message.contains(volume));
        }
    }

    #[test]
    fn no_profile_never_assumes_a_counter_scale_and_conflicts_are_rejected() {
        let session = demo('B', 1, None).unwrap();
        let rows = frames(&session);
        let mut settings = Settings::new(Origin::Serial);
        assert!(explain(&rows[1], &settings).message.contains("Профиль B"));
        assert_eq!(explain(&rows[2], &settings).fields[0].value, "406000");
        settings.profile = Some("A".into());
        assert!(explain(&rows[1], &settings).fields.is_empty());
    }

    #[test]
    fn escaped_wire_and_unescaped_journal_yield_identical_fields() {
        // Independent extended counter vector, CRC computed with binascii.crc_hqx.
        let mut bytes = vec![
            0xaa, 0x12, 0x1a, 3, 25, 0x80, 0xff, 0xff, 0xaa, 0x55, 0xbb, 0xcc,
        ];
        bytes.extend([0; 12]);
        bytes.extend([0, 1, 2, 3, 4, 5, 0x77, 5]);
        for origin in [Origin::Dom2000, Origin::Raw] {
            if origin == Origin::Raw {
                bytes.splice(8..12, [0x55, 1, 0x55, 2, 0x55, 3, 0x55, 4]);
            }
            let session = Session {
                settings: Settings::new(origin),
                chunks: vec![crate::Chunk {
                    direction: Direction::Rx,
                    at_us: None,
                    bytes: bytes.clone(),
                }],
                logs: vec![],
            };
            let rows = frames(&session);
            let out = explain(&rows[0], &session.settings);
            assert_eq!(out.fields[0].bytes, [0xaa, 0x55, 0xbb, 0xcc]);
            assert_eq!(out.fields[0].raw, Some(0xccbb55aa));
            assert_eq!(out.fields[4].bytes, [0, 1, 2, 3, 4, 5]);
            assert_eq!(out.fields[4].raw, None);
            let end = if origin == Origin::Raw { 16 } else { 12 };
            assert_eq!(out.fields[0].wire, 8..end);
            assert_eq!(out.fields[4].wire, end + 12..end + 18);
            // Three identical zero counts must highlight different spans.
            for i in 0..3 {
                let field = &out.fields[1 + i];
                assert_eq!(field.bytes, [0; 4]);
                assert_eq!(field.wire, end + 4 * i..end + 4 * i + 4);
                assert_eq!(rows[0].bytes[field.wire.clone()], field.bytes);
            }
        }
    }

    #[test]
    fn escaped_sequence_byte_shifts_request_and_response_fields() {
        let session = demo('A', 0x56, None).unwrap();
        let rows = frames(&session);
        for (seq, shift) in [(0x54, 0), (0x55, 1)] {
            let tx = explain(&rows[seq * 3], &session.settings);
            assert_eq!(tx.fields[0].wire, 5 + shift..6 + shift);
            assert_eq!(tx.fields[1].wire, 9 + shift..10 + shift);
            let rx = explain(&rows[seq * 3 + 1], &session.settings);
            assert_eq!(rx.fields[0].wire, 10 + shift..12 + shift);
        }
    }

    #[test]
    fn corrupted_and_misdirected_frames_never_supply_readings() {
        let mut session = demo('A', 2, Some(2)).unwrap();
        session.chunks[1].direction = Direction::Tx;
        let mut rows = frames(&session);
        assert!(rows[1].mismatch);
        assert!(explain(&rows[1], &session.settings).fields.is_empty());
        assert_eq!(rows[4].status, Status::Crc);
        assert!(explain(&rows[4], &session.settings).fields.is_empty());
        rows[4].status = Status::Valid;
        assert!(explain(&rows[4], &session.settings).fields.is_empty());
        assert_eq!(explain(&rows[5], &session.settings).fields.len(), 4);
    }
}
