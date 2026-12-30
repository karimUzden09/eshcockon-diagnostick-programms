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
    time::{SystemTime, UNIX_EPOCH},
};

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
        let mut live = Self {
            input,
            path,
            session: None,
            start_error: None,
            error: None,
            now_ms: 0,
            data: None,
            frame: empty(0),
            log: VecDeque::new(),
            history: Default::default(),
            indices: [[None; WINDOW]; 2],
        };
        if input == Input::Emulator {
            live.start();
        }
        live.refresh();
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
    pub(super) fn trend(&self, c: Channel, i: usize) -> Option<f64> {
        let n = self.indices[c.source().index()][i]?;
        self.profile(c.source())?.points.get(n)?.values[c.index()]
    }
    fn refresh(&mut self) {
        self.now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        self.frame = empty(self.now_ms);
        self.log.clear();
        self.indices = [[None; WINDOW]; 2];
        self.error = self
            .start_error
            .clone()
            .or_else(|| self.session.as_ref().and_then(DemoSession::error));
        match eles::read(&self.path, self.now_ms) {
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
                "online" => Kind::Restored,
                "timeout" | "io" | "error" => Kind::Loss,
                "start" | "stop" | "open" | "stopped" | "started" => Kind::System,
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
}

impl<F: Feed + Default> Station<F> {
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
        if input == Input::Database
            && self
                .live()
                .is_some_and(|l| l.error().is_none() && !l.frame.available.contains(&true))
        {
            self.page = Page::Readings;
        }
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
                live.refresh();
                if open {
                    live.history.update(&live.path, None);
                }
            }
            Tick => {
                live.refresh();
                if open {
                    live.history.update(&live.path, None);
                }
                self.log_page = self.log_page.min(self.log_pages() - 1);
            }
            Navigate(Page::Archive | Page::Reports) => {
                live.history.update(&live.path, None);
                return false;
            }
            LiveHistory(cmd) if open => live.history.update(&live.path, Some(cmd)),
            Report(super::ReportAction::Kind(_)) => self.dispatch(Navigate(Page::Reports)),
            SwitchMode => self.select_input(Input::Simulation),
            Back | Navigate(_) | Inspect(_) | LogPage(_) => return false,
            // No simulation, demo playback, or archive controls may change a live view.
            _ => {}
        }
        true
    }
}
