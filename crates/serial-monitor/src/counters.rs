//! Hourly volumes from the counter rows of a DOM2000 journal. The rows are
//! text without packets, so they have their own table and no byte view.
use super::{App, Data, Msg, view::*};
use iced::{
    Alignment::Center,
    Fill,
    widget::{self, column, container, row, scrollable, space},
};
use serial_diagnostics::{Series, Unit, amount};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Packets,
    Series(usize),
    Row(usize),
}

/// Open series and selected hour. None shows packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sheet {
    pub series: usize,
    pub row: usize,
}

impl Sheet {
    /// Open counters at once if a journal contains nothing else.
    pub fn initial(data: &Data) -> Option<Self> {
        let a = &data.analysis;
        (a.frames.is_empty() && !a.counters.is_empty()).then_some(Self { series: 0, row: 0 })
    }
}

impl App {
    pub(super) fn show_counters(&mut self, action: Action) {
        let Some(data) = self.data.as_ref() else {
            return;
        };
        let counters = &data.analysis.counters;
        match action {
            Action::Packets => self.sheet = None,
            Action::Series(series) if series < counters.len() => {
                self.sheet = Some(Sheet { series, row: 0 })
            }
            Action::Row(row) => {
                if let Some(sheet) = &mut self.sheet
                    && row < counters[sheet.series].hours.len()
                {
                    sheet.row = row;
                }
            }
            Action::Series(_) => {}
        }
        self.info = false;
    }

    pub(super) fn move_counters(&mut self, delta: isize) -> bool {
        let (Some(sheet), Some(data)) = (&mut self.sheet, &self.data) else {
            return false;
        };
        let last = data.analysis.counters[sheet.series]
            .hours
            .len()
            .saturating_sub(1);
        sheet.row = sheet.row.saturating_add_signed(delta).min(last);
        true
    }

