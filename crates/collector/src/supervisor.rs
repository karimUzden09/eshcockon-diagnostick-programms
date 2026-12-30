//! Optional, bounded process recovery. A busy database is handled in the
//! worker itself, so lock contention does not discard its in-memory queue.
use crate::{Config, Result, store};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RETRIES: u32 = 3;
/// A worker that lasted this long recovered. Its next failure is a new
/// incident, not a continuation of the previous series.
const STABLE: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Backoff {
    used: u32,
}

impl Backoff {
    /// Delay before the next restart, or None after a series of quick failures.
    fn next(&mut self, uptime: Duration) -> Option<Duration> {
        if uptime >= STABLE {
            self.used = 0;
        }
        if self.used == RETRIES {
            return None;
        }
        let delay = Duration::from_secs(1 << self.used);
        self.used += 1;
        Some(delay)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Restart,
    Stop,
    /// Another writer holds the database. A worker could not open it either.
    Busy,
}

// Check ownership again after the delay. Never take over another session
// or restart on a configuration error that prevented the first run. A worker
// may fail before opening its own session, so also accept the last session
// owned by one of its predecessors. The rolled-back write transaction proves
// that a new worker can open the database.
fn next_step(cfg: &Config, pid: u32, owner: &mut Option<u32>) -> Result<Next> {
    let mut db = Connection::open_with_flags(&cfg.db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_millis(100))?;
    let row = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .and_then(|tx| {
            tx.query_row(
                "SELECT pid, state, stop_requested FROM runs WHERE profile=? ORDER BY id DESC LIMIT 1",
                [format!("{:?}", cfg.profile)],
                |r| {
                    Ok((
                        r.get::<_, u32>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()
        });
    match row {
        Err(e) if store::busy(&e) => Ok(Next::Busy),
        Err(e) => Err(e.into()),
        Ok(Some((last, state, stop))) if last == pid || Some(last) == *owner => {
            *owner = Some(last);
            if !stop && matches!(state.as_str(), "error" | "running") {
                Ok(Next::Restart)
            } else {
                Ok(Next::Stop)
            }
        }
        Ok(_) => Err("Сеанс не был открыт или профиль занят другим процессом.".into()),
    }
}

fn request_stop(cfg: &Config, pid: u32) -> Result<()> {
    let db = Connection::open_with_flags(&cfg.db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_millis(100))?;
    db.execute(
        "UPDATE runs SET stop_requested=1 WHERE id=(
           SELECT id FROM runs WHERE profile=? ORDER BY id DESC LIMIT 1
         ) AND pid=? AND state='running' AND stop_requested=0",
        params![format!("{:?}", cfg.profile), pid],
    )?;
    Ok(())
}

pub(super) fn watch(cfg: &Config, stop: &AtomicBool) -> Result<()> {
    let stopped = || stop.load(Ordering::Relaxed);
    let mut command = Command::new(std::env::current_exe()?);
    command.args(std::env::args_os().skip(1).filter(|s| s != "--supervise"));
    let mut backoff = Backoff::default();
    let mut owner = None;
    while !stopped() {
        let started = Instant::now();
        let mut child = command.spawn()?;
        let pid = child.id();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if stopped() {
                // Ctrl+C normally reaches the whole foreground process group.
                // Also handle a termination request sent only to this parent.
                let _ = request_stop(cfg, pid);
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        if status.success() {
            return Ok(());
        }
        let delay = (!stopped())
            .then(|| backoff.next(started.elapsed()))
            .flatten();
        let Some(delay) = delay else {
            return Err(format!(
                "Сборщик завершился со сбоем ({status}), перезапусков подряд {}",
                backoff.used
            )
            .into());
        };
        let resume = Instant::now() + delay;
        // Waiting for a backup or another long writer is not a failed attempt.
        let mut reported = false;
        loop {
            if stopped() {
                return Ok(());
            }
            if Instant::now() >= resume {
                match next_step(cfg, pid, &mut owner)? {
                    Next::Restart => break,
                    Next::Stop => return Ok(()),
                    Next::Busy if !reported => {
                        reported = true;
                        let _ = writeln!(
                            std::io::stderr(),
                            "База занята, перезапуск сборщика после её освобождения"
                        );
                    }
                    Next::Busy => {}
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = writeln!(
            std::io::stderr(),
            "Сбой сборщика ({status}), перезапуск {}/{RETRIES}",
            backoff.used
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_limit_applies_to_a_series_and_resets_after_stable_work() {
        let quick = Duration::from_secs(5);
        let mut b = Backoff::default();
        for seconds in [1, 2, 4] {
            assert_eq!(b.next(quick), Some(Duration::from_secs(seconds)));
        }
        assert_eq!(b.next(STABLE - Duration::from_millis(1)), None);
        for _ in 0..10 {
            assert_eq!(b.next(STABLE), Some(Duration::from_secs(1)));
        }
        assert_eq!(b.next(quick), Some(Duration::from_secs(2)));
    }

    #[test]
    fn restart_survives_a_busy_database_but_never_takes_over_a_session() {
        let dir = std::env::temp_dir().join(format!(
            "eles-supervisor-{}-{}",
            std::process::id(),
            store::now()
        ));
        std::fs::create_dir(&dir).unwrap();
        let cfg = Config {
            db: dir.join("data.sqlite"),
            ..Config::default()
        };
        let mut owner = None;
        // The very first worker failed before creating a session.
        assert!(next_step(&cfg, 10, &mut owner).is_err());
        let db = Connection::open(&cfg.db).unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        assert!(next_step(&cfg, 10, &mut owner).is_err());
        db.execute_batch(
            "INSERT INTO runs(profile,pid,started_ms,heartbeat_ms,state,calibration,interval_ms,timeout_ms)
             VALUES('A',10,1,1,'running','test',1000,0)",
        )
        .unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert_eq!(next_step(&cfg, 10, &mut owner).unwrap(), Next::Busy);
        db.execute_batch("ROLLBACK").unwrap();
        assert_eq!(next_step(&cfg, 10, &mut owner).unwrap(), Next::Restart);
        // Worker 11 exited before it could open its own session.
        assert_eq!(next_step(&cfg, 11, &mut owner).unwrap(), Next::Restart);
        db.execute_batch("UPDATE runs SET stop_requested=1")
            .unwrap();
        assert_eq!(next_step(&cfg, 11, &mut owner).unwrap(), Next::Stop);
        db.execute_batch("UPDATE runs SET stop_requested=0, pid=99")
            .unwrap();
        assert!(next_step(&cfg, 11, &mut owner).is_err());
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
