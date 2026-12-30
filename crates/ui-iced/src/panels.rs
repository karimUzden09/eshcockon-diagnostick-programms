use crate::paint::*;
use eshkakon_model::{
    BYPASS, CHANNELS,
    Channel::{self, *},
    Demo, Detail, EVENTS_PER_PAGE, FLOWS, Filter, FlowState, HistoryAction, Intent, Kind, QUALITY,
    Scenario,
    Source::{A, B},
    clock, filter_name, hhmm, number,
};
use iced::{
    Color,
    widget::canvas::{Path, gradient},
};

fn accent(m: &Demo, c: Channel) -> Color {
    match m.flow_state(c) {
        FlowState::Missing => return RED,
        FlowState::Zero => return MUTED,
        FlowState::Unmetered if m.value(c).is_none() => return RED,
        _ => {}
    }
    match c {
        Flow(_, 3) => AMBER,
        TurbidityIn | TurbidityOut if m.scenario() == Scenario::Turbidity => AMBER,
        Flow(B, _) | Tank1000 | Tank300 => MINT,
        _ => CYAN,
    }
}

fn plot(b: &mut Board, m: &Demo, c: Channel, r: Rect, large: bool) {
    let [x, y, w, h] = r;
    let points: Vec<_> = m.trend_points(c).collect();
    let data = points.iter().map(|point| point.value);
    let Some(first) = data.clone().next() else {
        if large {
            b.center(
                (x + w / 2., y + h / 2.),
                "Нет данных за этот период",
                19.,
                MUTED,
                false,
            );
        }
        return;
    };
    let (min, max) = data.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let spread = (max - min).max(10_f64.powi(-(c.decimals() as i32)) * 2.);
    let middle = (max + min) / 2.;
    let high = middle + spread * 0.62;
    let low = if matches!(c, Flow(_, _) | TurbidityIn | TurbidityOut | Chlorine) {
        (middle - spread * 0.62).max(0.)
    } else {
        middle - spread * 0.62
    };
    let xi = |position: f32| x + w * position;
    let yy = |v: f64| y + h * ((high - v) / (high - low)) as f32;
    if large {
        for j in 0..=4 {
            let v = low + (high - low) * j as f64 / 4.;
            b.line(&[(x, yy(v)), (x + w, yy(v))], LINE, 1.);
            b.end(
                (x - 17., yy(v)),
                number(v, (c.decimals() + 1).min(3)),
                14.,
                MUTED,
                false,
            );
        }
        let intervals = if m.replay().is_some() { 6 } else { 5 };
        for j in 0..=intervals {
            let xx = x + w * j as f32 / intervals as f32;
            let label = if let Some(replay) = m.replay() {
                let Some(minute) = replay.cursor.checked_sub((intervals - j) * 10) else {
                    continue;
                };
                hhmm(minute)
            } else {
                clock(m.now().seconds + 86400 - (intervals - j) as u64 * 60)
            };
            b.center((xx, y + h + 24.), label, 14., MUTED, false);
        }
    }
    let ink = if m.value(c).is_some() {
        accent(m, c)
    } else {
        DIM
    };
    let mut run: Vec<Pt> = vec![];
    let mut close = |run: &mut Vec<Pt>| {
        if let (Some(&(start, _)), Some(&(end, _))) = (run.first(), run.last()) {
            if run.len() == 1 {
                b.dot(run[0], 2., ink);
            } else {
                let area = Path::new(|p| {
                    p.move_to(pt((start, y + h)));
                    for &point in run.iter() {
                        p.line_to(pt(point));
                    }
                    p.line_to(pt((end, y + h)));
                    p.close();
                });
                let fade = gradient::Linear::new(pt((x, y)), pt((x, y + h)))
                    .add_stop(0., tint(ink, 0.22))
                    .add_stop(1., tint(ink, 0.008));
                b.f.fill(&area, fade);
                b.line(run, ink, if large { 2.6 } else { 1.6 });
            }
            run.clear();
        }
    };
    for p in &points {
        if !p.connected {
            close(&mut run);
        }
        run.push((xi(p.position), yy(p.value)));
    }
    close(&mut run);
    if let Some(p) = points.last()
        && m.value(c).is_some()
    {
        b.dot(
            (xi(p.position), yy(p.value)),
            if large { 5. } else { 2.6 },
            ink,
        );
    }
}

