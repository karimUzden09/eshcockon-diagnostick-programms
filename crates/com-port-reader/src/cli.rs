use super::*;
use clap::{ArgGroup, Parser};
use std::{fs::File, io::Write, process::ExitCode, sync::Arc, thread};

#[derive(Debug, Parser)]
#[command(
    version,
    about = "Приём байтов на выделенном входе, анализ записи или автономный стенд ЭЛЕС-320.",
    group = ArgGroup::new("source").required(true).args(["serial", "analyze", "demo"]),
    group = ArgGroup::new("line_options").multiple(true).conflicts_with_all(["analyze", "demo"])
        .args(["duration", "rate", "char_size", "stop_bits", "set_parity", "set_flow_control",
               "raw", "dtr", "rts", "seconds", "f_path", "overwrite", "quiet"]),
    group = ArgGroup::new("demo_options").multiple(true).conflicts_with_all(["analyze", "serial"])
        .args(["cycles", "fault_every"])
)]
struct Args {
    /// Выделенный вход с копией данных, например COM7. Порт DOM2000 не открывайте.
    #[arg(long)]
    serial: Option<PathBuf>,
    /// Открыть локальную запись или архив без обращения к порту
    #[arg(long)]
    analyze: Option<PathBuf>,
    /// Записать обмен с программным эмулятором в памяти
    #[arg(long, value_parser = ["A", "B"], ignore_case = true)]
    demo: Option<String>,
    /// Число циклов эмулятора
    #[arg(long, default_value_t = 10, value_parser = value_parser!(u32).range(1..=10000))]
    cycles: u32,
    /// Имитировать ошибку CRC каждого N-го блока показаний эмулятора
    #[arg(long, value_parser = value_parser!(u32).range(1..))]
    fault_every: Option<u32>,
    /// Сохранить новый диагностический ZIP. Для --serial укажите --duration.
    #[arg(long, conflicts_with_all = ["f_path", "seconds", "quiet", "overwrite"])]
    archive: Option<PathBuf>,
    /// Длительность записи --serial в ZIP в секундах
    #[arg(long, requires = "archive", value_parser = value_parser!(u64).range(1..=3600))]
    duration: Option<u64>,
    #[command(flatten)]
    line: Line,
    /// Дополнительная пауза после чтения в секундах
    #[arg(long, default_value_t = 0)]
    seconds: u64,
    /// Новый файл для принятых байтов без заголовков и дополнения
    #[arg(long)]
    f_path: Option<PathBuf>,
    /// Разрешить перезапись существующего файла
    #[arg(long, requires = "f_path")]
    overwrite: bool,
    /// Не печатать принятые байты в консоль
    #[arg(long, requires = "f_path")]
    quiet: bool,
}

fn capture(
    port: impl Read,
    mut file: Option<&mut dyn Write>,
    mut console: Option<&mut dyn Write>,
    delay: Duration,
) -> io::Result<()> {
    read_chunks(port, None, &AtomicBool::new(false), |received, _| {
        if let Some(out) = &mut file {
            out.write_all(received)?;
            out.flush()?;
        }
        if let Some(out) = &mut console {
            writeln!(out, "readed: {}\n{received:?}", received.len())?;
        }
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        Ok(())
    })
}

