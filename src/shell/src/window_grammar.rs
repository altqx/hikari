use std::ops::Range;
use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_document::SubtitleFormat;
use hikari_settings::WindowId;

/// A grammar finding in one line's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarMark {
    /// Bytes of the raw text to underline.
    pub range: Range<usize>,
    /// UTF-16 range of the checked text, for `hikari_grammar::replace_grammar`.
    pub checked: Range<usize>,
    pub text: String,
    pub message: String,
    pub suggestions: Vec<String>,
    /// Whether `text` is a word a dictionary could take.
    pub word: bool,
    pub group: Option<usize>,
    pub group_name: String,
}

pub type LineGrammarFn = Rc<dyn Fn(WindowId, &str, SubtitleFormat, &mut App) -> Vec<GrammarMark>>;
pub type IgnoreGrammarGroupFn = Rc<dyn Fn(usize, &mut App)>;

/// Grammar of the line being edited. Views that show it observe this global: it changes whenever
/// [`line_grammar`] may answer differently.
pub struct WindowGrammar {
    line: LineGrammarFn,
    ignore_group: IgnoreGrammarGroupFn,
}

impl Global for WindowGrammar {}

impl WindowGrammar {
    pub fn new(line: LineGrammarFn, ignore_group: IgnoreGrammarGroupFn) -> Self {
        Self { line, ignore_group }
    }
}

/// What is known about the grammar of `raw`, the text of the line edited in `window`. Asking about
/// a new text starts its check once typing pauses; until the answer comes this is empty.
pub fn line_grammar(
    window: WindowId,
    raw: &str,
    format: SubtitleFormat,
    cx: &mut App,
) -> Vec<GrammarMark> {
    match cx.try_global::<WindowGrammar>().map(|g| g.line.clone()) {
        Some(line) => line(window, raw, format, cx),
        None => Vec::new(),
    }
}

/// Turns off the rules of a [`GrammarMark::group`], with a notice that offers to undo it.
pub fn ignore_grammar_group(group: usize, cx: &mut App) {
    let ignore = cx
        .try_global::<WindowGrammar>()
        .map(|g| g.ignore_group.clone());
    if let Some(ignore) = ignore {
        ignore(group, cx);
    }
}

/// Tells the observers of [`WindowGrammar`] to ask again.
pub fn grammar_changed(cx: &mut App) {
    if cx.has_global::<WindowGrammar>() {
        cx.update_global::<WindowGrammar, _>(|_, _| {});
    }
}
