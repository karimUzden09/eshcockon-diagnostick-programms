use crate::{Config, Result, measure::Measurement, wire::Frame};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::fs::File;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const APP_ID: i64 = 0x454c4553;
const CALIBRATION: &str = "PRI+Unit7-v1/unverified";

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub struct Store {
    db: Connection,
    pub run: i64,
    profile: String,
    _lock: File,
}

/// Reserve the profile before publishing a new run. The two-profile demo
/// reserves both profiles first so a conflict on B cannot start A.
pub(crate) struct Reserved {
    db: Connection,
    profile: String,
    lock: File,
}

fn signature(db: &Connection) -> rusqlite::Result<(i64, i64)> {
    Ok((
        db.query_row("PRAGMA application_id", [], |r| r.get(0))?,
        db.query_row("PRAGMA user_version", [], |r| r.get(0))?,
    ))
}

fn init(db: &mut Connection, mode: &str) -> Result<()> {
    db.pragma_update(None, "foreign_keys", true)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let sig = signature(&tx)?;
    if sig == (0, 0) && !tx.prepare("SELECT 1 FROM sqlite_schema")?.exists([])? {
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute("INSERT INTO config VALUES(1,?)", [mode])?;
    } else if sig != (APP_ID, 1) {
        return Err("Посторонняя база или другая версия. Укажите новый файл через --db.".into());
    }
    let old: String = tx.query_row("SELECT mode FROM config WHERE id=1", [], |row| row.get(0))?;
    if old != mode {
        return Err(
            format!("База уже используется для {old}. Для {mode} нужен отдельный файл.").into(),
        );
    }
    tx.commit()?;
    let wal: String = db.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    if wal != "wal" {
        return Err("SQLite не поддерживает WAL в выбранной папке".into());
    }
    db.pragma_update(None, "synchronous", "FULL")?;
    Ok(())
}

impl Reserved {
    pub fn open(cfg: &Config, timeout: Option<Duration>) -> Result<Self> {
        let path = &cfg.db;
        if path.as_os_str().is_empty() || path == Path::new(":memory:") {
            return Err("Нужен файл SQLite".into());
        }
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        if let Some(timeout) = timeout {
            db.busy_timeout(timeout)?;
        }
        // Reject unrelated archives before creating a lock file or changing journal mode.
        if signature(&db)? != (APP_ID, 1) && db.prepare("SELECT 1 FROM sqlite_schema")?.exists([])?
        {
            return Err("Посторонняя база. Укажите новый файл через --db.".into());
        }
        let profile = format!("{:?}", cfg.profile);
        let mut lock_path = path.canonicalize()?.into_os_string();
        lock_path.push(format!(".{profile}.lock"));
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path)?;
        lock.try_lock().map_err(|e| {
            format!("Не удалось занять профиль {profile}. Проверьте другой процесс. {e}")
        })?;
        init(&mut db, cfg.mode())?;
        Ok(Self { db, profile, lock })
    }

    pub fn start(self, cfg: &Config) -> Result<Store> {
        let Self {
            mut db,
            profile,
            lock,
        } = self;
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE runs SET state='interrupted',stopped_ms=heartbeat_ms
             WHERE profile=? AND state='running'",
            [&profile],
        )?;
        tx.execute(
            "INSERT INTO runs(profile,port,pid,started_ms,heartbeat_ms,state,
                              calibration,interval_ms,timeout_ms)
             VALUES(?1,?2,?3,?4,?4,'running',?5,?6,?7)",
            params![
                profile,
                cfg.port,
                std::process::id(),
                now(),
                CALIBRATION,
                cfg.interval.as_millis() as i64,
                cfg.timeout.as_millis() as i64
            ],
        )?;
        let run = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Store {
            db,
            run,
            profile,
            _lock: lock,
        })
    }
}

