//! SQLite may have only one writer at a time. Sample timestamps are assigned
//! on arrival and kept through retries, not taken when the lock is released.
use super::{Store, now};
use crate::{Result, measure::Measurement, wire::Frame};
use rusqlite::{Connection, Error, ErrorCode, TransactionBehavior, params};
use std::collections::VecDeque;
use std::thread;
use std::time::{Duration, Instant};

const CAPACITY: usize = 1024;
const HEARTBEAT: Duration = Duration::from_secs(2);
/// The unknown tail may contain a live reading. Its bytes are always kept in
/// counters.raw, so the journal needs only an occasional note of a change.
const TAIL_NOTE_MS: i64 = 10 * 60_000;

enum Row {
    Measurement(Frame, Box<Measurement>),
    Event {
        kind: &'static str,
        detail: String,
        frame: Option<Frame>,
    },
}

struct Retry {
    since: Instant,
    next: Instant,
    delay: Duration,
    lost_samples: u64,
    lost_counters: u64,
    lost_events: u64,
}

/// What the journal already says about the inputs and the undeciphered tail.
#[derive(Clone, Copy, Default)]
struct Noted {
    overflow: [bool; 2],
    tail: Option<[u8; 6]>,
    tail_at: Option<i64>,
}

impl Noted {
    /// True for the first extended block and for later changes, but not more
    /// often than TAIL_NOTE_MS. A plain block makes the next tail new again.
    fn new_tail(&mut self, at: i64, raw: &[u8]) -> bool {
        let tail = raw.get(19..25).and_then(|b| b.try_into().ok());
        if tail.is_none() {
            self.tail = None;
            return false;
        }
        // abs() also covers a PC clock that was set back.
        let due = self
            .tail_at
            .is_none_or(|t| at.saturating_sub(t).saturating_abs() >= TAIL_NOTE_MS);
        if tail == self.tail || !due {
            return false;
        }
        self.tail = tail;
        self.tail_at = Some(at);
        true
    }
}

pub(super) struct Writer {
    pending: VecDeque<(i64, Row)>,
    retry: Option<Retry>,
    next_beat: Instant,
    noted: Noted,
    foreign_frames: u64,
    first_foreign: Option<i64>,
    dropped_samples: u64,
}

impl Default for Writer {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            retry: None,
            next_beat: Instant::now() + HEARTBEAT,
            noted: Noted::default(),
            foreign_frames: 0,
            first_foreign: None,
            dropped_samples: 0,
        }
    }
}

