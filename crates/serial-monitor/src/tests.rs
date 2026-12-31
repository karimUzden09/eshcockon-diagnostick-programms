use super::*;
use iced::{Font, Pixels, Renderer, mouse};
use iced_runtime::{
    UserInterface,
    core::renderer::{Headless, Style},
};

fn render(app: &App, name: &str) {
    let mut renderer: Renderer = iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(16.));
    let mut ui = UserInterface::build(app.view(), app.size, Default::default(), &mut renderer);
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &Style {
            text_color: view::INK,
        },
        mouse::Cursor::Unavailable,
    );
    let size = Size::new(app.size.width as u32, app.size.height as u32);
    let rgba = renderer.screenshot(size, 1., view::BG);
    assert_eq!(rgba.len(), (size.width * size.height * 4) as usize);
    assert!(rgba.chunks(4).any(|p| p[1] > 180));
    if let Some(dir) = std::env::var_os("SERIAL_PREVIEWS") {
        let path = PathBuf::from(dir).join(format!("{name}.png"));
        let mut encoder = png::Encoder::new(
            std::fs::File::create(path).unwrap(),
            size.width,
            size.height,
        );
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&rgba)
            .unwrap();
    }
}

fn send(app: &mut App, m: Msg) {
    let _ = app.update(m);
}

#[test]
fn desktop_drills_down_filters_and_reopens_demo_archive() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("сеанс A.zip");
    let mut app = App::default();
    let data = Data::from_session(
        "ЭЛЕС-320 · Профиль A".into(),
        serial_diagnostics::demo('A', 12, Some(4)).unwrap(),
    )
    .unwrap();
    serial_diagnostics::save(&path, &data.session, &data.analysis.summary()).unwrap();
    let loaded = Data::read(path).unwrap();
    assert_eq!(data.session, loaded.session);
    send(&mut app, Msg::Loaded(Ok(Some(data))));
    assert_eq!(app.matches.len(), 36);
    send(&mut app, Msg::Move(1));
    assert_eq!(app.record().unwrap().direction, Direction::Rx);
    render(&app, "monitor");
    send(&mut app, Msg::Filter(Filter::Issues));
    assert_eq!(app.matches.len(), 3);
    assert_eq!(app.record().unwrap().status, Status::Crc);
    send(&mut app, Msg::Resize(MIN));
    render(&app, "compact");
    send(&mut app, Msg::Filter(Filter::Tx));
    assert_eq!(app.matches.len(), 12);
    send(&mut app, Msg::Search("aA 1a".into()));
    assert_eq!(app.matches.len(), 12);
    send(&mut app, Msg::Move(-10));
    assert_eq!(app.selected, 0);
    send(&mut app, Msg::Move(999));
    assert_eq!(app.selected, 11);
    send(&mut app, Msg::Search("счётчики".into()));
    assert!(app.record().is_none());
    send(&mut app, Msg::Filter(Filter::All));
    assert_eq!(app.matches.len(), 12);
    send(&mut app, Msg::Loaded(Ok(Some(loaded))));
    assert_eq!(app.matches.len(), 36);
    send(&mut app, Msg::Info);
    render(&app, "settings");
    send(&mut app, Msg::Loaded(Err("Не удалось открыть файл".into())));
    assert!(app.notice.as_ref().unwrap().is_err());
    assert_eq!(app.data.unwrap().name, "сеанс A.zip");
}

#[test]
fn empty_dump_has_no_successful_frames_or_synthetic_times() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("empty.bin");
    std::fs::write(&file, []).unwrap();
    let mut app = App::default();
    let data = Data::read(file).unwrap();
    assert_eq!(data.analysis.bytes, 0);
    assert_eq!(data.analysis.duration_us, None);
    send(&mut app, Msg::Loaded(Ok(Some(data))));
    assert!(app.info);
    assert_eq!(app.record().map(|r| r.at_us), None);
    render(&app, "empty");
    assert_eq!(hex_query("  "), None);
    assert_eq!(hex_query("A"), None);
    assert_eq!(hex_query("f60a"), Some(vec![246, 10]));
}

fn ports(app: &mut App, ports: &[&str]) {
    let token = app.input.as_ref().unwrap().stop.clone();
    send(
        app,
        Msg::Input(input::Action::Listed(
            token,
            Ok(ports.iter().map(|s| s.to_string()).collect()),
        )),
    );
}

