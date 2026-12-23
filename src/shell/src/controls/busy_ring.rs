use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, Bounds, ElementId, IntoElement, LineCap, PathBuilder, PathStyle,
    Pixels, Rgba, StrokeOptions, Window, canvas, div, point, prelude::*, px,
};

use super::style::ControlColours;
use crate::theme_bridge::colour_to_rgba;

const TURN: Duration = Duration::from_millis(1200);
const PADDING: f32 = 2.0;

/// qt-final's `BusyIndicator`: a quarter arc that runs around a ring, `size` pixels wide.
pub fn busy_ring(
    id: impl Into<ElementId>,
    size: f32,
    colours: &ControlColours,
) -> impl IntoElement {
    let ring = (!colours.high_contrast).then(|| colour_to_rgba(colours.line));
    let arc = colour_to_rgba(colours.accent);
    div()
        .size(px(size))
        .p(px(PADDING))
        .flex_shrink_0()
        .with_animation(id, Animation::new(TURN).repeat(), move |space, turned| {
            let start = turned * TAU - FRAC_PI_2;
            space.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        if let Some(ring) = ring {
                            paint_arc(window, bounds, 0.0, PI, ring);
                            paint_arc(window, bounds, PI, PI, ring);
                        }
                        paint_arc(window, bounds, start, FRAC_PI_2, arc);
                    },
                )
                .size_full(),
            )
        })
}

fn paint_arc(window: &mut Window, bounds: Bounds<Pixels>, start: f32, sweep: f32, colour: Rgba) {
    let side = f32::from(bounds.size.width.min(bounds.size.height));
    let weight = ((side / 8.0).round() / 2.0).max(1.0);
    let radius = (side - weight) / 2.0;
    let centre = bounds.center();
    let at = |angle: f32| {
        point(
            centre.x + px(radius * angle.cos()),
            centre.y + px(radius * angle.sin()),
        )
    };
    let round = StrokeOptions {
        line_width: weight,
        line_cap: LineCap::Round,
        ..StrokeOptions::default()
    };
    let mut path = PathBuilder::stroke(px(weight)).with_style(PathStyle::Stroke(round));
    path.move_to(at(start));
    path.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        false,
        true,
        at(start + sweep),
    );
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}
