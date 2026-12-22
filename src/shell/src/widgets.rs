use gpui::{
    AnyView, App, AppContext as _, Context, Div, Img, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use hikari_theme::{Colour, IconBridge, ResolvedTheme, ThemeMetrics};

use crate::I18nHandle;
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::menu_hosts::context_menu_for;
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

fn row_direction(cx: &App) -> crate::LayoutDirection {
    cx.try_global::<I18nHandle>()
        .map_or(crate::LayoutDirection::Ltr, |h| h.0.read(cx).direction())
}

pub fn normal_icon(role: &str, size: f32, window: &Window, cx: &App) -> Option<Img> {
    let roles = active_theme(cx).roles;
    icon(role, size, roles.text(), roles.accent(), window, cx)
}

struct TextTooltip {
    text: SharedString,
}

impl Render for TextTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let covered_by_menu = context_menu_for(window.window_handle().window_id(), cx)
            .is_some_and(|menu| menu.read(cx).is_open());
        // gpui still shows a tooltip that was waiting for its delay when the menu opened.
        if covered_by_menu {
            return div();
        }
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
    button_frame(id, kind, enabled, cx).child(div().relative().child(label.into()))
}

/// Qt's `IconTextButton`: a themed `Button` with a 16 px icon before its text.
pub fn icon_text_button(
    id: impl Into<gpui::ElementId>,
    role: &str,
    label: impl Into<SharedString>,
    kind: PushButtonKind,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let (colour, accent) = if enabled {
        (roles.text(), roles.accent())
    } else {
        (roles.disabled(), roles.disabled())
    };
    button_frame(id, kind, enabled, cx)
        .flex_row_for(row_direction(cx))
        .gap(px(6.0))
        .children(
            icon(role, 16.0, colour, accent, window, cx)
                .map(|img| div().relative().flex_none().child(img)),
        )
        .child(div().relative().child(label.into()))
}

fn button_frame(
    id: impl Into<gpui::ElementId>,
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
}

/// Qt's themed `CheckBox`: a 14 px box and its label in a 24 px row; the caller adds `on_click`.
pub fn check_box(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let fill = if checked && enabled {
        roles.accent()
    } else {
        roles.field()
    };
    let border = if !enabled {
        roles.disabled()
    } else if checked {
        roles.accent()
    } else {
        roles.control()
    };
    let (mark, ink) = if enabled {
        (roles.on_accent(), roles.text())
    } else {
        (roles.disabled(), roles.disabled())
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .flex_row_for(row_direction(cx))
        .gap(px(8.0))
        .h(px(24.0))
        .when(!row_direction(cx).is_rtl(), |d| d.pl(px(6.0)))
        .when(row_direction(cx).is_rtl(), |d| d.pr(px(6.0)))
        .when(enabled, |d| d.cursor_pointer())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(14.0))
                .rounded(px(3.0))
                .bg(colour_to_rgba(fill))
                .border_1()
                .border_color(colour_to_rgba(border))
                .text_size(px(11.0))
                .text_color(colour_to_rgba(mark))
                .when(checked, |d| d.child("✓")),
        )
        .child(div().text_color(colour_to_rgba(ink)).child(label.into()))
}

/// A one-line text field look (Qt's themed `TextField`): placeholder in muted ink, accent border
/// and a caret while focused. Pair it with [`line_edit_key`] in the owner's key handler.
pub fn line_field(
    id: impl Into<gpui::ElementId>,
    focus: &gpui::FocusHandle,
    text: &str,
    placeholder: impl Into<SharedString>,
    width: f32,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let focused = focus.is_focused(window);
    let empty = text.is_empty();
    div()
        .id(id)
        .track_focus(focus)
        .flex()
        .flex_row_for(row_direction(cx))
        .flex_none()
        .items_center()
        .w(px(width))
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(8.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(roles.field()))
        .border_1()
        .border_color(colour_to_rgba(if focused {
            roles.accent()
        } else {
            roles.control()
        }))
        .cursor_text()
        .child(
            div()
                .truncate()
                .text_color(colour_to_rgba(if empty {
                    roles.muted()
                } else {
                    roles.text()
                }))
                .child(if empty {
                    placeholder.into()
                } else {
                    SharedString::from(text.to_owned())
                }),
        )
        .when(focused, |d| {
            d.child(
                div()
                    .flex_none()
                    .w(px(1.0))
                    .h(px(16.0))
                    .bg(colour_to_rgba(roles.text())),
            )
        })
}

/// Applies typing and Backspace to `text`; returns whether the key edited it.
pub fn line_edit_key(text: &mut String, event: &gpui::KeyDownEvent) -> bool {
    let keys = &event.keystroke;
    if keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform {
        return false;
    }
    if keys.key == "backspace" {
        return text.pop().is_some();
    }
    match keys.key_char.as_deref() {
        Some(typed) if !typed.chars().any(char::is_control) => {
            text.push_str(typed);
            true
        }
        _ => false,
    }
}

