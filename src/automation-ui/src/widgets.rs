use gpui::{AnyElement, App, Pixels, Window, div, prelude::*, px};
use hikari_shell::active_theme;
use hikari_theme::{Colour, IconBridge};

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
