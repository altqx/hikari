use std::ops::{BitAnd, BitOr, BitOrAssign};

use gpui::{Bounds, Pixels, point, px, size};

const SEPARATOR_SLACK: i32 = 8;

/// Integer screen-pixel rectangle using half-open `[x, x + width)` × `[y, y + height)` coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl ScreenRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_gpui(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: f32::from(bounds.origin.x).round() as i32,
            y: f32::from(bounds.origin.y).round() as i32,
            width: f32::from(bounds.size.width).round() as i32,
            height: f32::from(bounds.size.height).round() as i32,
        }
    }

    pub fn to_gpui(self) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(self.x as f32), px(self.y as f32)),
            size: size(px(self.width as f32), px(self.height as f32)),
        }
    }

    pub const fn left(self) -> i32 {
        self.x
    }

    pub const fn top(self) -> i32 {
        self.y
    }

    pub const fn right_exclusive(self) -> i32 {
        self.x.saturating_add(self.width)
    }

    pub const fn bottom_exclusive(self) -> i32 {
        self.y.saturating_add(self.height)
    }

    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub const fn area(self) -> i64 {
        if self.is_empty() {
            0
        } else {
            (self.width as i64) * (self.height as i64)
        }
    }

    pub const fn contains_point(self, px_x: i32, px_y: i32) -> bool {
        !self.is_empty()
            && px_x >= self.left()
            && px_x < self.right_exclusive()
            && px_y >= self.top()
            && px_y < self.bottom_exclusive()
    }

    pub const fn contains_rect(self, inner: Self) -> bool {
        !self.is_empty()
            && !inner.is_empty()
            && inner.left() >= self.left()
            && inner.right_exclusive() <= self.right_exclusive()
            && inner.top() >= self.top()
            && inner.bottom_exclusive() <= self.bottom_exclusive()
    }

    pub fn intersected(self, other: Self) -> Self {
        let left = self.left().max(other.left());
        let top = self.top().max(other.top());
        let right = self.right_exclusive().min(other.right_exclusive());
        let bottom = self.bottom_exclusive().min(other.bottom_exclusive());
        if right <= left || bottom <= top {
            Self::default()
        } else {
            Self::new(left, top, right - left, bottom - top)
        }
    }
}

/// Bitmask of window edges being dragged during a floating-panel resize.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResizeEdges(u8);

