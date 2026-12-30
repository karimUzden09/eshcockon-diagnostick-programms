use super::*;
use eshkakon_model::{BYPASS, CHANNELS, Channel, Scenario, Source};
use iced::{Event, Font, Pixels};
use iced_runtime::{
    UserInterface,
    core::{
        clipboard,
        renderer::{Headless, Style},
    },
};
use std::{fs::File, path::PathBuf};

fn renderer() -> Renderer {
    let r = iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.));
    #[cfg(feature = "gpu")]
    let r = Renderer::Secondary(r);
    r
}

fn paint_screen(screen: &Screen, dims: (u32, u32), name: &str) -> Vec<u8> {
    paint_at(screen, dims, name, mouse::Cursor::Unavailable)
}

fn paint_at(screen: &Screen, dims: (u32, u32), name: &str, cursor: mouse::Cursor) -> Vec<u8> {
    let (w, h) = dims;
    let mut gpu = renderer();
    let mut ui = UserInterface::build(
        screen.view(),
        Size::new(w as f32, h as f32),
        Default::default(),
        &mut gpu,
    );
    ui.draw(&mut gpu, &Theme::Dark, &Style { text_color: INK }, cursor);
    let bytes = gpu.screenshot(Size::new(w, h), 1., BG);
    assert_eq!(bytes.len(), (w * h * 4) as usize);
    if let Some(dir) = std::env::var_os("ESHKAKON_PREVIEWS").map(PathBuf::from) {
        let save = |name: &str, width, height, data: &[u8]| {
            let path = dir.join(format!("{name}.png"));
            let mut encoder = png::Encoder::new(File::create(path).unwrap(), width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(data)
                .unwrap();
        };
        save(name, w, h, &bytes);
        // Generate the intake detail in the operator notes from the same
        // canvas at double resolution, including the legend and both basins.
        if name == "scheme" {
            let full = gpu.screenshot(Size::new(2 * w, 2 * h), 2., BG);
            let (left, top, width, height) = (284, 90, 706, 342);
            let detail: Vec<u8> = full
                .chunks_exact(8 * w as usize)
                .skip(2 * top)
                .take(2 * height)
                .flat_map(|row| row[8 * left..8 * (left + width)].iter().copied())
                .collect();
            save("intakes", 2 * width as u32, 2 * height as u32, &detail);
        }
    }
    bytes
}

#[test]
fn views_render_and_switch() {
    use Intent::*;
    let mut screen = Screen::new(Demo::default());
    let size = (1360, 824);
    let normal = paint_screen(&screen, size, "scheme");
    let hover = |x, y| mouse::Cursor::Available(Point::new(x, y));
    let first = paint_at(&screen, size, "gate1", hover(770., 264.));
    let second = paint_at(&screen, size, "gate2", hover(882., 264.));
    let both = paint_at(&screen, size, "routing", hover(1120., 288.));
    // Sample the central stroke rather than antialiased edges or font glyphs.
    // Each gate must light up only its own return and the correct basin inlet.
    let traced = |pixels: &[u8], x: usize, y: usize| pixels[4 * (y * 1360 + x)] > 210;
    for (x, y) in [(550, 303), (705, 303), (403, 334), (635, 292)] {
        assert!(
            traced(&first, x, y) && !traced(&second, x, y) && traced(&both, x, y),
            "gate 1 at {x},{y}"
        );
    }
    for (x, y) in [(725, 325), (635, 334), (882, 229)] {
        assert!(
            traced(&second, x, y) && !traced(&first, x, y) && traced(&both, x, y),
            "gate 2 at {x},{y}"
        );
    }
    assert!(!traced(&both, 635, 303)); // vertical under the bridge
    assert!(!traced(&both, 952, 315)); // independent summer supply
    assert!(paint_at(&screen, size, "gate1-pipe", hover(540., 303.)) == first);
    let cases = [
        (Simulate(Scenario::LossA), "loss"),
        (Simulate(Scenario::LossB), "loss-b"),
        (Simulate(Scenario::Normal), "normal"),
        (Inspect(Detail::Wash), "wash"),
        (Inspect(Detail::Channel(BYPASS)), "bypass"),
        (Back, "after-back"),
        (Simulate(Scenario::Turbidity), "quality"),
        (Navigate(Page::Readings), "readings"),
        (Navigate(Page::Journal), "events"),
        (Inspect(Detail::Filter(9)), "filter"),
        (Inspect(Detail::Channel(Channel::Reservoir)), "reservoir"),
    ];
    for (action, name) in cases {
        screen.update(action);
        let frame = paint_screen(&screen, size, name);
        let restored = matches!(name, "normal" | "after-back");
        assert_eq!(frame == normal, restored, "{name}");
    }
    screen.update(Reset);
    paint_screen(&screen, (800, 550), "compact");
    let compact = Rectangle::with_size(Size::new(800., 550.));
    for (x, y, c) in [
        (580., 176., BYPASS),
        (655., 176., BYPASS),
        (335., 176., Channel::Flow(Source::A, 1)),
        (490., 176., Channel::Flow(Source::A, 2)),
    ] {
        let (_, msg) = screen.hit(compact, hover(x, y)).unwrap();
        assert_eq!(msg, Inspect(Detail::Channel(c)));
    }
    paint_screen(&screen, (700, 480), "minimum");
    paint_screen(&screen, (1210, 732), "initial");
}

#[test]
fn mouse_targets_are_connected() {
    let screen = Screen::new(Demo::default());
    let mut r = renderer();
    let mut ui = UserInterface::build(
        screen.view(),
        Size::new(1360., 824.),
        Default::default(),
        &mut r,
    );
    ui.draw(
        &mut r,
        &Theme::Dark,
        &Style { text_color: INK },
        mouse::Cursor::Unavailable,
    );
    let mut click = |x, y| {
        let mut messages = vec![];
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(Point::new(x, y)),
            &mut r,
            &mut clipboard::Null,
            &mut messages,
        );
        messages
    };
    for n in 1..=12 {
        let x = 339. + 71. * ((n - 1) % 6) as f32;
        let y = 476. + 54. * ((n - 1) / 6) as f32;
        assert_eq!(click(x, y), [Intent::Inspect(Detail::Filter(n))]);
    }
    for (i, c) in CHANNELS.iter().enumerate().skip(13) {
        assert_eq!(
            click(1170., 159. + (i - 13) as f32 * 43.),
            [Intent::Inspect(Detail::Channel(*c))]
        );
    }
    for (x, y, c) in [
        (403., 264., Channel::Flow(Source::A, 1)),
        (635., 264., Channel::Flow(Source::A, 2)),
        (734., 205., BYPASS),
        (770., 264., BYPASS),
        (882., 264., BYPASS),
        (951., 355., Channel::Flow(Source::B, 4)),
        (199., 316., Channel::Flow(Source::A, 3)),
        (98., 316., Channel::Flow(Source::B, 3)),
        (351., 374., Channel::Section(4)),
        (455., 374., Channel::Section(3)),
        (582., 374., Channel::Section(2)),
        (687., 374., Channel::Section(1)),
    ] {
        assert_eq!(click(x, y), [Intent::Inspect(Detail::Channel(c))]);
    }
    assert_eq!(click(159., 316.), [Intent::Inspect(Detail::Wash)]);
    assert!(click(635., 303.).is_empty());
    assert_eq!(
        click(510., 185.),
        [Intent::Inspect(Detail::Channel(Channel::Reservoir))]
    );
    assert_eq!(click(40., 786.), [Intent::TogglePause]);
    assert_eq!(click(550., 40.), [Intent::Navigate(Page::Readings)]);
    assert_eq!(click(700., 40.), [Intent::Navigate(Page::Journal)]);
}