pub(crate) fn busy(e: &Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

impl Store {
    // Checking for a stop request does not need a write lock.
    pub fn running(&self) -> Result<bool> {
        match self.db.query_row(
            "SELECT state='running' AND stop_requested=0 FROM runs WHERE id=?",
            [self.run],
            |r| r.get(0),
        ) {
            Ok(active) => Ok(active),
            Err(e) if busy(&e) => Ok(true),
            Err(e) => Err(e.into()),
        }
    }

    pub fn event(&mut self, kind: &'static str, detail: &str) -> Result<()> {
        self.enqueue(Row::Event {
            kind,
            detail: detail.into(),
            frame: None,
        })
    }

    pub fn rejected(&mut self, frame: Frame, reason: String) -> Result<()> {
        self.enqueue(Row::Event {
            kind: "payload",
            detail: reason,
            frame: Some(frame),
        })
    }

    pub fn record(&mut self, frame: Frame, measurement: Measurement) -> Result<()> {
        self.enqueue(Row::Measurement(frame, Box::new(measurement)))
    }

    pub fn foreign_frame(&mut self) -> Result<()> {
        let w = &mut self.writer;
        w.foreign_frames += 1;
        if w.foreign_frames == 1 {
            // Keep the first occurrence even if the bounded queue overflows.
            w.first_foreign = Some(now());
            self.tick()?;
        }
        // Repeated echoes only update an in-memory counter until heartbeat or stop.
        Ok(())
    }

    pub fn dropped_samples(&self) -> u64 {
        self.writer.dropped_samples
    }

    pub fn caught_up(&self) -> bool {
        self.writer.retry.is_none()
    }

    fn enqueue(&mut self, row: Row) -> Result<()> {
        let w = &mut self.writer;
        if w.pending.len() == CAPACITY {
            // Keep the newest data, and make any loss visible after recovery.
            let retry = w.retry.as_mut().expect("only busy writes can accumulate");
            match w.pending.pop_front().unwrap().1 {
                Row::Measurement(_, m) if matches!(*m, Measurement::Instant(_)) => {
                    retry.lost_samples += 1;
                    w.dropped_samples += 1;
                }
                Row::Measurement(..) => retry.lost_counters += 1,
                Row::Event { .. } => retry.lost_events += 1,
            }
        }
        w.pending.push_back((now(), row));
        self.tick()
    }

    // Called even on idle ports and during reconnect waits.
    pub fn tick(&mut self) -> Result<()> {
        let w = &self.writer;
        let due = w.retry.as_ref().map_or_else(
            || !w.pending.is_empty() || w.first_foreign.is_some() || Instant::now() >= w.next_beat,
            |r| Instant::now() >= r.next,
        );
        if due {
            self.flush(None)?;
        }
        Ok(())
    }

    fn flush(&mut self, finish: Option<bool>) -> Result<()> {
        match self.commit(finish) {
            Ok(()) => Ok(()),
            Err(e) if busy(&e) => {
                let t = Instant::now();
                let retry = self.writer.retry.get_or_insert(Retry {
                    since: t,
                    next: t,
                    delay: Duration::from_millis(50),
                    lost_samples: 0,
                    lost_counters: 0,
                    lost_events: 0,
                });
                retry.next = t + retry.delay;
                retry.delay = (retry.delay * 2).min(Duration::from_secs(1));
                Ok(())
            }
            Err(e) => {
                // A permanent SQL error must not poison the subsequent attempt
                // to persist an error event and mark the session as failed.
                let pending = self.writer.pending.len();
                self.writer.pending.clear();
                self.writer.retry = None;
                Err(format!(
                    "Ошибка SQLite в сеансе {}. Не записано строк из буфера: {pending}. {e}",
                    self.run
                )
                .into())
            }
        }
    }

    fn commit(&mut self, finish: Option<bool>) -> rusqlite::Result<()> {
        let w = &mut self.writer;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sink = Sink {
            db: &tx,
            run: self.run,
            profile: &self.profile,
        };
        // Update the edge detectors only after the entire batch has committed.
        // A rolled-back commit must replay the same transitions.
        let mut noted = w.noted;
        if let Some(at) = w.first_foreign {
            sink.event(at, "address", "Кадр другой линии или эхо", None, None)?;
        }
        for (at, row) in &w.pending {
            match row {
                Row::Measurement(frame, measurement) => {
                    sink.record(*at, frame, **measurement, &mut noted)?;
                }
                Row::Event {
                    kind,
                    detail,
                    frame,
                } => {
                    let seq = frame.as_ref().map(|f| f.seq);
                    let raw = frame
                        .as_ref()
                        .filter(|f| matches!(f.raw.first(), Some(0x01 | 0x80)))
                        .map(|f| f.raw.as_slice());
                    sink.event(*at, kind, detail, seq, raw)?;
                }
            }
        }
        if let Some(r) = &w.retry {
            let at = now();
            let delay = r.since.elapsed().as_millis();
            let detail = format!("Запись в SQLite возобновлена через {delay} мс");
            sink.event(at, "db_recovered", &detail, None, None)?;
            // The journal shows the latest row first. Keep losses visible
            // as a warning, separately from the green recovery message.
            if r.lost_samples != 0 || r.lost_counters != 0 || r.lost_events != 0 {
                let losses = format!(
                    "Потеряно замеров {}, блоков счётчиков {}, событий {}",
                    r.lost_samples, r.lost_counters, r.lost_events
                );
                sink.event(at, "db_loss", &losses, None, None)?;
            }
        }
        let beat = Instant::now() >= w.next_beat || w.retry.is_some() || w.first_foreign.is_some();
        if beat || finish.is_some() {
            let state = finish.map(|ok| if ok { "stopped" } else { "error" });
            tx.execute(
                "UPDATE runs SET heartbeat_ms=?1, foreign_frames=?2, dropped_samples=?3,
                    state=COALESCE(?4,state), stopped_ms=CASE WHEN ?4 IS NULL THEN stopped_ms ELSE ?1 END
                 WHERE id=?5",
                params![now(), w.foreign_frames, w.dropped_samples, state, self.run],
            )?;
        }
        tx.commit()?;
        if beat {
            w.next_beat = Instant::now() + HEARTBEAT;
        }
        w.noted = noted;
        w.pending.clear();
        w.first_foreign = None;
        w.retry = None;
        Ok(())
    }

    pub fn finish(&mut self, ok: bool) -> Result<()> {
        self.finish_with_timeout(ok, Duration::from_secs(10))
    }

    pub fn finish_with_timeout(&mut self, ok: bool, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            self.flush(Some(ok))?;
            let Some(retry) = &self.writer.retry else {
                return Ok(());
            };
            if Instant::now() >= deadline {
                return Err(format!(
                    "SQLite остаётся занятой. Не удалось завершить сеанс {} за {} мс. Не сохранено записей: {}, ранее потеряно показаний: {}",
                    self.run, timeout.as_millis(), self.writer.pending.len(), self.dropped_samples()
                ).into());
            }
            thread::sleep(
                retry
                    .next
                    .min(deadline)
                    .saturating_duration_since(Instant::now()),
            );
        }
    }
}