fn serial(path: &Path, args: &Args) -> io::Result<Option<Capture>> {
    if let Some(path) = args
        .f_path
        .as_ref()
        .filter(|p| !args.overwrite && p.exists())
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "Файл {} уже есть. Укажите новое имя или явно разрешите замену через --overwrite.",
                path.display()
            ),
        ));
    }
    let port = open_port(path, &args.line)?;
    let mut file = args
        .f_path
        .as_ref()
        .map(|path| {
            if args.overwrite {
                File::create(path)
            } else {
                File::create_new(path)
            }
        })
        .transpose()?;
    let cancel = Arc::new(AtomicBool::new(false));
    let timed = match (args.duration, &args.archive) {
        (Some(seconds), Some(archive)) => {
            let settings = settings(path, &args.line, seconds);
            // Fail now rather than after an hour if the folder is not writable.
            let copy = backup_path(archive);
            let backup = Backup::create(&copy, &settings)
                .map_err(|e| io::Error::new(e.kind(), format!("{} — {e}", copy.display())))?;
            // Closing the console on Windows ends the process anyway, but the
            // backup stays on the disk.
            let signal = Arc::clone(&cancel);
            ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))
                .map_err(io::Error::other)?;
            Some((seconds, settings, backup))
        }
        _ => None,
    };

    #[cfg(unix)]
    if is_pty(path) {
        eprintln!("PTY: виртуальный порт, физические DTR/RTS не применяются");
    }
    let note = args.line.note();
    eprintln!(
        "READY port={} rate={} data={} parity={} stop={} {note} delay={}s",
        path.display(),
        args.line.rate,
        args.line.char_size,
        args.line.set_parity,
        args.line.stop_bits,
        args.seconds
    );
    if let Some((seconds, settings, backup)) = timed {
        return timed_capture(port, settings, seconds, Some(backup), &cancel, |_| {}).map(Some);
    }
    let mut stdout = io::stdout().lock();
    capture(
        port,
        file.as_mut().map(|f| f as &mut dyn Write),
        (!args.quiet).then_some(&mut stdout as &mut dyn Write),
        Duration::from_secs(args.seconds),
    )?;
    Ok(None)
}

/// Next to the archive, so it is easy to find and on the same disk.
fn backup_path(archive: &Path) -> PathBuf {
    let mut path = archive.as_os_str().to_owned();
    path.push(".part");
    path.into()
}

fn run(args: &Args) -> Result<(), String> {
    if let Some(path) = &args.archive {
        if args.serial.is_some() && args.duration.is_none() {
            return Err("Для записи с порта в ZIP укажите --duration в секундах.".into());
        }
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            return Err("Для --archive нужно имя с расширением .zip".into());
        }
        if let Some(dir) = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty() && !d.is_dir())
        {
            return Err(format!("Нет папки для архива {}", dir.display()));
        }
        if path.exists() {
            return Err(format!(
                "{} уже существует. Укажите новое имя архива.",
                path.display()
            ));
        }
        let copy = backup_path(path);
        if args.serial.is_some() && copy.exists() {
            return Err(format!(
                "Прошлая запись не завершена, её данные в {0}. Сохраните их командой \
                 --analyze {0} --archive новое-имя.zip и удалите файл PART.",
                copy.display()
            ));
        }
    }
    let mut recorded = None;
    let session = if let Some(path) = &args.analyze {
        diag::load(path)?
    } else if let Some(profile) = &args.demo {
        let profile = if profile.eq_ignore_ascii_case("A") {
            'A'
        } else {
            'B'
        };
        diag::demo(profile, args.cycles, args.fault_every)?
    } else {
        let path = args.serial.as_deref().ok_or("Не указан источник")?;
        let Some(capture) = serial(path, args).map_err(|e| format!("{} — {e}", path.display()))?
        else {
            return Ok(());
        };
        recorded = Some((capture.interrupted, capture.backup));
        capture.session
    };
    // The bytes are worth more than the report. Save them even without it.
    let (summary, failure) = match diag::analyze(&session) {
        Ok(analysis) => (analysis.summary(), None),
        Err(e) if recorded.is_some() => (format!("Разбор не выполнен. {e}\n"), Some(e)),
        Err(e) => return Err(e),
    };
    let (interrupted, backup) = recorded.unwrap_or_default();
    if let Some(path) = &args.archive {
        diag::save(path, &session, &summary).map_err(|e| match &backup {
            Some(copy) => format!("{e} Принятые данные остались в {}", copy.path().display()),
            None => e,
        })?;
        eprintln!("Архив сохранён в {}", path.display());
        if let Some(copy) = backup
            && let Err(e) = copy.discard()
        {
            eprintln!("Не удалось удалить {} — {e}", copy.path().display());
        }
    }
    io::stdout()
        .write_all(summary.as_bytes())
        .map_err(|e| e.to_string())?;
    match (interrupted, failure) {
        (Some(reason), _) => Err(format!(
            "Запись прервана, в архиве только принятые до этого данные. {reason}"
        )),
        (None, Some(e)) => Err(format!("Данные сохранены, разбор не выполнен. {e}")),
        (None, None) => Ok(()),
    }
}

