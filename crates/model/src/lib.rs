//! State and intents shared by all presentations. No graphics or timers.
mod live;
pub mod live_history;
mod reports;
pub use live::{Input, Live, LiveRead, LiveResult, State};
pub use reports::*;
mod replay;
pub use eshkakon_telemetry::{
    CHANNELS, Channel, Feed, Filter, Scenario, Simulator, Snapshot, Source,
};
pub use replay::*;
use std::collections::VecDeque;
use std::path::PathBuf;

/// Connections as drawn on the archived right-hand screen, independent
/// of the UI layout. Both gates share a single *upstream* meter A·R4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intake {
    pub meter: Channel,
    pub gate: u8,
    pub sections: [u8; 2],
}

pub const INTAKES: [Intake; 2] = [
    Intake {
        meter: Channel::Flow(Source::A, 1),
        gate: 1,
        sections: [4, 3],
    },
    Intake {
        meter: Channel::Flow(Source::A, 2),
        gate: 2,
        sections: [2, 1],
    },
];
pub const BYPASS: Channel = Channel::Flow(Source::A, 4);

const WINDOW: usize = 301;
const LOG_CAPACITY: usize = 120;
pub const EVENTS_PER_PAGE: usize = 10;
pub const FLOWS: [Channel; 8] = {
    use Channel::Flow;
    use Source::*;
    [
        Flow(A, 1),
        Flow(A, 2),
        Flow(A, 3),
        Flow(A, 4),
        Flow(B, 1),
        Flow(B, 2),
        Flow(B, 3),
        Flow(B, 4),
    ]
};
pub const QUALITY: [Channel; 5] = {
    use Channel::*;
    [WaterTemp, AirTemp, TurbidityIn, TurbidityOut, Chlorine]
};
pub const SCENARIOS: [Scenario; 5] = [
    Scenario::Normal,
    Scenario::Wash,
    Scenario::Turbidity,
    Scenario::LossA,
    Scenario::LossB,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Scheme,
    Readings,
    Journal,
    Archive,
    Reports,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Detail {
    Channel(Channel),
    Filter(u8),
    /// Two separately recorded readings at the same spot on the old diagrams.
    Wash,
}

/// Route state. An uninstrumented pipe says nothing about the actual flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowState {
    Flowing,
    Zero,
    Missing,
    Unmetered,
}

