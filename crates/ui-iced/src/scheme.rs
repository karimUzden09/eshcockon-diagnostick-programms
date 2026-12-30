//! Composite of the two 800×600 Eshkakon views. Connections are a schematic,
//! not a hydraulic solver. All hit targets open read-only readings.
use crate::paint::*;
use eshkakon_model::{
    Channel::{self, *},
    Demo, Detail, Filter, Intent,
    Source::*,
    clock, number,
};
use iced::{
    Color, Point,
    widget::canvas::{Path, gradient},
};

mod pipes;

// A bow-tie on a pipe indicates a measurement point, never a valve control.
fn meter(b: &mut Board, (x, y): Pt, c: Color, horizontal: bool) {
    b.dot((x, y), 17., BG);
    b.ring((x, y), 15., tint(c, 0.65), 1.6);
    b.dot((x, y), 13., tint(c, 0.09));
    for d in [1., -1.] {
        let a = if horizontal {
            (x + d * 8., y - 8.)
        } else {
            (x - 8., y + d * 8.)
        };
        let z = if horizontal {
            (x + d * 8., y + 8.)
        } else {
            (x + 8., y + d * 8.)
        };
        let v = [a, z, (x, y), a];
        b.fill(&v, tint(c, 0.32));
        b.line(&v, c, 1.8);
    }
    b.dot((x, y), 2.3, c);
}

