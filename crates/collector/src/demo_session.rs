use crate::{Config, Result, line, store::Reserved};
use eshkakon_telemetry::Source;
use std::{
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

struct Job {
    profile: Source,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Two independent demo collectors owned by the UI. No serial ports,
/// subprocesses, signal handlers or process-wide stop requests.
pub struct DemoSession {
    jobs: Vec<Job>,
    fault: Arc<OnceLock<String>>,
}

impl DemoSession {
    /// The caller selects a writable file in an existing directory. On
    /// success each profile has committed its first sample and counters.
    pub fn start(path: &Path) -> std::result::Result<Self, String> {
        let mut session = Self {
            jobs: Vec::with_capacity(2),
            fault: Arc::default(),
        };
        let mut reserved = Vec::with_capacity(2);
        for profile in [Source::A, Source::B] {
            let cfg = Config {
                profile,
                db: path.to_owned(),
                ..Config::default()
            };
            let db = Reserved::open(&cfg, Some(Duration::from_millis(200)))
                .map_err(|e| format!("Эмулятор {profile:?} · {e}"))?;
            reserved.push((cfg, db));
        }
        for (cfg, db) in reserved {
            let profile = cfg.profile;
            let stop = Arc::new(AtomicBool::new(false));
            let signal = Arc::clone(&stop);
            let fault = Arc::clone(&session.fault);
            let (send, ready) = mpsc::channel();
            let thread = thread::Builder::new()
                .name(format!("eles-demo-{profile:?}"))
                .spawn(move || {
                    if let Err(e) = run(&cfg, db, &signal, &send) {
                        let _ = fault.set(format!("Эмулятор {profile:?} · {e}"));
                    }
                })
                .map_err(|e| format!("Эмулятор {profile:?} · {e}"))?;
            session.jobs.push(Job {
                profile,
                stop,
                thread,
            });
            if ready.recv_timeout(Duration::from_secs(2)).is_err() {
                return Err(session.error().unwrap_or_else(|| {
                    format!("Эмулятор {profile:?} не успел записать первые показания")
                }));
            }
        }
        Ok(session)
    }

    /// Also detects an external stop or an unexpected worker exit.
    pub fn error(&self) -> Option<String> {
        self.fault.get().cloned().or_else(|| {
            self.jobs
                .iter()
                .find(|job| job.thread.is_finished())
                .map(|job| format!("Эмулятор {:?} остановлен", job.profile))
        })
    }
}

fn run(
    cfg: &Config,
    reserved: Reserved,
    stop: &AtomicBool,
    ready: &mpsc::Sender<()>,
) -> Result<()> {
    let mut db = reserved.start(cfg)?;
    let result = db
        .event("start", "Запущен сбор данных с эмулятора ЭЛЕС-320")
        .and_then(|()| {
            line::embedded_demo(cfg, stop, &mut db, || {
                let _ = ready.send(());
            })
        })
        .and_then(|()| db.event("stop", "Сбор данных с эмулятора остановлен"));
    if let Err(e) = &result {
        let _ = db.event("error", &e.to_string());
    }
    db.finish_with_timeout(result.is_ok(), Duration::from_millis(500))?;
    result
}

impl Drop for DemoSession {
    fn drop(&mut self) {
        for job in &self.jobs {
            job.stop.store(true, Ordering::Relaxed);
        }
        for job in self.jobs.drain(..) {
            let _ = job.thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use rusqlite::Connection;
    use std::{fs, path::PathBuf, time::Instant};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "eles-{tag}-{}-{}",
                std::process::id(),
                crate::store::now()
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> PathBuf {
            self.0.join("Эмулятор А и Б.sqlite")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn count(db: &Connection, sql: &str) -> i64 {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn first_pairs_are_committed_and_restart_keeps_history() {
        let tmp = Scratch::new("restart");
        let session = DemoSession::start(&tmp.path()).unwrap();
        let db = Connection::open(tmp.path()).unwrap();
        assert_eq!(
            count(&db, "SELECT count(*) FROM config WHERE mode='demo'"),
            1
        );
        assert_eq!(
            count(
                &db,
                "SELECT count(DISTINCT profile) FROM runs
            WHERE state='running' AND interval_ms=1000 AND port IS NULL"
            ),
            2
        );
        assert_eq!(count(&db, "SELECT count(DISTINCT profile) FROM samples"), 2);
        assert_eq!(
            count(&db, "SELECT count(DISTINCT profile) FROM counters"),
            2
        );
        assert!(DemoSession::start(&tmp.path()).is_err());
        assert!(session.error().is_none());
        assert_eq!(
            count(&db, "SELECT count(*) FROM events WHERE kind='start'"),
            2
        );
        drop(session);
        assert_eq!(
            count(&db, "SELECT count(*) FROM events WHERE kind='stop'"),
            2
        );
        assert_eq!(
            count(&db, "SELECT count(*) FROM runs WHERE state='stopped'"),
            2
        );
        drop(DemoSession::start(&tmp.path()).unwrap());
        assert_eq!(
            count(&db, "SELECT count(*) FROM runs WHERE state='stopped'"),
            4
        );
        assert_eq!(count(&db, "SELECT count(DISTINCT run_id) FROM samples"), 4);
        assert_eq!(
            count(&db, "SELECT count(*) FROM events WHERE kind='crc'"),
            0
        );
    }

    #[test]
    fn occupied_b_prevents_creating_a_and_keeps_other_collector_running() {
        let tmp = Scratch::new("other");
        let mut existing = Store::start(&Config {
            profile: Source::B,
            db: tmp.path(),
            ..Config::default()
        })
        .unwrap();
        assert!(DemoSession::start(&tmp.path()).is_err());
        let db = Connection::open(tmp.path()).unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM runs"), 1);
        assert!(existing.running().unwrap());
        existing.finish(true).unwrap();
    }

    #[test]
    fn externally_stopped_profile_is_reported_and_drop_spares_its_replacement() {
        let tmp = Scratch::new("stop");
        let session = DemoSession::start(&tmp.path()).unwrap();
        let db = Connection::open(tmp.path()).unwrap();
        db.execute("UPDATE runs SET stop_requested=1 WHERE profile='A'", [])
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.error().is_none() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(session.error().unwrap().contains('A'));
        let mut replacement = Store::start(&Config {
            profile: Source::A,
            db: tmp.path(),
            ..Config::default()
        })
        .unwrap();
        drop(session);
        assert_eq!(
            count(&db, "SELECT count(*) FROM runs WHERE state='stopped'"),
            2
        );
        assert!(replacement.running().unwrap());
        replacement.finish(true).unwrap();
    }

    #[test]
    fn wrong_modes_and_locked_databases_fail_before_publishing_a_run() {
        let tmp = Scratch::new("reject");
        let db = Connection::open(tmp.path()).unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        db.execute("INSERT INTO config VALUES(1,'passive')", [])
            .unwrap();
        assert!(DemoSession::start(&tmp.path()).is_err());
        assert_eq!(
            count(&db, "SELECT count(*) FROM config WHERE mode='passive'"),
            1
        );
        db.execute("UPDATE config SET mode='demo'", []).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        let start = Instant::now();
        assert!(DemoSession::start(&tmp.path()).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        db.execute_batch("ROLLBACK").unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM runs"), 0);
    }
}
