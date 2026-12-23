use gpui::{ScrollDelta, px};

/// How far down the grid scrolls: one row per wheel line, or a touchpad's own distance.
pub(crate) fn wheel_rows_distance(delta: ScrollDelta, shift: bool, row_height: f32) -> f32 {
    let distance = delta.pixel_delta(px(row_height));
    let along = if shift && distance.y == px(0.0) {
        distance.x
    } else {
        distance.y
    };
    -f32::from(along)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    #[test]
    fn a_wheel_line_is_a_row_and_a_touchpad_keeps_its_pixels() {
        const ROW: f32 = 20.0;
        let lines = |x, y| ScrollDelta::Lines(point(x, y));
        let pixels = |x, y| ScrollDelta::Pixels(point(px(x), px(y)));
        for (delta, shift, expected) in [
            (lines(0.0, -3.0), false, 3.0 * ROW),
            (lines(0.0, 3.0), false, -3.0 * ROW),
            (lines(0.0, -1.0), false, ROW),
            (lines(0.0, -0.375), false, 0.375 * ROW),
            (lines(-3.0, 0.0), true, 3.0 * ROW),
            (lines(-3.0, 0.0), false, 0.0),
            (pixels(0.0, -7.0), false, 7.0),
            (pixels(-5.0, 0.0), true, 5.0),
            (pixels(-30.0, 0.0), false, 0.0),
        ] {
            assert_eq!(
                wheel_rows_distance(delta, shift, ROW),
                expected,
                "{delta:?} shift={shift}"
            );
        }
    }
}
