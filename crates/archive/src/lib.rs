//! Read a single, consistent snapshot of the synthetic June archive. The
//! evidence database from the old installation has a different schema and
//! must never be treated as a complete stream of minute samples.
pub mod eles;
pub mod live_history;

use eshkakon_telemetry::{
    CHANNELS, Channel, Filter, Snapshot,
    Source::{A, B},
    reservoir_estimates,
};
use rusqlite::{Connection, OpenFlags, Row};
use std::path::Path;

const DAY: usize = 24 * 60;
pub const MINUTES: usize = 30 * DAY;

#[derive(Debug)]
pub struct Archive {
    pub frames: Vec<Snapshot>,
    pub washes: Vec<Wash>,
    pub events: Vec<Event>,
    pub turbidity: Vec<bool>,
    /// Per minute and source, true if a completed minute was missing since
    /// the beginning of the current hour, day or month, respectively.
    pub partial: Vec<[[bool; 3]; 2]>,
}

#[derive(Clone, Copy, Debug)]
pub struct Wash {
    pub start: usize,
    /// First minute after the wash.
    pub end: usize,
    pub filter: u8,
    pub volume: f64,
}

#[derive(Debug)]
pub struct Event {
    pub minute: usize,
    pub kind: EventKind,
    pub filter: Option<u8>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Wash,
    Loss,
    Restored,
    Warning,
}

fn sql_error(err: rusqlite::Error) -> String {
    format!("Не удалось прочитать демоархив SQLite. {err}")
}

fn check_format(db: &Connection) -> Result<(), String> {
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(sql_error)?;
    let valid = db.query_row(
        "SELECT COUNT(*) FROM meta WHERE (key, value) IN
          (('kind','eshkakon-demo'), ('start','2025-06-01'),
           ('minutes','43200'), ('step_seconds','60'))",
        [],
        |row| row.get::<_, i64>(0),
    );
    if version != 1 || !matches!(valid, Ok(4)) {
        return Err("Ожидается демоархив Эшкакона за июнь 2025 года (версия 1)".into());
    }
    Ok(())
}

fn read_washes(db: &Connection) -> Result<Vec<Wash>, String> {
    let mut statement = db
        .prepare(
            "SELECT start_minute,end_minute,filter_no,volume_m3 FROM washes ORDER BY start_minute",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(Wash {
                start: row.get(0)?,
                end: row.get(1)?,
                filter: row.get(2)?,
                volume: row.get(3)?,
            })
        })
        .map_err(sql_error)?;
    let mut washes = Vec::new();
    let mut last_end = 0;
    for row in rows {
        let w = row.map_err(sql_error)?;
        if w.start < last_end
            || w.start >= w.end
            || w.end > MINUTES
            || !(1..=12).contains(&w.filter)
            || !w.volume.is_finite()
            || w.volume < 0.
        {
            return Err(format!("Ошибка в истории промывок, минута {}", w.start));
        }
        last_end = w.end;
        washes.push(w);
    }
    Ok(washes)
}

fn read_events(db: &Connection) -> Result<Vec<Event>, String> {
    let mut statement = db
        .prepare("SELECT minute,kind,filter_no,message FROM events ORDER BY minute")
        .map_err(sql_error)?;
    let mut rows = statement.query([]).map_err(sql_error)?;
    let mut events = Vec::new();
    while let Some(row) = rows.next().map_err(sql_error)? {
        let minute = row.get(0).map_err(sql_error)?;
        let kind = match row.get::<_, String>(1).map_err(sql_error)?.as_str() {
            "wash" => EventKind::Wash,
            "loss" => EventKind::Loss,
            "restored" => EventKind::Restored,
            "warning" => EventKind::Warning,
            _ => return Err(format!("Неизвестный тип события, минута {minute}")),
        };
        let filter = row.get(2).map_err(sql_error)?;
        if minute >= MINUTES || !matches!(filter, None | Some(1..=12)) {
            return Err(format!("Ошибка в журнале событий, минута {minute}"));
        }
        events.push(Event {
            minute,
            kind,
            filter,
            message: row.get(3).map_err(sql_error)?,
        });
    }
    Ok(events)
}

fn flag(row: &Row<'_>, index: usize) -> Result<bool, String> {
    match row.get::<_, u8>(index).map_err(sql_error)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err("Некорректный признак связи или мутности".into()),
    }
}

