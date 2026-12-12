use gpui::{CursorStyle, Hsla, WindowId};

use crate::chrome::DockPalette;
use crate::geometry::{DropZone, ResizeEdges, ScreenRect};
use crate::header::{DOCK_HEADER_HEIGHT, DOCK_MENU_INSET, GroupHeaderLayout, HeaderMode};

/// Visual drop highlight computed for an in-flight panel drag over a dock group.
#[derive(Clone, Debug, PartialEq)]
pub struct DropHighlight {
    pub target_panel: String,
    pub zone: DropZone,
    pub rect: ScreenRect,
    pub border_width: f32,
    pub fill: Hsla,
    pub border: Hsla,
}

impl DropHighlight {
    pub fn for_palette(
        target_panel: impl Into<String>,
        zone: DropZone,
        group_rect: ScreenRect,
        palette: &DockPalette,
    ) -> Self {
        Self {
            target_panel: target_panel.into(),
            zone,
            rect: drop_highlight_rect(group_rect, zone),
            border_width: 1.0,
            fill: palette.drop_fill,
            border: palette.accent,
        }
    }
}

/// Maps a pointer position inside `group_rect` to a dock [`DropZone`].
///
/// Points in the header row map to [`DropZone::InnerCenter`] (tabbed drop); points in the
/// outer quarter along each edge map to the corresponding inner split zone; points in the
/// middle map to [`DropZone::InnerCenter`].
pub fn hit_test_drop_zone(
    group_rect: ScreenRect,
    pointer: (i32, i32),
    header_height: i32,
) -> Option<DropZone> {
    if !group_rect.contains_point(pointer.0, pointer.1) {
        return None;
    }
    let dx = pointer.0 - group_rect.left();
    let dy = pointer.1 - group_rect.top();
    if dy < header_height {
        return Some(DropZone::InnerCenter);
    }
    let edge_x = (group_rect.width / 4).max(1);
    let edge_y = (group_rect.height / 4).max(1);
    if dx < edge_x {
        Some(DropZone::InnerLeft)
    } else if dx >= group_rect.width - edge_x {
        Some(DropZone::InnerRight)
    } else if dy < edge_y.max(header_height + 1) {
        Some(DropZone::InnerTop)
    } else if dy >= group_rect.height - edge_y {
        Some(DropZone::InnerBottom)
    } else {
        Some(DropZone::InnerCenter)
    }
}

/// Computes the highlight rectangle covering the landing region for `zone` over `group_rect`.
pub fn drop_highlight_rect(group_rect: ScreenRect, zone: DropZone) -> ScreenRect {
    let half_w = (group_rect.width / 2).max(1);
    let half_h = (group_rect.height / 2).max(1);
    let quarter_w = (group_rect.width / 4).max(1);
    let quarter_h = (group_rect.height / 4).max(1);
    match zone {
        DropZone::InnerLeft => ScreenRect::new(
            group_rect.left(),
            group_rect.top(),
            half_w,
            group_rect.height,
        ),
        DropZone::InnerRight => ScreenRect::new(
            group_rect.right_exclusive() - half_w,
            group_rect.top(),
            half_w,
            group_rect.height,
        ),
        DropZone::InnerTop => ScreenRect::new(
            group_rect.left(),
            group_rect.top(),
            group_rect.width,
            half_h,
        ),
        DropZone::InnerBottom => ScreenRect::new(
            group_rect.left(),
            group_rect.bottom_exclusive() - half_h,
            group_rect.width,
            half_h,
        ),
        DropZone::InnerCenter => group_rect,
        DropZone::OuterLeft => ScreenRect::new(
            group_rect.left(),
            group_rect.top(),
            quarter_w,
            group_rect.height,
        ),
        DropZone::OuterRight => ScreenRect::new(
            group_rect.right_exclusive() - quarter_w,
            group_rect.top(),
            quarter_w,
            group_rect.height,
        ),
        DropZone::OuterTop => ScreenRect::new(
            group_rect.left(),
            group_rect.top(),
            group_rect.width,
            quarter_h,
        ),
        DropZone::OuterBottom => ScreenRect::new(
            group_rect.left(),
            group_rect.bottom_exclusive() - quarter_h,
            group_rect.width,
            quarter_h,
        ),
    }
}

/// Active panel drag session owned by one main window's [`crate::DockWorkspace`].
#[derive(Clone, Debug, PartialEq)]
pub struct DockDragSession {
    pub source_window: WindowId,
    pub panels: Vec<String>,
    pub active_highlight: Option<DropHighlight>,
}

/// Which region of a floating panel's header a pointer hit landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatingHeaderHit {
    TitleText,
    FreeHeaderSpace,
    TabStripGap,
    MenuButton,
    ToolbarSlot,
    Outside,
}

impl FloatingHeaderHit {
    /// Returns whether pressing and dragging on this region initiates an in-app dock drag
    /// rather than a native OS system move.
    pub const fn starts_dock_drag(self) -> bool {
        matches!(
            self,
            Self::TitleText | Self::FreeHeaderSpace | Self::TabStripGap
        )
    }
}

/// Hit-tests `point` inside a floating panel header of `header_width` using its resolved layout.
pub fn hit_test_floating_header(
    layout: &GroupHeaderLayout,
    header_width: f32,
    title_content_width: f32,
    point: (f32, f32),
) -> FloatingHeaderHit {
    let (x, y) = point;
    if x < 0.0 || x >= header_width || y < 0.0 || y >= layout.header_height.max(DOCK_HEADER_HEIGHT)
    {
        return FloatingHeaderHit::Outside;
    }
    if x >= layout.menu_button_x && x < layout.menu_button_x + layout.menu_button_width {
        return FloatingHeaderHit::MenuButton;
    }
    if layout.toolbar_visible && layout.toolbar_width > 0.0 {
        let tb_right = header_width - DOCK_MENU_INSET;
        let tb_left = tb_right - layout.toolbar_width;
        if x >= tb_left && x <= tb_right {
            return FloatingHeaderHit::ToolbarSlot;
        }
    }
    match layout.mode {
        HeaderMode::Title => {
            let title_end =
                (12.0 + title_content_width).min(layout.menu_button_x - DOCK_MENU_INSET);
            if x >= 12.0 && x < title_end {
                FloatingHeaderHit::TitleText
            } else {
                FloatingHeaderHit::FreeHeaderSpace
            }
        }
        HeaderMode::Tab => {
            let tabs_end: f32 = layout.tabs.iter().map(|t| t.width).sum();
            if x < tabs_end {
                FloatingHeaderHit::TitleText
            } else {
                FloatingHeaderHit::TabStripGap
            }
        }
    }
}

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