fn archive_screen() -> Screen {
    let path = eshkakon_test_fixtures::month();
    let mut screen = Screen::new(Demo::default().with_archive(path));
    screen.update(Intent::Navigate(Page::Archive));
    screen
}

#[test]
fn archive_navigation_and_views() {
    use HistoryAction as H;
    use Intent::*;
    use eshkakon_model::{DAY, Span, Table};
    let mut s = archive_screen();
    let size = (1360, 824);
    let at = |s: &Screen, x, y| {
        s.hit(
            Rectangle::with_size(Size::new(1360., 824.)),
            mouse::Cursor::Available(Point::new(x, y)),
        )
        .unwrap_or_else(|| panic!("no action at {x},{y}"))
        .1
    };
    let first = paint_screen(&s, size, "archive-demo");
    assert_eq!(at(&s, 825., 38.), Navigate(Page::Archive));
    assert_eq!(at(&s, 1150., 38.), Sources);
    assert_eq!(at(&s, 1270., 786.), SwitchMode);
    s.update(Sources);
    assert!(s.state.sources_open());
    s.update(Back);
    assert!(!s.state.sources_open());
    assert_eq!(s.state.page(), Page::Archive);
    assert_eq!(at(&s, 45., 786.), History(H::Shift(-1)));
    assert_eq!(at(&s, 92., 786.), TogglePause);
    assert_eq!(at(&s, 141., 786.), Step);
    assert_eq!(at(&s, 214., 786.), NextSpeed);
    assert_eq!(at(&s, 889., 110.), Navigate(Page::Scheme));
    assert_eq!(at(&s, 1045., 232.), History(H::ChooseDay(2)));
    assert_eq!(at(&s, 1110., 557.), History(H::Jump(14 * DAY + 670)));
    assert_eq!(at(&s, 710., 414.), History(H::Source(Some(Source::B))));
    assert_eq!(
        at(&s, 310., 570.),
        History(H::Select(Channel::Flow(Source::A, 3)))
    );
    let command = at(&s, 330., 410.);
    assert_eq!(command, History(H::Tab(Table::Washes)));
    s.update(command);
    paint_screen(&s, size, "archive-washes");
    let jump = at(&s, 200., 674.);
    assert_eq!(jump, History(H::Jump(14 * DAY + 600)));
    s.update(jump);
    assert_eq!(s.state.page(), Page::Scheme);
    paint_screen(&s, size, "archive-replay");
    s.update(TogglePause);
    for _ in 0..4 {
        s.update(Tick);
    }
    assert_eq!(s.state.wash_progress().unwrap().seconds, 240);
    paint_screen(&s, size, "archive-running");
    s.update(Navigate(Page::Archive));
    s.update(History(H::Tab(Table::Minutes)));
    s.update(History(H::Seek(14 * DAY + 671)));
    paint_screen(&s, size, "archive-minutes");
    s.update(History(H::Tab(Table::Channels)));
    s.update(History(H::Source(Some(Source::B))));
    s.update(History(H::Select(Channel::TurbidityIn)));
    s.update(History(H::Tab(Table::Channels)));
    s.update(History(H::Period(Span::Month)));
    let month = paint_screen(&s, size, "archive-month");
    assert!(first != month);
    paint_at(
        &s,
        size,
        "archive-hover",
        mouse::Cursor::Available(Point::new(724., 276.)),
    );
    s.update(History(H::Seek(14 * DAY + 695)));
    s.update(Navigate(Page::Readings));
    paint_screen(&s, size, "archive-readings");
    s.update(Navigate(Page::Journal));
    paint_screen(&s, size, "archive-journal");
    s.update(Inspect(Detail::Channel(Channel::Flow(Source::A, 1))));
    paint_screen(&s, size, "archive-detail");
    s.update(Navigate(Page::Archive));
    paint_screen(&s, (800, 550), "archive-compact");
    s.update(History(H::Calendar));
    paint_screen(&s, (800, 550), "archive-calendar");
    s.update(History(H::ChooseDay(30)));
    assert_eq!(s.state.replay().unwrap().day(), 30);
    assert!(!s.state.replay().unwrap().calendar);
    s.update(SwitchMode);
    assert!(s.state.replay().is_none());
    let mut missing = Screen::new(Demo::default());
    missing.update(Navigate(Page::Archive));
    paint_screen(&missing, (800, 550), "archive-missing");
}