fn read_channels(
    row: &Row<'_>,
    minute: usize,
    available: [bool; 2],
) -> Result<[f64; CHANNELS.len()], String> {
    let mut readings = [0.; CHANNELS.len()];
    for (i, channel) in CHANNELS.iter().enumerate() {
        let online = available[channel.source().index()];
        let value: Option<f64> = row.get(6 + i).map_err(sql_error)?;
        match (online, value) {
            (false, None) => continue, // Snapshot.available masks this slot.
            (true, Some(v)) if v.is_finite() => readings[i] = v,
            _ => {
                return Err(format!(
                    "Недопустимое значение {} на минуте {minute}",
                    channel.code()
                ));
            }
        }
    }
    Ok(readings)
}

// Integrate [period start, cursor) once. A seek then has exactly the same
// totals and partial flags as uninterrupted playback, including after a gap.
#[derive(Default)]
struct Counters {
    totals: [[f64; 3]; 8],
    partial: [[bool; 3]; 2],
}

impl Counters {
    fn reset_periods(&mut self, minute: usize) {
        for (i, length) in [60, DAY].into_iter().enumerate() {
            if minute.is_multiple_of(length) {
                for meter in &mut self.totals {
                    meter[i] = 0.;
                }
                for source in &mut self.partial {
                    source[i] = false;
                }
            }
        }
    }

