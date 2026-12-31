//! Versioned, self-contained files. Never extract paths from a ZIP onto the host.
mod import;
#[cfg(test)]
mod tests;

use crate::{
    Chunk, Direction, LogFile, MAX_BYTES, MAX_CHUNKS, MAX_JOURNALS, Origin, Session, Settings,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

type Fallible<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Files = BTreeMap<String, Vec<u8>>;
const KIND: &str = "eshkakon.serial-diagnostics";
const MAX_TEXT: usize = 256 * 1024;
const MAX_LOGS: usize = 512;
const MAX_EVENTS: usize = 12 * 1024 * 1024;
const MAX_ZIP: usize = MAX_JOURNALS / 2;
const MIB: usize = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    version: u32,
    bytes: usize,
    chunks: usize,
    logs: Vec<String>,
    sha256: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    at_us: Option<u64>,
    direction: Direction,
    offset: usize,
    length: usize,
}

/// Keep unknown time and direction explicit. A raw dump is not proof of RX.
pub fn load(path: &Path) -> Result<Session, String> {
    open(path).map_err(|e| format!("Не удалось открыть запись. {e}"))
}

fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn open(path: &Path) -> Fallible<Session> {
    if !path.is_file() {
        return Err("Выберите обычный файл.".into());
    }
    let mut file = File::open(path)?;
    let ext = extension(path);
    if ext == "part" {
        let session = crate::backup::read(&mut file)?;
        validate(&session)?;
        return Ok(session);
    }
    if ext == "zip" {
        let files = read_zip(file)?;
        if files.contains_key("manifest.json") {
            return restore(files);
        }
        return import::monthly(files);
    }
    let mut bytes = Vec::new();
    let limit = if ext == "txt" {
        MAX_JOURNALS
    } else {
        MAX_BYTES
    };
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(format!("Исходный файл больше {} МиБ.", limit / MIB).into());
    }
    match ext.as_str() {
        "raw" | "bin" => {
            let mut session = Session::default();
            if !bytes.is_empty() {
                session.chunks.push(Chunk {
                    at_us: None,
                    direction: Direction::Unknown,
                    bytes,
                });
            }
            Ok(session)
        }
        "hex" => import::hex(&bytes),
        "txt" => import::dom(vec![LogFile {
            name: "source-01-0001.txt".into(),
            bytes,
        }]),
        _ => Err("Поддерживаются ZIP, BIN, RAW, HEX, TXT и PART.".into()),
    }
}

fn validate(session: &Session) -> Fallible<()> {
    if session.chunks.len() > MAX_CHUNKS || session.logs.len() > MAX_LOGS {
        return Err("Допустимо до 100 000 фрагментов и 512 журналов.".into());
    }
    let mut budget = MAX_BYTES;
    let mut last = None;
    for chunk in &session.chunks {
        if chunk.bytes.is_empty() || chunk.bytes.len() > budget {
            return Err("Пустой фрагмент или превышен лимит данных 16 МиБ.".into());
        }
        budget -= chunk.bytes.len();
        if let Some(at) = chunk.at_us {
            if last.is_some_and(|t| t > at) {
                return Err("Время фрагментов уменьшается.".into());
            }
            last = Some(at);
        }
    }
    let mut logs = HashSet::new();
    budget = MAX_JOURNALS;
    for log in &session.logs {
        if !log.name.ends_with(".txt")
            || !safe_name(&format!("logs/{}", log.name))
            || log.name.contains('/')
            || !logs.insert(log.name.to_lowercase())
            || log.bytes.len() > budget
        {
            return Err(format!(
                "Проверьте имена журналов и их общий размер (до {} МиБ).",
                MAX_JOURNALS / MIB
            )
            .into());
        }
        budget -= log.bytes.len();
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut hex, "{byte:02x}").expect("writing to a String");
    }
    hex
}