fn captured(data: Arc<Data>, interrupted: Option<&str>) -> Msg {
    Msg::Captured(Ok(keep::Recorded {
        data,
        interrupted: interrupted.map(Into::into),
        backup: None,
    }))
}

/// The capture form with a chosen port, without executing any I/O task.
fn ready_to_record(app: &mut App) {
    use input::Action::*;
    send(app, Msg::Mode(Mode::Capture));
    ports(app, &["COM8"]);
    send(app, Msg::Input(Select("COM8".into())));
    send(app, Msg::Input(Confirm(true)));
}

#[test]
fn dedicated_input_requires_explicit_confirmation_without_opening_a_port() {
    use input::Action;
    let mut app = App::default();
    send(&mut app, Msg::Resize(MIN));
    send(&mut app, Msg::Mode(Mode::Capture)); // The OS list task is not executed in this test.
    ports(&mut app, &["COM7", "COM8"]);
    send(&mut app, Msg::Input(Action::Select("COM7".into())));
    send(&mut app, Msg::Input(Action::Start));
    assert!(app.input.as_ref().unwrap().started.is_none());
    send(&mut app, Msg::Input(Action::Confirm(true)));
    assert!(app.input.as_ref().unwrap().ready());
    send(&mut app, Msg::Input(Action::Select("COM8".into())));
    assert!(!app.input.as_ref().unwrap().ready());
    // RTS may enable a transmitter, so both outputs need an explicit choice.
    let outputs = app.input.as_ref().unwrap().outputs;
    assert!(!outputs.dtr && !outputs.rts);
    render(&app, "input");
    send(&mut app, Msg::Input(Action::Rts(true)));
    assert!(app.input.as_ref().unwrap().outputs.rts);
    send(&mut app, Msg::Resize(START));
    render(&app, "input-rts");
    send(&mut app, Msg::Mode(Mode::Demo));
    assert!(app.input.is_none());
}

#[test]
fn live_start_pause_step_fault_reset_and_reopen_exact_packets() {
    use live::Action::*;
    let (mut app, _) = App::start(None, None);
    assert_eq!(app.mode, Mode::Demo);
    assert!(app.demo.playing && app.input.is_none());
    assert_eq!(app.matches.len(), 1);
    assert_eq!(app.record().unwrap().direction, Direction::Tx);
    render(&app, "opening");
    for _ in 0..10 {
        send(&mut app, Msg::Demo(Tick));
    }
    assert_eq!(app.matches.len(), 11);
    assert_eq!(app.record().unwrap().label, "Показания");
    assert_eq!(app.selected, 10);
    render(&app, "live");
    send(&mut app, Msg::Field(8));
    send(&mut app, Msg::Demo(Tick));
    assert_eq!(app.field, 8);
    assert!(!app.demo.playing);
    assert_eq!(app.selected, 10);
    render(&app, "section");
    send(&mut app, Msg::Select(1));
    assert_eq!(app.field, 0);
    send(&mut app, Msg::Demo(Tick));
    assert!(!app.demo.playing);
    assert_eq!(app.matches.len(), 11);
    let r = app.record().unwrap();
    let decoded = serial_diagnostics::explain(r, &app.current().unwrap().session.settings);
    assert_eq!(decoded.fields[0].bytes, [0x3c, 0x01]);
    assert!(decoded.message.contains("1580,0"));
    send(&mut app, Msg::Demo(Next));
    assert_eq!(app.record().unwrap().label, "Счётчики");
    assert!(!app.demo.playing);
    send(&mut app, Msg::Resize(MIN));
    render(&app, "tiny");
    send(&mut app, Msg::Demo(Fault));
    send(&mut app, Msg::Demo(Toggle));
    send(&mut app, Msg::Demo(Tick));
    assert_eq!(app.record().unwrap().direction, Direction::Tx);
    send(&mut app, Msg::Demo(Tick));
    assert_eq!(app.record().unwrap().status, Status::Crc);
    assert!(!app.demo.link.fault_armed);
    send(&mut app, Msg::Filter(Filter::Issues));
    assert_eq!(app.matches.len(), 1);
    render(&app, "tiny-fault");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.zip");
    let snapshot = app.current().unwrap().clone();
    serial_diagnostics::save(&path, &snapshot.session, &snapshot.analysis.summary()).unwrap();
    send(&mut app, Msg::Mode(Mode::Analyze));
    render(&app, "open");
    let loaded = Data::read(path).unwrap();
    assert_eq!(loaded.session, snapshot.session);
    assert_eq!(loaded.analysis.summary(), snapshot.analysis.summary());
    send(&mut app, Msg::Loaded(Ok(Some(loaded))));
    send(&mut app, Msg::Demo(Tick));
    assert_eq!(app.mode, Mode::Analyze);
    assert_eq!(app.matches.len(), 14);
    send(&mut app, Msg::Mode(Mode::Demo));
    send(&mut app, Msg::Demo(Restart('B')));
    send(&mut app, Msg::Demo(Tick));
    assert_eq!(app.matches.len(), 2);
    assert_eq!(
        app.current().unwrap().session.settings.profile.as_deref(),
        Some("B")
    );
    send(&mut app, Msg::Resize(START));
    render(&app, "profile-b");
    send(&mut app, Msg::Mode(Mode::Analyze));
    assert_eq!(app.current().unwrap().session, snapshot.session);
}

