use gpui::{
    AnyElement, App, Div, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, accesskit, div,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px,
};
use hikari_shell::controls::{
    ControlColours, control_focus, darker, lighter, rgba, row_focus_frame, tab_focused,
};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{Colour, IconBridge, ThemeMetrics};

pub(crate) const ICON_PX: f32 = 16.0;
const FUSION_TOP_SHADOW: Colour = Colour::from_rgba(0, 0, 0, 18);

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
        .flex_row()
        .items_center()
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(colours.hover)))
        .when(tab_focused(&focus, window, cx), |row| {
            row.child(row_focus_frame(&colours))
        });
    (row, focus)
}

/// Fusion's `ProgressBar`, which qt-final left as it is. `ProgressBar` in the shared controls is
/// qt-final's own flat one.
pub(crate) fn fusion_progress_bar(
    name: impl Into<SharedString>,
    done: usize,
    total: usize,
    cx: &App,
) -> impl IntoElement {
    let roles = active_theme(cx).roles;
    let accent = roles.accent();
    let fraction = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
    let part = || div().absolute().top_0().rounded(px(2.0)).border_1();
    div()
        .id("progress")
        .role(accesskit::Role::ProgressIndicator)
        .aria_label(name)
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(1.0)
        .aria_numeric_value(f64::from(fraction))
        .relative()
        .w_full()
        .h(px(24.0))
        .child(
            part()
                .size_full()
                .bg(colour_to_rgba(roles.field()))
                .border_color(rgba(darker(roles.panel(), 1.4)))
                .child(div().w_full().h(px(1.0)).bg(rgba(FUSION_TOP_SHADOW))),
        )
        .when(fraction > 0.0, |bar| {
            bar.child(
                part()
                    .h_full()
                    .w(gpui::relative(fraction))
                    .border_color(rgba(darker(accent, 1.4)))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(rgba(lighter(accent, 1.2)), 0.0),
                        linear_color_stop(rgba(accent), 1.0),
                    )),
            )
        })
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
        .child(div().flex().flex_row().gap(px(6.0)).children(actions))
}

pub(crate) fn hairline(cx: &App) -> Div {
    div()
        .w_full()
        .h(px(1.0))
        .flex_shrink_0()
        .bg(colour_to_rgba(active_theme(cx).roles.line()))
}
