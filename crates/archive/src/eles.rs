//! One consistent, read-only snapshot of the ELES v1 collector database.
//! This adapter never accesses a serial port or starts a collector.
use eshkakon_telemetry::{CHANNELS, Channel, Source};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use std::cmp::Reverse;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct View {
    pub mode: String,
    /// In Source::index order.
    pub profiles: [Profile; 2],
    /// Latest runs only. Newest event first, including ties on the same millisecond.
    pub events: Vec<Log>,
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub state: State,
    /// Expected sampling interval for this run. Zero only when there is no run.
    pub interval_ms: i64,
    /// Last valid reading in this session, even after shutdown or loss of contact.
    /// Only State::Online permits treating it as a current reading.
    pub last: Option<Point>,
    /// Current session, oldest to newest.
    pub points: Vec<Point>,
    /// Last absolute volumes in m³. These are not hour/day/month totals.
    pub counters: Option<[f64; 4]>,
    /// CRC errors in this session.
    pub errors: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Absent,
    Waiting,
    Online,
    Stale,
    Stopped,
    Error,
}

impl State {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Absent => "Нет сеанса",
            Self::Waiting => "Ожидание",
            Self::Online => "На связи",
            Self::Stale => "Нет связи",
            Self::Stopped => "Остановлен",
            Self::Error => "Ошибка",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Point {
    pub at_ms: i64,
    pub values: [Option<f64>; CHANNELS.len()],
    /// Bit 0 represents filter 1. Several filters may be active at once.
    pub washing: u16,
    /// The two discrete inputs in wire order, RCHV 1000 and 300 m³.
    pub overflow: [bool; 2],
}

#[derive(Debug, Clone)]
pub struct Log {
    pub at_ms: i64,
    pub source: Source,
    pub kind: String,
    pub detail: String,
}

// Codes belong to the compile-time channel registry. Both D9 slots are
// unavailable: the scale is undefined on A and the wire payload ends at D8 on B.
pub(crate) fn reading_column(channel: Channel) -> &'static str {
    match channel {
        Channel::Chlorine => "NULL",
        _ => {
            channel
                .code()
                .split_once('·')
                .expect("profile and channel")
                .1
        }
    }
}

fn sql_error(err: rusqlite::Error) -> String {
    format!("Не удалось прочитать базу ЭЛЕС. {err}")
}

fn sidecar(path: &Path, suffix: &str) -> bool {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    Path::new(&name).exists()
}

fn open(path: &Path) -> Result<Connection, String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if !path.is_file() {
        return Err(format!("Нет файла базы ЭЛЕС «{}»", path.display()));
    }
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    // Even SQLITE_OPEN_READ_ONLY can create -wal and -shm beside a closed
    // WAL database. Only a checkpointed file with *no* live sidecars may
    // use immutable. An active collector must always be read through WAL.
    let wal = sidecar(&path, "-wal");
    let shm = sidecar(&path, "-shm");
    if wal != shm {
        return Err("Журнал SQLite ещё не готов. Дождитесь открытия базы сборщиком.".into());
    }
    if !wal {
        let mut header = [0; 20];
        std::fs::File::open(&path)
            .and_then(|mut file| file.read_exact(&mut header))
            .map_err(|_| "Ожидается непустая база ЭЛЕС версии 1")?;
        if header[18..] == [2, 2] {
            let path = path.to_str().ok_or("Недопустимое имя файла SQLite")?;
            #[cfg(windows)]
            let path = path
                .strip_prefix(r"\\?\")
                .unwrap_or(path)
                .replace('\\', "/");
            let name = path
                .replace('%', "%25")
                .replace('#', "%23")
                .replace('?', "%3F");
            return Connection::open_with_flags(
                format!("file:{name}?immutable=1"),
                flags | OpenFlags::SQLITE_OPEN_URI,
            )
            .map_err(sql_error);
        }
    }
    Connection::open_with_flags(path, flags).map_err(sql_error)
}