pub fn run_cli() -> ExitCode {
    let args = Args::parse();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;

    #[test]
    fn dom2000_defaults_require_only_a_port() {
        let args = Args::try_parse_from(["reader", "--serial", "COM1"]).unwrap();
        assert_eq!(args.line, Line::default());
        assert_eq!(args.line.rate, 28_800);
        assert_eq!(args.line.char_size, CharSize::Bits8);
        assert_eq!(args.line.set_parity, Parity::None);
        assert_eq!(args.line.stop_bits, StopBits::Two);
        assert_eq!(args.line.set_flow_control, FlowControl::None);
        assert!(args.line.dtr && args.line.rts && args.line.raw);
        assert_eq!(args.seconds, 0);
        assert!(!args.overwrite && !args.quiet);
        assert!(Args::try_parse_from(["reader"]).is_err());
    }

    #[test]
    fn old_command_lines_still_override_settings() {
        let args = Args::try_parse_from([
            "reader",
            "--serial",
            "COM3",
            "--rate",
            "9600",
            "--raw",
            "--set-parity",
            "Even",
            "--set-flow-control",
            "XonXoff",
            "--char-size",
            "7",
            "--stop-bits",
            "1",
            "--seconds",
            "2",
            "--dtr",
            "--rts",
        ])
        .unwrap();
        assert!(args.line.raw && !args.line.dtr && !args.line.rts);
        assert_eq!(args.line.set_parity, Parity::Even);
        assert_eq!(args.line.set_flow_control, FlowControl::XonXoff);
        assert_eq!(args.line.char_size, CharSize::Bits7);
        assert_eq!(args.line.stop_bits, StopBits::One);
        assert_eq!((args.line.rate, args.seconds), (9600, 2));
        let args = Args::try_parse_from(["reader", "--serial", "COM3", "--no-dtr", "--raw=false"])
            .unwrap();
        assert!(args.line.rts && !args.line.dtr && !args.line.raw);
    }

    #[test]
    fn bad_arguments_fail_before_opening_a_port() {
        for pair in [
            ["--char-size", "9"],
            ["--stop-bits", "0"],
            ["--set-parity", "mark"],
            ["--set-flow-control", "unknown"],
            ["--rate", "0"],
        ] {
            assert!(
                Args::try_parse_from(["reader", "--serial", "COM1", pair[0], pair[1]]).is_err()
            );
        }
        assert!(Args::try_parse_from(["reader", "--serial", "COM1", "--quiet"]).is_err());
    }

    #[test]
    fn short_reads_keep_real_zeroes_and_never_repeat_the_previous_tail() {
        let mut bytes = (0..=255).collect::<Vec<u8>>();
        bytes.extend([0, 0xaa, 0]);
        let mut file = Vec::new();
        let mut console = Vec::new();
        capture(
            &bytes[..],
            Some(&mut file),
            Some(&mut console),
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(file, bytes);
        assert_eq!(
            String::from_utf8(console).unwrap(),
            format!("readed: 256\n{:?}\nreaded: 3\n[0, 170, 0]\n", &bytes[..256])
        );
    }

    struct Stream {
        steps: std::vec::IntoIter<io::Result<u8>>,
    }

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if let Some(step) = self.steps.next() {
                buf[0] = step?;
                Ok(1)
            } else {
                Ok(0)
            }
        }
    }

    #[test]
    fn idle_periods_do_not_add_bytes_and_disconnect_is_reported() {
        let stream = Stream {
            steps: vec![
                Err(ErrorKind::TimedOut.into()),
                Ok(0),
                Err(ErrorKind::Interrupted.into()),
                Err(ErrorKind::WouldBlock.into()),
                Ok(255),
                Err(ErrorKind::BrokenPipe.into()),
            ]
            .into_iter(),
        };
        let mut file = Vec::new();
        let err = capture(stream, Some(&mut file), None, Duration::ZERO).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::BrokenPipe);
        assert_eq!(file, [0, 255]);
    }

    #[test]
    fn eof_does_not_create_a_phantom_block() {
        let mut file = Vec::new();
        let mut console = Vec::new();
        capture(
            io::empty(),
            Some(&mut file),
            Some(&mut console),
            Duration::ZERO,
        )
        .unwrap();
        assert!(file.is_empty() && console.is_empty());
    }
}
