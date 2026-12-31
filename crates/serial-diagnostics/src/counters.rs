//! Flow counters that DOM2000 itself writes to the monthly journal after each
//! counter block. They need no packet capture, so they can cover many months.
//! The two installed programs use different rows:
//!
//! ```text
//! 13.03.2025 15:28:21  (Станция) ОТЛАДКА РАСХОДА!
//! 13.03.2025 15:28:21  (Станция) 1 Имя канала = 12345
//! 13.03.2025 15:28:21  (Станция) ОТЛАДКА! = (1)(2)(3)(4)
//! ```
//!
//! The first form contains cubic metres already scaled and rounded by DOM2000,
//! the second one the unsigned counts exactly as received from the controller.
use crate::{LogFile, Origin, Session};
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime};
use eshkakon_collector::measure::{counter_full_scale, counter_scale};
use eshkakon_telemetry::Source;
use std::borrow::Cow;

const HOUR: i64 = 3600;
/// The usual poll takes 20 s. An older reading cannot stand for the value at
/// the end of an hour, and a longer pause is reported as a gap.
const FRESH: i64 = 300;
/// Damaged journals must not produce an unlimited number of series.
const MAX_SERIES: usize = 64;
const STATION: &str = "Эшкакон";
/// The coefficients on the site may differ from the saved ones, so only a flow
/// of twice the full scale is certainly a damaged reading.
const MARGIN: f64 = 2.;
/// Rows carry the time of processing. Allow for a delayed reply, in seconds.
const DELAY: f64 = 30.;

type Values = [Option<f64>; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Cubic metres, rounded by DOM2000.
    Volume,
    /// Controller counts. Volumes use the coefficients saved for profile B.
    Raw,
}

/// Volumes between the last readings before two consecutive hour boundaries.
#[derive(Debug, Clone, PartialEq)]
pub struct Hour {
    /// End of the hour, in seconds of the local clock of that PC.
    pub end: i64,
    /// None if a boundary reading is missing, the counter went backwards or
    /// rose faster than the flow can be.
    pub volumes: Values,
    /// The clock was set back, and this hour is already in the table.
    pub again: bool,
}

