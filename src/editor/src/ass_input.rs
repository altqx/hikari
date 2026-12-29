use std::borrow::Cow;
use std::cell::OnceCell;
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, KeyBinding, Keystroke, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ScrollDelta, ScrollEvent, SharedString,
    Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, VisualRun, Window, WrappedLine,
    actions, div, fill, point, prelude::*, px, relative, size,
};
use hikari_a11y::{ControlA11yExt as _, TextRunsA11y};
use hikari_editor_core::{SyntaxRole, SyntaxRun};
use hikari_seams::{SpellMark, SpellMarkKind};
use hikari_shell::{
    TextMenuAction, TextMenuCapabilities, active_theme, clipboard_has_text, colour_to_rgba,
    command_of_key, note_used_text_field, text_direction,
};
use hikari_theme::{ResolvedTheme, ThemeMetrics, UiFont, points_to_px};
use smallvec::SmallVec;

use crate::field_history::FieldHistory;
use crate::problem_marks::{MarkedRow, ProblemHover, ProblemMark};
use crate::suggestions::ProvidedHover;
use crate::tag_popup::LINES_PER_NOTCH;
use crate::text_steps::{
    backspace_start, next_grapheme, next_word, previous_grapheme, previous_word, word_at,
};

const CARET_WIDTH: Pixels = px(1.0);
pub const ASS_TEXT_INPUT_CONTEXT: &str = "HikariAssTextInput";

actions!(
    hikari_ass_text_input,
    [
        Backspace,
        Delete,
        DeleteWordBefore,
        DeleteWordAfter,
        DeleteToEnd,
        DeleteAll,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        EndByLetter,
        SelectHome,
        SelectEnd,
        DocumentStart,
        DocumentEnd,
        SelectDocumentStart,
        SelectDocumentEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Enter,
        ShiftEnter,
        CtrlEnter,
        Tab,
        ShiftTab,
        Escape,
        OpenContextMenu,
        Undo,
        Redo,
    ]
);

