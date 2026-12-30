//! Optional, bounded process recovery. A busy database is handled in the
//! worker itself, so lock contention does not discard its in-memory queue.
use crate::{Config, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const RETRIES: u32 = 3;

// Check ownership again after the delay. Never take over another session
// or restart on a configuration error that prevented the first run.
fn restartable(cfg: &Config, pid: u32) -> Result<bool> {
    let db = Connection::open_with_flags(&cfg.db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let row = db
        .query_row(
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
        .optional()?;
    match row {
        Some((owner, state, stop)) if owner == pid => {
            Ok(!stop && matches!(state.as_str(), "error" | "running"))
        }
        _ => Err("Сеанс не был открыт или профиль занят другим процессом.".into()),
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
    let mut retries = 0;
    while !stopped() {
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
        if stopped() || retries == RETRIES {
            return Err(
                format!("Сборщик завершился со сбоем ({status}), перезапусков {retries}").into(),
            );
        }
        for _ in 0..(10 << retries) {
            if stopped() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !restartable(cfg, pid)? {
            break;
        }
        retries += 1;
        let _ = writeln!(
            std::io::stderr(),
            "Сбой сборщика ({status}), перезапуск {retries}/{RETRIES}"
        );
    }
    Ok(())
}
