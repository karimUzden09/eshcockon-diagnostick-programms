//! Compact overview indexed by record number. Unknown timing is never interpolated.
use super::{App, Direction, Msg, Status, view::*};
use iced::{
    Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::canvas::{self, Frame, Geometry, Path},
};

pub struct Mark;

impl canvas::Program<Msg> for Mark {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        for (i, h) in [10., 21., 32., 15., 24., 10.].into_iter().enumerate() {
            let rect = Path::rounded_rectangle(
                Point::new(i as f32 * 5.5, (32. - h) * 0.5),
                Size::new(3.6, h),
                2.0.into(),
            );
            frame.fill(&rect, if i < 3 { TX } else { RX });
        }
        vec![frame.into_geometry()]
    }
}

pub struct Map<'a>(pub &'a App);

impl canvas::Program<Msg> for Map<'_> {
    type State = ();
    fn update(
        &self,
        _: &mut (),
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Msg>> {
        if let canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event {
            let at = cursor.position_in(bounds)?.x;
            let index = (at / bounds.width * self.0.matches.len() as f32) as usize;
            return Some(canvas::Action::publish(Msg::Select(index)).and_capture());
        }
        None
    }
    fn mouse_interaction(
        &self,
        _: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let Some(data) = self.0.current() else {
            return vec![];
        };
        let indices = &self.0.matches;
        let width = bounds.width;
        let half = bounds.height * 0.5;
        frame.fill_rectangle(Point::new(0., half), Size::new(width, 1.), EDGE);
        if !indices.is_empty() {
            // At most one column per pixel. A fault wins over a valid neighbour.
            let cells = indices.len().min(width.max(1.) as usize);
            let step = width / cells as f32;
            let bar = (step * 0.55).clamp(1., 9.);
            let active = self.0.selected * cells / indices.len();
            for cell in 0..cells {
                let range = cell * indices.len() / cells..(cell + 1) * indices.len() / cells;
                let x = (cell as f32 + 0.5) * step;
                if cell == active {
                    frame.fill_rectangle(
                        Point::new(x - step / 2., 0.),
                        Size::new(step.max(2.), bounds.height),
                        SELECT,
                    );
                    frame.fill_rectangle(
                        Point::new(x - 0.8, 0.),
                        Size::new(1.6, bounds.height),
                        INK,
                    );
                }
                let mut span = [(0.0_f32, false); 3];
                for &i in &indices[range] {
                    let r = &data.analysis.frames[i];
                    let side = match r.direction {
                        Direction::Tx => 0,
                        Direction::Rx => 1,
                        Direction::Unknown => 2,
                    };
                    let (len, error) = &mut span[side];
                    *len = (*len).max((r.bytes.len() as f32 / 40.).min(1.));
                    *error |= r.status != Status::Valid || r.mismatch;
                }
                for (line, (len, error)) in span.into_iter().enumerate() {
                    if len == 0. {
                        continue;
                    }
                    let h = 4. + (half - 6.) * len;
                    let top = match line {
                        0 => half - h,
                        1 => half + 1.,
                        _ => half - h / 2.,
                    };
                    let color = if error { BAD } else { [TX, RX, MUTED][line] };
                    let rect = Path::rounded_rectangle(
                        Point::new(x - bar / 2., top),
                        Size::new(bar, h),
                        (bar.min(4.) / 2.).into(),
                    );
                    frame.fill(&rect, color);
                }
            }
        }
        vec![frame.into_geometry()]
    }
}
