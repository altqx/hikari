use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription,
    Window, anchored, canvas, deferred, div, point, prelude::*, px,
};
use hikari_shell::{active_theme, colour_to_rgba};

use super::{
    CONTROL_HEIGHT, POPUP_RADIUS, RADIUS, TextField, TextFieldEvent, chevron, field_border,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditableComboEvent {
    Edited,
    Submitted,
}

pub struct EditableComboBox {
    field: Entity<TextField>,
    items: Vec<SharedString>,
    open: bool,
    highlighted: Option<usize>,
    enabled: bool,
    bounds: Option<Bounds<Pixels>>,
    _sub: Subscription,
}

impl EventEmitter<EditableComboEvent> for EditableComboBox {}

impl Focusable for EditableComboBox {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl EditableComboBox {
    pub fn new(accessible_name: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let name = accessible_name.into();
        let field = cx.new(|cx| TextField::new(cx).bare().accessible_name(name));
        let sub = cx.subscribe(&field, |this, _, event: &TextFieldEvent, cx| match event {
            TextFieldEvent::Edited => {
                this.open = false;
                cx.emit(EditableComboEvent::Edited);
            }
            TextFieldEvent::Submitted => cx.emit(EditableComboEvent::Submitted),
            TextFieldEvent::Blurred => {}
        });
        Self {
            field,
            items: Vec::new(),
            open: false,
            highlighted: None,
            enabled: true,
            bounds: None,
            _sub: sub,
        }
    }

    pub fn text(&self, cx: &App) -> String {
        self.field.read(cx).text().to_owned()
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.field.update(cx, |f, cx| {
            f.set_text(text, cx);
            f.select_all(cx);
        });
    }

    pub fn set_items(&mut self, items: Vec<SharedString>, cx: &mut Context<Self>) {
        self.items = items;
        cx.notify();
    }

    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.enabled = enabled;
        if !enabled {
            self.open = false;
        }
        self.field.update(cx, |f, cx| f.set_enabled(enabled, cx));
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        if let Some(text) = self.items.get(index).cloned() {
            self.field.update(cx, |f, cx| {
                f.set_text(text.to_string(), cx);
                f.select_all(cx);
            });
            cx.emit(EditableComboEvent::Edited);
        }
        let focus = self.field.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled || self.items.is_empty() {
            return;
        }
        let last = self.items.len() - 1;
        match event.keystroke.key.as_str() {
            "escape" if self.open => {
                self.open = false;
                cx.notify();
            }
            "enter" if self.open => {
                if let Some(index) = self.highlighted {
                    self.choose(index, window, cx);
                }
            }
            "down" if event.keystroke.modifiers.alt => {
                self.open = true;
                self.highlighted = Some(0);
                cx.notify();
            }
            "down" => {
                let next = self.highlighted.map_or(0, |h| (h + 1).min(last));
                if self.open {
                    self.highlighted = Some(next);
                    cx.notify();
                } else {
                    self.highlighted = Some(next);
                    self.choose(next, window, cx);
                }
            }
            "up" => {
                let next = self.highlighted.map_or(0, |h| h.saturating_sub(1));
                self.highlighted = Some(next);
                if self.open {
                    cx.notify();
                } else {
                    self.choose(next, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for EditableComboBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let enabled = self.enabled;
        let focused = self.field.focus_handle(cx).contains_focused(window, cx);
        let border = field_border(&roles, enabled, focused || self.open);
        let hover_border = colour_to_rgba(roles.text());
        let chevron_colour = if enabled {
            roles.muted()
        } else {
            roles.disabled()
        }
        .to_hsla();
        let entity = cx.entity();
        let hover = colour_to_rgba(roles.hover());
        let mut root = div()
            .id("qt-editable-combo")
            .relative()
            .h(px(CONTROL_HEIGHT))
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(border)
            .when(enabled && !focused && !self.open, |d| {
                d.hover(move |s| s.border_color(hover_border))
            })
            .bg(colour_to_rgba(roles.field()))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                canvas(
                    move |bounds, _, cx| entity.update(cx, |this, _| this.bounds = Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .pl(px(8.0))
                    .pr(px(4.0))
                    .child(self.field.clone()),
            )
            .child(
                div()
                    .id("qt-editable-combo-arrow")
                    .w(px(26.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_l_1()
                    .border_color(border)
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open = !this.open && !this.items.is_empty();
                                    this.highlighted = None;
                                    cx.notify();
                                }),
                            )
                    })
                    .child(chevron(chevron_colour, 10.0, 5.0, false)),
            );
        if self.open
            && let Some(bounds) = self.bounds
        {
            let select = colour_to_rgba(roles.select());
            let rows = self.items.iter().cloned().enumerate().map(|(index, text)| {
                div()
                    .id(("qt-editable-combo-item", index))
                    .h(px(24.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .when(self.highlighted == Some(index), |d| d.bg(select))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.highlighted != Some(index) {
                            this.highlighted = Some(index);
                            cx.notify();
                        }
                    }))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.choose(index, window, cx)),
                    )
                    .child(text)
            });
            root = root.child(deferred(
                anchored()
                    .position(point(bounds.left(), bounds.bottom()))
                    .snap_to_window_with_margin(px(4.0))
                    .child(
                        div()
                            .id("qt-editable-combo-popup")
                            .occlude()
                            .w(bounds.size.width)
                            .max_h(px(24.0 * 12.0 + 8.0))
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
                            .children(rows),
                    ),
            ));
        }
        root
    }
}
