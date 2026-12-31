//! Passive, bounded recording for a dedicated input shared by the GUI and CLI.
//! No serial device is opened until a caller explicitly requests a recording.
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use clap::{ArgAction, value_parser};
use serial_diagnostics::{self as diag, Backup, Chunk, Direction, Origin, Session};
use serial2::{CharSize, FlowControl, Parity, SerialPort, Settings, StopBits};

mod cli;
pub use cli::run_cli;

/// Enumerates names only. A listed port may already belong to another application.
pub fn list_ports() -> Result<Vec<PathBuf>, String> {
    let mut paths = SerialPort::available_ports().map_err(|e| e.to_string())?;
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// Modem control outputs. Some RS-485 adapters enable their transmitter by RTS,
/// some taps take their power from both lines, so the user has to decide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outputs {
    pub dtr: bool,
    pub rts: bool,
}

#[derive(Debug)]
pub struct Capture {
    pub session: Session,
    /// A read failed after some data arrived. A deliberate stop is not a failure.
    pub interrupted: Option<String>,
    /// Copy on the disk. Discard it once the session is exported.
    pub backup: Option<Backup>,
}

/// Record one explicitly selected dedicated input at 28,800 baud, 8N2.
/// Opening a physical port sets DTR and RTS as requested. This never writes
/// payloads. Run off the UI thread. A stop request keeps all completed reads.
///
/// The callback runs for each completed read, in order, on the reader thread and
/// should return without waiting for the UI. The returned session retains every
/// chunk regardless of UI progress. If the backup cannot be written, the
/// recording goes on and its notes say so.
/// Check [`Capture::interrupted`] before presenting the recording as complete.
pub fn record(
    port: &Path,
    seconds: u64,
    outputs: Outputs,
    backup: Option<&Path>,
    cancel: &AtomicBool,
    preview: impl FnMut(&Chunk),
) -> Result<Capture, String> {
    if !(1..=3600).contains(&seconds) {
        return Err("Длительность записи должна быть от 1 до 3600 секунд.".into());
    }
    if port.as_os_str().is_empty() {
        return Err("Выберите выделенный вход.".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Запись отменена до открытия порта.".into());
    }
    let line = Line {
        dtr: outputs.dtr,
        rts: outputs.rts,
        ..Line::default()
    };
    let input = open_port(port, &line).map_err(|e| format!("{} — {e}", port.display()))?;
    let mut settings = settings(port, &line, seconds);
    let backup = backup.and_then(|path| match Backup::create(path, &settings) {
        Ok(backup) => Some(backup),
        Err(e) => {
            settings
                .notes
                .push(format!("Страховочная копия не создана. {e}"));
            None
        }
    });
    timed_capture(input, settings, seconds, backup, cancel, preview).map_err(|e| e.to_string())
}

#[derive(Debug, clap::Args, PartialEq, Eq)]
struct Line {
    /// Скорость в бодах
    #[arg(long, default_value_t = 28_800, value_parser = value_parser!(u32).range(1..))]
    rate: u32,
    /// Число бит данных (5–8)
    #[arg(long, default_value = "8", value_parser = parse_char_size)]
    char_size: CharSize,
    /// Число стоп-битов (1 или 2)
    #[arg(long, default_value = "2", value_parser = parse_stop_bits)]
    stop_bits: StopBits,
    /// Чётность (None, Odd, Even)
    #[arg(long, default_value = "None", value_parser = parse_parity)]
    set_parity: Parity,
    /// Управление потоком (None, RtsCts, XonXoff)
    #[arg(long, default_value = "None", value_parser = parse_flow)]
    set_flow_control: FlowControl,
    /// Двоичный режим. Для отключения укажите --raw=false
    #[arg(long, action = ArgAction::Set, default_value_t = true, num_args = 0..=1,
          default_missing_value = "true", require_equals = true)]
    raw: bool,
    /// Отключить DTR (старый флаг --dtr тоже отключает)
    #[arg(long = "no-dtr", visible_alias = "dtr", action = ArgAction::SetFalse)]
    dtr: bool,
    /// Отключить RTS (старый флаг --rts тоже отключает)
    #[arg(long = "no-rts", visible_alias = "rts", action = ArgAction::SetFalse)]
    rts: bool,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            rate: 28_800,
            char_size: CharSize::Bits8,
            stop_bits: StopBits::Two,
            set_parity: Parity::None,
            set_flow_control: FlowControl::None,
            raw: true,
            dtr: true,
            rts: true,
        }
    }
}

impl Line {
    fn note(&self) -> String {
        let rts = if self.set_flow_control == FlowControl::RtsCts {
            "auto"
        } else if self.rts {
            "true"
        } else {
            "false"
        };
        format!(
            "flow={} raw={} DTR={} RTS={rts}",
            self.set_flow_control, self.raw, self.dtr
        )
    }
}