fn tank(b: &mut Board, m: &Demo, r: Rect, c: Channel, title: &str, capacity: &str, color: Color) {
    let [x, y, w, h] = r;
    let compact = matches!(c, Section(_));
    let hot = b.channel(if compact { r } else { [x, y - 31., w, h + 31.] }, c);
    let on = m.value(c).is_some();
    let ink = if on { color } else { DIM };
    let center = x + w / 2.;
    if !compact {
        b.bold((x + 1., y - 19.), title, 17., if hot { color } else { INK });
        b.end((x + w - 1., y - 19.), capacity, 15., MUTED, false);
    }
    if compact {
        if hot {
            b.panel([x + 2., y + 2., w - 4., h - 4.], 4., tint(INK, 0.1));
        }
    } else {
        b.panel(r, 8., iced::color!(0x11283a));
    }
    let overflow = m
        .live()
        .and_then(|live| match (live.overflow(A, c), live.overflow(B, c)) {
            (Some(true), Some(true)) => Some("Перелив  ·  A и B"),
            (Some(true), _) => Some("Перелив  ·  A"),
            (_, Some(true)) => Some("Перелив  ·  B"),
            _ => None,
        });
    let water_line = m
        .demo_fill(c)
        .filter(|p| *p > 0.)
        .map(|fraction| y + 3. + (h - 6.) * (1. - fraction));
    if let Some(surface) = water_line {
        // Flatten the wave near either edge, so neither the surface nor the
        // gradient escapes the tank, even at 0% or 100% of the demo range.
        let depth = y + h - 3. - surface;
        let amplitude = depth.min(surface - y - 3.).clamp(0., 3.3) / 3.3;
        let phase = m.now().seconds as f32 * 0.52;
        let waves = |p: &mut iced::widget::canvas::path::Builder| {
            for i in 0..=50 {
                let t = i as f32 / 50.;
                let wave = surface
                    + amplitude
                        * ((t * 11. + phase).sin() * 2.2 + (t * 19. - phase * 0.8).cos() * 1.1);
                let point = Point::new(x + 3. + (w - 6.) * t, wave);
                if i == 0 {
                    p.move_to(point);
                } else {
                    p.line_to(point);
                }
            }
        };
        let pool = Path::new(|p| {
            waves(p);
            let right = pt((x + w - 3., y + h - 3.));
            let left = pt((x + 3., y + h - 3.));
            if depth >= 9. {
                p.arc_to(right, left, 5.);
                p.arc_to(left, pt((x + 3., y + 4.)), 5.);
            } else {
                p.line_to(right);
                p.line_to(left);
            }
            p.close();
        });
        let gradient = gradient::Linear::new(pt((x, surface)), pt((x, y + h)))
            .add_stop(0., tint(ink, 0.46))
            .add_stop(1., tint(ink, 0.11));
        b.f.fill(&pool, gradient);
        b.f.stroke(&Path::new(waves), stroke(ink, 1.6));
    }
    if !compact {
        b.border(
            r,
            8.,
            if overflow.is_some() {
                RED
            } else if hot {
                INK
            } else {
                tint(ink, 0.8)
            },
            if hot || overflow.is_some() { 2.3 } else { 1.5 },
        );
        if m.live().is_none() {
            for j in 0..=8 {
                let yy = y + 11. + j as f32 * (h - 22.) / 8.;
                let length = if j % 4 == 0 { 12. } else { 6. };
                b.line(&[(x + 6., yy), (x + 6. + length, yy)], tint(ink, 0.72), 1.5);
            }
        }
    }
    let display = if on {
        format!("{} м", m.reading(c))
    } else {
        "Нет связи".into()
    };
    let text = if on { INK } else { RED };
    if compact {
        b.center((center, y + 16.), c.name(), 14., SOFT, false);
        b.center(
            (center, y + 44.),
            display,
            if on { 18. } else { 14. },
            text,
            true,
        );
    } else if c == Reservoir {
        // Keep the animated water line behind a dark backing when it passes
        // through either of the two reservoir labels.
        if let Some(line) = water_line {
            let surface = line - y;
            for (offset, half_width, height) in [(21., 83., 30.), (h - 18., 99., 24.)] {
                if (offset - surface).abs() < height / 2. + 3. {
                    b.panel(
                        [
                            center - half_width,
                            y + offset - height / 2.,
                            2. * half_width,
                            height,
                        ],
                        5.,
                        tint(BAR, 0.82),
                    );
                }
            }
        }
        b.center(
            (center, y + if on { 21. } else { h / 2. }),
            display,
            24.,
            text,
            true,
        );
        if m.live().is_some() && on {
            b.center(
                (center, y + h - 18.),
                "B·D3   ·   проверить шкалу",
                15.,
                AMBER,
                false,
            );
        } else if let Some(volumes) = m.volumes() {
            b.center(
                (center, y + h - 18.),
                format!("V  {} м³   ·   B", number(volumes[1], 0)),
                17.,
                INK,
                true,
            );
        }
    } else if let Some(label) = overflow {
        b.center((center, y + 28.), display, 23., text, true);
        b.panel([x + 8., y + 51., w - 16., 32.], 5., tint(RED, 0.15));
        b.center((center, y + 67.), label, 17., RED, true);
    } else {
        let baseline = if !on || m.live().is_some() {
            0.5
        } else if c == Tank300 {
            0.32
        } else {
            0.68
        };
        b.center((center + 4., y + h * baseline), display, 24., text, true);
    }
}

