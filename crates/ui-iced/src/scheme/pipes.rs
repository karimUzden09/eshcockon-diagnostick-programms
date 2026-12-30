//! Pipework and hit areas on the 1000-unit canvas. The channel and the
//! destination of each branch are defined in the shared station model.
use super::{meter, tank};
use crate::paint::*;
use eshkakon_model::{
    BYPASS,
    Channel::{self, *},
    Demo, Detail, FlowState, INTAKES, Intent,
    Source::*,
};
use iced::{Color, widget::canvas::Path};

const IDLE: Color = iced::color!(0x55708b);
const DOWN: Pt = (0., 1.);
const RIGHT: Pt = (1., 0.);
const LEFT: Pt = (-1., 0.);

#[derive(Clone, Copy)]
struct Pipe {
    state: FlowState,
    ink: Color,
    traced: bool,
}

impl Pipe {
    fn new(state: FlowState, active: Color, traced: bool) -> Self {
        let ink = match state {
            FlowState::Flowing | FlowState::Unmetered => active,
            FlowState::Zero => IDLE,
            FlowState::Missing => DIM,
        };
        Self { state, ink, traced }
    }

    fn measured(b: &Board, m: &Demo, c: Channel, active: Color) -> Self {
        Self::new(m.flow_state(c), active, b.focus == Some(c))
    }

    fn draw(self, b: &mut Board, pts: &[Pt]) {
        let shape = Path::new(|p| {
            p.move_to(pt(pts[0]));
            for a in pts[1..].windows(2) {
                p.arc_to(pt(a[0]), pt(a[1]), 9.);
            }
            p.line_to(pt(*pts.last().unwrap()));
        });
        self.paint(b, &shape);
    }

    fn paint(self, b: &mut Board, path: &Path) {
        b.f.stroke(path, stroke(BG, if self.traced { 16. } else { 12. }));
        if self.traced {
            b.f.stroke(path, stroke(tint(INK, 0.40), 11.));
        }
        b.f.stroke(path, stroke(tint(self.ink, 0.28), 8.));
        let mut line = stroke(if self.traced { INK } else { self.ink }, 4.);
        if self.state == FlowState::Missing {
            line.line_dash.segments = &[8., 10.];
        }
        b.f.stroke(path, line);
    }

    fn joint(self, b: &mut Board, pos: Pt) {
        b.dot(pos, 5.5, if self.traced { INK } else { self.ink });
    }

    fn arrow(self, b: &mut Board, pos: Pt, dir: Pt) {
        if self.state != FlowState::Flowing {
            return;
        }
        let shift = |u, v| (pos.0 + dir.0 * u - dir.1 * v, pos.1 + dir.1 * u + dir.0 * v);
        let points = [shift(-5., -6.), shift(5., 0.), shift(-5., 6.)];
        b.line(&points, BG, 6.);
        b.line(&points, if self.traced { INK } else { self.ink }, 3.);
    }
}

fn reading(b: &mut Board, m: &Demo, c: Channel, (x, y): Pt, ink: Color) {
    b.label((x, y - 11.), c.name(), 14., SOFT);
    let value = m.reading(c);
    let w = match value.chars().count() {
        0..=1 => 21.,
        2..=3 => 38.,
        _ => 52.,
    };
    let color = match m.flow_state(c) {
        FlowState::Zero => MUTED,
        FlowState::Missing => RED,
        _ => ink,
    };
    b.bold((x, y + 10.), value, 18., color);
    b.label((x + w, y + 11.), "м³/ч", 13., MUTED);
}

// Meter with a two-line reading to the left of the pipe.
fn flow(b: &mut Board, m: &Demo, pos: Pt, c: Channel, ink: Color) {
    let (x, y) = pos;
    let r = [x - 110., y - 24., 130., 48.];
    let hot = b.channel(r, c) || b.focus == Some(c);
    if hot {
        b.panel(r, 7., tint(ink, 0.1));
    }
    let pipe = Pipe::measured(b, m, c, ink);
    meter(b, pos, if hot { INK } else { pipe.ink }, false);
    reading(b, m, c, (x - 105., y), ink);
}