    fn integrate(&mut self, frame: &Snapshot) -> Result<(), String> {
        for source in [A, B] {
            if !frame.online(source) {
                self.partial[source.index()] = [true; 3];
                continue;
            }
            for n in 1..=4 {
                let rate = frame.value(Channel::Flow(source, n));
                let meter = 4 * source.index() + usize::from(n - 1);
                for total in &mut self.totals[meter] {
                    *total += rate / 60.;
                    if !total.is_finite() {
                        return Err("Переполнение счётчика в демоархиве".into());
                    }
                }
            }
        }
        Ok(())
    }
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self, String> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("Не удалось открыть демоархив {}. {e}", path.display()))?;
        let tx = db.unchecked_transaction().map_err(sql_error)?;
        check_format(&tx)?;
        let mut archive = Self {
            frames: Vec::with_capacity(MINUTES),
            washes: read_washes(&tx)?,
            events: read_events(&tx)?,
            turbidity: Vec::with_capacity(MINUTES),
            partial: Vec::with_capacity(MINUTES),
        };
        archive.read_samples(&tx)?;
        tx.commit().map_err(sql_error)?;
        Ok(archive)
    }

    fn read_samples(&mut self, db: &Connection) -> Result<(), String> {
        // Use the canonical channel order, regardless of SQLite column order.
        let columns = CHANNELS
            .map(|c| c.code().to_ascii_lowercase().replace('·', "_"))
            .join(",");
        let mut statement = db
            .prepare(&format!(
                "SELECT minute,online_a,online_b,turbid,washing,standby,{columns}
             FROM samples ORDER BY minute"
            ))
            .map_err(sql_error)?;
        let mut rows = statement.query([]).map_err(sql_error)?;
        let mut counters = Counters::default();
        let mut washes = self.washes.iter().peekable();
        let mut wash_volume = 0.;
        while let Some(row) = rows.next().map_err(sql_error)? {
            let minute = self.frames.len();
            if minute >= MINUTES || row.get::<_, usize>(0).map_err(sql_error)? != minute {
                return Err(format!(
                    "Нарушена последовательность минут с позиции {minute}"
                ));
            }
            let available = [flag(row, 1)?, flag(row, 2)?];
            let turbid = flag(row, 3)?;
            if turbid && !available[B.index()] {
                return Err(format!(
                    "Нет источника для сигнала мутности на минуте {minute}"
                ));
            }
            let readings = read_channels(row, minute, available)?;
            let level = readings[Channel::Reservoir.index()];
            let volumes = if !available[B.index()] {
                [0.; 3]
            } else if (1170.0..=1213.0).contains(&level) {
                reservoir_estimates(level)
            } else {
                return Err(format!(
                    "Отметка водохранилища вне таблицы на минуте {minute}"
                ));
            };

            let mut filters = [Filter::Filtering; 12];
            let washing: Option<u8> = row.get(4).map_err(sql_error)?;
            let standby: Option<u8> = row.get(5).map_err(sql_error)?;
            let active = washes.peek().copied().filter(|w| w.start <= minute);
            if washing != active.map(|w| w.filter)
                || (washing.is_some() && standby.is_some())
                || (!available[A.index()] && (washing.is_some() || standby.is_some()))
                || !matches!(standby, None | Some(1..=12))
            {
                return Err(format!("Расхождение состояний фильтров на минуте {minute}"));
            }
            if let Some(n) = washing {
                filters[usize::from(n - 1)] = Filter::Washing;
            }
            if let Some(n) = standby {
                filters[usize::from(n - 1)] = Filter::Standby;
            }

            counters.reset_periods(minute);
            let frame = Snapshot {
                seconds: ((minute % DAY) * 60) as u64,
                readings,
                available,
                filters,
                wash_seconds: active.map_or(0, |w| ((minute - w.start) * 60) as u32),
                wash_volume,
                totals: counters.totals,
                volumes,
            };
            if let Some(w) = active {
                wash_volume += frame.value(Channel::Flow(A, 3)) / 60.;
                if w.end == minute + 1 {
                    if (wash_volume - w.volume).abs() > 1e-8 {
                        return Err(format!("Не совпадает объём промывки фильтра №{}", w.filter));
                    }
                    washes.next();
                    wash_volume = 0.;
                }
            }
            self.partial.push(counters.partial);
            counters.integrate(&frame)?;
            self.turbidity.push(turbid);
            self.frames.push(frame);
        }
        if self.frames.len() != MINUTES {
            return Err(format!(
                "В демоархиве {} минут вместо {MINUTES}",
                self.frames.len()
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_june_and_check_independent_gaps_and_totals() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/demo-30d.sqlite");
        let archive = Archive::open(&path).unwrap();
        assert_eq!(archive.frames.len(), MINUTES);
        assert_eq!(archive.washes.len(), 360);
        assert_eq!(archive.frames[0].totals, [[0.; 3]; 8]);
        assert_eq!(archive.frames[MINUTES - 1].seconds, 86_340);

        let day = DAY * 14;
        let start = day + 10 * 60;
        let wash = archive.washes.iter().find(|w| w.start == start).unwrap();
        assert_eq!((wash.end, wash.filter), (start + 8, 9));
        let f = &archive.frames;
        assert_eq!(f[start].filters[8], Filter::Washing);
        assert_eq!(f[start].wash_seconds, 0);
        assert_eq!(f[start + 1].wash_seconds, 60);
        assert_eq!(
            f[start + 1].wash_volume,
            f[start].value(Channel::Flow(A, 3)) / 60.
        );
        assert_eq!(f[wash.end].filters[8], Filter::Standby);
        assert_eq!(f[wash.end].wash_volume, 0.);
        assert!((f[wash.end].total(A, 3)[0] - wash.volume).abs() < 1e-8);

        let loss = day + 11 * 60 + 10;
        let recovery = loss + 15;
        assert_eq!(f[loss].available, [false, true]);
        assert_eq!(f[recovery].available, [true, true]);
        assert_eq!(f[loss].total(A, 1), f[recovery].total(A, 1));
        assert!(f[loss].total(B, 1)[1] < f[recovery].total(B, 1)[1]);
        assert_eq!(archive.partial[recovery][0], [true, true, true]);
        assert!(!archive.partial[recovery][1][0]);
        assert_eq!(archive.partial[day + 12 * 60][0], [false, true, true]);
        assert_eq!(archive.partial[day + DAY][0], [false, false, true]);
        let [hour, daily, monthly] = f[day + DAY].total(A, 1);
        assert_eq!((hour, daily), (0., 0.));
        assert!(monthly > 0.);
        let b_loss = day + 14 * 60 + 15;
        assert_eq!(f[b_loss].available, [true, false]);
        assert_eq!(f[b_loss].volumes, [0.; 3]);
        assert!(f[b_loss + 15].volumes[1] > 0.);
        assert!(archive.turbidity[day + 16 * 60]);
        assert!(!archive.turbidity[day + 16 * 60 + 30]);
        assert!(
            archive
                .events
                .iter()
                .any(|e| e.minute == loss && e.kind == EventKind::Loss)
        );
    }

    #[test]
    fn reject_other_sqlite_schemas() {
        let db = Connection::open_in_memory().unwrap();
        assert!(check_format(&db).is_err());
    }
}
