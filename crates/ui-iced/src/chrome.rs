use crate::paint::*;
use eshkakon_model::{
    DAY, Demo, EventKind, HistoryAction, Intent, Page, Replay, SCENARIOS, Scenario, Source, clock,
    hhmm, scenario_name,
};
use iced::{Color, widget::canvas::Path};

pub(super) fn mark(b: &mut Board) {
    let water = Path::new(|p| {
        p.move_to(pt((44., 14.)));
        p.bezier_curve_to(pt((40., 21.)), pt((26., 32.)), pt((26., 43.)));
        p.bezier_curve_to(pt((26., 65.)), pt((62., 65.)), pt((62., 43.)));
        p.bezier_curve_to(pt((62., 32.)), pt((48., 21.)), pt((44., 14.)));
        p.close();
    });
    b.f.fill(&water, MINT);
    for y in [40., 47.] {
        let wave = Path::new(|p| {
            p.move_to(pt((25., y)));
            p.bezier_curve_to(pt((40., y - 10.)), pt((46., y + 10.)), pt((63., y)));
        });
        b.f.stroke(&wave, stroke(BAR, 3.2));
    }
}

fn nav_icon(b: &mut Board, page: Page, x: f32, ink: Color) {
    match page {
        Page::Scheme => {
            b.line(
                &[(x - 7., 34.), (x - 7., 40.), (x + 7., 40.), (x + 7., 45.)],
                ink,
                1.8,
            );
            for (xx, y) in [(x - 7., 32.), (x + 7., 45.), (x + 7., 32.)] {
                b.panel([xx - 2.8, y - 2.8, 5.6, 5.6], 1.3, ink);
            }
            b.line(&[(x + 7., 34.), (x + 7., 40.)], ink, 1.8);
        }
        Page::Readings => {
            for (i, h) in [7., 16., 11.].into_iter().enumerate() {
                let xx = x - 7. + 7. * i as f32;
                b.line(&[(xx, 46.), (xx, 46. - h)], ink, 3.);
            }
        }
        Page::Journal => {
            b.border([x - 8., 29., 16., 18.], 2., ink, 1.6);
            for h in [34., 38., 42.] {
                b.line(&[(x - 4., h), (x + 4., h)], ink, 1.4);
            }
        }
        Page::Reports => {
            b.border([x - 9., 30., 18., 16.], 2., ink, 1.6);
            b.line(&[(x - 9., 35.), (x + 9., 35.)], ink, 1.4);
            b.line(&[(x - 9., 40.5), (x + 9., 40.5)], ink, 1.4);
            b.line(&[(x - 3., 35.), (x - 3., 46.)], ink, 1.4);
        }
        Page::Archive => {
            b.ring((x, 38.), 9., ink, 1.7);
            b.line(&[(x, 32.5), (x, 38.), (x + 4., 40.5)], ink, 1.8);
        }
    }
}

