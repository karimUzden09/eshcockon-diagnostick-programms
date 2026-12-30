//! Read-only archive explorer. All navigation, including the graph and the
//! day strip in the footer, shares the model's single minute cursor.
use crate::paint::*;
use eshkakon_model::{
    Channel, DAY, Demo, EventKind, HistoryAction as H, Intent, Page, ROWS, Replay, Source, Span,
    Table, hhmm, number,
};

pub fn draw(b: &mut Board, m: &Demo) {
    let Some(r) = m.replay() else {
        let x = b.layout.width / 2.;
        b.center((x, 305.), "Демоархив недоступен", 26., AMBER, true);
        b.center(
            (x, 355.),
            "Проверьте файл demo-30d.sqlite в комплекте приложения.",
            17.,
            SOFT,
            false,
        );
        if let Some(reason) = m.archive_error() {
            b.center(
                (x, 393.),
                reason.chars().take(100).collect::<String>(),
                14.,
                MUTED,
                false,
            );
        }
        button(
            b,
            [x - 175., 445., 160., 40.],
            "Повторить",
            Intent::Navigate(m.page()),
            true,
        );
        button(
            b,
            [x + 15., 445., 160., 40.],
            "К имитации",
            Intent::Navigate(Page::Scheme),
            false,
        );
        return;
    };
    b.bold((25., 110.), "Архив показаний", 25., INK);
    let date = format!("{:02} июня 2025", r.day());
    let compact_calendar = r.calendar && !b.layout.wide;
    if b.layout.wide {
        b.label((304., 110.), date, 18., SOFT);
    } else {
        button(
            b,
            [270., 92., 175., 36.],
            if compact_calendar {
                "Закрыть календарь".into()
            } else {
                format!("{date}  ▾")
            },
            Intent::History(H::Calendar),
            compact_calendar,
        );
    }
    button(
        b,
        [470., 93., 64., 34.],
        "−1 ч",
        Intent::History(H::Shift(-60)),
        false,
    );
    b.center((586., 110.), hhmm(r.cursor), 22., INK, true);
    button(
        b,
        [638., 93., 64., 34.],
        "+1 ч",
        Intent::History(H::Shift(60)),
        false,
    );
    let open = [797., 90., 180., 40.];
    let hot = b.hot(open, Intent::Navigate(Page::Scheme));
    b.panel(open, 8., if hot { INK } else { MINT });
    b.center((887., 110.), "На мнемосхему  →", 15., BG, true);
    if compact_calendar {
        b.panel([25., 150., 950., 570.], 14., PANEL);
        calendar(b, r, 115., 200.);
        highlights(b, r, 552., 200.);
    } else {
        chart(b, r);
        table(b, r);
        if b.layout.wide {
            b.panel([1000., 77., 360., 671.], 0., PANEL);
            b.line(&[(1000., 76.), (1000., 748.)], LINE, 1.);
            calendar(b, r, 1024., 111.);
            b.line(&[(1024., 429.), (1336., 429.)], LINE, 1.);
            highlights(b, r, 1024., 463.);
        }
    }
}

fn button(b: &mut Board, rect: Rect, title: impl Into<String>, action: Intent, active: bool) {
    let [x, y, w, h] = rect;
    let hot = b.hot(rect, action);
    b.panel(
        rect,
        7.,
        if active {
            tint(MINT, 0.13)
        } else if hot {
            EDGE
        } else {
            RAISED
        },
    );
    b.center(
        (x + w / 2., y + h / 2.),
        title,
        15.,
        if active {
            MINT
        } else if hot {
            INK
        } else {
            SOFT
        },
        active,
    );
}

