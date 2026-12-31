//! Adapters only. Keep the decoded DOM log representation distinct from wire bytes.
use super::{
    Chunk, Direction, Fallible, Files, LogFile, MAX_BYTES, MAX_CHUNKS, Origin, Session, Settings,
    take, validate,
};
use chrono::NaiveDateTime;

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for token in s.split_ascii_whitespace() {
        let token = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
            .unwrap_or(token);
        if token.is_empty()
            || !token.len().is_multiple_of(2)
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        for pair in token.as_bytes().as_chunks::<2>().0 {
            bytes.push(u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?);
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

pub(super) fn hex(bytes: &[u8]) -> Fallible<Session> {
    let text = std::str::from_utf8(bytes)?.trim_start_matches('\u{feff}');
    let mut session = Session {
        settings: Settings::new(Origin::Hex),
        ..Session::default()
    };
    let mut untagged = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let error = || format!("Неверная запись HEX в строке {}.", n + 1);
        let mut words = line.split_ascii_whitespace();
        let first = words.next().ok_or_else(error)?;
        let direction = match words.next() {
            Some("TX") => Direction::Tx,
            Some("RX") => Direction::Rx,
            _ => Direction::Unknown,
        };
        if direction == Direction::Unknown {
            if !session.chunks.is_empty() {
                return Err(error().into());
            }
            untagged.extend(decode_hex(line).ok_or_else(error)?);
        } else {
            if !untagged.is_empty() {
                return Err(error().into());
            }
            if session.chunks.len() >= MAX_CHUNKS {
                return Err("Слишком много строк HEX.".into());
            }
            let at_us = first.parse().map_err(|_| error())?;
            let payload = line[first.len()..].trim_start();
            let bytes = decode_hex(&payload[2..]).ok_or_else(error)?;
            session.chunks.push(Chunk {
                at_us: Some(at_us),
                direction,
                bytes,
            });
        }
    }
    if !untagged.is_empty() {
        session.chunks.push(Chunk {
            at_us: None,
            direction: Direction::Unknown,
            bytes: untagged,
        });
    }
    validate(&session)?;
    Ok(session)
}

/// Only accept the local BAT's layout. Never treat arbitrary text members as logs.
pub(super) fn monthly(mut files: Files) -> Fallible<Session> {
    let manifest = take(&mut files, "manifest.txt")?;
    let text = std::str::from_utf8(&manifest)?.trim_start_matches('\u{feff}');
    if !text.starts_with("DOM2000 ") || files.is_empty() {
        return Err("Ожидается ZIP сеанса или журналов DOM2000.".into());
    }
    let mut logs: Vec<LogFile> = Vec::new();
    let mut copies = Vec::new();
    for (path, bytes) in files {
        let parts: Vec<_> = path.split('/').collect();
        let [source, year, name] = parts.as_slice() else {
            return Err("Неверная структура каталога DOM2000.".into());
        };
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !source.strip_prefix("source-").is_some_and(digits)
            || !digits(year)
            || year.len() != 4
            || !name.to_ascii_lowercase().ends_with(&format!("_{year}.txt"))
        {
            return Err("Неизвестный файл в архиве DOM2000.".into());
        }
        // The same month found twice would show each packet twice.
        let prefix = format!("{source}-");
        if logs
            .iter()
            .any(|log| log.name.starts_with(&prefix) && log.bytes == bytes)
        {
            copies.push(path);
            continue;
        }
        logs.push(LogFile {
            name: format!("{source}-{:04}.txt", logs.len() + 1),
            bytes,
        });
    }
    let mut session = dom(logs)?;
    for path in copies {
        session
            .settings
            .notes
            .push(format!("Точная копия другого журнала пропущена. {path}"));
    }
    if text.contains("SKIPPED") || !text.trim_end().ends_with("Skips: 0") {
        session
            .settings
            .notes
            .push("Проверьте пропуски в исходном manifest.txt.".into());
    }
    Ok(session)
}

fn marker(word: &str) -> bool {
    word == "!"
        || ["CRC1?(", "CRC2("].iter().any(|prefix| {
            word.strip_prefix(prefix)
                .and_then(|s| s.strip_suffix(')'))
                .is_some_and(|s| {
                    (1..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
                })
        })
}

pub(super) fn dom(logs: Vec<LogFile>) -> Fallible<Session> {
    let mut session = Session {
        settings: Settings::new(Origin::Dom2000),
        chunks: Vec::new(),
        logs,
    };
    let notes = &mut session.settings.notes;
    notes.push(
        "DOM2000 пишет обработанные ответы, без экранирования линии. Сохранены исходные TXT."
            .into(),
    );
    let mut start = None;
    let mut last = 0;
    let mut timed = session.logs.len() == 1;
    let mut malformed = 0;
    let mut room = MAX_BYTES;
    let mut omitted = 0;
    for log in &session.logs {
        let before = session.chunks.len();
        for raw in log.bytes.split(|b| *b == b'\n') {
            // Short ASCII debug rows in UTF-8 or Windows-1251 journals.
            if raw.len() > 4096 || !raw.iter().any(|b| matches!(b, b'!' | b'C')) {
                continue;
            }
            let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
            let line = std::str::from_utf8(raw)
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or_else(|_| encoding_rs::WINDOWS_1251.decode(raw).0);
            let mut fields = line.split_ascii_whitespace();
            let Some(first) = fields.next() else { continue };
            let stamp = if marker(first) {
                None
            } else {
                let Some(mut time) = fields.next() else {
                    continue;
                };
                // Delphi omits the time of day at exactly midnight.
                if marker(time) {
                    time = "0:00:00";
                } else if !fields.next().is_some_and(marker) {
                    continue;
                }
                let Ok(date) =
                    NaiveDateTime::parse_from_str(&format!("{first} {time}"), "%d.%m.%Y %H:%M:%S")
                else {
                    continue;
                };
                Some(date)
            };
            let mut packet = Vec::new();
            for pair in fields {
                if pair.len() != 2
                    || !pair.bytes().all(|c| c.is_ascii_hexdigit())
                    || packet.len() >= 263
                {
                    packet.clear();
                    break;
                }
                packet.push(u8::from_str_radix(pair, 16)?);
            }
            if packet.first() != Some(&0xaa) {
                malformed += 1;
                continue;
            }
            // A long journal must still open for its counters and messages.
            if session.chunks.len() >= MAX_CHUNKS || packet.len() > room {
                omitted += 1;
                continue;
            }
            room -= packet.len();
            let at_us = stamp.and_then(|t| {
                let since = t.signed_duration_since(*start.get_or_insert(t));
                u64::try_from(since.num_microseconds()?).ok()
            });
            if let Some(t) = at_us.filter(|&t| t >= last) {
                last = t;
            } else {
                timed = false;
            }
            session.chunks.push(Chunk {
                at_us,
                direction: Direction::Rx,
                bytes: packet,
            });
        }
        if session.logs.len() > 1 && session.chunks.len() > before {
            notes.push(format!(
                "{} — фрагменты {}–{}",
                log.name,
                before + 1,
                session.chunks.len()
            ));
        }
    }
    if !timed {
        for c in &mut session.chunks {
            c.at_us = None;
        }
        notes.push("Единой временной шкалы нет. Проверьте даты в исходных TXT.".into());
    }
    if malformed != 0 {
        notes.push(format!("Не разобрано строк отладки: {malformed}."));
    }
    if omitted != 0 {
        notes.push(format!(
            "Показано первых пакетов: {}. Пропущено из-за ограничения: {omitted}.",
            session.chunks.len()
        ));
    }
    if session.chunks.is_empty() {
        notes.push("Строк отладки связи с байтами не найдено.".into());
    }
    validate(&session)?;
    Ok(session)
}