impl Store {
    pub fn start(cfg: &Config) -> Result<Self> {
        Reserved::open(cfg, None)?.start(cfg)
    }
    pub fn heartbeat(&self) -> Result<bool> {
        let n = self.db.execute(
            "UPDATE runs SET heartbeat_ms=? WHERE id=? AND stop_requested=0 AND state='running'",
            params![now(), self.run],
        )?;
        Ok(n != 0)
    }
    pub fn finish(&self, ok: bool) -> Result<()> {
        self.db.execute(
            "UPDATE runs SET stopped_ms=?1,heartbeat_ms=?1,state=?2 WHERE id=?3",
            params![now(), if ok { "stopped" } else { "error" }, self.run],
        )?;
        Ok(())
    }
    pub fn event(&self, kind: &str, detail: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO events(run_id,profile,at_ms,kind,detail) VALUES(?,?,?,?,?)",
            params![self.run, self.profile, now(), kind, detail],
        )?;
        Ok(())
    }
    // Keep an unexpected telemetry layout for offline comparison with the
    // original installation, but never promote it to a valid measurement.
    pub fn rejected(&self, frame: &Frame, reason: &str) -> Result<()> {
        let payload = matches!(frame.raw.first(), Some(0x01 | 0x80)).then_some(&frame.raw);
        self.db.execute(
            "INSERT INTO events(run_id,profile,at_ms,kind,detail,seq,raw)
             VALUES(?,?,?,'payload',?,?,?)",
            params![self.run, self.profile, now(), reason, frame.seq, payload],
        )?;
        Ok(())
    }
    pub fn record(&self, frame: &Frame, measurement: Measurement) -> Result<()> {
        // Each independently verified block is durable even if the second one is lost.
        match measurement {
            Measurement::Instant(v) => {
                let [r1, r2, r3, r4] = v.flows;
                let [d1, d2, d3, d4, d5, d6, d7, d8, d9] = v.analog;
                let mut insert = self.db.prepare_cached(
                    "INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,
                                         d1,d2,d3,d4,d5,d6,d7,d8,d9,washing,overflow)
                     VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                )?;
                insert.execute(params![
                    self.run,
                    self.profile,
                    now(),
                    frame.seq,
                    frame.raw,
                    r1,
                    r2,
                    r3,
                    r4,
                    d1,
                    d2,
                    d3,
                    d4,
                    d5,
                    d6,
                    d7,
                    d8,
                    d9,
                    mask(&v.washing),
                    mask(&v.overflow)
                ])?;
            }
            Measurement::Counters(v) => {
                let [c1, c2, c3, c4] = v.raw;
                let [v1, v2, v3, v4] = v.volumes;
                self.db
                    .prepare_cached(
                        "INSERT INTO counters(run_id,profile,at_ms,seq,raw,c1,c2,c3,c4,v1,v2,v3,v4)
                    VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    )?
                    .execute(params![
                        self.run,
                        self.profile,
                        now(),
                        frame.seq,
                        frame.raw,
                        c1,
                        c2,
                        c3,
                        c4,
                        v1,
                        v2,
                        v3,
                        v4
                    ])?;
            }
        }
        Ok(())
    }
}

fn mask(active: &[bool]) -> u16 {
    active.iter().rev().fold(0, |n, b| (n << 1) | u16::from(*b))
}

pub fn inspect(cfg: &Config, stop: bool) -> Result<()> {
    let flag = if stop {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(&cfg.db, flag)?;
    if signature(&db)? != (APP_ID, 1) {
        return Err("Чужая база или другая версия".into());
    }
    let profile = format!("{:?}", cfg.profile);
    if stop {
        let n = db.execute(
            "UPDATE runs SET stop_requested=1 WHERE profile=? AND state='running'",
            [&profile],
        )?;
        if n == 0 {
            return Err("Для этого профиля нет активного сеанса".into());
        }
        println!("Профиль {profile} · запрошена остановка");
        return Ok(());
    }
    let db = db.unchecked_transaction()?;
    let (run, mode, state, pid, beat) = db
        .query_row(
            "SELECT r.id,mode,state,pid,heartbeat_ms FROM runs r CROSS JOIN config
         WHERE profile=? ORDER BY r.id DESC LIMIT 1",
            [&profile],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()?
        .ok_or("Нет сеансов для выбранного профиля")?;
    let state = if state == "running" && now() - beat > 10_000 {
        "нет отклика"
    } else {
        &state
    };
    println!("{profile} · {mode} · {state} · PID {pid} · сеанс {run}");
    let (samples, counters, crc) = db.query_row(
        "SELECT (SELECT count(*) FROM samples WHERE run_id=?1),
                (SELECT count(*) FROM counters WHERE run_id=?1),
                (SELECT count(*) FROM events WHERE run_id=?1 AND kind='crc')",
        [run],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        },
    )?;
    println!("Показаний {samples} · блоков счётчиков {counters} · ошибок CRC {crc}");
    if let Some(detail) = db
        .query_row(
            "SELECT detail FROM events WHERE run_id=? ORDER BY id DESC LIMIT 1",
            [run],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        println!("Последнее событие — {detail}");
    }
    if let Some((utc, r1, r2, r3, r4, mask)) = db
        .query_row(
            "SELECT utc,r1,r2,r3,r4,washing FROM readings WHERE run_id=? ORDER BY id DESC LIMIT 1",
            [run],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, u16>(5)?,
                ))
            },
        )
        .optional()?
    {
        println!("Последний приём · {utc} · R1–R4 {r1:.1} / {r2:.1} / {r3:.1} / {r4:.1} м³/ч");
        let filters = (1..=12)
            .filter(|n| mask & (1 << (n - 1)) != 0)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "Промывка фильтров · {} · калибровка не подтверждена",
            if mask == 0 { "нет" } else { &filters }
        );
    }
    Ok(())
}