impl Hour {
    /// As in the DOM2000 statement, midnight closes the previous day at 24:00.
    pub fn label(&self) -> String {
        let last = self.end - 1;
        format!(
            "{} до {:02}:00",
            date(last),
            last.rem_euclid(86_400) / HOUR + 1
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    /// Log collection prefix, e.g. source-01. It does not identify a PC.
    pub source: String,
    pub station: String,
    pub unit: Unit,
    pub names: [String; 4],
    pub records: usize,
    pub start: i64,
    pub end: i64,
    pub first: Values,
    pub last: Values,
    /// Sum of the increments, in m³. Resets and jumps are excluded, pauses are not.
    pub total: Values,
    pub resets: [usize; 4],
    /// Increments above any possible flow, e.g. the return from a false zero.
    pub jumps: [usize; 4],
    /// Rows of overlapping journals of the same source, not counted twice.
    pub repeated: usize,
    pub gaps: usize,
    pub longest_gap: i64,
    pub clock_steps: usize,
    pub hours: Vec<Hour>,
}

impl Series {
    pub fn places(&self) -> usize {
        match self.unit {
            Unit::Volume => 0,
            Unit::Raw => 2,
        }
    }

    pub fn period(&self) -> String {
        format!("{} – {}", stamp(self.start), stamp(self.end))
    }

    pub fn summary(&self) -> String {
        let unit = match self.unit {
            Unit::Volume => "м³ из журнала",
            Unit::Raw => "числа контроллера",
        };
        let mut text = format!(
            "Счётчики · {} · {} · {unit}\nЗаписей: {}. {}\n",
            self.station,
            self.source,
            self.records,
            self.period()
        );
        for i in 0..4 {
            let name = format!("R{} {}", i + 1, self.names[i]);
            text.push_str(&format!(
                "{}: {} → {}, прирост {} м³, сбросов {}, скачков {}\n",
                name.trim_end(),
                amount(self.first[i], 0),
                amount(self.last[i], 0),
                amount(self.total[i], self.places()),
                self.resets[i],
                self.jumps[i]
            ));
        }
        text.push_str(&format!(
            "Перерывов дольше {} мин: {}, самый длинный {} мин. Переводов часов назад: {}\n",
            FRESH / 60,
            self.gaps,
            self.longest_gap / 60,
            self.clock_steps
        ));
        if self.repeated > 0 {
            text.push_str(&format!(
                "Повторных записей из пересекающихся журналов пропущено: {}\n",
                self.repeated
            ));
        }
        text
    }
}

fn date(at: i64) -> String {
    DateTime::from_timestamp(at, 0).map_or_else(String::new, |t| t.format("%d.%m.%Y").to_string())
}

fn stamp(at: i64) -> String {
    DateTime::from_timestamp(at, 0)
        .map_or_else(String::new, |t| t.format("%d.%m.%Y %H:%M:%S").to_string())
}

/// Russian notation with a dash for a missing value.
pub fn amount(value: Option<f64>, places: usize) -> String {
    let Some(value) = value.filter(|v| v.is_finite()) else {
        return "—".into();
    };
    let text = format!("{value:.places$}");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push(',');
        out.push_str(fraction);
    }
    out
}

struct Track {
    series: Series,
    scale: Option<[f64; 4]>,
    /// Highest plausible flow, in m³/h.
    limits: [f64; 4],
    log: usize,
    /// Time already covered when a new journal of this source begins.
    covered: Option<i64>,
    last_hour: i64,
    previous: (i64, Values),
    /// Reading at the start of the current hour, if one was fresh enough.
    opening: Values,
    broken: [bool; 4],
}

impl Track {
    fn new(source: &str, log: usize, row: &Reading) -> Self {
        let full = match row.unit {
            Unit::Volume if row.station == STATION => counter_full_scale(Source::A),
            Unit::Raw => counter_full_scale(Source::B),
            // Another station of the same water utility. Only exclude nonsense.
            Unit::Volume => [10_000.; 4],
        };
        let on_the_hour = row.at.rem_euclid(HOUR) == 0;
        Self {
            series: Series {
                source: source.into(),
                station: row.station.clone(),
                unit: row.unit,
                names: row.names.clone(),
                records: 1,
                start: row.at,
                end: row.at,
                first: row.values,
                last: row.values,
                total: [None; 4],
                resets: [0; 4],
                jumps: [0; 4],
                repeated: 0,
                gaps: 0,
                longest_gap: 0,
                clock_steps: 0,
                hours: Vec::new(),
            },
            scale: match row.unit {
                Unit::Volume => Some([1.; 4]),
                Unit::Raw if row.station == STATION => Some(counter_scale(Source::B)),
                Unit::Raw => None,
            },
            limits: full.map(|flow| flow * MARGIN),
            log,
            covered: None,
            last_hour: i64::MIN,
            previous: (row.at, row.values),
            opening: if on_the_hour { row.values } else { [None; 4] },
            broken: [false; 4],
        }
    }

    fn close_hour(&mut self, end: i64, closing: Values) {
        let mut volumes = [None; 4];
        if let Some(scale) = self.scale {
            for i in 0..4 {
                if let (Some(a), Some(b), false) = (self.opening[i], closing[i], self.broken[i]) {
                    volumes[i] = Some((b - a) * scale[i]);
                }
            }
        }
        self.series.hours.push(Hour {
            end,
            volumes,
            again: end <= self.last_hour,
        });
        self.last_hour = self.last_hour.max(end);
        self.opening = closing;
        self.broken = [false; 4];
    }

    fn compare(&mut self, before: Values, now: Values, seconds: u64) {
        for i in 0..4 {
            match (before[i], now[i]) {
                (Some(a), Some(b)) if b >= a => {
                    if let Some(scale) = self.scale {
                        let volume = (b - a) * scale[i];
                        // Both rounded readings may add up to one cubic metre.
                        let most = self.limits[i] / 3600. * (seconds as f64 + DELAY) + 1.;
                        let total = self.series.total[i].get_or_insert(0.);
                        if volume <= most {
                            *total += volume;
                        } else {
                            self.series.jumps[i] += 1;
                            self.broken[i] = true;
                        }
                    }
                }
                (Some(_), Some(_)) => {
                    self.series.resets[i] += 1;
                    self.broken[i] = true;
                }
                _ => self.broken[i] = true,
            }
        }
    }