fn code(b: &mut Board, x: f32, y: f32, c: Channel, online: bool) {
    let ink = if !online {
        RED
    } else if c.source() == A {
        CYAN
    } else {
        MINT
    };
    b.panel([x, y - 12., 51., 24.], 5., tint(ink, 0.10));
    b.center((x + 25.5, y), c.code(), 13., ink, true);
}

pub fn side(b: &mut Board, m: &Demo) {
    b.panel([1000., 77., 360., 671.], 0., PANEL);
    b.line(&[(1000., 77.), (1000., 748.)], LINE, 1.);
    b.bold((1023., 111.), "Расход воды", 21., INK);
    if m.replay().is_some() {
        b.center((1228., 111.), "За час", 15., MUTED, false);
    }
    b.end((1336., 111.), "м³/ч", 16., MUTED, false);
    for (i, c) in FLOWS.into_iter().enumerate() {
        let y = 159. + 43. * i as f32;
        let r = [1012., y - 20., 336., 40.];
        let hot = b.channel(r, c);
        if hot || b.focus == Some(c) || m.detail() == Some(Detail::Channel(c)) {
            b.panel(r, 6., RAISED);
        }
        code(b, 1021., y, c, m.value(c).is_some());
        b.label((1083., y), c.name(), 15., SOFT);
        plot(b, m, c, [1193., y - 10., 70., 20.], false);
        let color = match m.flow_state(c) {
            FlowState::Missing => RED,
            FlowState::Zero => MUTED,
            _ => INK,
        };
        b.end((1335., y), m.reading(c), 19., color, true);
        if i == 3 {
            b.line(&[(1023., y + 21.5), (1336., y + 21.5)], LINE, 1.);
        }
    }
    b.line(&[(1023., 491.), (1336., 491.)], EDGE, 1.);
    b.bold((1023., 523.), "Контроль качества", 20., INK);
    for (i, c) in QUALITY.into_iter().enumerate() {
        let y = 565. + 37. * i as f32;
        let r = [1012., y - 18., 336., 36.];
        let hot = b.channel(r, c);
        let alarm = matches!(c, TurbidityIn | TurbidityOut) && m.scenario() == Scenario::Turbidity;
        if hot || m.detail() == Some(Detail::Channel(c)) || alarm {
            b.panel(r, 6., if alarm { tint(AMBER, 0.1) } else { RAISED });
        }
        b.dot(
            (1026., y),
            3.,
            if m.value(c).is_none() {
                RED
            } else if alarm {
                AMBER
            } else {
                MUTED
            },
        );
        b.label((1039., y), c.name(), 15., SOFT);
        b.end(
            (1280., y),
            m.reading(c),
            17.,
            if m.value(c).is_none() {
                RED
            } else if alarm {
                AMBER
            } else {
                INK
            },
            true,
        );
        b.end((1336., y), c.unit(), 14., MUTED, false);
    }
}

const PARTIAL_NOTE: &str = "* Учтены только минуты со связью";