#[test]
fn passive_preview_joins_reads_keeps_recording_while_pinned_and_finishes_in_analysis() {
    use input::Action::*;
    let (mut app, _) = App::start(None, None);
    send(&mut app, Msg::Mode(Mode::Capture));
    ports(&mut app, &["COM8"]);
    send(&mut app, Msg::Input(Select("COM8".into())));
    send(&mut app, Msg::Input(Confirm(true)));
    // Do not execute the I/O task. Supply the reads a worker would have sent.
    send(&mut app, Msg::Input(Start));
    assert!(app.capturing());
    let (tx, rx) = std::sync::mpsc::channel();
    app.input.as_mut().unwrap().incoming = Some(rx);
    let mut session = serial_diagnostics::demo('A', 1, None).unwrap();
    session.settings = serial_diagnostics::Settings::new(Origin::Serial);
    let raw: Vec<_> = session
        .chunks
        .iter()
        .flat_map(|c| c.bytes.clone())
        .collect();
    let chunk = |bytes: &[u8]| serial_diagnostics::Chunk {
        direction: Direction::Unknown,
        at_us: Some(0),
        bytes: bytes.to_vec(),
    };
    session.chunks = vec![chunk(&raw[..6]), chunk(&raw[6..14]), chunk(&raw[14..])];
    tx.send(session.chunks[0].clone()).unwrap();
    send(&mut app, Msg::Input(Tick));
    assert_eq!(app.current().unwrap().analysis.bytes, 6);
    assert_eq!(app.current().unwrap().analysis.partial, 0);
    assert!(app.matches.is_empty());
    render(&app, "partial");
    tx.send(session.chunks[1].clone()).unwrap();
    send(&mut app, Msg::Input(Tick));
    send(&mut app, Msg::Select(0));
    tx.send(session.chunks[2].clone()).unwrap();
    send(&mut app, Msg::Input(Tick));
    for action in [
        Msg::Mode(Mode::Analyze),
        Msg::Mode(Mode::Demo),
        Msg::Browse,
        Msg::Export,
        Msg::Load("ignored.zip".into()),
    ] {
        send(&mut app, action);
        assert!(app.capturing() && app.busy.is_none());
    }
    assert_eq!(app.selected, 0);
    assert_eq!(app.matches.len(), 3);
    render(&app, "capturing");
    send(&mut app, Msg::Follow);
    assert_eq!(app.selected, 2);
    send(&mut app, Msg::Input(Stop));
    assert!(app.input.as_ref().unwrap().stopping());
    let data = Data::from_session("COM8".into(), session).unwrap();
    assert_eq!(
        app.current().unwrap().analysis.summary(),
        data.analysis.summary()
    );
    send(&mut app, captured(data, None));
    assert_eq!(app.mode, Mode::Analyze);
    assert!(app.busy.is_some());
    send(&mut app, Msg::Saved(Ok(None)));
    assert!(app.busy.is_none());
    assert_eq!(app.current().unwrap().session.chunks.len(), 3);
}

