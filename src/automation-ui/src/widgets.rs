use gpui::{
    AnyElement, App, ClickEvent, ElementId, Hsla, Pixels, SharedString, Window, div, prelude::*, px,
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