pub fn readings(b: &mut Board, m: &Demo) {
    let live = m.live().is_some();
    b.bold(
        (32., 111.),
        if live {
            "Расход и показания счётчиков"
        } else {
            "Расход и накопленный объём"
        },
        22.,
        INK,
    );
    b.end(
        (967., 111.),
        if live {
            "Последние принятые значения сохранены и при остановке"
        } else {
            "С начала периода, м³"
        },
        15.,
        MUTED,
        false,
    );
    b.panel([29., 140., 942., 32.], 5., RAISED);
    b.label((45., 156.), "Канал", 14., SOFT);
    for (x, label) in [
        (423., "Сейчас, м³/ч"),
        (
            595.,
            if live {
                "Последнее, м³/ч"
            } else {
                "Час"
            },
        ),
        (766., if live { "Замер UTC" } else { "Сутки" }),
        (
            949.,
            if live {
                "Счётчик, м³"
            } else {
                "Месяц"
            },
        ),
    ] {
        b.end((x, 156.), label, 14., SOFT, true);
    }
    let mut has_partial = false;
    for (i, c) in FLOWS.into_iter().enumerate() {
        let y = 193. + 33. * i as f32;
        let r = [29., y - 16., 942., 32.];
        if b.channel(r, c) {
            b.panel(r, 5., RAISED);
        }
        code(b, 42., y, c, m.value(c).is_some());
        b.label((113., y), c.name(), 16., INK);
        b.end((423., y), m.reading(c), 17., accent(m, c), true);
        if let Some(live) = m.live() {
            let profile = live.profile(c.source());
            let point = profile.and_then(|p| p.last.as_ref());
            let flow = point.and_then(|p| p.values[c.index()]);
            let stamp = point.map(|p| clock((p.at_ms / 1000).rem_euclid(86400) as u64));
            let counter = profile.and_then(|p| p.counters).map(|v| v[i % 4]);
            b.end(
                (595., y),
                flow.map_or_else(|| "—".into(), |v| number(v, 1)),
                16.,
                SOFT,
                false,
            );
            b.end(
                (766., y),
                stamp.as_deref().unwrap_or("—"),
                16.,
                MUTED,
                false,
            );
            b.end(
                (949., y),
                counter.map_or_else(|| "—".into(), |v| number(v, 2)),
                16.,
                SOFT,
                false,
            );
            continue;
        }
        let totals = m.totals(c);
        let partial = m.partial(c);
        for (j, x) in [595., 766., 949.].into_iter().enumerate() {
            let val = totals.map_or_else(|| "—".into(), |a| number(a[j], 2));
            b.end((x, y), val, 16., SOFT, false);
            if totals.is_some() && partial[j] {
                b.bold((x + 3., y), "*", 17., AMBER);
                has_partial = true;
            }
        }
    }
    if has_partial {
        b.center((580., 111.), PARTIAL_NOTE, 15., AMBER, false);
    }
    b.line(&[(30., 448.), (970., 448.)], EDGE, 1.);
    b.bold((32., 477.), "Уровни и качество воды", 20., INK);
    for (i, c) in CHANNELS[..13].iter().copied().enumerate() {
        let x = if i < 7 { 32. } else { 513. };
        let y = 514. + 33. * (i % 7) as f32;
        let r = [x - 3., y - 16., 460., 32.];
        if b.channel(r, c) {
            b.panel(r, 5., RAISED);
        }
        code(b, x + 6., y, c, m.value(c).is_some());
        b.label((x + 72., y), c.name(), 16., SOFT);
        b.end(
            (x + 441., y),
            format!("{} {}", m.reading(c), c.unit()),
            16.,
            accent(m, c),
            true,
        );
    }
}

fn button(b: &mut Board, r: Rect, name: &str, cmd: Intent) {
    let hot = b.hot(r, cmd);
    b.panel(r, 7., if hot { EDGE } else { RAISED });
    b.center((r[0] + r[2] / 2., r[1] + r[3] / 2.), name, 15., INK, true);
}

fn archive_jump(m: &Demo, time: u64) -> Option<Intent> {
    let minute = m.replay()?.day_start() + (time / 60) as usize;
    Some(Intent::History(HistoryAction::Jump(minute)))
}

