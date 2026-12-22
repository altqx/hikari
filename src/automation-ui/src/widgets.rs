use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, EventEmitter, FocusHandle, Focusable, Hsla,
    KeyDownEvent, MouseButton, Pixels, Render, SharedString, Window, div, prelude::*, px,
};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{Colour, IconBridge, ThemeMetrics};

pub(crate) fn body_px(window: &Window) -> f32 {
    f32::from(window.text_style().font_size.to_pixels(window.rem_size()))
}

pub(crate) fn small_px(window: &Window, less: f32) -> Pixels {
    px((body_px(window) - less).max(10.0))
}

pub(crate) fn icon(role: &str, size: f32, colour: Colour, window: &Window, cx: &App) -> AnyElement {
    let accent = active_theme(cx).roles.accent();
    IconBridge::try_global(cx)
        .and_then(|b| b.icon_element(role, px(size), colour, accent, false, window))
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size)).flex_shrink_0().into_any_element())
}

pub(crate) fn icon_tool_button(
    id: impl Into<ElementId>,
    role: &str,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let roles = active_theme(cx).roles;
    let tint = if enabled {
        roles.text()
    } else {
        roles.disabled()
    };
    let hover = colour_to_rgba(roles.raised());
    let mut button = div()
        .id(id)
        .flex_shrink_0()
        .p(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .child(icon(role, 16.0, tint, window, cx));
    if enabled {
        button = button.cursor_pointer().hover(move |s| s.bg(hover));
    }
    button
}

pub(crate) fn segmented(
    id: &'static str,
    labels: &[SharedString],
    current: usize,
    on_pick: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    let border = colour_to_rgba(roles.control());
    let select = colour_to_rgba(roles.select());
    let raised = colour_to_rgba(roles.raised());
    let text = colour_to_rgba(roles.text());
    let mut group = div()
        .id(id)
        .flex()
        .flex_row()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .border_1()
        .border_color(border)
        .rounded(px(ThemeMetrics::RADIUS))
        .overflow_hidden();
    let last = labels.len().saturating_sub(1);
    for (i, label) in labels.iter().enumerate() {
        let pick = on_pick.clone();
        let mut cell = div()
            .id((id, i))
            .h_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_center()
            .text_color(text)
            .cursor_pointer()
            .child(label.clone())
            .on_click(move |_: &ClickEvent, window, cx| pick(i, window, cx));
        if i == current {
            cell = cell.bg(select);
        } else {
            cell = cell.hover(move |s| s.bg(raised.opacity(0.6)));
        }
        if i > 0 {
            cell = cell.border_l_1().border_color(border);
        }
        let _ = last;
        group = group.child(cell);
    }
    group.into_any_element()
}

pub(crate) fn checkbox(
    id: impl Into<ElementId>,
    checked: bool,
    enabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let roles = active_theme(cx).roles;
    let fill = if checked && enabled {
        roles.accent()
    } else {
        roles.field()
    };
    let edge = if !enabled {
        roles.disabled()
    } else if checked {
        roles.accent()
    } else {
        roles.control()
    };
    let ink = if enabled {
        roles.on_accent()
    } else {
        roles.disabled()
    };
    let mut cb = div()
        .id(id)
        .flex_shrink_0()
        .size(px(14.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(colour_to_rgba(edge))
        .bg(colour_to_rgba(fill))
        .flex()
        .items_center()
        .justify_center();
    if checked {
        cb = cb.child(
            div()
                .text_size(px(10.0))
                .line_height(px(10.0))
                .text_color(colour_to_rgba(ink))
                .child("✓"),
        );
    }
    if enabled {
        cb = cb.cursor_pointer();
    }
    cb
}

pub(crate) fn chevron(folded: bool, colour: Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(9.0))
        .text_color(colour)
        .child(if folded { "›" } else { "⌄" })
        .into_any_element()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TextFieldEvent {
    Edited(String),
    Down,
    Escape,
}

/// A single-line field for filters: typing, Backspace, Delete, Home, End and the arrow keys.
pub(crate) struct TextField {
    text: String,
    cursor: usize,
    placeholder: SharedString,
    focus: FocusHandle,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub(crate) fn new(placeholder: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            placeholder,
            focus: cx.focus_handle(),
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn set_placeholder(&mut self, placeholder: SharedString) {
        self.placeholder = placeholder;
    }

    fn on_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let mods = ks.modifiers;
        let before = self.text.clone();
        match ks.key.as_str() {
            "backspace" => {
                if let Some((i, _)) = self.text[..self.cursor].char_indices().next_back() {
                    self.text.replace_range(i..self.cursor, "");
                    self.cursor = i;
                }
            }
            "delete" => {
                if let Some(c) = self.text[self.cursor..].chars().next() {
                    self.text
                        .replace_range(self.cursor..self.cursor + c.len_utf8(), "");
                }
            }
            "left" => {
                if let Some((i, _)) = self.text[..self.cursor].char_indices().next_back() {
                    self.cursor = i;
                }
            }
            "right" => {
                if let Some(c) = self.text[self.cursor..].chars().next() {
                    self.cursor += c.len_utf8();
                }
            }
            "home" => self.cursor = 0,
            "end" => self.cursor = self.text.len(),
            "down" => {
                cx.emit(TextFieldEvent::Down);
                return;
            }
            "escape" => {
                if self.text.is_empty() {
                    cx.propagate();
                    return;
                }
                self.text.clear();
                self.cursor = 0;
                cx.emit(TextFieldEvent::Escape);
            }
            _ => {
                if mods.control || mods.alt || mods.platform {
                    cx.propagate();
                    return;
                }
                let Some(typed) = ks.key_char.as_deref() else {
                    cx.propagate();
                    return;
                };
                if typed.chars().any(char::is_control) {
                    cx.propagate();
                    return;
                }
                self.text.insert_str(self.cursor, typed);
                self.cursor += typed.len();
            }
        }
        cx.stop_propagation();
        if self.text != before {
            cx.emit(TextFieldEvent::Edited(self.text.clone()));
        }
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let focused = self.focus.is_focused(window);
        let edge = if focused {
            roles.accent()
        } else {
            roles.control()
        };
        let (head, tail) = self.text.split_at(self.cursor);
        let caret = div()
            .w(px(1.0))
            .h(px(body_px(window) + 2.0))
            .bg(colour_to_rgba(roles.text()));
        let mut content = div().flex().flex_row().items_center().overflow_hidden();
        if self.text.is_empty() {
            if focused {
                content = content.child(caret);
            }
            content = content.child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(self.placeholder.clone()),
            );
        } else {
            content = content
                .text_color(colour_to_rgba(roles.text()))
                .child(SharedString::from(head.to_owned()));
            if focused {
                content = content.child(caret);
            }
            content = content.child(SharedString::from(tail.to_owned()));
        }
        div()
            .id("text-field")
            .track_focus(&self.focus)
            .key_context("TextField")
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .w_full()
            .h(px(ThemeMetrics::CONTROL_HEIGHT + 4.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(edge))
            .rounded(px(ThemeMetrics::RADIUS))
            .cursor_text()
            .child(content)
    }
}

struct TipView(SharedString);

impl Render for TipView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .child(self.0.clone())
    }
}

pub(crate) trait TooltipText: Sized {
    fn tooltip_text(self, text: impl Into<SharedString>) -> Self;
}

impl TooltipText for gpui::Stateful<gpui::Div> {
    fn tooltip_text(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if text.is_empty() {
            return self;
        }
        self.tooltip(move |_window, cx| cx.new(|_| TipView(text.clone())).into())
    }
}
