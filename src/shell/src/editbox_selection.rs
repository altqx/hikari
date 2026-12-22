use std::rc::Rc;

use gpui::{App, Global};

/// The edit box's selection in its focused field, as UTF-16 offsets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditboxSelection {
    pub start_utf16: usize,
    pub end_utf16: usize,
    /// `true` when the offsets index the shown text with override tags hidden, not the raw line.
    pub tags_hidden: bool,
}

/// Returns the edit box's current [`EditboxSelection`], or `None` without an open line.
pub type EditboxSelectionFn = dyn Fn(&App) -> Option<EditboxSelection>;

/// Reads the edit box's current [`EditboxSelection`]; the edit box installs it, font and colour dialogs read it.
#[derive(Clone)]
pub struct EditboxSelectionSource(pub Rc<EditboxSelectionFn>);

impl Global for EditboxSelectionSource {}

/// The edit box's current selection, or `None` when no edit box is installed or it has no line.
pub fn editbox_selection(cx: &App) -> Option<EditboxSelection> {
    let source = cx.try_global::<EditboxSelectionSource>()?.0.clone();
    source(cx)
}