fn calendar(b: &mut Board, r: &Replay, x: f32, y: f32) {
    b.bold((x, y), "Июнь 2025", 21., INK);
    b.end((x + 310., y), "30 дней", 15., MUTED, false);
    for (i, d) in ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"]
        .iter()
        .enumerate()
    {
        b.center((x + 21. + i as f32 * 45., y + 44.), *d, 14., MUTED, false);
    }
    // June 1, 2025 fell on Sunday.
    for day in 1..=30 {
        let cell = day + 5;
        let xx = x + 21. + (cell % 7) as f32 * 45.;
        let yy = y + 81. + (cell / 7) as f32 * 40.;
        let rect = [xx - 20., yy - 18., 40., 36.];
        let hot = b.hot(rect, Intent::History(H::ChooseDay(day)));
        let selected = day == r.day();
        if selected || hot {
            b.panel(rect, 8., if selected { MINT } else { EDGE });
        }
        b.center(
            (xx, yy),
            day.to_string(),
            16.,
            if selected {
                BG
            } else if cell % 7 >= 5 {
                MUTED
            } else {
                INK
            },
            selected,
        );
    }
}

fn highlights(b: &mut Board, r: &Replay, x: f32, y: f32) {
    b.bold((x, y), "События дня", 20., INK);
    let rect = [x + 214., y - 15., 97., 30.];
    let hot = b.hot(rect, Intent::Navigate(Page::Journal));
    b.end(
        (x + 310., y),
        "Журнал  →",
        15.,
        if hot { INK } else { MINT },
        true,
    );
    let day = r.day_start()..r.day_start() + DAY;
    let near = r.washes().min_by_key(|w| w.start.abs_diff(r.cursor));
    let mut list = Vec::new();
    if let Some(w) = near {
        list.push((w.start, format!("Промывка №{}", w.filter), CYAN));
    }
    for e in r.data.events.iter().filter(|e| day.contains(&e.minute)) {
        let (label, col) = match e.kind {
            EventKind::Warning => ("Повышенная мутность", AMBER),
            EventKind::Loss if !r.data.frames[e.minute].online(Source::A) => ("Нет связи с A", RED),
            EventKind::Loss => ("Нет связи с B", RED),
            _ => continue,
        };
        list.push((e.minute, label.into(), col));
    }
    list.sort_by_key(|v| v.0);
    for (i, (t, label, color)) in list.into_iter().take(4).enumerate() {
        let yy = y + 47. + i as f32 * 47.;
        let rect = [x - 6., yy - 20., 324., 40.];
        let hot = b.hot(rect, Intent::History(H::Jump(t)));
        if hot {
            b.panel(rect, 7., RAISED);
        }
        b.dot((x + 6., yy), 4., color);
        b.bold((x + 23., yy), hhmm(t), 15., SOFT);
        b.label((x + 83., yy), label, 15., INK);
        b.end(
            (x + 307., yy),
            "›",
            21.,
            if hot { MINT } else { MUTED },
            false,
        );
    }
    b.label(
        (x, y + 242.),
        "Нажмите событие для перехода на схему",
        14.,
        MUTED,
    );
}

fn reading(v: Option<f64>, c: Channel) -> String {
    v.map_or_else(|| "—".into(), |v| number(v, c.decimals()))
}

