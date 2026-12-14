use gpui::{
    App, Bounds, Context, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, ParentElement as _, Pixels, Render, SharedString, Styled as _,
    Window, anchored, canvas, deferred, div, point, prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::{active_theme, colour_to_rgba};

use super::{CONTROL_HEIGHT, POPUP_RADIUS, RADIUS, chevron, field_border};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComboBoxEvent {
    Activated(usize),
}

pub struct ComboBox {
    focus_handle: FocusHandle,
    pointer_focus: bool,
    items: Vec<SharedString>,
    current: usize,
    highlighted: Option<usize>,
    open: bool,
    enabled: bool,
    accessible_name: SharedString,
    bounds: Option<Bounds<Pixels>>,
}

impl EventEmitter<ComboBoxEvent> for ComboBox {}

impl Focusable for ComboBox {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ComboBox {
    pub fn new(items: Vec<SharedString>, current: usize, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            pointer_focus: false,
            items,
            current,
            highlighted: None,
            open: false,
            enabled: true,
            accessible_name: SharedString::default(),
            bounds: None,
        }
    }

    pub fn accessible_name(mut self, name: impl Into<SharedString>) -> Self {
        self.accessible_name = name.into();
        self
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn current_text(&self) -> SharedString {
        self.items.get(self.current).cloned().unwrap_or_default()
    }

    pub fn items(&self) -> &[SharedString] {
        &self.items
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_items(&mut self, items: Vec<SharedString>, current: usize, cx: &mut Context<Self>) {
        self.items = items;
        self.current = current.min(self.items.len().saturating_sub(1));
        self.open = false;
        cx.notify();
    }

    pub fn set_current(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.items.len() {
            self.current = index;
            cx.notify();
        }
    }

    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.enabled = enabled;
        if !enabled {
            self.open = false;
        }
        cx.notify();
    }

    fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open = false;
        if index < self.items.len() {
            self.current = index;
            cx.emit(ComboBoxEvent::Activated(index));
        }
        cx.notify();
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled {
            return;
        }
        window.focus(&self.focus_handle, cx);
        self.open = !self.open;
        self.highlighted = Some(self.current);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled || self.items.is_empty() {
            return;
        }
        let last = self.items.len() - 1;
        let handled = match event.keystroke.key.as_str() {
            "escape" if self.open => {
                self.open = false;
                cx.notify();
                true
            }
            "enter" | "space" if self.open => {
                let index = self.highlighted.unwrap_or(self.current);
                self.activate(index, cx);
                true
            }
            "space" => {
                self.toggle(window, cx);
                true
            }
            "up" | "down" => {
                let base = if self.open {
                    self.highlighted.unwrap_or(self.current)
                } else {
                    self.current
                };
                let next = if event.keystroke.key == "up" {
                    base.saturating_sub(1)
                } else {
                    (base + 1).min(last)
                };
                if self.open {
                    self.highlighted = Some(next);
                    cx.notify();
                } else if next != self.current {
                    self.activate(next, cx);
                }
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }
}

impl Render for ComboBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let enabled = self.enabled;
        let border = field_border(&roles, enabled, self.open);
        let hover_border = colour_to_rgba(roles.text());
        let hover = colour_to_rgba(roles.hover());
        let chevron_colour = if enabled {
            roles.muted()
        } else {
            roles.disabled()
        }
        .to_hsla();
        let text_colour = colour_to_rgba(if enabled {
            roles.text()
        } else {
            roles.disabled()
        });
        let focused = self.focus_handle.is_focused(window);
        if !focused {
            self.pointer_focus = false;
        }
        let ring = focused && !self.pointer_focus && !self.open;
        let entity = cx.entity();
        let mut root = div()
            .id("qt-combo-box")
            .a11y_combobox(self.accessible_name.clone(), self.current_text(), self.open)
            .track_focus(&self.focus_handle)
            .relative()
            .h(px(CONTROL_HEIGHT))
            .w_full()
            .min_w(px(0.0))
            .pl(px(8.0))
            .pr(px(26.0))
            .flex()
            .items_center()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(border)
            .bg(colour_to_rgba(roles.raised()))
            .text_color(text_colour)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |this, _| this.bounds = Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.current_text()),
            )
            .child(div().absolute().right(px(8.0)).top(px(9.0)).child(chevron(
                chevron_colour,
                10.0,
                5.0,
                false,
            )))
            .when(ring, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-2.0))
                        .left(px(-2.0))
                        .right(px(-2.0))
                        .bottom(px(-2.0))
                        .rounded(px(RADIUS + 1.0))
                        .border_1()
                        .border_color(colour_to_rgba(roles.focus())),
                )
            });
        if enabled {
            root = root
                .cursor_pointer()
                .when(!self.open, |d| {
                    d.hover(move |s| s.border_color(hover_border).bg(hover))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.pointer_focus = true;
                        this.toggle(window, cx);
                    }),
                );
        }
        if self.open
            && let Some(bounds) = self.bounds
        {
            let select = colour_to_rgba(roles.select());
            let rows = self.items.iter().cloned().enumerate().map(|(index, text)| {
                let highlighted = self.highlighted == Some(index);
                div()
                    .id(("qt-combo-item", index))
                    .h(px(24.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .when(index == self.current, |d| {
                        d.font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(highlighted, |d| d.bg(select))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.highlighted != Some(index) {
                            this.highlighted = Some(index);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.activate(index, cx)))
                    .child(text)
            });
            let max_height = (window.viewport_size().height - px(16.0)).max(px(48.0));
            let popup = div()
                .id("qt-combo-popup")
                .occlude()
                .min_w(bounds.size.width)
                .max_h(max_height)
                .overflow_y_scroll()
                .py(px(4.0))
                .rounded(px(POPUP_RADIUS))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .bg(colour_to_rgba(roles.raised()))
                .text_color(colour_to_rgba(roles.text()))
                .shadow_md()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.open = false;
                    cx.notify();
                }))
                .children(rows);
            root = root.child(deferred(
                anchored()
                    .position(point(bounds.left(), bounds.bottom()))
                    .snap_to_window_with_margin(px(4.0))
                    .child(popup),
            ));
        }
        root
    }
}
