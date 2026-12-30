//! One shared position for the chart, event log, process diagram and counters.
use super::{CHANNELS, Channel, Entry, FLOWS, Kind, Source};
pub use eshkakon_archive::{Archive, EventKind, MINUTES, Wash};
use std::{cell::OnceCell, collections::VecDeque, ops::Range};

type Summary = (Option<[f64; 3]>, usize);

pub const DAY: usize = 1440;
pub const ROWS: usize = 7;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Span {
    Hour,
    SixHours,
    Day,
    Week,
    Month,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Table {
    Channels,
    Minutes,
    Washes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HistoryAction {
    Seek(usize),
    Shift(i32),
    Jump(usize),
    ChooseDay(usize),
    Calendar,
    Period(Span),
    Select(Channel),
    Source(Option<Source>),
    Tab(Table),
    Page(usize),
    /// The UI translates a position within the inclusive interval to Seek.
    Scrub(usize, usize),
}

pub fn hhmm(minute: usize) -> String {
    format!("{:02}:{:02}", minute % DAY / 60, minute % 60)
}

pub struct Replay {
    pub data: Archive,
    pub reports: Option<super::Reports>,
    pub cursor: usize,
    pub channel: Channel,
    pub source: Option<Source>,
    pub span: Span,
    pub tab: Table,
    pub table_page: usize,
    pub calendar: bool,
    pub(super) paused: bool,
    pub(super) speed: u8,
    pub(super) log: VecDeque<Entry>,
    // Repaint and scrubbing should not rescan 30 days for each table column.
    summaries: [OnceCell<Summary>; CHANNELS.len()],
}

impl Replay {
    pub(super) fn new(data: Archive) -> Self {
        let mut r = Self {
            data,
            reports: None,
            cursor: 14 * DAY + 603,
            channel: FLOWS[0],
            source: None,
            span: Span::Day,
            tab: Table::Channels,
            table_page: 0,
            calendar: false,
            paused: true,
            speed: 1,
            log: VecDeque::new(),
            summaries: Default::default(),
        };
        r.refresh_log();
        r
    }

    pub fn day(&self) -> usize {
        self.cursor / DAY + 1
    }
    pub fn day_start(&self) -> usize {
        self.cursor / DAY * DAY
    }

    pub fn range(&self) -> Range<usize> {
        let n = match self.span {
            Span::Hour => 60,
            Span::SixHours => 360,
            Span::Day => DAY,
            Span::Week => 7 * DAY,
            Span::Month => MINUTES,
        };
        // Full seven-day intervals, including at the right edge of the archive.
        let first = (self.cursor / n * n).min(MINUTES - n);
        first..first + n
    }
    pub fn channels(&self) -> impl Iterator<Item = Channel> + use<> {
        let source = self.source;
        FLOWS
            .into_iter()
            .chain(
                CHANNELS
                    .into_iter()
                    .filter(|c| !matches!(c, Channel::Flow(..))),
            )
            .filter(move |c| source.is_none_or(|s| s == c.source()))
    }
    pub fn washes(&self) -> impl Iterator<Item = &Wash> {
        let day = self.day_start()..self.day_start() + DAY;
        self.data
            .washes
            .iter()
            .filter(move |w| day.contains(&w.start))
    }
    pub fn minute_rows(&self) -> Range<usize> {
        let first = self
            .cursor
            .saturating_sub(ROWS / 2)
            .clamp(self.day_start(), self.day_start() + DAY - ROWS);
        first..first + ROWS
    }
    pub fn pages(&self) -> usize {
        match self.tab {
            Table::Channels => self.channels().count(),
            Table::Washes => self.washes().count(),
            Table::Minutes => DAY,
        }
        .div_ceil(ROWS)
        .max(1)
    }
    pub fn value_at(&self, minute: usize, c: Channel) -> Option<f64> {
        let s = self.data.frames.get(minute)?;
        s.online(c.source()).then(|| s.value(c))
    }
    /// Mean uses only received readings. Count is kept for gap reporting.
    pub fn stats(&self, c: Channel) -> Summary {
        let index = c.index();
        *self.summaries[index].get_or_init(|| {
            let source = c.source();
            let mut count = 0;
            let (mut lo, mut sum, mut hi) = (f64::INFINITY, 0., f64::NEG_INFINITY);
            for frame in &self.data.frames[self.range()] {
                if !frame.online(source) {
                    continue;
                }
                let v = frame.readings[index];
                lo = lo.min(v);
                sum += v;
                hi = hi.max(v);
                count += 1;
            }
            if count == 0 {
                (None, 0)
            } else {
                (Some([lo, sum / count as f64, hi]), count)
            }
        })
    }
    fn refresh_log(&mut self) {
        let range = self.day_start()..self.day_start() + DAY;
        self.log = self
            .data
            .events
            .iter()
            .rev()
            .filter(|e| range.contains(&e.minute))
            .map(|e| Entry {
                time: (e.minute % DAY * 60) as u64,
                kind: match e.kind {
                    EventKind::Wash => Kind::Wash,
                    EventKind::Warning => Kind::Warning,
                    EventKind::Loss => Kind::Loss,
                    EventKind::Restored => Kind::Restored,
                },
                message: e.message.clone(),
                filter: e.filter,
            })
            .collect();
    }
    fn seek(&mut self, time: usize, pause: bool) {
        let previous = self.day();
        self.cursor = time.min(MINUTES - 1);
        self.paused = pause || self.cursor == MINUTES - 1;
        if self.day() != previous {
            self.refresh_log();
            if self.tab == Table::Washes {
                self.table_page = 0;
            }
        }
    }
    pub(super) fn apply(&mut self, intent: super::Intent) {
        use super::Intent::*;
        use HistoryAction::*;
        let previous_range = self.range();
        match intent {
            TogglePause if self.cursor == MINUTES - 1 => self.seek(0, false),
            TogglePause => self.paused = !self.paused,
            Step => self.seek(self.cursor + 1, true),
            Tick if !self.paused => self.seek(self.cursor + self.speed as usize, false),
            NextSpeed => {
                self.speed = match self.speed {
                    1 => 5,
                    5 => 15,
                    15 => 60,
                    _ => 1,
                }
            }
            History(Seek(t) | Jump(t)) => self.seek(t, true),
            History(Shift(offset)) => {
                self.seek(self.cursor.saturating_add_signed(offset as isize), true)
            }
            History(ChooseDay(day)) if (1..=MINUTES / DAY).contains(&day) => {
                self.seek((day - 1) * DAY + self.cursor % DAY, true);
                self.calendar = false;
            }
            History(Calendar) => {
                self.calendar = !self.calendar;
                self.paused = true;
            }
            History(Period(span)) => self.span = span,
            History(Select(c)) if self.channels().any(|ch| ch == c) => self.channel = c,
            History(Source(src)) => {
                self.source = src;
                if src.is_some_and(|s| s != self.channel.source()) {
                    let first = self.channels().next().unwrap();
                    self.channel = first;
                }
                self.table_page =
                    self.channels().position(|c| c == self.channel).unwrap_or(0) / ROWS;
            }
            History(Tab(tab)) => {
                self.tab = tab;
                self.table_page = match tab {
                    Table::Channels => {
                        self.channels().position(|c| c == self.channel).unwrap_or(0) / ROWS
                    }
                    Table::Washes => {
                        self.washes()
                            .position(|w| w.end > self.cursor)
                            .unwrap_or_else(|| self.washes().count().saturating_sub(1))
                            / ROWS
                    }
                    Table::Minutes => 0,
                };
            }
            History(Page(n)) => self.table_page = n.min(self.pages() - 1),
            _ => {}
        }
        if previous_range != self.range() {
            self.summaries = Default::default();
        }
    }
}
