//! The operator view owns only sessions it started itself. An external database
//! is always an observer input, even when it happens to contain demo samples.
use super::{
    Channel, Entry, Feed, Filter, Intent, Kind, Page, Snapshot, Source, Station, WINDOW,
    live_history,
};
pub use eshkakon_archive::eles::State;
use eshkakon_archive::eles::{self, Profile, View};
use eshkakon_collector::DemoSession;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

// Never keep displaying an online state beyond the collector's heartbeat
// timeout if a slow disk or a large query delays the worker indefinitely.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const READ_DELAY: &str = "Ответ базы ЭЛЕС задерживается. Ожидание свежих данных.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Input {
    Simulation,
    Emulator,
    Database,
}

#[derive(Default)]
pub(super) struct Paths {
    emulator: PathBuf,
    database: PathBuf,
}

/// Self-contained work for a blocking executor. Never move a database
/// connection, session owner, or UI state between threads.
#[derive(Clone, Debug)]
pub struct LiveRead {
    token: Arc<Instant>,
    path: PathBuf,
    history: Option<live_history::Query>,
}

#[derive(Debug)]
pub struct LiveResult {
    request: LiveRead,
    at_ms: i64,
    view: Result<View, String>,
    history: Result<Option<live_history::Day>, String>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl LiveRead {
    pub fn execute(self) -> LiveResult {
        let at_ms = now_ms();
        let view = eles::read(&self.path, at_ms);
        let history = match (&view, self.history) {
            (Err(error), _) => Err(error.clone()),
            (_, Some(query)) => query.load(&self.path),
            (_, None) => Ok(None),
        };
        LiveResult {
            request: self,
            at_ms,
            view,
            history,
        }
    }

    pub fn failed(self, reason: String) -> LiveResult {
        LiveResult {
            request: self,
            at_ms: now_ms(),
            view: Err(reason.clone()),
            history: Err(reason),
        }
    }
}

pub struct Live {
    input: Input,
    path: PathBuf,
    session: Option<DemoSession>,
    start_error: Option<String>,
    error: Option<String>,
    now_ms: i64,
    data: Option<View>,
    pub(super) frame: Snapshot,
    pub(super) log: VecDeque<Entry>,
    history: live_history::History,
    requested: bool,
    in_flight: Option<Arc<Instant>>,
    first_read: bool,
    // At most one sample per wall-clock second, no interpolation across gaps.
    indices: [[Option<usize>; WINDOW]; 2],
}

fn empty(ms: i64) -> Snapshot {
    Snapshot {
        seconds: (ms / 1000).rem_euclid(86400) as u64,
        readings: [f64::NAN; 21],
        available: [false; 2],
        filters: [Filter::Filtering; 12],
        wash_seconds: 0,
        wash_volume: f64::NAN,
        totals: [[f64::NAN; 3]; 8],
        volumes: [f64::NAN; 3],
    }
}

impl Live {
    fn open(input: Input, path: PathBuf) -> Self {
        let now_ms = now_ms();
        let mut live = Self {
            input,
            path,
            session: None,
            start_error: None,
            error: None,
            now_ms,
            data: None,
            frame: empty(now_ms),
            log: VecDeque::new(),
            history: Default::default(),
            requested: true,
            in_flight: None,
            first_read: true,
            indices: [[None; WINDOW]; 2],
        };
        if input == Input::Emulator {
            live.start();
        }
        live
    }
    fn start(&mut self) {
        let result = (|| {
            if self.path.as_os_str().is_empty() {
                return Err("Не задана папка для эмулятора".to_string());
            }
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            DemoSession::start(&self.path)
        })();
        match result {
            Ok(session) => {
                self.session = Some(session);
                self.start_error = None;
            }
            Err(err) => self.start_error = Some(err),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn running(&self) -> bool {
        self.session.is_some()
    }
    pub fn loading(&self) -> bool {
        self.data.is_none() && self.error.is_none()
    }
    pub fn profile(&self, source: Source) -> Option<&Profile> {
        self.data
            .as_ref()
            .map(|view| &view.profiles[source.index()])
    }
    pub fn mode(&self) -> &'static str {
        match self.data.as_ref().map(|d| d.mode.as_str()) {
            Some("demo") if self.input == Input::Database => "Демо SQLite",
            Some("demo") => "Эмулятор",
            Some("poll") => "Опрос · стенд",
            Some("passive") => "Приём",
            _ if self.input == Input::Emulator => "Эмулятор",
            _ => "База SQLite",
        }
    }
    pub fn age(&self, s: Source) -> Option<u64> {
        let last = self.profile(s)?.last.as_ref()?;
        Some(self.now_ms.saturating_sub(last.at_ms).max(0) as u64 / 1000)
    }

    /// Each input is independent of the displayed analog level. A stopped
    /// session must never appear to be positively reporting "no overflow".
    pub fn overflow(&self, source: Source, tank: Channel) -> Option<bool> {
        let bit = match tank {
            Channel::Tank1000 => 0,
            Channel::Tank300 => 1,
            _ => return None,
        };
        let p = self.profile(source)?;
        if p.state != State::Online {
            return None;
        }
        Some(p.last.as_ref()?.overflow[bit])
    }

    pub(super) fn trend(&self, c: Channel, i: usize) -> Option<f64> {
        let n = self.indices[c.source().index()][i]?;
        self.profile(c.source())?.points.get(n)?.values[c.index()]
    }
    /// Use actual timestamps between samples, including those sharing a
    /// display second. Never join across missing values or reversed time.
    pub(super) fn connected(&self, c: Channel, from: usize, to: usize) -> bool {
        let indices = &self.indices[c.source().index()];
        let (Some(a), Some(b), Some(p)) = (indices[from], indices[to], self.profile(c.source()))
        else {
            return false;
        };
        if a >= b || p.interval_ms <= 0 {
            return false;
        }
        let limit = p.interval_ms.saturating_mul(5) / 2;
        p.points[a..=b].windows(2).all(|pair| {
            let elapsed = pair[1].at_ms.saturating_sub(pair[0].at_ms);
            (0..=limit).contains(&elapsed) && pair[1].values[c.index()].is_some()
        })
    }

    fn apply(&mut self, at_ms: i64, data: Result<View, String>) {
        self.now_ms = at_ms;
        self.frame = empty(self.now_ms);
        self.log.clear();
        self.indices = [[None; WINDOW]; 2];
        self.error = self
            .start_error
            .clone()
            .or_else(|| self.session.as_ref().and_then(DemoSession::error));
        match data {
            Ok(view) => self.data = Some(view),
            Err(error) => {
                self.data = None;
                self.error.get_or_insert(error);
                return;
            }
        }
        let Some(view) = &self.data else { return };
        for (src, profile) in view.profiles.iter().enumerate() {
            for (i, p) in profile.points.iter().enumerate() {
                let elapsed = (self.now_ms / 1000).saturating_sub(p.at_ms / 1000);
                if (0..WINDOW as i64).contains(&elapsed) {
                    self.indices[src][WINDOW - 1 - elapsed as usize] = Some(i);
                }
            }
            let Some(point) = &profile.last else { continue };
            if profile.state != State::Online {
                continue;
            }
            self.frame.available[src] = true;
            for c in super::CHANNELS {
                if c.source().index() == src
                    && let Some(v) = point.values[c.index()]
                {
                    self.frame.readings[c.index()] = v;
                }
            }
            if src == Source::A.index() {
                for (n, f) in self.frame.filters.iter_mut().enumerate() {
                    if point.washing & (1 << n) != 0 {
                        *f = Filter::Washing;
                    }
                }
            }
        }
        for e in &view.events {
            let kind = match e.kind.as_str() {
                "online" | "overflow_off" | "db_recovered" => Kind::Restored,
                "overflow_on" => Kind::Overflow,
                "timeout" | "io" | "error" => Kind::Loss,
                "start" | "stop" | "open" | "stopped" | "started" | "extended" => Kind::System,
                _ => Kind::Warning,
            };
            self.log.push_back(Entry {
                time: (e.at_ms / 1000).rem_euclid(86400) as u64,
                kind,
                message: format!("{:?}  ·  {}", e.source, e.detail),
                filter: None,
            });
        }
    }

    fn expire(&mut self) {
        self.apply(now_ms(), Err(READ_DELAY.into()));
        self.history.apply(Err(READ_DELAY.into()));
    }
}

impl<F: Feed + Default> Station<F> {
    /// Coalesce timer ticks while a read is in progress. A new source or
    /// emulator session invalidates even a read of the very same path.
    pub fn take_live_read(&mut self) -> Option<LiveRead> {
        let live = self.live.as_mut()?;
        if !live.requested || live.in_flight.is_some() {
            return None;
        }
        let token = Arc::new(Instant::now());
        live.in_flight = Some(Arc::clone(&token));
        live.requested = false;
        Some(LiveRead {
            token,
            path: live.path.clone(),
            history: matches!(self.page, Page::Archive | Page::Reports)
                .then(|| live.history.query()),
        })
    }

