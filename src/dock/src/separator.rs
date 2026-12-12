pub const DOCK_SEPARATOR_THICKNESS: f32 = 1.0;
pub const DOCK_SEPARATOR_HANDLE_EXTENT: f32 = 11.0;

/// Orientation of a dock split separator line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeparatorOrientation {
    Vertical,
    Horizontal,
}

/// Cursor shape requested when hovering a separator line or junction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeparatorCursor {
    None,
    HorizontalResize,
    VerticalResize,
    MoveJunction,
}

/// One draggable 1 px dock separator line with an 11 px hit handle centered on `position`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeparatorSegment {
    pub id: usize,
    pub orientation: SeparatorOrientation,
    /// X coordinate for [`SeparatorOrientation::Vertical`] or Y coordinate for [`SeparatorOrientation::Horizontal`].
    pub position: f32,
    /// Span start along the perpendicular axis (Y for vertical, X for horizontal).
    pub start: f32,
    /// Span end along the perpendicular axis.
    pub end: f32,
    /// Minimum allowed `position` respecting neighbour minimum sizes.
    pub min_pos: f32,
    /// Maximum allowed `position` respecting neighbour minimum sizes.
    pub max_pos: f32,
}

impl SeparatorSegment {
    pub const fn thickness(&self) -> f32 {
        DOCK_SEPARATOR_THICKNESS
    }

    pub const fn handle_extent(&self) -> f32 {
        DOCK_SEPARATOR_HANDLE_EXTENT
    }

    pub fn contains_point(&self, point: (f32, f32), half_handle: f32) -> bool {
        let (x, y) = point;
        match self.orientation {
            SeparatorOrientation::Vertical => {
                (x - self.position).abs() <= half_handle
                    && y >= self.start - half_handle
                    && y <= self.end + half_handle
            }
            SeparatorOrientation::Horizontal => {
                (y - self.position).abs() <= half_handle
                    && x >= self.start - half_handle
                    && x <= self.end + half_handle
            }
        }
    }

    pub fn move_by(&mut self, delta: f32) -> f32 {
        let clamped = (self.position + delta).clamp(self.min_pos, self.max_pos);
        let applied = clamped - self.position;
        self.position = clamped;
        applied
    }
}

/// Hit-test outcome on a set of dock [`SeparatorSegment`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeparatorHit {
    None,
    Single {
        id: usize,
        orientation: SeparatorOrientation,
    },
    Junction {
        vertical_ids: Vec<usize>,
        horizontal_ids: Vec<usize>,
    },
}

impl SeparatorHit {
    pub fn cursor(&self) -> SeparatorCursor {
        match self {
            Self::None => SeparatorCursor::None,
            Self::Single {
                orientation: SeparatorOrientation::Vertical,
                ..
            } => SeparatorCursor::HorizontalResize,
            Self::Single {
                orientation: SeparatorOrientation::Horizontal,
                ..
            } => SeparatorCursor::VerticalResize,
            Self::Junction { .. } => SeparatorCursor::MoveJunction,
        }
    }
}

/// Hit-tests `point` against `segments` using [`DOCK_SEPARATOR_HANDLE_EXTENT`] (11 px).
///
/// When both a vertical and horizontal separator lie within the handle radius (a T-junction
/// or +-junction), all collinear segments meeting at that junction are returned together.
pub fn hit_test_separators(segments: &[SeparatorSegment], point: (f32, f32)) -> SeparatorHit {
    let half = DOCK_SEPARATOR_HANDLE_EXTENT / 2.0;
    let mut vertical_ids = Vec::new();
    let mut horizontal_ids = Vec::new();

    for seg in segments {
        if seg.contains_point(point, half) {
            match seg.orientation {
                SeparatorOrientation::Vertical => vertical_ids.push(seg.id),
                SeparatorOrientation::Horizontal => horizontal_ids.push(seg.id),
            }
        }
    }

    match (vertical_ids.is_empty(), horizontal_ids.is_empty()) {
        (true, true) => SeparatorHit::None,
        (false, true) => SeparatorHit::Single {
            id: vertical_ids[0],
            orientation: SeparatorOrientation::Vertical,
        },
        (true, false) => SeparatorHit::Single {
            id: horizontal_ids[0],
            orientation: SeparatorOrientation::Horizontal,
        },
        (false, false) => SeparatorHit::Junction {
            vertical_ids,
            horizontal_ids,
        },
    }
}

/// Applies a pointer drag `(dx, dy)` to every separator captured by `hit`, clamping each
/// collinear axis to the tightest `[min_pos, max_pos]` constraint across its participating
/// segments while keeping orthogonal axes independent.
pub fn drag_separator_hit(
    segments: &mut [SeparatorSegment],
    hit: &SeparatorHit,
    dx: f32,
    dy: f32,
) -> (f32, f32) {
    match hit {
        SeparatorHit::None => (0.0, 0.0),
        SeparatorHit::Single { id, orientation } => {
            if let Some(seg) = segments.iter_mut().find(|s| s.id == *id) {
                match orientation {
                    SeparatorOrientation::Vertical => (seg.move_by(dx), 0.0),
                    SeparatorOrientation::Horizontal => (0.0, seg.move_by(dy)),
                }
            } else {
                (0.0, 0.0)
            }
        }
        SeparatorHit::Junction {
            vertical_ids,
            horizontal_ids,
        } => {
            let applied_x = apply_group_delta(segments, vertical_ids, dx);
            let applied_y = apply_group_delta(segments, horizontal_ids, dy);
            (applied_x, applied_y)
        }
    }
}

fn apply_group_delta(segments: &mut [SeparatorSegment], ids: &[usize], delta: f32) -> f32 {
    if ids.is_empty() {
        return 0.0;
    }
    let mut min_delta = f32::NEG_INFINITY;
    let mut max_delta = f32::INFINITY;
    for seg in segments.iter().filter(|s| ids.contains(&s.id)) {
        min_delta = min_delta.max(seg.min_pos - seg.position);
        max_delta = max_delta.min(seg.max_pos - seg.position);
    }
    if min_delta > max_delta {
        return 0.0;
    }
    let applied = delta.clamp(min_delta, max_delta);
    for seg in segments.iter_mut().filter(|s| ids.contains(&s.id)) {
        seg.position += applied;
    }
    applied
}
