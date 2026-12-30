//! Iced adapter. Only this crate knows about pixels, hit testing and input devices.
mod archive;
mod chrome;
mod delivery;
mod live_history;
mod paint;
mod panels;
mod reports;
mod scheme;
mod sources;
use eshkakon_model::{Demo, Detail, HistoryAction, Intent, LiveResult, MINUTES, Page};
use iced::{
    Element, Fill, Point, Rectangle, Renderer, Size, Subscription, Task, Theme, keyboard, mouse,
    theme, widget::canvas, window,
};
use paint::{BG, Board, INK, Layout, Targets};
use std::cell::RefCell;
use std::time::Duration;

#[derive(Debug)]
enum Message {
    Control(Intent),
    Database(std::path::PathBuf),
    Loaded(Box<LiveResult>),
}

pub fn run(init: impl Fn() -> Demo + 'static) -> iced::Result {
    iced::application(
        move || {
            let mut screen = Screen::new(init());
            let task = screen.read_task();
            (screen, task)
        },
        Screen::handle,
        Screen::window_view,
    )
    .title("Эшкакон  ·  Очистные сооружения")
    .theme(Theme::Dark)
    .style(|_, _| theme::Style {
        background_color: BG,
        text_color: INK,
    })
    .window(window::Settings {
        size: Size::new(1210., 732.),
        // Fit the taskbar work area even on a legacy 800 × 600 station.
        #[cfg(target_os = "windows")]
        maximized: true,
        min_size: Some(Size::new(700., 480.)),
        ..Default::default()
    })
    .centered()
    .subscription(|s| {
        Subscription::batch([
            s.timer().map(Message::Control),
            iced::event::listen_with(|event, _, _| match event {
                iced::Event::Window(window::Event::FileDropped(path)) => {
                    Some(Message::Database(path))
                }
                _ => None,
            }),
        ])
    })
    .run()
}

struct Screen {
    state: Demo,
    targets: RefCell<Targets>,
    receipt: Option<Result<String, String>>,
}

impl Screen {
    fn window_view(&self) -> Element<'_, Message> {
        self.view().map(Message::Control)
    }
    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Control(intent) => self.update(intent),
            Message::Loaded(result) => self.state.finish_live_read(*result),
            Message::Database(path) => {
                self.receipt = None;
                self.state.observe(path);
            }
        }
        self.read_task()
    }

    fn read_task(&mut self) -> Task<Message> {
        let Some(request) = self.state.take_live_read() else {
            return Task::none();
        };
        Task::perform(
            async move {
                let fallback = request.clone();
                let result = tokio::task::spawn_blocking(move || request.execute())
                    .await
                    .unwrap_or_else(|e| {
                        fallback.failed(format!("Ошибка фонового чтения ЭЛЕС. {e}"))
                    });
                Box::new(result)
            },
            Message::Loaded,
        )
    }

    fn new(state: Demo) -> Self {
        Self {
            state,
            targets: RefCell::default(),
            receipt: None,
        }
    }
    fn timer(&self) -> Subscription<Intent> {
        if self.state.paused() {
            Subscription::none()
        } else {
            iced::time::every(Duration::from_secs(1)).map(|_| Intent::Tick)
        }
    }
    fn update(&mut self, msg: Intent) {
        use eshkakon_model::ReportAction::{Export, Folder, Print};
        let overlay = self.state.sources_open();
        self.state.dispatch(msg);
        if let Intent::Report(cmd @ (Export(_) | Print | Folder)) = msg
            && self.state.page() == Page::Reports
            && !overlay
        {
            self.receipt = if let Some(history) = self.state.live_history() {
                history
                    .sheet()
                    .map(|sheet| delivery::deliver_doc(&sheet.doc, &sheet.filename, cmd))
            } else {
                self.state
                    .replay()
                    .and_then(|r| r.reports.as_ref())
                    .map(|view| delivery::deliver(&view.sheet, cmd))
            };
        } else if msg != Intent::Tick {
            self.receipt = None;
        }
    }
    fn view(&self) -> Element<'_, Intent> {
        canvas(self).width(Fill).height(Fill).into()
    }
    fn hit(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<(Rectangle, Intent)> {
        self.targets
            .borrow()
            .hit(Layout::new(bounds.size()).local(cursor.position_in(bounds))?)
    }
}

fn shortcut(key: &keyboard::Key) -> Option<Intent> {
    use eshkakon_model::{ReportAction, ReportKind};
    use keyboard::{Key, key::Named};
    Some(match key.as_ref() {
        Key::Named(Named::Escape) => Intent::Back,
        Key::Named(Named::F2) => Intent::Sources,
        Key::Named(Named::Space) => Intent::TogglePause,
        Key::Named(Named::ArrowRight) => Intent::Step,
        Key::Named(Named::ArrowLeft) => Intent::History(HistoryAction::Shift(-1)),
        Key::Named(Named::PageUp) => Intent::History(HistoryAction::Shift(-1440)),
        Key::Named(Named::PageDown) => Intent::History(HistoryAction::Shift(1440)),
        Key::Named(Named::Home) => Intent::History(HistoryAction::Seek(0)),
        Key::Named(Named::End) => Intent::History(HistoryAction::Seek(MINUTES - 1)),
        Key::Named(Named::F5) => Intent::Report(ReportAction::Kind(ReportKind::Daily)),
        Key::Named(Named::F6) => Intent::Report(ReportAction::Kind(ReportKind::Full)),
        Key::Character("5") => Intent::Navigate(Page::Reports),
        Key::Character("4") => Intent::Navigate(Page::Archive),
        Key::Character("1") => Intent::Navigate(Page::Scheme),
        Key::Character("2") => Intent::Navigate(Page::Readings),
        Key::Character("3") => Intent::Navigate(Page::Journal),
        _ => return None,
    })
}

