use eshkakon_model::{Channel, Detail, Intent};
use iced::{
    Color, Font, Pixels, Point, Rectangle, Renderer, Size, Vector,
    alignment::Vertical,
    color,
    widget::{
        canvas::{self, Frame, LineCap, LineJoin, Path, Stroke},
        text,
    },
};

pub const BG: Color = color!(0x09131f);
pub const BAR: Color = color!(0x101e2d);
pub const PANEL: Color = color!(0x0e1b29);
pub const RAISED: Color = color!(0x192d40);
pub const LINE: Color = color!(0x263b4e);
pub const EDGE: Color = color!(0x39536b);
pub const INK: Color = color!(0xf1f7fc);
pub const SOFT: Color = color!(0xc2d5e5);
pub const MUTED: Color = color!(0x94afc5);
pub const MINT: Color = color!(0x50e2c2);
pub const CYAN: Color = color!(0x65cefd);
pub const BLUE: Color = color!(0x599cf9);
pub const AMBER: Color = color!(0xffc362);
pub const RED: Color = color!(0xff8278);
pub const DIM: Color = color!(0x5d748b);

#[cfg(target_os = "macos")]
const FACE: Font = Font::with_name("Helvetica Neue");
#[cfg(target_os = "windows")]
const FACE: Font = Font::with_name("Segoe UI");
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const FACE: Font = Font::DEFAULT;

pub type Rect = [f32; 4];
pub type Pt = (f32, f32);
pub fn pt((x, y): Pt) -> Point {
    Point::new(x, y)
}
pub fn tint(c: Color, a: f32) -> Color {
    Color { a, ..c }
}
pub fn shape([x, y, w, h]: Rect, r: f32) -> Path {
    Path::rounded_rectangle(Point::new(x, y), Size::new(w, h), r.into())
}
pub fn stroke(c: Color, w: f32) -> Stroke<'static> {
    Stroke::default()
        .with_width(w)
        .with_color(c)
        .with_line_cap(LineCap::Round)
        .with_line_join(LineJoin::Round)
}
pub fn path(points: &[Pt]) -> Path {
    Path::new(|p| {
        p.move_to(pt(points[0]));
        for &a in &points[1..] {
            p.line_to(pt(a));
        }
    })
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub size: Size,
    pub wide: bool,
    pub width: f32,
    offset: Vector,
    scale: f32,
}
impl Layout {
    pub fn new(size: Size) -> Self {
        let wide = size.width >= 1050. && size.width / size.height >= 1.35;
        let width = if wide { 1360. } else { 1000. };
        let scale = (size.width / width).min(size.height / 824.);
        let offset = Vector::new(
            (size.width - width * scale) * 0.5,
            (size.height - 824. * scale) * 0.5,
        );
        Self {
            wide,
            width,
            size,
            offset,
            scale,
        }
    }
    pub fn local(&self, p: Option<Point>) -> Option<Point> {
        let p = p?;
        Some(Point::new(
            (p.x - self.offset.x) / self.scale,
            (p.y - self.offset.y) / self.scale,
        ))
    }
}
#[derive(Default)]
pub struct Targets(Vec<(Rectangle, Intent)>);
impl Targets {
    pub fn hit(&self, p: Point) -> Option<(Rectangle, Intent)> {
        self.0
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(p))
            .copied()
    }
}

pub struct Board {
    pub f: Frame,
    pub targets: Targets,
    pub layout: Layout,
    pub focus: Option<Channel>,
    pub cursor: Option<Point>,
}
impl Board {
    pub fn new(renderer: &Renderer, layout: Layout, cursor: Option<Point>) -> Self {
        let mut f = Frame::new(renderer, layout.size);
        f.fill_rectangle(Point::ORIGIN, layout.size, BG);
        f.translate(layout.offset);
        f.scale(layout.scale);
        Self {
            f,
            targets: Targets::default(),
            layout,
            focus: None,
            cursor: layout.local(cursor),
        }
    }
    pub fn hot(&mut self, [x, y, width, height]: Rect, cmd: Intent) -> bool {
        let rect = Rectangle {
            x,
            y,
            width,
            height,
        };
        self.targets.0.push((rect, cmd));
        self.cursor.is_some_and(|p| rect.contains(p))
    }
    pub fn channel(&mut self, r: Rect, c: Channel) -> bool {
        self.hot(r, Intent::Inspect(Detail::Channel(c)))
    }
    pub fn panel(&mut self, r: Rect, radius: f32, fill: Color) {
        self.f.fill(&shape(r, radius), fill);
    }
    pub fn border(&mut self, r: Rect, radius: f32, c: Color, width: f32) {
        self.f.stroke(&shape(r, radius), stroke(c, width));
    }
    pub fn dot(&mut self, pos: Pt, r: f32, c: Color) {
        self.f.fill(&Path::circle(pt(pos), r), c);
    }
    pub fn ring(&mut self, pos: Pt, r: f32, c: Color, w: f32) {
        self.f.stroke(&Path::circle(pt(pos), r), stroke(c, w));
    }
    pub fn line(&mut self, p: &[Pt], c: Color, w: f32) {
        self.f.stroke(&path(p), stroke(c, w));
    }
    pub fn fill(&mut self, p: &[Pt], c: Color) {
        self.f.fill(&path(p), c);
    }
    pub fn label(&mut self, pos: Pt, s: impl Into<String>, size: f32, c: Color) {
        self.text(pos, s, size, c, false, text::Alignment::Left);
    }
    pub fn bold(&mut self, pos: Pt, s: impl Into<String>, size: f32, c: Color) {
        self.text(pos, s, size, c, true, text::Alignment::Left);
    }
    pub fn center(&mut self, pos: Pt, s: impl Into<String>, size: f32, c: Color, bold: bool) {
        self.text(pos, s, size, c, bold, text::Alignment::Center);
    }
    pub fn end(&mut self, pos: Pt, s: impl Into<String>, size: f32, c: Color, bold: bool) {
        self.text(pos, s, size, c, bold, text::Alignment::Right);
    }
    fn text(
        &mut self,
        pos: Pt,
        s: impl Into<String>,
        size: f32,
        color: Color,
        bold: bool,
        align_x: text::Alignment,
    ) {
        let font = if bold {
            Font {
                weight: iced::font::Weight::Bold,
                ..FACE
            }
        } else {
            FACE
        };
        self.f.fill_text(canvas::Text {
            position: pt(pos),
            content: s.into(),
            size: Pixels(size),
            color,
            font,
            align_x,
            align_y: Vertical::Center,
            ..Default::default()
        });
    }
}
