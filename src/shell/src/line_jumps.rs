use gpui::{App, Global};
use hikari_document::{DocumentId, LineId};

/// A line that a search, the spellchecker or a list entry went to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineJump {
    pub document: DocumentId,
    pub line: LineId,
}

/// The latest jump; observe it with `cx.observe_global::<LineJumpGlobal>` to hear about each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineJumpGlobal(pub LineJump);

impl Global for LineJumpGlobal {}

/// Asks the grids showing `document` to bring `line` into view.
pub fn show_line_in_grid(document: DocumentId, line: LineId, cx: &mut App) {
    cx.set_global(LineJumpGlobal(LineJump { document, line }));
}