fn filters(b: &mut Board, m: &Demo) {
    b.center((518., 422.), "Фильтры", 17., INK, true);
    b.panel([298., 443., 442., 120.], 9., PANEL);
    b.border([298., 443., 442., 120.], 9., EDGE, 1.3);
    for n in 1..=12 {
        let x = 307. + 71. * ((n - 1) % 6) as f32;
        let y = 452. + 54. * ((n - 1) / 6) as f32;
        let r = [x, y, 64., 48.];
        let hot = b.hot(r, Intent::Inspect(Detail::Filter(n)));
        let col = match m.filter(n) {
            Some(Filter::Washing) => AMBER,
            Some(Filter::Filtering) => MINT,
            Some(Filter::Standby) => MUTED,
            None => DIM,
        };
        let washing = m.filter(n) == Some(Filter::Washing);
        b.panel(
            r,
            5.,
            if washing {
                AMBER
            } else {
                tint(col, if hot { 0.25 } else { 0.09 })
            },
        );
        b.border(
            r,
            5.,
            if hot { INK } else { tint(col, 0.56) },
            if hot { 2. } else { 1. },
        );
        let ink = if washing { BG } else { col };
        let caption = if m.filter(n).is_some() {
            format!("{n:02}")
        } else {
            format!("{n} ?")
        };
        b.center(
            (x + 32., y + 18.),
            caption,
            18.,
            if washing { BG } else { INK },
            true,
        );
        if washing {
            for offset in [0., 5.] {
                let points: Vec<_> = (0..23)
                    .map(|p| {
                        (
                            x + 21. + p as f32,
                            y + 33. + offset + 1.6 * (p as f32 * 0.48).sin(),
                        )
                    })
                    .collect();
                b.line(&points, ink, 1.6);
            }
        } else if m.filter(n) == Some(Filter::Standby) {
            b.line(&[(x + 25., y + 36.), (x + 39., y + 36.)], ink, 2.);
        } else {
            for j in 0..9 {
                let xx = x + 12. + j as f32 * 5.;
                b.line(&[(xx, y + 34.), (xx, y + 39.)], tint(ink, 0.75), 1.6);
            }
        }
    }
    if m.live().is_some() && m.now().online(A) {
        let active = (1..=12)
            .filter(|&n| m.filter(n) == Some(Filter::Washing))
            .map(|n| n.to_string())
            .collect::<Vec<_>>();
        let (caption, color) = if active.is_empty() {
            ("Нет сигналов промывки".to_string(), MINT)
        } else {
            (format!("Промывка   ·   № {}", active.join(", ")), AMBER)
        };
        b.center((518., 588.), caption, 15., color, true);
    } else if let Some(w) = m.wash_progress() {
        let n = w.filter;
        let t = clock(w.seconds.into());
        b.dot((331., 588.), 4., AMBER);
        b.bold((344., 588.), format!("Промывка №{n}"), 15., AMBER);
        b.label(
            (468., 588.),
            format!("{}    ·    {} м³", &t[3..], number(w.volume, 2)),
            15.,
            SOFT,
        );
    } else if !m.now().online(A) {
        b.center(
            (518., 588.),
            "Состояние фильтров неизвестно",
            15.,
            RED,
            true,
        );
    } else {
        let text = if (1..=12).any(|n| m.filter(n) == Some(Filter::Standby)) {
            "Завершение промывки"
        } else {
            "Все 12 фильтров в работе"
        };
        b.center((518., 588.), text, 15., MINT, false);
    }
}

pub fn draw(b: &mut Board, m: &Demo) {
    // Dot grid anchors the diagram without a separate card around each component.
    let grid = Path::new(|p| {
        for x in (20..998).step_by(24) {
            for y in (95..741).step_by(24) {
                p.rectangle(Point::new(x as f32, y as f32), iced::Size::new(1.6, 1.6));
            }
        }
    });
    b.f.fill(&grid, tint(EDGE, 0.46));
    pipes::draw(b, m);
    tank(
        b,
        m,
        [76., 134., 203., 103.],
        Uglovoy,
        "Угольный",
        "500 м³",
        BLUE,
    );
    tank(
        b,
        m,
        [346., 134., 340., 76.],
        Reservoir,
        "Водохранилище",
        "Отметка",
        CYAN,
    );
    tank(
        b,
        m,
        [70., 620., 206., 92.],
        Tank1000,
        "РЧВ",
        "1 000 м³",
        MINT,
    );
    tank(
        b,
        m,
        [777., 620., 191., 92.],
        Tank300,
        "РЧВ",
        "300 м³",
        MINT,
    );
    filters(b, m);
    if !b.layout.wide && m.scenario() == eshkakon_model::Scenario::Turbidity {
        let r = [43., 402., 108., 57.];
        let hot = b.channel(r, TurbidityOut);
        b.panel(r, 5., if hot { RAISED } else { BG });
        b.center((97., 416.), "Мутность", 14., AMBER, true);
        b.center(
            (97., 439.),
            format!("{} ЕМФ", m.reading(TurbidityOut)),
            16.,
            AMBER,
            true,
        );
    }
}
