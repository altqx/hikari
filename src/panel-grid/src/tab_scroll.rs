use std::collections::HashMap;

use gpui::{App, Global};
use hikari_document::DocumentId;

#[derive(Default)]
struct GridTabScroll(HashMap<DocumentId, usize>);

impl Global for GridTabScroll {}

/// Returns the stored top visible grid row for `document`, or `None` if no grid has shown it yet.
pub fn grid_scroll_position(document: DocumentId, cx: &App) -> Option<usize> {
    cx.try_global::<GridTabScroll>()
        .and_then(|state| state.0.get(&document).copied())
}

/// Sets the row the grid puts on top when it next shows `document`.
pub fn record_grid_scroll_position(document: DocumentId, row: usize, cx: &mut App) {
    cx.default_global::<GridTabScroll>().0.insert(document, row);
}

/// Set each time the user or a command scrolls a main grid to another row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridTopRow {
    pub document: DocumentId,
    /// The row in the Document, whatever the grid's filter hides.
    pub row: usize,
}

impl Global for GridTopRow {}
