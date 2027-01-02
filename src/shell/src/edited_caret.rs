use std::ops::Range;
use std::rc::Rc;

use gpui::{AnyWindowHandle, App, Bounds, Global, Pixels, Window};
use hikari_document::{DocumentId, LineId};
use hikari_editor_core::{SyllableText, display_offset, project};
use hikari_seams::EditorField;
use hikari_settings::WindowId;

use crate::menu_bar::MenuItem;

/// The caret of the line editor's edited text field.
#[derive(Clone, Debug)]
pub struct EditedCaret {
    pub document: DocumentId,
    pub line: LineId,
    /// [`EditorField::Text`] or [`EditorField::Translation`].
    pub field: EditorField,
    /// The field's raw ASS text, including edits not yet saved to the line.
    pub raw_text: String,
    /// UTF-16 length of the original's leading tags that a translation stores but `raw_text` omits.
    pub carried_lead_utf16: usize,
    /// How the field shows the text of a `.hss` karaoke block.
    pub syllables: Option<SyllableText>,
    /// `true` when the field shows its text without override tags.
    pub tags_hidden: bool,
    /// UTF-16 offset into the shown text; compare it with [`Self::shown_span`].
    pub offset_utf16: usize,
    /// The window that shows the field.
    pub window: AnyWindowHandle,
    /// The caret in `window`'s coordinates, or `None` before the field is first painted.
    pub bounds: Option<Bounds<Pixels>>,
}

impl EditedCaret {
    /// Where a UTF-16 span of the line's stored text lies in the shown text.
    pub fn shown_span(&self, raw_utf16: Range<usize>) -> Range<usize> {
        let start = raw_utf16.start.saturating_sub(self.carried_lead_utf16);
        let end = raw_utf16.end.saturating_sub(self.carried_lead_utf16);
        let (text, start, end) = match &self.syllables {
            Some(syllables) => (
                syllables.text(),
                syllables.from_karaoke(start),
                syllables.from_karaoke(end),
            ),
            None => (self.raw_text.as_str(), start, end),
        };
        if !self.tags_hidden {
            return start..end;
        }
        let projection = project(text);
        display_offset(&projection, start)..display_offset(&projection, end)
    }
}

/// Returns the [`EditedCaret`], or `None` without an open line.
pub type EditedCaretFn = dyn Fn(&Window, &App) -> Option<EditedCaret>;

/// Reads the [`EditedCaret`]; the line editor installs it.
#[derive(Clone)]
pub struct EditedCaretSource(pub Rc<EditedCaretFn>);

impl Global for EditedCaretSource {}

/// The line editor's caret, with keyboard focus read from `window`, or `None` when no line editor
/// is installed or it has no line.
pub fn edited_caret(window: &Window, cx: &App) -> Option<EditedCaret> {
    let source = cx.try_global::<EditedCaretSource>()?.0.clone();
    source(window, cx)
}

pub type CaretFixRowsFn = dyn Fn(&EditedCaret, &mut App) -> Vec<MenuItem>;

/// Makes the menu rows of [`caret_fix_rows`]; the problems panel installs it.
#[derive(Clone)]
pub struct CaretFixRows(pub Rc<CaretFixRowsFn>);

impl Global for CaretFixRows {}

/// Menu rows that apply the quick fixes of the problems at `caret`.
pub fn caret_fix_rows(caret: &EditedCaret, cx: &mut App) -> Vec<MenuItem> {
    let rows = cx.try_global::<CaretFixRows>().map(|rows| rows.0.clone());
    rows.map(|rows| rows(caret, cx)).unwrap_or_default()
}

/// Which of the line's two texts a selection belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineText {
    /// The translation while translating, else the text.
    Edited,
    /// The text the video shows: like [`Self::Edited`], but the text while the translation is empty.
    OnVideo,
    /// The text, also while translating.
    Original,
}

/// A selection in the line editor; both ranges are empty at a plain caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineSelection {
    /// UTF-16 offsets into the line's stored text, override tags included.
    pub raw_utf16: Range<usize>,
    /// UTF-16 offsets into the text as the field shows it.
    pub shown_utf16: Range<usize>,
    /// The selected text as the field shows it.
    pub shown_text: String,
}

/// A selection to set, as UTF-16 offsets; offsets past the end stop at the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineSpan {
    Raw(Range<usize>),
    Shown(Range<usize>),
}

pub type ReadLineSelectionFn = dyn Fn(WindowId, LineText, &App) -> Option<LineSelection>;
pub type SelectInLineFn = dyn Fn(WindowId, LineText, LineSpan, &mut App);

/// Reads and sets the [`LineSelection`]; the line editor installs it.
#[derive(Clone)]
pub struct LineSelectionPort {
    pub read: Rc<ReadLineSelectionFn>,
    pub select: Rc<SelectInLineFn>,
}

impl Global for LineSelectionPort {}

/// The caret or selection of shell window `window`'s line editor, or `None` without an open line.
pub fn line_selection(window: WindowId, text: LineText, cx: &App) -> Option<LineSelection> {
    let read = cx.try_global::<LineSelectionPort>()?.read.clone();
    read(window, text, cx)
}

/// Moves the caret or selection of shell window `window`'s line editor without taking keyboard
/// focus. It takes effect once the running update ends, so an edit made just before it is already in the field.
pub fn select_in_line(window: WindowId, text: LineText, span: LineSpan, cx: &mut App) {
    let Some(select) = cx
        .try_global::<LineSelectionPort>()
        .map(|port| port.select.clone())
    else {
        return;
    };
    cx.defer(move |cx| select(window, text, span, cx));
}