#[test]
fn scrub_uses_original_time_bounds_during_drag() {
    use eshkakon_model::DAY;
    let screen = archive_screen();
    let mut r = renderer();
    let mut ui = UserInterface::build(
        screen.view(),
        Size::new(1360., 824.),
        Default::default(),
        &mut r,
    );
    ui.draw(
        &mut r,
        &Theme::Dark,
        &Style { text_color: INK },
        mouse::Cursor::Unavailable,
    );
    let mut messages = vec![];
    let mut send = |event, x, y| {
        let _ = ui.update(
            &[Event::Mouse(event)],
            mouse::Cursor::Available(Point::new(x, y)),
            &mut r,
            &mut clipboard::Null,
            &mut messages,
        );
    };
    for (x, y) in [(105., 260.), (476., 780.)] {
        send(mouse::Event::ButtonPressed(mouse::Button::Left), x, y);
        send(
            mouse::Event::CursorMoved {
                position: Point::new(1190., 420.),
            },
            1190.,
            420.,
        );
        send(
            mouse::Event::ButtonReleased(mouse::Button::Left),
            1190.,
            420.,
        );
    }
    let seek = |t| Intent::History(HistoryAction::Seek(t));
    assert_eq!(
        messages,
        [
            seek(14 * DAY),
            seek(15 * DAY - 1),
            seek(14 * DAY),
            seek(15 * DAY - 1)
        ]
    );
}

