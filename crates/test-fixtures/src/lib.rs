//! SQLite fixtures for Rust tests only. Never open the user's data directory.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

// Independent test threads must not share writable paths, SQLite sidecars or
// the parent directory used by missing-file tests. Drop files at thread exit.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = env::temp_dir().join(format!(
                "eshkakon-test-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{}: {e}", path.display()),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

thread_local! { static DIR: Scratch = Scratch::new(); }

/// The same 43,200 minute archive used by the independent Python report audit.
/// Generate it only once per test binary, then copy its image into each test.
pub fn month() -> PathBuf {
    static IMAGE: OnceLock<Vec<u8>> = OnceLock::new();
    let path = DIR.with(|dir| dir.0.join("demo-30d.sqlite"));
    if !path.exists() {
        let bytes = IMAGE.get_or_init(|| {
            let python = env::var_os("PYTHON")
                .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
            let generator =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/archive/generate_demo.py");
            let status = Command::new(python)
                .args(["-B", "-X", "utf8"])
                .arg(generator)
                .arg("--output")
                .arg(&path)
                .status()
                .expect("install Python 3.10+ or point PYTHON to its executable");
            assert!(status.success(), "demo generator failed: {status}");
            fs::read(&path).unwrap()
        });
        if !path.exists() {
            fs::write(&path, bytes).unwrap();
        }
    }
    path
}

/// Three stopped sessions on one fixed UTC date, including two rejected frames.
/// Avoid depending on the wall clock, background processes and COM libraries.
pub fn example() -> PathBuf {
    let path = DIR.with(|dir| dir.0.join("eles-example.sqlite"));
    if !path.exists() {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(include_str!("../../collector/src/schema.sql"))
            .unwrap();
        db.execute_batch(include_str!("example.sql")).unwrap();
    }
    path
}
