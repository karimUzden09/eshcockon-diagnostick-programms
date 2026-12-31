//! A recording from a rare site visit must not disappear without a question.
//! It stays marked as unsaved until its ZIP is written or the user gives it up.
use super::{App, Data, Mode, Msg, blocking, view::*};
use iced::{
    Fill, Task,
    widget::{column, container, row},
};
use serial_diagnostics::{Backup, Origin};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Result of the capture worker, or of a copy left by an earlier run.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub data: Arc<Data>,
    pub interrupted: Option<String>,
    pub backup: Option<Arc<Backup>>,
}

#[derive(Debug, Clone, Copy)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

/// Per-user folder for copies of running recordings.
pub fn folder() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let base = if cfg!(windows) {
        PathBuf::from(var("LOCALAPPDATA")?)
    } else if cfg!(target_os = "macos") {
        PathBuf::from(var("HOME")?).join("Library/Application Support")
    } else {
        var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(var("HOME")?).join(".local/share")))?
    };
    Some(base.join("Serial Monitor"))
}

/// The newest abandoned recording. Files of a running monitor are locked.
pub fn recover(folder: &Path) -> Option<Recorded> {
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "part"))
        .collect();
    paths.sort();
    paths.into_iter().rev().find_map(|path| {
        let (backup, session) = Backup::recover(&path).ok()?;
        if session.chunks.is_empty() {
            let _ = backup.discard();
            return None;
        }
        let name = session.settings.port.clone().unwrap_or_default();
        Some(Recorded {
            data: Data::recorded(name, session),
            interrupted: None,
            backup: Some(Arc::new(backup)),
        })
    })
}

/// A new name each time, because an existing archive is never replaced.
pub fn file_name(data: &Data) -> String {
    let s = &data.session.settings;
    let time = s
        .started_unix_ms
        .filter(|_| s.origin == Origin::Serial)
        .and_then(|ms| chrono::DateTime::from_timestamp_millis(i64::try_from(ms).ok()?))
        .map_or_else(chrono::Local::now, |t| t.with_timezone(&chrono::Local));
    let port = s.port.as_deref().unwrap_or_default();
    let port: String = port
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(32)
        .collect();
    let kind = if port.is_empty() { "session" } else { &port };
    format!("serial-{kind}-{}.zip", time.format("%Y-%m-%d-%H%M%S"))
}

impl App {
    pub(super) fn keep(&mut self, recorded: Recorded) {
        self.show_recording(recorded.data);
        self.unsaved = Some(recorded.backup);
    }

    /// Give up the copy on the disk, after an export or on request.
    pub(super) fn release(&mut self) {
        if let Some(Some(backup)) = self.unsaved.take() {
            // If this fails, the next start offers the same recording again.
            let _ = backup.discard();
        }
    }

    pub(super) fn answer(&mut self, answer: Answer) -> Task<Msg> {
        match answer {
            Answer::Save => {
                if let Some(data) = self.data.clone() {
                    return self.export(data);
                }
            }
            Answer::Discard => {
                self.release();
                if let Some(next) = self.ask.take() {
                    return self.update(*next);
                }
            }
            Answer::Cancel => self.ask = None,
        }
        Task::none()
    }

    /// The window closes only after the port is released and the user has
    /// decided what to do with the recording.
    pub(super) fn close(&mut self) -> Task<Msg> {
        if self.capturing() {
            match self.closing {
                // A driver may hang in a read. Then only the end of the process
                // frees the port. The next start offers the copy on the disk.
                Some(since) if since.elapsed() > Duration::from_secs(3) => std::process::exit(0),
                Some(_) => {}
                None => {
                    self.closing = Some(Instant::now());
                    return self.update(Msg::Input(super::input::Action::Stop));
                }
            }
        } else if self.saving.is_some() {
            self.closing = Some(Instant::now());
        } else if self.unsaved.is_some() {
            self.ask = Some(Box::new(Msg::Close));
        } else {
            return iced::exit();
        }
        Task::none()
    }

    pub(super) fn export(&mut self, data: Arc<Data>) -> Task<Msg> {
        self.busy = Some("Сохранение архива…");
        self.saving = Some(Arc::clone(&data));
        Task::perform(
            async move {
                let Some(file) = rfd::AsyncFileDialog::new()
                    .set_title("Сохранить новый архив сеанса")
                    .set_file_name(file_name(&data))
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
                    serial_diagnostics::save(&path, &data.session, &data.analysis.summary())?;
                    Ok(Some(path))
                })
                .await
            },
            Msg::Saved,
        )
    }

    pub(super) fn saved(&mut self, result: Result<Option<PathBuf>, String>) -> Task<Msg> {
        self.busy = None;
        let saved = self.saving.take();
        let closing = self.closing.take().is_some();
        match result {
            Ok(Some(path)) => {
                self.notice = Some(Ok(format!("Архив сохранён   {}", path.display())));
                // The demo can be exported as well while a recording waits.
                if let (Some(saved), Some(data)) = (saved, &self.data)
                    && Arc::ptr_eq(&saved, data)
                {
                    self.release();
                    if let Some(next) = self.ask.take() {
                        return self.update(*next);
                    }
                }
            }
            Ok(None) => self.notice = None,
            Err(e) => {
                self.notice = Some(Err(e));
                self.ask = None;
                return Task::none();
            }
        }
        if closing { self.close() } else { Task::none() }
    }

    pub(super) fn question(&self) -> Item<'_> {
        let next = match self.ask.as_deref() {
            Some(Msg::Close) => "перед выходом",
            Some(Msg::Input(_)) => "перед новой записью",
            _ => "перед открытием другого файла",
        };
        let name = self.data.as_ref().map_or("", |d| &d.name);
        let ready = self.busy.is_none();
        let choice = |label: &str, answer, bg, ink| {
            btn(label, ready.then_some(Msg::Answer(answer)), bg, ink)
        };
        container(
            container(
                column![
                    bold(format!("Сохранить запись {next}?"), 21, INK),
                    txt(
                        format!(
                            "Запись с {} ещё не сохранена в ZIP. Без сохранения она будет удалена.",
                            short(name, 40)
                        ),
                        15,
                        INK
                    ),
                    row![
                        choice("Сохранить ZIP", Answer::Save, RX, DARK),
                        choice("Не сохранять", Answer::Discard, RAISED, BAD),
                        choice("Отмена", Answer::Cancel, RAISED, INK),
                    ]
                    .spacing(9)
                ]
                .spacing(18),
            )
            .max_width(560)
            .padding(28)
            .style(panel),
        )
        .center(Fill)
        .into()
    }

    pub(super) fn unsaved_here(&self) -> bool {
        self.mode == Mode::Analyze && self.unsaved.is_some()
    }
}