pub fn bars(b: &mut Board, m: &Demo) {
    let width = b.layout.width;
    let wide = b.layout.wide;
    b.panel([0., 0., width, 76.], 0., BAR);
    b.line(&[(0., 76.), (width, 76.)], LINE, 1.);
    mark(b);
    b.bold((77., 28.), "Эшкакон", 24., INK);
    let mut x = if wide { 326. } else { 225. };
    for (page, name, full, compact) in [
        (Page::Scheme, "Мнемосхема", 166., 116.),
        (Page::Readings, "Показания", 148., 105.),
        (Page::Journal, "Журнал", 124., 82.),
        (Page::Archive, "Архив", 122., 75.),
        (Page::Reports, "Ведомости", 155., 108.),
    ] {
        let w = if wide { full } else { compact };
        let active = m.page() == page;
        let hot = b.hot([x, 4., w, 70.], Intent::Navigate(page));
        if hot {
            b.panel([x + 1., 12., w - 2., 52.], 8., RAISED);
        }
        let ink = if active {
            MINT
        } else if hot {
            INK
        } else {
            MUTED
        };
        if active {
            b.panel([x + 8., 73., w - 16., 3.], 1., MINT);
        }
        if wide {
            nav_icon(b, page, x + 24., ink);
            b.bold((x + 44., 38.), name, 16., ink);
        } else {
            b.center((x + w / 2., 38.), name, 14., ink, true);
        }
        x += w;
    }
    let (status, col) = if let Some(live) = m.live() {
        (live.mode(), if live.error().is_some() { RED } else { CYAN })
    } else if m.replay().is_some() {
        ("Архив · демо", CYAN)
    } else if m.paused() {
        ("Пауза", AMBER)
    } else {
        ("Имитация", MINT)
    };
    let mode = [width - 278., 19., 148., 38.];
    let hot = b.hot(mode, Intent::Sources);
    b.panel(mode, 9., tint(col, if hot { 0.22 } else { 0.1 }));
    b.border(mode, 9., tint(col, 0.35), 1.);
    b.center((mode[0] + 65., 38.), status, 15., col, true);
    let xx = mode[0] + 130.;
    b.line(&[(xx - 4., 36.), (xx, 40.), (xx + 4., 36.)], col, 1.8);
    b.panel([0., 748., width, 76.], 0., BAR);
    b.line(&[(0., 748.), (width, 748.)], EDGE, 1.);
    let hint = if let Some(live) = m.live() {
        b.end((width - 21., 28.), clock(m.now().seconds), 21., INK, true);
        b.end((width - 21., 51.), "UTC", 13., MUTED, true);
        super::sources::footer(b, m, live);
        hot.then_some("Источник  ·  F2")
    } else if let Some(r) = m.replay() {
        let date = format!("{:02}.06.2025", r.day());
        b.end((width - 25., 26.), hhmm(r.cursor), 23., INK, true);
        b.end((width - 25., 51.), &date, 15., MUTED, false);
        replay_controls(b, m, r, &date).or(hot.then_some("Источник  ·  F2"))
    } else {
        b.end((width - 25., 38.), clock(m.now().seconds), 23., INK, true);
        controls(b, m).or(hot.then_some("Источник  ·  F2"))
    };
    b.label(
        (78., 52.),
        hint.unwrap_or("Очистные сооружения"),
        if wide { 14. } else { 12. },
        if hint.is_some() { MINT } else { MUTED },
    );
}

