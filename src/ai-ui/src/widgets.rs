use std::sync::Arc;

use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, FontFeatures, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use hikari_shell::controls::{
    ControlColours, ScrollBar, control_focus, rgba, row_focus_frame, scroll_area, tab_focused,
};
use hikari_shell::{LocaleDirectionExt as _, active_theme, colour_to_rgba, program_direction};
use hikari_theme::{Colour, IconBridge, ThemeMetrics};

pub(crate) const ICON_PX: f32 = 16.0;

pub(crate) fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// Shows at most `max_height` of its content and scrolls to the rest.
#[derive(IntoElement)]
pub(crate) struct ScrollBox {
    pub(crate) id: ElementId,
    pub(crate) max_height: f32,
    pub(crate) content: AnyElement,
}

impl RenderOnce for ScrollBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = window
            .use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let bar = ElementId::from((self.id.clone(), "bar"));
        scroll_area(
            div().w_full(),
            div()
                .id(self.id)
                .w_full()
                .max_h(px(self.max_height))
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .child(self.content),
            ScrollBar::vertical(bar, &scroll).always_on(),
        )
    }
}

pub(crate) fn icon(
    role: &str,
    size: f32,
    colour: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> AnyElement {
    IconBridge::try_global(cx)
        .and_then(|b| b.icon_element(role, px(size), colour, accent, false, window))
        .map_or_else(
            || {
                div()
                    .w(px(size))
                    .h(px(size))
                    .flex_shrink_0()
                    .into_any_element()
            },
            IntoElement::into_any_element,
        )
}

pub(crate) fn themed_icon(role: &str, size: f32, window: &Window, cx: &App) -> AnyElement {
    let roles = active_theme(cx).roles;
    icon(role, size, roles.text(), roles.accent(), window, cx)
}

/// `ItemDelegate`: a row that Tab reaches and that a click, Space or Enter activates.
pub(crate) fn item_row(
    id: SharedString,
    name: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, FocusHandle) {
    let colours = ControlColours::active(cx);
    let focus = control_focus(&id.clone().into(), None, true, window, cx);
    let row = div()
        .id(id)
        .role(accesskit::Role::ListItem)
        .aria_label(name)
        .track_focus(&focus)
        .relative()
        .w_full()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(colours.hover)))
        .when(tab_focused(&focus, window, cx), |row| {
            row.child(row_focus_frame(&colours))
        });
    (row, focus)
}

/// A `Question` pane: raised fill, warning border, wrapped text over a row of buttons.
pub(crate) fn question(text: SharedString, actions: Vec<AnyElement>, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .w_full()
        .p(px(6.0))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(roles.warning()))
        .rounded(px(ThemeMetrics::RADIUS))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().w_full().child(text))
        .child(
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .gap(px(6.0))
                .children(actions),
        )
}

pub(crate) fn hairline(cx: &App) -> Div {
    div()
        .w_full()
        .h(px(1.0))
        .flex_shrink_0()
        .bg(colour_to_rgba(active_theme(cx).roles.line()))
}