    /// A copy of a journal, or two journals of the same month, must not double
    /// the volume. Within one file every row counts, even after a clock step.
    fn feed(&mut self, log: usize, row: &Reading) {
        if self.log != log {
            self.log = log;
            self.covered = Some(self.previous.0);
        }
        if self.covered.is_some_and(|until| row.at <= until) {
            self.series.repeated += 1;
            return;
        }
        self.covered = None;
        self.push(row);
    }

    fn push(&mut self, row: &Reading) {
        let (before, old) = self.previous;
        let (at, now) = (row.at, row.values);
        let seconds = at.abs_diff(before);
        self.series.records += 1;
        self.previous = (at, now);
        self.series.start = self.series.start.min(at);
        self.series.end = self.series.end.max(at);
        for i in 0..4 {
            if now[i].is_some() {
                self.series.last[i] = now[i];
                self.series.first[i] = self.series.first[i].or(now[i]);
            }
            if self.series.names[i].is_empty() {
                self.series.names[i].clone_from(&row.names[i]);
            }
        }
        let boundary = (before.div_euclid(HOUR) + 1) * HOUR;
        if at < before {
            // The repeated hour cannot be split reliably. Do not guess.
            self.series.clock_steps += 1;
            self.close_hour(boundary, [None; 4]);
            self.compare(old, now, seconds);
            self.broken = [false; 4];
            return;
        }
        if at - before > FRESH {
            self.series.gaps += 1;
            self.series.longest_gap = self.series.longest_gap.max(at - before);
        }
        if at < boundary {
            self.compare(old, now, seconds);
            return;
        }
        if at == boundary {
            // A reading taken exactly on the hour belongs to both hours.
            self.compare(old, now, seconds);
            self.close_hour(boundary, now);
            return;
        }
        let closing = if boundary - before <= FRESH {
            old
        } else {
            [None; 4]
        };
        self.close_hour(boundary, closing);
        if at >= boundary + HOUR {
            // Whole hours without a single reading are not listed.
            self.opening = if at.rem_euclid(HOUR) == 0 {
                now
            } else {
                [None; 4]
            };
        }
        self.compare(old, now, seconds);
        if at >= boundary + HOUR {
            self.broken = [false; 4];
        }
    }
}

struct Reading {
    at: i64,
    station: String,
    unit: Unit,
    names: [String; 4],
    values: Values,
}

enum Row<'a> {
    Header(&'a str),
    Volume(&'a str, usize, &'a str, f64),
    Raw(&'a str, [u32; 4]),
}

fn local_time(line: &str) -> Option<(i64, &str)> {
    let (day, rest) = line.trim_start().split_once(' ')?;
    let day = NaiveDate::parse_from_str(day, "%d.%m.%Y").ok()?;
    if !(1990..2100).contains(&day.year()) {
        return None;
    }
    let rest = rest.trim_start();
    // Delphi omits the time of day at exactly midnight.
    let (time, rest) = if rest.starts_with('(') {
        (NaiveTime::MIN, rest)
    } else {
        let (time, rest) = rest.split_once(' ')?;
        (NaiveTime::parse_from_str(time, "%H:%M:%S").ok()?, rest)
    };
    Some((day.and_time(time).and_utc().timestamp(), rest.trim()))
}

fn row(text: &str) -> Option<Row<'_>> {
    let (station, body) = text.strip_prefix('(')?.split_once(") ")?;
    if station.is_empty() || station.chars().count() > 64 {
        return None;
    }
    if body == "ОТЛАДКА РАСХОДА!" {
        return Some(Row::Header(station));
    }
    if let Some(list) = body.strip_prefix("ОТЛАДКА! =") {
        let list = list.trim().strip_prefix('(')?.strip_suffix(')')?;
        let mut values = [0; 4];
        let mut items = list.split(")(");
        for value in &mut values {
            *value = items.next()?.trim().parse().ok()?;
        }
        return items.next().is_none().then_some(Row::Raw(station, values));
    }
    let (number, rest) = body.split_once(' ')?;
    let number = number
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=4).contains(n))?;
    let (name, value) = rest.rsplit_once(" = ")?;
    let value = value.trim();
    if !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let value = value.parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(Row::Volume(station, number - 1, name.trim(), value))
}

