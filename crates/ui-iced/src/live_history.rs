//! The collector owns its own calendar. The archived June controls and demo
//! volume reports must never be shown over readings from a running collector.
use crate::paint::*;
use eshkakon_model::{
    Demo, Format, Intent, Page, ReportAction, Source, clock,
    live_history::{Action, Day, History, mode_label},
    number,
};

fn button(b: &mut Board, rect: Rect, label: &str, action: Option<Intent>, selected: bool) {
    let [x, y, w, h] = rect;
    let hot = action.is_some_and(|intent| b.hot(rect, intent));
    let (bg, fg) = if selected {
        (tint(MINT, 0.13), MINT)
    } else if hot {
        (EDGE, INK)
    } else if action.is_none() {
        (PANEL, DIM)
    } else {
        (RAISED, SOFT)
    };
    b.panel(rect, 7., bg);
    b.center((x + w / 2., y + h / 2.), label, 15., fg, selected);
}

fn timestamp(ms: i64) -> String {
    format!("{}.{:03}", clock((ms / 1000) as u64), ms % 1000)
}

pub(super) fn draw(b: &mut Board, m: &Demo, receipt: Option<&Result<String, String>>) {
    let Some(h) = m.live_history() else { return };
    let w = b.layout.width;
    let reports = m.page() == Page::Reports;
    b.bold(
        (24., 111.),
        if reports {
            "Сводка за сутки"
        } else {
            "Архив показаний"
        },
        24.,
        INK,
    );
    b.label((268., 112.), "Профиль", 16., MUTED);
    for (x, src) in [(352., Source::A), (408., Source::B)] {
        button(
            b,
            [x, 94., 50., 36.],
            &format!("{src:?}"),
            Some(Intent::LiveHistory(Action::Select(src))),
            h.channel.source() == src,
        );
    }
    let Some(day) = &h.day else {
        b.center(
            (w / 2., 357.),
            format!(
                "Профиль {:?}  ·  {}",
                h.channel.source(),
                if h.loading {
                    "Чтение архива…"
                } else if h.error.is_some() {
                    "Архив недоступен"
                } else {
                    "Нет показаний"
                }
            ),
            24.,
            AMBER,
            true,
        );
        if h.loading {
            return;
        }
        b.center(
            (w / 2., 400.),
            h.error
                .as_deref()
                .unwrap_or("Выберите другой профиль или дождитесь первого блока показаний.")
                .chars()
                .take(92)
                .collect::<String>(),
            16.,
            SOFT,
            false,
        );
        button(
            b,
            [w / 2. - 88., 436., 176., 38.],
            "Обновить",
            Some(Intent::LiveHistory(Action::Latest)),
            false,
        );
        return;
    };
    button(
        b,
        [w - 460., 94., 42., 36.],
        "‹",
        day.previous
            .map(|_| Intent::LiveHistory(Action::PreviousDay)),
        false,
    );
    b.center(
        (w - 327., 112.),
        format!("{}  UTC", day.iso),
        17.,
        INK,
        true,
    );
    button(
        b,
        [w - 236., 94., 42., 36.],
        "›",
        day.next.map(|_| Intent::LiveHistory(Action::NextDay)),
        false,
    );
    button(
        b,
        [w - 180., 94., 156., 36.],
        "К последним",
        Some(Intent::LiveHistory(Action::Latest)),
        false,
    );

    b.label(
        (25., 155.),
        format!(
            "{}    /    ЭЛЕС-320    /    Блоков за сутки   {}",
            mode_label(&day.mode),
            number(day.total as f64, 0)
        ),
        16.,
        CYAN,
    );
    if let Some((first, last)) = day.received {
        b.end(
            (w - 24., 155.),
            format!(
                "Приём на ПК    {}  —  {} UTC",
                timestamp(first),
                timestamp(last)
            ),
            15.,
            MUTED,
            false,
        );
    }

    if reports {
        report(b, h, receipt);
    } else {
        archive(b, h, day);
    }
}

fn report(b: &mut Board, h: &History, receipt: Option<&Result<String, String>>) {
    let Some(sheet) = h.sheet() else {
        b.center(
            (b.layout.width / 2., 390.),
            "За выбранную дату нет записей",
            21.,
            AMBER,
            true,
        );
        return;
    };
    let w = b.layout.width;
    let mut x = 24.;
    for (label, width, cmd) in [
        ("CSV", 70., ReportAction::Export(Format::Csv)),
        ("Excel", 78., ReportAction::Export(Format::Xlsx)),
        ("PDF", 70., ReportAction::Export(Format::Pdf)),
        ("Печать", 90., ReportAction::Print),
        ("Папка", 84., ReportAction::Folder),
    ] {
        button(
            b,
            [x, 181., width, 35.],
            label,
            Some(Intent::Report(cmd)),
            false,
        );
        x += width + 8.;
    }
    b.end(
        (w - 25., 199.),
        "Пропуски исключены из расчёта среднего",
        15.,
        MUTED,
        false,
    );
    let doc = &sheet.doc;
    let top = 232.;
    let right = w - 42.;
    let interval = (right - 322.) / 4.7;
    // The exported first column is the date already shown in the date selector.
    let x = [
        43.,
        322. + interval * 0.7,
        right - 3. * interval,
        right - 2. * interval,
        right - interval,
        right,
    ];
    b.panel(
        [24., top, w - 48., 43. + doc.rows.len() as f32 * 36.],
        11.,
        PANEL,
    );
    for (i, col) in doc.columns.iter().skip(1).enumerate() {
        if i == 0 {
            b.bold((x[i], top + 21.), col, 15., MUTED);
        } else {
            b.end((x[i], top + 21.), col, 15., MUTED, true);
        }
    }
    for (j, row) in doc.rows.iter().enumerate() {
        let y = top + 43. + j as f32 * 36.;
        b.line(&[(35., y), (w - 35., y)], LINE, 1.);
        for (i, cell) in row.iter().skip(1).enumerate() {
            if i == 0 {
                b.label((x[i], y + 18.), cell.display(), 16., SOFT);
            } else {
                let ink = if matches!(cell, eshkakon_model::Cell::Missing) {
                    DIM
                } else if i == 1 {
                    MUTED
                } else if i == 4 {
                    MINT
                } else {
                    INK
                };
                b.end((x[i], y + 18.), cell.display(), 16., ink, i == 4);
            }
        }
    }
    b.label(
        (25., 697.),
        "Прочерк означает отсутствие данных. Значения расхода приведены в м³/ч.",
        15.,
        SOFT,
    );
    if let Some(result) = receipt {
        match result {
            Ok(msg) => b.label((25., 724.), msg, 15., MINT),
            Err(msg) => b.label(
                (25., 724.),
                msg.chars().take(100).collect::<String>(),
                14.,
                RED,
            ),
        }
    }
}

