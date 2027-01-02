/// Vertical drop below the opener's centre when a dialog opens for the first time.
pub const DIALOG_DROP_PX: i32 = 20;
/// Margin kept around a newly centred or non-resizable dialog inside the screen work area.
pub const DIALOG_MARGIN_PX: i32 = 20;
/// Minimum horizontal pixels of a remembered dialog's top edge that must remain on a screen.
pub const DIALOG_GRIP_PX: i32 = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntPoint {
    pub x: i32,
    pub y: i32,
}

impl IntPoint {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntSize {
    pub width: i32,
    pub height: i32,
}

impl IntSize {
    pub const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }

    pub const fn bounded_to(self, other: Self) -> Self {
        Self {
            width: if self.width < other.width {
                self.width
            } else {
                other.width
            },
            height: if self.height < other.height {
                self.height
            } else {
                other.height
            },
        }
    }

    pub const fn expanded_to(self, other: Self) -> Self {
        Self {
            width: if self.width > other.width {
                self.width
            } else {
                other.width
            },
            height: if self.height > other.height {
                self.height
            } else {
                other.height
            },
        }
    }

    pub const fn shrunk_by(self, margins: IntMargins) -> Self {
        Self {
            width: self.width - margins.left - margins.right,
            height: self.height - margins.top - margins.bottom,
        }
    }

