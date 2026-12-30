#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use iced::widget::canvas::{Frame, Path, Stroke};
use iced::widget::{button, canvas, column, container, row, slider, space, svg, text};
use iced::{
    Alignment, Color, Element, Fill, Font, Pixels, Point, Rectangle, Renderer, Size, Theme, color,
    mouse, theme, window,
};

const WIDTH: u32 = 740;
const HEIGHT: u32 = 510;
const BG: Color = color!(0x0d1d2b);
const FG: Color = color!(0xf1f6fc);
const MUTED: Color = color!(0xadc2d5);
const GRID: Color = color!(0x2a4154);
const SERIES: [(&str, Color); 3] = [
    ("Модель A", color!(0x56e1ce)),
    ("Модель B", color!(0xf9bd72)),
    ("Таблица 2017", color!(0xb2afff)),
];
#[cfg(target_os = "windows")]
const UI_FONT: Font = Font::with_name("Segoe UI");
#[cfg(target_os = "macos")]
const UI_FONT: Font = Font::with_name("Helvetica Neue");
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const UI_FONT: Font = Font::DEFAULT;
const BOLD: Font = Font {
    weight: iced::font::Weight::Bold,
    ..UI_FONT
};
const WATER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="38" height="38" viewBox="0 0 38 38">
<path d="M19 1 C12 11 5 17 5 24 A14 13 0 0 0 33 24 C33 17 26 11 19 1Z" fill="#56e1ce"/>
<path d="M4 23 Q11 17 19 23 T34 23 M5 29 Q12 23 19 29 T33 29" stroke="#0d1d2b" stroke-width="2.6" fill="none"/></svg>"##;

struct Sample {
    level: String,
    volumes: [i32; 3],
}

struct Viewer {
    samples: Vec<Sample>,
    selected: i32,
}

#[derive(Clone, Debug)]
struct Select(i32);

impl Viewer {
    fn new() -> Self {
        // Embed the research data. The viewer does not read external measurements.
        let samples = include_str!("../../../crates/telemetry/reference/volume.csv")
            .lines()
            .skip(1)
            .map(|row| {
                let mut fields = row.split(',');
                let level = fields.next().expect("level").replace('.', ",");
                let volumes =
                    std::array::from_fn(|_| fields.next().expect("column").parse().expect("m³"));
                Sample { level, volumes }
            })
            .collect::<Vec<_>>();
        let selected = samples
            .iter()
            .position(|s| s.level == "1212,0")
            .expect("reference level") as i32;
        Self { samples, selected }
    }

    fn last(&self) -> i32 {
        self.samples.len() as i32 - 1
    }

    fn update(&mut self, Select(i): Select) {
        self.selected = i.clamp(0, self.last());
    }

    fn view(&self) -> Element<'_, Select> {
        let sample = &self.samples[self.selected as usize];
        let header = row![
            svg(svg::Handle::from_memory(WATER)).width(34).height(34),
            column![
                text("Эшкакон").size(14).color(MUTED),
                text("Объём водохранилища").font(BOLD).size(22),
            ],
            space::horizontal(),
            text("Без подключения").size(14).color(MUTED),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let values = row(SERIES.iter().enumerate().map(|(i, &(name, color))| {
            column![
                text(name).color(color).size(15).font(BOLD),
                text(format!("{} м³", grouped(sample.volumes[i]))).size(21),
            ]
            .width(Fill)
            .spacing(3)
            .into()
        }));
        let control = row![
            text(format!("Отметка  {} м", sample.level))
                .font(BOLD)
                .size(18),
            space::horizontal(),
            text(format!(
                "Разница A − B   {} м³",
                grouped(sample.volumes[0] - sample.volumes[1])
            ))
            .color(MUTED)
            .size(15),
        ]
        .align_y(Alignment::Center);
        let steps = row![
            button("−0,1 м")
                .style(step_style)
                .on_press_maybe((self.selected > 0).then_some(Select(self.selected - 1))),
            slider(0..=self.last(), self.selected, Select).style(|theme, status| {
                let mut style = slider::default(theme, status);
                let accent = SERIES[0].1;
                style.rail.backgrounds = (accent.into(), GRID.into());
                style.handle.background = match status {
                    slider::Status::Active => accent.into(),
                    _ => FG.into(),
                };
                style
            }),
            button("+0,1 м")
                .style(step_style)
                .on_press_maybe((self.selected < self.last()).then_some(Select(self.selected + 1))),
        ]
        .align_y(Alignment::Center)
        .spacing(16);
        container(
            column![
                header,
                values,
                canvas(self).width(Fill).height(Fill),
                control,
                steps
            ]
            .spacing(16),
        )
        .padding([20, 26])
        .into()
    }
}

fn step_style(theme: &Theme, status: button::Status) -> button::Style {
    let fill = match status {
        button::Status::Hovered => color!(0x405d73),
        button::Status::Pressed => color!(0x36536b),
        _ => GRID,
    };
    button::Style {
        background: Some(fill.into()),
        text_color: if status == button::Status::Disabled {
            MUTED
        } else {
            FG
        },
        ..button::secondary(theme, status)
    }
}

fn grouped(value: i32) -> String {
    let n = value.unsigned_abs();
    let mut result = n.to_string();
    for at in (1..result.len()).rev().skip(2).step_by(3) {
        result.insert(at, ' ');
    }
    if value < 0 {
        result.insert(0, '−');
    }
    result
}