#[test]
fn canceled_browse_and_stale_port_lookup_do_not_break_setup() {
    let (mut app, _) = App::start(None, None);
    send(&mut app, Msg::Mode(Mode::Capture));
    let token = app.input.as_ref().unwrap().stop.clone();
    send(&mut app, Msg::Browse);
    send(&mut app, Msg::Loaded(Ok(None)));
    assert_eq!(app.mode, Mode::Analyze);
    assert!(app.input.is_none());
    send(&mut app, Msg::Mode(Mode::Capture));
    send(
        &mut app,
        Msg::Input(input::Action::Listed(token, Ok(vec!["stale".into()]))),
    );
    assert!(app.input.as_ref().unwrap().loading);
    ports(&mut app, &["COM1"]);
    assert_eq!(app.input.as_ref().unwrap().ports, ["COM1"]);
}

#[test]
fn interrupted_session_stays_available_for_export_with_warning() {
    let mut app = App::default();
    let data = Data::from_session(
        "COM1".into(),
        serial_diagnostics::demo('B', 1, None).unwrap(),
    )
    .unwrap();
    send(&mut app, captured(data, Some("Соединение прервано")));
    assert_eq!(app.mode, Mode::Analyze);
    assert!(app.notice.as_ref().unwrap().is_err());
    assert_eq!(app.current().unwrap().analysis.rx, 2);
    send(&mut app, Msg::Export);
    assert!(app.busy.is_some());
}

#[test]
fn journal_with_counters_only_opens_on_hourly_volumes() {
    use counters::Action::*;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Март_2025.txt");
    let mut text = String::new();
    for i in 0..30 * 12 {
        let at = format!(
            "{}.03.2025 {}:{:02}:10",
            1 + i / 288,
            i / 12 % 24,
            i % 12 * 5
        );
        for (j, name) in ["22 задв", "21 задв", "Расх. пром", "D800"]
            .iter()
            .enumerate()
        {
            if j == 0 {
                text.push_str(&format!("{at}  (Эшкакон) ОТЛАДКА РАСХОДА!\r\n"));
            }
            let value = 3_000_000 + i * [132, 134, 6, 0][j];
            text.push_str(&format!("{at}  (Эшкакон) {} {name} = {value}\r\n", j + 1));
        }
    }
    std::fs::write(&path, text).unwrap();
    let mut app = App::default();
    send(&mut app, Msg::Loaded(Ok(Some(Data::read(path).unwrap()))));
    assert!(app.sheet.is_some() && !app.info);
    let data = app.current().unwrap().clone();
    assert_eq!(data.analysis.quality(), "Есть показания счётчиков");
    let hours = &data.analysis.counters[0].hours;
    assert_eq!(hours.len(), 29);
    assert_eq!(hours[1].volumes[0], Some(1584.));
    send(&mut app, Msg::Move(1));
    render(&app, "counters");
    send(&mut app, Msg::Move(999));
    assert_eq!(app.sheet.unwrap().row, 28);
    send(&mut app, Msg::Counters(Row(999)));
    assert_eq!(app.sheet.unwrap().row, 28);
    send(&mut app, Msg::Resize(MIN));
    render(&app, "counters-compact");
    send(&mut app, Msg::Counters(Packets));
    assert!(app.sheet.is_none());
    render(&app, "counters-packets");
    send(&mut app, Msg::Counters(Series(9)));
    assert!(app.sheet.is_none());
    send(&mut app, Msg::Counters(Series(0)));
    assert_eq!(app.sheet.unwrap().row, 0);
    // Counters survive the archive, because the original text is stored in it.
    let zip = dir.path().join("session.zip");
    serial_diagnostics::save(&zip, &data.session, &data.analysis.summary()).unwrap();
    let again = Data::read(zip).unwrap();
    assert_eq!(again.analysis, data.analysis);
    // Damaged readings and a clock set back are visible, not hidden in a sum.
    let row = |at: &str, v: u64| format!("1.03.2025 {at}  (Эшкакон) ОТЛАДКА! = ({v})(0)(0)(0)\r\n");
    let text = row("10:00:00", 1_000_000)
        + &row("11:00:00", 1_060_000)
        + &row("11:30:00", 0)
        + &row("11:30:20", 1_090_000)
        + &row("10:00:00", 1_100_000)
        + &row("11:00:00", 1_160_000)
        + &row("12:00:00", 1_220_000);
    let odd = dir.path().join("Март_2026.txt");
    std::fs::write(&odd, text).unwrap();
    send(&mut app, Msg::Loaded(Ok(Some(Data::read(odd).unwrap()))));
    let s = &app.current().unwrap().analysis.counters[0];
    assert_eq!((s.resets[0], s.jumps[0], s.clock_steps), (1, 1, 1));
    assert!(s.hours.iter().any(|h| h.again));
    send(&mut app, Msg::Move(2));
    render(&app, "counters-odd-compact");
    send(&mut app, Msg::Resize(START));
    render(&app, "counters-odd");
    // A recording without counters returns to packets.
    let demo = serial_diagnostics::demo('A', 1, None).unwrap();
    let demo = Data::from_session("Демо".into(), demo).unwrap();
    send(&mut app, Msg::Loaded(Ok(Some(demo))));
    assert!(app.sheet.is_none());
    assert_eq!(app.matches.len(), 3);
}

