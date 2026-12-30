#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod diagnostics;

use eshkakon_model::{Demo, Input, Intent};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Renderer {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

#[derive(Debug, Default, PartialEq)]
struct Options {
    renderer: Renderer,
    emulator: bool,
    database: Option<PathBuf>,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut opts = Options::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--renderer=auto" => opts.renderer = Renderer::Auto,
            "--ui=iced" => {}
            "--emulator" => opts.emulator = true,
            "--eles-db" => {
                let path = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or("Укажите файл SQLite после --eles-db")?;
                opts.database = Some(path.into());
            }
            "--renderer=cpu" => opts.renderer = Renderer::Cpu,
            "--renderer=gpu" if cfg!(feature = "gpu") => opts.renderer = Renderer::Gpu,
            "--renderer=gpu" => return Err("Для GPU нужна сборка с --features gpu".into()),
            _ if arg.starts_with("-psn_") => {}
            _ => {
                return Err(format!(
                    "Неизвестный параметр {arg}. Доступны --emulator, --eles-db ФАЙЛ, --ui=iced и --renderer=auto|cpu|gpu."
                ));
            }
        }
    }
    if opts.emulator && opts.database.is_some() {
        return Err("Выберите либо --emulator, либо --eles-db ФАЙЛ.".into());
    }
    Ok(opts)
}

/// Keep generated telemetry out of the signed bundle, installation directory
/// and operator databases. The external reader never creates a database.
fn data_dir() -> Result<PathBuf, String> {
    use std::env::var_os;
    #[cfg(target_os = "macos")]
    let base = var_os("HOME").map(|d| PathBuf::from(d).join("Library/Application Support"));
    #[cfg(windows)]
    let base = var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| var_os("HOME").map(|d| PathBuf::from(d).join(".local/share")));
    base.map(|d| d.join("Eshkakon"))
        .ok_or_else(|| "Не определена папка данных пользователя".into())
}

fn demo_path(exe: &Path, cargo_project: Option<&Path>) -> PathBuf {
    const FILE: &str = "demo-30d.sqlite";
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));
    if dir.ends_with("Contents/MacOS") {
        return dir.with_file_name("Resources").join(FILE);
    }
    let sibling = dir.join(FILE);
    if let Some(project) = cargo_project
        && !sibling.is_file()
    {
        return project.join("data").join(FILE);
    }
    sibling
}

fn run() -> Result<ExitCode, String> {
    let opts = options(std::env::args().skip(1))?;
    let mode = opts.renderer;
    #[cfg(feature = "gpu")]
    {
        use std::{env, process::Command};
        let backend = match mode {
            Renderer::Auto => "wgpu,tiny-skia",
            Renderer::Cpu => "tiny-skia",
            Renderer::Gpu => "wgpu",
        };
        // Iced reads this setting from the environment. Avoid process-wide unsafe set_var.
        if env::var("ICED_BACKEND").as_deref() != Ok(backend) {
            let mut command = Command::new(env::current_exe().map_err(|e| e.to_string())?);
            command
                .args(env::args_os().skip(1))
                .env("ICED_BACKEND", backend);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                return Err(command.exec().to_string());
            }
            #[cfg(not(unix))]
            return command
                .status()
                .map(|s| {
                    if s.success() {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                })
                .map_err(|e| e.to_string());
        }
    }
    #[cfg(not(feature = "gpu"))]
    let _ = mode;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // Cargo sets this at runtime for `cargo run`. Keep packaged builds relocatable.
    let project = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    let path = demo_path(&exe, project.as_deref());
    let dir = data_dir()?;
    let emulator = dir.join("emulator.sqlite");
    let input = if opts.emulator {
        Input::Emulator
    } else if opts.database.is_some() {
        Input::Database
    } else {
        Input::Simulation
    };
    let db = opts
        .database
        .unwrap_or_else(|| path.with_file_name("eles-example.sqlite"));
    eshkakon_iced::run(move || {
        let mut state = Demo::default()
            .with_archive(path.clone())
            .with_sources(emulator.clone(), db.clone());
        state.dispatch(Intent::SelectInput(input));
        state
    })
    .map_err(|e| e.to_string())?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    diagnostics::install_panic_hook();
    run().unwrap_or_else(|e| {
        diagnostics::report(&format!("Не удалось запустить Эшкакон.\n{e}"));
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_demo_for_packaged_and_cargo_launches() {
        let project = Some(Path::new("source"));
        assert_eq!(
            demo_path(Path::new("Эшкакон.app/Contents/MacOS/eshkakon"), project),
            Path::new("Эшкакон.app/Contents/Resources/demo-30d.sqlite")
        );
        assert_eq!(
            demo_path(Path::new("portable/eshkakon-x86.exe"), None),
            Path::new("portable/demo-30d.sqlite")
        );
        assert_eq!(
            demo_path(Path::new("build/debug/eshkakon"), project),
            Path::new("source/data/demo-30d.sqlite")
        );
    }

    #[test]
    fn only_compiled_options_are_accepted() {
        let parse = |arg: &str| options(std::iter::once(arg.into()));
        assert_eq!(parse("--renderer=cpu").unwrap().renderer, Renderer::Cpu);
        assert!(parse("--emulator").unwrap().emulator);
        assert!(parse("--eles-db").is_err());
        let args = |args: &[&str]| options(args.iter().map(|s| s.to_string()));
        assert_eq!(
            args(&["--eles-db", "данные А.sqlite"]).unwrap().database,
            Some("данные А.sqlite".into())
        );
        assert!(args(&["--emulator", "--eles-db", "файл.sqlite"]).is_err());
        assert_eq!(parse("--renderer=gpu").is_ok(), cfg!(feature = "gpu"));
        assert!(parse("--ui=gpui").is_err());
    }
}