/// Qt's `LinkButton`: accent text after a 14 px accent icon, underlined on hover.
pub fn link_button(
    id: impl Into<gpui::ElementId>,
    role: &str,
    text: impl Into<SharedString>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let accent = active_theme(cx).roles.accent();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .flex_row_for(row_direction(cx))
        .gap(px(6.0))
        .p(px(2.0))
        .cursor_pointer()
        .text_color(colour_to_rgba(accent))
        .hover(|s| s.underline())
        .children(icon(role, 14.0, accent, accent, window, cx))
        .child(text.into())
}

/// Qt's `SegmentedButtons`: equal cells in one bordered control, the current one filled with
/// the selection colour, underlined in accent and set in demibold.
pub fn segmented_buttons(
    id: impl Into<gpui::ElementId>,
    labels: &[String],
    current: usize,
    cell_width: f32,
    on_activate: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let corner = px((ThemeMetrics::RADIUS - 1.0).max(0.0));
    let rtl = row_direction(cx).is_rtl();
    let (first, last) = if rtl {
        (labels.len().saturating_sub(1), 0)
    } else {
        (0, labels.len().saturating_sub(1))
    };
    let cells = labels.iter().enumerate().map(|(index, label)| {
        let checked = index == current;
        let on_activate = on_activate.clone();
        div()
            .id(index)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(px(cell_width))
            .h_full()
            .px(px(10.0))
            .when(index == first, |d| d.rounded_l(corner))
            .when(index == last, |d| d.rounded_r(corner))
            .when(index != first, |d| {
                d.border_l_1().border_color(colour_to_rgba(roles.control()))
            })
            .when(checked, |d| d.bg(colour_to_rgba(roles.select())))
            .when(!checked, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(colour_to_rgba(roles.raised().with_alpha(153))))
                    .active(move |s| s.bg(colour_to_rgba(roles.raised())))
                    .on_click(move |_, window, cx| on_activate(index, window, cx))
            })
            .when(checked, |d| {
                d.font_weight(gpui::FontWeight::SEMIBOLD).child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.0))
                        .bg(colour_to_rgba(roles.accent())),
                )
            })
            .child(div().truncate().child(label.clone()))
    });
    div()
        .id(id)
        .flex()
        .flex_row_for(row_direction(cx))
        .flex_none()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(colour_to_rgba(roles.control()))
        .text_color(colour_to_rgba(roles.text()))
        .children(cells)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineBarSeverity {
    #[default]
    Info,
    Warning,
    Error,
    /// Qt's plain `Pane` notice (the layout notice): no icon, fill or lines.
    Plain,
}

pub type OnBarClose = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

/// What one [`inline_bar`] shows; `on_close` is `None` when the bar is not closable.
pub struct InlineBarParts<'a> {
    pub severity: InlineBarSeverity,
    pub icon_role: Option<&'a str>,
    pub text: SharedString,
    pub actions: Vec<gpui::AnyElement>,
    pub on_close: Option<OnBarClose>,
}

/// Qt's `InlineBar`: a raised strip between two lines with a severity icon, wrapping text,
/// action buttons and an optional close button.
pub fn inline_bar(
    id: impl Into<gpui::ElementId>,
    parts: InlineBarParts<'_>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let InlineBarParts {
        severity,
        icon_role,
        text,
        actions,
        on_close,
    } = parts;
    let roles = active_theme(cx).roles;
    let plain = severity == InlineBarSeverity::Plain;
    let role = icon_role.unwrap_or(match severity {
        InlineBarSeverity::Info | InlineBarSeverity::Plain => "notice-info",
        InlineBarSeverity::Warning => "notice-warning",
        InlineBarSeverity::Error => "notice-error",
    });
    let (colour, accent) = match (icon_role, severity) {
        (None, InlineBarSeverity::Warning) => (roles.warning(), roles.warning()),
        (None, InlineBarSeverity::Error) => (roles.danger(), roles.danger()),
        _ => (roles.text(), roles.accent()),
    };
    let close_label = cx
        .try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).get("main-window-close").into_owned())
        .unwrap_or_default();
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .flex_row_for(row_direction(cx))
        .px(px(6.0))
        .py(px(if plain { 6.0 } else { 5.0 }))
        .when(!plain && !row_direction(cx).is_rtl(), |d| d.pl(px(10.0)))
        .when(!plain && row_direction(cx).is_rtl(), |d| d.pr(px(10.0)))
        .when(!plain, |d| {
            d.bg(colour_to_rgba(roles.raised()))
                .border_t_1()
                .border_b_1()
                .border_color(colour_to_rgba(roles.line()))
        })
        .when(plain, |d| d.bg(colour_to_rgba(roles.panel())))
        .text_size(type_role_size(BODY_TEXT_SIZE))
        .text_color(colour_to_rgba(roles.text()))
        .children(
            (!plain)
                .then(|| icon(role, 16.0, colour, accent, window, cx))
                .flatten()
                .map(|img| div().flex_none().child(img)),
        )
        .child(div().flex_1().min_w_0().child(text))
        .when(!actions.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .children(actions),
            )
        })
        .when_some(on_close, |d, on_close| {
            d.child(
                icon_tool_button(
                    "inline-bar-close",
                    "tab-close",
                    ToolButtonState {
                        enabled: true,
                        ..ToolButtonState::default()
                    },
                    window,
                    cx,
                )
                .tooltip(text_tooltip(close_label))
                .on_click(on_close),
            )
        })
}