pub fn journal(b: &mut Board, m: &Demo) {
    let (title, period) = match m.replay() {
        Some(r) => (
            format!("Журнал событий   ·   {} июня 2025", r.day()),
            "За сутки",
        ),
        None if m.live().is_some() => (
            "Журнал сборщика   ·   UTC".into(),
            "Последние события A и B",
        ),
        None => ("Журнал событий".into(), "За сеанс"),
    };
    b.bold((35., 117.), title, 24., INK);
    b.end(
        (965., 117.),
        format!("{period}  ·  {}", m.log().len()),
        15.,
        MUTED,
        false,
    );
    for (x, s) in [(38., "Время"), (173., "Состояние"), (342., "Событие")] {
        b.bold((x, 168.), s, 15., MUTED);
    }
    if m.replay().is_some() {
        b.end((955., 168.), "Открыть на схеме", 15., MUTED, true);
    }
    b.line(&[(34., 190.), (965., 190.)], EDGE, 1.);
    let start = m.log_page() * EVENTS_PER_PAGE;
    for (i, e) in m.log().iter().skip(start).take(EVENTS_PER_PAGE).enumerate() {
        let y = 215. + 47. * i as f32;
        let action = archive_jump(m, e.time)
            .or_else(|| e.filter.map(|n| Intent::Inspect(Detail::Filter(n))));
        if let Some(action) = action {
            let r = [32., y - 22., 936., 44.];
            if b.hot(r, action) {
                b.panel(r, 6., RAISED);
            } else if m.replay().is_some() && e.time == m.now().seconds {
                b.panel(r, 6., tint(CYAN, 0.1));
            }
            b.end((950., y), "›", 23., MUTED, false);
        }
        let (s, c) = match e.kind {
            Kind::Wash => ("Фильтры", AMBER),
            Kind::Loss => ("Нет связи", RED),
            Kind::Restored => ("В норме", MINT),
            Kind::System if m.live().is_some() => ("Сборщик", CYAN),
            Kind::System => ("Имитация", CYAN),
            Kind::Warning => ("Отклонение", AMBER),
            Kind::Overflow => ("Перелив", RED),
        };
        b.label((38., y), clock(e.time), 17., SOFT);
        b.dot((176., y), 4., c);
        b.bold((191., y), s, 15., c);
        if m.live().is_some() && e.message.chars().count() > 64 {
            b.label(
                (342., y),
                format!("{}…", e.message.chars().take(63).collect::<String>()),
                15.,
                INK,
            );
        } else {
            b.label((342., y), &e.message, 16., INK);
        }
        b.line(&[(34., y + 23.), (965., y + 23.)], LINE, 1.);
    }
    if m.log_page() > 0 {
        button(
            b,
            [34., 683., 147., 41.],
            "Новые события",
            Intent::LogPage(m.log_page() - 1),
        );
    }
    b.center(
        (500., 704.),
        format!("{}  /  {}", m.log_page() + 1, m.log_pages()),
        16.,
        MUTED,
        false,
    );
    if m.log_page() + 1 < m.log_pages() {
        button(
            b,
            [810., 683., 158., 41.],
            "Ранее",
            Intent::LogPage(m.log_page() + 1),
        );
    }
}

fn compare_wash(b: &mut Board, m: &Demo) {
    b.bold((168., 120.), "Промывка фильтров", 24., INK);
    let period = if m.replay().is_some() {
        "Последний час"
    } else {
        "Последние 5 минут"
    };
    b.end((960., 120.), period, 16., MUTED, false);
    for (c, y) in [(Flow(A, 3), 182.), (Flow(B, 3), 438.)] {
        let r = [38., y - 22., 924., 44.];
        if b.channel(r, c) {
            b.panel(r, 6., RAISED);
        }
        code(b, 47., y, c, m.value(c).is_some());
        b.bold((115., y), c.name(), 18., SOFT);
        let reading = if m.value(c).is_none() {
            "Нет связи".into()
        } else {
            format!("{} м³/ч", m.reading(c))
        };
        b.end((917., y), reading, 21., accent(m, c), true);
        b.end((947., y), "›", 22., MUTED, true);
        plot(b, m, c, [115., y + 42., 805., 137.], true);
    }
    b.line(&[(40., 664.), (960., 664.)], EDGE, 1.);
    b.label(
        (42., 690.),
        "У каждого графика своя шкала. На старых экранах оба канала показаны у одной трубы.",
        16.,
        SOFT,
    );
    b.label(
        (42., 717.),
        if m.live().is_some() {
            "Значения A и B не суммируются. Интервалы без замеров показаны разрывами."
        } else {
            "Объём промывки считается по A·R3. Значения A и B не суммируются."
        },
        16.,
        MUTED,
    );
}