#[derive(Default)]
struct Interaction {
    // The two gates open the same meter but highlight different connections.
    hover: Option<(Rectangle, Intent)>,
    pressed: Option<Intent>,
    drag: Option<Drag>,
}

#[derive(Clone, Copy)]
struct Drag {
    rect: Rectangle,
    first: usize,
    last: usize,
}

impl Drag {
    fn from_hit((rect, intent): (Rectangle, Intent)) -> Option<Self> {
        if let Intent::History(HistoryAction::Scrub(first, last)) = intent {
            Some(Self { rect, first, last })
        } else {
            None
        }
    }
    fn seek(self, x: f32) -> Intent {
        let fraction = ((x - self.rect.x) / self.rect.width).clamp(0., 1.);
        Intent::History(HistoryAction::Seek(
            self.first + (fraction * (self.last - self.first) as f32).round() as usize,
        ))
    }
}

impl canvas::Program<Intent> for Screen {
    type State = Interaction;

    fn update(
        &self,
        local: &mut Interaction,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Intent>> {
        use canvas::Action;
        use iced::Event::*;
        let hit = self.hit(bounds, cursor);
        let here = hit.map(|(_, intent)| intent);
        match event {
            Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                local.drag = hit.and_then(Drag::from_hit);
                if let Some(drag) = local.drag {
                    local.pressed = None;
                    let p = Layout::new(bounds.size()).local(cursor.position_in(bounds))?;
                    return Some(Action::publish(drag.seek(p.x)).and_capture());
                }
                local.pressed = here;
                here.map(|_| Action::capture())
            }
            Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if local.drag.take().is_some() {
                    return Some(Action::capture());
                }
                let pressed = local.pressed.take()?;
                (here == Some(pressed)).then(|| Action::publish(pressed).and_capture())
            }
            Mouse(mouse::Event::CursorMoved { position }) if local.drag.is_some() => {
                let p = Layout::new(bounds.size()).local(Some(Point::new(
                    position.x - bounds.x,
                    position.y - bounds.y,
                )))?;
                Some(Action::publish(local.drag?.seek(p.x)).and_capture())
            }
            Window(window::Event::Unfocused) => {
                local.drag = None;
                local.pressed = None;
                None
            }
            Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
                if local.hover != hit || hit.and_then(Drag::from_hit).is_some() =>
            {
                local.hover = hit;
                Some(Action::request_redraw())
            }
            Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat: false,
                ..
            }) if modifiers.is_empty() => shortcut(key)
                .filter(|intent| {
                    !matches!(intent, Intent::History(_)) || self.state.replay().is_some()
                })
                .map(|key| Action::publish(key).and_capture()),
            Touch(iced::touch::Event::FingerPressed { position, .. }) => {
                let pt = Layout::new(bounds.size()).local(Some(Point::new(
                    position.x - bounds.x,
                    position.y - bounds.y,
                )))?;
                let target = self.targets.borrow().hit(pt)?;
                let intent = Drag::from_hit(target).map_or(target.1, |drag| drag.seek(pt.x));
                Some(Action::publish(intent).and_capture())
            }
            _ => None,
        }
    }
    fn draw(
        &self,
        _: &Interaction,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let layout = Layout::new(bounds.size());
        let mut b = Board::new(renderer, layout, cursor.position_in(bounds));
        let m = &self.state;
        // Canvas text is drawn after all paths. Don't leave diagram labels
        // or invisible controls underneath the source selector.
        if m.sources_open() {
            sources::chooser(&mut b, m);
            self.targets.replace(b.targets);
            return vec![b.f.into_geometry()];
        }
        chrome::bars(&mut b, m);
        if m.live().is_some_and(|live| live.loading()) {
            b.center(
                (layout.width / 2., 412.),
                "Чтение базы ЭЛЕС…",
                24.,
                INK,
                true,
            );
            self.targets.replace(b.targets);
            return vec![b.f.into_geometry()];
        }
        if let Some(detail) = m.detail() {
            panels::detail(&mut b, m, detail);
        } else {
            match m.page() {
                Page::Scheme => {
                    if let Some((_, Intent::Inspect(Detail::Channel(c)))) = self.hit(bounds, cursor)
                    {
                        b.focus = Some(c);
                    }
                    scheme::draw(&mut b, m);
                }
                Page::Readings => panels::readings(&mut b, m),
                Page::Journal => panels::journal(&mut b, m),
                Page::Archive | Page::Reports if m.live().is_some() => {
                    live_history::draw(&mut b, m, self.receipt.as_ref())
                }
                Page::Archive => archive::draw(&mut b, m),
                Page::Reports => reports::draw(&mut b, m, self.receipt.as_ref()),
            }
        }
        if layout.wide
            && (!matches!(m.page(), Page::Archive | Page::Reports) || m.detail().is_some())
        {
            panels::side(&mut b, m);
        }
        self.targets.replace(b.targets);
        vec![b.f.into_geometry()]
    }
    fn mouse_interaction(
        &self,
        _: &Interaction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.hit(bounds, cursor).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests;