impl FlowState {
    /// Qualitative indication for a path shown with two readings. Only
    /// report zero when both are available. Never add the meter values.
    pub fn common(a: Self, b: Self) -> Self {
        use FlowState::*;
        match (a, b) {
            (Flowing, _) | (_, Flowing) => Flowing,
            (Missing, _) | (_, Missing) => Missing,
            (Zero, Zero) => Zero,
            _ => Unmetered,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WashProgress {
    pub filter: u8,
    pub seconds: u32,
    /// Cubic metres from A·R3 alone.
    pub volume: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Intent {
    Sources,
    SelectInput(Input),
    ToggleEmulator,
    LiveHistory(live_history::Action),
    Navigate(Page),
    SwitchMode,
    History(HistoryAction),
    Report(ReportAction),
    Inspect(Detail),
    Back,
    TogglePause,
    Step,
    NextSpeed,
    Reset,
    Simulate(Scenario),
    LogPage(usize),
    Tick,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    System,
    Wash,
    Loss,
    Restored,
    Warning,
    Overflow,
}

#[derive(Debug, Clone, Copy)]
pub struct TrendPoint {
    /// Horizontal fraction of the displayed time range.
    pub position: f32,
    pub value: f64,
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub time: u64,
    pub kind: Kind,
    pub message: String,
    pub filter: Option<u8>,
}

pub struct Station<F = Simulator> {
    feed: F,
    elapsed: u64,
    history: VecDeque<Snapshot>,
    last_good: [Option<u64>; 2],
    log: VecDeque<Entry>,
    page: Page,
    log_page: usize,
    detail: Option<Detail>,
    parent: Option<Detail>,
    paused: bool,
    speed: u8,
    scenario: Scenario,
    archive_path: Option<PathBuf>,
    archive_error: Option<String>,
    playback: Option<Replay>,
    in_archive: bool,
    paths: live::Paths,
    sources_open: bool,
    live: Option<Box<Live>>,
}

pub type Demo = Station<Simulator>;

impl Default for Demo {
    fn default() -> Self {
        Self::new(Simulator::default())
    }
}

impl<F: Feed + Default> Station<F> {
    /// Fill a five-minute history, including actual cycle transitions from this feed.
    pub fn new(feed: F) -> Self {
        let mut station = Self {
            feed,
            elapsed: 0,
            history: VecDeque::with_capacity(WINDOW),
            last_good: [None; 2],
            log: VecDeque::with_capacity(LOG_CAPACITY),
            page: Page::Scheme,
            log_page: 0,
            detail: None,
            parent: None,
            paused: false,
            speed: 1,
            scenario: Scenario::Normal,
            archive_path: None,
            archive_error: None,
            playback: None,
            in_archive: false,
            paths: live::Paths::default(),
            sources_open: false,
            live: None,
        };
        station.sample(false);
        station.record(
            Kind::System,
            "Запущена имитация двух источников".into(),
            None,
        );
        station.advance(WINDOW - 1);
        station
    }
    /// Opening the archive is deferred until the first request. The simulator
    /// stays usable without the optional database.
    pub fn with_archive(mut self, path: PathBuf) -> Self {
        self.archive_path = Some(path);
        self
    }
    pub fn archive_error(&self) -> Option<&str> {
        self.archive_error.as_deref()
    }
    pub fn replay(&self) -> Option<&Replay> {
        self.playback.as_ref().filter(|_| self.in_archive)
    }
    fn enter_archive(&mut self) {
        if self.playback.is_none() {
            let loaded = self
                .archive_path
                .as_deref()
                .ok_or_else(|| "Файл демоархива не задан".to_owned())
                .and_then(Archive::open);
            match loaded {
                Ok(data) => {
                    self.playback = Some(Replay::new(data));
                    self.archive_error = None;
                }
                Err(error) => {
                    self.archive_error = Some(error);
                    self.page = Page::Archive;
                    return;
                }
            }
        }
        self.in_archive = true;
    }
    pub fn dispatch(&mut self, action: Intent) {
        use Intent::*;
        if self.dispatch_source(action) {
            return;
        }
        if matches!(action, Report(ReportAction::Kind(_)))
            && (self.page != Page::Reports || self.detail.is_some())
        {
            self.dispatch(Navigate(Page::Reports));
        }
        if action == SwitchMode {
            self.detail = None;
            self.parent = None;
            self.log_page = 0;
            if self.in_archive {
                self.in_archive = false;
                if let Some(r) = &mut self.playback {
                    r.paused = true;
                    r.calendar = false;
                }
                if matches!(self.page, Page::Archive | Page::Reports) {
                    self.page = Page::Scheme;
                }
            } else {
                self.enter_archive();
            }
            return;
        }
        if matches!(action, Navigate(Page::Archive | Page::Reports))
            && !self.in_archive
            && self.live.is_none()
        {
            self.enter_archive();
        }
        if let Some(r) = self.playback.as_mut().filter(|_| self.in_archive) {
            if action == Navigate(Page::Reports) {
                r.paused = true;
                let reports = r
                    .reports
                    .get_or_insert_with(|| Reports::new(&r.data, r.cursor));
                reports.update(&r.data, r.cursor, None);
            }
            if let Report(cmd) = action {
                if self.page == Page::Reports
                    && let Some(view) = &mut r.reports
                {
                    r.paused = true;
                    view.update(&r.data, r.cursor, Some(cmd));
                }
                return;
            }
            if action == Back && r.calendar {
                r.calendar = false;
                return;
            }
            if matches!(action, Navigate(_) | Back | History(HistoryAction::Jump(_))) {
                r.calendar = false;
            }
            if matches!(
                action,
                History(_) | Tick | Step | TogglePause | NextSpeed | Reset | Simulate(_)
            ) {
                let day = r.day();
                let previous = r.cursor;
                r.apply(action);
                if self.page == Page::Reports
                    && previous != r.cursor
                    && let Some(view) = &mut r.reports
                {
                    view.update(&r.data, r.cursor, None);
                }
                if day != r.day() {
                    self.log_page = 0;
                }
                if matches!(action, History(HistoryAction::Jump(_))) {
                    self.dispatch(Navigate(Page::Scheme));
                }
                return;
            }
        }
        match action {
            Navigate(page) => {
                self.page = page;
                self.detail = None;
                self.parent = None;
                self.log_page = 0;
            }
            Inspect(Detail::Filter(n)) if !(1..=12).contains(&n) => {}
            Inspect(Detail::Channel(c)) if !CHANNELS.contains(&c) => {}
            Inspect(d) => {
                if self.detail == Some(Detail::Wash)
                    && matches!(d, Detail::Channel(Channel::Flow(_, 3)))
                {
                    self.parent = self.detail;
                } else if !matches!(d, Detail::Channel(Channel::Flow(_, 3))) {
                    self.parent = None;
                }
                self.detail = Some(d);
            }
            Back => {
                if self.detail.is_some() {
                    self.detail = self.parent.take();
                } else {
                    self.page = Page::Scheme;
                }
            }
            LogPage(n) => self.log_page = n.min(self.log_pages() - 1),
            TogglePause => self.paused = !self.paused,
            Step => {
                self.paused = true;
                self.advance(1);
            }
            NextSpeed => {
                self.speed = match self.speed {
                    1 => 5,
                    5 => 30,
                    _ => 1,
                }
            }
            Reset => {
                let mut next = Self::new(F::default());
                next.archive_path = self.archive_path.take();
                next.playback = self.playback.take();
                next.paths = std::mem::take(&mut self.paths);
                *self = next;
            }
            Tick if !self.paused => self.advance(self.speed.into()),
            Simulate(s) if self.scenario != s => {
                let clear = self.scenario == Scenario::Turbidity;
                self.scenario = s;
                self.sample(true);
                if clear {
                    self.record(
                        Kind::Restored,
                        "Завершён сценарий повышенной мутности".into(),
                        None,
                    );
                }
                let kind = if s == Scenario::Turbidity {
                    Kind::Warning
                } else {
                    Kind::System
                };
                self.record(
                    kind,
                    format!("Выбран сценарий «{}»", scenario_name(s)),
                    None,
                );
            }
            _ => {}
        }
    }

    fn advance(&mut self, steps: usize) {
        // At higher playback speeds still integrate and inspect every simulated second.
        for _ in 0..steps {
            self.elapsed += 1;
            self.sample(false);
        }
    }

    fn sample(&mut self, replace: bool) {
        let next = self.feed.sample(self.elapsed, self.scenario);
        let mut events = Vec::new();
        for src in [Source::A, Source::B] {
            if next.online(src) {
                self.last_good[src.index()] = Some(self.elapsed);
            }
            if self
                .history
                .back()
                .is_some_and(|s| s.online(src) != next.online(src))
            {
                let event = if next.online(src) {
                    (
                        Kind::Restored,
                        format!("Источник {src:?} снова передаёт показания"),
                        None,
                    )
                } else {
                    (
                        Kind::Loss,
                        format!("Источник {src:?} недоступен. Показания скрыты"),
                        None,
                    )
                };
                events.push(event);
                // We can observe the current state after an outage, but the
                // start of this wash may have occurred inside the gap.
                if src == Source::A && next.online(src) {
                    for (i, &state) in next.filters.iter().enumerate() {
                        if state == Filter::Washing {
                            let num = i as u8 + 1;
                            events.push((
                                Kind::Wash,
                                format!("Фильтр №{num} · при восстановлении связи идёт промывка"),
                                Some(num),
                            ));
                        }
                    }
                }
            }
        }
        if let Some(prev) = self
            .history
            .back()
            .filter(|s| s.online(Source::A) && next.online(Source::A))
        {
            for (i, (&was, &now)) in prev.filters.iter().zip(&next.filters).enumerate() {
                if was == now {
                    continue;
                }
                let num = i as u8 + 1;
                let note = if now == Filter::Washing {
                    format!("Фильтр №{num} · началась промывка")
                } else if was == Filter::Washing {
                    format!("Фильтр №{num} · завершена промывка")
                } else {
                    format!("Фильтр №{num} · {}", filter_name(now))
                };
                events.push((Kind::Wash, note, Some(num)));
            }
        }
        if replace {
            self.history.pop_back();
        }
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        self.history.push_back(next);
        for (kind, message, filter) in events {
            self.record(kind, message, filter);
        }
    }

    fn record(&mut self, kind: Kind, message: String, filter: Option<u8>) {
        if self.log.len() == LOG_CAPACITY {
            self.log.pop_back();
        }
        self.log.push_front(Entry {
            time: self.now().seconds,
            kind,
            message,
            filter,
        });
    }

    pub fn now(&self) -> &Snapshot {
        if let Some(l) = self.live() {
            return &l.frame;
        }
        if let Some(r) = self.replay() {
            return &r.data.frames[r.cursor];
        }
        self.history.back().expect("initial sample")
    }
    pub fn scenario(&self) -> Scenario {
        if self.live.is_some() {
            return Scenario::Normal;
        }
        if let Some(r) = self.replay() {
            return if !self.now().online(Source::A) {
                Scenario::LossA
            } else if !self.now().online(Source::B) {
                Scenario::LossB
            } else if r.data.turbidity[r.cursor] {
                Scenario::Turbidity
            } else {
                Scenario::Normal
            };
        }
        self.scenario
    }
    pub fn paused(&self) -> bool {
        self.live.is_none() && self.replay().map_or(self.paused, |r| r.paused)
    }
    pub fn speed(&self) -> u8 {
        self.replay().map_or(self.speed, |r| r.speed)
    }
    pub fn page(&self) -> Page {
        self.page
    }
    pub fn detail(&self) -> Option<Detail> {
        self.detail
    }
    pub fn log(&self) -> &VecDeque<Entry> {
        if let Some(l) = self.live() {
            return &l.log;
        }
        self.replay().map_or(&self.log, |r| &r.log)
    }
    pub fn log_page(&self) -> usize {
        self.log_page
    }
    pub fn log_pages(&self) -> usize {
        self.log().len().div_ceil(EVENTS_PER_PAGE).max(1)
    }
    pub fn age(&self, src: Source) -> Option<u64> {
        if let Some(l) = self.live() {
            return l.age(src);
        }
        if let Some(r) = self.replay() {
            return r.data.frames[..=r.cursor]
                .iter()
                .rev()
                .position(|s| s.online(src))
                .map(|n| n as u64 * 60);
        }
        self.last_good[src.index()].map(|t| self.elapsed - t)
    }
    /// Minimum, average and maximum over valid samples in the visible interval.
    pub fn statistics(&self, c: Channel) -> Option<[f64; 3]> {
        let mut values = self.trend(c).flatten();
        let first = values.next()?;
        let (lo, sum, hi, n) = values.fold((first, first, first, 1.), |(lo, sum, hi, n), v| {
            (lo.min(v), sum + v, hi.max(v), n + 1.)
        });
        Some([lo, sum / n, hi])
    }
    pub fn value(&self, channel: Channel) -> Option<f64> {
        self.now()
            .online(channel.source())
            .then(|| self.now().value(channel))
            .filter(|n| n.is_finite())
    }

    /// Illustrative ranges of the simulator and June replay only. The live
    /// calibration does not specify the empty and full levels of each tank.
    pub fn demo_fill(&self, channel: Channel) -> Option<f32> {
        if self.live().is_some() {
            return None;
        }
        let level = self.value(channel)?;
        let (empty, full) = match channel {
            Channel::Reservoir => (1211.7, 1212.25),
            Channel::Section(_) => (0., 6.4),
            Channel::Tank1000 | Channel::Tank300 | Channel::Uglovoy => (0., 5.4),
            _ => return None,
        };
        Some(((level - empty) / (full - empty)).clamp(0., 1.) as f32)
    }

    pub fn flow_state(&self, c: Channel) -> FlowState {
        if !matches!(c, Channel::Flow(_, 1..=4)) {
            return FlowState::Unmetered;
        }
        match self.value(c) {
            Some(0.) => FlowState::Zero,
            Some(v) if v.is_finite() => FlowState::Flowing,
            _ => FlowState::Missing,
        }
    }

    /// All three estimates use the same elevation from B·D3.
    pub fn volumes(&self) -> Option<[f64; 3]> {
        if self.live.is_some() {
            return None;
        }
        self.now()
            .online(Channel::Reservoir.source())
            .then_some(self.now().volumes)
    }

    pub fn wash_progress(&self) -> Option<WashProgress> {
        if self.live.is_some() {
            return None;
        }
        Some(WashProgress {
            filter: self.washing()?,
            seconds: self.now().wash_seconds,
            volume: self.now().wash_volume,
        })
    }

    pub fn partial(&self, c: Channel) -> [bool; 3] {
        self.replay()
            .map_or([false; 3], |r| r.data.partial[r.cursor][c.source().index()])
    }
    pub fn totals(&self, channel: Channel) -> Option<[f64; 3]> {
        if self.live.is_some() {
            return None;
        }
        match channel {
            Channel::Flow(src, n @ 1..=4) if self.now().online(src) => {
                Some(self.now().total(src, n))
            }
            _ => None,
        }
    }
    pub fn filter(&self, n: u8) -> Option<Filter> {
        if !self.now().online(Source::A) {
            return None;
        }
        self.now().filters.get(n.checked_sub(1)? as usize).copied()
    }
    pub fn washing(&self) -> Option<u8> {
        (1..=12).find(|n| self.filter(*n) == Some(Filter::Washing))
    }
    /// Missing frames are distinct from a measured zero, including after reconnection.
    pub fn trend(&self, c: Channel) -> impl ExactSizeIterator<Item = Option<f64>> + '_ {
        let replay = self.replay();
        let size = if self.live.is_some() {
            WINDOW
        } else if replay.is_some() {
            61
        } else {
            self.history.len()
        };
        (0..size).map(move |i| {
            if let Some(l) = self.live() {
                return l.trend(c, i);
            }
            if let Some(r) = replay {
                return r.value_at((r.cursor + i).checked_sub(size - 1)?, c);
            }
            let s = &self.history[i];
            s.online(c.source()).then(|| s.value(c))
        })
    }

    /// Gaps depend on the session's polling cadence. Do not insert synthetic
    /// values into either the series or the channel statistics.
    pub fn trend_points(&self, c: Channel) -> impl Iterator<Item = TrendPoint> + '_ {
        let trend = self.trend(c);
        let width = trend.len().saturating_sub(1).max(1) as f32;
        let mut previous = None;
        trend.enumerate().filter_map(move |(i, value)| {
            let value = value?;
            let connected = previous.replace(i).is_some_and(|from| {
                self.live()
                    .map_or_else(|| i == from + 1, |live| live.connected(c, from, i))
            });
            Some(TrendPoint {
                position: i as f32 / width,
                value,
                connected,
            })
        })
    }

    pub fn reading(&self, c: Channel) -> String {
        self.value(c)
            .map_or_else(|| "—".into(), |v| number(v, c.decimals()))
    }
}

pub fn scenario_name(s: Scenario) -> &'static str {
    match s {
        Scenario::Normal => "Штатный режим",
        Scenario::Wash => "Промывка",
        Scenario::LossA => "Нет связи A",
        Scenario::LossB => "Нет связи B",
        Scenario::Turbidity => "Мутность",
    }
}

pub fn filter_name(f: Filter) -> &'static str {
    match f {
        Filter::Filtering => "Фильтрация",
        Filter::Washing => "Промывка",
        Filter::Standby => "Ожидание",
    }
}
pub fn clock(t: u64) -> String {
    format!("{:02}:{:02}:{:02}", t / 3600 % 24, t / 60 % 60, t % 60)
}
pub fn number(value: f64, precision: usize) -> String {
    let mut formatted = format!("{:.*}", precision, value.abs()).replace('.', ",");
    let end = formatted.find(',').unwrap_or(formatted.len());
    for i in (1..end).rev().skip(2).step_by(3) {
        formatted.insert(i, ' ');
    }
    if value < 0. {
        formatted.insert(0, '−');
    }
    formatted
}

