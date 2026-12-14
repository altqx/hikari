use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    Rgba, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{Colour, IconBridge};

pub const BUTTON_SIZE: f32 = 24.0;
pub const CHEVRON_WIDTH: f32 = 16.0;
pub const GROUP_GAP: f32 = 6.0;
pub const ROW_HEIGHT: f32 = 28.0;
pub const ROW_SPACING: f32 = 2.0;

#[derive(Clone, Copy)]
pub struct Ink {
    pub text: Colour,
    pub accent: Colour,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub select: Rgba,
    pub line: Rgba,
    pub field: Rgba,
}

impl Ink {
    pub fn from_app(cx: &App) -> Self {
        let roles = active_theme(cx).roles;
        Self {
            text: roles.text(),
            accent: roles.accent(),
            hover: colour_to_rgba(roles.hover()),
            pressed: colour_to_rgba(roles.pressed()),
            select: colour_to_rgba(roles.select()),
            line: colour_to_rgba(roles.line()),
            field: colour_to_rgba(roles.field()),
        }
    }
}

pub fn icon(
    role: &str,
    colour: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    IconBridge::try_global(cx)?
        .icon_element(role, px(16.0), colour, accent, false, window)
        .map(IntoElement::into_any_element)
}

/// Qt `AudioButton`: 24 px tool button with a 16 px icon; `select` fill when checked.
pub fn button(
    id: impl Into<ElementId>,
    role: &str,
    tip: SharedString,
    checked: bool,
    ink: &Ink,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let (hover, pressed) = (ink.hover, ink.pressed);
    let mut el = div()
        .id(id)
        .flex_shrink_0()
        .size(px(BUTTON_SIZE))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .children(icon(role, ink.text, ink.accent, window, cx));
    if checked {
        el = el.bg(ink.select);
    }
    el.a11y_button(tip)
}

/// The narrow chevron half of a Qt `AudioSplitButton`.
pub fn chevron(
    id: impl Into<ElementId>,
    tip: SharedString,
    ink: &Ink,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let (hover, pressed) = (ink.hover, ink.pressed);
    div()
        .id(id)
        .flex_shrink_0()
        .w(px(CHEVRON_WIDTH))
        .h(px(BUTTON_SIZE))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .children(
            IconBridge::try_global(cx)
                .and_then(|b| {
                    b.icon_element(
                        "chevron-down",
                        px(10.0),
                        ink.text,
                        ink.accent,
                        false,
                        window,
                    )
                })
                .map(IntoElement::into_any_element),
        )
        .a11y_button(tip)
}

/// Qt `AudioSwitch`: a 1 px `line` frame around flush segments.
pub fn switch_frame(ink: &Ink) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .p(px(1.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(ink.line)
        .overflow_hidden()
}

/// Qt `AudioSegment`: a square segment, `select` fill when checked, 1 px divider on its left.
pub fn segment(
    id: impl Into<ElementId>,
    role: &str,
    tip: SharedString,
    checked: bool,
    divider: bool,
    ink: &Ink,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let hover = ink.hover;
    let mut el = div()
        .id(id)
        .flex_shrink_0()
        .size(px(BUTTON_SIZE - 2.0))
        .flex()
        .items_center()
        .justify_center()
        .children(icon(role, ink.text, ink.accent, window, cx));
    if checked {
        el = el.bg(ink.select);
    } else {
        el = el.hover(move |s| s.bg(hover));
    }
    if divider {
        el = el.border_l_1().border_color(ink.line);
    }
    el.a11y_checkbox(tip, checked)
}

pub fn gap() -> Div {
    div().flex_shrink_0().w(px(GROUP_GAP))
}