/// Complete lines only. A copy taken while DOM2000 is writing may end in the
/// middle of a number that still looks valid.
fn lines(log: &LogFile) -> impl Iterator<Item = Cow<'_, str>> {
    log.bytes
        .split_inclusive(|b| *b == b'\n')
        .filter_map(|raw| {
            let raw = raw.strip_suffix(b"\n")?;
            let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
            let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
            (raw.len() <= 512 && raw.contains(&b'(')).then(|| {
                std::str::from_utf8(raw)
                    .map(Cow::Borrowed)
                    .unwrap_or_else(|_| encoding_rs::WINDOWS_1251.decode(raw).0)
            })
        })
}

fn readings(log: &LogFile, mut emit: impl FnMut(Reading)) {
    let mut open: Option<(Reading, usize)> = None;
    for line in lines(log) {
        let parsed = local_time(&line).and_then(|(at, text)| Some((at, row(text)?)));
        if let Some((_, Row::Volume(station, i, name, value))) = parsed
            && let Some((reading, next)) = &mut open
            && reading.station == station
            && i >= *next
        {
            reading.values[i] = Some(value);
            reading.names[i] = name.into();
            *next = i + 1;
            continue;
        }
        // Rows of one reading are contiguous. Any other message ends it.
        if let Some((reading, _)) = open.take_if(|(_, next)| *next > 0) {
            emit(reading);
        }
        open = None;
        match parsed {
            Some((at, Row::Header(station))) => {
                let reading = Reading {
                    at,
                    station: station.into(),
                    unit: Unit::Volume,
                    names: Default::default(),
                    values: [None; 4],
                };
                open = Some((reading, 0));
            }
            Some((at, Row::Raw(station, values))) => emit(Reading {
                at,
                station: station.into(),
                unit: Unit::Raw,
                names: Default::default(),
                values: values.map(|v| Some(f64::from(v))),
            }),
            _ => {}
        }
    }
    if let Some((reading, 1..)) = open {
        emit(reading);
    }
}