const MAIN: [f32; 2] = [403., 635.];
const GATES: [f32; 2] = [770., 882.];
const TEE: f32 = 229.;
const BRANCH: f32 = 205.;
const METER: f32 = 264.;
const JOIN: [f32; 2] = [303., 325.];
const BASIN: f32 = 344.;
const DEPTH: f32 = 61.;

// The top return crosses the right-hand main. Leave a clear gap either
// side of the arch, including when the right-hand main is highlighted.
fn overpass(b: &mut Board, pipe: Pipe) {
    let [left, right] = MAIN;
    let y = JOIN[0];
    let path = Path::new(|p| {
        p.move_to(pt((GATES[0], BRANCH)));
        p.arc_to(pt((GATES[0], y)), pt((right, y)), 9.);
        p.line_to(pt((right + 12., y)));
        p.bezier_curve_to(
            pt((right + 9., y - 15.)),
            pt((right - 9., y - 15.)),
            pt((right - 12., y)),
        );
        p.line_to(pt((left, y)));
    });
    pipe.paint(b, &path);
}

fn bypass_meter(b: &mut Board, m: &Demo, pipe: Pipe) {
    let r = [699., 152., 165., 39.];
    let hot = b.channel(r, BYPASS);
    let over = b.channel([700., 189., 66., 34.], BYPASS);
    if hot || over || pipe.traced {
        b.panel(r, 5., tint(CYAN, 0.10));
    }
    let color = match pipe.state {
        FlowState::Missing => RED,
        FlowState::Zero => MUTED,
        _ => CYAN,
    };
    b.bold((709., 172.), BYPASS.name(), 16., SOFT);
    b.end((811., 172.), m.reading(BYPASS), 18., color, true);
    b.label((819., 172.), "м³/ч", 13., MUTED);
    meter(
        b,
        (734., BRANCH),
        if pipe.traced { INK } else { pipe.ink },
        true,
    );
}