pub(crate) fn connection(path: &Path) -> Result<Connection, String> {
    let db = open(path)?;
    db.busy_timeout(Duration::from_millis(25))
        .map_err(sql_error)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")
        .map_err(sql_error)?;
    let id: i64 = db
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(sql_error)?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(sql_error)?;
    if (id, version) != (0x454c4553, 1) {
        return Err("Ожидается база сборщика ЭЛЕС версии 1".into());
    }
    let valid: bool = db
        .query_row(
            "SELECT count(*)=1 AND min(id)=1 AND min(mode) IN ('demo','poll','passive')
          AND (SELECT count(*) FROM sqlite_schema WHERE type='table'
               AND name IN ('config','runs','samples','counters','events'))=5 FROM config",
            [],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    if !valid {
        return Err("Неверная структура базы или режим сборщика ЭЛЕС".into());
    }
    Ok(db)
}

pub fn read(path: &Path, now_ms: i64) -> Result<View, String> {
    let mut db = connection(path)?;
    let tx = db.transaction().map_err(sql_error)?;
    let mode: String = tx
        .query_row("SELECT mode FROM config WHERE id=1", [], |r| r.get(0))
        .map_err(sql_error)?;
    let mut events = Vec::new();
    let mut profile = |source| load(&tx, source, &mode, now_ms, &mut events).map_err(sql_error);
    let profiles = [profile(Source::A)?, profile(Source::B)?];
    events.sort_by_key(|(id, log)| Reverse((log.at_ms, *id)));
    let events = events
        .into_iter()
        .take(120)
        .map(|(_, event)| event)
        .collect();
    Ok(View {
        mode,
        profiles,
        events,
    })
}

struct Run {
    id: i64,
    state: String,
    started: i64,
    beat: i64,
    interval: i64,
    timeout: i64,
}

impl Run {
    fn status(&self, mode: &str, now: i64, point: Option<&Point>, lost: bool) -> State {
        match self.state.as_str() {
            "stopped" | "interrupted" => return State::Stopped,
            "running" => {}
            _ => return State::Error,
        }
        // Keep the collector's 10 s liveness rule independent of polling.
        // An update can land just after the caller sampled its clock.
        let fresh = |at, limit| (-1000..=limit).contains(&now.saturating_sub(at));
        let limit = match mode {
            "demo" => self.interval.saturating_mul(3).max(2000),
            "passive" => self.timeout,
            _ => self.interval.saturating_add(self.timeout),
        };
        if lost
            || !fresh(self.beat, 10_000)
            || !fresh(point.map_or(self.started, |p| p.at_ms), limit)
        {
            State::Stale
        } else if point.is_none() {
            State::Waiting
        } else {
            State::Online
        }
    }
}

struct EventSummary {
    crc: u64,
    lost: bool,
    overflow_logged: bool,
}

fn event_summary(db: &Connection, run: i64, profile: &str) -> rusqlite::Result<EventSummary> {
    let indexed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index'
            AND tbl_name='events' AND name='events_run_kind')",
        [],
        |r| r.get(0),
    )?;
    if !indexed {
        // Older v1 files are read-only. Summarize them in one pass instead of
        // scanning the whole session separately for each missing event type.
        return db.query_row(
            "SELECT count(*) FILTER(WHERE kind='crc'),
                    coalesce(max(id) FILTER(WHERE kind IN ('timeout','io')),0)
                      > coalesce(max(id) FILTER(WHERE kind='online'),0),
                    count(*) FILTER(WHERE kind IN ('overflow_on','overflow_off')) > 0
             FROM events WHERE run_id=? AND profile=?",
            params![run, profile],
            |r| {
                Ok(EventSummary {
                    crc: r.get(0)?,
                    lost: r.get(1)?,
                    overflow_logged: r.get(2)?,
                })
            },
        );
    }

    // A single IN (...) ORDER BY id DESC can walk every unrelated event in
    // the session. Seek straight to the last row of each (run_id, kind).
    let mut stmt = db.prepare_cached(
        "SELECT id FROM events INDEXED BY events_run_kind
         WHERE run_id=?1 AND kind=?2 AND profile=?3 ORDER BY id DESC LIMIT 1",
    )?;
    let mut latest = |kind: &str| {
        stmt.query_row(params![run, kind, profile], |r| r.get::<_, i64>(0))
            .optional()
    };
    Ok(EventSummary {
        crc: db.query_row(
            "SELECT count(*) FROM events INDEXED BY events_run_kind
             WHERE run_id=? AND kind='crc' AND profile=?",
            params![run, profile],
            |r| r.get(0),
        )?,
        lost: latest("timeout")?.max(latest("io")?) > latest("online")?,
        overflow_logged: latest("overflow_on")?.is_some() || latest("overflow_off")?.is_some(),
    })
}