#[cfg(test)]
mod tests {
    use super::*;
    use Intent::*;
    #[test]
    fn archived_intakes_and_common_meter() {
        let [left, right] = INTAKES;
        assert_eq!(
            (left.gate, left.meter.name(), left.sections),
            (1, "Задвижка 22", [4, 3])
        );
        assert_eq!(
            (right.gate, right.meter.name(), right.sections),
            (2, "Задвижка 21", [2, 1])
        );
        assert_eq!(BYPASS.code(), "A·R4");
        use FlowState::*;
        assert_eq!(FlowState::common(Zero, Missing), Missing);
        assert_eq!(FlowState::common(Missing, Flowing), Flowing);
        assert_eq!(FlowState::common(Zero, Zero), Zero);
        assert_eq!(FlowState::common(Zero, Unmetered), Unmetered);
    }

    #[test]
    fn back_from_a_wash_meter_returns_to_both_graphs() {
        let mut m = Demo::default();
        m.dispatch(Inspect(Detail::Wash));
        m.dispatch(Inspect(Detail::Channel(Channel::Flow(Source::A, 3))));
        m.dispatch(Back);
        assert_eq!(m.detail(), Some(Detail::Wash));
        m.dispatch(Back);
        assert_eq!(m.detail(), None);
        m.dispatch(Inspect(Detail::Channel(Channel::Flow(Source::B, 3))));
        m.dispatch(Back);
        assert_eq!(m.detail(), None);
    }
    #[test]
    fn pause_step_speed_reset() {
        let mut m = Demo::default();
        let start = m.now().seconds;
        m.dispatch(TogglePause);
        m.dispatch(NextSpeed);
        m.dispatch(Tick);
        assert_eq!(m.now().seconds, start);
        m.dispatch(Step);
        assert_eq!(m.now().seconds, start + 1);
        m.dispatch(TogglePause);
        m.dispatch(Tick);
        assert_eq!(m.now().seconds, start + 6);
        m.dispatch(Reset);
        assert_eq!(m.now().seconds, start);
        assert!(!m.paused());
    }
    #[test]
    fn outages_are_independent_and_remain_gaps() {
        let mut m = Demo::default();
        for (failed, other, s) in [
            (Source::A, Source::B, Scenario::LossA),
            (Source::B, Source::A, Scenario::LossB),
        ] {
            let channel = Channel::Flow(failed, 1);
            m.dispatch(Simulate(s));
            m.dispatch(Tick);
            assert!(m.value(channel).is_none());
            assert!(m.totals(channel).is_none());
            assert!(m.value(Channel::Flow(other, 1)).is_some());
            assert!(m.age(failed).unwrap() >= 1);
            m.dispatch(Tick);
            m.dispatch(Simulate(Scenario::Normal));
            assert!(m.trend(channel).any(|p| p.is_none()));
            assert!(m.value(channel).is_some());
            assert_eq!(m.trend(channel).len(), WINDOW);
        }
    }
    #[test]
    fn loss_is_a_gap_even_after_a_full_window_and_recovery() {
        let mut m = Demo::default();
        m.dispatch(NextSpeed);
        m.dispatch(NextSpeed);
        m.dispatch(Simulate(Scenario::LossB));
        for _ in 0..11 {
            m.dispatch(Tick);
        }
        assert_eq!(m.statistics(Channel::WaterTemp), None);
        assert!(m.statistics(Channel::Tank1000).is_some());
        m.dispatch(Simulate(Scenario::Normal));
        let value = m.value(Channel::WaterTemp).unwrap();
        assert_eq!(m.statistics(Channel::WaterTemp), Some([value; 3]));
        assert_eq!(m.value(Channel::Flow(Source::B, 4)), Some(0.));
    }

