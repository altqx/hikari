use gpui::{
    AnyView, App, AppContext as _, Context, Div, Img, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use hikari_theme::{Colour, IconBridge, ResolvedTheme, ThemeMetrics};

use crate::I18nHandle;
use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Qt's `TypeRoles.bodySize`: the reference size every other typography role scales from.
pub const BODY_TEXT_SIZE: f32 = 13.0;
const BODY_POINT_SIZE: f32 = 10.0;

/// Qt's `TypeRoles.sized` on the 10 pt application font: `reference` scaled from the 13 body, at least 8 pt.
pub fn type_role_size(reference: f32) -> Pixels {
    let points = (BODY_POINT_SIZE * reference / BODY_TEXT_SIZE).max(8.0);
    px(points * 96.0 / 72.0)
}

/// Tints the bundled icon `role` like Qt's `Icon` item, mirrored in right-to-left layouts when the icon asks for it.
pub fn icon(
    role: &str,
    size: f32,
    colour: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> Option<Img> {
    let rtl = cx
        .try_global::<I18nHandle>()
        .is_some_and(|h| h.0.read(cx).right_to_left());
    IconBridge::try_global(cx)?.icon_element(role, px(size), colour, accent, rtl, window)
}

pub fn normal_icon(role: &str, size: f32, window: &Window, cx: &App) -> Option<Img> {
    let roles = active_theme(cx).roles;
    icon(role, size, roles.text(), roles.accent(), window, cx)
}

struct TextTooltip {
    text: SharedString,
}

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .max_w(px(420.0))
            .px(px(6.0))
            .py(px(3.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .text_color(colour_to_rgba(roles.text()))
            .text_size(type_role_size(12.0))
            .child(self.text.clone())
    }
}

/// Builds a themed text tooltip for `.tooltip(...)`.
pub fn text_tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_window, cx| {
        let text = text.clone();
        cx.new(|_| TextTooltip { text }).into()
    }
}

const STATE_GROUP: &str = "hk-state-overlay";

/// Qt's `StateOverlay`: the translucent hover or pressed fill drawn over a control's own fill.
fn state_overlay(hover: gpui::Rgba, pressed: gpui::Rgba, radius: Pixels) -> Stateful<Div> {
    div()
        .id("state-overlay")
        .absolute()
        .inset_0()
        .rounded(radius)
        .group_hover(STATE_GROUP, move |s| s.bg(hover))
        .group_active(STATE_GROUP, move |s| s.bg(pressed))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToolButtonState {
    pub checked: bool,
    pub enabled: bool,
    pub keyboard_current: bool,
}

/// The hover, pressed and checked fill of Qt's themed `ToolButton` (24 px, radius 4, checked = select).
pub fn tool_button_frame(
    id: impl Into<gpui::ElementId>,
    state: ToolButtonState,
    theme: &ResolvedTheme,
) -> Stateful<Div> {
    let roles = theme.roles;
    let high_contrast = theme.theme_type.is_high_contrast();
    let radius = px(ThemeMetrics::RADIUS);
    div()
        .id(id)
        .group(STATE_GROUP)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(radius)
        .when(state.checked && state.enabled, |d| {
            d.bg(colour_to_rgba(roles.select()))
        })
        .when(high_contrast && state.enabled && state.checked, |d| {
            d.border_1().border_color(colour_to_rgba(roles.accent()))
        })
        .when(state.keyboard_current, |d| {
            d.border_1().border_color(colour_to_rgba(roles.focus()))
        })
        .when(state.enabled, |d| {
            d.child(state_overlay(
                colour_to_rgba(roles.hover()),
                colour_to_rgba(roles.pressed()),
                radius,
            ))
        })
}

/// Qt's `IconToolButton`: a 16 px icon with 4 px padding in a themed tool button.
pub fn icon_tool_button(
    id: impl Into<gpui::ElementId>,
    role: &str,
    state: ToolButtonState,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let theme = active_theme(cx);
    let (colour, accent) = if state.enabled {
        (theme.roles.text(), theme.roles.accent())
    } else {
        (theme.roles.disabled(), theme.roles.disabled())
    };
    tool_button_frame(id, state, &theme)
        .size(px(ThemeMetrics::CONTROL_HEIGHT))
        .children(icon(role, 16.0, colour, accent, window, cx))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushButtonKind {
    Normal,
    Flat,
    Primary,
}

/// Qt's themed `Button` (24 px, 12 px side padding) in its normal, flat and primary (`highlighted`) looks.
pub fn push_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    kind: PushButtonKind,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let radius = px(ThemeMetrics::RADIUS);
    let ink = match (kind, enabled) {
        (_, false) => roles.disabled(),
        (PushButtonKind::Primary, true) => roles.on_accent(),
        _ => roles.text(),
    };
    let fill = match (kind, enabled) {
        (PushButtonKind::Normal, true) => Some(roles.raised()),
        (PushButtonKind::Primary, true) => Some(roles.accent()),
        _ => None,
    };
    let border = match (kind, enabled) {
        (PushButtonKind::Flat, _) => None,
        (_, false) => Some(roles.disabled()),
        (PushButtonKind::Primary, true) => Some(roles.accent()),
        (PushButtonKind::Normal, true) => Some(roles.control()),
    };
    let (hover, pressed) = if kind == PushButtonKind::Primary {
        (roles.text().with_alpha(31), roles.text().with_alpha(51))
    } else {
        (roles.hover(), roles.pressed())
    };
    div()
        .id(id)
        .group(STATE_GROUP)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .when(kind != PushButtonKind::Flat, |d| d.min_w(px(80.0)))
        .px(px(12.0))
        .rounded(radius)
        .text_color(colour_to_rgba(ink))
        .when(kind == PushButtonKind::Primary && enabled, |d| {
            d.font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .when_some(fill, |d, fill| d.bg(colour_to_rgba(fill)))
        .when_some(border, |d, border| {
            d.border_1().border_color(colour_to_rgba(border))
        })
        .when(enabled, |d| {
            d.cursor_pointer().child(state_overlay(
                colour_to_rgba(hover),
                colour_to_rgba(pressed),
                radius,
            ))
        })
        .child(div().relative().child(label.into()))
}