fn intakes(b: &mut Board, m: &Demo) {
    let [left, right] = MAIN;
    let [one, two] = GATES;
    // Include the horizontal runs. The arch itself belongs to neither
    // target, so the pointer cannot pick the wrong pipe at the crossing.
    let mut gate = GATES.map(|x| b.channel([x - 93., 240., 112., 47.], BYPASS));
    gate[0] |= b.channel([left + 9., JOIN[0] - 8., right - left - 22., 16.], BYPASS);
    for (i, &x) in GATES.iter().enumerate() {
        gate[i] |= b.channel([right + 13., JOIN[i] - 8., x - right - 5., 16.], BYPASS);
        gate[i] |= b.channel([x - 8., BRANCH + 8., 16., JOIN[i] - BRANCH - 8.], BYPASS);
    }
    b.channel(
        [left + 10., TEE - 8., right - left - 10., 16.],
        INTAKES[1].meter,
    );
    let all = b.focus == Some(BYPASS) && !gate.contains(&true);
    let direct = INTAKES.map(|i| {
        b.focus == Some(i.meter) || i.sections.iter().any(|&n| b.focus == Some(Section(n)))
    });
    let selected = [0, 1].map(|i| direct[i] || gate[i] || all);
    // The intake and Ø800 are independent outlets of the reservoir.
    let main = INTAKES.map(|i| m.flow_state(i.meter));
    let supply = Pipe::new(
        FlowState::common(main[0], main[1]),
        CYAN,
        direct.contains(&true),
    );
    supply.draw(b, &[(left, 210.), (left, TEE)]);
    for (i, x) in MAIN.into_iter().enumerate() {
        let line = Pipe::new(main[i], CYAN, direct[i]);
        if i == 0 {
            line.draw(b, &[(x, TEE), (x, JOIN[i])]);
        } else {
            line.draw(b, &[(left, TEE), (x, TEE), (x, JOIN[i])]);
            line.arrow(b, (521., TEE), RIGHT);
        }
        let tail = Pipe::new(main[i], CYAN, selected[i]);
        tail.draw(b, &[(x, JOIN[i]), (x, BASIN)]);
        let outlet = x + 24.;
        tail.draw(b, &[(outlet, BASIN + DEPTH), (outlet, 443.)]);
        tail.arrow(b, (outlet, 424.), DOWN);
        flow(b, m, (x, METER), INTAKES[i].meter, CYAN);
    }
    supply.joint(b, (left, TEE));

    let common = Pipe::new(m.flow_state(BYPASS), CYAN, all || gate.contains(&true));
    // No measurements of the individual gates are available.
    let arms = gate.map(|hot| Pipe::new(FlowState::Unmetered, IDLE, all || hot));
    common.draw(b, &[(686., BRANCH), (one, BRANCH)]);
    arms[1].draw(
        b,
        &[
            (one, BRANCH),
            (two, BRANCH),
            (two, JOIN[1]),
            (right, JOIN[1]),
        ],
    );
    overpass(b, arms[0]);
    common.joint(b, (one, BRANCH));
    bypass_meter(b, m, common);

    b.bold((299., 324.), "Отстойники", 15., SOFT);
    for (i, intake) in INTAKES.into_iter().enumerate() {
        let x = MAIN[i];
        let g = GATES[i];
        let arm = arms[i];
        let ink = if arm.traced { INK } else { MUTED };
        meter(b, (g, METER), ink, false);
        b.end(
            (g - 22., METER),
            format!("Затвор {}", intake.gate),
            14.,
            ink,
            true,
        );
        let pair = Pipe::new(main[i], CYAN, selected[i]);
        pair.joint(b, (x, JOIN[i]));
        let basin = [x - 105., BASIN, 210., DEPTH];
        b.panel(basin, 6., iced::color!(0x11283a));
        for (j, section) in intake.sections.into_iter().enumerate() {
            let r = [x - 105. + 105. * j as f32, BASIN, 105., DEPTH];
            tank(b, m, r, Section(section), "", "", CYAN);
        }
        b.line(&[(x, BASIN + 7.), (x, BASIN + DEPTH - 7.)], EDGE, 1.5);
        b.border(
            basin,
            6.,
            if selected[i] {
                INK
            } else {
                tint(pair.ink, 0.8)
            },
            if selected[i] { 2. } else { 1.5 },
        );
    }
    let caption = if all {
        "Ø800    ·    общий расход до затворов".to_owned()
    } else if let Some(i) = selected.iter().position(|&s| s) {
        let intake = INTAKES[i];
        let [a, d] = intake.sections;
        let name = intake.meter.name();
        if gate[i] {
            format!("Затвор {} → отсеки {} и {}", intake.gate, a, d)
        } else {
            format!("{} → отсеки {} и {}", name, a, d)
        }
    } else {
        String::new()
    };
    if caption.is_empty() {
        legend(b);
    } else {
        b.center((846., 114.), caption, 15., INK, true);
    }
}

fn legend(b: &mut Board) {
    let y = 115.;
    b.line(&[(730., y), (760., y)], MUTED, 2.5);
    b.line(&[(745., y), (745., y + 10.)], MUTED, 2.5);
    b.dot((745., y), 4.5, SOFT);
    b.label((769., y), "Врезка", 14., MUTED);
    b.line(&[(864., y - 11.), (864., y + 10.)], MUTED, 2.5);
    let bridge = Path::new(|p| {
        p.move_to(pt((847., y)));
        p.line_to(pt((857., y)));
        p.bezier_curve_to(pt((859., y - 9.)), pt((869., y - 9.)), pt((871., y)));
        p.line_to(pt((881., y)));
    });
    b.f.stroke(&bridge, stroke(BG, 7.));
    b.f.stroke(&bridge, stroke(SOFT, 2.5));
    b.label((889., y), "Пересечение", 14., MUTED);
}