fn transport(b: &mut Board, m: &Demo) -> (f32, Option<&'static str>) {
    let mut hint = None;
    let mut x = 22.;
    let y = 786.;
    let replay = m.replay();
    let previous = Intent::History(HistoryAction::Shift(-1));
    let actions = if replay.is_some() {
        [
            previous,
            Intent::TogglePause,
            Intent::Step,
            Intent::NextSpeed,
        ]
    } else {
        [
            Intent::TogglePause,
            Intent::Step,
            Intent::NextSpeed,
            Intent::Reset,
        ]
    };
    for i in actions {
        let w = match i {
            Intent::NextSpeed if replay.is_some() => 90.,
            Intent::NextSpeed => 59.,
            _ => 42.,
        };
        let r = [x, y - 20., w, 40.];
        let disabled = replay.is_some_and(|r| {
            (i == previous && r.cursor == 0)
                || (i == Intent::Step && r.cursor + 1 == r.data.frames.len())
        });
        let hot = !disabled && b.hot(r, i);
        if hot {
            hint = Some(match i {
                Intent::TogglePause if replay.is_some() && m.paused() => "Воспроизвести",
                Intent::TogglePause if m.paused() => "Продолжить имитацию",
                Intent::TogglePause => "Пауза  ·  Пробел",
                Intent::History(_) => "На минуту назад",
                Intent::Step if replay.is_some() => "На минуту вперёд",
                Intent::Step => "Шаг на одну секунду",
                Intent::NextSpeed => "Сменить скорость",
                Intent::Reset => "Начать сеанс заново",
                _ => unreachable!(),
            });
        }
        let primary = i == Intent::TogglePause;
        b.panel(
            r,
            8.,
            if primary {
                if hot { INK } else { MINT }
            } else if hot {
                EDGE
            } else {
                RAISED
            },
        );
        let ink = if disabled {
            DIM
        } else if primary {
            BG
        } else {
            INK
        };
        let middle = x + w / 2.;
        match i {
            Intent::TogglePause if !m.paused() => {
                for dx in [-5., 2.] {
                    b.panel([middle + dx, y - 8., 3.5, 16.], 1., ink);
                }
            }
            Intent::TogglePause | Intent::Step | Intent::History(_) => {
                let dir = if i == previous { -1. } else { 1. };
                let xx = if primary { middle } else { middle - 3. * dir };
                b.fill(
                    &[
                        (xx - 4. * dir, y - 8.),
                        (xx + 7. * dir, y),
                        (xx - 4. * dir, y + 8.),
                    ],
                    ink,
                );
                if !primary {
                    let bar = middle + 7. * dir;
                    b.line(&[(bar, y - 7.), (bar, y + 7.)], ink, 2.4);
                }
            }
            Intent::NextSpeed if replay.is_some() => {
                b.center((middle, y), format!("{} мин/с", m.speed()), 15., ink, true)
            }
            Intent::NextSpeed => b.center((middle, y), format!("{}×", m.speed()), 17., ink, true),
            Intent::Reset => {
                let arc = Path::new(|p| {
                    p.move_to(pt((middle - 8., y - 3.)));
                    p.bezier_curve_to(
                        pt((middle - 3., y - 14.)),
                        pt((middle + 12., y - 8.)),
                        pt((middle + 8., y + 3.)),
                    );
                    p.bezier_curve_to(
                        pt((middle + 5., y + 11.)),
                        pt((middle - 5., y + 11.)),
                        pt((middle - 8., y + 4.)),
                    );
                });
                b.f.stroke(&arc, stroke(ink, 2.));
                b.line(
                    &[
                        (middle - 8., y - 9.),
                        (middle - 8., y - 3.),
                        (middle - 2., y - 3.),
                    ],
                    ink,
                    2.,
                );
            }
            _ => {}
        }
        x += w + 7.;
    }
    (x, hint)
}

fn controls(b: &mut Board, m: &Demo) -> Option<&'static str> {
    let (mut x, hint) = transport(b, m);
    let wide = b.layout.wide;
    let y = 786.;
    x += if wide { 27. } else { 8. };
    if wide {
        b.label((x, y), "Сценарий", 15., MUTED);
        x += 88.;
    }
    for (i, scenario) in SCENARIOS.into_iter().enumerate() {
        let w = [151., 111., 105., 115., 115.][i] - if wide { 0. } else { 7. };
        let r = [x, y - 19., w, 38.];
        let active = m.scenario() == scenario;
        let hot = b.hot(r, Intent::Simulate(scenario));
        let col = match scenario {
            Scenario::LossA | Scenario::LossB => RED,
            Scenario::Wash | Scenario::Turbidity => AMBER,
            _ => MINT,
        };
        let ink = if active {
            col
        } else if hot {
            INK
        } else {
            SOFT
        };
        if active || hot {
            b.panel(r, 7., if active { tint(col, 0.1) } else { RAISED });
        }
        b.border(r, 7., if active { tint(col, 0.65) } else { LINE }, 1.);
        b.center(
            (x + w / 2., y),
            scenario_name(scenario),
            if wide { 15. } else { 14. },
            ink,
            active,
        );
        x += w + 6.;
    }
    connection_status(b, m, b.layout.width - if wide { 256. } else { 137. }, wide);
    hint
}

