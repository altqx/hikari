use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Render, ScrollEvent, Styled as _, Subscription, Window, div,
    prelude::*, px,
};
use hikari_shell::{active_theme, colour_to_rgba};

use super::{CONTROL_HEIGHT, RADIUS, TextField, TextFieldEvent, chevron, field_border};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpinBoxEvent {
    ValueModified(i64),
}

pub struct SpinBox {
    field: Entity<TextField>,
    value: i64,
    min: i64,
    max: i64,
    enabled: bool,
    _sub: Subscription,
}

impl EventEmitter<SpinBoxEvent> for SpinBox {}

impl Focusable for SpinBox {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl SpinBox {
    pub fn new(value: i64, min: i64, max: i64, cx: &mut Context<Self>) -> Self {
        let value = value.clamp(min, max);
        let field = cx.new(|cx| {
            TextField::new(cx)
                .with_text(value.to_string())
                .centred()
                .bare()
                .digits_only()
        });
        let sub = cx.subscribe(&field, |this, _, event: &TextFieldEvent, cx| {
            if *event == TextFieldEvent::Edited {
                this.commit_text(cx);
            }
        });
        Self {
            field,
            value,
            min,
            max,
            enabled: true,
            _sub: sub,
        }
    }

    pub fn accessible_name(self, name: &str, cx: &mut Context<Self>) -> Self {
        let name = name.to_owned();
        self.field.update(cx, |f, _| f.set_accessible_name(name));
        self
    }

    pub fn value(&self) -> i64 {
        self.value
    }

    pub fn set_value(&mut self, value: i64, cx: &mut Context<Self>) {
        self.value = value.clamp(self.min, self.max);
        let text = self.value.to_string();
        self.field.update(cx, |f, cx| f.set_text(text, cx));
        cx.notify();
    }

    pub fn set_range(&mut self, min: i64, max: i64, cx: &mut Context<Self>) {
        self.min = min;
        self.max = max;
        let value = self.value;
        self.set_value(value, cx);
    }

    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.enabled = enabled;
        self.field.update(cx, |f, cx| f.set_enabled(enabled, cx));
        cx.notify();
    }

    fn commit_text(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().to_owned();
        let digits: String = text
            .chars()
            .enumerate()
            .filter(|(i, c)| c.is_ascii_digit() || (*i == 0 && *c == '-'))
            .map(|(_, c)| c)
            .collect();
        if let Ok(n) = digits.parse::<i64>() {
            let clamped = n.clamp(self.min, self.max);
            if clamped != self.value {
                self.value = clamped;
                cx.emit(SpinBoxEvent::ValueModified(clamped));
            }
        }
        cx.notify();
    }

    fn fix_text(&mut self, cx: &mut Context<Self>) {
        let text = self.value.to_string();
        if self.field.read(cx).text() != text {
            self.field.update(cx, |f, cx| f.set_text(text, cx));
        }
    }

    pub fn step(&mut self, delta: i64, cx: &mut Context<Self>) {
        if !self.enabled {
            return;
        }
        let next = (self.value + delta).clamp(self.min, self.max);
        if next != self.value {
            self.value = next;
            self.fix_text(cx);
            cx.emit(SpinBoxEvent::ValueModified(next));
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = match event.keystroke.key.as_str() {
            "up" => 1,
            "down" => -1,
            "pageup" => 10,
            "pagedown" => -10,
            _ => return,
        };
        self.step(delta, cx);
        cx.stop_propagation();
    }
}

fn arrow(id: &'static str, up: bool, cx: &mut Context<SpinBox>) -> impl IntoElement + use<> {
    let roles = active_theme(cx).roles;
    let muted = roles.muted().to_hsla();
    let hover = colour_to_rgba(roles.hover());
    let pressed = colour_to_rgba(roles.pressed());
    div()
        .id(id)
        .w(px(12.0))
        .h(px(10.0))
        .rounded(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| this.step(if up { 1 } else { -1 }, cx)))
        .child(chevron(muted, 8.0, 4.0, up))
}

impl Render for SpinBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let focused = self.field.focus_handle(cx).contains_focused(window, cx);
        if !focused {
            self.fix_text(cx);
        }
        let border = field_border(&roles, self.enabled, focused);
        let hover_border = colour_to_rgba(roles.text());
        let enabled = self.enabled;
        div()
            .id("qt-spin-box")
            .relative()
            .h(px(CONTROL_HEIGHT))
            .w_full()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(border)
            .when(enabled && !focused, |d| {
                d.hover(move |s| s.border_color(hover_border))
            })
            .bg(colour_to_rgba(roles.field()))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let dy = event.delta.pixel_delta(window.line_height()).y;
                if dy > px(0.0) {
                    this.step(1, cx);
                } else if dy < px(0.0) {
                    this.step(-1, cx);
                }
            }))
            .pl(px(8.0))
            .pr(px(20.0))
            .flex()
            .items_center()
            .child(self.field.clone())
            .when(enabled, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(3.0))
                        .top(px(1.0))
                        .flex()
                        .flex_col()
                        .child(arrow("spin-up", true, cx))
                        .child(arrow("spin-down", false, cx)),
                )
            })
    }
}
