use std::borrow::Cow;
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, VisualRun, Window, WrappedLine, actions, div, fill, point,
    prelude::*, px, relative, size,
};
use hikari_a11y::{ControlA11yExt as _, TextRunsA11y};
use hikari_editor_core::{SyntaxRole, SyntaxRun};
use hikari_seams::{SpellMark, SpellMarkKind};
use hikari_shell::{active_theme, colour_to_rgba, note_used_text_field};
use hikari_theme::{ResolvedTheme, ThemeMetrics};
use smallvec::SmallVec;

use crate::problem_marks::{MarkedRow, ProblemHover, ProblemMark};
use crate::suggestions::ProvidedHover;

const CARET_WIDTH: Pixels = px(1.0);
pub const ASS_TEXT_INPUT_CONTEXT: &str = "HikariAssTextInput";

actions!(
    hikari_ass_text_input,
    [
        Backspace,
        Delete,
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
    );
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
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

fn starts_right_to_left(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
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
    scroll_x: Pixels,
    selecting_mouse: bool,
    last_paragraphs: Vec<ShapedParagraph>,
    last_line_height: Pixels,
    last_bounds: Option<Bounds<Pixels>>,
    ime_anchor: Option<(Point<Pixels>, Point<Pixels>)>,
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
            scroll_x: px(0.0),
            selecting_mouse: false,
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

    pub fn set_aria_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.aria_label = label.into();
        cx.notify();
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

    pub fn copy_selection(&self, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty()
            && let Some(slice) = self.content.get(self.selected_range.clone())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(slice.to_owned()));
        }
    }

    pub fn cut_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only || self.selected_range.is_empty() {
            return;
        }
        self.copy_selection(cx);
        self.replace_text_in_range(None, "", window, cx);
    }

    pub fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    pub fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.selected_range.is_empty() {
            let next = self.next_char_boundary(self.cursor_utf8());
            if next == self.cursor_utf8() {
                return;
            }
            self.selected_range = self.cursor_utf8()..next;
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
        if click_count >= 3 {
            self.selected_range = 0..self.content.len();
            self.selection_reversed = false;
            self.selecting_mouse = false;
            self.emit_selection(window, cx);
            return;
        }
        if click_count == 2 {
            let (start, end) = self.word_span_at(offset);
            self.selected_range = start..end;
            self.selection_reversed = false;
            self.selecting_mouse = false;
            self.emit_selection(window, cx);
            cx.emit(AssTextInputEvent::DoubleClicked {
                offset_utf8: offset,
                offset_utf16: self.offset_to_utf16(offset),
            });
            return;
        }
        self.selecting_mouse = true;
        self.move_to(offset, shift, window, cx);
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

    fn word_span_at(&self, offset: usize) -> (usize, usize) {
        let clamped = self.clamp_char_boundary(offset);
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let mut start = clamped;
        let mut end = clamped;
        if let Some(ch) = self.content[clamped..].chars().next()
            && is_word(ch)
        {
            for (i, c) in self.content[..clamped].char_indices().rev() {
                if !is_word(c) {
                    break;
                }
                start = i;
            }
            for (i, c) in self.content[clamped..].char_indices() {
                if !is_word(c) {
                    break;
                }
                end = clamped + i + c.len_utf8();
            }
            return (start, end);
        }
        if let Some((i, c)) = self.content[..clamped].char_indices().next_back()
            && is_word(c)
        {
            start = i;
            for (j, ch) in self.content[..i].char_indices().rev() {
                if !is_word(ch) {
                    break;
                }
                start = j;
            }
            return (start, clamped);
        }
        (clamped, clamped)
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

    fn prev_char_boundary(&self, offset: usize) -> usize {
        let clamped = self.clamp_char_boundary(offset);
        self.content[..clamped]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_char_boundary(&self, offset: usize) -> usize {
        let clamped = self.clamp_char_boundary(offset);
        self.content[clamped..]
            .chars()
            .next()
            .map(|ch| clamped + ch.len_utf8())
            .unwrap_or(self.content.len())
    }

    fn prev_word_boundary(&self, offset: usize) -> usize {
        let mut idx = self.clamp_char_boundary(offset);
        let prefix = &self.content[..idx];
        let mut iter = prefix.char_indices().rev().peekable();
        while let Some(&(i, ch)) = iter.peek() {
            if !ch.is_whitespace() {
                break;
            }
            idx = i;
            iter.next();
        }
        if let Some(&(_, first)) = iter.peek() {
            let is_word = first.is_alphanumeric() || first == '_';
            while let Some(&(i, ch)) = iter.peek() {
                let same = (ch.is_alphanumeric() || ch == '_') == is_word && !ch.is_whitespace();
                if !same {
                    break;
                }
                idx = i;
                iter.next();
            }
        }
        idx
    }

    fn next_word_boundary(&self, offset: usize) -> usize {
        let clamped = self.clamp_char_boundary(offset);
        let suffix = &self.content[clamped..];
        let mut iter = suffix.char_indices().peekable();
        let mut rel = 0;
        if let Some(&(_, first)) = iter.peek() {
            if first.is_whitespace() {
                while let Some(&(i, ch)) = iter.peek() {
                    if !ch.is_whitespace() {
                        break;
                    }
                    rel = i + ch.len_utf8();
                    iter.next();
                }
            } else {
                let is_word = first.is_alphanumeric() || first == '_';
                while let Some(&(i, ch)) = iter.peek() {
                    let same =
                        (ch.is_alphanumeric() || ch == '_') == is_word && !ch.is_whitespace();
                    if !same {
                        break;
                    }
                    rel = i + ch.len_utf8();
                    iter.next();
                }
                while let Some(&(i, ch)) = iter.peek() {
                    if !ch.is_whitespace() {
                        break;
                    }
                    rel = i + ch.len_utf8();
                    iter.next();
                }
            }
        }
        clamped + rel
    }

    fn move_to(
        &mut self,
        offset: usize,
        keep_selection: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.clamp_char_boundary(offset);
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
                return (para.byte_start + idx).min(para.byte_end);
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
        let target_y =
            cur.y + self.last_line_height * (delta_lines as f32) + self.last_line_height * 0.5;
        let next = if target_y < px(0.0) {
            0
        } else {
            self.index_for_local_point(point(cur.x, target_y))
        };
        self.move_to(next, keep_selection, window, cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.index_for_mouse_position(event.position);
        self.handle_left_click_at_offset(
            offset,
            event.click_count,
            event.modifiers.shift,
            window,
            cx,
        );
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
        let offset = self.index_for_mouse_position(event.position);
        self.move_to(offset, true, window, cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting_mouse = false;
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if matches!(self.kind, AssInputKind::Masked) {
            cx.emit(AssTextInputEvent::Masked(MaskedKey::Backspace));
            return;
        }
        if self.selected_range.is_empty() {
            let prev = self.prev_char_boundary(self.cursor_utf8());
            if prev == self.cursor_utf8() {
                return;
            }
            self.selected_range = prev..self.cursor_utf8();
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if matches!(self.kind, AssInputKind::Masked) {
            cx.emit(AssTextInputEvent::Masked(MaskedKey::Delete));
            return;
        }
        if self.selected_range.is_empty() {
            let next = self.next_char_boundary(self.cursor_utf8());
            if next == self.cursor_utf8() {
                return;
            }
            self.selected_range = self.cursor_utf8()..next;
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn reads_right_to_left_at(&self, offset: usize) -> bool {
        let start = self.content[..offset].rfind('\n').map_or(0, |i| i + 1);
        let end = self.content[offset..]
            .find('\n')
            .map_or(self.content.len(), |i| offset + i);
        !self.kind.single_row() && starts_right_to_left(&self.content[start..end])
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
            (false, true, false) => self.next_char_boundary(cursor),
            (false, false, false) => self.prev_char_boundary(cursor),
            (false, true, true) => self.next_word_boundary(cursor),
            (false, false, true) => self.prev_word_boundary(cursor),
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
        para.rows()
            .into_iter()
            .find(|row| row.start <= local && local <= row.end)
            .map_or(para.byte_start..para.byte_end, |row| {
                para.byte_start + row.start..para.byte_start + row.end
            })
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.row_at(self.cursor_utf8()).start;
        self.move_to(start, false, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.row_at(self.cursor_utf8()).end;
        self.move_to(end, false, window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.row_at(self.cursor_utf8()).start;
        self.move_to(start, true, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.row_at(self.cursor_utf8()).end;
        self.move_to(end, true, window, cx);
    }

    fn document_start(&mut self, _: &DocumentStart, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, false, window, cx);
    }

    fn document_end(&mut self, _: &DocumentEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), false, window, cx);
    }

    fn select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(0, true, window, cx);
    }

    fn select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(self.content.len(), true, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.emit_selection(window, cx);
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
            cx.emit(AssTextInputEvent::Masked(MaskedKey::Cut));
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
        if self.read_only {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            if matches!(self.kind, AssInputKind::Masked) {
                cx.emit(AssTextInputEvent::Masked(MaskedKey::Paste(text)));
                return;
            }
            self.replace_text_in_range(None, &text, window, cx);
        }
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

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AssTextInputEvent::Undo);
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AssTextInputEvent::Redo);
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
        if self.marked_range.take().is_some() {
            self.last_composition_end = Some(Instant::now());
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
        note_used_text_field(window, cx);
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
                    self.content.chars().count()
                        - self.content[self.selected_range.clone()].chars().count(),
                );
                filtered = new_text
                    .chars()
                    .filter(|c| !c.is_control() && accepts(*c))
                    .take(room)
                    .collect::<String>();
                if filtered.is_empty() && !new_text.is_empty() {
                    return;
                }
                filtered.as_str()
            }
        };
        let had_marked = self.marked_range.is_some();
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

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
        note_used_text_field(window, cx);
        let unbroken = without_line_breaks(new_text, self.line_break);
        let new_text = unbroken.as_ref();
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let mut next = String::with_capacity(self.content.len() + new_text.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(new_text);
        next.push_str(&self.content[range.end..]);
        let had_marked = self.marked_range.is_some();
        self.content = SharedString::from(next);
        self.marked_range = if new_text.is_empty() {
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
        if self.input.read(cx).kind.single_row() {
            style.size.height = line_height.into();
        } else {
            style.min_size.height = (line_height * 2.0).into();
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
                    .is_some_and(starts_right_to_left)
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
                let anchor = (bounds.origin, caret_local);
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
        let focused = self.focus_handle.is_focused(window);
        let border = if focused {
            roles.accent()
        } else {
            roles.control()
        };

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
                let start = self.position_for_utf8(range.start)?;
                let end = self.position_for_utf8(range.end).unwrap_or(start);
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
        } else if !self.framed {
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
        let mut container = container
            .a11y_text_field(self.aria_label.clone(), self.content.clone(), !single_row)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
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
    use gpui::{VisualRun, px};

    use super::{caret_in_new_text, without_line_breaks, x_spans};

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