fn connection_status(b: &mut Board, m: &Demo, mut xx: f32, wide: bool) {
    let y = 786.;
    for src in [Source::A, Source::B] {
        let online = m.now().online(src);
        let c = if online { MINT } else { RED };
        b.dot((xx, y), 5., c);
        let title = if wide {
            format!("{src:?}   {}", if online { "В сети" } else { "Обрыв" })
        } else {
            format!("{src:?}")
        };
        b.bold((xx + 13., y), title, 15., if online { SOFT } else { RED });
        xx += if wide {
            127.
        } else if m.replay().is_some() {
            45.
        } else {
            62.
        };
    }
}

fn replay_controls(b: &mut Board, m: &Demo, r: &Replay, date: &str) -> Option<&'static str> {
    let (_, mut hint) = transport(b, m);
    let width = b.layout.width;
    let y = 786.;
    for (x, days, disabled, label) in [
        (287., -1, r.day() == 1, "Предыдущий день"),
        (
            437.,
            1,
            r.cursor + DAY >= r.data.frames.len(),
            "Следующий день",
        ),
    ] {
        let rect = [x - 17., y - 20., 34., 40.];
        let hot = !disabled
            && b.hot(
                rect,
                Intent::History(HistoryAction::Shift(days * DAY as i32)),
            );
        if hot {
            hint = Some(label);
        }
        b.panel(rect, 7., if hot { EDGE } else { RAISED });
        let dx = 3. * days as f32;
        b.line(
            &[(x - dx, y - 6.), (x + dx, y), (x - dx, y + 6.)],
            if disabled { DIM } else { INK },
            2.,
        );
    }
    let rect = [308., y - 20., 108., 40.];
    let hot = b.hot(rect, Intent::Navigate(Page::Archive));
    if hot {
        hint = Some("Открыть архив");
    }
    b.panel(rect, 7., if hot { EDGE } else { RAISED });
    b.center((362., y), date, 16., INK, true);

    let right = width - if b.layout.wide { 270. } else { 174. };
    if timeline(b, r, 476., right) {
        hint = Some("Выбрать время");
    }
    if b.layout.wide {
        connection_status(b, m, width - 241., false);
    }
    let rect = [width - 150., y - 20., 128., 40.];
    let hot = b.hot(rect, Intent::SwitchMode);
    if hot {
        hint = Some("К имитации");
        b.panel(rect, 8., tint(MINT, 0.1));
    }
    b.border(rect, 8., if hot { MINT } else { EDGE }, 1.);
    b.center((width - 86., y), "К имитации", 15., MINT, true);
    hint
}

fn timeline(b: &mut Board, r: &Replay, left: f32, right: f32) -> bool {
    let start = r.day_start();
    let end = start + DAY - 1;
    let width = right - left;
    let x = |minute: usize| left + width * (minute - start) as f32 / (end - start) as f32;
    let hot = b.hot(
        [left, 756., width, 59.],
        Intent::History(HistoryAction::Scrub(start, end)),
    );
    let y = 781.;
    let cursor = x(r.cursor);
    b.line(&[(left, y), (right, y)], if hot { DIM } else { EDGE }, 5.);
    b.line(&[(left, y), (cursor, y)], CYAN, 5.);
    for hour in [0, 6, 12, 18, 24] {
        let xx = left + width * hour as f32 / 24.;
        b.line(&[(xx, y + 6.), (xx, y + 10.)], DIM, 1.);
        b.center((xx, y + 22.), format!("{hour:02}"), 13., MUTED, false);
    }
    for wash in r.washes() {
        let xx = x(wash.start);
        b.line(&[(xx, y - 14.), (xx, y - 9.)], AMBER, 2.5);
    }
    for event in r
        .data
        .events
        .iter()
        .filter(|e| e.kind == EventKind::Loss && (start..=end).contains(&e.minute))
    {
        b.dot((x(event.minute), y - 12.), 4., RED);
    }
    b.dot((cursor, y), if hot { 8. } else { 7. }, INK);
    b.ring((cursor, y), 7., CYAN, 2.);
    hot
}