/// Month names do not sort by date, so order the files by their first row.
pub(crate) fn collect(session: &Session) -> Vec<Series> {
    if session.settings.origin != Origin::Dom2000 {
        return Vec::new();
    }
    let mut logs: Vec<_> = session
        .logs
        .iter()
        .filter_map(|log| {
            let start = lines(log).find_map(|line| local_time(&line).map(|t| t.0))?;
            let source = log.name.rsplit_once('-').map_or("", |parts| parts.0);
            Some((source, start, log))
        })
        .collect();
    logs.sort_by_key(|&(source, start, _)| (source, start));
    let mut tracks: Vec<Track> = Vec::new();
    for (n, (source, _, log)) in logs.into_iter().enumerate() {
        readings(log, |reading| {
            let found = tracks.iter().position(|t| {
                t.series.source == source
                    && t.series.unit == reading.unit
                    && t.series.station == reading.station
            });
            if let Some(i) = found {
                tracks[i].feed(n, &reading);
            } else if tracks.len() < MAX_SERIES {
                tracks.push(Track::new(source, n, &reading));
            }
        });
    }
    tracks.into_iter().map(|t| t.series).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, analyze};

    fn journal(logs: &[(&str, &str)]) -> Vec<Series> {
        let session = Session {
            settings: Settings::new(Origin::Dom2000),
            chunks: vec![],
            logs: logs
                .iter()
                .map(|(name, text)| LogFile {
                    name: name.to_string(),
                    bytes: encoding_rs::WINDOWS_1251.encode(text).0.into_owned(),
                })
                .collect(),
        };
        analyze(&session).unwrap().counters
    }

    fn raw(time: &str, values: [u32; 4]) -> String {
        let [a, b, c, d] = values;
        format!("{time}  (Эшкакон) ОТЛАДКА! = ({a})({b})({c})({d})\r\n")
    }

    fn volumes(time: &str, values: [u32; 4]) -> String {
        let mut text = format!("{time}  (Эшкакон) ОТЛАДКА РАСХОДА!\r\n");
        for (i, (name, v)) in ["22 задв", "21 задв", "Расх. пром", "D800"]
            .iter()
            .zip(values)
            .enumerate()
        {
            text.push_str(&format!("{time}  (Эшкакон) {} {name} = {v}\r\n", i + 1));
        }
        text
    }

    #[test]
    fn scaled_rows_give_hourly_volumes_with_channel_names() {
        let mut text = String::from("1.03.2025 7:58:00  Программа запущена\r\n");
        for (time, r1) in [
            ("1.03.2025 7:59:50", 1000),
            ("1.03.2025 8:00:10", 1009),
            ("1.03.2025 8:59:45", 2590),
            ("1.03.2025 9:00:05", 2600),
        ] {
            text.push_str(&volumes(time, [r1, 5, 0, 7]));
            text.push_str("1.03.2025 9:00:06  (2)Фильтр 5 на промывке\r\n");
        }
        let all = journal(&[("source-01-0001.txt", &text)]);
        let [s] = all.as_slice() else {
            panic!("{all:?}")
        };
        assert_eq!((s.unit, s.records), (Unit::Volume, 4));
        assert_eq!(s.names, ["22 задв", "21 задв", "Расх. пром", "D800"]);
        assert_eq!(s.total, [Some(1600.), Some(0.), Some(0.), Some(0.)]);
        // The first hour has no opening reading. The next one is complete.
        assert_eq!(s.hours.len(), 2);
        assert_eq!(s.hours[0].volumes, [None; 4]);
        assert_eq!(s.hours[1].volumes[0], Some(1590.));
        assert_eq!(s.hours[1].label(), "01.03.2025 до 09:00");
        assert!(s.summary().contains("22 задв: 1\u{a0}000 → 2\u{a0}600"));
    }

    #[test]
    fn raw_rows_use_profile_b_scale_and_keep_the_full_unsigned_range() {
        // R1 and R2 of profile B use 3.6, so 1000 counts equal exactly 1 m³.
        let text = raw("1.03.2025 23:00:00", [4_000_000_000, 0, 0, 0])
            + &raw("1.03.2025 23:59:59", [4_000_990_000, 2000, 0, 3_590_000])
            + &raw("2.03.2025", [4_001_000_000, 3000, 0, 3_600_000]);
        let s = &journal(&[("source-02-0001.txt", &text)])[0];
        assert_eq!((s.unit, s.records), (Unit::Raw, 3));
        assert_eq!(s.hours.len(), 1);
        assert_eq!(s.hours[0].label(), "01.03.2025 до 24:00");
        let v = s.hours[0].volumes.map(Option::unwrap);
        for (value, expected) in v.into_iter().zip([1000., 3., 0., 4200.]) {
            assert!((value - expected).abs() < 1e-9, "{value} {expected}");
        }
        assert_eq!(s.last[0], Some(4_001_000_000.));
    }

    #[test]
    fn resets_gaps_and_clock_steps_never_become_a_volume() {
        let text = raw("1.03.2025 8:00:00", [1000, 1000, 0, 0])
            + &raw("1.03.2025 8:30:00", [10, 2000, 0, 0])
            + &raw("1.03.2025 9:00:00", [500, 3000, 0, 0])
            // No reading near 10:00 or 11:00, then a normal hour.
            + &raw("1.03.2025 9:40:00", [900, 4000, 0, 0])
            + &raw("1.03.2025 11:50:00", [1900, 5000, 0, 0])
            + &raw("1.03.2025 12:00:00", [2900, 6000, 0, 0])
            + &raw("1.03.2025 13:00:00", [3900, 7000, 0, 0])
            // The clock is set back by an hour.
            + &raw("1.03.2025 12:10:00", [4900, 8000, 0, 0])
            + &raw("1.03.2025 13:00:00", [5900, 9000, 0, 0]);
        let s = &journal(&[("source-01-0001.txt", &text)])[0];
        assert_eq!(s.resets, [1, 0, 0, 0]);
        assert_eq!(s.clock_steps, 1);
        assert_eq!(s.longest_gap, 130 * 60);
        let hours: Vec<_> = s
            .hours
            .iter()
            .map(|h| (h.end / HOUR % 24, h.volumes[0], h.volumes[1]))
            .collect();
        assert_eq!(hours[0], (9, None, Some(2.)));
        assert_eq!(hours[1], (10, None, None));
        assert_eq!(hours[2], (12, None, None));
        assert_eq!(hours[3], (13, Some(1.), Some(1.)));
        assert!(hours[4..].iter().all(|h| h.1.is_none()));
        assert_eq!(s.total[1], Some(8.));
    }

    #[test]
    fn one_damaged_reading_never_becomes_a_volume() {
        let volumes = |s: &Series| -> Vec<_> { s.hours.iter().map(|h| h.volumes[0]).collect() };
        // A false zero right before the hour. The way back is not a flow.
        let zero = raw("1.03.2025 8:00:00", [3_000_000_000, 0, 0, 0])
            + &raw("1.03.2025 8:59:50", [0, 0, 0, 0])
            + &raw("1.03.2025 9:00:10", [3_000_060_000, 0, 0, 0])
            + &raw("1.03.2025 10:00:00", [3_000_120_000, 0, 0, 0])
            + &raw("1.03.2025 11:00:00", [3_000_180_000, 0, 0, 0]);
        let s = &journal(&[("source-01-0001.txt", &zero)])[0];
        assert_eq!(volumes(s), [None, None, Some(60.)]);
        assert_eq!((s.resets[0], s.jumps[0]), (1, 1));
        assert_eq!(s.total, [Some(120.), Some(0.), Some(0.), Some(0.)]);
        assert!(s.summary().contains("сбросов 1, скачков 1"));
        // A false maximum in the middle of an hour.
        let high = raw("1.03.2025 8:00:00", [1000, 0, 0, 0])
            + &raw("1.03.2025 8:30:00", [4_000_000_000, 0, 0, 0])
            + &raw("1.03.2025 8:30:20", [2000, 0, 0, 0])
            + &raw("1.03.2025 9:00:00", [3000, 0, 0, 0])
            + &raw("1.03.2025 10:00:00", [5000, 0, 0, 0]);
        let s = &journal(&[("source-01-0001.txt", &high)])[0];
        assert_eq!(volumes(s), [None, Some(2.)]);
        assert_eq!(s.total[0], Some(3.));
        // The largest real flow passes, even over a day without readings.
        let full = raw("1.03.2025 8:00:00", [0, 0, 0, 0])
            + &raw("1.03.2025 9:00:00", [3_600_000, 0, 0, 0])
            + &raw("2.03.2025 9:00:00", [25 * 3_600_000, 0, 0, 0]);
        let s = &journal(&[("source-01-0001.txt", &full)])[0];
        assert_eq!(s.hours[0].volumes[0], Some(3600.));
        assert_eq!((s.jumps[0], s.total[0]), (0, Some(90_000.)));
    }

    #[test]
    fn overlapping_journals_of_one_source_are_counted_once() {
        let rows = |from: u32, to: u32| -> String {
            (from..=to)
                .map(|h| raw(&format!("1.03.2025 {h}:00:00"), [h * 1000, 0, 0, 0]))
                .collect()
        };
        let (day, morning, evening) = (rows(1, 20), rows(1, 5), rows(15, 23));
        let copies = journal(&[
            ("source-01-0001.txt", &day),
            ("source-01-0002.txt", &morning),
            ("source-01-0003.txt", &evening),
            ("source-01-0004.txt", &day),
        ]);
        let whole = journal(&[("source-01-0001.txt", &rows(1, 23))]);
        assert_eq!(copies[0].hours, whole[0].hours);
        assert_eq!(copies[0].total, whole[0].total);
        assert_eq!((copies[0].clock_steps, copies[0].resets), (0, [0; 4]));
        assert_eq!((copies[0].records, copies[0].repeated), (23, 5 + 6 + 20));
        assert!(copies[0].summary().contains("пропущено: 31"));
        assert_eq!(whole[0].repeated, 0);
    }

    #[test]
    fn hours_repeated_after_a_clock_step_are_marked() {
        let text = raw("1.03.2025 10:00:00", [0, 0, 0, 0])
            + &raw("1.03.2025 11:00:00", [60_000, 0, 0, 0])
            + &raw("1.03.2025 11:20:00", [80_000, 0, 0, 0])
            + &raw("1.03.2025 10:00:00", [90_000, 0, 0, 0])
            + &raw("1.03.2025 11:00:00", [140_000, 0, 0, 0])
            + &raw("1.03.2025 12:00:00", [190_000, 0, 0, 0])
            + &raw("1.03.2025 13:00:00", [240_000, 0, 0, 0]);
        let s = &journal(&[("source-01-0001.txt", &text)])[0];
        let hours: Vec<_> = s
            .hours
            .iter()
            .map(|h| (h.end / HOUR % 24, h.volumes[0], h.again))
            .collect();
        assert_eq!(hours[0], (11, Some(60.), false));
        assert_eq!(hours[1], (12, None, false));
        assert!(hours[2..4].iter().all(|h| h.2), "{hours:?}");
        assert_eq!(hours.last(), Some(&(13, Some(50.), false)));
    }

    #[test]
    fn months_are_ordered_by_date_and_sources_are_not_joined() {
        let april = raw("1.04.2025 0:00:05", [3000, 0, 0, 0]);
        let march = raw("31.03.2025 23:00:00", [1000, 0, 0, 0])
            + &raw("31.03.2025 23:59:50", [2000, 0, 0, 0]);
        let all = journal(&[
            ("source-01-0001.txt", &april),
            ("source-01-0002.txt", &march),
            ("source-02-0003.txt", &march),
        ]);
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].records, all[1].records), (3, 2));
        assert_eq!(all[0].resets, [0; 4]);
        assert_eq!(all[0].hours[0].volumes[0], Some(1.));
        assert_eq!(all[1].source, "source-02");
    }

    #[test]
    fn incomplete_or_unrelated_rows_are_ignored() {
        let good = volumes("1.03.2025 8:00:00", [1, 2, 3, 4]);
        // The copy ends inside the last number of the second reading.
        let cut = volumes("1.03.2025 8:00:20", [10, 20, 30, 4567]);
        let s = &journal(&[("source-01-0001.txt", &(good + &cut[..cut.len() - 4]))])[0];
        assert_eq!(s.records, 2);
        assert_eq!(s.last, [Some(10.), Some(20.), Some(30.), Some(4.)]);
        for text in [
            "1.03.2025 8:00:00  (Эшкакон) 1 22 задв = 5\r\n",
            "1.03.2025 8:00:00  (Эшкакон) ОТЛАДКА РАСХОДА!\r\n",
            "1.03.2025 8:00:00  (Эшкакон) ОТЛАДКА! = (1)(2)(3)\r\n",
            "1.03.2025 8:00:00  (Эшкакон) ОТЛАДКА! = (1)(2)(3)(-4)\r\n",
            "1.03.2025 8:00:00  (Эшкакон) ОТЛАДКА! = (1)(2)(3)(4)",
            "99.03.2025 8:00:00  (Эшкакон) ОТЛАДКА! = (1)(2)(3)(4)\r\n",
            "Программа закрыта.\r\n",
        ] {
            assert!(
                journal(&[("source-01-0001.txt", text)]).is_empty(),
                "{text}"
            );
        }
        // Without known coefficients the counts are kept, but never converted.
        let other = raw("1.03.2025 8:00:00", [1, 1, 1, 1]).replace("Эшкакон", "Другая")
            + &raw("1.03.2025 9:00:00", [2, 2, 2, 2]).replace("Эшкакон", "Другая");
        let s = &journal(&[("source-01-0001.txt", &other)])[0];
        assert_eq!((s.total, s.hours[0].volumes), ([None; 4], [None; 4]));
    }
}
