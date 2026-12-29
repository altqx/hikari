use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Div, FontWeight, Img, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Svg, Window, accesskit, canvas, div,
    prelude::FluentBuilder as _, px, svg,
};
use hikari_theme::{Colour, IconBridge, ResolvedTheme, ThemeMetrics, TypeRole, UiFont};

use crate::I18nHandle;
use crate::controls::ToolButton;
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::menu_hosts::context_menu_for;
use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Qt's `TypeRoles.bodySize`: the reference size every other typography role scales from.
pub const BODY_TEXT_SIZE: f32 = 13.0;

/// Qt's `TypeRoles.sized` on the program font: `reference` scaled from the 13 body, at least 8 pt.
pub fn type_role_size(reference: f32, cx: &App) -> Pixels {
    UiFont::current(cx).role_size(TypeRole::new(reference, FontWeight::NORMAL))
}

/// qt-final's `DialogWindow.fontAt`: `reference` scaled from the 13 body, however small it gets.
pub fn dialog_text_size(reference: f32, cx: &App) -> Pixels {
    UiFont::current(cx).role_size(TypeRole::dialog(reference, FontWeight::NORMAL))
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

/// The theme icon `role` as a shape filled with its element's text colour.
pub(crate) fn icon_shape(role: &str, size: f32, cx: &App) -> Svg {
    let drawing = IconBridge::try_global(cx).and_then(|icons| icons.resolve_svg_at(role, size));
    let shape = svg().size(px(size)).flex_none();
    match drawing {
        Some(drawing) => shape.data(&drawing),
        None => shape.path(format!("hikari/icons/{role}.svg")),
    }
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
            .text_size(type_role_size(12.0, cx))
            .child(crate::cuts_into_web_views())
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

pub fn measured<B: From<Bounds<Pixels>> + 'static>(
    first_child_bounds: &Rc<Cell<B>>,
    parent: Div,
) -> Div {
    let bounds = first_child_bounds.clone();
    parent.on_children_prepainted(move |children, _, _| {
        if let Some(first) = children.first() {
            bounds.set((*first).into());
        }
    })
}

pub fn record_bounds<B: From<Bounds<Pixels>> + 'static>(
    bounds: &Rc<Cell<B>>,
) -> impl IntoElement + use<B> {
    let recorded = bounds.clone();
    canvas(move |at, _, _| recorded.set(at.into()), |_, _, _, _| {})
        .absolute()
        .inset_0()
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
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border_1()
                    .border_color(colour_to_rgba(roles.accent())),
            )
        })
        .when(state.keyboard_current, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border_1()
                    .border_color(colour_to_rgba(roles.focus())),
            )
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
        .role(accesskit::Role::Alert)
        .aria_label(text.clone())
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
        .text_size(type_role_size(BODY_TEXT_SIZE, cx))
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
                ToolButton::new("inline-bar-close", "tab-close", close_label).on_click(on_close),
            )
        })
}