// Old v1 sessions stored the bits without emitting transitions. Reconstruct
// only what was observed in the visible sample window, never mutate the DB.
fn legacy_overflow(source: Source, points: &[Point], events: &mut Vec<(i64, Log)>) {
    let mut previous = [false; 2];
    for (i, point) in points.iter().enumerate() {
        for (index, capacity) in [1000, 300].into_iter().enumerate() {
            let active = point.overflow[index];
            if active == previous[index] {
                continue;
            }
            let state = match (active, i) {
                (true, 0) => "активен в начале выборки",
                (true, _) => "обнаружен",
                (false, _) => "снят",
            };
            events.push((
                0,
                Log {
                    at_ms: point.at_ms,
                    source,
                    kind: if active {
                        "overflow_on"
                    } else {
                        "overflow_off"
                    }
                    .into(),
                    detail: format!("Перелив РЧВ {capacity} м³ {state} (по замерам)"),
                },
            ));
        }
        previous = point.overflow;
    }
}

fn load(
    db: &Connection,
    source: Source,
    mode: &str,
    now: i64,
    events: &mut Vec<(i64, Log)>,
) -> rusqlite::Result<Profile> {
    let name = format!("{source:?}");
    let run = db
        .query_row(
            "SELECT id,state,started_ms,heartbeat_ms,interval_ms,timeout_ms
         FROM runs WHERE profile=? ORDER BY id DESC LIMIT 1",
            [&name],
            |r| {
                Ok(Run {
                    id: r.get(0)?,
                    state: r.get(1)?,
                    started: r.get(2)?,
                    beat: r.get(3)?,
                    interval: r.get(4)?,
                    timeout: r.get(5)?,
                })
            },
        )
        .optional()?;
    let Some(run) = run else {
        return Ok(Profile {
            state: State::Absent,
            interval_ms: 0,
            last: None,
            points: vec![],
            counters: None,
            errors: 0,
        });
    };
    let key = params![run.id, name];
    let mut stmt = db.prepare_cached(
        "SELECT at_ms,washing,overflow,r1,r2,r3,r4,d1,d2,d3,d4,d5,d6,d7,d8,d9
         FROM samples WHERE run_id=? AND profile=? ORDER BY id DESC LIMIT 301",
    )?;
    let mut columns = Vec::new();
    for (index, channel) in CHANNELS.iter().copied().enumerate() {
        let column = reading_column(channel);
        if channel.source() == source && column != "NULL" {
            columns.push((index, stmt.column_index(column)?));
        }
    }
    let mut points = stmt
        .query_map(key, |row| point(row, &columns))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    points.reverse();
    let last = points.last().cloned();
    let counters = db.query_row(
        "SELECT v1,v2,v3,v4 FROM counters WHERE run_id=? AND profile=? ORDER BY id DESC LIMIT 1",
        key, |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]),
    ).optional()?;
    let summary = event_summary(db, run.id, &name)?;
    if !summary.overflow_logged {
        legacy_overflow(source, &points, events);
    }
    let state = run.status(mode, now, last.as_ref(), summary.lost);
    let mut logs = db.prepare_cached(
        "SELECT id,at_ms,kind,detail FROM events WHERE run_id=? AND profile=? ORDER BY id DESC LIMIT 120"
    )?;
    for log in logs.query_map(key, |r| {
        Ok((
            r.get(0)?,
            Log {
                source,
                at_ms: r.get(1)?,
                kind: r.get(2)?,
                detail: r.get(3)?,
            },
        ))
    })? {
        events.push(log?);
    }
    Ok(Profile {
        state,
        interval_ms: run.interval,
        last,
        points,
        counters,
        errors: summary.crc,
    })
}

