use std::rc::Rc;

use gpui::{
    Bounds, Div, ParentElement as _, PathBuilder, Pixels, Point, Rgba, SharedString, Styled as _,
    Window, canvas, div, point, px,
};
use hikari_shell::colour_to_rgba;

use crate::widgets::{BoundsCell, Palette};

pub(super) const HEIGHT: f32 = 110.0;
const SIDE: f32 = 4.0;
const LABEL_GAP: f32 = 6.0;

/// The distance from the picked colour on each frame, as qt-final's `findFadeChart` draws it.
pub(super) struct FadeChart {
    pub distances: Vec<Option<f64>>,
    pub tolerance: f64,
    pub fade_in: Option<(usize, SharedString)>,
    pub fade_out: Option<(usize, SharedString)>,
}

impl FadeChart {
    fn x(&self, index: usize, width: f32) -> f32 {
        let steps = self.distances.len().saturating_sub(1).max(1) as f32;
        SIDE + index as f32 * (width - 2.0 * SIDE) / steps
    }

    fn y(&self, distance: f64) -> f32 {
        let top = self
            .distances
            .iter()
            .flatten()
            .fold(self.tolerance * 4.0, |top, d| top.max(*d))
            .max(1.0);
        HEIGHT - 6.0 - (distance / top) as f32 * (HEIGHT - 24.0)
    }

    pub fn element(self, bounds: BoundsCell, probe: impl gpui::IntoElement, p: &Palette) -> Div {
        let width = f32::from(bounds.get().size.width);
        let frame = div()
            .relative()
            .w_full()
            .h(px(HEIGHT))
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .child(probe);
        if self.distances.len() < 2 {
            return frame;
        }
        let label = |text: &SharedString| {
            div()
                .absolute()
                .top(px(4.0))
                .text_size(px(12.0))
                .line_height(px(15.0))
                .whitespace_nowrap()
                .text_color(p.text)
                .child(text.clone())
        };
        let fade_in = self
            .fade_in
            .as_ref()
            .map(|(index, text)| label(text).left(px(self.x(*index, width) + LABEL_GAP)));
        let fade_out = self
            .fade_out
            .as_ref()
            .map(|(index, text)| label(text).right(px(width - self.x(*index, width) + LABEL_GAP)));
        let ink = Ink {
            limit: colour_to_rgba(p.roles.warning()),
            curve: p.accent,
            marks: p.text,
        };
        let chart = Rc::new(self);
        frame
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| chart.paint(bounds, &ink, window),
                )
                .absolute()
                .inset_0(),
            )
            .children(fade_in)
            .children(fade_out)
    }

    fn paint(&self, bounds: Bounds<Pixels>, ink: &Ink, window: &mut Window) {
        let width = f32::from(bounds.size.width);
        let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
        let limit = self.y(self.tolerance);
        let dashes = PathBuilder::stroke(px(1.0)).dash_array(&[px(5.0), px(4.0)]);
        stroke(
            dashes,
            &[at(0.0, limit), at(width, limit)],
            ink.limit,
            window,
        );
        for run in self.runs() {
            let points: Vec<_> = run
                .into_iter()
                .map(|(index, distance)| at(self.x(index, width), self.y(distance)))
                .collect();
            stroke(PathBuilder::stroke(px(2.0)), &points, ink.curve, window);
        }
        for (index, _) in self.fade_in.iter().chain(&self.fade_out) {
            let x = self.x(*index, width);
            let line = [at(x, 4.0), at(x, HEIGHT - 4.0)];
            stroke(PathBuilder::stroke(px(1.0)), &line, ink.marks, window);
        }
    }

    fn runs(&self) -> Vec<Vec<(usize, f64)>> {
        let read: Vec<(usize, Option<f64>)> = self.distances.iter().copied().enumerate().collect();
        read.split(|(_, distance)| distance.is_none())
            .map(|run| run.iter().filter_map(|(i, d)| Some((*i, (*d)?))).collect())
            .collect()
    }
}

struct Ink {
    limit: Rgba,
    curve: Rgba,
    marks: Rgba,
}

fn stroke(mut path: PathBuilder, points: &[Point<Pixels>], ink: Rgba, window: &mut Window) {
    let [first, rest @ ..] = points else {
        return;
    };
    if rest.is_empty() {
        return;
    }
    path.move_to(*first);
    for at in rest {
        path.line_to(*at);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, ink);
    }
}
