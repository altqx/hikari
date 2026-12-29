use gpui::{Bounds, Pixels, Point, Size, px};

/// Minimum pointer movement in logical pixels before a newly shown menu accepts hover.
pub const MENU_HOVER_MOTION_SLACK_PX: f32 = 2.0;

pub fn fit_menu_origin(
    available: Bounds<Pixels>,
    anchor: Bounds<Pixels>,
    requested: Point<Pixels>,
    menu_size: Size<Pixels>,
) -> Point<Pixels> {
    let avail_left = f32::from(available.origin.x);
    let avail_top = f32::from(available.origin.y);
    let avail_right = avail_left + f32::from(available.size.width);
    let avail_bottom = avail_top + f32::from(available.size.height);

    let anchor_top = f32::from(anchor.origin.y);
    let anchor_bottom = anchor_top + f32::from(anchor.size.height);

    let width = f32::from(menu_size.width);
    let height = f32::from(menu_size.height);

    let mut x = f32::from(requested.x);
    let mut y = f32::from(requested.y);

    if y + height > avail_bottom {
        let pivot = if y >= anchor_bottom { anchor_top } else { y };
        let above = pivot - height;
        y = if above >= avail_top {
            above
        } else {
            avail_bottom - height
        };
    }
    y = y.max(avail_top);
    x = x.min(avail_right - width).max(avail_left);

    Point { x: px(x), y: px(y) }
}

/// Ignores hover events under a stationary pointer right after a menu appears.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuHoverMotionGuard {
    pointer_at_show: Point<Pixels>,
    moved: bool,
}

impl MenuHoverMotionGuard {
    pub fn on_menu_shown(pointer: Point<Pixels>) -> Self {
        Self {
            pointer_at_show: pointer,
            moved: false,
        }
    }

    pub fn should_accept_hover(&mut self, pointer: Point<Pixels>) -> bool {
        if self.moved {
            return true;
        }
        let dx = f32::from(pointer.x) - f32::from(self.pointer_at_show.x);
        let dy = f32::from(pointer.y) - f32::from(self.pointer_at_show.y);
        if (dx * dx + dy * dy).sqrt() < MENU_HOVER_MOTION_SLACK_PX {
            return false;
        }
        self.moved = true;
        true
    }
}