/// A finished recording with its copy on the disk, as the worker returns it.
fn recorded(folder: &std::path::Path, name: &str) -> (Msg, PathBuf) {
    let mut session = serial_diagnostics::demo('A', 2, None).unwrap();
    session.settings = serial_diagnostics::Settings::new(Origin::Serial);
    session.settings.port = Some(name.into());
    let path = folder.join(format!("recording-{name}.part"));
    let mut backup = serial_diagnostics::Backup::create(&path, &session.settings).unwrap();
    for chunk in &session.chunks {
        backup.append(chunk).unwrap();
    }
    let recorded = keep::Recorded {
        data: Data::recorded(name.into(), session),
        interrupted: None,
        backup: Some(Arc::new(backup)),
    };
    (Msg::Captured(Ok(recorded)), path)
}

#[test]
fn an_unsaved_recording_is_replaced_only_after_a_decision() {
    use keep::Answer::*;
    let dir = tempfile::tempdir().unwrap();
    let demo = || {
        let demo = serial_diagnostics::demo('B', 1, None).unwrap();
        Data::from_session("Другой файл".into(), demo).unwrap()
    };
    let mut app = App::default();
    let (msg, copy) = recorded(dir.path(), "COM1");
    send(&mut app, msg);
    assert!(app.busy.is_some(), "The save dialog opens at once");
    send(&mut app, Msg::Saved(Ok(None)));
    assert!(app.unsaved_here() && app.ask.is_none());
    render(&app, "unsaved");
    send(&mut app, Msg::Resize(MIN));
    render(&app, "unsaved-compact");
    send(&mut app, Msg::Resize(START));
    // Neither a dropped file nor the open dialog may replace the recording.
    for msg in [Msg::Load("other.zip".into()), Msg::Browse] {
        send(&mut app, msg);
        assert!(app.ask.is_some() && app.busy.is_none());
        send(&mut app, Msg::Mode(Mode::Demo));
        assert_eq!(app.mode, Mode::Analyze);
        send(&mut app, Msg::Clear);
        assert!(app.ask.is_none() && app.unsaved_here());
    }
    // Nor a new recording. Its form stays as it was.
    ready_to_record(&mut app);
    send(&mut app, Msg::Input(input::Action::Start));
    assert!(app.ask.is_some() && !app.capturing());
    send(&mut app, Msg::Answer(Cancel));
    assert!(app.input.as_ref().unwrap().ready());
    send(&mut app, Msg::Mode(Mode::Analyze));

    // A failed export keeps everything.
    send(&mut app, Msg::Load("other.zip".into()));
    render(&app, "question");
    send(&mut app, Msg::Answer(Save));
    assert!(app.busy.is_some());
    send(&mut app, Msg::Saved(Err("Нет места".into())));
    assert!(app.notice.as_ref().unwrap().is_err() && app.ask.is_none());
    assert!(app.unsaved_here() && copy.exists());
    // Exporting the demo does not count as saving the recording.
    send(&mut app, Msg::Mode(Mode::Demo));
    send(&mut app, Msg::Export);
    send(&mut app, Msg::Saved(Ok(Some("demo.zip".into()))));
    assert!(app.unsaved.is_some() && copy.exists());

    // After a successful export the waiting action goes on.
    send(&mut app, Msg::Load("other.zip".into()));
    send(&mut app, Msg::Answer(Save));
    send(&mut app, Msg::Saved(Ok(Some("COM1.zip".into()))));
    assert!(app.unsaved.is_none() && app.ask.is_none() && !copy.exists());
    assert_eq!(app.busy, Some("Анализ записи…"));
    send(&mut app, Msg::Loaded(Ok(Some(demo()))));
    assert_eq!(app.data.as_ref().unwrap().name, "Другой файл");

    // Giving up is explicit and removes the copy as well.
    let (msg, copy) = recorded(dir.path(), "COM2");
    send(&mut app, msg);
    send(&mut app, Msg::Saved(Ok(None)));
    send(&mut app, Msg::Load("other.zip".into()));
    send(&mut app, Msg::Answer(Discard));
    assert!(app.busy.is_some() && app.unsaved.is_none() && !copy.exists());
}

