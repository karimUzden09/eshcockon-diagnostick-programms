use super::*;
use iced::{
    Alignment::Center,
    Background, Border, Color, Element, Fill, Font, Length, color,
    font::Weight,
    widget::{self, button, canvas, column, container, row, scrollable, space, text, text_input},
};

pub const BG: Color = color!(0x0b121d);
pub const INK: Color = color!(0xecf3ff);
pub const MUTED: Color = color!(0x99acc2);
pub const EDGE: Color = color!(0x28384c);
pub const TX: Color = color!(0x77baff);
pub const RX: Color = color!(0x52e0c3);
pub const BAD: Color = color!(0xff8a82);
pub const SELECT: Color = color!(0x1d3b54);
const PANEL: Color = color!(0x121e2d);
const RAISED: Color = color!(0x1a2a3e);
const DIM: Color = color!(0x152436);
const DARK: Color = color!(0x072721);
const GOLD: Color = color!(0xffc767);
const ROW: f32 = 34.;

type Item<'a> = Element<'a, Msg>;

#[cfg(target_os = "windows")]
const FONT: Font = Font::with_name("Segoe UI");
#[cfg(target_os = "macos")]
const FONT: Font = Font::with_name("Helvetica Neue");
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const FONT: Font = Font::DEFAULT;

fn txt<'a>(s: impl Into<String>, size: u32, ink: Color) -> widget::Text<'a> {
    text(s.into())
        .font(FONT)
        .size(size)
        .color(ink)
        .shaping(text::Shaping::Advanced)
}
fn bold<'a>(s: impl Into<String>, size: u32, ink: Color) -> widget::Text<'a> {
    txt(s, size, ink).font(Font {
        weight: Weight::Bold,
        ..FONT
    })
}
fn mono<'a>(s: impl Into<String>, size: u32, ink: Color) -> widget::Text<'a> {
    txt(s, size, ink).font(Font::MONOSPACE)
}
fn surface(bg: Color, line: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            radius: radius.into(),
            color: line,
            width: 1.,
        },
        ..Default::default()
    }
}
fn panel(_: &Theme) -> container::Style {
    surface(PANEL, EDGE, 10.)
}