/// Publish only a completed archive; never truncate an existing operator file.
pub fn save(path: &Path, session: &Session, summary: &str) -> Result<(), String> {
    write_archive(path, session, summary, MAX_ZIP as u64)
        .map_err(|e| format!("Не удалось сохранить сеанс. {e}"))
}

fn write_archive(path: &Path, session: &Session, summary: &str, max: u64) -> Fallible<()> {
    if extension(path) != "zip" {
        return Err("Укажите расширение .zip.".into());
    }
    validate(session)?;
    let settings = serde_json::to_vec_pretty(&session.settings)?;
    if settings.len() > MAX_TEXT || summary.len() > MAX_TEXT {
        return Err("Настройки или сводка больше 256 КиБ.".into());
    }
    let mut data = Vec::new();
    let mut events = Vec::new();
    for chunk in &session.chunks {
        let event = Event {
            at_us: chunk.at_us,
            direction: chunk.direction,
            offset: data.len(),
            length: chunk.bytes.len(),
        };
        serde_json::to_writer(&mut events, &event)?;
        events.push(b'\n');
        data.extend_from_slice(&chunk.bytes);
    }
    let mut manifest = Manifest {
        format: KIND.into(),
        version: 1,
        bytes: data.len(),
        chunks: session.chunks.len(),
        logs: session.logs.iter().map(|log| log.name.clone()).collect(),
        sha256: BTreeMap::new(),
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    let mut zip = ZipWriter::new(temp.as_file_mut());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut add = |name: &str, body: &[u8]| -> Fallible<()> {
        zip.start_file(name, options)?;
        zip.write_all(body)?;
        manifest.sha256.insert(name.into(), digest(body));
        Ok(())
    };
    add("settings.json", &settings)?;
    add("events.jsonl", &events)?;
    add("raw/data.bin", &data)?;
    add("summary.txt", summary.as_bytes())?;
    for log in &session.logs {
        add(&format!("logs/{}", log.name), &log.bytes)?;
    }
    let description = serde_json::to_vec_pretty(&manifest)?;
    if description.len() > MAX_TEXT {
        return Err("Манифест больше 256 КиБ.".into());
    }
    zip.start_file("manifest.json", options)?;
    zip.write_all(&description)?;
    let file = zip.finish()?;
    // Do not publish a file that `load` would refuse.
    if file.metadata()?.len() > max {
        return Err(format!(
            "Архив больше {} МиБ. Сохраняйте журналы частями.",
            max / MIB as u64
        )
        .into());
    }
    file.sync_all()?;
    temp.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            "Файл с таким именем уже есть. Он не изменён, выберите другое имя.".into()
        } else {
            Box::<dyn std::error::Error + Send + Sync>::from(e.error)
        }
    })?;
    Ok(())
}

fn safe_name(path: &str) -> bool {
    path.len() <= 240
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
}