pub fn detail(b: &mut Board, m: &Demo, d: Detail) {
    button(b, [35., 100., 106., 40.], "‹   Назад", Intent::Back);
    let channel = match d {
        Detail::Wash => return compare_wash(b, m),
        Detail::Channel(c) => c,
        Detail::Filter(n) => {
            b.bold((168., 120.), format!("Фильтр №{n}"), 24., INK);
            let ink = match m.filter(n) {
                Some(Filter::Washing) => AMBER,
                Some(Filter::Filtering) => MINT,
                Some(Filter::Standby) => MUTED,
                None => RED,
            };
            b.end(
                (962., 120.),
                match m.filter(n) {
                    Some(Filter::Filtering) if m.live().is_some() => "Без промывки",
                    state => state.map_or("Нет связи A", filter_name),
                },
                23.,
                ink,
                true,
            );
            b.bold((40., 185.), "Общая линия промывки A   ·   м³/ч", 18., SOFT);
            let info = match m.wash_progress() {
                Some(w) if w.filter == n => {
                    let t = clock(w.seconds.into());
                    format!("Прошло {}   ·   {} м³", &t[3..], number(w.volume, 2))
                }
                Some(w) => format!("Промывается фильтр №{}", w.filter),
                None if m.live().is_some() && m.washing().is_some() => {
                    "Есть сигнал промывки".into()
                }
                None if m.now().online(A) => "Промывки нет".into(),
                None => "Данные недоступны".into(),
            };
            b.end((960., 185.), info, 18., INK, true);
            let title = m.replay().map_or_else(
                || "События фильтра".into(),
                |r| format!("События фильтра за {} июня", r.day()),
            );
            if m.live().is_some() {
                b.bold((40., 577.), "Состояние по последнему замеру A", 18., SOFT);
                b.label((40.,622.),"Сигнал указывает на промывку. Остальные режимы фильтра по нему не определяются.",16.,MUTED);
                b.label(
                    (40., 655.),
                    "На графике показан расход всей линии промывки A, м³/ч.",
                    16.,
                    MUTED,
                );
                plot(b, m, Flow(A, 3), [115., 242., 810., 253.], true);
                return;
            }
            b.bold((40., 577.), title, 18., SOFT);
            let mut rows = m
                .log()
                .iter()
                .filter(|e| e.filter == Some(n))
                .take(3)
                .peekable();
            if rows.peek().is_none() {
                b.label((40., 622.), "За этот период событий нет", 17., MUTED);
            }
            for (i, e) in rows.enumerate() {
                let y = 619. + 37. * i as f32;
                if let Some(action) = archive_jump(m, e.time) {
                    let r = [34., y - 17., 931., 34.];
                    if b.hot(r, action) {
                        b.panel(r, 5., RAISED);
                    }
                    b.end((950., y), "На схему  ›", 16., MUTED, false);
                }
                b.label(
                    (40., y),
                    format!("{}    {}", clock(e.time), e.message),
                    17.,
                    INK,
                );
            }
            Flow(A, 3)
        }
    };
    let c = channel;
    if matches!(d, Detail::Channel(_)) {
        b.bold((169., 120.), c.name(), 24., INK);
        code(b, 902., 120., c, m.value(c).is_some());
        b.bold(
            (38., 182.),
            format!("{} {}", m.reading(c), c.unit()),
            32.,
            accent(m, c),
        );
        let src = c.source();
        let status = if m.live().is_some() && c == Chlorine {
            "B·D9   ·   вход отсутствует в профиле".into()
        } else if let Some(live) = m.live() {
            live.profile(src).map_or_else(
                || "Нет данных".into(),
                |p| format!("Источник {src:?}   ·   {}", p.state.label()),
            )
        } else if m.value(c).is_some() {
            format!("Источник {src:?}   ·   в сети")
        } else {
            match m.age(src) {
                Some(age) if m.replay().is_some() => {
                    format!("Нет связи {src:?}   ·   {} мин без данных", age / 60)
                }
                Some(age) => format!("Нет связи {src:?}   ·   {age} с без данных"),
                None => format!("Нет связи {src:?}"),
            }
        };
        b.end(
            (961., 182.),
            status,
            17.,
            if m.value(c).is_some() { MINT } else { RED },
            true,
        );
        let (labels, values, note) = match c {
            _ if m.live().is_some() => (
                ["Минимум", "Среднее", "Максимум"],
                m.statistics(c),
                match c {
                    Reservoir => {
                        "Калибровка B·D3 требует сверки. Объём водохранилища пока не рассчитывается."
                    }
                    Chlorine => "Сборщик не получает B·D9. В профиле B настроено восемь входов.",
                    _ => "Последние 5 минут, UTC. По одному замеру в секунду, пропуски исключены.",
                },
            ),
            Reservoir => (
                ["Модель A", "Модель B", "Таблица 2017"],
                m.volumes(),
                "Объём по отметке B·D3, м³. Три расчётных варианта, методика не утверждена.",
            ),
            Flow(_, _) => (
                ["За час", "За сутки", "За месяц"],
                m.totals(c),
                match c {
                    BYPASS => {
                        "Общий расход Ø800 до развилки. Для затворов 1 и 2 нет отдельных показаний расхода или положения."
                    }
                    Flow(_, 3) => {
                        "Накоплено с начала каждого периода, м³. Оба канала промывки учитываются отдельно."
                    }
                    _ => "Накоплено с начала каждого периода, м³.",
                },
            ),
            _ => (
                ["Минимум", "Среднее", "Максимум"],
                m.statistics(c),
                match c {
                    Chlorine => {
                        "Условная привязка. В профиле B есть подпись D9 при восьми настроенных каналах."
                    }
                    TurbidityIn | TurbidityOut => {
                        "Единицы для имитации выбраны условно. Пропуски не входят в расчёт."
                    }
                    _ if m.replay().is_some() => "За последний час. Пропуски не входят в расчёт.",
                    _ => "За последние 5 минут. Пропуски не входят в расчёт.",
                },
            ),
        };
        let partial = if matches!(c, Flow(_, _)) && values.is_some() {
            m.partial(c)
        } else {
            [false; 3]
        };
        for (i, label) in labels.into_iter().enumerate() {
            let x = 42. + 309. * i as f32;
            b.label((x, 590.), label, 16., MUTED);
            let mut value = values.map_or_else(
                || "—".into(),
                |a| {
                    number(
                        a[i],
                        if c == Reservoir && m.live().is_none() {
                            0
                        } else {
                            c.decimals().max(2)
                        },
                    )
                },
            );
            if partial[i] {
                value.push_str(" *");
            }
            b.bold((x, 629.), value, 24., if partial[i] { AMBER } else { INK });
        }
        b.label((42., 692.), note, 16., MUTED);
        if partial.contains(&true) {
            b.label((42., 718.), PARTIAL_NOTE, 16., AMBER);
        }
    }
    if m.replay().is_some() {
        b.label((40., 214.), "Последний час", 14., MUTED);
    }
    plot(b, m, c, [115., 242., 810., 253.], true);
    b.line(&[(38., 547.), (964., 547.)], EDGE, 1.);
}