fn archive(b: &mut Board, h: &History, day: &Day) {
    let c = h.channel;
    let right = b.layout.width - 24.;
    let x = 314.;
    let width = right - x;

    b.panel([24., 182., 270., 494.], 11., PANEL);
    b.bold((41., 208.), "Канал", 17., INK);
    for (i, s) in day.summaries.iter().enumerate() {
        let y = 249. + i as f32 * 40.;
        let rect = [32., y - 18., 254., 36.];
        let hot = b.hot(rect, Intent::LiveHistory(Action::Channel(s.channel)));
        let active = s.channel == c;
        if active || hot {
            b.panel(rect, 7., if active { tint(MINT, 0.12) } else { RAISED });
        }
        b.bold(
            (42., y),
            s.channel.code(),
            15.,
            if active { MINT } else { MUTED },
        );
        b.label(
            (102., y),
            s.channel.name(),
            15.,
            if active { MINT } else { SOFT },
        );
    }
    b.panel([x, 182., width, 147.], 11., PANEL);
    b.bold(
        (x + 18., 208.),
        format!("{}   {}  ·  {}", c.code(), c.name(), c.unit()),
        18.,
        INK,
    );
    if let Some(s) = day.summaries.iter().find(|r| r.channel == c) {
        b.end(
            (right - 18., 208.),
            format!("Замеров за сутки   {}", number(s.count as f64, 0)),
            15.,
            SOFT,
            false,
        );
        for (i, label) in ["Минимум", "Среднее", "Максимум"].iter().enumerate()
        {
            let xx = x + 18. + (width - 20.) / 3. * i as f32;
            b.label((xx, 252.), *label, 15., MUTED);
            let d = c.decimals().max(2);
            b.bold(
                (xx, 292.),
                s.stats[i].map_or_else(|| "—".into(), |v| number(v, d)),
                25.,
                if i == 1 { MINT } else { INK },
            );
        }
    }

    let cols = [
        x + 17.,
        x + width * 0.31,
        x + width * 0.48,
        x + width * 0.7,
        right - 18.,
    ];
    b.panel([x, 343., width, 333.], 11., PANEL);
    b.bold((cols[0], 365.), "Приём, UTC", 15., MUTED);
    for (i, s) in ["Сеанс", "№ пакета", "Значение", "Промывка"]
        .iter()
        .enumerate()
    {
        b.end((cols[i + 1], 365.), *s, 15., MUTED, true);
    }
    for (i, row) in day.rows.iter().enumerate() {
        let y = 386. + i as f32 * 32.;
        b.line(&[(x + 14., y), (right - 14., y)], LINE, 1.);
        let y = y + 16.;
        b.label((cols[0], y), timestamp(row.key.0), 15., SOFT);
        b.end((cols[1], y), row.run.to_string(), 15., SOFT, false);
        b.end((cols[2], y), row.seq.to_string(), 15., SOFT, false);
        b.end(
            (cols[3], y),
            row.value
                .map_or_else(|| "—".into(), |v| number(v, c.decimals().max(2))),
            17.,
            CYAN,
            true,
        );
        let wash = match row.washing.count_ones() {
            0 => "—".into(),
            1 => format!("№ {}", row.washing.trailing_zeros() + 1),
            n => format!("Фильтров {n}"),
        };
        b.end(
            (cols[4], y),
            wash,
            15.,
            if row.washing == 0 { DIM } else { AMBER },
            false,
        );
    }
    b.label(
        (25., 710.),
        "Сначала новые записи. Прочерк в показаниях означает пропуск.",
        15.,
        SOFT,
    );
    button(
        b,
        [right - 300., 692., 96., 36.],
        "‹  Новее",
        (h.page() > 1).then_some(Intent::LiveHistory(Action::Newer)),
        false,
    );
    b.center(
        (right - 150., 710.),
        format!("Стр. {}", h.page()),
        15.,
        MUTED,
        true,
    );
    button(
        b,
        [right - 96., 692., 96., 36.],
        "Ранее  ›",
        day.older.map(|_| Intent::LiveHistory(Action::Older)),
        false,
    );
}
