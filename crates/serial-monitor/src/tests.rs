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
    let data = Source::Demo('A', true).read().unwrap();
    serial_diagnostics::save(&path, &data.session, &data.analysis.summary()).unwrap();
    let loaded = Source::Recording(path).read().unwrap();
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
    let data = Source::Recording(file).read().unwrap();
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

#[test]
fn dedicated_input_requires_explicit_confirmation_without_opening_a_port() {
    use input::Action;
    let mut app = App::default();
    send(&mut app, Msg::Resize(MIN));
    send(&mut app, Msg::Input(Action::List)); // The OS list task is not executed in this test.
    send(
        &mut app,
        Msg::Input(Action::Available(Ok(vec!["COM7".into(), "COM8".into()]))),
    );
    send(&mut app, Msg::Input(Action::Select("COM7".into())));
    send(&mut app, Msg::Input(Action::Start));
    assert!(app.input.as_ref().unwrap().started.is_none());
    send(&mut app, Msg::Input(Action::Confirm(true)));
    assert!(app.input.as_ref().unwrap().ready());
    send(&mut app, Msg::Input(Action::Select("COM8".into())));
    assert!(!app.input.as_ref().unwrap().ready());
    render(&app, "input");
    send(&mut app, Msg::Input(Action::Back));
    assert!(app.input.is_none());
}