impl ResizeEdges {
    pub const NONE: Self = Self(0);
    pub const LEFT: Self = Self(1 << 0);
    pub const RIGHT: Self = Self(1 << 1);
    pub const TOP: Self = Self(1 << 2);
    pub const BOTTOM: Self = Self(1 << 3);
    pub const TOP_LEFT: Self = Self(Self::TOP.0 | Self::LEFT.0);
    pub const TOP_RIGHT: Self = Self(Self::TOP.0 | Self::RIGHT.0);
    pub const BOTTOM_LEFT: Self = Self(Self::BOTTOM.0 | Self::LEFT.0);
    pub const BOTTOM_RIGHT: Self = Self(Self::BOTTOM.0 | Self::RIGHT.0);

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

impl BitOr for ResizeEdges {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for ResizeEdges {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for ResizeEdges {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

/// Computes the resized rectangle for dragging `edges` of `from` by `(delta_x, delta_y)`,
/// preserving the opposite edge when clamped at `(min_width, min_height)` (at least 1×1).
pub fn resized_from(
    from: ScreenRect,
    edges: ResizeEdges,
    delta_x: i32,
    delta_y: i32,
    min_width: i32,
    min_height: i32,
) -> ScreenRect {
    let least_w = min_width.max(1);
    let least_h = min_height.max(1);

    let mut left = from.left();
    let mut right = from.right_exclusive();
    let mut top = from.top();
    let mut bottom = from.bottom_exclusive();

    if edges.contains(ResizeEdges::LEFT) {
        left = (from.left() + delta_x).min(from.right_exclusive() - least_w);
    }
    if edges.contains(ResizeEdges::RIGHT) {
        right = (from.right_exclusive() + delta_x).max(from.left() + least_w);
    }
    if edges.contains(ResizeEdges::TOP) {
        top = (from.top() + delta_y).min(from.bottom_exclusive() - least_h);
    }
    if edges.contains(ResizeEdges::BOTTOM) {
        bottom = (from.bottom_exclusive() + delta_y).max(from.top() + least_h);
    }

    ScreenRect::new(left, top, right - left, bottom - top)
}

/// Drop target zone relative to an existing dock group or the outer dock area edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DropZone {
    InnerLeft,
    InnerRight,
    InnerTop,
    InnerBottom,
    InnerCenter,
    OuterLeft,
    OuterRight,
    OuterTop,
    OuterBottom,
}

impl DropZone {
    pub const fn is_outer(self) -> bool {
        matches!(
            self,
            Self::OuterLeft | Self::OuterRight | Self::OuterTop | Self::OuterBottom
        )
    }
}

/// Returns whether dropping `source` panels onto `target` at `zone` is allowed:
/// outer-edge drops are always allowed, while inner/tab drops are refused if every panel in
/// `target` is already being dragged in `source` (which would empty the target group).
pub fn drop_keeps_its_group<T: PartialEq>(zone: DropZone, source: &[T], target: &[T]) -> bool {
    zone.is_outer() || target.iter().any(|panel| !source.contains(panel))
}

fn whole_on(frame: ScreenRect, target: ScreenRect) -> ScreenRect {
    let outer_w = frame.width.min(target.width);
    let outer_h = frame.height.min(target.height);
    let max_x = (target.right_exclusive() - outer_w).max(target.left());
    let max_y = (target.bottom_exclusive() - outer_h).max(target.top());
    let x = frame.x.clamp(target.left(), max_x);
    let y = frame.y.clamp(target.top(), max_y);
    ScreenRect::new(x, y, outer_w, outer_h)
}

/// Keeps `frame` where its top `strip` can be grabbed on one of `screens`, else moves it whole onto
/// `fallback`.
pub fn reachable_on_screens(
    frame: ScreenRect,
    strip: i32,
    screens: &[ScreenRect],
    fallback: ScreenRect,
) -> ScreenRect {
    const LEAST_WIDTH: i32 = 80;
    let top = ScreenRect::new(frame.x, frame.y, frame.width, frame.height.min(strip));
    let reachable = screens.iter().any(|screen| {
        let on = screen.intersected(top);
        on.width >= LEAST_WIDTH.min(top.width) && on.height > 0
    });
    if reachable {
        frame
    } else {
        whole_on(frame, fallback)
    }
}

/// Moves `frame` whole onto the screen in `screens` it overlaps most (or `fallback` if none),
/// shrinking to fit if needed and leaving `frame` unchanged when already whole on any screen.
pub fn whole_on_screens(
    frame: ScreenRect,
    screens: &[ScreenRect],
    fallback: ScreenRect,
) -> ScreenRect {
    if screens.iter().any(|screen| screen.contains_rect(frame)) {
        return frame;
    }
    let mut target = fallback;
    let mut most: i64 = 0;
    for &screen in screens {
        let area = screen.intersected(frame).area();
        if area > most {
            most = area;
            target = screen;
        }
    }
    whole_on(frame, target)
}

/// Moves `frame` whole onto the screen holding `point` (shrinking to fit), falling back to
/// [`whole_on_screens`] when no screen contains `point`.
pub fn whole_on_screen_at(
    frame: ScreenRect,
    point: (i32, i32),
    screens: &[ScreenRect],
    fallback: ScreenRect,
) -> ScreenRect {
    let Some(&holding) = screens
        .iter()
        .find(|screen| screen.contains_point(point.0, point.1))
    else {
        return whole_on_screens(frame, screens, fallback);
    };
    if holding.contains_rect(frame) {
        frame
    } else {
        whole_on(frame, holding)
    }
}

/// Keeps `frame` untouched if at least half of its area lies on `screens`; otherwise moves it
/// whole via [`whole_on_screens`].
pub fn mostly_on_screens(
    frame: ScreenRect,
    screens: &[ScreenRect],
    fallback: ScreenRect,
) -> ScreenRect {
    let on: i64 = screens
        .iter()
        .map(|screen| screen.intersected(frame).area())
        .sum();
    if 2 * on >= frame.area() {
        frame
    } else {
        whole_on_screens(frame, screens, fallback)
    }
}

/// Orders `groups` by proximity to `place`: groups sharing an edge (within 8 px separator slack)
/// come first by longest shared edge descending, followed by remaining groups by area descending,
/// preserving input order on ties.
pub fn groups_by_nearness(place: ScreenRect, groups: &[ScreenRect]) -> Vec<usize> {
    let touches = |a: i32, b: i32| (a - b).abs() <= SEPARATOR_SLACK;
    let overlap = |from: i32, to: i32, other_from: i32, other_to: i32| {
        to.min(other_to) - from.max(other_from)
    };
    let shared_edge = |group: ScreenRect| -> i64 {
        let mut edge = 0i32;
        if touches(group.left(), place.right_exclusive())
            || touches(place.left(), group.right_exclusive())
        {
            edge = overlap(
                place.top(),
                place.bottom_exclusive(),
                group.top(),
                group.bottom_exclusive(),
            );
        }
        if touches(group.top(), place.bottom_exclusive())
            || touches(place.top(), group.bottom_exclusive())
        {
            edge = edge.max(overlap(
                place.left(),
                place.right_exclusive(),
                group.left(),
                group.right_exclusive(),
            ));
        }
        i64::from(edge.max(0))
    };

    let keys: Vec<(i64, i64)> = groups
        .iter()
        .map(|&group| (shared_edge(group), group.area()))
        .collect();
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by(|&a, &b| {
        let (edge_a, area_a) = keys[a];
        let (edge_b, area_b) = keys[b];
        match (edge_a > 0, edge_b > 0) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            (true, true) => edge_b.cmp(&edge_a),
            (false, false) => area_b.cmp(&area_a),
        }
    });
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_move_only_when_their_header_is_out_of_reach() {
        let left = ScreenRect::new(0, 0, 1600, 1000);
        let right = ScreenRect::new(1600, 0, 1600, 1000);
        let fitted = |x, y, width, height| {
            let frame = ScreenRect::new(x, y, width, height);
            reachable_on_screens(frame, 30, &[left, right], left)
        };
        for (x, y) in [(200, 200), (1500, 300), (3120, 300), (-458, 970)] {
            assert_eq!(fitted(x, y, 538, 178), ScreenRect::new(x, y, 538, 178));
        }
        assert_eq!(
            fitted(3147, 300, 538, 178),
            ScreenRect::new(1062, 300, 538, 178)
        );
        assert_eq!(
            fitted(300, -40, 538, 178),
            ScreenRect::new(300, 0, 538, 178)
        );
        assert_eq!(
            fitted(-3000, 200, 2000, 1200),
            ScreenRect::new(0, 0, 1600, 1000)
        );
        assert_eq!(
            fitted(1000, 990, 60, 178),
            ScreenRect::new(1000, 990, 60, 178)
        );
    }
}