fn short(value: &str, limit: usize) -> String {
    let mut chars = value.chars().map(|c| if c.is_control() { ' ' } else { c });
    let mut result = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

fn chip<'a>(s: &str, tint: Color) -> Item<'a> {
    container(bold(s, 12, tint))
        .padding([4, 8])
        .style(move |_| surface(Color { a: 0.11, ..tint }, Color::TRANSPARENT, 5.))
        .into()
}

fn btn<'a>(s: &str, action: Option<Msg>, bg: Color, ink: Color) -> Item<'a> {
    let ink = if action.is_some() { ink } else { MUTED };
    let bg = if action.is_some() { bg } else { DIM };
    button(bold(s, 13, ink))
        .padding([7, 11])
        .on_press_maybe(action)
        .style(move |_, state| {
            let bg = match state {
                button::Status::Hovered if bg == RX => color!(0x89f1d8),
                button::Status::Hovered => color!(0x273c55),
                button::Status::Pressed if bg == RX => color!(0x3fc5af),
                _ => bg,
            };
            button::Style {
                background: Some(bg.into()),
                border: Border {
                    radius: 6.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
        .into()
}
fn line<'a>() -> Item<'a> {
    container(space())
        .width(Fill)
        .height(1)
        .style(|_| container::Style::default().background(EDGE))
        .into()
}

fn signal(r: &Record) -> (&'static str, Color) {
    match (r.status, r.mismatch) {
        (Status::Valid, true) => ("Конфликт", GOLD),
        (Status::Valid, false) => ("CRC OK", RX),
        (Status::Crc, _) => ("CRC", BAD),
        (Status::Escape, _) => ("Escape", BAD),
        (Status::Partial, _) => ("Обрыв", BAD),
        (Status::Noise, _) => ("Шум", GOLD),
    }
}
fn direction(r: &Record) -> (&'static str, Color) {
    match (r.direction, r.inferred) {
        (Direction::Tx, true) => ("TX*", TX),
        (Direction::Rx, true) => ("RX*", RX),
        (Direction::Tx, false) => ("TX", TX),
        (Direction::Rx, false) => ("RX", RX),
        _ => ("—", MUTED),
    }
}
fn origin(o: Origin) -> &'static str {
    match o {
        Origin::Emulator => "Имитация",
        Origin::Serial => "Порт",
        Origin::Raw => "BIN",
        Origin::Hex => "HEX",
        Origin::Dom2000 => "Журнал DOM2000",
    }
}

impl App {
    fn compact(&self) -> bool {
        self.size.width < 1020.
    }
    fn small(&self) -> bool {
        self.size.height < 640.
    }
    fn rows(&self) -> usize {
        ((self.size.height - if self.small() { 302. } else { 376. }) / ROW)
            .floor()
            .max(3.) as usize
    }
    fn top(&self) -> Item<'_> {
        let ready = self.busy.is_none();
        let demo = |label: &str, p, fault| {
            btn(
                label,
                ready.then_some(Msg::Load(Source::Demo(p, fault))),
                DIM,
                if fault { GOLD } else { INK },
            )
        };
        let mut header = row![
            canvas(chart::Mark).width(32).height(32),
            bold("Serial Monitor", 20, INK),
            space().width(Fill)
        ]
        .align_y(Center)
        .spacing(10);
        if !self.compact() {
            header = header.push(txt("Эмулятор", 13, MUTED));
        }
        header = header
            .push(
                row![
                    demo("Демо A", 'A', false),
                    demo("Демо B", 'B', false),
                    demo("Сбой CRC", 'A', true)
                ]
                .spacing(4),
            )
            .push(btn(
                "Запись",
                ready.then_some(Msg::Input(input::Action::List)),
                RAISED,
                TX,
            ))
            .push(btn(
                if self.compact() {
                    "Открыть"
                } else {
                    "Открыть файл"
                },
                ready.then_some(Msg::Browse),
                RAISED,
                INK,
            ))
            .push(btn(
                if self.compact() {
                    "В ZIP"
                } else {
                    "Сохранить ZIP"
                },
                (ready && self.data.is_some()).then_some(Msg::Export),
                RX,
                DARK,
            ));
        container(header)
            .height(if self.small() { 52 } else { 64 })
            .center_y(if self.small() { 52 } else { 64 })
            .padding([0, 20])
            .width(Fill)
            .style(|_| surface(PANEL, EDGE, 0.))
            .into()
    }
    fn overview<'a>(&'a self, data: &'a Data) -> Item<'a> {
        let a = &data.analysis;
        let s = &data.session.settings;
        let status = if a.errors() + a.mismatches > 0 {
            BAD
        } else if a.tx == 0 || a.rx == 0 || a.noise > 0 || a.inferred > 0 {
            GOLD
        } else {
            RX
        };
        let metric = |v: usize, label: &str, tint| {
            column![
                bold(v.to_string(), if self.small() { 17 } else { 21 }, tint),
                txt(label, 12, MUTED)
            ]
            .spacing(2)
        };
        let mut fields = row![
            metric(a.tx, "TX", TX),
            metric(a.rx, "RX", RX),
            metric(
                a.errors(),
                "Ошибки",
                if a.errors() == 0 { INK } else { BAD }
            )
        ]
        .spacing(if self.compact() { 17 } else { 25 })
        .align_y(Center);
        if !self.compact() {
            fields = fields.push(metric(a.bytes, "Байт", INK));
        }
        let source = column![
            row![
                chip(
                    origin(s.origin),
                    if s.origin == Origin::Emulator { TX } else { RX }
                ),
                bold(
                    short(&data.name, if self.compact() { 23 } else { 38 }),
                    15,
                    INK
                )
            ]
            .spacing(10)
            .align_y(Center),
            row![
                bold(a.quality(), 13, status),
                txt(format!("{} с верной CRC", a.valid), 13, MUTED)
            ]
            .spacing(12)
            .align_y(Center),
        ]
        .spacing(5);
        let mut content = row![source, space().width(Fill)].align_y(Center);
        if !self.small() && !self.compact() {
            let map = column![
                row![
                    txt("Карта кадров", 12, MUTED),
                    space().width(Fill),
                    mono("TX", 11, TX),
                    mono("RX", 11, RX)
                ]
                .spacing(12),
                canvas(chart::Map(self)).width(Fill).height(48)
            ]
            .spacing(4);
            content = content
                .push(container(map).width(Length::FillPortion(12)))
                .push(space().width(28));
        }
        content = content.push(fields);
        container(content)
            .width(Fill)
            .center_y(if self.small() { 65 } else { 96 })
            .padding([0, 16])
            .style(panel)
            .into()
    }

    fn table<'a>(&'a self, data: &'a Data) -> Item<'a> {
        let tab = |label: &str, f| {
            btn(
                label,
                Some(Msg::Filter(f)),
                if f == self.filter {
                    SELECT
                } else {
                    Color::TRANSPARENT
                },
                if f == self.filter { TX } else { MUTED },
            )
        };
        let search = text_input("Поиск по HEX или типу", &self.search)
            .on_input(Msg::Search)
            .size(13)
            .padding(7)
            .style(|_, status| text_input::Style {
                background: BG.into(),
                border: Border {
                    width: 1.,
                    radius: 6.0.into(),
                    color: if matches!(status, text_input::Status::Focused { .. }) {
                        TX
                    } else {
                        EDGE
                    },
                },
                icon: MUTED,
                placeholder: MUTED,
                value: INK,
                selection: SELECT,
            });
        let controls = row![
            tab("Все", Filter::All),
            tab("TX", Filter::Tx),
            tab("RX", Filter::Rx),
            tab("Проблемы", Filter::Issues),
            space().width(4),
            search
        ]
        .spacing(3)
        .align_y(Center);
        let count = self.matches.len();
        let rows = self.rows();
        let start = self.selected / rows * rows;
        let end = (start + rows).min(count);
        let mut list = column![
            container(controls).padding([10, 12]),
            container(self.columns(None))
                .padding([0, 14])
                .center_y(32)
                .width(Fill)
                .style(|_| container::Style::default().background(DIM)),
        ];
        for i in start..end {
            let record = self.matches[i];
            let entry = self.columns(Some((record, &data.analysis.frames[record])));
            let chosen = i == self.selected;
            let bar = container(space()).height(ROW).width(3).style(move |_| {
                container::Style::default().background(if chosen { TX } else { Color::TRANSPARENT })
            });
            let cells = row![bar, space().width(11), entry, space().width(14)].align_y(Center);
            list = list.push(
                button(cells)
                    .height(ROW)
                    .width(Fill)
                    .clip(true)
                    .padding(0)
                    .style(move |_, status| {
                        let bg = if chosen {
                            SELECT
                        } else if status == button::Status::Hovered {
                            RAISED
                        } else if i % 2 == 1 {
                            color!(0x142232)
                        } else {
                            PANEL
                        };
                        button::Style {
                            background: Some(bg.into()),
                            ..Default::default()
                        }
                    })
                    .on_press(Msg::Select(i)),
            );
        }
        if count == 0 {
            let empty = if data.analysis.frames.is_empty() {
                "В записи нет кадров"
            } else {
                "Ничего не найдено"
            };
            list = list.push(
                container(
                    column![
                        txt(empty, 15, MUTED),
                        if data.analysis.frames.is_empty() {
                            btn("Открыть файл", Some(Msg::Browse), RAISED, INK)
                        } else {
                            btn("Сбросить фильтры", Some(Msg::Clear), RAISED, INK)
                        }
                    ]
                    .spacing(12)
                    .align_x(Center),
                )
                .center(Fill),
            );
        } else {
            list = list.push(space().height(Fill));
        }
        let nav = row![
            txt(
                if count == 0 {
                    "0 записей".into()
                } else {
                    format!("{}–{} из {}", start + 1, end, count)
                },
                13,
                MUTED
            ),
            space().width(Fill),
            btn(
                "Назад",
                (start > 0).then_some(Msg::Select(start.saturating_sub(rows))),
                DIM,
                INK
            ),
            btn("Далее", (end < count).then_some(Msg::Select(end)), DIM, INK)
        ]
        .spacing(6)
        .align_y(Center);
        container(list.push(line()).push(container(nav).padding([7, 12])))
            .width(Fill)
            .height(Fill)
            .style(panel)
            .padding(3)
            .into()
    }

    fn columns<'a>(&self, row_data: Option<(usize, &Record)>) -> Item<'a> {
        let compact = self.compact();
        let mut cells = widget::Row::new().align_y(Center).spacing(6);
        if let Some((i, r)) = row_data {
            let (dir, color) = direction(r);
            let (check, c) = signal(r);
            if !compact {
                cells = cells.push(mono(format!("{:03}", i + 1), 12, MUTED).width(53));
            }
            cells = cells
                .push(mono(r.at_us.map(elapsed).unwrap_or_else(|| "—".into()), 13, INK).width(115))
                .push(bold(dir, 13, color).width(45))
                .push(
                    txt(&r.label, 13, INK)
                        .width(Fill)
                        .wrapping(text::Wrapping::None),
                )
                .push(mono(r.bytes.len().to_string(), 13, MUTED).width(41))
                .push(bold(check, 12, c).width(66));
        } else {
            if !compact {
                cells = cells.push(txt("№", 12, MUTED).width(53));
            }
            cells = cells
                .push(txt("Время +", 12, MUTED).width(115))
                .push(txt("Поток", 12, MUTED).width(45))
                .push(txt("Тип блока", 12, MUTED).width(Fill))
                .push(txt("Байт", 12, MUTED).width(41))
                .push(txt("Статус", 12, MUTED).width(66));
        }
        cells.width(Fill).into()
    }

    fn inspect<'a>(&'a self, data: &'a Data) -> Item<'a> {
        let mut body = widget::Column::new().spacing(12);
        let mut title = "Сведения о сеансе".into();
        if self.info {
            let s = &data.session.settings;
            body = body.push(bold(short(&data.name, 180), 16, INK));
            if let Some(profile) = &s.profile {
                body = body.push(txt(format!("Профиль {}", short(profile, 60)), 14, TX));
            }
            if let Some(port) = &s.port {
                body = body.push(txt(format!("Вход {}", short(port, 128)), 14, MUTED));
            }
            if let Some(rate) = s.baud {
                body = body.push(mono(
                    format!(
                        "{}   {}",
                        rate,
                        short(s.format.as_deref().unwrap_or(""), 48)
                    ),
                    14,
                    INK,
                ));
            }
            if let Some(d) = data.analysis.duration_us {
                body = body.push(txt(format!("Длительность  {}", elapsed(d)), 14, MUTED));
            }
            body = body.push(txt(data.analysis.summary(), 14, INK));
            for note in s.notes.iter().take(20) {
                body = body.push(txt(short(note, 500), 14, MUTED));
            }
        } else if let Some(r) = self.record() {
            title = format!("Кадр  {:03}", self.matches[self.selected] + 1);
            let (dir, color) = direction(r);
            let (check, tint) = signal(r);
            let mut tags = row![chip(dir, color), chip(check, tint), space().width(Fill)]
                .spacing(8)
                .align_y(Center);
            if let Some(t) = r.at_us {
                tags = tags.push(mono(elapsed(t), 12, MUTED));
            }
            body = body.push(tags).push(bold(&r.label, 20, INK)).push(txt(
                r.detail.replace(" Б", "\u{a0}Б"),
                14,
                MUTED,
            ));
            if let (Some(from), Some(to), Some(seq)) = (r.from, r.to, r.seq) {
                body = body.push(
                    row![
                        mono(format!("0x{from:02X} → 0x{to:02X}"), 14, TX),
                        space().width(Fill),
                        mono(format!("SEQ {seq:02X}"), 14, INK)
                    ]
                    .align_y(Center),
                );
            }
            body = body.push(line()).push(
                row![
                    bold(format!("HEX   ·   {} Б", r.bytes.len()), 13, INK),
                    space().width(Fill),
                    btn("Копировать", Some(Msg::Copy), DIM, TX)
                ]
                .align_y(Center),
            );
            let mut dump = widget::Column::new().spacing(7);
            for (i, chunk) in r.bytes.chunks(8).enumerate() {
                dump = dump.push(
                    row![
                        mono(format!("{:04X}", i * 8), 12, MUTED).width(43),
                        mono(hex(chunk), 14, INK)
                    ]
                    .align_y(Center),
                );
            }
            body = body.push(
                container(dump)
                    .padding(12)
                    .width(Fill)
                    .style(|_| surface(BG, EDGE, 7.)),
            );
            body = body.push(txt(
                format!(
                    "Смещение  0x{:06X}   ·   Фрагментов  {}",
                    r.offset,
                    r.ranges.len()
                ),
                12,
                MUTED,
            ));
            if data.session.settings.origin == Origin::Dom2000 {
                body = body.push(txt(
                    "В журнале байты уже обработаны программой DOM2000.",
                    13,
                    GOLD,
                ));
            }
        } else {
            title = "Инспектор".into();
            body = body.push(txt("Выберите запись в таблице.", 14, MUTED));
        }
        let heading = row![
            bold(title, 16, INK),
            space().width(Fill),
            btn(
                if self.info {
                    "К кадру"
                } else {
                    "Сеанс"
                },
                Some(Msg::Info),
                RAISED,
                TX
            )
        ]
        .align_y(Center);
        let pane = column![
            container(heading).padding([10, 14]),
            line(),
            scrollable(container(body).width(Fill).padding(15))
                .height(Fill)
                .id("inspector")
        ];
        container(pane)
            .style(panel)
            .width((self.size.width * 0.34).clamp(304., 500.))
            .height(Fill)
            .padding(3)
            .into()
    }

    pub(super) fn view(&self) -> Item<'_> {
        if let Some(form) = &self.input {
            return input_view(form);
        }
        let gutter = if self.small() { 8 } else { 14 };
        let mut body = widget::Column::new().spacing(gutter);
        if let Some(data) = &self.data {
            body = body.push(self.overview(data)).push(
                row![self.table(data), self.inspect(data)]
                    .spacing(gutter)
                    .height(Fill),
            );
        } else {
            body = body.push(
                container(txt("Откройте запись или выберите демонстрацию", 16, MUTED)).center(Fill),
            );
        }
        let status: Item<'_> = if let Some(action) = self.busy {
            txt(action, 13, TX).into()
        } else if let Some(note) = &self.notice {
            let (message, c) = match note {
                Ok(m) => (m, RX),
                Err(m) => (m, BAD),
            };
            button(txt(
                short(message, if self.compact() { 85 } else { 125 }),
                13,
                c,
            ))
            .style(button::text)
            .padding(0)
            .on_press(Msg::Dismiss)
            .into()
        } else {
            let hint = if self.data.as_ref().is_some_and(|d| d.analysis.inferred > 0) {
                "* Направление определено по адресам"
            } else {
                "Перетащите BIN, HEX, TXT или ZIP в окно"
            };
            row![
                txt(hint, 13, MUTED),
                space().width(Fill),
                txt("Автономный просмотр    ·    Порт закрыт", 13, MUTED)
            ]
            .into()
        };
        let page = body.push(container(status).width(Fill).height(21).align_y(Center));
        column![
            self.top(),
            container(page)
                .padding([gutter as u16, if self.small() { 10 } else { 20 }])
                .height(Fill)
                .width(Fill)
        ]
        .into()
    }
}

fn input_view(form: &input::Form) -> Item<'_> {
    use input::Action;
    use widget::{checkbox, pick_list};
    let label = |s: &str| bold(s, 14, MUTED);
    let mut body = column![
        row![
            canvas(chart::Mark).width(32).height(32),
            bold("Запись с выделенного входа", 21, INK)
        ]
        .spacing(14)
        .align_y(Center),
        line(),
        txt("28 800 бод   ·   8N2   ·   DTR и RTS включены", 15, TX),
    ]
    .spacing(16);
    if let Some(start) = form.started {
        let left = form.seconds.saturating_sub(start.elapsed().as_secs());
        body = body
            .push(bold(form.port.as_deref().unwrap_or_default(), 17, INK))
            .push(txt(
                if form.stopping() {
                    "Остановка…".into()
                } else {
                    format!("Приём данных   ·   осталось {left} с")
                },
                16,
                RX,
            ))
            .push(widget::progress_bar(
                0.0..=form.seconds as f32,
                (form.seconds - left) as f32,
            ))
            .push(txt(
                "После остановки выберите, куда сохранить ZIP. Закрытие окна прервёт запись.",
                14,
                MUTED,
            ))
            .push(btn(
                "Завершить запись",
                (!form.stopping()).then_some(Msg::Input(Action::Stop)),
                RAISED,
                INK,
            ));
    } else {
        let ports = pick_list(form.ports.as_slice(), form.port.as_ref(), |s| {
            Msg::Input(Action::Select(s))
        })
        .placeholder("Выбрать вход")
        .width(Fill);
        let duration = pick_list(input::DURATIONS.as_slice(), Some(form.seconds), |n| {
            Msg::Input(Action::Seconds(n))
        })
        .width(110);
        body=body.push(txt("Используйте только отдельный вход с копией данных. Открытие меняет параметры порта. Оставьте порт DOM2000 свободным для штатного опроса.",15,GOLD))
            .push(row![column![label("Порт"),ports].spacing(6).width(Fill),column![label("Секунды"),duration].spacing(6)].spacing(15));
        if let Some(status) = &form.status {
            body = body.push(txt(short(status, 96), 14, GOLD));
        } else if form.ports.is_empty() {
            body = body.push(txt(
                "Входы не найдены. Проверьте подключение и обновите список.",
                14,
                GOLD,
            ));
        }
        body = body
            .push(
                checkbox(form.confirmed)
                    .label("Это выделенный вход, он не используется DOM2000")
                    .size(17)
                    .text_size(15)
                    .on_toggle(|v| Msg::Input(Action::Confirm(v))),
            )
            .push(
                row![
                    btn("Назад", Some(Msg::Input(Action::Back)), RAISED, INK),
                    btn(
                        "Обновить",
                        (!form.loading).then_some(Msg::Input(Action::List)),
                        RAISED,
                        INK
                    ),
                    space().width(Fill),
                    btn(
                        "Начать запись",
                        form.ready().then_some(Msg::Input(Action::Start)),
                        RX,
                        DARK
                    )
                ]
                .spacing(8),
            );
    }
    container(container(body).width(610).padding(25).style(panel))
        .center(Fill)
        .into()
}
