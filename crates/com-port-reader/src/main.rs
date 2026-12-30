use std::{
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    process::ExitCode,
    thread,
    time::Duration,
};

use clap::{ArgAction, Parser, value_parser};
use serial2::{CharSize, FlowControl, Parity, SerialPort, Settings, StopBits};

#[derive(Debug, Parser)]
#[command(
    version,
    about = "Приём байтов без отправки запросов. По умолчанию профиль DOM2000."
)]
struct Args {
    /// Имя порта, например COM1 или /dev/cu.usbserial-1234
    #[arg(long)]
    serial: PathBuf,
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
fn windows_control_lines(flags: u32, args: &Args) -> u32 {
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

fn configure(mut settings: Settings, args: &Args) -> io::Result<Settings> {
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
fn open_pty(args: &Args) -> io::Result<SerialPort> {
    use std::os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::OpenOptionsExt,
    };

    // macOS PTYs accept tcsetattr but do not implement serial2's IOSSIOSPEED ioctl.
    let file = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&args.serial)?;
    let port = SerialPort::from(OwnedFd::from(file));
    let settings = configure(port.get_configuration()?, args)?;
    // SAFETY: the descriptor and termios are valid for the duration of tcsetattr.
    if unsafe { libc::tcsetattr(port.as_raw_fd(), libc::TCSANOW, settings.as_termios()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(port)
}

fn open_port(args: &Args) -> io::Result<SerialPort> {
    #[cfg(unix)]
    let pty = is_pty(&args.serial);
    #[cfg(target_os = "macos")]
    if pty {
        return open_pty(args);
    }

    let port = SerialPort::open(&args.serial, |settings| configure(settings, args))?;
    #[cfg(unix)]
    if !pty {
        port.set_dtr(args.dtr)?;
        if args.set_flow_control != FlowControl::RtsCts {
            port.set_rts(args.rts)?;
        }
    }
    Ok(port)
}

fn capture(
    mut port: impl Read,
    mut file: Option<&mut dyn Write>,
    mut console: Option<&mut dyn Write>,
    delay: Duration,
) -> io::Result<()> {
    let mut buffer = [0_u8; 256];
    loop {
        let n = match port.read(&mut buffer) {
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
        let received = &buffer[..n];
        if let Some(out) = &mut file {
            out.write_all(received)?;
            out.flush()?;
        }
        if let Some(out) = &mut console {
            writeln!(out, "readed: {n}\n{received:?}")?;
        }
        if !delay.is_zero() {
            thread::sleep(delay);
        }
    }
}

fn run(args: &Args) -> io::Result<()> {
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
    let mut port = open_port(args)?;
    port.set_read_timeout(Duration::from_millis(20))?;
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

    #[cfg(unix)]
    if is_pty(&args.serial) {
        eprintln!("PTY: виртуальный порт, физические DTR/RTS не применяются");
    }
    let rts = if args.set_flow_control == FlowControl::RtsCts {
        "auto"
    } else if args.rts {
        "true"
    } else {
        "false"
    };
    eprintln!(
        "READY port={} rate={} data={} parity={} stop={} flow={} raw={} DTR={} RTS={} delay={}s",
        args.serial.display(),
        args.rate,
        args.char_size,
        args.set_parity,
        args.stop_bits,
        args.set_flow_control,
        args.raw,
        args.dtr,
        rts,
        args.seconds
    );
    let mut stdout = io::stdout().lock();
    capture(
        port,
        file.as_mut().map(|f| f as &mut dyn Write),
        (!args.quiet).then_some(&mut stdout as &mut dyn Write),
        Duration::from_secs(args.seconds),
    )
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{} — {e}", args.serial.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_dcb_changes_only_dtr_and_rts_fields() {
        let mut args = Args::try_parse_from(["reader", "--serial", "COM3"]).unwrap();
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
    use std::io::ErrorKind;

    #[test]
    fn dom2000_defaults_require_only_a_port() {
        let args = Args::try_parse_from(["reader", "--serial", "COM1"]).unwrap();
        assert_eq!(args.rate, 28_800);
        assert_eq!(args.char_size, CharSize::Bits8);
        assert_eq!(args.set_parity, Parity::None);
        assert_eq!(args.stop_bits, StopBits::Two);
        assert_eq!(args.set_flow_control, FlowControl::None);
        assert!(args.dtr && args.rts && args.raw);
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
        assert!(args.raw && !args.dtr && !args.rts);
        assert_eq!(args.set_parity, Parity::Even);
        assert_eq!(args.set_flow_control, FlowControl::XonXoff);
        assert_eq!(args.char_size, CharSize::Bits7);
        assert_eq!(args.stop_bits, StopBits::One);
        assert_eq!((args.rate, args.seconds), (9600, 2));
        let args = Args::try_parse_from(["reader", "--serial", "COM3", "--no-dtr", "--raw=false"])
            .unwrap();
        assert!(args.rts && !args.dtr && !args.raw);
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