    #[test]
    fn detail_returns_to_origin_and_wash_transitions_reach_the_log() {
        let mut m = Demo::default();
        m.dispatch(Navigate(Page::Readings));
        let active = m.washing().unwrap();
        m.dispatch(Inspect(Detail::Filter(active)));
        m.dispatch(NextSpeed);
        m.dispatch(NextSpeed);
        for _ in 0..3 {
            m.dispatch(Tick);
        }
        assert!(
            m.log()
                .iter()
                .any(|e| e.filter == Some(active) && e.message.contains("завершена"))
        );
        m.dispatch(Back);
        assert_eq!(m.detail(), None);
        assert_eq!(m.page(), Page::Readings);
    }

    #[test]
    fn route_state_and_derived_values_follow_their_own_source() {
        use Channel::Flow;
        use FlowState::*;
        use Source::{A, B};
        let mut m = Demo::default();
        let volumes = m.volumes().unwrap();
        let wash = m.wash_progress().unwrap();
        assert_eq!(wash.filter, m.washing().unwrap());
        assert!(wash.seconds > 0 && wash.volume > 0.);
        assert_eq!(m.flow_state(Channel::Tank300), Unmetered);
        assert_eq!(m.flow_state(Flow(A, 4)), Zero);
        assert_eq!(m.flow_state(Flow(B, 1)), Flowing);

        m.dispatch(Simulate(Scenario::LossA));
        assert_eq!(m.flow_state(Flow(A, 4)), Missing);
        assert_eq!(m.flow_state(Flow(B, 1)), Flowing);
        assert_eq!(m.wash_progress(), None);
        assert_eq!(m.volumes(), Some(volumes));

        m.dispatch(Simulate(Scenario::LossB));
        assert_eq!(m.flow_state(Flow(B, 1)), Missing);
        assert_eq!(m.flow_state(Flow(A, 4)), Zero);
        assert_eq!(m.wash_progress(), Some(wash));
        assert_eq!(m.volumes(), None);

        m.dispatch(Simulate(Scenario::Normal));
        m.advance(90);
        assert_eq!(m.wash_progress(), None);
        assert_eq!(m.flow_state(Flow(A, 3)), Zero);
    }