fn point(row: &Row<'_>, columns: &[(usize, usize)]) -> rusqlite::Result<Point> {
    let mut values = [None; CHANNELS.len()];
    for &(index, column) in columns {
        values[index] = row.get::<_, Option<f64>>(column)?.filter(|v| v.is_finite());
    }
    let overflow: u8 = row.get(2)?;
    Ok(Point {
        at_ms: row.get(0)?,
        values,
        washing: row.get(1)?,
        overflow: [overflow & 1 != 0, overflow & 2 != 0],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "eles_view_{}_{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir.join("Тест №1 #10%.sqlite"))
        }

        fn writer(&self) -> Connection {
            let db = Connection::open(&self.0).unwrap();
            db.execute_batch(include_str!("../../collector/src/schema.sql"))
                .unwrap();
            db.execute_batch(
                "INSERT INTO config VALUES(1,'demo');
                 INSERT INTO runs(id,profile,pid,started_ms,heartbeat_ms,state,calibration,interval_ms,timeout_ms)
                 VALUES(1,'A',1,0,500,'running','test',1000,0);"
            ).unwrap();
            db
        }

        fn view(&self, now: i64) -> View {
            read(&self.0, now).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    const SAMPLE: &str =
        "INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,d1,d2,d3,d4,d5,d6,d7,d8,d9,washing,overflow)
         VALUES(1,'A',500,0,zeroblob(31),11,12,0,14,1,2,3,4,5,6,7,8,9,2049,0);";

    #[test]
    fn read_only_wal_snapshots_follow_commits_without_creating_files() {
        let path = Fixture::new();
        assert!(read(&path.0, 0).is_err());
        assert!(!path.0.exists());
        let writer = path.writer();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; BEGIN IMMEDIATE;")
            .unwrap();
        writer.execute_batch(SAMPLE).unwrap();
        let db = connection(&path.0).unwrap();
        assert!(db.is_readonly(rusqlite::MAIN_DB).unwrap());
        assert!(db.execute("DELETE FROM runs", []).is_err());
        drop(db);
        let before = path.view(500);
        assert_eq!(before.profiles[0].state, State::Waiting);
        assert_eq!(before.profiles[1].state, State::Absent);
        assert!(before.profiles[0].last.is_none());
        writer.execute_batch("COMMIT").unwrap();
        assert_eq!(path.view(500).profiles[0].state, State::Online);
        writer
            .execute_batch("UPDATE runs SET state='stopped'")
            .unwrap();
        drop(writer);
        let saved = fs::read(&path.0).unwrap();
        let closed = path.view(500);
        assert_eq!(closed.profiles[0].state, State::Stopped);
        assert_eq!(closed.profiles[0].last.as_ref().unwrap().at_ms, 500);
        assert_eq!(saved, fs::read(&path.0).unwrap());
        assert_eq!(fs::read_dir(path.0.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn channel_assignment_zeroes_and_absent_d9_are_preserved() {
        use Channel::*;
        let path = Fixture::new();
        let db = path.writer();
        db.execute_batch(SAMPLE).unwrap();
        db.execute_batch(
            "INSERT INTO runs(id,profile,pid,started_ms,heartbeat_ms,state,calibration,interval_ms,timeout_ms)
             VALUES(2,'B',1,0,800,'running','test',1000,0);
             INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,d1,d2,d3,d4,d5,d6,d7,d8,d9,washing,overflow)
             VALUES(2,'B',800,0,zeroblob(29),21,22,23,24,101,102,103,104,-5,106,NULL,108,109,0,0);
             INSERT INTO counters(run_id,profile,at_ms,seq,raw,c1,c2,c3,c4,v1,v2,v3,v4)
             VALUES(1,'A',900,0,zeroblob(19),0,1,2,3,0,0.5,1,1.5);"
        ).unwrap();
        let view = path.view(1000);
        let a = view.profiles[0].last.as_ref().unwrap();
        let b = view.profiles[1].last.as_ref().unwrap();
        assert_eq!(a.washing, 2049);
        assert_eq!(a.values[Flow(Source::A, 3).index()], Some(0.));
        assert_eq!(a.values[Section(1).index()], Some(7.));
        assert_eq!(a.values[Section(3).index()], Some(5.));
        assert_eq!(a.values[Reservoir.index()], None);
        assert_eq!(b.values[Reservoir.index()], Some(103.));
        assert_eq!(b.values[Flow(Source::B, 2).index()], Some(22.));
        assert_eq!(b.values[AirTemp.index()], Some(-5.));
        assert_eq!(b.values[TurbidityIn.index()], None);
        assert_eq!(b.values[Chlorine.index()], None);
        assert_eq!(b.values[Tank1000.index()], None);
        assert_eq!(view.profiles[0].counters, Some([0., 0.5, 1., 1.5]));
        assert_eq!(view.profiles[1].counters, None);
        let later = path.view(3600);
        assert_eq!(later.profiles[0].state, State::Stale);
        assert_eq!(later.profiles[1].state, State::Online);
    }

    #[test]
    fn lost_contact_recovery_and_restart_do_not_reuse_prior_measurements() {
        let path = Fixture::new();
        let db = path.writer();
        db.execute_batch(SAMPLE).unwrap();
        let event = |kind| {
            db.execute(
                "INSERT INTO events(run_id,profile,at_ms,kind,detail) VALUES(1,'A',501,?,'test')",
                [kind],
            )
            .unwrap();
        };
        event("crc");
        event("timeout");
        let lost = path.view(502);
        assert_eq!(lost.profiles[0].state, State::Stale);
        assert_eq!(lost.profiles[0].errors, 1);
        assert_eq!(lost.profiles[0].last.as_ref().unwrap().at_ms, 500);
        event("io");
        event("open");
        assert_eq!(path.view(503).profiles[0].state, State::Stale);
        db.execute_batch(SAMPLE).unwrap();
        event("online");
        assert_eq!(path.view(504).profiles[0].state, State::Online);
        db.execute_batch(
            "UPDATE runs SET state='interrupted';
             INSERT INTO runs(id,profile,pid,started_ms,heartbeat_ms,state,calibration,interval_ms,timeout_ms)
             VALUES(2,'A',2,505,505,'running','test',1000,0);"
        ).unwrap();
        let restarted = path.view(506);
        assert!(restarted.events.is_empty());
        assert_eq!(restarted.profiles[0].state, State::Waiting);
        assert!(restarted.profiles[0].points.is_empty());
        assert!(restarted.profiles[0].last.is_none());
        assert_eq!(restarted.profiles[0].errors, 0);
    }

    #[test]
    fn heartbeat_and_receive_deadlines_are_independent() {
        let path = Fixture::new();
        let db = path.writer();
        db.execute_batch(SAMPLE).unwrap();
        db.execute_batch("UPDATE config SET mode='passive'; UPDATE runs SET timeout_ms=65000;")
            .unwrap();
        assert_eq!(path.view(10_501).profiles[0].state, State::Stale);
        db.execute_batch("UPDATE runs SET heartbeat_ms=65500;")
            .unwrap();
        assert_eq!(path.view(65_499).profiles[0].state, State::Online);
        assert_eq!(path.view(65_501).profiles[0].state, State::Stale);
        db.execute_batch(
            "UPDATE config SET mode='poll'; UPDATE runs SET heartbeat_ms=25500,interval_ms=20000,timeout_ms=5000;"
        ).unwrap();
        assert_eq!(path.view(25_499).profiles[0].state, State::Online);
        assert_eq!(path.view(25_501).profiles[0].state, State::Stale);
        db.execute_batch("UPDATE runs SET state='error'").unwrap();
        assert_eq!(path.view(25_502).profiles[0].state, State::Error);
    }

    #[test]
    fn overflow_is_profile_specific_and_legacy_events_are_only_derived_if_needed() {
        let path = Fixture::new();
        let db = path.writer();
        db.execute_batch(
            "DROP INDEX events_run_kind;
             UPDATE runs SET interval_ms=20000;
             INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,washing,overflow)
             VALUES(1,'A',100,0,zeroblob(31),0,0,0,0,0,3),
                   (1,'A',200,1,zeroblob(31),0,0,0,0,0,3),
                   (1,'A',300,2,zeroblob(31),0,0,0,0,0,2);",
        )
        .unwrap();
        let v = path.view(500);
        assert_eq!(v.profiles[0].interval_ms, 20000);
        assert_eq!(v.profiles[1].interval_ms, 0);
        assert_eq!(v.profiles[0].points[0].overflow, [true, true]);
        assert_eq!(v.profiles[0].last.as_ref().unwrap().overflow, [false, true]);
        assert_eq!(v.events.len(), 3);
        assert_eq!(v.events[0].kind, "overflow_off");
        assert!(v.events[0].detail.contains("1000"));
        assert!(v.events.iter().all(|e| e.source == Source::A));
        assert!(
            v.events[1..]
                .iter()
                .all(|e| e.kind == "overflow_on" && e.at_ms == 100)
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );

        db.execute_batch(
            "CREATE INDEX events_run_kind ON events(run_id,kind,id);
             INSERT INTO events(run_id,profile,at_ms,kind,detail)
             VALUES(1,'A',100,'overflow_on','one'),(1,'A',100,'overflow_on','two'),
                   (1,'A',300,'overflow_off','three');",
        )
        .unwrap();
        let v = path.view(500);
        assert_eq!(v.events.len(), 3);
        assert_eq!(v.events[0].detail, "three");
        assert_eq!(v.events[1].detail, "two");
    }

    #[test]
    fn unrelated_traffic_cannot_hide_a_lost_connection_or_change_crc_counts() {
        let path = Fixture::new();
        let db = path.writer();
        db.execute_batch(SAMPLE).unwrap();
        db.execute_batch(
            "INSERT INTO events(run_id,profile,at_ms,kind,detail)
             VALUES(1,'A',100,'crc',''),(1,'A',200,'online',''),(1,'A',300,'timeout','');
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<20000)
             INSERT INTO events(run_id,profile,at_ms,kind,detail)
             SELECT 1,'A',400,'address','' FROM n;",
        )
        .unwrap();
        for indexed in [true, false] {
            if !indexed {
                db.execute_batch("DROP INDEX events_run_kind;").unwrap();
            }
            let v = path.view(501);
            assert_eq!(v.profiles[0].state, State::Stale);
            assert_eq!(v.profiles[0].errors, 1);
        }
        db.execute_batch(
            "INSERT INTO events(run_id,profile,at_ms,kind,detail)
                          VALUES(1,'A',502,'online','')",
        )
        .unwrap();
        assert_eq!(path.view(503).profiles[0].state, State::Online);
    }

    #[test]
    fn event_and_sample_windows_have_stable_bounds() {
        let path = Fixture::new();
        let db = path.writer();
        db.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<310)
             INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,washing,overflow)
             SELECT 1,'A',i,0,zeroblob(31),i,0,0,0,0,0 FROM n;
             INSERT INTO events(run_id,profile,at_ms,kind,detail)
             SELECT 1,'A',500,'crc',at_ms FROM samples ORDER BY id;",
        )
        .unwrap();
        let view = path.view(501);
        let p = &view.profiles[0];
        assert_eq!(p.points.len(), 301);
        assert_eq!(p.points[0].at_ms, 10);
        assert_eq!(p.last.as_ref().unwrap().at_ms, 310);
        assert_eq!(p.errors, 310);
        assert_eq!(view.events.len(), 120);
        assert_eq!(view.events[0].detail, "310");
        assert_eq!(view.events[119].detail, "191");
    }

    #[test]
    fn packaged_example_uses_latest_sessions_and_marks_both_as_stopped() {
        let path = eshkakon_test_fixtures::example();
        let view = read(&path, i64::MAX).unwrap();
        assert_eq!(view.mode, "demo");
        let [a, b] = view.profiles;
        assert_eq!((a.state, b.state), (State::Stopped, State::Stopped));
        assert_eq!((a.points.len(), b.points.len()), (10, 144));
        assert_eq!((a.errors, b.errors), (2, 0));
        assert!(a.counters.is_some() && b.counters.is_some());
        assert!(b.last.unwrap().values[Channel::Chlorine.index()].is_none());
    }

    #[test]
    fn rejects_wrong_schema_unknown_mode_and_exclusive_lock() {
        let path = Fixture::new();
        let db = path.writer();
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let t = std::time::Instant::now();
        assert!(read(&path.0, 10).is_err());
        assert!(t.elapsed() < Duration::from_secs(1));
        db.execute_batch("ROLLBACK; PRAGMA user_version=2;")
            .unwrap();
        assert!(read(&path.0, 10).is_err());
        db.execute_batch("PRAGMA user_version=1; PRAGMA application_id=0;")
            .unwrap();
        assert!(read(&path.0, 10).is_err());
        db.execute_batch(
            "PRAGMA application_id=0x454c4553; PRAGMA ignore_check_constraints=ON;
             UPDATE config SET mode='other';",
        )
        .unwrap();
        assert!(read(&path.0, 10).is_err());
    }
}