fn parse_char_size(value: &str) -> Result<CharSize, &'static str> {
    value
        .parse::<u8>()
        .ok()
        .and_then(|n| CharSize::try_from(n).ok())
        .ok_or("ожидается 5, 6, 7 или 8")
}

fn parse_stop_bits(value: &str) -> Result<StopBits, &'static str> {
    value
        .parse::<u8>()
        .ok()
        .and_then(|n| StopBits::try_from(n).ok())
        .ok_or("ожидается 1 или 2")
}

fn parse_parity(value: &str) -> Result<Parity, &'static str> {
    Parity::from_str(&value.to_ascii_lowercase()).map_err(|_| "ожидается None, Odd или Even")
}

fn parse_flow(value: &str) -> Result<FlowControl, &'static str> {
    match value.to_ascii_lowercase().as_str() {
        "none" => Ok(FlowControl::None),
        "rtscts" | "rts/cts" => Ok(FlowControl::RtsCts),
        "xonxoff" | "xon/xoff" => Ok(FlowControl::XonXoff),
        _ => Err("ожидается None, RtsCts или XonXoff"),
    }
}

// serial2 exposes the windows-sys DCB. Preserve every flag except the two
// two-bit fDtrControl and fRtsControl fields; RTS/CTS owns RTS in handshake mode.
#[cfg(any(windows, test))]
fn windows_control_lines(flags: u32, args: &Line) -> u32 {
    const DTR: u32 = 4;
    const RTS: u32 = 12;
    const CONTROL_MASK: u32 = (3 << DTR) | (3 << RTS);
    let rts = if args.set_flow_control == FlowControl::RtsCts {
        2 // RTS_CONTROL_HANDSHAKE
    } else {
        u32::from(args.rts)
    };
    (flags & !CONTROL_MASK) | (u32::from(args.dtr) << DTR) | (rts << RTS)
}

fn configure(mut settings: Settings, args: &Line) -> io::Result<Settings> {
    if args.raw {
        settings.set_raw();
    }
    settings.set_baud_rate(args.rate)?;
    settings.set_char_size(args.char_size);
    settings.set_stop_bits(args.stop_bits);
    settings.set_parity(args.set_parity);
    settings.set_flow_control(args.set_flow_control);
    #[cfg(windows)]
    {
        // Apply both control lines in the same SetCommState as the line format.
        let dcb = settings.as_raw_dbc_mut();
        dcb._bitfield = windows_control_lines(dcb._bitfield, args);
    }
    Ok(settings)
}

#[cfg(unix)]
fn is_pty(path: &std::path::Path) -> bool {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let name = path.to_string_lossy();
    let prefix = if cfg!(target_os = "macos") {
        "/dev/ttys"
    } else {
        "/dev/pts/"
    };
    name.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(target_os = "macos")]
fn open_pty(path: &Path, args: &Line) -> io::Result<SerialPort> {
    use std::os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::OpenOptionsExt,
    };

    // macOS PTYs accept tcsetattr but do not implement serial2's IOSSIOSPEED ioctl.
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let port = SerialPort::from(OwnedFd::from(file));
    let settings = configure(port.get_configuration()?, args)?;
    // SAFETY: the descriptor and termios are valid for the duration of tcsetattr.
    if unsafe { libc::tcsetattr(port.as_raw_fd(), libc::TCSANOW, settings.as_termios()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(port)
}

fn open_port(path: &Path, args: &Line) -> io::Result<SerialPort> {
    let mut port = configured_port(path, args)?;
    port.set_read_timeout(Duration::from_millis(20))?;
    Ok(port)
}

fn configured_port(path: &Path, args: &Line) -> io::Result<SerialPort> {
    #[cfg(unix)]
    let pty = is_pty(path);
    #[cfg(target_os = "macos")]
    if pty {
        return open_pty(path, args);
    }

    let port = SerialPort::open(path, |settings| configure(settings, args))?;
    #[cfg(unix)]
    if !pty {
        port.set_dtr(args.dtr)?;
        if args.set_flow_control != FlowControl::RtsCts {
            port.set_rts(args.rts)?;
        }
    }
    Ok(port)
}

fn read_chunks(
    mut port: impl Read,
    duration: Option<Duration>,
    cancel: &AtomicBool,
    mut receive: impl FnMut(&[u8], Duration) -> io::Result<()>,
) -> io::Result<()> {
    let start = Instant::now();
    let mut buffer = [0_u8; 256];
    while !cancel.load(Ordering::Relaxed) && duration.is_none_or(|limit| start.elapsed() < limit) {
        let n = match port.read(&mut buffer) {
            Ok(0) if duration.is_some() => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Порт закрыт до конца записи",
                ));
            }
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                        | io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        };
        receive(&buffer[..n], start.elapsed())?;
    }
    Ok(())
}

