//! UTC slices of the append-only collector archive. Day, page and statistics
//! share one read transaction, even if a collector is adding new samples.
use crate::eles::{connection, reading_column as column};
use eshkakon_telemetry::{CHANNELS, Channel, Source};
use rusqlite::{Connection, params};
use std::path::Path;

pub const ROWS: usize = 9;
const DAY: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key(pub i64, pub i64); // reception milliseconds and stable SQLite sample id

#[derive(Debug)]
pub struct Row {
    pub key: Key,
    pub run: i64,
    pub seq: u8,
    pub value: Option<f64>,
    pub washing: u16,
}

#[derive(Debug)]
pub struct Summary {
    pub channel: Channel,
    pub count: i64,
    pub stats: [Option<f64>; 3],
}

#[derive(Debug)]
pub struct Day {
    pub mode: String,
    pub iso: String,
    pub start: i64,
    pub previous: Option<i64>,
    pub next: Option<i64>,
    pub total: i64,
    /// Bounds of actual receipt times. One sample is not a full day of coverage.
    pub received: Option<(i64, i64)>,
    pub summaries: Vec<Summary>,
    pub rows: Vec<Row>,
    pub older: Option<Key>,
}

fn midnight(t: i64) -> i64 {
    t.div_euclid(DAY) * DAY
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

fn summary(db: &Connection, source: Source, start: i64) -> rusqlite::Result<(i64, Vec<Summary>)> {
    let channels = CHANNELS.into_iter().filter(|c| c.source() == source);
    let mut sql = "SELECT count(*)".to_owned();
    for channel in channels.clone() {
        let v = column(channel);
        sql.push_str(&format!(",count({v}),min({v}),avg({v}),max({v})"));
    }
    sql.push_str(" FROM samples WHERE profile=? AND at_ms>=? AND at_ms<?");
    db.query_row(
        &sql,
        params![format!("{source:?}"), start, start + DAY],
        |r| {
            let mut rows = vec![];
            for (i, channel) in channels.enumerate() {
                let k = 4 * i + 1;
                rows.push(Summary {
                    channel,
                    count: r.get(k)?,
                    stats: [
                        finite(r.get(k + 1)?),
                        finite(r.get(k + 2)?),
                        finite(r.get(k + 3)?),
                    ],
                });
            }
            Ok((r.get(0)?, rows))
        },
    )
}

/// A missing day selects the latest recorded day of this particular profile.
/// Keyset pagination keeps historical pages stable when new samples arrive.
pub fn read(
    path: &Path,
    channel: Channel,
    day: Option<i64>,
    anchor: Option<Key>,
) -> Result<Option<Day>, String> {
    if !CHANNELS.contains(&channel) {
        return Err("Неизвестный канал".into());
    }
    let db = connection(path)?;
    snapshot(&db, channel, day, anchor).map_err(|e| format!("Ошибка чтения архива. {e}"))
}

fn snapshot(
    db: &Connection,
    channel: Channel,
    day: Option<i64>,
    anchor: Option<Key>,
) -> rusqlite::Result<Option<Day>> {
    let tx = db.unchecked_transaction()?;
    let mode: String = tx.query_row("SELECT mode FROM config WHERE id=1", [], |r| r.get(0))?;
    if !matches!(mode.as_str(), "demo" | "passive" | "poll") {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let profile = format!("{:?}", channel.source());
    let last: Option<i64> = tx.query_row(
        "SELECT max(at_ms) FROM samples WHERE profile=?",
        [&profile],
        |r| r.get(0),
    )?;
    let Some(t) = day.or(last) else {
        return Ok(None);
    };
    // Supported domain of the UTC display and SQLite's date functions.
    if !(0..253_402_300_800_000).contains(&t) {
        return Err(rusqlite::Error::IntegralValueOutOfRange(0, t));
    }
    let start = midnight(t);
    let end = start + DAY;
    let (iso, previous, next): (String, Option<i64>, Option<i64>) = tx.query_row(
        "SELECT date(?2/1000,'unixepoch'),
            (SELECT max(at_ms) FROM samples WHERE profile=?1 AND at_ms<?2),
            (SELECT min(at_ms) FROM samples WHERE profile=?1 AND at_ms>=?3)",
        params![profile, start, end],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (total, summaries) = summary(&tx, channel.source(), start)?;
    let received = if total == 0 {
        None
    } else {
        Some(tx.query_row(
            "SELECT
                (SELECT min(at_ms) FROM samples WHERE profile=?1 AND at_ms>=?2),
                (SELECT max(at_ms) FROM samples WHERE profile=?1 AND at_ms<?3)",
            params![profile, start, end],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    };
    let Key(upper, id) = anchor.unwrap_or(Key(end, i64::MAX));
    let sql = format!(
        "SELECT at_ms,id,run_id,seq,{},washing FROM samples
        WHERE profile=? AND at_ms>=? AND at_ms<? AND (at_ms,id)<=(?,?)
        ORDER BY at_ms DESC,id DESC LIMIT ?",
        column(channel)
    );
    let mut rows = tx
        .prepare(&sql)?
        .query_map(params![profile, start, end, upper, id, ROWS + 1], |r| {
            Ok(Row {
                key: Key(r.get(0)?, r.get(1)?),
                run: r.get(2)?,
                seq: r.get(3)?,
                value: finite(r.get(4)?),
                washing: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let older = rows.get(ROWS).map(|row| row.key);
    rows.truncate(ROWS);
    Ok(Some(Day {
        mode,
        start,
        iso,
        previous,
        next,
        total,
        received,
        summaries,
        rows,
        older,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: Channel = Channel::Flow(Source::A, 1);

    fn fixture() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../collector/src/schema.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO config VALUES(1,'demo');
             INSERT INTO runs(id,profile,pid,started_ms,heartbeat_ms,state,calibration,interval_ms,timeout_ms)
             VALUES(1,'A',1,0,0,'stopped','test',1000,0),(2,'B',2,0,0,'stopped','test',1000,0);
             INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,d1,d9,washing,overflow) VALUES
             (1,'A',86399999,0,zeroblob(31),99,0,0,0,10,NULL,0,0),
             (1,'A',86400000,1,zeroblob(31),0,0,0,0,NULL,NULL,0,0),
             (1,'A',86400001,2,zeroblob(31),4,0,0,0,6,NULL,1,0),
             (2,'B',86400003,1,zeroblob(29),100,0,0,0,8,7,0,0);"
        ).unwrap();
        db
    }

    #[test]
    fn utc_profiles_zero_null_and_unknown_d9_stay_distinct() {
        let db = fixture();
        let data = snapshot(&db, A, None, None).unwrap().unwrap();
        assert_eq!(data.iso, "1970-01-02");
        assert_eq!(data.total, 2);
        assert_eq!(data.received, Some((DAY, DAY + 1)));
        assert!(data.next.is_none());
        let stats = |c| data.summaries.iter().find(|r| r.channel == c).unwrap();
        assert_eq!(stats(A).stats, [Some(0.), Some(2.), Some(4.)]);
        assert_eq!(stats(Channel::Uglovoy).count, 1);
        assert_eq!(stats(Channel::Uglovoy).stats[1], Some(6.));
        let old = snapshot(&db, A, data.previous, None).unwrap().unwrap();
        assert_eq!(old.total, 1);
        assert_eq!(old.next, Some(DAY));
        let b = snapshot(&db, Channel::Chlorine, None, None)
            .unwrap()
            .unwrap();
        assert_eq!(b.rows[0].value, None);
        assert_eq!(
            b.summaries
                .iter()
                .find(|r| r.channel == Channel::Chlorine)
                .unwrap()
                .count,
            0
        );
    }

    #[test]
    fn tied_timestamps_and_new_inserts_do_not_shift_a_pinned_page() {
        let db = fixture();
        let append = || {
            db.execute(
                "INSERT INTO samples(run_id,profile,at_ms,seq,raw,r1,r2,r3,r4,washing,overflow)
             VALUES(1,'A',86401000,3,zeroblob(31),1,0,0,0,1,0)",
                [],
            )
            .unwrap()
        };
        for _ in 0..ROWS + 2 {
            append();
        }
        let first = snapshot(&db, A, None, None).unwrap().unwrap();
        let anchor = first.older.unwrap();
        append();
        let second = snapshot(&db, A, Some(first.start), Some(anchor))
            .unwrap()
            .unwrap();
        assert_eq!(second.rows[0].key, anchor);
        assert_eq!(second.rows.len(), 4);
        assert!(second.older.is_none());
    }
}