    /// Only journals with counters need the extra line of tabs.
    pub(super) fn tabs<'a>(&self, data: &'a Data) -> Option<Item<'a>> {
        let a = &data.analysis;
        if a.counters.is_empty() {
            return None;
        }
        let tab = |label: String, active: bool, action| {
            btn(
                &label,
                Some(Msg::Counters(action)),
                if active { SELECT } else { PANEL },
                if active { TX } else { MUTED },
            )
        };
        let mut tabs = row![tab(
            format!("Пакеты  ·  {}", a.frames.len()),
            self.sheet.is_none(),
            Action::Packets
        )]
        .spacing(6);
        for (i, s) in a.counters.iter().enumerate() {
            let label = format!("Счётчики  ·  {}  ·  {}", short(&s.station, 18), s.source);
            let active = self.sheet.is_some_and(|sheet| sheet.series == i);
            tabs = tabs.push(tab(label, active, Action::Series(i)));
        }
        Some(
            scrollable(tabs)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(3).scroller_width(3),
                ))
                .height(TABS)
                .into(),
        )
    }

    pub(super) fn counters<'a>(&self, s: &'a Series, selected: usize) -> Item<'a> {
        let gutter = if self.small() { 8 } else { 14 };
        row![self.hours(s, selected), self.totals(s, selected)]
            .spacing(gutter)
            .height(Fill)
            .into()
    }

    fn hours<'a>(&self, s: &'a Series, selected: usize) -> Item<'a> {
        let rows = self.rows();
        let start = selected / rows * rows;
        let end = (start + rows).min(s.hours.len());
        let (when, size) = if self.compact() { (150, 12) } else { (180, 13) };
        let mut head = row![txt("Час", 12, MUTED).width(when)].spacing(6);
        for i in 1..=4 {
            head = head.push(txt(format!("R{i}, м³"), 12, MUTED).width(Fill));
        }
        let mut list = column![
            container(txt("Объём за час по показаниям счётчиков", 14, INK)).padding([12, 14]),
            container(head)
                .padding([0, 14])
                .center_y(32)
                .width(Fill)
                .style(|_| container::Style::default().background(DIM))
        ];
        for (i, hour) in s.hours.iter().enumerate().take(end).skip(start) {
            let (label, ink) = if hour.again {
                (format!("{}*", hour.label()), GOLD)
            } else {
                (hour.label(), INK)
            };
            let mut cells = row![
                mono(label, size, ink)
                    .width(when)
                    .wrapping(widget::text::Wrapping::None)
            ]
            .spacing(6)
            .align_y(Center);
            for volume in hour.volumes {
                let ink = if volume.is_some() { RX } else { MUTED };
                cells = cells.push(mono(amount(volume, s.places()), size, ink).width(Fill));
            }
            let chosen = i == selected;
            list = list.push(
                widget::button(container(cells).center_y(Fill))
                    .height(ROW)
                    .width(Fill)
                    .padding([0, 14])
                    .style(move |_, status| {
                        let bg = if chosen {
                            SELECT
                        } else if status == widget::button::Status::Hovered {
                            RAISED
                        } else {
                            PANEL
                        };
                        widget::button::Style {
                            background: Some(bg.into()),
                            ..Default::default()
                        }
                    })
                    .on_press(Msg::Counters(Action::Row(i))),
            );
        }
        if s.hours.is_empty() {
            list = list.push(
                container(txt(
                    "Меньше часа показаний. Объём за час не посчитать.",
                    15,
                    MUTED,
                ))
                .center(Fill),
            );
        } else {
            list = list.push(space().height(Fill));
        }
        let page = |label: &str, target: Option<usize>| {
            btn(
                label,
                target.map(|i| Msg::Counters(Action::Row(i))),
                DIM,
                INK,
            )
        };
        let nav = row![
            txt(
                format!("{}–{} из {}", (start + 1).min(end), end, s.hours.len()),
                13,
                MUTED
            ),
            space().width(Fill),
            page("Назад", start.checked_sub(rows)),
            page("Далее", (end < s.hours.len()).then_some(end)),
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

    fn totals<'a>(&self, s: &'a Series, selected: usize) -> Item<'a> {
        let (kind, note) = match s.unit {
            Unit::Volume => (
                "Кубометры из журнала",
                "DOM2000 уже пересчитала и округлила эти показания до целых. Объём за час может отличаться от ведомости на 1 м³.",
            ),
            Unit::Raw => (
                "Числа контроллера",
                "Объём посчитан по сохранённым коэффициентам профиля B. Если на объекте они другие, объёмы изменятся.",
            ),
        };
        let mut body = column![
            bold(short(&s.station, 40), 19, INK),
            row![chip(kind, TX), txt(&s.source, 13, MUTED)]
                .spacing(9)
                .align_y(Center),
            txt(s.period(), 14, INK),
            txt(format!("Записей  {}", s.records), 14, MUTED),
            line(),
        ]
        .spacing(9);
        for i in 0..4 {
            let facts = row![
                txt("Прирост", 13, MUTED),
                bold(format!("{} м³", amount(s.total[i], s.places())), 14, RX),
                space().width(Fill)
            ]
            .spacing(8)
            .align_y(Center);
            let faults = (s.resets[i] + s.jumps[i] > 0).then(|| {
                bold(
                    format!("Сбросов {}   ·   Скачков {}", s.resets[i], s.jumps[i]),
                    13,
                    BAD,
                )
            });
            body = body.push(
                column![
                    bold(format!("R{}   {}", i + 1, short(&s.names[i], 24)), 14, INK),
                    mono(
                        format!("{}  →  {}", amount(s.first[i], 0), amount(s.last[i], 0)),
                        13,
                        MUTED
                    ),
                    facts
                ]
                .push(faults)
                .spacing(3),
            );
        }
        body = body.push(line());
        let hour = s.hours.get(selected);
        if hour.is_some_and(|h| h.volumes.contains(&None)) {
            body = body.push(txt(
                "Прочерк в этом часе: нет показаний у границы часа, счётчик уменьшился или вырос быстрее возможного.",
                13,
                GOLD,
            ));
        }
        if hour.is_some_and(|h| h.again) {
            body = body.push(txt(
                "* Такой час уже есть выше: часы переводили назад. Сверьте обе строки с журналом.",
                13,
                GOLD,
            ));
        }
        if s.resets.iter().chain(&s.jumps).any(|n| *n > 0) {
            body = body.push(txt(
                "Прирост посчитан без сбросов и скачков, поэтому может быть меньше настоящего.",
                13,
                GOLD,
            ));
        }
        if s.repeated > 0 {
            body = body.push(txt(
                format!(
                    "Журналы пересекаются. Повторных записей пропущено: {}",
                    s.repeated
                ),
                13,
                GOLD,
            ));
        }
        if s.gaps > 0 {
            body = body.push(txt(
                format!(
                    "Перерывов в записи {}, самый длинный {} мин",
                    s.gaps,
                    s.longest_gap / 60
                ),
                13,
                GOLD,
            ));
        }
        if s.clock_steps > 0 {
            body = body.push(txt(
                format!("Часы переводились назад, раз: {}", s.clock_steps),
                13,
                GOLD,
            ));
        }
        body = body.push(txt(note, 13, MUTED)).push(txt(
            "Час считается по последним показаниям перед его началом и концом, не старше 5 минут. Если опрос прерывался, час выходит длиннее или короче на эти минуты.",
            13,
            MUTED,
        )).push(txt(
            "Время местное, по часам того компьютера. Сравнивайте с часовой ведомостью за тот же день.",
            13,
            MUTED,
        ));
        let pane = column![
            container(bold("Счётчики за всё время", 16, INK)).padding([13, 14]),
            line(),
            scrollable(container(body).width(Fill).padding(15))
                .height(Fill)
                .id("inspector")
        ];
        container(pane)
            .style(panel)
            .width((self.size.width * 0.34).clamp(290., 420.))
            .height(Fill)
            .padding(3)
            .into()
    }
}
