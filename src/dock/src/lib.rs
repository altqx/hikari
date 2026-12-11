#![forbid(unsafe_code)]

pub mod chrome;
pub mod envelope;
pub mod error;
pub mod floating;
pub mod panel;
pub mod sidebars;
pub mod tabs;
pub mod workspace;

use gpui::App;

pub use chrome::{DockLabels, DockPalette, create_dock_area};
pub use envelope::{
    DEFAULT_MAX_PANELS, ENVELOPE_SCHEMA_VERSION, FloatingPanelState, RestoreOutcome,
    SavedWindowBounds, WorkspaceEnvelope, count_leaf_panels,
};
pub use error::DockError;
pub use floating::{FloatingEntry, FloatingHost, FloatingWindowConfig, clamp_window_to_available};
pub use panel::{
    BasePanel, DockArea, DockAreaState, DockEvent, DockLayout, DockPanelEntry, DockPanelMeta,
    DockPlacement, DockSkin, DockState, InsertTarget, NodeId, PaneTree, Panel, PanelBuildContext,
    PanelCatalog, PanelEvent, PanelId, PanelInfo, PanelRegistry, PanelState, PanelView, RootKind,
    TabGroup, dock_panel_right_of, find_panel_placement, panel_handle, register_catalog_panels,
    register_panel,
};
pub use sidebars::{
    BOTH_SIDEBARS_THRESHOLD, MIDDLE_MIN_WIDTH, SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MIN_WIDTH,
    SIDEBAR_STRIP_HEIGHT, SideBarEdge, SideBarFrameState, SideBarSlot,
};
pub use tabs::{TabLayoutController, TabLayoutEntry, TabSwitchOutcome};
pub use workspace::DockWorkspace;

/// Initializes `gpui-component` docking infrastructure and the global panel registry.
pub fn init(cx: &mut App) {
    gpui_component::init(cx);
}