fn settings(path: &Path, args: &Line, seconds: u64) -> diag::Settings {
    let mut settings = diag::Settings::new(Origin::Serial);
    settings.port = Some(path.display().to_string());
    settings.baud = Some(args.rate);
    let parity = match args.set_parity {
        Parity::None => 'N',
        Parity::Even => 'E',
        Parity::Odd => 'O',
    };
    settings.format = Some(format!("{}{parity}{}", args.char_size, args.stop_bits));
    settings.notes.push(args.note());
    #[cfg(unix)]
    if is_pty(path) {
        settings
            .notes
            .push("PTY, физические DTR и RTS не применялись.".into());
    }
    settings.notes.push(format!(
        "Запрошено {seconds} с. Метки относятся к чтениям, направление входа неизвестно."
    ));
    settings.started_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64);
    settings
}

/// Writes the backup on its own thread. A slow disk must not delay the reads,
/// because the driver keeps only a few kilobytes.
struct Keeper {
    chunks: mpsc::Sender<Chunk>,
    thread: JoinHandle<(Backup, io::Result<()>)>,
}

impl Keeper {
    /// A power failure loses at most this much of the copy.
    const SYNC: Duration = Duration::from_secs(5);

    fn start(mut backup: Backup) -> Self {
        let (chunks, queue) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let result = Self::write(&mut backup, &queue);
            (backup, result)
        });
        Self { chunks, thread }
    }

    fn write(backup: &mut Backup, queue: &mpsc::Receiver<Chunk>) -> io::Result<()> {
        let mut synced = Instant::now();
        for chunk in queue {
            backup.append(&chunk)?;
            if synced.elapsed() >= Self::SYNC {
                backup.sync()?;
                synced = Instant::now();
            }
        }
        backup.sync()
    }

    fn finish(self) -> Option<(Backup, io::Result<()>)> {
        drop(self.chunks);
        self.thread.join().ok()
    }
}

