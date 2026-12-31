//! Input is always opt-in. Opening a recording or a demo never enumerates ports.
use super::{App, Data, Mode, Msg, blocking, keep::Recorded, live::Feed};
use com_port_reader::Outputs;
use iced::Task;
use serial_diagnostics::{Chunk, Origin, Settings};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub enum Action {
    List,
    Listed(Arc<AtomicBool>, Result<Vec<String>, String>),
    Select(String),
    Seconds(u64),
    Confirm(bool),
    Dtr(bool),
    Rts(bool),
    Start,
    Tick,
    Stop,
}

pub const DURATIONS: [u64; 5] = [10, 30, 60, 180, 300];

#[derive(Default)]
pub struct Form {
    pub ports: Vec<String>,
    pub port: Option<String>,
    pub seconds: u64,
    pub confirmed: bool,
    /// Off by default. RTS may enable the transmitter of an RS-485 adapter.
    pub outputs: Outputs,
    pub started: Option<Instant>,
    pub status: Option<String>,
    pub loading: bool,
    pub preview: Option<Feed>,
    pub incoming: Option<mpsc::Receiver<Chunk>>,
    pub(super) stop: Arc<AtomicBool>,
}

impl Drop for Form {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Form {
    pub fn ready(&self) -> bool {
        self.started.is_none()
            && self.confirmed
            && DURATIONS.contains(&self.seconds)
            && self.port.as_ref().is_some_and(|p| self.ports.contains(p))
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn failed(app: &mut App, e: String) -> Task<Msg> {
        if let Some(f) = &mut app.input {
            f.preview = None;
            f.incoming = None;
            f.started = None;
            f.status = Some(e);
            f.confirmed = false;
            f.stop = Arc::default();
        }
        app.reset_view();
        Task::none()
    }

    fn drain(app: &mut App) -> Task<Msg> {
        let Some(form) = app.input.as_mut() else {
            return Task::none();
        };
        let (Some(feed), Some(incoming)) = (&mut form.preview, &form.incoming) else {
            return Task::none();
        };
        let start = feed.data.analysis.frames.len();
        // Keep the UI responsive after a burst. The worker enforces the session's
        // byte and read caps independently of the preview and never waits on it.
        for chunk in incoming.try_iter().take(1024) {
            if let Err(e) = feed.push(chunk) {
                form.incoming = None;
                app.notice = Some(Err(e));
                break;
            }
        }
        if feed.data.analysis.frames.len() != start {
            app.extend_matches(start);
            if app.follow {
                return iced::widget::operation::snap_to(
                    "inspector",
                    iced::widget::scrollable::RelativeOffset::START,
                );
            }
        }
        Task::none()
    }

    pub fn handle(app: &mut App, action: Action) -> Task<Msg> {
        if app.busy.is_some() || app.mode != Mode::Capture {
            return Task::none();
        }
        if matches!(action, Action::List)
            && app
                .input
                .as_ref()
                .is_none_or(|f| f.started.is_none() && !f.loading)
        {
            app.input = Some(Form {
                seconds: 60,
                status: Some("Поиск доступных портов…".into()),
                loading: true,
                ports: vec![],
                port: None,
                confirmed: false,
                outputs: Outputs::default(),
                started: None,
                preview: None,
                incoming: None,
                stop: Arc::default(),
            });
            let token = app.input.as_ref().unwrap().stop.clone();
            return Task::perform(
                blocking(|| {
                    com_port_reader::list_ports().map(|list| {
                        list.into_iter()
                            .filter_map(|p| p.into_os_string().into_string().ok())
                            .collect()
                    })
                }),
                move |r| Msg::Input(Action::Listed(token.clone(), r)),
            );
        }
        let Some(form) = &mut app.input else {
            return Task::none();
        };
        if form.started.is_some() {
            if matches!(action, Action::Stop) {
                form.stop.store(true, Ordering::Relaxed);
            } else if matches!(action, Action::Tick) {
                return Self::drain(app);
            }
            return Task::none();
        }
        match action {
            Action::Listed(token, _) if !Arc::ptr_eq(&token, &form.stop) => {}
            Action::Listed(_, result) => {
                form.status = None;
                form.loading = false;
                form.port = None;
                form.confirmed = false;
                match result {
                    Ok(ports) => form.ports = ports,
                    Err(error) => form.status = Some(error),
                }
            }
            Action::Select(port) => {
                form.port = Some(port);
                form.confirmed = false;
            }
            Action::Seconds(seconds) => form.seconds = seconds,
            Action::Confirm(confirm) => form.confirmed = confirm,
            Action::Dtr(on) => form.outputs.dtr = on,
            Action::Rts(on) => form.outputs.rts = on,
            Action::Start if form.ready() => {
                let Some(port) = form.port.clone() else {
                    return Task::none();
                };
                let seconds = form.seconds;
                let outputs = form.outputs;
                let folder = app.backups.clone();
                let cancel = Arc::clone(&form.stop);
                let (tx, rx) = mpsc::channel();
                let mut settings = Settings::new(Origin::Serial);
                settings.port = Some(port.clone());
                settings.baud = Some(28800);
                settings.format = Some("8N2".into());
                form.incoming = Some(rx);
                form.preview = Some(Feed::new(port.clone(), settings));
                form.started = Some(Instant::now());
                app.reset_view();
                return Task::perform(
                    blocking(move || {
                        let backup = folder.map(|folder| {
                            // An error here appears in the notes of the session.
                            let _ = std::fs::create_dir_all(&folder);
                            let now = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default();
                            folder.join(format!("recording-{:013}.part", now.as_millis()))
                        });
                        let capture = com_port_reader::record(
                            std::path::Path::new(&port),
                            seconds,
                            outputs,
                            backup.as_deref(),
                            &cancel,
                            |c| {
                                let _ = tx.send(c.clone());
                            },
                        )?;
                        Ok(Recorded {
                            data: Data::recorded(port, capture.session),
                            interrupted: capture.interrupted,
                            backup: capture.backup.map(Arc::new),
                        })
                    }),
                    Msg::Captured,
                );
            }
            _ => {}
        }
        Task::none()
    }
}