    pub fn finish_live_read(&mut self, result: LiveResult) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if !live
            .in_flight
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, &result.request.token))
        {
            return;
        }
        live.in_flight = None;
        if result.request.token.elapsed() >= READ_TIMEOUT {
            live.expire();
            live.requested = true;
            return;
        }
        live.apply(result.at_ms, result.view);
        if matches!(self.page, Page::Archive | Page::Reports)
            && result.request.history == Some(live.history.query())
        {
            live.history.apply(result.history);
        }
        if live.first_read
            && live.input == Input::Database
            && self.page == Page::Scheme
            && self.detail.is_none()
            && live.error().is_none()
            && !live.frame.available.contains(&true)
        {
            self.page = Page::Readings;
        }
        live.first_read = false;
        self.log_page = self.log_page.min(self.log_pages() - 1);
    }

    pub fn with_sources(mut self, emulator: PathBuf, database: PathBuf) -> Self {
        self.paths = Paths { emulator, database };
        self
    }
    pub fn observe(&mut self, path: PathBuf) {
        self.paths.database = path;
        self.select_input(Input::Database);
    }
    pub fn live(&self) -> Option<&Live> {
        self.live.as_deref()
    }
    pub fn live_history(&self) -> Option<&live_history::History> {
        self.live().map(|l| &l.history)
    }
    pub fn input(&self) -> Input {
        self.live().map_or(Input::Simulation, |l| l.input)
    }
    pub fn sources_open(&self) -> bool {
        self.sources_open
    }
    pub fn database_path(&self) -> &Path {
        &self.paths.database
    }
    fn select_input(&mut self, input: Input) {
        self.sources_open = false;
        self.page = Page::Scheme;
        self.detail = None;
        self.parent = None;
        self.log_page = 0;
        self.in_archive = false;
        if let Some(playback) = &mut self.playback {
            playback.paused = true;
            playback.calendar = false;
        }
        if self.input() == input && input != Input::Database {
            return;
        }
        self.live = None; // stop owned sessions before opening the next view
        let path = match input {
            Input::Simulation => return,
            Input::Emulator => self.paths.emulator.clone(),
            Input::Database => self.paths.database.clone(),
        };
        self.live = Some(Box::new(Live::open(input, path)));
    }

    pub(super) fn dispatch_source(&mut self, action: Intent) -> bool {
        use Intent::*;
        match action {
            Sources => {
                self.sources_open = !self.sources_open;
                return true;
            }
            SelectInput(input) => {
                self.select_input(input);
                return true;
            }
            Back if self.sources_open => {
                self.sources_open = false;
                return true;
            }
            _ if self.sources_open && action != Tick => return true,
            _ => {}
        }
        let Some(live) = self.live.as_mut() else {
            return false;
        };
        let open = matches!(self.page, Page::Archive | Page::Reports);
        match action {
            ToggleEmulator if live.input == Input::Emulator => {
                if live.session.take().is_none() {
                    live.start();
                }
                live.in_flight = None;
                live.requested = true;
                live.error = None;
                live.frame = empty(now_ms());
                live.data = None;
                live.log.clear();
            }
            Tick => {
                if live
                    .in_flight
                    .as_ref()
                    .is_some_and(|t| t.elapsed() >= READ_TIMEOUT)
                {
                    live.expire();
                }
                live.requested = true;
            }
            Navigate(Page::Archive | Page::Reports) => {
                live.requested = true;
                return false;
            }
            LiveHistory(cmd) if open => {
                live.history.select(cmd);
                live.requested = true;
            }
            Report(super::ReportAction::Kind(_)) => self.dispatch(Navigate(Page::Reports)),
            SwitchMode => self.select_input(Input::Simulation),
            Back | Navigate(_) | Inspect(_) | LogPage(_) => return false,
            // No simulation, demo playback, or archive controls may change a live view.
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Demo, Intent::*, live_history::Action};
    use Source::*;
    use eshkakon_archive::eles::{Log, Point};

    fn profile(times: &[i64], overflow: [bool; 2]) -> Profile {
        let points: Vec<_> = times
            .iter()
            .enumerate()
            .map(|(i, &at_ms)| Point {
                at_ms,
                values: [Some(i as f64); 21],
                washing: 0,
                overflow,
            })
            .collect();
        Profile {
            state: State::Online,
            interval_ms: 20_000,
            last: points.last().cloned(),
            points,
            counters: None,
            errors: 0,
        }
    }

    fn station(view: View) -> Demo {
        let mut m = Demo::default();
        m.observe("synthetic.sqlite".into());
        let request = m.take_live_read().unwrap();
        m.finish_live_read(LiveResult {
            request,
            at_ms: 300_000,
            view: Ok(view),
            history: Ok(None),
        });
        m
    }

    #[test]
    fn connects_at_twenty_seconds_but_breaks_on_outages_and_invalid_values() {
        let times: Vec<_> = (0..=15).map(|i| i * 20_000).collect();
        let a = profile(&times, [false, false]);
        let mut b = profile(&[0, 40_000, 100_000, 120_000, 140_000], [false, false]);
        let flow = Channel::Flow(B, 1);
        b.points[3].values[flow.index()] = None;
        let m = station(View {
            mode: "passive".into(),
            profiles: [a, b],
            events: vec![],
        });
        let points = m.trend_points(Channel::Tank1000).collect::<Vec<_>>();
        assert_eq!(points.len(), 16);
        assert_eq!(points[0].position, 0.);
        assert!(!points[0].connected);
        assert!(points[1..].iter().all(|p| p.connected));
        assert_eq!(points[15].position, 1.);
        assert_eq!(m.statistics(Channel::Tank1000), Some([0., 7.5, 15.]));
        let sparse = m.trend_points(flow).collect::<Vec<_>>();
        assert_eq!(
            sparse.iter().map(|p| p.connected).collect::<Vec<_>>(),
            [false, true, false, false]
        );
        assert_eq!(sparse[3].position, 140. / 300.);
    }

    #[test]
    fn overflow_indicates_source_and_tank_and_ignores_stale_inputs() {
        let mut view = View {
            mode: "passive".into(),
            profiles: [
                profile(&[300_000], [true, false]),
                profile(&[300_000], [false, true]),
            ],
            events: [
                ("overflow_off", A, "Перелив РЧВ 300 м³ снят"),
                ("overflow_on", B, "Перелив РЧВ 300 м³"),
                ("extended", A, "Расширенный блок"),
                (
                    "db_loss",
                    B,
                    "Потеряно замеров 3, блоков счётчиков 0, событий 0",
                ),
            ]
            .map(|(kind, source, detail)| Log {
                at_ms: 300_000,
                source,
                kind: kind.into(),
                detail: detail.into(),
            })
            .into(),
        };
        let m = station(view.clone());
        let live = m.live().unwrap();
        assert_eq!(live.overflow(A, Channel::Tank1000), Some(true));
        assert_eq!(live.overflow(A, Channel::Tank300), Some(false));
        assert_eq!(live.overflow(B, Channel::Tank300), Some(true));
        assert_eq!(live.overflow(A, Channel::Uglovoy), None);
        assert_eq!(m.log()[0].kind, Kind::Restored);
        assert_eq!(m.log()[1].kind, Kind::Overflow);
        assert!(m.log()[1].message.starts_with('B'));
        assert_eq!(m.log()[2].kind, Kind::System);
        assert_eq!(m.log()[3].kind, Kind::Warning);
        assert!(m.log()[3].message.chars().count() <= 64);
        assert_eq!(m.value(Channel::Tank1000), Some(0.));
        assert!(
            super::super::CHANNELS
                .into_iter()
                .all(|c| m.demo_fill(c).is_none())
        );

        view.profiles[A.index()].state = State::Stale;
        let stale = station(view);
        assert_eq!(stale.live().unwrap().overflow(A, Channel::Tank1000), None);
        assert_eq!(
            stale.live().unwrap().overflow(B, Channel::Tank300),
            Some(true)
        );
    }

    #[test]
    fn demo_scale_uses_full_range_including_empty_and_full() {
        let mut m = Demo::default();
        let tank = Channel::Tank300;
        for (level, expected) in [(0., 0.), (0.54, 0.1), (2.7, 0.5), (5.4, 1.), (6., 1.)] {
            m.history.back_mut().unwrap().readings[tank.index()] = level;
            assert_eq!(m.demo_fill(tank), Some(expected));
        }
    }

    #[test]
    fn slow_reads_coalesce_ticks_and_ignore_late_results_after_reopen() {
        let mut m = Demo::default();
        m.observe("same.sqlite".into());
        assert_eq!(m.live().unwrap().error(), None);
        let old = m.take_live_read().unwrap();
        m.observe("same.sqlite".into());
        let next = m.take_live_read().unwrap();
        m.finish_live_read(old.failed("previous source".into()));
        assert_eq!(m.live().unwrap().error(), None);
        for _ in 0..10 {
            m.dispatch(Tick);
            assert!(m.take_live_read().is_none());
        }
        m.finish_live_read(next.failed("current source".into()));
        assert_eq!(m.live().unwrap().error(), Some("current source"));
        let pending = m.take_live_read().unwrap();
        assert!(m.take_live_read().is_none());
        m.dispatch(SelectInput(Input::Simulation));
        m.finish_live_read(pending.failed("too late".into()));
        assert_eq!(m.input(), Input::Simulation);
    }

    #[test]
    fn pending_report_cannot_overwrite_a_different_profile() {
        let mut m = Demo::default();
        m.observe(eshkakon_test_fixtures::example());
        m.dispatch(Navigate(Page::Reports));
        let a = m.take_live_read().unwrap();
        m.dispatch(LiveHistory(Action::Select(B)));
        m.finish_live_read(a.execute());
        let h = m.live_history().unwrap();
        assert!(h.loading && h.sheet().is_none() && h.day.is_none());
        let b = m.take_live_read().unwrap();
        m.finish_live_read(b.execute());
        assert!(
            m.live_history()
                .unwrap()
                .sheet()
                .unwrap()
                .filename
                .contains("-B-")
        );
        m.dispatch(LiveHistory(Action::Select(A)));
        assert!(m.live_history().unwrap().sheet().is_none());
    }

    #[test]
    fn overdue_read_clears_live_state_without_starting_parallel_queries() {
        let view = View {
            mode: "passive".into(),
            profiles: [
                profile(&[300_000], [true, false]),
                profile(&[300_000], [false, true]),
            ],
            events: vec![],
        };
        let mut m = station(view.clone());
        assert!(m.now().online(A));
        m.dispatch(Tick);
        let mut request = m.take_live_read().unwrap();
        request.token = Arc::new(Instant::now() - READ_TIMEOUT);
        m.live.as_mut().unwrap().in_flight = Some(Arc::clone(&request.token));
        m.dispatch(Tick);
        assert!(!m.now().online(A));
        assert!(m.take_live_read().is_none());
        m.finish_live_read(LiveResult {
            request,
            at_ms: 300_000,
            view: Ok(view),
            history: Ok(None),
        });
        assert!(!m.now().online(A));
        assert_eq!(m.live().unwrap().error(), Some(READ_DELAY));
        assert!(m.take_live_read().is_some());
    }
}