fn timed_capture(
    port: impl Read,
    settings: diag::Settings,
    seconds: u64,
    backup: Option<Backup>,
    cancel: &AtomicBool,
    mut preview: impl FnMut(&Chunk),
) -> io::Result<Capture> {
    let mut session = Session {
        settings,
        ..Session::default()
    };
    let keeper = backup.map(Keeper::start);
    let mut total = 0;
    let result = read_chunks(
        port,
        Some(Duration::from_secs(seconds)),
        cancel,
        |bytes, elapsed| {
            total += bytes.len();
            if total > diag::MAX_BYTES || session.chunks.len() >= diag::MAX_CHUNKS {
                return Err(io::Error::other(
                    "Достигнут предел одной записи, 16 МиБ или 100 000 чтений.",
                ));
            }
            let chunk = Chunk {
                direction: Direction::Unknown,
                at_us: Some(elapsed.as_micros() as u64),
                bytes: bytes.to_vec(),
            };
            if let Some(keeper) = &keeper {
                // After a disk error the queue is closed. Keep recording.
                let _ = keeper.chunks.send(chunk.clone());
            }
            preview(&chunk);
            session.chunks.push(chunk);
            Ok(())
        },
    );
    let mut notes = Vec::new();
    let backup = keeper.and_then(Keeper::finish).map(|(backup, written)| {
        if let Err(e) = written {
            notes.push(format!("Страховочная копия записана не полностью. {e}"));
        }
        backup
    });
    if session.chunks.is_empty() {
        if let Some(backup) = backup {
            let _ = backup.discard();
        }
        result?;
        return Err(io::Error::other("Нет принятых байтов. Архив не создан."));
    }
    let interrupted = result.err().map(|error| error.to_string());
    if let Some(reason) = &interrupted {
        notes.push(format!("Запись прервана. Сеанс неполный. {reason}"));
    } else if cancel.load(Ordering::Relaxed) {
        notes.push("Запись остановлена пользователем.".into());
    }
    session.settings.notes.append(&mut notes);
    Ok(Capture {
        session,
        interrupted,
        backup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_dcb_changes_only_dtr_and_rts_fields() {
        let mut args = Line::default();
        for flags in [0, u32::MAX, 0x5a5a_a5a5] {
            let other = flags & !0x3030;
            args.set_flow_control = FlowControl::None;
            args.dtr = true;
            args.rts = true;
            assert_eq!(windows_control_lines(flags, &args), other | 0x1010);
            args.dtr = false;
            assert_eq!(windows_control_lines(flags, &args), other | 0x1000);
            args.rts = false;
            assert_eq!(windows_control_lines(flags, &args), other);
            args.set_flow_control = FlowControl::RtsCts;
            assert_eq!(windows_control_lines(flags, &args), other | 0x2000);
        }
    }

    fn run(
        port: impl Read,
        backup: Option<Backup>,
        cancel: &AtomicBool,
        preview: impl FnMut(&Chunk),
    ) -> io::Result<Capture> {
        let settings = settings(Path::new("mock"), &Line::default(), 60);
        timed_capture(port, settings, 60, backup, cancel, preview)
    }

    #[test]
    fn an_interrupted_recording_keeps_its_data_reason_and_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("запись.part");
        let backup = || Backup::create(&path, &diag::Settings::new(Origin::Serial)).unwrap();
        let cancel = AtomicBool::new(false);
        let error = run(io::empty(), Some(backup()), &cancel, |_| {}).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        assert!(!path.exists(), "An empty recording leaves no file");
        let bytes = [0xaa, 0x12, 0, 0x55];
        let partial = run(&bytes[..], Some(backup()), &cancel, |_| {}).unwrap();
        assert_eq!(partial.session.chunks[0].bytes, bytes);
        let reason = partial.interrupted.as_deref().unwrap();
        assert_eq!(reason, error.to_string());
        let note = partial.session.settings.notes.last().unwrap();
        assert!(note.contains("Сеанс неполный") && note.contains(reason));
        // As if the program was killed before the export.
        drop(partial.backup);
        let (backup, session) = Backup::recover(&path).unwrap();
        assert_eq!(session.chunks, partial.session.chunks);
        backup.discard().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_failing_backup_does_not_stop_the_recording() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("read-only.part");
        drop(Backup::create(&path, &diag::Settings::new(Origin::Serial)).unwrap());
        // Recovery opens the file for reading, so every write fails.
        let (backup, _) = Backup::recover(&path).unwrap();
        let input = [1].as_slice().chain([2].as_slice());
        let capture = run(input, Some(backup), &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(capture.session.chunks.len(), 2);
        let notes = &capture.session.settings.notes;
        assert!(
            notes.iter().any(|n| n.contains("не полностью")),
            "{notes:?}"
        );
    }

    #[test]
    fn preview_observes_each_read_before_the_next_and_matches_the_archive() {
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let input = [0xaa, 0, 0x55].as_slice().chain([1, 0xff].as_slice());
        let capture = run(input, None, &cancel, |chunk| {
            seen.push(chunk.clone());
            if seen.len() == 2 {
                // A third read would return EOF and interrupt the recording.
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
        assert_eq!(capture.interrupted, None);
        assert_eq!(seen, capture.session.chunks);
        assert_eq!(seen[0].bytes, [0xaa, 0, 0x55]);
        assert_eq!(seen[1].bytes, [1, 0xff]);
        assert!(seen[0].at_us.unwrap() <= seen[1].at_us.unwrap());
        assert!(seen.iter().all(|c| c.direction == Direction::Unknown));
    }

    #[test]
    fn cancellation_keeps_completed_read_and_does_not_read_again() {
        struct One<'a>(&'a AtomicBool);
        impl Read for One<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                assert!(!self.0.swap(true, Ordering::Relaxed));
                buf[..3].copy_from_slice(&[0xAA, 0, 0x55]);
                Ok(3)
            }
        }
        let cancel = AtomicBool::new(false);
        let capture = run(One(&cancel), None, &cancel, |_| {}).unwrap();
        assert_eq!(capture.interrupted, None);
        let session = capture.session;
        assert_eq!(session.settings.format.as_deref(), Some("8N2"));
        assert_eq!(session.settings.baud, Some(28_800));
        assert_eq!(session.chunks.len(), 1);
        assert_eq!(session.chunks[0].bytes, [0xAA, 0, 0x55]);
        assert_eq!(session.chunks[0].direction, Direction::Unknown);
        let note = session.settings.notes.last().unwrap();
        assert!(note.contains("остановлена"));
        let err = run(io::empty(), None, &cancel, |_| {}).unwrap_err();
        assert!(err.to_string().contains("Нет принятых байтов"));
    }

    #[test]
    fn reject_invalid_or_cancelled_recording_before_open() {
        let cancel = AtomicBool::new(true);
        let attempt = |port: &str, seconds| {
            let outputs = Outputs::default();
            record(Path::new(port), seconds, outputs, None, &cancel, |_| {}).unwrap_err()
        };
        assert!(attempt("mock", 1).contains("отменена"));
        cancel.store(false, Ordering::Relaxed);
        for duration in [0, 3601] {
            assert!(attempt("mock", duration).contains("Длительность"));
        }
        assert!(attempt("", 1).contains("вход"));
    }
}
