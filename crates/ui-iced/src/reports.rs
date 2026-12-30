use crate::paint::*;
use eshkakon_model::{
    Cell, DAY, Demo, Format, HistoryAction, Intent, Page, REPORT_ROWS, Replay, ReportAction as A,
    ReportKind as K, Reports, Source, Statement, number, stamp,
};

fn button(b: &mut Board, rect: Rect, label: &str, cmd: A, active: bool) {
    let [x, y, w, h] = rect;
    let hot = b.hot(rect, Intent::Report(cmd));
    b.panel(
        rect,
        7.,
        if active {
            tint(MINT, 0.14)
        } else if hot {
            EDGE
        } else {
            RAISED
        },
    );
    b.center(
        (x + w / 2., y + h / 2.),
        label,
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

pub fn draw(b: &mut Board, m: &Demo, receipt: Option<&Result<String, String>>) {
    let Some(r) = m.replay() else {
        return crate::archive::draw(b, m);
    };
    let Some(view) = &r.reports else {
        return;
    };
    let s = &view.sheet;
    b.bold((24., 109.), "Ведомости", 26., INK);
    if s.kind.is_filter() {
        b.label((227., 110.), "Промывка   ·   A·R3", 16., CYAN);
    } else {
        b.label((216., 110.), "Профиль", 16., MUTED);
        for (src, x) in [(Source::A, 301.), (Source::B, 361.)] {
            button(
                b,
                [x, 93., 54., 34.],
                &format!("{src:?}"),
                A::Profile(src),
                src == s.profile,
            );
        }
    }
    b.label((462., 110.), "Экспорт", 15., MUTED);
    let mut x = 540.;
    for (label, w, cmd) in [
        ("CSV", 68., A::Export(Format::Csv)),
        ("Excel", 78., A::Export(Format::Xlsx)),
        ("PDF", 68., A::Export(Format::Pdf)),
        ("Печать", 91., A::Print),
        ("Папка", 91., A::Folder),
    ] {
        button(b, [x, 93., w, 34.], label, cmd, false);
        x += w + 10.;
    }
    let mut x = 23.;
    for (kind, w) in [
        (K::Daily, 149.),
        (K::Full, 133.),
        (K::Filters, 155.),
        (K::Month, 150.),
        (K::Period, 152.),
        (K::WashStats, 175.),
    ] {
        button(
            b,
            [x, 143., w, 36.],
            kind.label(),
            A::Kind(kind),
            kind == s.kind,
        );
        x += w + 8.;
    }
    if s.kind == K::Period {
        button(
            b,
            [23., 191., 170., 34.],
            &format!("С   {}", stamp(view.period.start)),
            A::StartHere,
            false,
        );
        button(
            b,
            [200., 191., 170., 34.],
            &format!("По   {}", stamp(view.period.end - 1)),
            A::EndHere,
            false,
        );
        button(
            b,
            [378., 191., 124., 34.],
            "Весь месяц",
            A::WholeMonth,
            false,
        );
    } else {
        let date = if s.kind.is_day() {
            format!("{:02} июня 2025", r.day())
        } else {
            "Июнь 2025".into()
        };
        let rect = [23., 190., 164., 36.];
        let hot = b.hot(rect, Intent::Navigate(Page::Archive));
        b.bold(
            (25., 208.),
            format!("{date}  ›"),
            18.,
            if hot { MINT } else { INK },
        );
        let desc = match s.kind {
            K::Daily => "По часам   ·   м³",
            K::Full => "По минутам   ·   м³/ч",
            K::Filters => "Включения и отключения фильтров",
            K::Month => "По суткам   ·   м³",
            K::WashStats => "Сводка за месяц по 12 фильтрам",
            _ => unreachable!(),
        };
        b.label(
            (210., 208.),
            if view.sensors {
                sensor_units(s.profile)
            } else {
                desc
            },
            16.,
            SOFT,
        );
    }
    if !s.kind.is_filter() {
        button(
            b,
            [697., 191., 135., 33.],
            "Расходы",
            A::Sensors(false),
            !view.sensors,
        );
        button(
            b,
            [840., 191., 137., 33.],
            "Датчики",
            A::Sensors(true),
            view.sensors,
        );
    }
    grid(b, r, view);
    let hint = match s.kind {
        K::Daily if !view.sensors => "Округление в DOM2000 по часам, в строке «Печать» за сутки.",
        K::Full => "Показания в выбранную минуту. Нажмите строку для перехода на схему.",
        K::Filters => "Объём по A·R3 указан в строке завершения промывки.",
        K::WashStats => "Строка открывает первую промывку выбранного фильтра за месяц.",
        K::Period => "Выберите минуту на шкале и нажмите «С» или «По». Обе минуты включены.",
        _ if view.sensors => "Средние по полученным значениям. Прочерк означает отсутствие данных.",
        _ => "Всего = R1 + R2. Пропущенные минуты исключены из итогов.",
    };
    b.label((25., 694.), hint, 15., SOFT);
    match receipt {
        Some(Ok(s)) => b.label((25., 722.), s, 15., MINT),
        Some(Err(e)) => b.label(
            (25., 722.),
            e.chars().take(105).collect::<String>(),
            14.,
            RED,
        ),
        None => {
            let caption = if s.kind.is_filter() {
                "Выберите строку для перехода к событию на схеме.".to_owned()
            } else {
                format!(
                    "Без связи  {} из {} мин   ·   В файл попадут все строки, расходы и датчики.",
                    s.missing,
                    s.range.len()
                )
            };
            b.label(
                (25., 722.),
                caption,
                14.,
                if s.missing > 0 && !s.kind.is_filter() {
                    AMBER
                } else {
                    MUTED
                },
            );
        }
    }
    pager(b, view);
    if b.layout.wide {
        summary(b, r, s);
    }
}

fn sensor_units(source: Source) -> &'static str {
    match source {
        Source::A => "Уровни в метрах  ·  A·D3 и A·D9 отсутствуют",
        Source::B => "D3 в метрах   ·   D5–D6 в °C   ·   D7–D8 в ЕМФ",
    }
}

fn pager(b: &mut Board, view: &Reports) {
    let n = view.sheet.pages();
    let p = view.page;
    b.center((857., 703.), format!("{} / {}", p + 1, n), 15., INK, true);
    for (x, target, label) in [
        (731., 0, "«"),
        (774., p.saturating_sub(1), "‹"),
        (903., (p + 1).min(n - 1), "›"),
        (946., n - 1, "»"),
    ] {
        if target != p {
            button(b, [x - 7., 685., 38., 36.], label, A::Page(target), false);
        } else {
            b.center((x + 12., 703.), label, 18., DIM, false);
        }
    }
}

fn display(cell: &Cell) -> String {
    match cell {
        Cell::Number(n, p) => number(*n, *p),
        _ => cell.display(),
    }
}

fn grid(b: &mut Board, r: &Replay, v: &Reports) {
    let s = &v.sheet;
    let columns: Vec<_> = if s.kind.is_filter() {
        (0..6).collect()
    } else if v.sensors {
        std::iter::once(0).chain(7..s.doc.columns.len()).collect()
    } else {
        (0..7).collect()
    };
    let spacing = 842. / (columns.len() - 1) as f32;
    let right = |i: usize| 114. + spacing * i as f32;
    b.panel([23., 238., 954., 427.], 10., PANEL);
    b.border([23., 238., 954., 427.], 10., LINE, 1.);
    b.panel([24., 239., 952., 34.], 7., RAISED);
    for (i, &j) in columns.iter().enumerate() {
        let label = &s.doc.columns[j];
        if i == 0 {
            b.bold((40., 256.), label, 14., SOFT);
        } else {
            b.end((right(i), 256.), label, 14., SOFT, true);
        }
    }
    let start = v.page * REPORT_ROWS;
    let end = (start + REPORT_ROWS).min(s.times.len());
    for idx in (start..end).chain(s.times.len()..s.doc.rows.len()) {
        let total = idx >= s.times.len();
        let legacy = total && idx > s.times.len();
        if legacy && v.sensors {
            continue;
        }
        let line = if total {
            REPORT_ROWS + idx - s.times.len()
        } else {
            idx - start
        };
        let y = 286. + line as f32 * 26.;
        let row = &s.doc.rows[idx];
        let rect = [25., y - 13., 950., 26.];
        let active = if total {
            false
        } else {
            let t = s.times[idx];
            let hot = b.hot(rect, Intent::History(HistoryAction::Jump(t)));
            let current = match s.kind {
                K::Daily => t / 60 == r.cursor / 60,
                K::Month | K::Period => t / DAY == r.cursor / DAY && s.range.contains(&r.cursor),
                _ => t == r.cursor,
            };
            if hot || current {
                b.panel(rect, 3., if hot { EDGE } else { tint(CYAN, 0.12) });
            }
            if current {
                b.panel([25., y - 12., 3., 24.], 1., CYAN);
            }
            current
        };
        if total {
            b.panel(
                rect,
                3.,
                if legacy {
                    tint(AMBER, 0.06)
                } else {
                    tint(MINT, 0.09)
                },
            );
        }
        if line > 0 {
            b.line(&[(31., y - 13.), (966., y - 13.)], LINE, 0.65);
        }
        let gap = !s.kind.is_filter() && matches!(row[6],Cell::Number(n,_) if n>0.);
        for (i, &j) in columns.iter().enumerate() {
            let cell = &row[j];
            let ink = if matches!(cell, Cell::Missing) {
                DIM
            } else if legacy {
                AMBER
            } else if gap && j == 6 {
                RED
            } else if total {
                MINT
            } else if active {
                CYAN
            } else if s.kind.is_filter() && j == 1 && s.kind == K::Filters {
                if matches!(row[3], Cell::Missing) {
                    AMBER
                } else {
                    MINT
                }
            } else if !s.kind.is_filter() && j == 5 {
                CYAN
            } else if j == 0 {
                INK
            } else {
                SOFT
            };
            if i == 0 {
                b.bold((40., y), display(cell), 14., ink);
            } else {
                b.end(
                    (right(i), y),
                    display(cell),
                    15.,
                    ink,
                    total || active || (!s.kind.is_filter() && j == 5),
                );
            }
        }
    }
}

fn quantity(c: &Cell) -> Option<f64> {
    if let Cell::Number(n, _) = c {
        Some(*n)
    } else {
        None
    }
}

fn summary(b: &mut Board, r: &Replay, s: &Statement) {
    b.panel([1000., 77., 360., 671.], 0., PANEL);
    b.line(&[(1000., 76.), (1000., 748.)], LINE, 1.);
    let filter = s.kind.is_filter();
    let instant = s.kind == K::Full;
    let data = &s.doc.rows[..s.times.len()];
    let (title, unit) = if filter {
        ("На промывку", "м³")
    } else if instant {
        ("Средний расход", "м³/ч")
    } else {
        ("Объём за период", "м³")
    };
    b.bold((1025., 113.), title, 21., INK);
    b.end((1335., 113.), unit, 16., SOFT, false);
    let values = |index: usize| data.iter().filter_map(move |row| quantity(&row[index]));
    let sum = |index| {
        let n = values(index).count();
        (n > 0).then(|| values(index).sum::<f64>() / if instant { n as f64 } else { 1. })
    };
    let total = if filter {
        sum(if s.kind == K::Filters { 4 } else { 3 })
    } else {
        sum(5)
    };
    let fmt = |v: Option<f64>| v.map_or_else(|| "—".into(), |x| number(x, 2));
    b.bold((1025., 163.), fmt(total), 32., MINT);
    b.label(
        (1026., 203.),
        if filter {
            "По расходомеру A·R3"
        } else {
            "Всего по R1 и R2"
        },
        16.,
        MUTED,
    );
    let bars: Vec<(Option<f64>, bool)> = match s.kind {
        K::Full => data
            .chunks(60)
            .map(|rows| {
                let valid = rows.iter().filter_map(|row| quantity(&row[5]));
                let n = valid.clone().count();
                ((n > 0).then(|| valid.sum::<f64>() / n as f64), n < 60)
            })
            .collect(),
        K::Filters => values(4).map(|v| (Some(v), false)).collect(),
        K::WashStats => values(3).map(|v| (Some(v), false)).collect(),
        _ => data
            .iter()
            .map(|row| (quantity(&row[5]), quantity(&row[6]).is_some_and(|n| n > 0.)))
            .collect(),
    };
    b.line(&[(1026., 232.), (1335., 232.)], LINE, 1.);
    let section = match s.kind {
        K::Filters => "Объём по циклам",
        K::WashStats => "Объём по фильтрам",
        K::Full => "Среднее по часам",
        K::Daily => "Объём по часам",
        _ => "Объём по суткам",
    };
    b.bold((1026., 265.), section, 17., INK);
    let peak = bars
        .iter()
        .filter_map(|(v, _)| *v)
        .fold(0., f64::max)
        .max(1.);
    let step = 308. / bars.len().max(1) as f32;
    for (i, (v, gap)) in bars.iter().enumerate() {
        let x = 1026. + step * i as f32;
        let h = (v.unwrap_or_default() / peak) as f32 * 95.;
        let w = (step - 3.).min(37.);
        let ink = if *gap { AMBER } else { CYAN };
        if h > 0. {
            b.panel([x + (step - w) / 2., 385. - h, w, h], 2., ink);
        }
        let label = match s.kind {
            K::Daily | K::Full => format!("{i:02}"),
            K::Filters | K::WashStats => format!("{}", i + 1),
            _ => format!("{:02}", s.times[i] / DAY + 1),
        };
        let stride = bars.len().div_ceil(6);
        if i % stride == 0 {
            b.center((x + step * 0.5, 403.), label, 13., MUTED, false);
        }
    }
    b.line(&[(1026., 386.), (1335., 386.)], EDGE, 1.);
    b.bold(
        (1026., 450.),
        if filter {
            "Статистика промывок"
        } else {
            "По расходомерам"
        },
        18.,
        INK,
    );
    let stats = if filter {
        let cycles: Vec<_> = r
            .data
            .washes
            .iter()
            .filter(|w| s.range.contains(&w.end))
            .collect();
        let minutes: usize = cycles.iter().map(|w| w.end - w.start).sum();
        let avg = total.map(|v| v / cycles.len().max(1) as f64);
        vec![
            ("Завершено циклов", cycles.len().to_string()),
            ("Всего минут", minutes.to_string()),
            ("Среднее, м³", fmt(avg)),
            (
                "Максимум, м³",
                fmt(cycles.iter().map(|w| w.volume).reduce(f64::max)),
            ),
        ]
    } else {
        (1..=4)
            .map(|i| {
                (
                    eshkakon_model::Channel::Flow(s.profile, i).name(),
                    fmt(sum(i as usize)),
                )
            })
            .collect()
    };
    for (i, (name, value)) in stats.iter().enumerate() {
        let y = 491. + 40. * i as f32;
        b.label((1026., y), *name, 16., SOFT);
        b.end((1335., y), value, 17., INK, true);
        b.line(&[(1026., y + 20.), (1335., y + 20.)], LINE, 1.);
    }
    let note = if filter {
        "Объём учтён при завершении цикла."
    } else if s.missing > 0 {
        "Жёлтым отмечены неполные интервалы."
    } else {
        "Все минуты получены."
    };
    b.label(
        (1026., 665.),
        note,
        14.,
        if s.missing > 0 && !filter {
            AMBER
        } else {
            MUTED
        },
    );
    b.label(
        (1026., 699.),
        "Печать открывает PDF для просмотра.",
        14.,
        MUTED,
    );
}
