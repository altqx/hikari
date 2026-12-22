use std::collections::HashSet;

use gpui::{App, Global};
use hikari_document::LineId;

/// The lines the grid shows (filter passed, folded runs included); `None` means every line.
/// Commands that leave hidden lines out ask here, as qt-final's `shownLines` does.
pub struct ShownLines(pub fn(&App) -> Option<HashSet<LineId>>);

impl Global for ShownLines {}

pub fn shown_lines(cx: &App) -> Option<HashSet<LineId>> {
    cx.try_global::<ShownLines>().and_then(|s| (s.0)(cx))
}

/// Tells everyone observing [`ShownLines`] that the grid shows other lines now.
pub fn shown_lines_changed(cx: &mut App) {
    if cx.has_global::<ShownLines>() {
        let _ = cx.global_mut::<ShownLines>();
    }
}