    #[test]
    fn reconnect_reports_a_wash_without_inventing_its_start() {
        let mut m = Demo::default();
        m.advance(90);
        assert_eq!(m.washing(), None);
        m.dispatch(Simulate(Scenario::LossA));
        m.advance(210);
        assert_eq!(m.wash_progress(), None);
        m.dispatch(Simulate(Scenario::Normal));
        let wash = m.wash_progress().unwrap();
        assert!(wash.seconds > 0);
        let records = m
            .log()
            .iter()
            .filter(|e| e.filter == Some(wash.filter))
            .collect::<Vec<_>>();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].time, m.now().seconds);
        assert!(records[0].message.contains("при восстановлении"));
    }

    #[test]
    fn accelerated_ticks_preserve_samples_totals_and_events() {
        let mut regular = Demo::default();
        let mut fast = Demo::default();
        fast.dispatch(NextSpeed);
        fast.dispatch(NextSpeed);
        for (scenario, blocks) in [
            (Scenario::Normal, 3),
            (Scenario::Wash, 1),
            (Scenario::LossA, 1),
            (Scenario::Normal, 2),
        ] {
            regular.dispatch(Simulate(scenario));
            fast.dispatch(Simulate(scenario));
            for _ in 0..blocks {
                for _ in 0..30 {
                    regular.dispatch(Tick);
                }
                fast.dispatch(Tick);
                assert_eq!(regular.now().seconds, fast.now().seconds);
                assert_eq!(regular.now().totals, fast.now().totals);
                assert_eq!(regular.wash_progress(), fast.wash_progress());
                assert_eq!(regular.log(), fast.log());
                for channel in CHANNELS {
                    assert!(
                        regular.trend(channel).eq(fast.trend(channel)),
                        "{channel:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn journal_and_history_are_bounded() {
        let mut m = Demo::default();
        for _ in 0..100 {
            m.dispatch(Simulate(Scenario::LossB));
            m.dispatch(Simulate(Scenario::Normal));
        }
        assert_eq!(m.log().len(), LOG_CAPACITY);
        m.dispatch(LogPage(999));
        assert_eq!(m.log_page(), m.log_pages() - 1);
        assert_eq!(number(8273941., 0), "8 273 941");
        assert_eq!(number(0.26, 2), "0,26");
    }
}