fn chart(b: &mut Board, r: &Replay) {
    let c = r.channel;
    let rect = [23., 144., 954., 240.];
    b.panel(rect, 12., PANEL);
    b.border(rect, 12., LINE, 1.);
    b.bold((42., 174.), c.code(), 16., CYAN);
    b.bold((104., 174.), c.name(), 18., INK);
    let cur = r.value_at(r.cursor, c);
    if let Some(v) = cur {
        b.end(
            (492., 174.),
            format!("{} {}", number(v, c.decimals()), c.unit()),
            21.,
            CYAN,
            true,
        );
    } else {
        b.end((492., 174.), "Нет связи", 18., RED, true);
    }
    let mut left = 548.;
    for (label, span, w) in [
        ("1 ч", Span::Hour, 56.),
        ("6 ч", Span::SixHours, 56.),
        ("Сутки", Span::Day, 80.),
        ("7 дней", Span::Week, 87.),
        ("30 дней", Span::Month, 98.),
    ] {
        button(
            b,
            [left, 158., w, 32.],
            label,
            Intent::History(H::Period(span)),
            span == r.span,
        );
        left += w + 7.;
    }
    let range = r.range();
    let first = range.start;
    let last = range.end - 1;
    let plot = [105., 223., 842., 116.];
    let [x, y, width, h] = plot;
    let px = |t: usize| x + (t - first) as f32 / (last - first) as f32 * width;
    let (stats, _) = r.stats(c);
    let [lo, _, hi] = stats.unwrap_or([0., 0., 1.]);
    let precision = c.decimals();
    let pad = ((hi - lo) * 0.08).max(10_f64.powi(-(precision as i32)));
    let low = if lo >= 0. {
        (lo - pad).max(0.)
    } else {
        lo - pad
    };
    // A flat or zero series still needs four distinct, readable tick values.
    let high = (hi + pad).max(low + 3. * 10_f64.powi(-(precision as i32)));
    let py = |v: f64| y + h * ((high - v) / (high - low)) as f32;
    for i in 0..=3 {
        let k = i as f64 / 3.;
        let yy = y + h * k as f32;
        b.line(&[(x, yy), (x + width, yy)], LINE, 1.);
        b.end(
            (x - 13., yy),
            number(high - (high - low) * k, precision),
            13.,
            MUTED,
            false,
        );
    }
    let ticks = if r.span == Span::Week { 7 } else { 6 };
    for i in 0..=ticks {
        let minute = (first + i * range.len() / ticks).min(last);
        let xx = px(minute);
        b.line(&[(xx, y), (xx, y + h)], tint(LINE, 0.65), 1.);
        let label = if range.len() > DAY {
            format!("{:02}.06", minute / DAY + 1)
        } else {
            hhmm(minute)
        };
        if r.span == Span::Week {
            if i < ticks {
                b.center((px(minute + DAY / 2), 361.), label, 13., MUTED, false);
            }
        } else {
            b.center((xx, 361.), label, 13., MUTED, false);
        }
    }

    // Break the line on every outage before binning, even for sub-pixel gaps.
    // Keep both extrema per column so short washes survive the month view.
    let index = c.index();
    let source = c.source();
    let sample = |t: usize| {
        let frame = &r.data.frames[t];
        frame.online(source).then_some(frame.readings[index])
    };
    let mut t = first;
    while t <= last {
        let start = t;
        if sample(t).is_none() {
            while t <= last && sample(t).is_none() {
                t += 1;
            }
            b.panel(
                [px(start), y, (px(t.min(last)) - px(start)).max(1.5), h],
                0.,
                tint(RED, 0.23),
            );
            continue;
        }
        let mut line = Vec::new();
        while t <= last {
            let Some(v) = sample(t) else {
                break;
            };
            let column = px(t).floor();
            let (mut min, mut max) = ((t, v), (t, v));
            t += 1;
            while t <= last && px(t).floor() == column {
                let Some(v) = sample(t) else {
                    break;
                };
                if v < min.1 {
                    min = (t, v);
                }
                if v > max.1 {
                    max = (t, v);
                }
                t += 1;
            }
            if min.0 > max.0 {
                std::mem::swap(&mut min, &mut max);
            }
            line.push((px(min.0), py(min.1)));
            if min.0 != max.0 {
                line.push((px(max.0), py(max.1)));
            }
        }
        if line.len() == 1 {
            b.dot(line[0], 1.8, CYAN);
        } else {
            b.line(&line, CYAN, 1.8);
            line.push((line.last().unwrap().0, y + h));
            line.push((line[0].0, y + h));
            b.fill(&line, tint(CYAN, 0.09));
        }
    }
    let hot = b.hot(plot, Intent::History(H::Scrub(first, last)));
    let cx = px(r.cursor);
    b.line(&[(cx, y - 3.), (cx, y + h)], MINT, 1.7);
    if let Some(v) = cur {
        b.dot((cx, py(v)), 5., BG);
        b.ring((cx, py(v)), 4., MINT, 2.4);
    }
    let focus = if hot {
        let mouse = b.cursor.unwrap();
        let k = ((mouse.x - x) / width).clamp(0., 1.);
        let minute = first + (k * (last - first) as f32).round() as usize;
        let mx = px(minute);
        b.line(&[(mx, y), (mx, y + h)], MUTED, 1.);
        if let Some(v) = r.value_at(minute, c) {
            b.dot((mx, py(v)), 3., INK);
        }
        minute
    } else {
        r.cursor
    };
    let when = if range.len() > DAY {
        format!("{:02}.06   {}", focus / DAY + 1, hhmm(focus))
    } else {
        hhmm(focus)
    };
    let title = if hot {
        format!(
            "{when}   ·   {} {}",
            reading(r.value_at(focus, c), c),
            c.unit()
        )
    } else {
        when
    };
    let w = title.chars().count() as f32 * 8.6 + 21.;
    let mid = px(focus).clamp(x + w / 2., x + width - w / 2.);
    b.panel(
        [mid - w / 2., 194., w, 24.],
        6.,
        if hot { RAISED } else { tint(MINT, 0.13) },
    );
    b.center((mid, 206.), title, 14., if hot { INK } else { MINT }, true);
}

