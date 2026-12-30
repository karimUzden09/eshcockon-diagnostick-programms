//! Input is always opt-in. Opening a recording or a demo never enumerates ports.
use super::{App, Data, Msg, blocking};
use iced::Task;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

#[derive(Debug, Clone)]
pub enum Action {
    List,
    Available(Result<Vec<String>, String>),
    Select(String),
    Seconds(u64),
    Confirm(bool),
    Start,
    Tick,
    Stop,
    Back,
}

pub const DURATIONS: [u64; 5] = [10, 30, 60, 180, 300];

#[derive(Default)]
pub struct Form {
    pub ports: Vec<String>,
    pub port: Option<String>,
    pub seconds: u64,
    pub confirmed: bool,
    pub started: Option<Instant>,
    pub status: Option<String>,
    pub loading: bool,
    stop: Arc<AtomicBool>,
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

    pub fn handle(app: &mut App, action: Action) -> Task<Msg> {
        if app.busy.is_some() {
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
                ports: Vec::new(),
                port: None,
                confirmed: false,
                started: None,
                stop: Arc::default(),
            });
            return Task::perform(
                blocking(|| {
                    com_port_reader::list_ports().map(|list| {
                        list.into_iter()
                            .filter_map(|p| p.into_os_string().into_string().ok())
                            .collect()
                    })
                }),
                |r| Msg::Input(Action::Available(r)),
            );
        }
        let Some(form) = &mut app.input else {
            return Task::none();
        };
        if form.started.is_some() {
            if matches!(action, Action::Stop) {
                form.stop.store(true, Ordering::Relaxed);
            }
            return Task::none();
        }
        match action {
            Action::Available(result) => {
                form.status = None;
                form.loading = false;
                form.port = None;
                form.confirmed = false;
                match result {
                    Ok(ports) => form.ports = ports,
                    Err(error) => form.status = Some(error),
                }
            }
            Action::Back => app.input = None,
            Action::Select(port) => {
                form.port = Some(port);
                form.confirmed = false;
            }
            Action::Seconds(seconds) => form.seconds = seconds,
            Action::Confirm(confirm) => form.confirmed = confirm,
            Action::Start if form.ready() => {
                let Some(port) = form.port.clone() else {
                    return Task::none();
                };
                let seconds = form.seconds;
                let cancel = Arc::clone(&form.stop);
                form.started = Some(Instant::now());
                return Task::perform(
                    blocking(move || {
                        let session =
                            com_port_reader::record(std::path::Path::new(&port), seconds, &cancel)?;
                        let analysis = serial_diagnostics::analyze(&session)?;
                        Ok(Some(Arc::new(Data {
                            name: port,
                            session,
                            analysis,
                        })))
                    }),
                    Msg::Loaded,
                );
            }
            _ => {}
        }
        Task::none()
    }
}