struct Sink<'a> {
    db: &'a Connection,
    run: i64,
    profile: &'a str,
}

impl Sink<'_> {
    fn event(
        &self,
        at: i64,
        kind: &str,
        detail: &str,
        seq: Option<u8>,
        raw: Option<&[u8]>,
    ) -> rusqlite::Result<()> {
        self.db.prepare_cached(
            "INSERT INTO events(run_id,profile,at_ms,kind,detail,seq,raw) VALUES(?,?,?,?,?,?,?)"
        )?.execute(params![self.run, self.profile, at, kind, detail, seq, raw])?;
        Ok(())
    }

    fn record(
        &self,
        at: i64,
        frame: &Frame,
        measurement: Measurement,
        noted: &mut Noted,
    ) -> rusqlite::Result<()> {
        match measurement {
            Measurement::Instant(v) => {
                let [r1, r2, r3, r4] = v.flows;
                let [d1, d2, d3, d4, d5, d6, d7, d8, d9] = v.analog;
                self.db
                    .prepare_cached(
                        "INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,
                                         d1,d2,d3,d4,d5,d6,d7,d8,d9,washing,overflow)
                     VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    )?
                    .execute(params![
                        self.run,
                        self.profile,
                        at,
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
                for (i, volume) in [1000, 300].into_iter().enumerate() {
                    if v.overflow[i] == noted.overflow[i] {
                        continue;
                    }
                    let (kind, suffix) = if v.overflow[i] {
                        ("overflow_on", "")
                    } else {
                        ("overflow_off", " снят")
                    };
                    let detail = format!("Перелив РЧВ {volume} м³{suffix}");
                    self.event(at, kind, &detail, Some(frame.seq), None)?;
                }
                noted.overflow = v.overflow;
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
                        at,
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
                if noted.new_tail(at, &frame.raw) {
                    self.event(
                        at,
                        "extended",
                        "Блок счётчиков 25 байт, 6 байтов не расшифрованы",
                        Some(frame.seq),
                        None,
                    )?;
                }
            }
        }
        Ok(())
    }
}

