#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod chart;
mod counters;
mod input;
mod live;
mod view;

use iced::{Event, Size, Subscription, Task, Theme, event, keyboard, widget, window};
use serial_diagnostics::{Analysis, Direction, Origin, Record, Session, Status};
use std::path::PathBuf;
use std::sync::Arc;

const START: Size = Size::new(1176., 762.);
const MIN: Size = Size::new(800., 520.);

fn main() -> iced::Result {
    iced::application(
        || App::start(std::env::args_os().nth(1).map(PathBuf::from)),
        App::update,
        App::view,
    )
    .title("Serial Monitor  ·  Эшкакон")
    .theme(Theme::Dark)
    .style(|_, _| iced::theme::Style {
        background_color: view::BG,
        text_color: view::INK,
    })
    .window(window::Settings {
        size: START,
        min_size: Some(MIN),
        position: window::Position::Centered,
        ..Default::default()
    })
    .subscription(App::events)
    .run()
}

#[derive(Debug, Clone)]
struct Data {
    name: String,
    session: Session,
    analysis: Analysis,
}

impl Data {
    fn read(path: PathBuf) -> Result<Arc<Self>, String> {
        let session = serial_diagnostics::load(&path)?;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Self::from_session(name, session)
    }

    fn from_session(name: String, session: Session) -> Result<Arc<Self>, String> {
        let analysis = serial_diagnostics::analyze(&session)?;
        Ok(Arc::new(Self {
            name,
            session,
            analysis,
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    Demo,
    Capture,
    #[default]
    Analyze,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    All,
    Tx,
    Rx,
    Issues,
}

impl Filter {
    fn matches(self, r: &Record) -> bool {
        match self {
            Self::All => true,
            Self::Tx => r.direction == Direction::Tx,
            Self::Rx => r.direction == Direction::Rx,
            Self::Issues => r.status != Status::Valid || r.mismatch,
        }
    }
}

#[derive(Debug, Clone)]
enum Msg {
    Mode(Mode),
    Demo(live::Action),
    Follow,
    Input(input::Action),
    Resize(Size),
    Browse,
    Load(PathBuf),
    Loaded(Result<Option<Arc<Data>>, String>),
    Captured(Result<(Arc<Data>, Option<String>), String>),
    Export,
    Saved(Result<Option<PathBuf>, String>),
    Filter(Filter),
    Search(String),
    Select(usize),
    Field(usize),
    Move(isize),
    Clear,
    Copy,
    Info,
    Counters(counters::Action),
    Dismiss,
}

struct App {
    mode: Mode,
    demo: live::Demo,
    follow: bool,
    input: Option<input::Form>,
    data: Option<Arc<Data>>,
    size: Size,
    filter: Filter,
    search: String,
    matches: Vec<usize>,
    selected: usize,
    field: usize,
    sheet: Option<counters::Sheet>,
    info: bool,
    busy: Option<&'static str>,
    notice: Option<Result<String, String>>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            mode: Mode::Analyze,
            demo: live::Demo::default(),
            follow: false,
            input: None,
            data: None,
            size: START,
            filter: Filter::All,
            search: String::new(),
            matches: vec![],
            selected: 0,
            field: 0,
            sheet: None,
            info: false,
            busy: None,
            notice: None,
        }
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| "Ошибка фоновой задачи".to_owned())?
}

impl App {
    fn start(path: Option<PathBuf>) -> (Self, Task<Msg>) {
        let mut app = Self::default();
        let task = app.update(path.map(Msg::Load).unwrap_or(Msg::Mode(Mode::Demo)));
        (app, task)
    }

    fn events(&self) -> Subscription<Msg> {
        let events = event::listen_with(|event, status, _| match event {
            Event::Window(window::Event::Resized(size) | window::Event::Opened { size, .. }) => {
                Some(Msg::Resize(size))
            }
            Event::Window(window::Event::FileDropped(path)) => Some(Msg::Load(path)),
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                use keyboard::{Key, key::Named};
                match key.as_ref() {
                    Key::Character("o") if modifiers.command() => Some(Msg::Browse),
                    Key::Character("s") if modifiers.command() => Some(Msg::Export),
                    Key::Named(Named::Escape) => Some(Msg::Clear),
                    Key::Named(Named::ArrowUp) if status == event::Status::Ignored => {
                        Some(Msg::Move(-1))
                    }
                    Key::Named(Named::ArrowDown) if status == event::Status::Ignored => {
                        Some(Msg::Move(1))
                    }
                    _ => None,
                }
            }
            _ => None,
        });
        use std::time::Duration;
        if self.capturing() {
            Subscription::batch([
                events,
                iced::time::every(Duration::from_millis(150))
                    .map(|_| Msg::Input(input::Action::Tick)),
            ])
        } else if self.mode == Mode::Demo && self.demo.playing && self.busy.is_none() {
            Subscription::batch([
                events,
                iced::time::every(Duration::from_millis(1650))
                    .map(|_| Msg::Demo(live::Action::Tick)),
            ])
        } else {
            events
        }
    }

    fn capturing(&self) -> bool {
        self.input.as_ref().is_some_and(|f| f.started.is_some())
    }

    fn current(&self) -> Option<&Arc<Data>> {
        match self.mode {
            Mode::Analyze => self.data.as_ref(),
            Mode::Demo => Some(&self.demo.feed.data),
            Mode::Capture => Some(&self.input.as_ref()?.preview.as_ref()?.data),
        }
    }

    fn record(&self) -> Option<&Record> {
        self.current()?
            .analysis
            .frames
            .get(*self.matches.get(self.selected)?)
    }

    fn reset_view(&mut self) {
        self.follow = self.mode != Mode::Analyze;
        self.search.clear();
        self.filter = Filter::All;
        self.notice = None;
        self.refresh();
    }

    fn refresh(&mut self) {
        self.matches.clear();
        self.selected = 0;
        self.field = 0;
        self.info = false;
        self.extend_matches(0);
    }

    fn pin(&mut self) {
        self.follow = false;
        if self.mode == Mode::Demo {
            self.demo.playing = false;
        }
    }

    fn follow_latest(&mut self) {
        self.info = false;
        self.follow = true;
        self.field = 0;
        self.selected = self.matches.len().saturating_sub(1);
    }

    fn extend_matches(&mut self, start: usize) {
        let Some(data) = self.current().cloned() else {
            return;
        };
        let query = self.search.trim().to_lowercase();
        let needle = hex_query(&query);
        for (i, r) in data.analysis.frames.iter().enumerate().skip(start) {
            if self.filter.matches(r)
                && (query.is_empty()
                    || r.label.to_lowercase().contains(&query)
                    || r.detail.to_lowercase().contains(&query)
                    || needle
                        .as_ref()
                        .is_some_and(|n| r.bytes.windows(n.len()).any(|w| w == n)))
            {
                self.matches.push(i);
            }
        }
        if self.follow {
            self.follow_latest();
        }
    }

    fn show_recording(&mut self, data: Arc<Data>) {
        self.mode = Mode::Analyze;
        self.input = None;
        self.sheet = counters::Sheet::initial(&data);
        self.data = Some(data);
        self.reset_view();
        self.info = self.matches.is_empty() && self.sheet.is_none();
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Resize(size) => {
                self.size = size;
                return Task::none();
            }
            Msg::Input(action) => return input::Form::handle(self, action),
            Msg::Clear if self.mode == Mode::Capture && !self.capturing() => {
                return self.update(Msg::Mode(Mode::Analyze));
            }
            Msg::Captured(result) => match result {
                Ok((data, interrupted)) => {
                    self.show_recording(data);
                    if let Some(reason) = interrupted {
                        self.notice = Some(Err(format!(
                            "Запись прервана. Сохраните принятые данные в ZIP. {reason}"
                        )));
                    } else {
                        return self.update(Msg::Export);
                    }
                }
                Err(e) => return input::Form::failed(self, e),
            },
            Msg::Loaded(result) => {
                self.busy = None;
                match result {
                    Ok(Some(data)) => self.show_recording(data),
                    Ok(None) => return Task::none(),
                    Err(e) => self.notice = Some(Err(e)),
                }
            }
            Msg::Saved(result) => {
                self.busy = None;
                self.notice = match result {
                    Ok(Some(p)) => Some(Ok(format!("Архив сохранён   {}", p.display()))),
                    Ok(None) => None,
                    Err(e) => Some(Err(e)),
                };
            }
            _ if self.busy.is_some() => return Task::none(),
            Msg::Mode(_) | Msg::Browse | Msg::Load(_) | Msg::Export if self.capturing() => {
                return Task::none();
            }
            Msg::Browse | Msg::Load(_) if self.mode == Mode::Capture => {
                // Leaving setup cancels any in-flight list request. File errors
                // and cancelled dialogs then remain visible in Analysis.
                let _ = self.update(Msg::Mode(Mode::Analyze));
                return self.update(msg);
            }
            Msg::Mode(mode) => {
                if self.mode == mode {
                    return Task::none();
                }
                self.input = None;
                self.mode = mode;
                self.reset_view();
                match mode {
                    Mode::Capture => return input::Form::handle(self, input::Action::List),
                    Mode::Demo if self.matches.is_empty() => self.play(live::Action::Tick),
                    Mode::Analyze
                        if self.data.is_some()
                            && self.matches.is_empty()
                            && self.sheet.is_none() =>
                    {
                        self.info = true
                    }
                    _ => {}
                }
            }
            Msg::Demo(action) => {
                self.play(action);
                if matches!(action, live::Action::Toggle | live::Action::Fault)
                    && !self.demo.playing
                {
                    return Task::none();
                }
            }
            Msg::Follow => self.follow_latest(),
            Msg::Browse => {
                self.busy = Some("Открытие файла…");
                return Task::perform(
                    async {
                        let Some(file) = rfd::AsyncFileDialog::new()
                            .set_title("Открыть запись или архив")
                            .add_filter("Записи и журналы", &["zip", "bin", "raw", "hex", "txt"])
                            .pick_file()
                            .await
                        else {
                            return Ok(None);
                        };
                        let src = file.path().to_owned();
                        blocking(move || Data::read(src)).await.map(Some)
                    },
                    Msg::Loaded,
                );
            }
            Msg::Load(src) => {
                self.busy = Some("Анализ записи…");
                return Task::perform(
                    async move { blocking(move || Data::read(src)).await.map(Some) },
                    Msg::Loaded,
                );
            }
            Msg::Export => {
                let Some(data) = self.current().cloned() else {
                    return Task::none();
                };
                self.busy = Some("Сохранение архива…");
                return Task::perform(
                    async move {
                        let Some(file) = rfd::AsyncFileDialog::new()
                            .set_title("Сохранить новый архив сеанса")
                            .set_file_name("serial-session.zip")
                            .add_filter("Архив сеанса", &["zip"])
                            .save_file()
                            .await
                        else {
                            return Ok(None);
                        };
                        let mut path = file.path().to_owned();
                        if !path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
                        {
                            path.as_mut_os_string().push(".zip");
                        }
                        blocking(move || {
                            serial_diagnostics::save(
                                &path,
                                &data.session,
                                &data.analysis.summary(),
                            )?;
                            Ok(Some(path))
                        })
                        .await
                    },
                    Msg::Saved,
                );
            }
            Msg::Filter(f) => {
                self.filter = f;
                self.refresh();
            }
            Msg::Search(s) => {
                self.search = s.chars().take(128).collect();
                self.refresh();
            }
            Msg::Clear => {
                self.filter = Filter::All;
                self.search.clear();
                self.notice = None;
                self.refresh();
            }
            Msg::Field(i) => {
                self.pin();
                self.field = i;
            }
            Msg::Select(i) => {
                if i < self.matches.len() {
                    self.pin();
                    self.selected = i;
                    self.field = 0;
                    self.info = false;
                }
            }
            Msg::Counters(action) => self.show_counters(action),
            Msg::Move(delta) if self.mode == Mode::Analyze && self.move_counters(delta) => {}
            Msg::Move(delta) => {
                self.pin();
                self.field = 0;
                self.selected = self
                    .selected
                    .saturating_add_signed(delta)
                    .min(self.matches.len().saturating_sub(1));
                self.info = false;
            }
            Msg::Info => {
                self.pin();
                self.info = !self.info;
            }
            Msg::Copy => {
                if let Some(record) = self.record() {
                    let bytes = hex(&record.bytes);
                    self.notice =
                        Some(Ok(format!("HEX скопирован   ·   {} Б", record.bytes.len())));
                    return iced::clipboard::write(bytes);
                }
            }
            Msg::Dismiss => self.notice = None,
        }
        widget::operation::snap_to("inspector", widget::scrollable::RelativeOffset::START)
    }
}

fn hex_query(q: &str) -> Option<Vec<u8>> {
    let digits: Vec<_> = q.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if digits.is_empty() || digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn elapsed(us: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        us / 3_600_000_000,
        us / 60_000_000 % 60,
        us / 1_000_000 % 60,
        us / 1000 % 1000
    )
}

#[cfg(test)]
mod tests;