fn read_zip(mut file: File) -> Fallible<Files> {
    // v1 and the BAT both write ordinary, single-volume ZIPs without a comment.
    // zip indexes entries by name, so compare against the original entry count
    // to detect exact duplicates before accepting a session.
    let mut end = [0; 22];
    let len = file.metadata()?.len();
    if len > MAX_ZIP as u64 || len < end.len() as u64 {
        return Err(format!("Повреждённый ZIP или размер больше {} МиБ.", MAX_ZIP / MIB).into());
    }
    file.seek(SeekFrom::End(-22))?;
    file.read_exact(&mut end)?;
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    if &end[..8] != b"PK\x05\x06\0\0\0\0"
        || end[8..10] != end[10..12]
        || end[20..] != [0, 0]
        || count > MAX_LOGS + 5
    {
        return Err("Неподдерживаемая структура ZIP или слишком много файлов.".into());
    }
    let mut zip = ZipArchive::new(file)?;
    if zip.len() != count || zip.has_overlapping_files()? {
        return Err("Повторяющиеся или пересекающиеся записи ZIP.".into());
    }
    let mut files = Files::new();
    let mut names = HashSet::new();
    let mut budget = MAX_JOURNALS;
    for i in 0..count {
        let entry = zip.by_index(i)?;
        let name = entry.name().to_owned();
        if !entry.is_file() || !safe_name(&name) || !names.insert(name.to_lowercase()) {
            return Err("Недопустимое или повторяющееся имя файла в ZIP.".into());
        }
        let max = match name.as_str() {
            "raw/data.bin" => MAX_BYTES,
            "events.jsonl" => MAX_EVENTS,
            "settings.json" | "manifest.json" | "manifest.txt" | "summary.txt" => MAX_TEXT,
            _ if name.to_ascii_lowercase().ends_with(".txt") => {
                let available = budget;
                budget = budget
                    .checked_sub(usize::try_from(entry.size())?)
                    .ok_or_else(|| {
                        format!(
                            "Общий размер журналов больше {} МиБ. Откройте месячные TXT по одному.",
                            MAX_JOURNALS / MIB
                        )
                    })?;
                available
            }
            _ => return Err("Неизвестный файл внутри ZIP.".into()),
        };
        let size = entry.size();
        if size > max as u64 {
            return Err(format!("Превышен размер файла {name} внутри ZIP.").into());
        }
        let mut bytes = Vec::with_capacity(size as usize);
        entry.take(size + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != size {
            return Err("Размер файла внутри ZIP не совпадает с заявленным.".into());
        }
        files.insert(name, bytes);
    }
    Ok(files)
}

fn take(files: &mut Files, name: &str) -> Fallible<Vec<u8>> {
    files
        .remove(name)
        .ok_or_else(|| format!("В ZIP нет {name}.").into())
}

fn restore(mut files: Files) -> Fallible<Session> {
    let manifest: Manifest = serde_json::from_slice(&take(&mut files, "manifest.json")?)?;
    if manifest.format != KIND || manifest.version != 1 {
        return Err("Неизвестный формат или версия диагностического архива.".into());
    }
    if manifest.sha256.len() != files.len()
        || files.iter().any(|(name, bytes)| {
            manifest
                .sha256
                .get(name)
                .is_none_or(|sum| *sum != digest(bytes))
        })
    {
        return Err("Список файлов или SHA-256 не совпадает с манифестом.".into());
    }
    let settings = serde_json::from_slice(&take(&mut files, "settings.json")?)?;
    let data = take(&mut files, "raw/data.bin")?;
    let events = take(&mut files, "events.jsonl")?;
    // Always reanalyse the data. A human-readable report is not a trusted verdict.
    std::str::from_utf8(&take(&mut files, "summary.txt")?)?;
    let mut logs = Vec::new();
    for name in manifest.logs {
        let bytes = take(&mut files, &format!("logs/{name}"))?;
        logs.push(LogFile { name, bytes });
    }
    if !files.is_empty() || manifest.bytes != data.len() || manifest.chunks > MAX_CHUNKS {
        return Err("Неверный состав диагностического архива.".into());
    }
    let mut chunks = Vec::new();
    let mut offset = 0;
    for line in std::str::from_utf8(&events)?.lines() {
        let event: Event = serde_json::from_str(line)?;
        if event.offset != offset
            || event.length == 0
            || event.length > data.len() - offset
            || chunks.len() >= manifest.chunks
        {
            return Err("Неверное смещение, длина или число фрагментов.".into());
        }
        offset += event.length;
        chunks.push(Chunk {
            at_us: event.at_us,
            direction: event.direction,
            bytes: data[event.offset..offset].to_vec(),
        });
    }
    if offset != data.len() || chunks.len() != manifest.chunks {
        return Err("В данных отсутствуют фрагменты.".into());
    }
    let session = Session {
        settings,
        chunks,
        logs,
    };
    validate(&session)?;
    Ok(session)
}