#[test]
fn report_controls_export_and_replay_are_wired() {
    use Intent::*;
    use eshkakon_model::{DAY, Format, ReportAction as A, ReportKind as K};
    let mut s = archive_screen();
    s.update(SwitchMode);
    s.update(Navigate(Page::Reports));
    assert!(s.state.paused());
    let size = (1360, 824);
    let at = |s: &Screen, x, y| {
        s.hit(
            Rectangle::with_size(Size::new(1360., 824.)),
            mouse::Cursor::Available(Point::new(x, y)),
        )
        .unwrap_or_else(|| panic!("no action at {x},{y}"))
        .1
    };
    paint_screen(&s, size, "reports");
    assert_eq!(at(&s, 965., 38.), Navigate(Page::Reports));
    assert_eq!(at(&s, 379., 112.), Report(A::Profile(Source::B)));
    assert_eq!(at(&s, 565., 112.), Report(A::Export(Format::Csv)));
    assert_eq!(at(&s, 650., 112.), Report(A::Export(Format::Xlsx)));
    assert_eq!(at(&s, 737., 112.), Report(A::Export(Format::Pdf)));
    assert_eq!(at(&s, 842., 112.), Report(A::Print));
    assert_eq!(at(&s, 949., 112.), Report(A::Folder));
    assert_eq!(at(&s, 908., 206.), Report(A::Sensors(true)));
    assert_eq!(at(&s, 742., 160.), Report(A::Kind(K::Period)));
    assert_eq!(at(&s, 420., 160.), Report(A::Kind(K::Filters)));
    assert_eq!(at(&s, 921., 702.), Report(A::Page(1)));
    assert_eq!(
        at(&s, 180., 557.),
        History(HistoryAction::Jump(14 * DAY + 600))
    );
    for (action, name) in [
        (A::Sensors(true), "reports-sensors"),
        (A::Profile(Source::B), "reports-b"),
        (A::Kind(K::Full), "reports-full"),
        (A::Kind(K::Month), "reports-month"),
        (A::Kind(K::Period), "reports-period"),
        (A::Kind(K::WashStats), "reports-stats"),
        (A::Kind(K::Filters), "reports-washes"),
    ] {
        s.update(Report(action));
        paint_screen(&s, size, name);
    }
    let goto = at(&s, 325., 557.);
    assert_eq!(goto, History(HistoryAction::Jump(14 * DAY + 600)));
    s.update(goto);
    assert_eq!(s.state.page(), Page::Scheme);
    assert_eq!(s.state.washing(), Some(9));
    s.update(Navigate(Page::Reports));
    s.update(Report(A::Kind(K::Daily)));
    paint_screen(&s, (800, 550), "reports-compact");
    paint_screen(&s, (1210, 732), "reports-initial");
}

// Run actual Iced tasks without opening a native window.
impl Screen {
    fn drive(&mut self, message: Message) {
        use iced::futures::StreamExt;
        use iced_runtime::{Action, task::into_stream};

        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let mut task = self.handle(message);
                while let Some(mut stream) = into_stream(task) {
                    let Some(Action::Output(msg)) = stream.next().await else {
                        panic!("expected completion of SQLite read")
                    };
                    task = self.handle(msg);
                }
            });
    }

    fn step(&mut self, intent: Intent) {
        self.drive(Message::Control(intent));
    }
}

