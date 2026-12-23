#![forbid(unsafe_code)]

pub mod chrome;
pub mod drag;
pub mod envelope;
pub mod error;
pub mod floating;
pub mod focus;
mod freed_space;
pub mod geometry;
mod group_header;
pub mod header;
pub mod panel;
pub mod place;
mod room;
pub mod separator;
pub mod sidebars;
pub mod tabs;
mod tooltip;
pub mod workspace;

use gpui::{App, actions};
pub use gpui_component::Placement;

actions!(
    hikari_dock,
    [
        /// Shift+F10 or the Menu key, dispatched to the focused element: a control opens its own
        /// menu from `on_action`. Unhandled, the key falls through to key-down listeners.
        ShowFocusedContextMenu
    ]
);

pub use chrome::{DockLabels, DockPalette, create_dock_area};
pub use drag::{
    DockDragSession, DropHighlight, FLOATING_RESIZE_GRIPS, FloatingHeaderHit, FloatingResizeGrip,
    FloatingWindowMenuAction, ScaleSizeGuard, drop_highlight_rect, hit_test_drop_zone,
    hit_test_floating_header,
};
pub use envelope::{
    DEFAULT_MAX_PANELS, ENVELOPE_SCHEMA_VERSION, FloatingPanelState, FloatingWindowState,
    RestoreOutcome, SavedWindowBounds, WorkspaceEnvelope, count_leaf_panels,
};
pub use error::DockError;
pub use floating::{
    FLOATING_SHADOW_PX, FLOATING_TITLE_GAP_PX, FloatingChromeState, FloatingEntry, FloatingHost,
    FloatingKeyHandler, FloatingOverlay, FloatingWindowConfig, FloatingWindowRecord, SystemFrame,
    clamp_window_to_available, frame_size, resize_frame, server_side_frame,
};
pub use focus::{
    ESCAPE_KEEPS_FOCUS_PANELS, cycle_panels_in, focused_panel_in, order_panel_cycle,
    set_panel_initial_focus, set_tab_focus_marker, workspace_for_window,
};
pub use freed_space::set_space_sharing;
pub use geometry::{
    DropZone, ResizeEdges, ScreenRect, drop_keeps_its_group, groups_by_nearness, mostly_on_screens,
    resized_from, whole_on_screen_at, whole_on_screens,
};
pub use header::{
    ComputedTab, DOCK_CUTOFF_TAB_WIDTH, DOCK_HEADER_HEIGHT, DOCK_MENU_BUTTON_SIZE, DOCK_MENU_INSET,
    DOCK_TAB_FADE_MAX_WIDTH, DOCK_TOOLBAR_ROOM_MARGIN, DOCK_TOOLBAR_SLOT_PADDING, DockToolbarRoom,
    GroupHeaderLayout, HeaderFocusDirection, HeaderFocusResult, HeaderFocusTarget, HeaderMode,
    MenuTrigger, PanelHeaderDescriptor, TabMeasurement, ToolbarSpec, compute_group_header_layout,
    step_header_focus,
};
pub use panel::{
    BasePanel, BasePanelView, DockArea, DockAreaState, DockEvent, DockLayout, DockPanelEntry,
    DockPanelMeta, DockPlacement, DockSkin, DockState, InsertTarget, NodeId, PANEL_BODY_MARGIN,
    PaneTree, Panel, PanelBuildContext, PanelCatalog, PanelEvent, PanelId, PanelInfo,
    PanelRegistry, PanelState, PanelView, RootKind, TabGroup, dock_panel_right_of,
    find_panel_placement, panel_handle, register_catalog_panels, register_panel,
    register_window_catalog, unregister_window_catalog, window_catalog,
};
pub use place::PanelPlace;
pub use room::{PanelRoom, Reach};
pub use separator::{
    DOCK_SEPARATOR_HANDLE_EXTENT, DOCK_SEPARATOR_THICKNESS, SeparatorCursor, SeparatorHit,
    SeparatorOrientation, SeparatorSegment, drag_separator_hit, hit_test_separators,
};
pub use sidebars::{
    BOTH_SIDEBARS_THRESHOLD, MIDDLE_MIN_WIDTH, SIDEBAR_COMPACT_TOOLBAR_MAX, SIDEBAR_DEFAULT_WIDTH,
    SIDEBAR_GRIP_OVER_BODY, SIDEBAR_ICON_GAP, SIDEBAR_ICON_SIZE, SIDEBAR_MAX_WIDTH,
    SIDEBAR_MIN_WIDTH, SIDEBAR_STRIP_HEIGHT, SIDEBAR_STRIP_MARGIN, SIDEBAR_TOOLBAR_GAP,
    SideBarEdge, SideBarFrameState, SideBarSlot, SideBarStripIconLayout, SideBarStripLayout,
    both_side_bars_fit, compute_sidebar_strip_layout,
};
pub use tabs::{TabLayoutController, TabLayoutEntry, TabSwitchOutcome};
pub use tooltip::set_dock_tooltip;
pub use workspace::{CenterOverlay, DockWorkspace, DockWorkspaceEvent};

/// Initializes `gpui-component` docking infrastructure and the global panel registry.
pub fn init(cx: &mut App) {
    gpui_component::init(cx);
}
