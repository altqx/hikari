use gpui::{App, Global};

struct LineAdvanced;

impl Global for LineAdvanced {}

/// Tells the video that a commit moved to the next line, so it may play that line.
pub fn note_line_advanced(cx: &mut App) {
    cx.set_global(LineAdvanced);
}

/// Whether [`note_line_advanced`] was called since the last call of this.
pub fn take_line_advanced(cx: &mut App) -> bool {
    let advanced = cx.has_global::<LineAdvanced>();
    if advanced {
        cx.remove_global::<LineAdvanced>();
    }
    advanced
}
