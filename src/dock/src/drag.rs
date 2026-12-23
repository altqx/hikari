use gpui::CursorStyle;

use crate::geometry::ResizeEdges;

/// Actions exposed in a multi-group floating window's own title-bar menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatingWindowMenuAction {
    Dock,
    Close,
}

/// One of the 8 resize grips (4 edges + 4 corners) surrounding a floating panel window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatingResizeGrip {
    pub name: &'static str,
    pub edges: ResizeEdges,
    pub cursor: CursorStyle,
}

pub const FLOATING_RESIZE_GRIPS: [FloatingResizeGrip; 8] = [
    FloatingResizeGrip {
        name: "resizeLeft",
        edges: ResizeEdges::LEFT,
        cursor: CursorStyle::ResizeLeftRight,
    },
    FloatingResizeGrip {
        name: "resizeRight",
        edges: ResizeEdges::RIGHT,
        cursor: CursorStyle::ResizeLeftRight,
    },
    FloatingResizeGrip {
        name: "resizeTop",
        edges: ResizeEdges::TOP,
        cursor: CursorStyle::ResizeUpDown,
    },
    FloatingResizeGrip {
        name: "resizeBottom",
        edges: ResizeEdges::BOTTOM,
        cursor: CursorStyle::ResizeUpDown,
    },
    FloatingResizeGrip {
        name: "resizeTopLeft",
        edges: ResizeEdges::TOP_LEFT,
        cursor: CursorStyle::ResizeUpRightDownLeft,
    },
    FloatingResizeGrip {
        name: "resizeTopRight",
        edges: ResizeEdges::TOP_RIGHT,
        cursor: CursorStyle::ResizeUpLeftDownRight,
    },
    FloatingResizeGrip {
        name: "resizeBottomLeft",
        edges: ResizeEdges::BOTTOM_LEFT,
        cursor: CursorStyle::ResizeUpLeftDownRight,
    },
    FloatingResizeGrip {
        name: "resizeBottomRight",
        edges: ResizeEdges::BOTTOM_RIGHT,
        cursor: CursorStyle::ResizeUpRightDownLeft,
    },
];

/// Preserves a floating panel's logical size across DPI scale transitions, ignoring premature
/// OS-initiated resizes (such as Windows `WM_DPICHANGED`) that arrive before the new scale settles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaleSizeGuard {
    logical_size: (i32, i32),
    scale: f64,
    min_size: (i32, i32),
}

impl ScaleSizeGuard {
    pub fn new(initial_size: (i32, i32), initial_scale: f64, min_size: (i32, i32)) -> Self {
        let min_w = min_size.0.max(1);
        let min_h = min_size.1.max(1);
        Self {
            logical_size: (initial_size.0.max(min_w), initial_size.1.max(min_h)),
            scale: initial_scale.max(0.25),
            min_size: (min_w, min_h),
        }
    }

    pub fn logical_size(&self) -> (i32, i32) {
        self.logical_size
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Records a resize event when the OS native scale matches the settled scale; ignores
    /// transient resizes fired while a DPI transition is still in flight.
    pub fn on_resize(&mut self, reported_size: (i32, i32), native_scale: f64) {
        if (native_scale - self.scale).abs() <= 0.001 {
            self.logical_size = (
                reported_size.0.max(self.min_size.0),
                reported_size.1.max(self.min_size.1),
            );
        }
    }

    /// Updates the settled scale factor and returns the logical size to restore on the window.
    pub fn on_scale_changed(&mut self, new_scale: f64) -> (i32, i32) {
        self.scale = new_scale.max(0.25);
        self.logical_size = (
            self.logical_size.0.max(self.min_size.0),
            self.logical_size.1.max(self.min_size.1),
        );
        self.logical_size
    }
}
