use gpui::{
    App, ClickEvent, ElementId, IntoElement, SharedString, Window, div, prelude::*, px, svg,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

pub const TOOL_BUTTON_ICON: f32 = 16.0;
pub const TOOL_BUTTON_PADDING: f32 = 4.0;
pub const TOOL_BUTTON_SIZE: f32 = TOOL_BUTTON_ICON + 2.0 * TOOL_BUTTON_PADDING;

/// qt-final's IconToolButton: a 16 px icon with 4 px padding, optionally checkable.
pub fn icon_tool_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    label: SharedString,
    checked: Option<bool>,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let roles = active_theme(cx).roles;
    let icon_colour = colour_to_rgba(if enabled { roles.text() } else { roles.muted() });
    let hover = colour_to_rgba(roles.raised());
    let checked_bg = colour_to_rgba(roles.select());
    let is_checked = checked == Some(true);
    let mut button = div()
        .id(id)
        .size(px(TOOL_BUTTON_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .when(is_checked, |b| b.bg(checked_bg))
        .child(
            svg()
                .path(format!("hikari/icons/{icon_role}.svg"))
                .size(px(TOOL_BUTTON_ICON))
                .text_color(icon_colour),
        );
    button = match checked {
        Some(checked) => button.a11y_checkbox(label, checked),
        None => button.a11y_button(label),
    };
    if enabled {
        button = button
            .cursor_pointer()
            .hover(|b| b.bg(hover))
            .on_click(on_click);
    }
    button
}
