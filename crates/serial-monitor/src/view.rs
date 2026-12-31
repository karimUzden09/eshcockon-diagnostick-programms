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
pub const PANEL: Color = color!(0x121e2d);
pub const RAISED: Color = color!(0x1a2a3e);
pub const DIM: Color = color!(0x152436);
pub const DARK: Color = color!(0x072721);
pub const GOLD: Color = color!(0xffc767);
pub const ROW: f32 = 34.;
pub const TABS: f32 = 38.;
const LIVE_ROW: f32 = 69.;

pub type Item<'a> = Element<'a, Msg>;

#[cfg(target_os = "windows")]
const FONT: Font = Font::with_name("Segoe UI");
#[cfg(target_os = "macos")]
const FONT: Font = Font::with_name("Helvetica Neue");
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const FONT: Font = Font::DEFAULT;

pub fn txt<'a>(s: impl Into<String>, size: u32, ink: Color) -> widget::Text<'a> {
    text(s.into())
        .font(FONT)
        .size(size)
        .color(ink)
        .shaping(text::Shaping::Advanced)
}
pub fn bold<'a>(s: impl Into<String>, size: u32, ink: Color) -> widget::Text<'a> {
    txt(s, size, ink).font(Font {
        weight: Weight::Bold,
        ..FONT
    })
}
pub fn mono<'a>(s: impl Into<String>, size: u32, ink: Color) -> widget::Text<'a> {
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
pub fn panel(_: &Theme) -> container::Style {
    surface(PANEL, EDGE, 10.)
}

pub fn short(value: &str, limit: usize) -> String {
    let mut chars = value.chars().map(|c| if c.is_control() { ' ' } else { c });
    let mut result = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

pub fn chip<'a>(s: &str, tint: Color) -> Item<'a> {
    container(bold(s, 12, tint))
        .padding([4, 8])
        .style(move |_| surface(Color { a: 0.11, ..tint }, Color::TRANSPARENT, 5.))
        .into()
}

pub fn btn<'a>(s: &str, action: Option<Msg>, bg: Color, ink: Color) -> Item<'a> {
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
pub fn line<'a>() -> Item<'a> {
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
    pub(super) fn compact(&self) -> bool {
        self.size.width < 1020.
    }
    pub(super) fn small(&self) -> bool {
        self.size.height < 640.
    }
    pub(super) fn rows(&self) -> usize {
        let row_height = if self.mode == Mode::Analyze {
            ROW
        } else {
            LIVE_ROW
        };
        let reserved = match (self.mode, self.small()) {
            (Mode::Analyze, true) => 302.,
            (Mode::Analyze, false) => 378.,
            (_, true) => 269.,
            (_, false) => 336.,
        };
        let tabs = match &self.data {
            Some(d) if self.mode == Mode::Analyze && !d.analysis.counters.is_empty() => {
                TABS + if self.small() { 8. } else { 14. }
            }
            _ => 0.,
        };
        ((self.size.height - reserved - tabs) / row_height)
            .floor()
            .max(2.) as usize
    }
    fn top(&self) -> Item<'_> {
        let ready = self.busy.is_none() && !self.capturing() && self.ask.is_none();
        let tab = |label: &str, mode| {
            let active = mode == self.mode;
            btn(
                label,
                ready.then_some(Msg::Mode(mode)),
                if active { SELECT } else { Color::TRANSPARENT },
                if active { RX } else { MUTED },
            )
        };
        let narrow = self.compact();
        let mut header = row![
            canvas(chart::Mark).width(32).height(32),
            bold("Serial Monitor", if narrow { 17 } else { 20 }, INK),
            space().width(Fill),
            tab(
                if narrow {
                    "Живое демо"
                } else {
                    "Живая демонстрация"
                },
                Mode::Demo
            ),
            tab(
                if narrow {
                    "Запись"
                } else {
                    "Запись с порта"
                },
                Mode::Capture
            ),
            tab("Анализ записи", Mode::Analyze),
            space().width(Fill)
        ]
        .align_y(Center)
        .spacing(if narrow { 4 } else { 10 });
        if self.mode == Mode::Analyze {
            header = header.push(btn(
                if narrow {
                    "Открыть"
                } else {
                    "Открыть файл"
                },
                ready.then_some(Msg::Browse),
                RAISED,
                INK,
            ));
        }
        if self.mode != Mode::Capture {
            header = header.push(btn(
                if narrow {
                    "В ZIP"
                } else {
                    "Сохранить ZIP"
                },
                (ready && self.current().is_some()).then_some(Msg::Export),
                RX,
                DARK,
            ));
        }
        container(header)
            .center_y(if self.small() { 52 } else { 64 })
            .padding([0, if narrow { 12 } else { 20 }])
            .width(Fill)
            .style(|_| surface(PANEL, EDGE, 0.))
            .into()
    }
    fn live_bar<'a>(&'a self, data: &'a Data) -> Item<'a> {
        use live::Action::*;
        let compact = self.compact();
        let mut content = widget::Row::new()
            .align_y(Center)
            .spacing(if compact { 6 } else { 10 });
        if let Some(form) = &self.input {
            let left = form
                .seconds
                .saturating_sub(form.started.unwrap().elapsed().as_secs());
            content = content
                .push(chip(
                    if form.stopping() {
                        "Остановка…"
                    } else {
                        "Идёт запись"
                    },
                    BAD,
                ))
                .push(bold(
                    short(&data.name, if compact { 13 } else { 28 }),
                    15,
                    INK,
                ))
                .push(txt(format!("Осталось {left} с"), 13, MUTED))
                .push(space().width(Fill))
                .push(btn(
                    "Завершить запись",
                    (!form.stopping()).then_some(Msg::Input(input::Action::Stop)),
                    RAISED,
                    BAD,
                ));
        } else {
            let d = &self.demo;
            let source = if d.playing {
                "Идёт обмен"
            } else {
                "Пауза"
            };
            let profile = |p: char| {
                btn(
                    &p.to_string(),
                    Some(Msg::Demo(Restart(p))),
                    if d.profile == p { SELECT } else { DIM },
                    if d.profile == p { TX } else { MUTED },
                )
            };
            let fault = d.link.fault_armed;
            content = content.push(chip(source, if d.playing { RX } else { GOLD }));
            if !compact {
                content = content.push(bold("ЭЛЕС-320", 16, INK));
            }
            content = content
                .push(txt("Профиль", 13, MUTED))
                .push(row![profile('A'), profile('B')].spacing(3))
                .push(space().width(Fill))
                .push(btn(
                    if d.playing {
                        "Пауза"
                    } else {
                        "Продолжить"
                    },
                    Some(Msg::Demo(Toggle)),
                    RX,
                    DARK,
                ))
                .push(btn(
                    if compact {
                        "Шаг"
                    } else {
                        "Один пакет"
                    },
                    Some(Msg::Demo(Next)),
                    RAISED,
                    INK,
                ))
                .push(btn(
                    if fault {
                        "Отменить сбой"
                    } else {
                        "Сбой CRC"
                    },
                    Some(Msg::Demo(Fault)),
                    RAISED,
                    GOLD,
                ))
                .push(btn(
                    "Заново",
                    Some(Msg::Demo(Restart(d.profile))),
                    RAISED,
                    INK,
                ));
        }
        let mut body = column![content].spacing(10);
        if !self.small() {
            let hint = if self.capturing() {
                if data.analysis.frames.is_empty() && data.analysis.bytes > 0 {
                    "Поступают байты. Ждём полный пакет."
                } else if data.analysis.bytes == 0 {
                    "Ждём первые байты. Монитор слушает вход и ничего не отправляет."
                } else {
                    "Выберите пакет для разбора. Запись продолжится."
                }
            } else if self.demo.link.fault_armed {
                "Ближайший ответ с показаниями придёт с ошибкой CRC."
            } else if self.demo.playing {
                "Компьютер запрашивает данные. Эмулятор присылает показания и счётчики."
            } else {
                "Выберите строку в расшифровке, чтобы подсветить её байты."
            };
            let a = &data.analysis;
            body = body.push(
                row![
                    txt(hint, 13, MUTED),
                    space().width(Fill),
                    bold(format!("{} TX", a.tx), 13, TX),
                    bold(format!("{} RX", a.rx), 13, RX),
                    bold(format!("{} Б", a.bytes), 13, INK),
                    bold(
                        format!("Ошибок  {}", a.errors()),
                        13,
                        if a.errors() == 0 { MUTED } else { BAD }
                    )
                ]
                .align_y(Center)
                .spacing(14),
            );
        }
        container(body)
            .center_y(if self.small() { 59 } else { 85 })
            .padding([0, 14])
            .width(Fill)
            .style(panel)
            .into()
    }
    fn overview<'a>(&'a self, data: &'a Data) -> Item<'a> {
        let a = &data.analysis;
        let s = &data.session.settings;
        let status = if a.errors() + a.mismatches > 0 {
            BAD
        } else if a.bytes == 0 && !a.counters.is_empty() {
            RX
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
        let mut content = row![source].spacing(14).align_y(Center);
        if self.unsaved_here() {
            content = content.push(chip("Не сохранено", GOLD));
        }
        content = content.push(space().width(Fill));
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
        let live = self.mode != Mode::Analyze;
        let height = if live { LIVE_ROW } else { ROW };
        let page = self.selected / rows * rows;
        let start = if live && self.follow {
            count.saturating_sub(rows)
        } else if live {
            page.min(count.saturating_sub(rows))
        } else {
            page
        };
        let end = (start + rows).min(count);
        let mut list = column![container(controls).padding([10, 12])];
        if !live {
            list = list.push(
                container(self.columns(None))
                    .padding([0, 14])
                    .center_y(32)
                    .width(Fill)
                    .style(|_| container::Style::default().background(DIM)),
            );
        }
        for i in start..end {
            let record = self.matches[i];
            let r = &data.analysis.frames[record];
            let entry = if live {
                let (dir, color) = direction(r);
                let (status, tint) = signal(r);
                let explanation = serial_diagnostics::explain(r, &data.session.settings);
                let source = match r.direction {
                    Direction::Tx => "ПК → ЭЛЕС-320",
                    Direction::Rx => "ЭЛЕС-320 → ПК",
                    Direction::Unknown => "Вход",
                };
                let limit = if self.compact() { 13 } else { 17 };
                let tail = if r.bytes.len() > limit { " …" } else { "" };
                let title = if self.compact() {
                    &r.label
                } else {
                    &explanation.title
                };
                let packet = column![
                    row![
                        bold(format!("{source}   {dir}"), 12, color),
                        mono(r.at_us.map(elapsed).unwrap_or_default(), 12, MUTED),
                        space().width(Fill),
                        bold(status, 12, tint)
                    ]
                    .spacing(10)
                    .align_y(Center),
                    row![
                        bold(title, 14, INK),
                        space().width(Fill),
                        txt(
                            if r.direction == Direction::Tx {
                                explanation
                                    .fields
                                    .get(1)
                                    .map_or_else(String::new, |f| format!("{} входов", f.value))
                            } else {
                                explanation
                                    .fields
                                    .first()
                                    .map_or_else(String::new, |f| f.value.clone())
                            },
                            14,
                            color
                        )
                    ]
                    .align_y(Center),
                    mono(
                        format!("{}{tail}", hex(&r.bytes[..limit.min(r.bytes.len())])),
                        12,
                        MUTED
                    )
                ]
                .spacing(3);
                Element::from(container(packet).width(Fill))
            } else {
                self.columns(Some((record, r)))
            };
            let chosen = i == self.selected;
            let bar = container(space()).height(height).width(3).style(move |_| {
                container::Style::default().background(if chosen { TX } else { Color::TRANSPARENT })
            });
            let cells = row![bar, space().width(11), entry, space().width(14)].align_y(Center);
            list = list.push(
                button(cells)
                    .height(height)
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
            let empty = if self.capturing() && data.analysis.frames.is_empty() {
                "Ждём первый полный пакет…"
            } else if data.analysis.frames.is_empty() {
                "В записи нет кадров"
            } else if self.filter == Filter::Issues && self.search.is_empty() {
                "Ошибок пока нет"
            } else {
                "Ничего не найдено"
            };
            let mut message = column![txt(empty, 15, MUTED)].spacing(12).align_x(Center);
            if !data.analysis.frames.is_empty() {
                message = message.push(btn("Сбросить фильтры", Some(Msg::Clear), RAISED, INK));
            }
            list = list.push(container(message).center(Fill));
        } else {
            list = list.push(space().height(Fill));
        }
        let mut nav = row![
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
        ]
        .spacing(6)
        .align_y(Center);
        if self.capturing() && !self.follow {
            nav = nav.push(btn("К новым", Some(Msg::Follow), SELECT, RX));
        }
        nav = nav
            .push(btn(
                "Назад",
                (start > 0).then_some(Msg::Select(start.saturating_sub(1))),
                DIM,
                INK,
            ))
            .push(btn(
                "Далее",
                (end < count).then_some(Msg::Select(end)),
                DIM,
                INK,
            ));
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
            title = format!("Пакет  {:03}", self.matches[self.selected] + 1);
            let (dir, color) = direction(r);
            let (check, tint) = signal(r);
            let who = match (r.direction, r.mismatch) {
                (Direction::Tx, false) => "От компьютера",
                (Direction::Rx, false) => "К компьютеру",
                _ => "Направление неясно",
            };
            let decoded = serial_diagnostics::explain(r, &data.session.settings);
            let mut tags = row![
                chip(dir, color),
                txt(who, 13, color),
                space().width(Fill),
                chip(check, tint)
            ]
            .spacing(7)
            .align_y(Center);
            if !self.compact()
                && let Some(t) = r.at_us
            {
                tags = tags.push(mono(elapsed(t), 12, MUTED));
            }
            body = body
                .spacing(9)
                .push(tags)
                .push(bold(&decoded.title, 19, INK))
                .push(txt(
                    &decoded.message,
                    15,
                    if r.status == Status::Valid { INK } else { BAD },
                ))
                .push(
                    row![
                        bold(format!("Исходные байты  ·  {} Б", r.bytes.len()), 13, MUTED),
                        space().width(Fill),
                        btn("Копировать", Some(Msg::Copy), DIM, TX)
                    ]
                    .align_y(Center),
                );
            let focus = decoded.fields.get(self.field);
            let per_line = if self.compact() { 10 } else { 14 };
            let mut dump = widget::Column::new().spacing(4);
            for (i, chunk) in r.bytes.chunks(per_line).enumerate() {
                let size = if self.compact() { 13 } else { 14 };
                let start = i * per_line;
                let Some(field) =
                    focus.filter(|f| f.wire.end > start && f.wire.start < start + chunk.len())
                else {
                    dump = dump.push(mono(hex(chunk), size, INK));
                    continue;
                };
                let spans = chunk
                    .iter()
                    .enumerate()
                    .map(|(j, b)| {
                        let space = if j + 1 == chunk.len() { "" } else { " " };
                        let span = widget::span::<(), _>(format!("{b:02X}{space}"));
                        if field.wire.contains(&(start + j)) {
                            span.color(DARK).background(RX)
                        } else {
                            span.color(INK)
                        }
                    })
                    .collect::<Vec<_>>();
                dump = dump.push(widget::rich_text(spans).font(Font::MONOSPACE).size(size));
            }
            body = body.push(
                container(dump)
                    .padding(10)
                    .width(Fill)
                    .style(|_| surface(BG, EDGE, 7.)),
            );
            if !decoded.fields.is_empty() {
                if let Some(field) = focus {
                    let raw = field
                        .raw
                        .filter(|n| field.value != n.to_string())
                        .map_or_else(String::new, |n| format!("код {n}  →  "));
                    body = body.push(bold(
                        format!(
                            "{}   ·   {}  →  {raw}{}",
                            field.name,
                            hex(&field.bytes),
                            field.value
                        ),
                        13,
                        RX,
                    ));
                }
                let w = if self.compact() { 89 } else { 111 };
                body = body
                    .push(
                        container(
                            row![
                                bold("Расшифровка", 13, INK).width(Fill),
                                txt("Байты", 12, MUTED).width(w),
                                txt("Значение", 12, MUTED).width(w)
                            ]
                            .spacing(6),
                        )
                        .padding([0, 5]),
                    )
                    .push(line());
                let mut fields = widget::Column::new();
                for (idx, field) in decoded.fields.iter().enumerate() {
                    let selected = idx == self.field;
                    fields = fields.push(
                        button(
                            row![
                                txt(&field.name, 13, INK).width(Fill),
                                mono(hex(&field.bytes), if self.compact() { 12 } else { 13 }, TX)
                                    .width(w),
                                bold(&field.value, 13, RX).width(w)
                            ]
                            .spacing(6)
                            .align_y(Center),
                        )
                        .width(Fill)
                        .padding([5, 5])
                        .style(move |_, status| button::Style {
                            background: Some(
                                if selected {
                                    SELECT
                                } else if status == button::Status::Hovered {
                                    RAISED
                                } else {
                                    Color::TRANSPARENT
                                }
                                .into(),
                            ),
                            border: Border {
                                radius: 4.0.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        })
                        .on_press(Msg::Field(idx)),
                    );
                }
                body = body.push(fields);
                body = body.push(txt(
                    "Нажмите на строку, чтобы подсветить байты в пакете. В таблице экранирование уже снято.",
                    12,
                    MUTED,
                ));
            }
            body = body.push(line()).push(txt(&r.detail, 13, MUTED));
            if let (Some(from), Some(to), Some(seq)) = (r.from, r.to, r.seq) {
                body = body.push(
                    row![
                        mono(format!("0x{from:02X} → 0x{to:02X}"), 13, TX),
                        space().width(Fill),
                        mono(format!("SEQ {seq:02X}"), 13, INK)
                    ]
                    .align_y(Center),
                );
            }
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
            title = "Расшифровка".into();
            body = body.push(txt(
                if self.capturing() {
                    "После получения полного пакета здесь появятся его байты и расшифровка."
                } else {
                    "Выберите запись в таблице."
                },
                14,
                MUTED,
            ));
        }
        if let Some(preview) = self.input.as_ref().and_then(|f| f.preview.as_ref()) {
            let pending = preview.decoder.pending(Direction::Unknown);
            if self.follow && !pending.is_empty() {
                let bytes = &pending[pending.len().saturating_sub(12)..];
                body = column![
                    txt(
                        format!("Получено {} Б вне готовых пакетов", pending.len()),
                        13,
                        GOLD
                    ),
                    mono(hex(bytes), 12, INK),
                    line(),
                    body
                ]
                .spacing(8);
            }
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
            .width((self.size.width * 0.43).clamp(338., 630.))
            .height(Fill)
            .padding(3)
            .into()
    }

    pub(super) fn view(&self) -> Item<'_> {
        let gutter = if self.small() { 8 } else { 14 };
        let mut body = widget::Column::new().spacing(gutter);
        if self.ask.is_some() {
            return column![self.top(), self.question()].into();
        }
        if let Some(form) = &self.input
            && !self.capturing()
        {
            return column![self.top(), scrollable(input_view(form)).height(Fill)].into();
        }
        if let Some(data) = self.current() {
            let overview = if self.mode == Mode::Analyze {
                self.overview(data)
            } else {
                self.live_bar(data)
            };
            body = body.push(overview);
            let analyze = self.mode == Mode::Analyze;
            if let Some(tabs) = analyze.then(|| self.tabs(data)).flatten() {
                body = body.push(tabs);
            }
            body = body.push(match self.sheet.filter(|_| analyze) {
                Some(sheet) => self.counters(&data.analysis.counters[sheet.series], sheet.row),
                None => row![self.table(data), self.inspect(data)]
                    .spacing(gutter)
                    .height(Fill)
                    .into(),
            });
        } else {
            body = body.push(
                container(
                    container(
                        column![
                            bold("Анализ записи", 24, INK),
                            txt(
                                "Перетащите файл в это окно или выберите его на диске.",
                                16,
                                INK
                            ),
                            txt(
                                "Подойдут ZIP сеанса, журнал DOM2000, BIN, RAW или HEX.",
                                14,
                                MUTED
                            ),
                            row![
                                btn("Открыть файл", Some(Msg::Browse), RX, DARK),
                                btn("Перейти к демо", Some(Msg::Mode(Mode::Demo)), RAISED, INK)
                            ]
                            .spacing(9)
                        ]
                        .spacing(16),
                    )
                    .padding(30)
                    .style(panel),
                )
                .center(Fill),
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
            let (hint, state) = match self.mode {
                Mode::Demo => (
                    if self.demo.link.fault_armed {
                        "Сбой в следующих показаниях"
                    } else if !self.demo.playing {
                        "Нажмите «Продолжить» для запуска"
                    } else if self.small() {
                        "Нажмите на пакет для паузы"
                    } else {
                        "Нажмите на пакет для паузы. Время в демо условное."
                    },
                    "Эмулятор   ·   Порт закрыт",
                ),
                Mode::Capture => ("* Направление по адресам пакета", "Пассивная запись"),
                Mode::Analyze => (
                    if self.data.as_ref().is_some_and(|d| d.analysis.inferred > 0) {
                        "* Направление определено по адресам"
                    } else {
                        "Перетащите BIN, HEX, TXT или ZIP в окно"
                    },
                    "Просмотр файла   ·   Порт закрыт",
                ),
            };
            let mut footer = row![txt(hint, 13, MUTED), space().width(Fill)].spacing(12);
            if self.small()
                && self.mode != Mode::Analyze
                && let Some(d) = self.current()
            {
                let a = &d.analysis;
                footer = footer.push(txt(
                    format!(
                        "{} TX   {} RX   {} Б   Ошибок {}",
                        a.tx,
                        a.rx,
                        a.bytes,
                        a.errors()
                    ),
                    13,
                    INK,
                ));
            }
            footer.push(txt(state, 13, MUTED)).into()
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
            bold("Запись с порта", 21, INK)
        ]
        .spacing(14)
        .align_y(Center),
        line(),
        txt("28 800 бод   ·   8N2   ·   Монитор только слушает", 15, TX),
    ]
    .spacing(13);
    let ports = pick_list(form.ports.as_slice(), form.port.as_ref(), |s| {
        Msg::Input(Action::Select(s))
    })
    .placeholder("Выбрать вход")
    .width(Fill);
    let duration = pick_list(input::DURATIONS.as_slice(), Some(form.seconds), |n| {
        Msg::Input(Action::Seconds(n))
    })
    .width(110);
    body=body.push(txt("Подключите отдельный вход с копией данных. Открытие меняет параметры порта. Оставьте порт DOM2000 свободным для штатного опроса.",15,GOLD))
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
        .push(line())
        .push(
            row![
                label("Сигналы порта"),
                checkbox(form.outputs.dtr)
                    .label("DTR")
                    .size(17)
                    .text_size(15)
                    .on_toggle(|v| Msg::Input(Action::Dtr(v))),
                checkbox(form.outputs.rts)
                    .label("RTS")
                    .size(17)
                    .text_size(15)
                    .on_toggle(|v| Msg::Input(Action::Rts(v))),
            ]
            .spacing(18)
            .align_y(Center),
        )
        .push(txt(
            "Включайте, только если переходник питается от порта и без них байты не идут. На адаптере RS-485 сигнал RTS может включить передатчик и помешать линии.",
            14,
            if form.outputs.rts { GOLD } else { MUTED },
        ))
        .push(
            row![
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
    container(container(body).width(610).padding(24).style(panel))
        .padding(18)
        .center_x(Fill)
        .into()
}