fn mask(active: &[bool]) -> u16 {
    active.iter().rev().fold(0, |n, b| (n << 1) | u16::from(*b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, measure};
    use std::fs;

    fn scratch(tag: &str, check: impl FnOnce(&Config)) {
        let path = std::env::temp_dir().join(format!(
            "eles-writer-{tag}-{}-{}",
            std::process::id(),
            now()
        ));
        fs::create_dir(&path).unwrap();
        check(&Config {
            db: path.join("data.sqlite"),
            ..Config::default()
        });
        fs::remove_dir_all(path).unwrap();
    }

    fn scalar(db: &Connection, sql: &str) -> i64 {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn migrates_existing_v1_only_when_writing_in_the_same_mode() {
        scratch("migrate", |cfg| {
            let db = Connection::open(&cfg.db).unwrap();
            db.execute_batch(include_str!("../schema.sql")).unwrap();
            db.execute_batch("
                DROP INDEX events_run_kind;
                ALTER TABLE runs DROP COLUMN foreign_frames;
                ALTER TABLE runs DROP COLUMN dropped_samples;
                INSERT INTO config VALUES(1, 'passive');
                INSERT INTO runs(profile,pid,started_ms,heartbeat_ms,state,calibration,interval_ms,timeout_ms)
                VALUES('B',1,1,1,'stopped','test',20000,1000);
                INSERT INTO events(run_id,profile,at_ms,kind,detail)
                VALUES(1,'B',1,'address','echo'),(1,'B',2,'address','echo');
            ").unwrap();
            assert!(Store::start(cfg).is_err());
            assert_eq!(
                scalar(
                    &db,
                    "SELECT count(*) FROM pragma_table_info('runs') WHERE name='foreign_frames'"
                ),
                0
            );
            db.execute("UPDATE config SET mode='demo'", []).unwrap();
            for _ in 0..2 {
                let mut store = Store::start(cfg).unwrap();
                store.finish(true).unwrap();
            }
            assert_eq!(scalar(&db, "PRAGMA user_version"), 1);
            assert_eq!(scalar(&db, "SELECT foreign_frames FROM runs WHERE id=1"), 2);
            assert_eq!(scalar(&db, "SELECT count(*) FROM events"), 2);
            assert_eq!(
                scalar(
                    &db,
                    "SELECT COUNT(*) FROM runs WHERE dropped_samples=0 AND foreign_frames=0"
                ),
                2
            );
            assert_eq!(
                scalar(
                    &db,
                    "SELECT COUNT(*) FROM pragma_index_info('events_run_kind')"
                ),
                3
            );
        });
    }

    #[test]
    fn stop_checks_are_read_only_and_idle_heartbeat_is_throttled() {
        scratch("beat", |cfg| {
            let mut store = Store::start(cfg).unwrap();
            let before = store.db.total_changes();
            store.writer.next_beat = Instant::now() + HEARTBEAT;
            for _ in 0..10 {
                assert!(store.running().unwrap());
                store.tick().unwrap();
            }
            assert_eq!(store.db.total_changes(), before);
            store.writer.next_beat = Instant::now();
            store.tick().unwrap();
            assert_eq!(store.db.total_changes(), before + 1);
            store.finish(true).unwrap();
        });
    }

    #[test]
    fn saturated_buffer_retains_newest_samples_and_reports_losses_once() {
        scratch("saturation", |cfg| {
            let mut store = Store::start(cfg).unwrap();
            let other = Connection::open(&cfg.db).unwrap();
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            let mut raw = vec![0xFF; 31];
            raw[0] = 1;
            let sample = measure::decode(cfg.profile, &raw).unwrap();
            for i in 0..CAPACITY + 3 {
                store
                    .record(Frame::reply(i as u8, raw.clone()), sample)
                    .unwrap();
            }
            assert_eq!(store.writer.pending.len(), CAPACITY);
            assert_eq!(store.dropped_samples(), 3);
            assert!(store.finish_with_timeout(true, Duration::ZERO).is_err());
            other.execute_batch("ROLLBACK").unwrap();
            store.finish(true).unwrap();
            assert_eq!(
                scalar(&other, "SELECT COUNT(*) FROM samples"),
                CAPACITY as i64
            );
            assert_eq!(
                scalar(&other, "SELECT seq FROM samples ORDER BY id LIMIT 1"),
                3
            );
            assert_eq!(scalar(&other, "SELECT dropped_samples FROM runs"), 3);
            let (kind, detail): (String, String) = other
                .query_row(
                    "SELECT kind,detail FROM events ORDER BY id DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(kind, "db_loss");
            assert_eq!(detail, "Потеряно замеров 3, блоков счётчиков 0, событий 0");
            assert_eq!(
                scalar(
                    &other,
                    "SELECT COUNT(*) FROM events WHERE kind='db_recovered'"
                ),
                1
            );
            assert_eq!(
                scalar(&other, "SELECT COUNT(*) FROM runs WHERE state='stopped'"),
                1
            );
        });
    }

    #[test]
    fn repeated_extended_blocks_cannot_flood_the_journal() {
        let block = |tail: u8| {
            let mut raw = vec![0; 25];
            raw[0] = 0x80;
            raw[24] = tail;
            raw
        };
        let plain = &block(0)[..19];
        let mut noted = Noted::default();
        assert!(!noted.new_tail(0, plain));
        assert!(noted.new_tail(0, &block(1)));
        assert!(!noted.new_tail(20_000, &block(1)));
        // The same bytes are not news, however long they persist.
        assert!(!noted.new_tail(5 * TAIL_NOTE_MS, &block(1)));
        assert!(noted.new_tail(5 * TAIL_NOTE_MS, &block(2)));
        // A tail that differs in every block is still limited, never lost.
        let start = 5 * TAIL_NOTE_MS;
        let notes = (1..=90)
            .filter(|i| noted.new_tail(start + i * 20_000, &block(*i as u8 + 2)))
            .count();
        assert_eq!(notes, 3);
        // The same tail after plain blocks is a new occurrence.
        let at = start + 10 * TAIL_NOTE_MS;
        assert!(noted.new_tail(at, &block(7)));
        assert!(!noted.new_tail(at + TAIL_NOTE_MS, plain));
        assert!(noted.new_tail(at + TAIL_NOTE_MS, &block(7)));
        assert!(noted.new_tail(at - 5 * TAIL_NOTE_MS, &block(8)));
    }

    #[test]
    fn extended_event_is_stored_once_while_every_tail_is_kept() {
        scratch("extended", |cfg| {
            let mut store = Store::start(cfg).unwrap();
            let mut raw = vec![0; 25];
            raw[0] = 0x80;
            let counters = measure::decode(cfg.profile, &raw).unwrap();
            for i in 0..200_u8 {
                raw[24] = i;
                store
                    .record(Frame::reply(i, raw.clone()), counters)
                    .unwrap();
            }
            let count = |sql| scalar(&store.db, sql);
            assert_eq!(
                count("SELECT count(*) FROM events WHERE kind='extended'"),
                1
            );
            assert_eq!(
                count("SELECT count(DISTINCT substr(raw,20)) FROM counters"),
                200
            );
            store.finish(true).unwrap();
        });
    }
}
