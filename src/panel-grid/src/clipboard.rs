use gpui::{App, Entity};
use hikari_grid_core::copy_rows;
use hikari_shell::DocumentSessionEntity;

/// Serializes the selected subtitle lines to clipboard text.
pub fn copy_selected_lines(session: &Entity<DocumentSessionEntity>, cx: &App) -> String {
    let bytes = copy_rows(session.read(cx).session());
    String::from_utf8_lossy(&bytes).into_owned()
}
