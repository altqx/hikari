use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement as _, Pixels, Point, Render, ShapedLine,
    SharedString, Style, Styled as _, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
    div, fill, point, prelude::*, px, relative, size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::{active_theme, colour_to_rgba};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{CONTROL_HEIGHT, RADIUS, field_border};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    Edited,
    Submitted,
    Blurred,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldAlign {
    Left,
    Centre,
    Right,
}

pub struct TextField {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    accessible_name: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_x: Pixels,
    is_selecting: bool,
    enabled: bool,
    align: FieldAlign,
    bare: bool,
    left_padding: f32,
    filter: Option<fn(char) -> bool>,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: String::new(),
            placeholder: SharedString::default(),
            accessible_name: SharedString::default(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.0),
            is_selecting: false,
            enabled: true,
            align: FieldAlign::Left,
            bare: false,
            left_padding: 8.0,
            filter: None,
        }
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.content = text.into();
        self
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn accessible_name(mut self, name: impl Into<SharedString>) -> Self {
        self.accessible_name = name.into();
        self
    }

    pub fn centred(mut self) -> Self {
        self.align = FieldAlign::Centre;
        self
    }

    pub fn right_aligned(mut self) -> Self {
        self.align = FieldAlign::Right;
        self
    }

    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub fn left_padding(mut self, padding: f32) -> Self {
        self.left_padding = padding;
        self
    }

    pub fn set_accessible_name(&mut self, name: impl Into<SharedString>) {
        self.accessible_name = name.into();
    }

    pub fn digits_only(mut self) -> Self {
        self.filter = Some(|c| c.is_ascii_digit() || c == '-');
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.content = text.into();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_x = px(0.0);
        cx.notify();
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = text.into();
        cx.notify();
    }

    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.enabled != enabled {
            self.enabled = enabled;
            cx.notify();
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Edited);
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn previous_word(&self, offset: usize) -> usize {
        self.content
            .unicode_word_indices()
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_word(&self, offset: usize) -> usize {
        self.content
            .unicode_word_indices()
            .find_map(|(idx, word)| (idx + word.len() > offset).then_some(idx + word.len()))
            .unwrap_or(self.content.len())
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if self.content.is_empty() {
            return 0;
        }
        line.closest_index_for_x(position.x - bounds.left() - self.text_offset(bounds, line))
    }

    fn text_offset(&self, bounds: &Bounds<Pixels>, line: &ShapedLine) -> Pixels {
        let room = bounds.size.width - line.width;
        match self.align {
            FieldAlign::Centre if !self.content.is_empty() => (room / 2.0).max(px(0.0)),
            FieldAlign::Right if room >= px(0.0) => room,
            _ => -self.scroll_x,
        }
    }

    fn insert_filtered(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let cleaned: String = text
            .chars()
            .filter(|c| *c != '\n' && *c != '\r')
            .filter(|c| self.filter.is_none_or(|f| f(*c)))
            .collect();
        self.replace_text_in_range(None, &cleaned, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled {
            return;
        }
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;
        let handled = match ks.key.as_str() {
            "left" => {
                let target = if ctrl {
                    self.previous_word(self.cursor_offset())
                } else if !shift && !self.selected_range.is_empty() {
                    self.selected_range.start
                } else {
                    self.previous_boundary(self.cursor_offset())
                };
                if shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                }
                true
            }
            "right" => {
                let target = if ctrl {
                    self.next_word(self.cursor_offset())
                } else if !shift && !self.selected_range.is_empty() {
                    self.selected_range.end
                } else {
                    self.next_boundary(self.cursor_offset())
                };
                if shift {
                    self.select_to(target, cx);
                } else {
                    self.move_to(target, cx);
                }
                true
            }
            "home" => {
                if shift {
                    self.select_to(0, cx);
                } else {
                    self.move_to(0, cx);
                }
                true
            }
            "end" => {
                let end = self.content.len();
                if shift {
                    self.select_to(end, cx);
                } else {
                    self.move_to(end, cx);
                }
                true
            }
            "backspace" => {
                if self.selected_range.is_empty() {
                    let prev = if ctrl {
                        self.previous_word(self.cursor_offset())
                    } else {
                        self.previous_boundary(self.cursor_offset())
                    };
                    self.select_to(prev, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
                true
            }
            "delete" => {
                if self.selected_range.is_empty() {
                    let next = if ctrl {
                        self.next_word(self.cursor_offset())
                    } else {
                        self.next_boundary(self.cursor_offset())
                    };
                    self.select_to(next, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
                true
            }
            "a" if ctrl => {
                self.select_all(cx);
                true
            }
            "c" if ctrl => {
                if !self.selected_range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.content[self.selected_range.clone()].to_owned(),
                    ));
                }
                true
            }
            "x" if ctrl => {
                if !self.selected_range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.content[self.selected_range.clone()].to_owned(),
                    ));
                    self.replace_text_in_range(None, "", window, cx);
                }
                true
            }
            "v" if ctrl => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert_filtered(&text, window, cx);
                }
                true
            }
            "enter" => {
                cx.emit(TextFieldEvent::Submitted);
                false
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        window.focus(&self.focus_handle, cx);
        self.is_selecting = true;
        let index = self.index_for_mouse_position(event.position);
        if event.click_count >= 2 {
            self.selected_range =
                self.previous_word(index.saturating_add(1))..self.next_word(index);
            cx.notify();
        } else if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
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

    fn offset_to_utf16(&self, offset: usize) -> usize {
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

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        let new_text: String = new_text
            .chars()
            .filter(|c| !c.is_control())
            .filter(|c| self.filter.is_none_or(|f| f(*c)))
            .collect();
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        if range.is_empty() && new_text.is_empty() {
            return;
        }
        self.content.replace_range(range.clone(), &new_text);
        let caret = range.start + new_text.len();
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
        self.edited(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.content.replace_range(range.clone(), new_text);
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let start16 = self.offset_to_utf16(range.start);
        let len16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|sel| {
                self.range_from_utf16(
                    &(start16 + sel.start.min(len16)..start16 + sel.end.min(len16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let offset = self.text_offset(&bounds, line);
        Some(Bounds::from_corners(
            point(
                bounds.left() + offset + line.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + offset + line.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let local = bounds.localize(&point)?;
        let line = self.last_layout.as_ref()?;
        let index = line.closest_index_for_x(local.x - self.text_offset(&bounds, line));
        Some(self.offset_to_utf16(index))
    }
}

struct TextFieldElement {
    input: Entity<TextField>,
}

struct TextFieldPrepaint {
    line: Option<ShapedLine>,
    origin_x: Pixels,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextFieldElement {
    type RequestLayoutState = ();
    type PrepaintState = TextFieldPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let roles = active_theme(cx).roles;
        let input = self.input.read(cx);
        let style = window.text_style();
        let placeholder = input.content.is_empty();
        let (display, colour) = if placeholder {
            (
                input.placeholder.clone(),
                if input.enabled {
                    roles.muted()
                } else {
                    roles.disabled()
                },
            )
        } else {
            (
                SharedString::from(input.content.clone()),
                if input.enabled {
                    roles.text()
                } else {
                    roles.disabled()
                },
            )
        };
        let colour = colour.to_hsla();
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color: colour,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input.marked_range.as_ref().filter(|_| !placeholder) {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(colour),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display, font_size, &runs, None);

        let cursor_index = if placeholder {
            0
        } else {
            input.cursor_offset()
        };
        let cursor_x = line.x_for_index(cursor_index);
        let mut scroll = input.scroll_x;
        if input.align != FieldAlign::Centre {
            let width = bounds.size.width;
            if cursor_x - scroll > width - px(1.0) {
                scroll = cursor_x - width + px(1.0);
            }
            if cursor_x < scroll {
                scroll = cursor_x;
            }
            scroll = scroll.max(px(0.0));
        }
        let room = bounds.size.width - line.width;
        let origin_x = match input.align {
            FieldAlign::Centre if !placeholder => bounds.left() + (room / 2.0).max(px(0.0)),
            FieldAlign::Centre => bounds.left() + bounds.size.width / 2.0,
            FieldAlign::Right if room >= px(0.0) => bounds.left() + room,
            _ => bounds.left() - scroll,
        };
        let selection = (!input.selected_range.is_empty() && !placeholder).then(|| {
            fill(
                Bounds::from_corners(
                    point(
                        origin_x + line.x_for_index(input.selected_range.start),
                        bounds.top(),
                    ),
                    point(
                        origin_x + line.x_for_index(input.selected_range.end),
                        bounds.bottom(),
                    ),
                ),
                colour_to_rgba(roles.select()),
            )
        });
        let cursor = input.selected_range.is_empty().then(|| {
            fill(
                Bounds::new(
                    point(origin_x + cursor_x, bounds.top()),
                    size(px(1.0), bounds.size.height),
                ),
                colour_to_rgba(roles.text()),
            )
        });
        self.input.update(cx, |input, _| input.scroll_x = scroll);
        TextFieldPrepaint {
            line: Some(line),
            origin_x,
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        window.with_content_mask(
            Some(gpui::ContentMask {
                bounds: Bounds::new(
                    point(bounds.left() - px(1.0), bounds.top()),
                    size(bounds.size.width + px(2.0), bounds.size.height),
                ),
            }),
            |window| {
                if let Some(selection) = prepaint.selection.take() {
                    window.paint_quad(selection);
                }
                let Some(line) = prepaint.line.take() else {
                    return;
                };
                let _ = line.paint(
                    point(prepaint.origin_x, bounds.top()),
                    window.line_height(),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if focus.is_focused(window)
                    && let Some(cursor) = prepaint.cursor.take()
                {
                    window.paint_quad(cursor);
                }
                self.input.update(cx, |input, _| {
                    input.last_layout = Some(line);
                    input.last_bounds = Some(bounds);
                });
            },
        );
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let focused = self.focus_handle.is_focused(window);
        let border = field_border(&roles, self.enabled, focused);
        let hover_border = colour_to_rgba(roles.text());
        let enabled = self.enabled;
        let bare = self.bare;
        let left_padding = self.left_padding;
        div()
            .id("qt-text-field")
            .a11y_text_field(
                self.accessible_name.clone(),
                SharedString::from(self.content.clone()),
                false,
            )
            .track_focus(&self.focus_handle)
            .h(px(CONTROL_HEIGHT))
            .w_full()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .when(!bare, |d| {
                d.pl(px(left_padding))
                    .pr(px(8.0))
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(border)
                    .when(enabled && !focused, |d| {
                        d.hover(move |s| s.border_color(hover_border))
                    })
                    .bg(colour_to_rgba(roles.field()))
            })
            .when(enabled, |d| d.cursor(CursorStyle::IBeam))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(TextFieldElement { input: cx.entity() }),
            )
    }
}