/// Registers default keybindings for [`AssTextInput`].
pub fn bind_ass_input_keys(cx: &mut App) {
    let ctx = Some(ASS_TEXT_INPUT_CONTEXT);
    #[cfg(target_os = "macos")]
    let (
        word_left,
        word_right,
        sel_word_left,
        sel_word_right,
        sel_all,
        copy,
        cut,
        paste,
        commit_stay,
        doc_start,
        doc_end,
        sel_doc_start,
        sel_doc_end,
        delete_word_before,
        delete_word_after,
    ) = (
        "alt-left",
        "alt-right",
        "alt-shift-left",
        "alt-shift-right",
        "cmd-a",
        "cmd-c",
        "cmd-x",
        "cmd-v",
        "cmd-enter",
        "cmd-up",
        "cmd-down",
        "cmd-shift-up",
        "cmd-shift-down",
        "alt-backspace",
        "alt-delete",
    );
    #[cfg(not(target_os = "macos"))]
    let (
        word_left,
        word_right,
        sel_word_left,
        sel_word_right,
        sel_all,
        copy,
        cut,
        paste,
        commit_stay,
        doc_start,
        doc_end,
        sel_doc_start,
        sel_doc_end,
        delete_word_before,
        delete_word_after,
    ) = (
        "ctrl-left",
        "ctrl-right",
        "ctrl-shift-left",
        "ctrl-shift-right",
        "ctrl-a",
        "ctrl-c",
        "ctrl-x",
        "ctrl-v",
        "ctrl-enter",
        "ctrl-home",
        "ctrl-end",
        "ctrl-shift-home",
        "ctrl-shift-end",
        "ctrl-backspace",
        "ctrl-delete",
    );
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("shift-backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new(delete_word_before, DeleteWordBefore, ctx),
        KeyBinding::new(delete_word_after, DeleteWordAfter, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new(word_left, WordLeft, ctx),
        KeyBinding::new(word_right, WordRight, ctx),
        KeyBinding::new(sel_word_left, SelectWordLeft, ctx),
        KeyBinding::new(sel_word_right, SelectWordRight, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new(doc_start, DocumentStart, ctx),
        KeyBinding::new(doc_end, DocumentEnd, ctx),
        KeyBinding::new(sel_doc_start, SelectDocumentStart, ctx),
        KeyBinding::new(sel_doc_end, SelectDocumentEnd, ctx),
        KeyBinding::new(sel_all, SelectAll, ctx),
        KeyBinding::new(copy, Copy, ctx),
        KeyBinding::new(cut, Cut, ctx),
        KeyBinding::new("shift-delete", Cut, ctx),
        KeyBinding::new(paste, Paste, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-insert", Copy, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("shift-insert", Paste, ctx),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        KeyBinding::new("ctrl-shift-insert", Paste, ctx),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        KeyBinding::new("ctrl-e", EndByLetter, ctx),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        KeyBinding::new("ctrl-k", DeleteToEnd, ctx),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        KeyBinding::new("ctrl-u", DeleteAll, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("shift-enter", ShiftEnter, ctx),
        KeyBinding::new(commit_stay, CtrlEnter, ctx),
        KeyBinding::new("tab", Tab, ctx),
        KeyBinding::new("shift-tab", ShiftTab, ctx),
        KeyBinding::new("escape", Escape, ctx),
        KeyBinding::new("menu", OpenContextMenu, ctx),
        KeyBinding::new("shift-f10", OpenContextMenu, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-z", Undo, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-z", Redo, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-z", Undo, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-y", Redo, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-z", Redo, ctx),
    ]);
}

/// How an [`AssTextInput`] edits and lays out its text.
#[derive(Clone, Copy, Debug, Default)]
pub enum AssInputKind {
    /// The framed, wrapping, syntax-highlighted line text.
    #[default]
    Paragraph,
    /// One unframed row whose typed and pasted characters must pass `accepts`.
    Line {
        accepts: fn(char) -> bool,
        max_chars: usize,
    },
    /// One unframed row whose edits go to the owner as [`MaskedKey`]s instead of changing the text.
    Masked,
}

impl AssInputKind {
    fn single_row(self) -> bool {
        !matches!(self, Self::Paragraph)
    }
}

/// An edit a [`AssInputKind::Masked`] input leaves to its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaskedKey {
    Type(String),
    Backspace,
    Delete,
    Paste(String),
    Copy,
    Cut,
}

/// Events emitted by [`AssTextInput`] for [`crate::EditorPanel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssTextInputEvent {
    Masked(MaskedKey),
    Changed {
        text: String,
        caret_utf16: usize,
        typed: bool,
    },
    SelectionChanged {
        start_utf16: usize,
        end_utf16: usize,
    },
    Commit {
        advance: bool,
    },
    InsertLineBreak {
        soft: bool,
    },
    TabStop {
        reverse: bool,
    },
    Escape,
    NavigatePopup {
        delta: isize,
    },
    CompositionEnded,
    Undo,
    Redo,
    ContextMenuRequested {
        offset_utf8: usize,
        offset_utf16: usize,
        from_keyboard: bool,
    },
    DoubleClicked {
        offset_utf8: usize,
        offset_utf16: usize,
    },
    ZoomFontSize {
        steps: i32,
    },
}

struct ShapedParagraph {
    line: WrappedLine,
    byte_start: usize,
    byte_end: usize,
    row_offsets: SmallVec<[Pixels; 2]>,
    y_offset: Pixels,
    height: Pixels,
}

impl ShapedParagraph {
    fn rows(&self) -> SmallVec<[Range<usize>; 2]> {
        if let Some(rows) = self.line.bidi_rows() {
            return rows.iter().map(|row| row.range.clone()).collect();
        }
        let layout = &self.line.unwrapped_layout;
        let mut start = 0;
        let mut rows = SmallVec::new();
        for boundary in self.line.wrap_boundaries() {
            let end = layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index;
            rows.push(start..end);
            start = end;
        }
        rows.push(start..self.byte_end - self.byte_start);
        rows
    }

    fn row_offset(&self, y_in_paragraph: Pixels, line_height: Pixels) -> Pixels {
        if self.row_offsets.is_empty() || line_height <= px(0.0) {
            return px(0.0);
        }
        let row = (y_in_paragraph / line_height).floor().max(0.0) as usize;
        self.row_offsets[row.min(self.row_offsets.len() - 1)]
    }

    fn align(&self) -> TextAlign {
        if self.row_offsets.is_empty() {
            TextAlign::Left
        } else {
            TextAlign::Right
        }
    }
}

/// Where [`WrappedLine::position_for_index`] puts each byte offset, end included, in one pass.
fn positions_in_line(line: &WrappedLine, line_height: Pixels) -> Vec<Point<Pixels>> {
    let len = line.len();
    let mut positions = Vec::with_capacity(len + 1);
    if let Some(rows) = line.bidi_rows() {
        for (row_ix, row) in rows.iter().enumerate() {
            let y = line_height * row_ix as f32;
            positions.extend(
                (positions.len()..=row.range.end).map(|index| point(row.x_for_index(index), y)),
            );
        }
        positions.resize(len + 1, Point::default());
        return positions;
    }
    let layout = &line.unwrapped_layout;
    let mut xs = Vec::with_capacity(len + 1);
    for glyph in layout.runs.iter().flat_map(|run| &run.glyphs) {
        if glyph.index >= xs.len() {
            xs.resize(glyph.index + 1, glyph.position.x);
        }
    }
    xs.resize(len + 1, layout.width);
    let row_ends = line
        .wrap_boundaries()
        .iter()
        .map(|boundary| layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index)
        .chain([len]);
    let mut row_start = 0;
    for (row_ix, row_end) in row_ends.enumerate() {
        let y = line_height * row_ix as f32;
        positions
            .extend((positions.len()..=row_end).map(|index| point(xs[index] - xs[row_start], y)));
        row_start = row_end;
    }
    positions
}

fn right_aligned_row_offsets(line: &WrappedLine, align_width: Pixels) -> SmallVec<[Pixels; 2]> {
    line.bidi_rows()
        .unwrap_or_default()
        .iter()
        .map(|row| align_width - row.visual_runs.last().map_or(px(0.0), |run| run.x.end))
        .collect()
}

fn x_spans(
    runs: &[VisualRun],
    range: &Range<usize>,
    x_for_index: impl Fn(usize) -> Pixels,
) -> SmallVec<[Range<Pixels>; 2]> {
    let mut spans: SmallVec<[Range<Pixels>; 2]> = SmallVec::new();
    for run in runs {
        let start = range.start.max(run.range.start);
        let end = range.end.min(run.range.end);
        if start >= end {
            continue;
        }
        let run_end = if run.is_rtl { run.x.start } else { run.x.end };
        let from = x_for_index(start);
        let to = if end == run.range.end {
            run_end
        } else {
            x_for_index(end)
        };
        let span = from.min(to)..from.max(to);
        match spans.last_mut() {
            Some(last) if (span.start - last.end).abs() < px(0.01) => last.end = span.end,
            _ => spans.push(span),
        }
    }
    spans
}

fn without_line_breaks<'a>(text: &'a str, line_break: &str) -> Cow<'a, str> {
    let is_break = |c: char| matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}');
    if !text.contains(is_break) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if is_break(c) {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push_str(line_break);
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// The part of `text` on a row laid out in `paragraph`, up to where End puts the caret: before the
/// last character of a wrapped row. `text` may have changed since it was laid out.
fn row_in_text(
    text: &str,
    paragraph: Range<usize>,
    rows: &[Range<usize>],
    row: usize,
) -> Range<usize> {
    let row = row.min(rows.len().saturating_sub(1));
    let start = rows
        .get(row)
        .map_or(paragraph.start, |row| paragraph.start + row.start);
    let start = text.floor_char_boundary(start);
    let end = match rows.get(row + 1) {
        Some(next) => {
            previous_grapheme(text, text.floor_char_boundary(paragraph.start + next.start))
        }
        None => text.floor_char_boundary(paragraph.end),
    };
    start..end.max(start)
}

fn has_shortcut(key: &'static str, window: &Window, cx: &App) -> bool {
    Keystroke::parse(key).is_ok_and(|key| command_of_key(&key, window, cx).is_some())
}

/// Multi-line ASS-aware text input with syntax highlighting, spell underlines, IME and AccessKit support.
pub struct AssTextInput {
    focus_handle: FocusHandle,
    aria_label: SharedString,
    placeholder: SharedString,
    content: SharedString,
    syntax_runs: Vec<SyntaxRun>,
    spell_marks: Vec<SpellMark>,
    pub(crate) problem_marks: Vec<ProblemMark>,
    pub(crate) problem_hover: ProblemHover,
    pub(crate) provided_hover: ProvidedHover,
    grammar_marks: Vec<Range<usize>>,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_composition_end: Option<Instant>,
    popup_open: bool,
    read_only: bool,
    framed: bool,
    pub(crate) kind: AssInputKind,
    line_break: &'static str,
    least_rows: f32,
    font_size_points: Option<i32>,
    wheel_rest: f32,
    scroll_x: Pixels,
    selecting_mouse: bool,
    double_clicked: Option<Range<usize>>,
    column: Option<(usize, Pixels)>,
    history: FieldHistory,
    last_paragraphs: Vec<ShapedParagraph>,
    last_line_height: Pixels,
    last_bounds: Option<Bounds<Pixels>>,
    ime_anchor: Option<(Point<Pixels>, Point<Pixels>, Pixels)>,
}

impl EventEmitter<AssTextInputEvent> for AssTextInput {}

impl AssTextInput {
    pub fn new(
        aria_label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            aria_label: aria_label.into(),
            placeholder: placeholder.into(),
            content: SharedString::default(),
            syntax_runs: Vec::new(),
            spell_marks: Vec::new(),
            problem_marks: Vec::new(),
            problem_hover: ProblemHover::default(),
            provided_hover: ProvidedHover::default(),
            grammar_marks: Vec::new(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_composition_end: None,
            popup_open: false,
            read_only: false,
            framed: true,
            kind: AssInputKind::Paragraph,
            line_break: "\\N",
            least_rows: 2.0,
            font_size_points: None,
            wheel_rest: 0.0,
            scroll_x: px(0.0),
            selecting_mouse: false,
            double_clicked: None,
            column: None,
            history: FieldHistory::default(),
            last_paragraphs: Vec::new(),
            last_line_height: px(20.0),
            last_bounds: None,
            ime_anchor: None,
        }
    }

    pub fn with_kind(mut self, kind: AssInputKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets the ASS break that pasted, dropped or composed line endings become: `\n` when `soft`, else `\N`.
    pub fn set_line_break(&mut self, soft: bool) {
        self.line_break = if soft { "\\n" } else { "\\N" };
    }

    pub(crate) fn set_least_rows(&mut self, rows: f32) {
        self.least_rows = rows;
    }

    pub fn set_font_size_points(&mut self, points: Option<i32>, cx: &mut Context<Self>) {
        if self.font_size_points != points {
            self.font_size_points = points;
            cx.notify();
        }
    }

    pub fn font_size_points(&self) -> Option<i32> {
        self.font_size_points
    }

    pub fn last_line_height(&self) -> Pixels {
        self.last_line_height
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    pub fn focus_handle_ref(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// The selection as `(anchor, caret)` UTF-16 offsets.
    pub fn anchor_and_caret_utf16(&self) -> (usize, usize) {
        let sel = self.range_to_utf16(&self.selected_range);
        if self.selection_reversed {
            (sel.end, sel.start)
        } else {
            (sel.start, sel.end)
        }
    }

    pub fn utf16_at_window_point(&self, position: Point<Pixels>) -> usize {
        self.offset_to_utf16(self.index_for_mouse_position(position))
    }

    /// Replaces the text and selection the owner computed, without emitting [`AssTextInputEvent::Changed`].
    pub fn set_text_and_selection(
        &mut self,
        text: &str,
        anchor_utf16: usize,
        caret_utf16: usize,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        if self.content.as_ref() != text {
            self.content = SharedString::from(text.to_owned());
            self.marked_range = None;
            self.double_clicked = None;
            self.history.clear();
        }
        self.select_utf16(anchor_utf16, caret_utf16, window, cx);
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }

    pub fn aria_label(&self) -> &SharedString {
        &self.aria_label
    }

    pub fn set_aria_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        let label = label.into();
        if self.aria_label != label {
            self.aria_label = label;
            cx.notify();
        }
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only != read_only {
            self.read_only = read_only;
            cx.notify();
        }
    }

    pub fn set_framed(&mut self, framed: bool, cx: &mut Context<Self>) {
        if self.framed != framed {
            self.framed = framed;
            cx.notify();
        }
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn marked_text(&self) -> Option<&str> {
        let range = self.marked_range.as_ref()?;
        self.content.get(range.clone())
    }

    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub fn selected_text(&self) -> &str {
        self.content.get(self.selected_range.clone()).unwrap_or("")
    }

    pub fn set_popup_open(&mut self, open: bool) {
        self.popup_open = open;
    }

    pub fn expire_composition_guard(&mut self) {
        self.last_composition_end = None;
    }

    pub fn click_position_for_utf8(&self, offset: usize) -> Option<Point<Pixels>> {
        let bounds = self.last_bounds?;
        let pos = self.position_for_utf8(offset)?;
        Some(point(
            bounds.left() + pos.x,
            bounds.top() + pos.y + self.last_line_height * 0.5,
        ))
    }

    pub fn menu_capabilities(&self, cx: &App) -> TextMenuCapabilities {
        TextMenuCapabilities {
            read_only: self.read_only,
            has_selection: !self.selected_range.is_empty(),
            has_text: !self.content.is_empty(),
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            can_paste: clipboard_has_text(cx),
        }
    }

    pub fn run_menu_action(
        &mut self,
        action: TextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TextMenuAction::Undo => self.undo(&Undo, window, cx),
            TextMenuAction::Redo => self.redo(&Redo, window, cx),
            TextMenuAction::Cut => self.cut(&Cut, window, cx),
            TextMenuAction::Copy => self.copy(&Copy, window, cx),
            TextMenuAction::Paste => self.paste(&Paste, window, cx),
            TextMenuAction::Delete => self.delete(&Delete, window, cx),
            TextMenuAction::SelectAll => self.select_all(&SelectAll, window, cx),
        }
    }

    /// Shows `name` for the typed start of it, with the rest selected so that typing on replaces it.
    pub(crate) fn show_completion(&mut self, name: &str, window: &Window, cx: &mut Context<Self>) {
        let typed = self.content.len();
        self.double_clicked = None;
        self.content = SharedString::from(name.to_owned());
        self.selected_range = typed..name.len();
        self.selection_reversed = true;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn delete_to(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.selected_range.is_empty() {
            let cursor = self.cursor_utf8();
            if target == cursor {
                return;
            }
            self.selected_range = target.min(cursor)..target.max(cursor);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    pub fn select_all_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.emit_selection(window, cx);
    }

    pub fn handle_left_click_at_offset(
        &mut self,
        offset_utf8: usize,
        click_count: usize,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let offset = self.clamp_char_boundary(offset_utf8);
        if click_count >= 2 && click_count.is_multiple_of(2) {
            let word = word_at(&self.content, offset);
            self.select_with_mouse(word.clone(), false, window, cx);
            self.double_clicked = Some(word).filter(|word| !word.is_empty());
            self.selecting_mouse = true;
            cx.emit(AssTextInputEvent::DoubleClicked {
                offset_utf8: offset,
                offset_utf16: self.offset_to_utf16(offset),
            });
            return;
        }
        if click_count >= 3 {
            self.double_clicked = None;
            self.selecting_mouse = false;
            self.select_with_mouse(0..self.content.len(), false, window, cx);
            return;
        }
        self.selecting_mouse = true;
        self.move_to(offset, shift, window, cx);
    }

    pub(crate) fn forget_double_click(&mut self) {
        self.double_clicked = None;
    }

    fn select_with_mouse(
        &mut self,
        range: Range<usize>,
        reversed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = range;
        self.selection_reversed = reversed;
        self.offer_selection(cx);
        self.emit_selection(window, cx);
    }

    fn extend_by_words(
        &mut self,
        word: Range<usize>,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.index_for_mouse_position(position);
        if word.start <= offset && offset <= word.end {
            self.select_with_mouse(word, false, window, cx);
            return;
        }
        let over = word_at(&self.content, offset);
        let (Some(bounds), Some(start), Some(end)) = (
            self.last_bounds,
            self.position_for_utf8(over.start),
            self.position_for_utf8(over.end),
        ) else {
            return;
        };
        if over.is_empty() {
            return;
        }
        let x = position.x - bounds.left();
        let edge = if (x - start.x).abs() < (end.x - x).abs() {
            over.start
        } else {
            over.end
        };
        if edge < word.end {
            self.select_with_mouse(edge..word.end, true, window, cx);
        } else {
            self.select_with_mouse(word.start..edge, false, window, cx);
        }
    }

    fn offer_selection(&self, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if !self.selected_range.is_empty() {
            cx.write_to_primary(ClipboardItem::new_string(self.selected_text().to_owned()));
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let _ = cx;
    }

    pub fn handle_right_click_at_offset(
        &mut self,
        offset_utf8: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let offset = self.clamp_char_boundary(offset_utf8);
        let inside_selection = !self.selected_range.is_empty()
            && offset >= self.selected_range.start
            && offset <= self.selected_range.end;
        if !inside_selection {
            self.move_to(offset, false, window, cx);
        }
        cx.emit(AssTextInputEvent::ContextMenuRequested {
            offset_utf8: offset,
            offset_utf16: self.offset_to_utf16(offset),
            from_keyboard: false,
        });
    }

    pub(crate) fn in_composition_guard(&self) -> bool {
        self.marked_range.is_some()
            || self
                .last_composition_end
                .is_some_and(|t| t.elapsed() < Duration::from_millis(80))
    }

    pub fn selected_range_utf8(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    pub fn selected_range_utf16(&self) -> Range<usize> {
        self.range_to_utf16(&self.selected_range)
    }

    pub fn cursor_utf8(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub fn cursor_utf16(&self) -> usize {
        self.offset_to_utf16(self.cursor_utf8())
    }

    pub fn last_bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
    }

    pub fn caret_bounds(&self) -> Option<Bounds<Pixels>> {
        let bounds = self.last_bounds?;
        let pos = self.position_for_utf8(self.cursor_utf8())?;
        Some(Bounds::new(
            point(bounds.left() + pos.x, bounds.top() + pos.y),
            size(CARET_WIDTH, self.last_line_height),
        ))
    }

    /// Synchronizes displayed text and syntax runs from `LineEditorState` without emitting `Changed`.
    pub fn sync_from_state(
        &mut self,
        text: &str,
        syntax_runs: &[SyntaxRun],
        spell_marks: &[SpellMark],
        cx: &mut Context<Self>,
    ) {
        let text_changed = self.content.as_ref() != text;
        let runs_changed = self.syntax_runs.as_slice() != syntax_runs;
        let marks_changed = self.spell_marks.as_slice() != spell_marks;
        if !text_changed && !runs_changed && !marks_changed {
            return;
        }
        if text_changed {
            let caret = self.offset_to_utf16(self.cursor_utf8());
            let caret = caret_in_new_text(&self.content, text, caret);
            self.content = SharedString::from(text.to_owned());
            let caret = self.offset_from_utf16(caret);
            self.selected_range = caret..caret;
            self.selection_reversed = false;
            self.marked_range = None;
            self.double_clicked = None;
            self.grammar_marks.clear();
        }
        if runs_changed {
            self.syntax_runs.clear();
            self.syntax_runs.extend_from_slice(syntax_runs);
        }
        if marks_changed {
            self.spell_marks.clear();
            self.spell_marks.extend_from_slice(spell_marks);
        }
        cx.notify();
    }

    pub fn set_syntax_runs(&mut self, runs: &[SyntaxRun], cx: &mut Context<Self>) {
        if self.syntax_runs.as_slice() != runs {
            self.syntax_runs.clear();
            self.syntax_runs.extend_from_slice(runs);
            cx.notify();
        }
    }

    pub fn set_spell_marks(&mut self, marks: &[SpellMark], cx: &mut Context<Self>) {
        if self.spell_marks.as_slice() != marks {
            self.spell_marks.clear();
            self.spell_marks.extend_from_slice(marks);
            cx.notify();
        }
    }

    pub fn set_grammar_marks(&mut self, marks: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if self.grammar_marks != marks {
            self.grammar_marks = marks;
            cx.notify();
        }
    }

    pub fn select_utf16(
        &mut self,
        start_utf16: usize,
        end_utf16: usize,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        let (lo, hi, reversed) = if start_utf16 <= end_utf16 {
            (start_utf16, end_utf16, false)
        } else {
            (end_utf16, start_utf16, true)
        };
        self.double_clicked = None;
        self.selected_range = self.offset_from_utf16(lo)..self.offset_from_utf16(hi);
        self.selection_reversed = reversed;
        if let Some(window) = window {
            window.notify_text_selection_changed(&self.focus_handle);
        }
        cx.notify();
    }

    pub fn select_utf8(
        &mut self,
        range: Range<usize>,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        let start = self.clamp_char_boundary(range.start.min(self.content.len()));
        let end = self.clamp_char_boundary(range.end.min(self.content.len()));
        self.double_clicked = None;
        self.selected_range = start.min(end)..start.max(end);
        self.selection_reversed = false;
        if let Some(window) = window {
            window.notify_text_selection_changed(&self.focus_handle);
        }
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    pub fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn clamp_char_boundary(&self, offset: usize) -> usize {
        let mut idx = offset.min(self.content.len());
        while idx > 0 && !self.content.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    fn move_to(
        &mut self,
        offset: usize,
        keep_selection: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.clamp_char_boundary(offset);
        self.double_clicked = None;
        if keep_selection {
            let anchor = if self.selection_reversed {
                self.selected_range.end
            } else {
                self.selected_range.start
            };
            if target < anchor {
                self.selected_range = target..anchor;
                self.selection_reversed = true;
            } else {
                self.selected_range = anchor..target;
                self.selection_reversed = false;
            }
        } else {
            self.selected_range = target..target;
            self.selection_reversed = false;
        }
        if !self.selecting_mouse && !self.kind.single_row() {
            self.offer_selection(cx);
        }
        self.emit_selection(window, cx);
    }

    fn emit_selection(&self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_selection_changed(&self.focus_handle);
        let sel = self.range_to_utf16(&self.selected_range);
        cx.emit(AssTextInputEvent::SelectionChanged {
            start_utf16: sel.start,
            end_utf16: sel.end,
        });
        cx.notify();
    }

    fn position_for_utf8(&self, offset: usize) -> Option<Point<Pixels>> {
        if self.last_paragraphs.is_empty() {
            return Some(point(px(0.0), px(0.0)));
        }
        let clamped = offset.min(self.content.len());
        for para in &self.last_paragraphs {
            if clamped >= para.byte_start && clamped <= para.byte_end {
                let local = clamped - para.byte_start;
                let pos = para
                    .line
                    .position_for_index(local, self.last_line_height)
                    .unwrap_or_else(|| point(px(0.0), px(0.0)));
                let x = para.row_offset(pos.y, self.last_line_height) + pos.x;
                return Some(point(x, para.y_offset + pos.y));
            }
        }
        let last = self.last_paragraphs.last()?;
        let pos = last
            .line
            .position_for_index(last.byte_end - last.byte_start, self.last_line_height)
            .unwrap_or_else(|| point(px(0.0), px(0.0)));
        let x = last.row_offset(pos.y, self.last_line_height) + pos.x;
        Some(point(x, last.y_offset + pos.y))
    }

    /// Answers like [`Self::position_for_utf8`], for asking about every character.
    fn positions_for_utf8(&self) -> impl Fn(usize) -> Option<Point<Pixels>> {
        let line_height = self.last_line_height;
        let in_paragraphs: Vec<_> = self
            .last_paragraphs
            .iter()
            .map(|para| positions_in_line(&para.line, line_height))
            .collect();
        move |offset| {
            let Some(last) = self.last_paragraphs.len().checked_sub(1) else {
                return Some(Point::default());
            };
            let offset = offset.min(self.content.len());
            let after = self
                .last_paragraphs
                .partition_point(|para| para.byte_end < offset);
            let (index, offset) = match self.last_paragraphs.get(after) {
                Some(para) if para.byte_start <= offset => (after, offset),
                _ => (last, self.last_paragraphs[last].byte_end),
            };
            let para = &self.last_paragraphs[index];
            let pos = in_paragraphs[index]
                .get(offset - para.byte_start)
                .copied()
                .unwrap_or_default();
            let x = para.row_offset(pos.y, line_height) + pos.x;
            Some(point(x, para.y_offset + pos.y))
        }
    }

    fn index_for_local_point(&self, local: Point<Pixels>) -> usize {
        if self.content.is_empty() || self.last_paragraphs.is_empty() {
            return 0;
        }
        if local.y < px(0.0) {
            return 0;
        }
        for para in &self.last_paragraphs {
            if local.y < para.y_offset + para.height {
                let y = (local.y - para.y_offset).max(px(0.0));
                let x = local.x - para.row_offset(y, self.last_line_height);
                let rel = point(x.max(px(0.0)), y);
                let idx = match para
                    .line
                    .closest_index_for_position(rel, self.last_line_height)
                {
                    Ok(i) | Err(i) => i,
                };
                let row = (y / self.last_line_height).floor().max(0.0) as usize;
                let offset = (para.byte_start + idx).min(self.row_span(para, row).end);
                return self.content.floor_char_boundary(offset);
            }
        }
        self.content.len()
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        self.index_for_local_point(point(position.x - bounds.left(), position.y - bounds.top()))
    }

    /// The character under `position`, when it is on a row of the text.
    pub(crate) fn text_index_under(&self, position: Point<Pixels>) -> Option<usize> {
        let bounds = self.last_bounds?;
        let index = self.index_for_mouse_position(position);
        let row = bounds.top() + self.position_for_utf8(index)?.y;
        let middle = row + self.last_line_height * 0.5;
        ((position.y - middle).abs() <= self.last_line_height).then_some(index)
    }

    fn move_vertical(
        &mut self,
        delta_lines: i32,
        keep_selection: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cur) = self.position_for_utf8(self.cursor_utf8()) else {
            return;
        };
        let (_, x) = self
            .column
            .filter(|(offset, _)| *offset == self.cursor_utf8())
            .unwrap_or((0, cur.x));
        let y = cur.y + self.last_line_height * (delta_lines as f32 + 0.5);
        let bottom = self
            .last_paragraphs
            .last()
            .map_or(px(0.0), |para| para.y_offset + para.height);
        if self.kind.single_row() || y < px(0.0) || y >= bottom && !keep_selection {
            return;
        }
        let next = if y < bottom {
            self.index_for_local_point(point(x, y))
        } else {
            self.content.len()
        };
        self.move_to(next, keep_selection, window, cx);
        self.column = Some((next, x));
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        hikari_shell::note_manual_user_input(hikari_shell::ManualInputSurface::Editor, cx);
        if event.click_count < 2
            && event.modifiers.shift
            && let Some(word) = self.double_clicked.clone()
        {
            self.selecting_mouse = true;
            self.extend_by_words(word, event.position, window, cx);
            return;
        }
        let offset = self.index_for_mouse_position(event.position);
        self.handle_left_click_at_offset(
            offset,
            event.click_count,
            event.modifiers.shift,
            window,
            cx,
        );
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn on_middle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let offset = self.index_for_mouse_position(event.position);
        self.move_to(offset, false, window, cx);
        if let Some(text) = cx.read_from_primary().and_then(|item| item.text()) {
            self.paste_text(text, window, cx);
        }
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.index_for_mouse_position(event.position);
        self.handle_right_click_at_offset(offset, window, cx);
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover_problem(event.position, cx);
        self.pointer_moved_over_text(event.position, cx);
        if !self.selecting_mouse || !event.dragging() {
            return;
        }
        if let Some(word) = self.double_clicked.clone() {
            self.extend_by_words(word, event.position, window, cx);
            return;
        }
        let offset = self.index_for_mouse_position(event.position);
        self.move_to(offset, true, window, cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.selecting_mouse) {
            self.offer_selection(cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let m = event.modifiers;
        if !((m.secondary(cx) || m.control) && !m.alt && !m.shift) {
            return;
        }
        cx.stop_propagation();
        self.wheel_rest += match event.delta {
            ScrollDelta::Lines(lines) => lines.y / LINES_PER_NOTCH * 120.0,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) * 3.0,
        };
        let notches = (self.wheel_rest / 120.0).trunc();
        self.wheel_rest -= notches * 120.0;
        let steps = notches as i32;
        if steps != 0 {
            cx.emit(AssTextInputEvent::ZoomFontSize { steps });
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if matches!(self.kind, AssInputKind::Masked) {
            cx.emit(AssTextInputEvent::Masked(MaskedKey::Backspace));
            return;
        }
        let start = backspace_start(&self.content, self.cursor_utf8());
        self.delete_to(start, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if matches!(self.kind, AssInputKind::Masked) {
            cx.emit(AssTextInputEvent::Masked(MaskedKey::Delete));
            return;
        }
        let end = next_grapheme(&self.content, self.cursor_utf8());
        self.delete_to(end, window, cx);
    }

    fn delete_word_before(
        &mut self,
        _: &DeleteWordBefore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.kind, AssInputKind::Masked) {
            let start = previous_word(&self.content, self.cursor_utf8());
            self.delete_to(start, window, cx);
        }
    }

    fn delete_word_after(
        &mut self,
        _: &DeleteWordAfter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.kind, AssInputKind::Masked) {
            let end = next_word(&self.content, self.cursor_utf8());
            self.delete_to(end, window, cx);
        }
    }

    fn delete_to_end(&mut self, _: &DeleteToEnd, window: &mut Window, cx: &mut Context<Self>) {
        if hikari_shell::QuickActionsHandle::when_on(cx).is_some()
            || has_shortcut("ctrl-k", window, cx)
        {
            cx.propagate();
        } else if !matches!(self.kind, AssInputKind::Masked) && !self.read_only {
            self.selected_range = self.selected_range.start..self.content.len();
            if !self.selected_range.is_empty() {
                self.replace_text_in_range(None, "", window, cx);
            }
        }
    }

    fn delete_all(&mut self, _: &DeleteAll, window: &mut Window, cx: &mut Context<Self>) {
        if has_shortcut("ctrl-u", window, cx) || !self.kind.single_row() {
            cx.propagate();
        } else if !matches!(self.kind, AssInputKind::Masked) && !self.content.is_empty() {
            self.selected_range = 0..self.content.len();
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn reads_right_to_left_at(&self, offset: usize) -> bool {
        let start = self.content[..offset].rfind('\n').map_or(0, |i| i + 1);
        let end = self.content[offset..]
            .find('\n')
            .map_or(self.content.len(), |i| offset + i);
        !self.kind.single_row() && text_direction(&self.content[start..end]).is_rtl()
    }

    fn step_visually(
        &mut self,
        rightward: bool,
        by_word: bool,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = self.cursor_utf8();
        let forward = rightward != self.reads_right_to_left_at(cursor);
        let collapse = !select && !by_word && !self.selected_range.is_empty();
        let target = match (collapse, forward, by_word) {
            (true, true, _) => self.selected_range.end,
            (true, false, _) => self.selected_range.start,
            (false, true, false) => next_grapheme(&self.content, cursor),
            (false, false, false) => previous_grapheme(&self.content, cursor),
            (false, true, true) => next_word(&self.content, cursor),
            (false, false, true) => previous_word(&self.content, cursor),
        };
        self.move_to(target, select, window, cx);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.step_visually(false, false, false, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.step_visually(true, false, false, window, cx);
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup_open || matches!(self.kind, AssInputKind::Line { .. }) {
            cx.emit(AssTextInputEvent::NavigatePopup { delta: -1 });
            return;
        }
        self.move_vertical(-1, false, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup_open || matches!(self.kind, AssInputKind::Line { .. }) {
            cx.emit(AssTextInputEvent::NavigatePopup { delta: 1 });
            return;
        }
        self.move_vertical(1, false, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.step_visually(false, false, true, window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.step_visually(true, false, true, window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, true, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, true, window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.step_visually(false, true, false, window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.step_visually(true, true, false, window, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_visually(false, true, true, window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_visually(true, true, true, window, cx);
    }

    fn row_at(&self, offset: usize) -> Range<usize> {
        let Some(para) = self
            .last_paragraphs
            .iter()
            .find(|para| para.byte_start <= offset && offset <= para.byte_end)
        else {
            return 0..self.content.len();
        };
        let local = offset - para.byte_start;
        let row = para.rows().iter().rposition(|row| row.start <= local);
        self.row_span(para, row.unwrap_or(0))
    }

    fn row_span(&self, para: &ShapedParagraph, row: usize) -> Range<usize> {
        row_in_text(
            &self.content,
            para.byte_start..para.byte_end,
            &para.rows(),
            row,
        )
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.row_at(self.cursor_utf8()).start;
        self.move_to(start, false, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.row_at(self.cursor_utf8()).end;
        self.move_to(end, false, window, cx);
    }

    fn end_by_letter(&mut self, _: &EndByLetter, window: &mut Window, cx: &mut Context<Self>) {
        if has_shortcut("ctrl-e", window, cx) {
            cx.propagate();
        } else {
            self.end(&End, window, cx);
        }
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.row_at(self.cursor_utf8()).start;
        self.move_to(start, true, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.row_at(self.cursor_utf8()).end;
        self.move_to(end, true, window, cx);
    }

    fn move_in_paragraph(
        &mut self,
        offset: usize,
        keep_selection: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.kind.single_row() {
            self.move_to(offset, keep_selection, window, cx);
        }
    }

    fn document_start(&mut self, _: &DocumentStart, window: &mut Window, cx: &mut Context<Self>) {
        self.move_in_paragraph(0, false, window, cx);
    }

    fn document_end(&mut self, _: &DocumentEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.move_in_paragraph(self.content.len(), false, window, cx);
    }

    fn select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_in_paragraph(0, true, window, cx);
    }

    fn select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_in_paragraph(self.content.len(), true, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(window, cx);
        if !self.kind.single_row() {
            self.offer_selection(cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.kind, AssInputKind::Masked) {
            cx.emit(AssTextInputEvent::Masked(MaskedKey::Copy));
            return;
        }
        if !self.selected_range.is_empty()
            && let Some(slice) = self.content.get(self.selected_range.clone())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(slice.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.kind, AssInputKind::Masked) {
            let key = if self.read_only {
                MaskedKey::Copy
            } else {
                MaskedKey::Cut
            };
            cx.emit(AssTextInputEvent::Masked(key));
            return;
        }
        if self.read_only || self.selected_range.is_empty() {
            return;
        }
        if let Some(slice) = self.content.get(self.selected_range.clone()) {
            cx.write_to_clipboard(ClipboardItem::new_string(slice.to_owned()));
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(text, window, cx);
        }
    }

    fn paste_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if matches!(self.kind, AssInputKind::Masked) {
            cx.emit(AssTextInputEvent::Masked(MaskedKey::Paste(text)));
            return;
        }
        self.replace_text_in_range(None, &text, window, cx);
    }

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.in_composition_guard() {
            cx.emit(AssTextInputEvent::CompositionEnded);
            return;
        }
        cx.emit(AssTextInputEvent::Commit { advance: true });
    }

    fn shift_enter(&mut self, _: &ShiftEnter, _: &mut Window, cx: &mut Context<Self>) {
        if self.kind.single_row() {
            return;
        }
        cx.emit(AssTextInputEvent::InsertLineBreak { soft: false });
    }

    fn ctrl_enter(&mut self, _: &CtrlEnter, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AssTextInputEvent::Commit { advance: false });
    }

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AssTextInputEvent::TabStop { reverse: false });
    }

    fn shift_tab(&mut self, _: &ShiftTab, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AssTextInputEvent::TabStop { reverse: true });
    }

    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.in_composition_guard() {
            cx.emit(AssTextInputEvent::CompositionEnded);
            return;
        }
        cx.emit(AssTextInputEvent::Escape);
    }

    fn open_context_menu(&mut self, _: &OpenContextMenu, _: &mut Window, cx: &mut Context<Self>) {
        let offset = self.cursor_utf8();
        cx.emit(AssTextInputEvent::ContextMenuRequested {
            offset_utf8: offset,
            offset_utf16: self.offset_to_utf16(offset),
            from_keyboard: true,
        });
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind.single_row() {
            let now = (self.content.clone(), self.cursor_utf8());
            let before = self.history.undo(now);
            self.show_step(before, window, cx);
        } else {
            cx.emit(AssTextInputEvent::Undo);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind.single_row() {
            let now = (self.content.clone(), self.cursor_utf8());
            let after = self.history.redo(now);
            self.show_step(after, window, cx);
        } else {
            cx.emit(AssTextInputEvent::Redo);
        }
    }

    fn show_step(
        &mut self,
        step: Option<(SharedString, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((text, caret)) = step else {
            return;
        };
        self.content = text;
        self.double_clicked = None;
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(AssTextInputEvent::Changed {
            text: self.content.to_string(),
            caret_utf16: self.offset_to_utf16(caret),
            typed: false,
        });
        cx.notify();
    }
}

impl Focusable for AssTextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AssTextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        self.emit_selection(window, cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(marked) = self.marked_range.take() {
            self.last_composition_end = Some(Instant::now());
            self.history.end_composition(&self.content[marked]);
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        hikari_shell::note_manual_user_input(hikari_shell::ManualInputSurface::Editor, cx);
        note_used_text_field(window, cx);
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let had_marked = self.marked_range.is_some();
        let filtered;
        let unbroken = without_line_breaks(new_text, self.line_break);
        let new_text = match self.kind {
            AssInputKind::Paragraph => unbroken.as_ref(),
            AssInputKind::Masked => {
                self.marked_range = None;
                if !new_text.is_empty() {
                    cx.emit(AssTextInputEvent::Masked(MaskedKey::Type(
                        new_text.to_owned(),
                    )));
                }
                return;
            }
            AssInputKind::Line { accepts, max_chars } => {
                let room = max_chars.saturating_sub(
                    self.content.chars().count() - self.content[range.clone()].chars().count(),
                );
                filtered = new_text
                    .chars()
                    .filter(|c| !c.is_control() && accepts(*c))
                    .take(room)
                    .collect::<String>();
                if filtered.is_empty() && !new_text.is_empty() {
                    if had_marked {
                        self.last_composition_end = Some(Instant::now());
                        let before = self.history.cancel_composition();
                        self.show_step(before, window, cx);
                    }
                    return;
                }
                filtered.as_str()
            }
        };
        self.double_clicked = None;

        if self.kind.single_row() {
            let before = (self.content.clone(), self.selected_range.end);
            self.history.record(before, &range, new_text);
        }
        let mut next = String::with_capacity(self.content.len() + new_text.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(new_text);
        next.push_str(&self.content[range.end..]);
        let caret = range.start + new_text.len();
        self.content = SharedString::from(next.clone());
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
        if had_marked {
            self.last_composition_end = Some(Instant::now());
        }
        let caret_utf16 = self.offset_to_utf16(caret);
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(AssTextInputEvent::Changed {
            text: next,
            caret_utf16,
            typed: !new_text.is_empty(),
        });
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only || matches!(self.kind, AssInputKind::Masked) {
            return;
        }
        hikari_shell::note_manual_user_input(hikari_shell::ManualInputSurface::Editor, cx);
        note_used_text_field(window, cx);
        let unbroken = without_line_breaks(new_text, self.line_break);
        let new_text = unbroken.as_ref();
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        self.double_clicked = None;
        if self.kind.single_row() && !new_text.is_empty() {
            let before = (self.content.clone(), self.selected_range.end);
            self.history.compose(before, range.clone());
        }
        let mut next = String::with_capacity(self.content.len() + new_text.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(new_text);
        next.push_str(&self.content[range.end..]);
        let had_marked = self.marked_range.is_some();
        self.content = SharedString::from(next);
        self.marked_range = if new_text.is_empty() {
            self.history.end_composition("");
            if had_marked {
                self.last_composition_end = Some(Instant::now());
            }
            None
        } else {
            Some(range.start..range.start + new_text.len())
        };
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_len_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_len_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_len_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let start = self.position_for_utf8(range.start)?;
        let end = self.position_for_utf8(range.end).unwrap_or(start);
        let left = start.x.min(end.x);
        let right = start.x.max(end.x);
        let top = start.y.min(end.y);
        let bottom = start.y.max(end.y) + self.last_line_height;
        Some(Bounds::from_corners(
            point(bounds.left() + left, bounds.top() + top),
            point(bounds.left() + right, bounds.top() + bottom),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.last_bounds?.localize(&point)?;
        let utf8 = self.index_for_local_point(local);
        Some(self.offset_to_utf16(utf8))
    }
}

fn syntax_colour(theme: &ResolvedTheme, role: SyntaxRole) -> Hsla {
    let colour = theme.content.syntax[role as usize].unwrap_or(theme.roles.text());
    colour.to_hsla()
}

/// Builds contiguous GPUI [`TextRun`]s covering `text` by merging syntax roles, spell underlines, and IME preedit.
pub fn build_text_runs(
    text: &str,
    base_font: &gpui::Font,
    theme: &ResolvedTheme,
    syntax_runs: &[SyntaxRun],
    spell_marks: &[SpellMark],
    grammar_marks: &[Range<usize>],
    marked_range: Option<&Range<usize>>,
) -> Vec<TextRun> {
    if text.is_empty() {
        return Vec::new();
    }
    let len = text.len();
    let mut cuts: SmallVec<[usize; 32]> = SmallVec::new();
    cuts.push(0);
    cuts.push(len);

    for run in syntax_runs {
        let s = run.start.min(len);
        let e = run.end.min(len);
        if s < e && text.is_char_boundary(s) && text.is_char_boundary(e) {
            cuts.push(s);
            cuts.push(e);
        }
    }
    let spelled = spell_marks.iter().map(|mark| &mark.range);
    for range in spelled.chain(grammar_marks) {
        let s = range.start.min(len);
        let e = range.end.min(len);
        if s < e && text.is_char_boundary(s) && text.is_char_boundary(e) {
            cuts.push(s);
            cuts.push(e);
        }
    }
    if let Some(marked) = marked_range {
        let s = marked.start.min(len);
        let e = marked.end.min(len);
        if s < e && text.is_char_boundary(s) && text.is_char_boundary(e) {
            cuts.push(s);
            cuts.push(e);
        }
    }

    cuts.sort_unstable();
    cuts.dedup();

    let accent = theme.roles.accent();
    let preedit_bg = theme.tint_fill(accent, 0.18).to_hsla();
    let preedit_underline = UnderlineStyle {
        color: Some(accent.to_hsla()),
        thickness: px(2.0),
        wavy: false,
    };
    let spell_underline = UnderlineStyle {
        color: Some(theme.content.spellcheck.to_hsla()),
        thickness: px(1.5),
        wavy: true,
    };
    let grammar_underline = UnderlineStyle {
        color: Some(theme.content.grammar.to_hsla()),
        thickness: px(1.5),
        wavy: true,
    };

    let mut out = Vec::with_capacity(cuts.len().saturating_sub(1));
    for window in cuts.windows(2) {
        let start = window[0];
        let end = window[1];
        if start >= end {
            continue;
        }
        let role = syntax_runs
            .iter()
            .find(|r| start >= r.start && start < r.end)
            .map_or(SyntaxRole::Text, |r| r.role);
        let in_preedit = marked_range.is_some_and(|m| start >= m.start && end <= m.end);
        let spell_kind = spell_marks
            .iter()
            .find(|m| start >= m.range.start && end <= m.range.end)
            .map(|m| m.kind);

        let (background_color, underline) = if in_preedit {
            (Some(preedit_bg), Some(preedit_underline))
        } else {
            let grammar = grammar_marks
                .iter()
                .any(|range| start >= range.start && end <= range.end);
            let ul = match spell_kind {
                _ if grammar => Some(grammar_underline),
                Some(SpellMarkKind::Misspelled) => Some(spell_underline),
                Some(SpellMarkKind::BracketError) => Some(grammar_underline),
                None => None,
            };
            (None, ul)
        };

        out.push(TextRun {
            len: end - start,
            font: base_font.clone(),
            color: syntax_colour(theme, role),
            background_color,
            underline,
            strikethrough: None,
        });
    }
    out
}

fn with_selected_text(
    runs: Vec<TextRun>,
    selected: &Range<usize>,
    selected_text: Hsla,
) -> Vec<TextRun> {
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut start = 0;
    for run in runs {
        let end = start + run.len;
        let from = selected.start.clamp(start, end);
        let to = selected.end.clamp(from, end);
        for (len, color) in [
            (from - start, run.color),
            (to - from, selected_text),
            (end - to, run.color),
        ] {
            if len > 0 {
                out.push(TextRun {
                    len,
                    color,
                    ..run.clone()
                });
            }
        }
        start = end;
    }
    out
}

struct AssTextElement {
    input: Entity<AssTextInput>,
}

struct AssTextPrepaint {
    text_bounds: Bounds<Pixels>,
    paragraphs: Vec<ShapedParagraph>,
    line_height: Pixels,
    cursor_quad: Option<PaintQuad>,
    caret_local: Point<Pixels>,
    selection_quads: Vec<PaintQuad>,
    marked_rows: Vec<MarkedRow>,
}

impl Element for AssTextElement {
    type RequestLayoutState = ();
    type PrepaintState = AssTextPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let line_height = window.line_height();
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let input = self.input.read(cx);
        if input.kind.single_row() {
            style.size.height = line_height.into();
        } else {
            let base_min = UiFont::current(cx).line_height * input.least_rows;
            style.min_size.height = base_min.min(line_height * input.least_rows).into();
            style.size.height = relative(1.0).into();
        }
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = active_theme(cx);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let single_row = self.input.read(cx).kind.single_row();
        let wrap_width = (!single_row).then(|| bounds.size.width.max(px(16.0)));

        let (content, placeholder, selected_range, cursor_utf8, runs, problem_marks) = {
            let input = self.input.read(cx);
            let content = input.content.clone();
            let placeholder = input.placeholder.clone();
            let cursor = input.cursor_utf8();
            let selected = if single_row && !input.focus_handle.is_focused(window) {
                cursor..cursor
            } else {
                input.selected_range.clone()
            };
            let runs = if content.is_empty() {
                vec![TextRun {
                    len: placeholder.len(),
                    font: style.font(),
                    color: theme.roles.muted().to_hsla(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }]
            } else {
                let mut runs = build_text_runs(
                    &content,
                    &style.font(),
                    &theme,
                    &input.syntax_runs,
                    &input.spell_marks,
                    &input.grammar_marks,
                    input.marked_range.as_ref(),
                );
                if single_row {
                    for run in &mut runs {
                        run.color = style.color;
                    }
                } else {
                    let scale = (f32::from(font_size) / 13.0).clamp(0.75, 2.5);
                    if (scale - 1.0).abs() > 0.01 {
                        for run in &mut runs {
                            if let Some(ul) = &mut run.underline {
                                ul.thickness = px((f32::from(ul.thickness) * scale).max(1.0));
                            }
                        }
                    }
                }
                with_selected_text(runs, &selected, theme.roles.on_accent().to_hsla())
            };
            let marks = input.problem_marks.clone();
            (content, placeholder, selected, cursor, runs, marks)
        };

        let is_placeholder = content.is_empty();
        let display = if is_placeholder { placeholder } else { content };

        let shaped_lines = window
            .text_system()
            .shape_text(display.clone(), font_size, &runs, wrap_width, None)
            .unwrap_or_default();

        let mut paragraphs = Vec::with_capacity(shaped_lines.len());
        let mut y_offset = px(0.0);
        let mut byte_start = 0usize;
        for line in shaped_lines {
            let para_len = line.len();
            let height = line.size(line_height).height.max(line_height);
            let byte_end = (byte_start + para_len).min(display.len());
            let row_offsets = if !single_row
                && display
                    .get(byte_start..byte_end)
                    .is_some_and(|text| text_direction(text).is_rtl())
            {
                right_aligned_row_offsets(&line, bounds.size.width)
            } else {
                SmallVec::new()
            };
            paragraphs.push(ShapedParagraph {
                line,
                byte_start,
                byte_end,
                row_offsets,
                y_offset,
                height,
            });
            y_offset += height;
            byte_start = (byte_end + 1).min(display.len());
        }

        let pos_for = |offset: usize| -> Point<Pixels> {
            if is_placeholder || paragraphs.is_empty() {
                return point(px(0.0), px(0.0));
            }
            let clamped = offset.min(display.len());
            for para in &paragraphs {
                if clamped >= para.byte_start && clamped <= para.byte_end {
                    let p = para
                        .line
                        .position_for_index(clamped - para.byte_start, line_height)
                        .unwrap_or_else(|| point(px(0.0), px(0.0)));
                    return point(para.row_offset(p.y, line_height) + p.x, para.y_offset + p.y);
                }
            }
            if let Some(last) = paragraphs.last() {
                let p = last
                    .line
                    .position_for_index(last.byte_end - last.byte_start, line_height)
                    .unwrap_or_else(|| point(px(0.0), px(0.0)));
                return point(last.row_offset(p.y, line_height) + p.x, last.y_offset + p.y);
            }
            point(px(0.0), px(0.0))
        };

        let caret_local = pos_for(cursor_utf8);
        let bounds = if single_row {
            let row_width = paragraphs.first().map_or(px(0.0), |p| p.line.width());
            let room = (bounds.size.width - CARET_WIDTH).max(px(0.0));
            let previous = self.input.read(cx).scroll_x;
            let scroll = if row_width <= room || is_placeholder {
                px(0.0)
            } else if caret_local.x - previous > room {
                caret_local.x - room
            } else if caret_local.x < previous {
                caret_local.x
            } else {
                previous.min(row_width - room)
            };
            self.input.update(cx, |input, _| input.scroll_x = scroll);
            Bounds::new(point(bounds.left() - scroll, bounds.top()), bounds.size)
        } else {
            bounds
        };
        let mut selection_quads = Vec::new();
        let cursor_quad = Some(fill(
            Bounds::new(
                point(bounds.left() + caret_local.x, bounds.top() + caret_local.y),
                size(CARET_WIDTH, line_height),
            ),
            colour_to_rgba(theme.roles.text()),
        ));
        let rows_of = |range: &Range<usize>, to_edge: bool| -> Vec<(Point<Pixels>, Pixels)> {
            let mut out = Vec::new();
            for para in &paragraphs {
                for (index, row) in para.rows().into_iter().enumerate() {
                    let row = para.byte_start + row.start..para.byte_start + row.end;
                    if range.start >= row.end || range.end <= row.start {
                        continue;
                    }
                    let last_row = row.end == para.byte_end;
                    let top = para.y_offset + line_height * index as f32;
                    if let Some(bidi_row) = para.line.bidi_rows().and_then(|rows| rows.get(index)) {
                        let text_end = if last_row {
                            row.end
                        } else {
                            row.start + display[row.clone()].trim_end().len()
                        };
                        let in_paragraph = range.start.max(row.start) - para.byte_start
                            ..range.end.min(text_end) - para.byte_start;
                        let left = para.row_offsets.get(index).copied().unwrap_or_default();
                        let spans = x_spans(&bidi_row.visual_runs, &in_paragraph, |index| {
                            bidi_row.x_for_index(index)
                        });
                        out.extend(spans.into_iter().map(|span| {
                            let at = bounds.origin + point(left + span.start, top);
                            (at, span.end - span.start)
                        }));
                        continue;
                    }
                    let left = if range.start > row.start {
                        pos_for(range.start).x
                    } else {
                        px(0.0)
                    };
                    let right = if range.end < row.end || last_row {
                        pos_for(range.end.min(row.end)).x
                    } else if to_edge {
                        bounds.size.width
                    } else {
                        match display[row.clone()].trim_end().len() {
                            0 => pos_for(row.end).x,
                            text => pos_for(row.start + text).x,
                        }
                    };
                    out.push((
                        bounds.origin + point(left.min(right), top),
                        (right - left).abs(),
                    ));
                }
            }
            out
        };
        let mut marked_rows = Vec::new();
        if !is_placeholder {
            if !selected_range.is_empty() {
                let colour = theme.roles.accent().to_hsla();
                selection_quads.extend(
                    rows_of(&selected_range, false)
                        .into_iter()
                        .map(|(at, width)| fill(Bounds::new(at, size(width, line_height)), colour)),
                );
            }
            for mark in &problem_marks {
                if display.get(mark.range.clone()).is_none_or(str::is_empty) {
                    continue;
                }
                marked_rows.extend(rows_of(&mark.range, true).into_iter().map(
                    |(origin, width)| MarkedRow {
                        origin,
                        width,
                        severity: mark.severity,
                    },
                ));
            }
        }

        AssTextPrepaint {
            text_bounds: bounds,
            paragraphs,
            line_height,
            cursor_quad,
            caret_local,
            selection_quads,
            marked_rows,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let text_bounds = prepaint.text_bounds;
        let focused = focus_handle.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepaint.selection_quads.drain(..) {
                window.paint_quad(quad);
            }

            for para in &prepaint.paragraphs {
                let origin = point(text_bounds.left(), text_bounds.top() + para.y_offset);
                let _ = para.line.paint_background(
                    origin,
                    prepaint.line_height,
                    para.align(),
                    Some(text_bounds),
                    window,
                    cx,
                );
                let _ = para.line.paint(
                    origin,
                    prepaint.line_height,
                    para.align(),
                    Some(text_bounds),
                    window,
                    cx,
                );
            }

            let roles = active_theme(cx).roles;
            for row in &prepaint.marked_rows {
                row.paint(prepaint.line_height, &roles, window);
            }

            if focused && let Some(cursor) = prepaint.cursor_quad.take() {
                window.paint_quad(cursor);
            }
        });

        let paragraphs = std::mem::take(&mut prepaint.paragraphs);
        let line_height = prepaint.line_height;
        let caret_local = prepaint.caret_local;
        let should_update_ime = self.input.update(cx, |input, _cx| {
            input.last_paragraphs = paragraphs;
            input.last_line_height = line_height;
            input.last_bounds = Some(text_bounds);
            if focused {
                let anchor = (bounds.origin, caret_local, line_height);
                input.ime_anchor.replace(anchor) != Some(anchor)
            } else {
                input.ime_anchor = None;
                false
            }
        });
        if should_update_ime {
            window.invalidate_character_coordinates();
        }
    }
}

impl Render for AssTextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let colours = hikari_shell::controls::ControlColours::from_theme(&theme);
        let focused = self.focus_handle.is_focused(window);
        let border = if focused {
            roles.accent()
        } else {
            colours.field_border()
        };

        let positions = OnceCell::new();
        let a11y_runs = TextRunsA11y::capture_if_active(
            window,
            || self.content.as_ref(),
            Some(if self.selection_reversed {
                (self.selected_range.end, self.selected_range.start)
            } else {
                (self.selected_range.start, self.selected_range.end)
            }),
            |range| {
                let bounds = self.last_bounds?;
                let position = positions.get_or_init(|| self.positions_for_utf8());
                let start = position(range.start)?;
                let end = position(range.end).unwrap_or(start);
                Some(Bounds::from_corners(
                    point(bounds.left() + start.x, bounds.top() + start.y),
                    point(
                        bounds.left() + end.x.max(start.x),
                        bounds.top() + start.y + self.last_line_height,
                    ),
                ))
            },
        );

        let mut key_context = gpui::KeyContext::default();
        key_context.add(ASS_TEXT_INPUT_CONTEXT);
        key_context.add(hikari_shell::TEXT_INPUT_KEY_CONTEXT);
        if self.marked_range.is_some() {
            key_context.add(hikari_shell::TAKES_ESCAPE_KEY_CONTEXT);
        }
        let single_row = self.kind.single_row();
        let container = div()
            .id(("ass-text-input", cx.entity_id()))
            .key_context(key_context)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .w_full();
        let container = if single_row {
            container.h_full().flex().items_center()
        } else {
            let styled = if !self.framed {
                container
                    .flex_grow(1.0)
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_color(colour_to_rgba(roles.text()))
            } else {
                container
                    .flex_grow(1.0)
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(colour_to_rgba(border))
                    .when(!focused, |el| {
                        el.hover(|style| style.border_color(colour_to_rgba(roles.text())))
                    })
                    .text_color(colour_to_rgba(roles.text()))
            };
            let styled = styled.on_scroll(cx.listener(Self::on_scroll));
            match self.font_size_points {
                Some(points) => {
                    let ui_font = UiFont::current(cx);
                    let font_size = px(points_to_px(points as f32));
                    let line_height = ui_font.text_line_height(font_size, cx);
                    styled.text_size(font_size).line_height(line_height)
                }
                None => styled,
            }
        };
        let mut container = container
            .a11y_text_field(self.aria_label.clone(), self.content.clone(), !single_row)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_before))
            .on_action(cx.listener(Self::delete_word_after))
            .on_action(cx.listener(Self::delete_to_end))
            .on_action(cx.listener(Self::delete_all))
            .on_action(cx.listener(Self::end_by_letter))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::document_start))
            .on_action(cx.listener(Self::document_end))
            .on_action(cx.listener(Self::select_document_start))
            .on_action(cx.listener(Self::select_document_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::shift_enter))
            .on_action(cx.listener(Self::ctrl_enter))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::shift_tab))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::open_context_menu))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.leave_problem(cx);
                    this.pointer_left_text(cx);
                }
            }))
            .children(self.problem_tip(window, cx))
            .children(self.provided_tip(window, cx))
            .child(AssTextElement {
                input: cx.entity().clone(),
            });

        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            container = container
                .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_mouse_down));
        }

        if let Some(runs) = a11y_runs {
            container = container.a11y_synthetic_children(move |builder| {
                runs.push(builder);
            });
        }

        container
    }
}

fn caret_in_new_text(old: &str, new: &str, caret: usize) -> usize {
    let units = |text: &str| text.encode_utf16().count();
    let moved = if let Some(added) = leading_tags_before(new, old) {
        caret + units(added)
    } else if let Some(removed) = leading_tags_before(old, new) {
        caret.saturating_sub(units(removed))
    } else {
        caret
    };
    moved.min(units(new))
}

fn leading_tags_before<'a>(whole: &'a str, end: &str) -> Option<&'a str> {
    if end.is_empty() {
        return None;
    }
    let mut rest = whole;
    while rest.len() > end.len() {
        if let Some(block) = rest.strip_prefix('{') {
            let (tags, after) = block.split_once('}')?;
            if tags.contains('{') {
                return None;
            }
            if after.starts_with(end) {
                return Some(&whole[..whole.len() - after.len()]);
            }
            rest = after;
        } else {
            let mut blanks = ["\\N", "\\n", "\\h", " ", "\t"].into_iter();
            rest = blanks.find_map(|blank| rest.strip_prefix(blank))?;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, TextRun, VisualRun, font, px};

    use super::{caret_in_new_text, positions_in_line, row_in_text, without_line_breaks, x_spans};

    #[gpui::test]
    fn one_pass_puts_every_offset_where_the_line_layout_does(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let line_height = px(20.0);
        for (text, wraps) in [
            ("", false),
            ("{\\p1}m 0 0 l 100 0 100 100 0 100 l 5 5 6 6 7 7", true),
            ("สวัสดีชาวโลก 🎉 one two three e\u{301}", true),
            (
                "abc \u{645}\u{631}\u{62d}\u{628}\u{627} 123 \u{628}\u{643}\u{645} def",
                true,
            ),
        ] {
            for wrap_width in [None, Some(px(100.0))] {
                let run = TextRun {
                    len: text.len(),
                    font: font("Sans"),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let lines = cx
                    .update(|window, _| {
                        window.text_system().shape_text(
                            text.into(),
                            px(16.0),
                            &[run],
                            wrap_width,
                            None,
                        )
                    })
                    .unwrap();
                let line = &lines[0];
                let slow: Vec<_> = (0..=line.len())
                    .map(|at| line.position_for_index(at, line_height).unwrap_or_default())
                    .collect();
                assert_eq!(positions_in_line(line, line_height), slow, "{text}");
                let wrapped = slow.iter().any(|at| at.y > px(0.0));
                assert_eq!(wrapped, wraps && wrap_width.is_some(), "{text}");
            }
        }
    }

    #[test]
    fn a_selection_covers_the_letters_where_each_reading_direction_draws_them() {
        let run = |range, is_rtl, x: std::ops::Range<f32>| VisualRun {
            range,
            is_rtl,
            x: px(x.start)..px(x.end),
        };
        let tags_then_arabic = [run(0..2, false, 0.0..2.0), run(2..6, true, 2.0..6.0)];
        let arabic_then_digits = [run(5..7, false, 0.0..2.0), run(0..5, true, 2.0..7.0)];
        for (runs, range, expected) in [
            (&tags_then_arabic, 0..6, vec![(0.0, 6.0)]),
            (&tags_then_arabic, 2..4, vec![(4.0, 6.0)]),
            (&tags_then_arabic, 1..3, vec![(1.0, 2.0), (5.0, 6.0)]),
            (&arabic_then_digits, 0..7, vec![(0.0, 7.0)]),
            (&arabic_then_digits, 3..6, vec![(0.0, 1.0), (2.0, 4.0)]),
            (&arabic_then_digits, 5..5, vec![]),
        ] {
            let x_for_index = |index: usize| {
                let run = runs.iter().find(|run| run.range.contains(&index)).unwrap();
                let into_run = px((index - run.range.start) as f32);
                if run.is_rtl {
                    run.x.end - into_run
                } else {
                    run.x.start + into_run
                }
            };
            let spans: Vec<_> = x_spans(runs, &range, x_for_index)
                .into_iter()
                .map(|span| (f32::from(span.start), f32::from(span.end)))
                .collect();
            assert_eq!(spans, expected, "{range:?}");
        }
    }

    #[test]
    fn the_caret_follows_its_text_when_leading_tags_change() {
        for (old, new, caret, expected) in [
            ("Trois", "{\\i1}Trois", 2, 7),
            ("{\\i1}Trois", "Trois", 7, 2),
            ("{\\i1}Trois", "Trois", 3, 0),
            ("a\u{1F600}b", "{\\b1} \\N{\\i1}a\u{1F600}b", 3, 16),
            ("one", "a longer line", 3, 3),
            ("a longer line", "one", 9, 3),
            ("", "{\\i1}new", 0, 0),
        ] {
            assert_eq!(
                caret_in_new_text(old, new, caret),
                expected,
                "{old} to {new}"
            );
        }
    }

    #[test]
    fn a_row_laid_out_before_an_edit_stays_inside_the_new_text() {
        let laid_out = "one two three four five six";
        let rows = [0..8, 8..19, 19..laid_out.len()];
        let row_of = |text: &str, row| {
            let span = row_in_text(text, 0..laid_out.len(), &rows, row);
            text.get(span).map(str::to_owned)
        };
        assert_eq!(row_of(laid_out, 0).as_deref(), Some("one two"));
        assert_eq!(row_of(laid_out, 9).as_deref(), Some("five six"));
        for text in [
            "",
            "one",
            "\u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35}\u{e04}\u{e23}\u{e31}\u{e1a}",
            "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{643}\u{645}",
            "a\u{301}e\u{301}i\u{301}o\u{301}u\u{301}a\u{301}e\u{301}i\u{301}",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{1F600}",
        ] {
            for row in 0..=rows.len() {
                assert!(row_of(text, row).is_some(), "row {row} of {text}");
            }
        }
    }

    #[test]
    fn inserted_line_endings_become_the_ass_break_code() {
        assert_eq!(
            without_line_breaks("a\r\nb\rc\nd\u{2028}e\u{2029}f\n\n", "\\N"),
            "a\\Nb\\Nc\\Nd\\Ne\\Nf\\N\\N"
        );
        assert_eq!(without_line_breaks("x\r\ny", "\\n"), "x\\ny");
        assert!(matches!(
            without_line_breaks("plain", "\\N"),
            std::borrow::Cow::Borrowed("plain")
        ));
    }
}