#[test]
fn live_from_chooser_to_storage_and_back() {
    use eshkakon_model::{Input, State, live_history::Action};
    let root = std::env::temp_dir().join(format!(
        "eshkakon-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let db = root.join("emulator.sqlite");
    let sample = eshkakon_test_fixtures::example();
    let demo = eshkakon_test_fixtures::month();
    let mut scr = Screen::new(
        Demo::default()
            .with_archive(demo.clone())
            .with_sources(db.clone(), sample.clone()),
    );
    let size = (1360, 824);
    let compact = (800, 550);
    assert_eq!(
        shortcut(&keyboard::Key::Named(keyboard::key::Named::F2)),
        Some(Intent::Sources)
    );
    assert!(!db.exists());
    scr.step(Intent::Sources);
    paint_screen(&scr, size, "sources");
    let pick = scr.targets.borrow().hit(Point::new(684., 369.)).unwrap().1;
    assert_eq!(pick, Intent::SelectInput(Input::Emulator));
    scr.step(pick);
    assert!(db.exists());
    // A second window can observe the same WAL database without owning the
    // emulators. Its controls must never shut down the writers in this one.
    let mut observer = Screen::new(Demo::default());
    observer.drive(Message::Database(db.clone()));
    assert_eq!(observer.state.input(), Input::Database);
    assert_eq!(observer.state.now().available, [true, true]);
    observer.step(Intent::ToggleEmulator);
    assert!(!observer.state.live().unwrap().running());
    assert!(scr.state.live().unwrap().error().is_none());
    assert_eq!(scr.state.now().available, [true, true]);
    assert_eq!(scr.state.value(Channel::Chlorine), None);
    assert_eq!(scr.state.volumes(), None);
    for c in CHANNELS {
        assert_eq!(
            scr.state.value(c),
            scr.state
                .live()
                .unwrap()
                .profile(c.source())
                .unwrap()
                .last
                .as_ref()
                .unwrap()
                .values[c.index()]
        );
    }
    assert!(scr.state.washing().is_some());
    let first = scr
        .state
        .live()
        .unwrap()
        .profile(Source::A)
        .unwrap()
        .last
        .as_ref()
        .unwrap()
        .at_ms;
    paint_screen(&scr, size, "live");
    paint_screen(&scr, compact, "live-compact");
    assert_eq!(
        scr.targets.borrow().hit(Point::new(80., 788.)).unwrap().1,
        Intent::ToggleEmulator
    );
    scr.step(Intent::Navigate(Page::Readings));
    paint_screen(&scr, size, "live-readings");
    scr.step(Intent::Navigate(Page::Journal));
    paint_screen(&scr, size, "live-journal");
    scr.step(Intent::Navigate(Page::Archive));
    assert!(scr.state.replay().is_none());
    assert!(
        scr.state
            .live_history()
            .unwrap()
            .day
            .as_ref()
            .unwrap()
            .total
            > 0
    );
    paint_screen(&scr, size, "live-archive");
    scr.step(Intent::LiveHistory(Action::Select(Source::B)));
    scr.step(Intent::Navigate(Page::Reports));
    assert!(
        scr.state
            .live_history()
            .unwrap()
            .sheet()
            .unwrap()
            .filename
            .contains("-B-")
    );
    paint_screen(&scr, compact, "live-report-compact");
    paint_screen(&scr, size, "live-report");
    scr.step(Intent::Navigate(Page::Scheme));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        scr.step(Intent::Tick);
        let last = scr
            .state
            .live()
            .unwrap()
            .profile(Source::A)
            .unwrap()
            .last
            .as_ref()
            .unwrap()
            .at_ms;
        if last > first {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no subsequent samples"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        scr.state
            .trend(Channel::Flow(Source::A, 1))
            .flatten()
            .count()
            >= 2
    );
    scr.step(Intent::ToggleEmulator);
    assert_eq!(scr.state.now().available, [false, false]);
    observer.step(Intent::Tick);
    assert_eq!(observer.state.now().available, [false, false]);
    assert!(
        observer
            .state
            .live()
            .unwrap()
            .profile(Source::A)
            .unwrap()
            .last
            .is_some()
    );
    assert_eq!(
        scr.state.live().unwrap().profile(Source::B).unwrap().state,
        State::Stopped
    );
    assert!(scr.state.age(Source::B).is_some());
    assert!(CHANNELS.iter().all(|&c| scr.state.value(c).is_none()));
    paint_screen(&scr, size, "live-stopped");
    scr.step(Intent::ToggleEmulator);
    assert_eq!(scr.state.now().available, [true, true]);
    observer.step(Intent::Tick);
    assert_eq!(observer.state.now().available, [true, true]);
    drop(observer);
    scr.drive(Message::Database(sample));
    assert_eq!(scr.state.input(), Input::Database);
    assert_eq!(
        scr.state.live().unwrap().profile(Source::A).unwrap().errors,
        2
    );
    assert_eq!(scr.state.now().available, [false, false]);
    scr.step(Intent::Navigate(Page::Readings));
    paint_screen(&scr, size, "live-example");
    scr.step(Intent::Navigate(Page::Archive));
    scr.step(Intent::LiveHistory(Action::Select(Source::B)));
    paint_screen(&scr, compact, "live-archive-compact");
    scr.drive(Message::Database(demo));
    assert!(scr.state.live().unwrap().error().is_some());
    assert!(scr.state.value(Channel::Reservoir).is_none());
    scr.step(Intent::SelectInput(Input::Simulation));
    assert!(scr.state.live().is_none());
    assert!(scr.state.value(Channel::Chlorine).is_some());
    scr.step(Intent::Navigate(Page::Archive));
    assert!(scr.state.replay().is_some());
    std::fs::remove_dir_all(&root).unwrap();
}
