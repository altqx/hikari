use gpui::{AnyElement, App, ElementId, Pixels, Window, div, prelude::*, px};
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
