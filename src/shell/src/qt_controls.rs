use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, IntoElement, SharedString, Stateful, Window,
    anchored, deferred, div, point, prelude::*, px,
};
use hikari_theme::{Colour, IconBridge, ResolvedTheme, ThemeMetrics};

use crate::i18n_layout::program_direction;
use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Darkens like `QColor::darker(factor * 100)`: HSV value divided by `factor`.
pub fn qt_darker(colour: Colour, factor: f32) -> Colour {
    let (r, g, b) = (
        f32::from(colour.r()) / 255.0,
        f32::from(colour.g()) / 255.0,
        f32::from(colour.b()) / 255.0,
    );
    let max = r.max(g).max(b);
    if max <= 0.0 || factor <= 0.0 {
        return colour;
    }
    let scale = (max / factor).clamp(0.0, 1.0) / max;
    let channel = |c: f32| ((c * scale) * 255.0).round().clamp(0.0, 255.0) as u8;
    Colour::from_rgba(channel(r), channel(g), channel(b), colour.a())
}

fn accent_shades(theme: &ResolvedTheme) -> (Colour, Colour) {
    let dark = theme.theme_type.is_dark();
    let accent = theme.roles.accent();
    (
        qt_darker(accent, if dark { 1.1 } else { 1.15 }),
        qt_darker(accent, if dark { 1.25 } else { 1.35 }),
    )
}

/// Qt `PrimaryButton`: accent fill, DemiBold label, 24 px tall, 80 px minimum width.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    primary_frame(id, enabled, cx)
        .min_w(px(80.0))
        .px(px(12.0))
        .child(label.into())
}

fn primary_frame(id: impl Into<ElementId>, enabled: bool, cx: &App) -> Stateful<Div> {
    let theme = active_theme(cx);
    let roles = theme.roles;
    let (hover, pressed) = accent_shades(&theme);
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .rounded(px(ThemeMetrics::RADIUS))
        .font_weight(FontWeight::SEMIBOLD);
    if enabled {
        base.bg(colour_to_rgba(roles.accent()))
            .text_color(colour_to_rgba(roles.on_accent()))
            .cursor_pointer()
            .hover(move |s| s.bg(colour_to_rgba(hover)))
            .active(move |s| s.bg(colour_to_rgba(pressed)))
    } else {
        base.border_1()
            .border_color(colour_to_rgba(roles.line()))
            .text_color(colour_to_rgba(roles.disabled()))
    }
}

/// Qt style `Button`: raised fill, 1 px control border, hover overlay.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    button_frame(id, enabled, cx)
        .min_w(px(80.0))
        .px(px(12.0))
        .child(label.into())
}

/// Qt `IconTextButton`: a style `Button` (accent `PrimaryButton` when `highlighted`) with a 16 px icon before the label.
pub fn icon_text_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    label: impl Into<SharedString>,
    highlighted: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let frame = if highlighted {
        primary_frame(id, true, cx)
    } else {
        button_frame(id, true, cx)
    };
    frame
        .min_w(px(80.0))
        .px(px(12.0))
        .gap(px(6.0))
        .child(icon(icon_role, 16.0, true, window, cx))
        .child(label.into())
}

/// Qt `DangerButton`: raised fill with a danger border and label, tinted danger on hover and press.
pub fn danger_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let danger = roles.danger();
    let tint = |alpha: f32| {
        colour_to_rgba(Colour::from_rgba(
            danger.r(),
            danger.g(),
            danger.b(),
            (alpha * 255.0).round() as u8,
        ))
    };
    let (hover, pressed) = (tint(0.12), tint(0.24));
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(80.0))
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(12.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(colour_to_rgba(danger))
        .bg(colour_to_rgba(roles.raised()))
        .text_color(colour_to_rgba(danger))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(label.into())
}

/// Qt flat `Button`: no fill or border until hovered or pressed.
pub fn flat_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let hover = colour_to_rgba(roles.hover());
    let pressed = colour_to_rgba(roles.pressed());
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(12.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .text_color(colour_to_rgba(roles.text()))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(label.into())
}

fn button_frame(id: impl Into<ElementId>, enabled: bool, cx: &App) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let hover = colour_to_rgba(roles.hover().composite(roles.raised()));
    let pressed = colour_to_rgba(roles.pressed().composite(roles.raised()));
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1();
    if enabled {
        base.bg(colour_to_rgba(roles.raised()))
            .border_color(colour_to_rgba(roles.control()))
            .text_color(colour_to_rgba(roles.text()))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
    } else {
        base.border_color(colour_to_rgba(roles.disabled()))
            .text_color(colour_to_rgba(roles.disabled()))
    }
}

/// Qt `IconButton`: a style `Button` showing one 16 px icon with 6 px padding.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    button_frame(id, enabled, cx)
        .size(px(28.0))
        .child(icon(icon_role, 16.0, enabled, window, cx))
}

/// Qt style `ToolButton`: borderless 24 px square, select fill when checked, hover overlay.
pub fn tool_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    checked: bool,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let hover = colour_to_rgba(roles.hover());
    let pressed = colour_to_rgba(roles.pressed());
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .when(checked && enabled, |d| d.bg(colour_to_rgba(roles.select())))
        .child(icon(icon_role, 16.0, enabled, window, cx));
    if enabled {
        base.cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
    } else {
        base
    }
}

/// Centres `dialog` over the whole window and blocks input behind it, like a Qt window-modal message box.
pub fn window_modal(window: &Window, dialog: impl IntoElement) -> AnyElement {
    let size = window.viewport_size();
    deferred(
        anchored().position(point(px(0.0), px(0.0))).child(
            div()
                .id("windowModal")
                .occlude()
                .child(crate::covers_web_views())
                .w(size.width)
                .h(size.height)
                .flex()
                .items_center()
                .justify_center()
                .child(dialog),
        ),
    )
    .with_priority(2)
    .into_any_element()
}

/// Themed icon for `role` at `size` logical pixels, in the normal or disabled tint.
pub fn icon(role: &str, size: f32, enabled: bool, window: &Window, cx: &App) -> AnyElement {
    let roles = active_theme(cx).roles;
    let (ink, accent) = if enabled {
        (roles.text(), roles.accent())
    } else {
        (roles.disabled(), roles.disabled())
    };
    tinted_icon(role, size, ink, accent, window, cx)
}

/// Icon for `role` drawn with explicit ink and accent colours, or an empty box of the same size.
pub fn tinted_icon(
    role: &str,
    size: f32,
    ink: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let rtl = program_direction(cx).is_rtl();
    IconBridge::try_global(cx)
        .and_then(|bridge| bridge.icon_element(role, px(size), ink, accent, rtl, window))
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size)).flex_none().into_any_element())
}