fn summer(b: &mut Board, m: &Demo) {
    let c = Flow(B, 4);
    let s = Pipe::measured(b, m, c, CYAN);
    b.channel([686., 137., 266., 15.], c);
    b.channel([944., 145., 16., 288.], c);
    b.channel([851., 496., 16., 75.], c);
    b.channel([740., 563., 119., 16.], c);
    b.channel([732., 571., 16., 127.], c);
    b.channel([626., 690., 114., 16.], c);
    // Keep the seasonal outlet above both gates, with no crossing of Ø800.
    s.draw(b, &[(686., 145.), (952., 145.), (952., 433.)]);
    s.arrow(b, (952., 398.), DOWN);
    flow(b, m, (952., 358.), c, CYAN);
    s.draw(
        b,
        &[
            (859., 496.),
            (859., 571.),
            (740., 571.),
            (740., 698.),
            (615., 698.),
        ],
    );
    s.arrow(b, (679., 698.), LEFT);
    b.center((874., 413.), "Летние фильтры", 15., SOFT, true);
    let bank = [825., 433., 148., 63.];
    let hot = b.channel(bank, c) || s.traced;
    b.panel(bank, 6., PANEL);
    b.border(bank, 6., if hot { INK } else { EDGE }, 1.6);
    for i in 0..4 {
        let xx = 832. + i as f32 * 35.;
        b.panel([xx, 440., 29., 49.], 3., RAISED);
        for j in 0..5 {
            let yy = 450. + j as f32 * 7.;
            b.line(&[(xx + 6., yy), (xx + 23., yy)], DIM, 1.5);
        }
    }
}

fn wash(b: &mut Board, m: &Demo) {
    // Both archived panels put R3 on the *inner* line. Show both readings
    // there without claiming that the adjacent line has its own meter.
    let a = Flow(A, 3);
    let d = Flow(B, 3);
    let selected = b.focus.filter(|c| *c == a || *c == d);
    let compare = b.hot([141., 292., 36., 48.], Intent::Inspect(Detail::Wash));
    let state = FlowState::common(m.flow_state(a), m.flow_state(d));
    let line = Pipe::new(state, AMBER, selected.is_some() || compare);
    let outer = Pipe::new(FlowState::Unmetered, MUTED, false);
    outer.draw(b, &[(76., 168.), (35., 168.), (35., 502.), (298., 502.)]);
    line.draw(b, &[(159., 237.), (159., 467.), (298., 467.)]);
    line.arrow(b, (159., 387.), DOWN);
    line.arrow(b, (253., 467.), RIGHT);
    let y = 316.;
    for (c, x) in [(d, 55.), (a, 185.)] {
        let r = [x - 5., y - 25., 96., 50.];
        if b.channel(r, c) || selected == Some(c) || compare {
            b.panel(r, 6., tint(AMBER, 0.1));
        }
        reading(b, m, c, (x, y), AMBER);
    }
    meter(
        b,
        (159., y),
        if line.traced { INK } else { line.ink },
        false,
    );
}

fn delivery(b: &mut Board, m: &Demo) {
    // There is no separate flow meter between the filter bank and the tank.
    Pipe::new(FlowState::Unmetered, MINT, false)
        .draw(b, &[(298., 536.), (170., 536.), (170., 620.)]);
    let drain = Pipe::new(
        if !m.now().online(A) {
            FlowState::Missing
        } else if m.washing().is_some() {
            FlowState::Flowing
        } else {
            FlowState::Zero
        },
        AMBER,
        false,
    );
    drain.draw(b, &[(740., 536.), (822., 536.)]);
    drain.arrow(b, (819., 536.), RIGHT);
    b.label((761., 554.), "Выпуск", 14., SOFT);
    let small = Pipe::measured(b, m, Flow(B, 1), MINT);
    let large = Pipe::measured(b, m, Flow(B, 2), MINT);
    let common = Pipe::new(
        FlowState::common(small.state, large.state),
        MINT,
        small.traced || large.traced,
    );
    common.draw(b, &[(276., 638.), (392., 638.)]);
    small.draw(b, &[(392., 638.), (392., 721.)]);
    large.draw(b, &[(392., 638.), (615., 638.), (615., 721.)]);
    common.joint(b, (392., 638.));
    let end = Pipe {
        traced: large.traced || b.focus == Some(Flow(B, 4)),
        ..large
    };
    end.joint(b, (615., 698.));
    for (n, x, pipe) in [(1, 392., small), (2, 615., large)] {
        pipe.arrow(b, (x, 719.), DOWN);
        flow(b, m, (x, 677.), Flow(B, n), MINT);
    }
    b.center((504., 722.), "Потребителям", 15., SOFT, true);
}

pub(super) fn draw(b: &mut Board, m: &Demo) {
    wash(b, m);
    intakes(b, m);
    summer(b, m);
    delivery(b, m);
}