fn table(b: &mut Board, r: &Replay) {
    for (x, w, label, tab) in [
        (23., 105., "Каналы", Table::Channels),
        (136., 136., "По минутам", Table::Minutes),
        (280., 132., "Промывки", Table::Washes),
    ] {
        button(
            b,
            [x, 399., w, 35.],
            label,
            Intent::History(H::Tab(tab)),
            r.tab == tab,
        );
    }
    if r.tab == Table::Channels {
        b.label((483., 416.), "Источник", 15., MUTED);
        for (x, label, source) in [
            (562., "Все", None),
            (627., "A", Some(Source::A)),
            (692., "B", Some(Source::B)),
        ] {
            button(
                b,
                [x, 400., 59., 33.],
                label,
                Intent::History(H::Source(source)),
                r.source == source,
            );
        }
    } else if r.tab == Table::Washes {
        b.label(
            (448., 416.),
            format!("{:02} июня   ·   {} промывок", r.day(), r.washes().count()),
            16.,
            MUTED,
        );
    } else {
        b.label(
            (448., 416.),
            format!("{}   ·   {}", r.channel.code(), r.channel.name()),
            16.,
            CYAN,
        );
    }
    let page = r.table_page;
    let (prev, next, counter) = if r.tab == Table::Minutes {
        (
            Some(H::Shift(-(ROWS as i32))),
            Some(H::Shift(ROWS as i32)),
            "7 мин".into(),
        )
    } else {
        (
            (page > 0).then(|| H::Page(page - 1)),
            (page + 1 < r.pages()).then_some(H::Page(page + 1)),
            format!("{} / {}", page + 1, r.pages()),
        )
    };
    for (x, cmd, title) in [(817., prev, "‹"), (938., next, "›")] {
        if let Some(cmd) = cmd {
            button(b, [x, 400., 39., 33.], title, Intent::History(cmd), false);
        } else {
            b.center((x + 19., 416.), title, 18., DIM, false);
        }
    }
    b.center((896., 416.), counter, 15., SOFT, true);
    b.panel([23., 448., 954., 280.], 10., PANEL);
    b.border([23., 448., 954., 280.], 10., LINE, 1.);
    match r.tab {
        Table::Channels => channels(b, r),
        Table::Minutes => minutes(b, r),
        Table::Washes => washes(b, r),
    }
}

fn row(b: &mut Board, index: usize, cmd: H, active: bool) -> f32 {
    let y = 499. + index as f32 * 35.;
    let rect = [26., y - 17., 948., 34.];
    let hot = b.hot(rect, Intent::History(cmd));
    b.line(&[(32., y - 17.5), (968., y - 17.5)], LINE, 0.8);
    if active || hot {
        b.panel(rect, 5., if active { tint(CYAN, 0.09) } else { RAISED });
    }
    if active {
        b.panel([25., y - 14., 3., 28.], 1., CYAN);
    }
    y
}

