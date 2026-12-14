use gpui::{App, Bounds, Pixels, Size, WindowBounds, px, size};

/// Room for a system title bar and frame, which Windows draws outside the bounds GPUI places.
const SYSTEM_FRAME_ROOM: Pixels = px(48.0);

fn main_window_size() -> Size<Pixels> {
    size(px(1280.0), px(800.0))
}

/// Qt's first main window: 1280×800 in the middle of the work area, or maximised when that does not fit,
/// so the title bar is never above the screen or under the taskbar.
pub fn main_window_bounds(cx: &App) -> WindowBounds {
    let wanted = main_window_size();
    let Some(area) = cx.primary_display().map(|display| display.visible_bounds()) else {
        return WindowBounds::Windowed(Bounds::centered(None, wanted, cx));
    };
    place_in(area, wanted)
}

fn place_in(area: Bounds<Pixels>, wanted: Size<Pixels>) -> WindowBounds {
    let fits =
        wanted.width <= area.size.width && wanted.height + SYSTEM_FRAME_ROOM <= area.size.height;
    if fits {
        return WindowBounds::Windowed(Bounds::centered_at(area.center(), wanted));
    }
    let restored = size(
        wanted.width.min(area.size.width),
        (wanted.height.min(area.size.height - SYSTEM_FRAME_ROOM)).max(px(0.0)),
    );
    WindowBounds::Maximized(Bounds::centered_at(area.center(), restored))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    fn area(width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)))
    }

    #[test]
    fn the_window_stays_inside_the_work_area() {
        let WindowBounds::Windowed(big) = place_in(area(1920.0, 1032.0), main_window_size()) else {
            panic!("a 1920×1032 work area takes a 1280×800 window");
        };
        assert_eq!(big.origin, point(px(320.0), px(116.0)));
        assert_eq!(big.size, main_window_size());

        let WindowBounds::Maximized(restored) = place_in(area(1280.0, 752.0), main_window_size())
        else {
            panic!("a 1280×752 work area is smaller than the window");
        };
        assert!(restored.size.width <= px(1280.0));
        assert!(restored.origin.y >= px(0.0));
        assert!(restored.bottom() <= px(752.0));
    }
}
