//! The demo and passive port preview use the exact same incremental decoder.
use super::{App, Data, Mode};
use serial_diagnostics::{Analysis, Chunk, LiveDemo, Origin, Session, Settings, StreamAnalyzer};
use std::sync::Arc;

pub struct Feed {
    pub data: Arc<Data>,
    pub decoder: StreamAnalyzer,
}

impl Feed {
    pub fn new(name: String, settings: Settings) -> Self {
        Self {
            decoder: StreamAnalyzer::new(settings.origin),
            data: Arc::new(Data {
                name,
                session: Session {
                    settings,
                    ..Session::default()
                },
                analysis: Analysis::default(),
            }),
        }
    }

    pub fn push(&mut self, chunk: Chunk) -> Result<(), String> {
        let data = Arc::make_mut(&mut self.data);
        self.decoder.push(&mut data.analysis, &chunk)?;
        // The recording worker keeps the authoritative session for export.
        if data.session.settings.origin == Origin::Emulator {
            data.session.chunks.push(chunk);
        }
        Ok(())
    }
}

pub struct Demo {
    pub profile: char,
    pub playing: bool,
    pub link: LiveDemo,
    pub feed: Feed,
}

impl Default for Demo {
    fn default() -> Self {
        Self::new('A')
    }
}

impl Demo {
    fn new(profile: char) -> Self {
        let (link, settings) = LiveDemo::new(profile);
        Self {
            profile,
            playing: true,
            link,
            feed: Feed::new(format!("ЭЛЕС-320 · Профиль {profile}"), settings),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Tick,
    Restart(char),
    Toggle,
    Next,
    Fault,
}

impl App {
    pub fn play(&mut self, action: Action) {
        if self.mode != Mode::Demo || self.busy.is_some() {
            return;
        }
        match action {
            Action::Tick if !self.demo.playing => return,
            Action::Restart(p) => {
                self.demo = Demo::new(p);
                self.reset_view();
            }
            Action::Toggle => {
                self.demo.playing = !self.demo.playing;
                if self.demo.playing {
                    self.follow_latest();
                }
                return;
            }
            Action::Next => {
                self.demo.playing = false;
                self.follow = true;
            }
            Action::Fault => {
                self.demo.link.fault_armed = !self.demo.link.fault_armed;
                return;
            }
            Action::Tick => {}
        }
        let start = self.demo.feed.data.analysis.frames.len();
        if start >= 30_000 {
            self.demo.playing = false;
            self.notice = Some(Ok(
                "Демо завершено после 10 000 циклов. Сохраните ZIP или начните заново.".into(),
            ));
            return;
        }
        let chunk = self.demo.link.advance();
        if let Err(e) = self.demo.feed.push(chunk) {
            self.demo.playing = false;
            self.notice = Some(Err(e));
            return;
        }
        self.extend_matches(start);
    }
}