fn channels(b: &mut Board, r: &Replay) {
    b.label((44., 465.), "Код", 14., MUTED);
    b.label((120., 465.), "Канал", 14., MUTED);
    b.label((461., 465.), "Ед.", 14., MUTED);
    for (x, label) in [
        (436., hhmm(r.cursor).as_str()),
        (590., "Мин."),
        (709., "Среднее"),
        (823., "Макс."),
        (954., "Пропуски, мин"),
    ] {
        b.end((x, 465.), label, 14., MUTED, false);
    }
    for (i, c) in r
        .channels()
        .skip(r.table_page * ROWS)
        .take(ROWS)
        .enumerate()
    {
        let active = c == r.channel;
        let y = row(b, i, H::Select(c), active);
        let v = r.value_at(r.cursor, c);
        b.bold((44., y), c.code(), 15., if active { CYAN } else { SOFT });
        b.label((120., y), c.name(), 16., INK);
        b.end(
            (436., y),
            reading(v, c),
            17.,
            if v.is_none() { RED } else { CYAN },
            true,
        );
        b.label((461., y), c.unit(), 14., MUTED);
        let (stats, n) = r.stats(c);
        for (j, x) in [590., 709., 823.].into_iter().enumerate() {
            b.end((x, y), reading(stats.map(|s| s[j]), c), 16., SOFT, false);
        }
        let missing = r.range().len() - n;
        b.end(
            (954., y),
            missing.to_string(),
            15.,
            if missing > 0 { RED } else { MUTED },
            false,
        );
    }
}

fn headings(b: &mut Board, labels: &[(f32, &str)]) {
    for &(x, label) in labels {
        b.label((x, 465.), label, 14., MUTED);
    }
}

fn washes(b: &mut Board, r: &Replay) {
    headings(
        b,
        &[
            (45., "Фильтр"),
            (218., "Начало"),
            (366., "Конец"),
            (503., "Длительность"),
            (676., "Объём A·R3"),
        ],
    );
    for (i, w) in r.washes().skip(r.table_page * ROWS).take(ROWS).enumerate() {
        let y = row(b, i, H::Jump(w.start), (w.start..w.end).contains(&r.cursor));
        b.bold((45., y), format!("Фильтр №{}", w.filter), 16., INK);
        b.label((218., y), hhmm(w.start), 16., SOFT);
        b.label((366., y), hhmm(w.end), 16., SOFT);
        b.label((503., y), format!("{} мин", w.end - w.start), 16., SOFT);
        b.bold((676., y), format!("{} м³", number(w.volume, 1)), 16., CYAN);
        b.end((951., y), "На схему  →", 15., MINT, false);
    }
}

fn minutes(b: &mut Board, r: &Replay) {
    let c = r.channel;
    headings(
        b,
        &[
            (45., "Дата"),
            (196., "Время"),
            (330., "Показание"),
            (528., "Статус"),
            (749., "Состояние фильтров"),
        ],
    );
    for (i, t) in r.minute_rows().enumerate() {
        let y = row(b, i, H::Seek(t), t == r.cursor);
        let v = r.value_at(t, c);
        let frame = &r.data.frames[t];
        b.label((45., y), format!("{:02}.06.2025", r.day()), 16., SOFT);
        b.bold((196., y), hhmm(t), 16., INK);
        b.bold(
            (330., y),
            format!("{} {}", reading(v, c), c.unit()),
            16.,
            if v.is_some() { CYAN } else { RED },
        );
        let (status, col) = if v.is_some() {
            ("Получено", MINT)
        } else {
            ("Нет связи", RED)
        };
        b.label((528., y), status, 15., col);
        let filter = if !frame.online(Source::A) {
            "Нет связи с A".into()
        } else if let Some(w) = r.washes().find(|w| (w.start..w.end).contains(&t)) {
            format!("Промывка №{}", w.filter)
        } else {
            "Без промывки".into()
        };
        b.label((749., y), filter, 15., SOFT);
    }
}