#[test]
fn closing_stops_the_recording_first_and_then_asks() {
    let exits = |app: &mut App| app.update(Msg::Close).units() > 0;
    let mut app = App::default();
    assert!(exits(&mut app), "Nothing to lose");

    ready_to_record(&mut app);
    send(&mut app, Msg::Input(input::Action::Start));
    assert!(app.capturing());
    // Closed before any data arrived. The port is released, then the app exits.
    assert!(!exits(&mut app));
    assert!(app.input.as_ref().unwrap().stopping() && app.capturing());
    assert!(
        !exits(&mut app),
        "An impatient second click must not cut the stop"
    );
    let task = app.update(Msg::Captured(Err("Нет принятых байтов".into())));
    assert!(task.units() > 0);

    let dir = tempfile::tempdir().unwrap();
    let mut app = App::default();
    ready_to_record(&mut app);
    send(&mut app, Msg::Input(input::Action::Start));
    assert!(!exits(&mut app));
    let (msg, copy) = recorded(dir.path(), "COM8");
    send(&mut app, msg);
    assert!(app.busy.is_none() && matches!(app.ask.as_deref(), Some(Msg::Close)));
    render(&app, "question-close");
    // Closed once more while the save dialog is open, then the dialog is cancelled.
    send(&mut app, Msg::Answer(keep::Answer::Save));
    assert!(!exits(&mut app));
    send(&mut app, Msg::Saved(Ok(None)));
    assert!(app.ask.is_some() && copy.exists());
    send(&mut app, Msg::Answer(keep::Answer::Save));
    let task = app.update(Msg::Saved(Ok(Some("COM8.zip".into()))));
    assert!(task.units() > 0 && !copy.exists());
}

#[test]
fn a_recording_left_by_a_crash_is_offered_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    assert!(keep::recover(&dir.path().join("missing")).is_none());
    let (msg, copy) = recorded(dir.path(), "COM5");
    assert!(keep::recover(dir.path()).is_none(), "Still in use");
    let Msg::Captured(Ok(original)) = msg else {
        unreachable!()
    };
    let chunks = original.data.session.chunks.clone();
    drop(original);
    // An empty newer copy and a damaged one do not hide it.
    let empty = dir.path().join("recording-Z.part");
    let settings = serial_diagnostics::Settings::new(Origin::Serial);
    drop(serial_diagnostics::Backup::create(&empty, &settings).unwrap());
    std::fs::write(dir.path().join("recording-Y.part"), "damaged").unwrap();

    let (mut app, _) = App::start(None, Some(dir.path().into()));
    assert!(app.busy.is_some());
    let found = keep::recover(dir.path()).unwrap();
    assert!(!empty.exists());
    let bytes = |chunks: &[serial_diagnostics::Chunk]| -> Vec<Vec<u8>> {
        chunks.iter().map(|c| c.bytes.clone()).collect()
    };
    assert_eq!(bytes(&found.data.session.chunks), bytes(&chunks));
    assert_eq!(keep::file_name(&found.data)[..12], *"serial-COM5-");
    send(&mut app, Msg::Recovered(Some(found)));
    assert!(app.unsaved_here() && app.notice.as_ref().unwrap().is_err());
    render(&app, "recovered");
    send(&mut app, Msg::Export);
    send(&mut app, Msg::Saved(Ok(Some("COM5.zip".into()))));
    assert!(!copy.exists() && app.unsaved.is_none());
    // Without a leftover the start is as usual.
    let (mut app, _) = App::start(None, Some(dir.path().into()));
    send(&mut app, Msg::Recovered(None));
    assert!(app.mode == Mode::Demo && app.busy.is_none());
}