impl canvas::Program<Select> for Viewer {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let left = 32.;
        let right = bounds.width - 22.;
        let bottom = bounds.height - 28.;
        let x = |i: usize| left + (right - left) * i as f32 / self.last() as f32;
        let y = |volume: i32| bottom - (bottom - 26.) * volume as f32 / 10_500_000.;
        let line = |color, width| Stroke::default().with_color(color).with_width(width);
        let label = |content, x, y| canvas::Text {
            content,
            position: Point::new(x, y),
            size: Pixels(13.),
            color: MUTED,
            align_y: iced::alignment::Vertical::Center,
            ..Default::default()
        };
        frame.fill_text(label("млн м³".into(), 0., 10.));
        for tick in (0..=10).step_by(2) {
            let h = y(tick * 1_000_000);
            frame.stroke(
                &Path::line(Point::new(left, h), Point::new(right, h)),
                line(GRID, 1.),
            );
            frame.fill_text(label(tick.to_string(), 0., h));
        }
        for i in [0, 100, 200, 300, self.last() as usize] {
            let level = self.samples[i].level.trim_end_matches(",0");
            let label = if i == self.last() as usize {
                format!("{level} м")
            } else {
                level.into()
            };
            frame.fill_text(canvas::Text {
                content: label,
                position: Point::new(x(i), bottom + 9.),
                color: MUTED,
                size: Pixels(13.),
                align_x: text::Alignment::Center,
                ..Default::default()
            });
        }
        let cursor = self.selected as usize;
        frame.stroke(
            &Path::line(Point::new(x(cursor), 18.), Point::new(x(cursor), bottom)),
            line(MUTED, 1.),
        );
        for (index, &(_, color)) in SERIES.iter().enumerate() {
            let point = |i: usize| Point::new(x(i), y(self.samples[i].volumes[index]));
            let curve = Path::new(|path| {
                path.move_to(point(0));
                for i in 1..self.samples.len() {
                    path.line_to(point(i));
                }
            });
            frame.stroke(&curve, line(color, 2.4));
            frame.fill(&Path::circle(point(cursor), 5.), color);
            frame.fill(&Path::circle(point(cursor), 2.5), BG);
        }
        vec![frame.into_geometry()]
    }
}

fn main() -> iced::Result {
    iced::application(Viewer::new, Viewer::update, Viewer::view)
        .title("DOM2000  /  Сравнение расчётов")
        .default_font(UI_FONT)
        .theme(Theme::Dark)
        .style(|_, _| theme::Style {
            background_color: BG,
            text_color: FG,
        })
        .window(window::Settings {
            size: Size::new(WIDTH as f32, HEIGHT as f32),
            min_size: Some(Size::new(590., 410.)),
            ..Default::default()
        })
        .centered()
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_runtime::{
        UserInterface,
        core::renderer::{Headless, Style},
    };

    #[test]
    fn known_levels_and_endpoints() {
        let mut app = Viewer::new();
        assert_eq!(app.samples.len(), 431);
        assert_eq!(app.selected, 420);
        assert_eq!(app.samples[420].volumes, [10_093_890, 8_273_941, 7_900_000]);
        for i in 0..=app.last() {
            app.update(Select(i));
            assert_eq!(
                app.samples[app.selected as usize].level,
                format!("{},{}", 1170 + i / 10, i % 10)
            );
        }
        app.update(Select(-1));
        assert_eq!(app.selected, 0);
        app.update(Select(431));
        assert_eq!(app.selected, 430);
        assert_eq!(app.samples[430].volumes, [10_093_890, 8_273_941, 8_540_000]);
        assert_eq!(grouped(1_819_949), "1 819 949");
        assert_eq!(grouped(-12_345), "−12 345");
    }

    #[test]
    fn draw_without_window() {
        let app = Viewer::new();
        let mut renderer = Renderer::new(UI_FONT, Pixels(16.));
        let size = Size::new(WIDTH as f32, HEIGHT as f32);
        let mut ui = UserInterface::build(app.view(), size, Default::default(), &mut renderer);
        let _ = ui.update(
            &[iced::Event::Window(window::Event::RedrawRequested(
                iced::time::Instant::now(),
            ))],
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut iced_runtime::core::clipboard::Null,
            &mut vec![],
        );
        ui.draw(
            &mut renderer,
            &Theme::Dark,
            &Style { text_color: FG },
            mouse::Cursor::Unavailable,
        );
        let pixels = renderer.screenshot(Size::new(WIDTH, HEIGHT), 1., BG);
        assert_eq!(pixels.len(), (WIDTH * HEIGHT * 4) as usize);
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .contains(&[0x56, 0xe1, 0xce, 0xff])
        );
        if let Some(path) = std::env::var_os("UI_PREVIEW") {
            let mut encoder =
                png::Encoder::new(std::fs::File::create(path).unwrap(), WIDTH, HEIGHT);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
    }

    #[test]
    fn mouse_input_changes_the_level() {
        let app = Viewer::new();
        let mut renderer = Renderer::new(UI_FONT, Pixels(16.));
        let mut ui = UserInterface::build(
            app.view(),
            Size::new(WIDTH as f32, HEIGHT as f32),
            Default::default(),
            &mut renderer,
        );
        let click = [
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ];
        let mut click_at = |x| {
            let mut messages = vec![];
            let _ = ui.update(
                &click,
                mouse::Cursor::Available(Point::new(x, 475.)),
                &mut renderer,
                &mut iced_runtime::core::clipboard::Null,
                &mut messages,
            );
            messages.last().expect("click should produce a selection").0
        };
        assert_eq!(click_at(52.), 419);
        assert_eq!(click_at(685.), 421);
        assert!((211..=219).contains(&click_at(370.)));
    }
}
