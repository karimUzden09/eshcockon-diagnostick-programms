use crate::paint::*;
use eshkakon_model::{Demo, Input, Intent, Live, Source, State, clock};

fn trimmed(s: &str, limit: usize) -> String {
    if s.chars().count() <= limit {
        return s.into();
    }
    let tail = s
        .chars()
        .skip(s.chars().count() - limit + 1)
        .collect::<String>();
    format!("…{tail}")
}

pub(super) fn chooser(b: &mut Board, m: &Demo) {
    let width = b.layout.width;
    let x = (width - 690.) * 0.5;
    for row in 0..24 {
        for column in 0..(width / 32.) as usize {
            b.dot(
                (16. + column as f32 * 32., 89. + row as f32 * 32.),
                1.,
                LINE,
            );
        }
    }
    b.panel([0., 0., width, 76.], 0., BAR);
    super::chrome::mark(b);
    b.bold((77., 28.), "Эшкакон", 24., INK);
    b.label((78., 52.), "Очистные сооружения", 14., MUTED);
    for rect in [
        [0., 0., width, 156.],
        [0., 668., width, 156.],
        [0., 156., x, 512.],
        [width - x, 156., x, 512.],
    ] {
        b.hot(rect, Intent::Back);
    }
    b.panel([x, 156., 690., 512.], 16., PANEL);
    b.border([x, 156., 690., 512.], 16., EDGE, 1.);
    b.bold((x + 30., 197.), "Источник данных", 26., INK);
    let r = [x + 593., 178., 68., 34.];
    let hot = b.hot(r, Intent::Back);
    b.panel(r, 7., if hot { EDGE } else { RAISED });
    b.center((x + 627., 195.), "Esc  ×", 15., SOFT, true);
    for (i, (mode, name, caption)) in [
        (
            Input::Simulation,
            "Имитация",
            "Сценарии на схеме и демонстрационный архив за июнь 2025 года",
        ),
        (
            Input::Emulator,
            "Эмулятор ЭЛЕС-320",
            "Два профиля, сборщик и своя база SQLite. Порты не используются.",
        ),
        (
            Input::Database,
            "База сборщика",
            if m.database_path().ends_with("eles-example.sqlite") {
                "Откройте готовый пример или перетащите свою базу SQLite в окно."
            } else {
                "Только чтение. Для смены базы перетащите другой файл SQLite в окно."
            },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 235. + i as f32 * 104.;
        let r = [x + 28., y, 634., 92.];
        let hot = b.hot(r, Intent::SelectInput(mode));
        let active = m.input() == mode;
        let ink = if active {
            MINT
        } else if hot {
            CYAN
        } else {
            INK
        };
        b.panel(
            r,
            10.,
            if active {
                tint(MINT, 0.08)
            } else if hot {
                RAISED
            } else {
                BAR
            },
        );
        b.border(
            r,
            10.,
            if active || hot { tint(ink, 0.65) } else { LINE },
            1.,
        );
        b.ring((x + 54., y + 29.), 8., ink, 1.6);
        if active {
            b.dot((x + 54., y + 29.), 4., ink);
        }
        b.bold((x + 77., y + 29.), name, 19., ink);
        b.end(
            (x + 640., y + 29.),
            if active {
                "Выбрано"
            } else {
                "Выбрать  ›"
            },
            15.,
            if hot || active { ink } else { MUTED },
            true,
        );
        b.label((x + 77., y + 62.), caption, 15., SOFT);
    }
    let path = m.live().map_or_else(|| m.database_path(), Live::path);
    b.label(
        (x + 30., 567.),
        if m.input() == Input::Emulator {
            "База эмулятора"
        } else {
            "Файл сборщика"
        },
        14.,
        MUTED,
    );
    b.label(
        (x + 30., 593.),
        trimmed(&path.to_string_lossy(), 70),
        15.,
        INK,
    );
    if let Some(error) = m.live().and_then(Live::error) {
        b.label((x + 30., 632.), trimmed(error, 70), 15., RED);
    } else {
        b.label(
            (x + 30., 632.),
            "При смене источника встроенный эмулятор останавливается.",
            15.,
            MUTED,
        );
    }
}

pub(super) fn footer(b: &mut Board, m: &Demo, live: &Live) {
    let wide = b.layout.wide;
    let owned = m.input() == Input::Emulator;
    let action = if owned {
        Intent::ToggleEmulator
    } else {
        Intent::Sources
    };
    let text = if !owned {
        "Выбрать базу"
    } else if live.running() {
        "Остановить"
    } else {
        "Запустить"
    };
    let r = [22., 765., 144., 42.];
    let hot = b.hot(r, action);
    let color = if live.running() { AMBER } else { MINT };
    b.panel(
        r,
        8.,
        if hot {
            tint(color, 0.24)
        } else {
            tint(color, 0.1)
        },
    );
    b.border(r, 8., tint(color, 0.5), 1.);
    b.center((94., 786.), text, 16., color, true);
    if let Some(err) = live.error() {
        b.bold(
            (193., 775.),
            trimmed(err, if wide { 110 } else { 79 }),
            16.,
            RED,
        );
        b.label(
            (193., 800.),
            if owned {
                "Проверьте доступ к файлу и другие запущенные копии программы."
            } else {
                "Перетащите в окно базу ЭЛЕС или смените источник по F2."
            },
            15.,
            SOFT,
        );
        return;
    }
    for src in [Source::A, Source::B] {
        let Some(p) = live.profile(src) else { continue };
        let x = 198. + src.index() as f32 * if wide { 380. } else { 275. };
        let color = match p.state {
            State::Online => MINT,
            State::Error | State::Stale => RED,
            State::Waiting => AMBER,
            _ => MUTED,
        };
        b.dot((x, 774.), 4.5, color);
        b.bold(
            (x + 14., 774.),
            format!("{src:?}   {}", p.state.label()),
            16.,
            color,
        );
        b.label(
            (x + if wide { 185. } else { 151. }, 774.),
            format!("CRC   {}", p.errors),
            14.,
            if p.errors > 0 { AMBER } else { MUTED },
        );
        let stamp = p.last.as_ref().map_or_else(
            || "Замеров нет".into(),
            |point| {
                let time = clock((point.at_ms / 1000).rem_euclid(86400) as u64);
                let age = live.age(src).unwrap_or_default();
                if age >= 86400 {
                    format!("{} дн. назад  ·  {time} UTC", age / 86400)
                } else {
                    format!("Замер   {time} UTC")
                }
            },
        );
        b.label((x + 14., 799.), stamp, 14., SOFT);
    }
    let end = b.layout.width - 24.;
    b.end(
        (end, 774.),
        if wide {
            "Калибровка не подтверждена"
        } else {
            "Проверить калибровку"
        },
        15.,
        AMBER,
        true,
    );
    let name = live
        .path()
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    b.end(
        (end, 799.),
        trimmed(&name, if wide { 38 } else { 23 }),
        14.,
        MUTED,
        false,
    );
}