    pub const fn grown_by(self, margins: IntMargins) -> Self {
        Self {
            width: self.width + margins.left + margins.right,
            height: self.height + margins.top + margins.bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntMargins {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl IntMargins {
    pub const ZERO: Self = Self {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn uniform(v: i32) -> Self {
        Self::new(v, v, v, v)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl IntRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_point_size(origin: IntPoint, size: IntSize) -> Self {
        Self {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        }
    }

    pub const fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0
    }

    pub const fn origin(self) -> IntPoint {
        IntPoint::new(self.x, self.y)
    }

    pub const fn size(self) -> IntSize {
        IntSize::new(self.width, self.height)
    }

    pub const fn right_exclusive(self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom_exclusive(self) -> i32 {
        self.y + self.height
    }

    pub const fn margins_removed(self, margins: IntMargins) -> Self {
        Self {
            x: self.x + margins.left,
            y: self.y + margins.top,
            width: self.width - margins.left - margins.right,
            height: self.height - margins.top - margins.bottom,
        }
    }

    fn qt_center(self) -> IntPoint {
        let right = self.x + self.width - 1;
        let bottom = self.y + self.height - 1;
        IntPoint::new(
            (i64::from(self.x) + i64::from(right)).div_euclid(2) as i32,
            (i64::from(self.y) + i64::from(bottom)).div_euclid(2) as i32,
        )
    }

    fn moved_center(size: IntSize, center: IntPoint) -> Self {
        let x = center.x - (size.width - 1) / 2;
        let y = center.y - (size.height - 1) / 2;
        Self::new(x, y, size.width, size.height)
    }
}

fn clamp_inside(outer: IntRect, area: IntRect) -> IntPoint {
    let max_x = area.x.max(area.right_exclusive() - outer.width);
    let max_y = area.y.max(area.bottom_exclusive() - outer.height);
    IntPoint::new(outer.x.clamp(area.x, max_x), outer.y.clamp(area.y, max_y))
}

/// Computes the initial client rect of a dialog centred on `opener` inside `available`.
pub fn centred_dialog_rect(
    opener: IntRect,
    size: IntSize,
    available: IntRect,
    margins: IntMargins,
) -> IntRect {
    let area = available.margins_removed(IntMargins::uniform(DIALOG_MARGIN_PX));
    let clamped_size = size
        .bounded_to(area.size().shrunk_by(margins))
        .expanded_to(IntSize::new(1, 1));
    let outer_size = clamped_size.grown_by(margins);
    let center = opener.qt_center();
    let target_center = IntPoint::new(center.x, center.y + DIALOG_DROP_PX);
    let outer = IntRect::moved_center(outer_size, target_center);
    let clamped_outer = clamp_inside(outer, area);
    IntRect::from_point_size(
        IntPoint::new(
            clamped_outer.x + margins.left,
            clamped_outer.y + margins.top,
        ),
        clamped_size,
    )
}

/// A rect beside `near` that covers none of it, inside `available`: on its right, else on its left,
/// above or below. `None` when no side has the room.
pub fn dialog_rect_beside(near: IntRect, size: IntSize, available: IntRect) -> Option<IntRect> {
    let area = available.margins_removed(IntMargins::uniform(DIALOG_MARGIN_PX));
    let middle = near.x + (near.width - size.width) / 2;
    let places = [
        (near.right_exclusive() + DIALOG_MARGIN_PX, near.y),
        (near.x - DIALOG_MARGIN_PX - size.width, near.y),
        (middle, near.y - DIALOG_MARGIN_PX - size.height),
        (middle, near.bottom_exclusive() + DIALOG_MARGIN_PX),
    ];
    places.into_iter().find_map(|(x, y)| {
        let wanted = IntRect::new(x, y, size.width, size.height);
        let at = clamp_inside(wanted, area);
        let placed = IntRect::from_point_size(at, size);
        let fits = placed.right_exclusive() <= area.right_exclusive()
            && placed.bottom_exclusive() <= area.bottom_exclusive();
        let is_clear = placed.x >= near.right_exclusive()
            || placed.right_exclusive() <= near.x
            || placed.y >= near.bottom_exclusive()
            || placed.bottom_exclusive() <= near.y;
        (fits && is_clear).then_some(placed)
    })
}

/// Validates and clamps a remembered dialog `saved` rect against available `screens`.
pub fn restored_dialog_rect(
    saved: IntRect,
    size: IntSize,
    minimum: IntSize,
    resizable: bool,
    screens: &[IntRect],
    margins: IntMargins,
) -> Option<IntRect> {
    if !saved.is_valid() {
        return None;
    }
    let edge_x = saved.x - margins.left;
    let edge_y = saved.y - margins.top;
    let edge_w = saved.width + margins.left + margins.right;
    if edge_w <= 0 {
        return None;
    }
    let mut best_screen: Option<IntRect> = None;
    let mut best_overlap = 0;
    for &screen in screens {
        if edge_y < screen.y || edge_y >= screen.bottom_exclusive() {
            continue;
        }
        let left = edge_x.max(screen.x);
        let right = (edge_x + edge_w).min(screen.right_exclusive());
        let overlap = (right - left).max(0);
        if overlap > best_overlap {
            best_overlap = overlap;
            best_screen = Some(screen);
        }
    }
    let screen = best_screen?;
    if best_overlap < DIALOG_GRIP_PX.min(edge_w) {
        return None;
    }
    let room = if resizable { 0 } else { DIALOG_MARGIN_PX };
    let desired = if resizable {
        saved.size().expanded_to(minimum)
    } else {
        size
    };
    let max_inner = screen
        .size()
        .shrunk_by(IntMargins::uniform(room))
        .shrunk_by(margins);
    let clamped_size = desired
        .bounded_to(max_inner)
        .expanded_to(IntSize::new(1, 1));
    let outer = IntRect::from_point_size(
        IntPoint::new(saved.x - margins.left, saved.y - margins.top),
        clamped_size.grown_by(margins),
    );
    let clamped_outer = clamp_inside(outer, screen);
    Some(IntRect::from_point_size(
        IntPoint::new(
            clamped_outer.x + margins.left,
            clamped_outer.y + margins.top,
        ),
        clamped_size,
    ))
}

/// Finds a remembered dialog rect in `workspace.dialogGeometry` rows (`"<id>\t<x>,<y>,<w>,<h>"`).
pub fn find_dialog_geometry(rows: &[String], id: &str) -> Option<IntRect> {
    for row in rows {
        let Some((row_id, coords)) = row.split_once('\t') else {
            continue;
        };
        if row_id != id {
            continue;
        }
        let mut parts = coords.split(',');
        let x: i32 = parts.next()?.parse().ok()?;
        let y: i32 = parts.next()?.parse().ok()?;
        let width: i32 = parts.next()?.parse().ok()?;
        let height: i32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let rect = IntRect::new(x, y, width, height);
        return rect.is_valid().then_some(rect);
    }
    None
}

/// Replaces or appends `id`'s geometry entry in `workspace.dialogGeometry` rows.
pub fn replace_dialog_geometry(mut rows: Vec<String>, id: &str, geometry: IntRect) -> Vec<String> {
    let encoded = format!(
        "{id}\t{},{},{},{}",
        geometry.x, geometry.y, geometry.width, geometry.height
    );
    let prefix = format!("{id}\t");
    for existing in &mut rows {
        if existing.starts_with(&prefix) {
            *existing = encoded;
            return rows;
        }
    }
    rows.push(encoded);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dialog_opens_beside_the_panel_or_not_at_all() {
        let screen = IntRect::new(0, 0, 1920, 1080);
        let dialog = IntSize::new(500, 400);
        for (panel, expected) in [
            (IntRect::new(0, 500, 1200, 500), Some((1220, 500))),
            (IntRect::new(800, 700, 1120, 380), Some((280, 660))),
            (IntRect::new(0, 540, 1920, 540), Some((710, 120))),
            (IntRect::new(0, 0, 1920, 1080), None),
        ] {
            let placed = dialog_rect_beside(panel, dialog, screen);
            assert_eq!(placed.map(|at| (at.x, at.y)), expected, "{panel:?}");
        }
    }
}
