//! Serial data collection independent of the UI and the historical demo archive.

mod cli;
mod demo_session;
pub mod diagnostics;
mod emulator;
mod line;
pub mod measure;
mod store;
mod supervisor;
mod wire;

use cli::Action;
pub use demo_session::DemoSession;
use eshkakon_telemetry::Source;
use std::{
    env,
    io::{self, BufRead, Write},
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Config {
    profile: Source,
    db: PathBuf,
    port: Option<String>,
    interval: Duration,
    timeout: Duration,
    poll: bool,
    supervise: bool,
    count: Option<u64>,
    fault_every: Option<u64>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            profile: Source::A,
            db: "eles-demo.sqlite".into(),
            port: None,
            interval: Duration::from_secs(1),
            timeout: Duration::ZERO,
            poll: false,
            supervise: false,
            count: None,
            fault_every: None,
        }
    }
}
impl Config {
    fn mode(&self) -> &'static str {
        if self.port.is_none() {
            "demo"
        } else if self.poll {
            "poll"
        } else {
            "passive"
        }
    }
}

fn ready(cfg: &Config, run: i64, message: &str) {
    let _ = writeln!(
        io::stderr(),
        "READY · PID {} · {:?} · {} · сеанс {} · {} · {}",
        std::process::id(),
        cfg.profile,
        cfg.mode(),
        run,
        cfg.db.display(),
        message
    );
}

// CreateProcess inherits open handles even when the child is assigned new
// stdio. Keeping a copy of the launcher's output pipe would make a caller
// capturing READY wait for EOF until the *worker* stops. This launcher
// spawns only one child and exits immediately after the handshake.
#[cfg(windows)]
fn detach_redirections() -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation},
        Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType},
    };
    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        // SAFETY: the single-threaded launcher owns its standard streams
        // until exit. Only modify the inheritance bit, never close a handle.
        unsafe {
            if matches!(GetFileType(handle), FILE_TYPE_PIPE | FILE_TYPE_DISK)
                && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

fn background() -> Result<()> {
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args(env::args_os().skip(1).filter(|s| s != "--background"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        detach_redirections()?;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn()?;
    // Confirm DB ownership and initialization before returning the prompt.
    let mut first = String::new();
    io::BufReader::new(child.stderr.take().ok_or("Нет канала запуска")?).read_line(&mut first)?;
    if first.starts_with("READY") {
        println!("{}", first.trim_end());
        return Ok(());
    }
    let exit = child.wait()?;
    Err(format!("Ошибка фонового запуска ({exit}). {}", first.trim_end()).into())
}

fn execute(is_emulator: bool) -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
        println!(
            "{}",
            if is_emulator {
                cli::EMULATOR
            } else {
                cli::COLLECTOR
            }
        );
        #[cfg(feature = "bench-poll")]
        if !is_emulator {
            println!("\n{}", cli::BENCH);
        }
        return Ok(());
    }
    let (cfg, action) = cli::parse(args.into_iter(), is_emulator)?;
    match action {
        Action::Stop | Action::Status => return store::inspect(&cfg, action == Action::Stop),
        Action::Background => return background(),
        Action::Run => {}
    }
    let stop = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&stop);
    ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))?;
    if is_emulator {
        return emulator::serve(&cfg, &stop);
    }
    if cfg.supervise {
        return supervisor::watch(&cfg, &stop);
    }
    let mut db = store::Store::start(&cfg)?;
    let result = line::collect(&cfg, &stop, &mut db);
    if let Err(e) = &result {
        let _ = db.event("error", &e.to_string());
    }
    db.finish(result.is_ok())?;
    let _ = writeln!(
        io::stdout(),
        "Сеанс {} · сохранено показаний {}",
        db.run,
        result?
    );
    Ok(())
}

pub fn main_entry(is_emulator: bool) -> ExitCode {
    match execute(is_emulator) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(io::stderr(), "{e}");
            ExitCode::FAILURE
        }
    }
}
