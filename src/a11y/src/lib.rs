#![forbid(unsafe_code)]

pub mod controls;
pub mod live_region;
pub mod table;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod text_runs;

pub use controls::ControlA11yExt;
pub use hikari_a11y_core as core;
pub use live_region::{AnnouncementHost, AnnouncementHostHandle, LiveRegion};
pub use table::{
    TableA11yAction, VirtualTableA11yElement, VirtualTableA11yState, attach_virtual_table_a11y,
};
pub use text_runs::TextRunsA11y;

/// Captures and parses the accessibility tree snapshot from a GPUI [`gpui::Window`].
pub fn capture_tree_from_window(
    window: &gpui::Window,
) -> Option<Result<hikari_a11y_core::A11yTreeSnapshot, hikari_a11y_core::SnapshotError>> {
    window
        .debug_a11y_tree_json()
        .map(|json| hikari_a11y_core::A11yTreeSnapshot::parse_gpui_debug_json(&json))
}
