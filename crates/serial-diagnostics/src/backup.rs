//! Append-only copy of a recording in progress. It survives a crash, a killed
//! process and a failed export, which the in-memory session does not.
//!
//! The first line holds the format name and the settings, each next line one
//! read as `microseconds hex`. A line without a final newline was cut short.
use crate::{Chunk, Direction, MAX_BYTES, MAX_CHUNKS, Session, Settings};
use std::fmt::Write as _;
use std::fs::{File, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const KIND: &str = "eshkakon.serial-backup/1 ";
/// Two hex digits per byte and a timestamp of up to 20 digits per read.
const MAX_FILE: usize = 2 * MAX_BYTES + 32 * MAX_CHUNKS + 256 * 1024;

/// The file stays locked while its recording is running or not yet exported,
/// so a second program cannot take a live file for an abandoned one.
#[derive(Debug)]
pub struct Backup {
    path: PathBuf,
    file: File,
}

impl Backup {
    /// Never reuse an existing file. It may be the only copy of another recording.
    pub fn create(path: &Path, settings: &Settings) -> io::Result<Self> {
        let mut file = File::create_new(path)?;
        // Some network drives cannot lock. The copy is still worth keeping.
        let _ = file.try_lock();
        let header = format!("{KIND}{}\n", serde_json::to_string(settings)?);
        if let Err(e) = file.write_all(header.as_bytes()) {
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(e);
        }
        Ok(Self {
            path: path.to_owned(),
            file,
        })
    }

    pub fn append(&mut self, chunk: &Chunk) -> io::Result<()> {
        let mut row = String::with_capacity(chunk.bytes.len() * 2 + 24);
        let _ = write!(row, "{} ", chunk.at_us.unwrap_or_default());
        for byte in &chunk.bytes {
            let _ = write!(row, "{byte:02X}");
        }
        row.push('\n');
        self.file.write_all(row.as_bytes())
    }

    /// Ask the OS to store the data, for the case of a power failure.
    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_data()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Call only after an export or if the user gives up the recording.
    pub fn discard(&self) -> io::Result<()> {
        std::fs::remove_file(&self.path)
    }

    /// Take over a file left by a program that has ended.
    pub fn recover(path: &Path) -> Result<(Self, Session), String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        if matches!(file.try_lock(), Err(TryLockError::WouldBlock)) {
            return Err("Запись ещё идёт или открыта в другой программе.".into());
        }
        let session = read(&mut file)?;
        let path = path.to_owned();
        Ok((Self { path, file }, session))
    }
}

/// Keep everything up to the first damaged line instead of refusing the file.
pub(crate) fn read(file: &mut File) -> Result<Session, String> {
    let mut data = Vec::new();
    file.take(MAX_FILE as u64)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    let mut lines = data
        .split_inclusive(|b| *b == b'\n')
        .map_while(|line| std::str::from_utf8(line.strip_suffix(b"\n")?).ok());
    let settings = lines
        .next()
        .and_then(|line| serde_json::from_str(line.strip_prefix(KIND)?).ok())
        .ok_or("Это не страховочная копия записи или её начало повреждено.")?;
    let mut session = Session {
        settings,
        ..Session::default()
    };
    let mut room = MAX_BYTES;
    let mut last = 0;
    for chunk in lines.map_while(row).take(MAX_CHUNKS) {
        if chunk.bytes.len() > room || chunk.at_us < Some(last) {
            break;
        }
        room -= chunk.bytes.len();
        last = chunk.at_us.unwrap_or_default();
        session.chunks.push(chunk);
    }
    session.settings.notes.push(
        "Восстановлено из страховочной копии. Запись не была завершена, последние байты могли не сохраниться."
            .into(),
    );
    Ok(session)
}

fn row(line: &str) -> Option<Chunk> {
    let (at, hex) = line.split_once(' ')?;
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if pairs.is_empty() || !rest.is_empty() {
        return None;
    }
    let bytes = pairs
        .iter()
        .map(|pair| {
            let digit = |b: u8| char::from(b).to_digit(16);
            Some((digit(pair[0])? * 16 + digit(pair[1])?) as u8)
        })
        .collect::<Option<_>>()?;
    Some(Chunk {
        at_us: Some(at.parse().ok()?),
        direction: Direction::Unknown,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, load};
    use std::fs;

    fn chunk(at: u64, bytes: &[u8]) -> Chunk {
        Chunk {
            at_us: Some(at),
            direction: Direction::Unknown,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn a_cut_line_loses_only_itself_and_the_settings_survive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("запись.zip.part");
        let mut settings = Settings::new(Origin::Serial);
        settings.port = Some("COM7".into());
        let mut backup = Backup::create(&path, &settings).unwrap();
        let chunks = [chunk(0, &[0xaa, 0, 0x55]), chunk(20, &[0xff])];
        for c in &chunks {
            backup.append(c).unwrap();
        }
        assert!(Backup::create(&path, &settings).is_err());
        drop(backup);
        for tail in ["", "40", "40 AA5", "40 AA55", "40 GG\n60 AA\n", "10 AA\n"] {
            let full = fs::read(&path).unwrap();
            let cut = dir.path().join("cut.part");
            fs::write(&cut, [&full, tail.as_bytes()].concat()).unwrap();
            let (copy, session) = Backup::recover(&cut).unwrap();
            assert_eq!(session.chunks, chunks, "{tail:?}");
            assert_eq!(session.settings.port, settings.port);
            assert!(session.settings.notes[0].contains("Восстановлено"));
            drop(copy);
            assert_eq!(load(&cut).unwrap(), session);
        }
        for bad in [
            "",
            "eshkakon",
            "{}\n0 AA\n",
            "eshkakon.serial-backup/2 {}\n",
        ] {
            fs::write(dir.path().join("bad.part"), bad).unwrap();
            assert!(Backup::recover(&dir.path().join("bad.part")).is_err());
        }
    }

    #[test]
    fn a_live_file_is_not_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.part");
        let backup = Backup::create(&path, &Settings::new(Origin::Serial)).unwrap();
        assert!(Backup::recover(&path).unwrap_err().contains("ещё идёт"));
        drop(backup);
        let (backup, session) = Backup::recover(&path).unwrap();
        assert!(session.chunks.is_empty());
        backup.discard().unwrap();
        drop(backup);
        assert!(!path.exists());
    }
}
