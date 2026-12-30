// A small rendering check for Windows. Keep the console visible for startup errors.
use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

struct Probe {
    rows: Vec<(&'static str, &'static str, &'static str)>,
    index: usize,
}

impl Probe {
    fn new() -> Self {
        let rows = include_str!("../../../crates/telemetry/reference/volume.csv")
            .lines()
            .skip(1)
            .map(|line| {
                let mut fields = line.split(',');
                (
                    fields.next().unwrap(),
                    fields.next().unwrap(),
                    fields.next().unwrap(),
                )
            })
            .collect();
        Self { rows, index: 420 }
    }
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (level, a, b) = self.rows[self.index];
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_6()
            .gap_3()
            .bg(rgb(0x0d1d2b))
            .text_color(rgb(0xf1f6fc))
            .child("Эшкакон  /  GPUI  /  Без подключения")
            .child(
                div()
                    .text_xl()
                    .child(format!("Отметка  {} м", level.replace('.', ","))),
            )
            .child(
                div()
                    .text_color(rgb(0x56e1ce))
                    .child(format!("Модель A    {a} м³")),
            )
            .child(
                div()
                    .text_color(rgb(0xf9bd72))
                    .child(format!("Модель B    {b} м³")),
            )
            .child(
                div().flex().gap_3().children(
                    [("−0,1 м", -1isize), ("+0,1 м", 1)]
                        .into_iter()
                        .map(|(label, delta)| {
                            div()
                                .id(label)
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(rgb(0x2a4154))
                                .hover(|el| el.bg(rgb(0x405d73)))
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.index = this
                                        .index
                                        .saturating_add_signed(delta)
                                        .min(this.rows.len() - 1);
                                    cx.notify();
                                }))
                        }),
                ),
            )
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(440.), px(280.)), cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Probe::new()),
        );
        cx.spawn(async move |_| {
            if let Err(error) = opening.await {
                eprintln!("Не удалось открыть окно GPUI. {error:#}");
                std::process::exit(1);
            }
        })
        .detach();
        cx.activate(true);
    });
}
