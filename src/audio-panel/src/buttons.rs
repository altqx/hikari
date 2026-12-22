use gpui::{
    AnyElement, App, Bounds, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Rgba, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, accesskit, canvas, div, point, px, size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::{
    active_theme, colour_to_rgba,
    controls::{paint_chevron, with_tooltip},
};
use hikari_theme::{Colour, IconBridge};

pub const BUTTON_SIZE: f32 = 24.0;
pub const CHEVRON_WIDTH: f32 = 16.0;
pub const GROUP_GAP: f32 = 6.0;
pub const ROW_HEIGHT: f32 = 28.0;
pub const ROW_SPACING: f32 = 2.0;

#[derive(Clone, Copy)]
pub struct Ink {
    pub text: Colour,
    pub disabled: Colour,
    pub accent: Colour,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub select: Rgba,
    pub line: Rgba,
    pub field: Rgba,
    pub on_accent: Rgba,
    pub high_contrast: bool,
}

impl Ink {
    pub fn from_app(cx: &App) -> Self {
        let theme = active_theme(cx);
        let roles = theme.roles;
        Self {
            text: roles.text(),
            disabled: roles.disabled(),
            accent: roles.accent(),
            hover: colour_to_rgba(roles.hover()),
            pressed: colour_to_rgba(roles.pressed()),
            select: colour_to_rgba(roles.select()),
            line: colour_to_rgba(roles.line()),
            field: colour_to_rgba(roles.field()),
            on_accent: colour_to_rgba(roles.on_accent()),
            high_contrast: theme.theme_type.is_high_contrast(),
        }
    }
}

pub fn icon(
    role: &str,
    colour: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    IconBridge::try_global(cx)?
        .icon_element(role, px(16.0), colour, accent, false, window)
        .map(IntoElement::into_any_element)
}

pub fn state_overlay(
    id: &'static str,
    group: SharedString,
    down: bool,
    ink: &Ink,
) -> Stateful<Div> {
    let (hover, pressed) = (ink.hover, ink.pressed);
    let mut layer = div()
        .id((ElementId::from(id), "overlay"))
        .absolute()
        .inset_0()
        .rounded(px(4.0));
    if down {
        layer = layer.bg(pressed);
    } else {
        layer = layer
            .group_hover(group.clone(), move |s| s.bg(hover))
            .group_active(group, move |s| s.bg(pressed));
    }
    layer
}

#[allow(clippy::too_many_arguments)]
pub fn button(
    id: &'static str,
    role: &str,
    a11y_name: SharedString,
    tip: SharedString,
    checked: bool,
    ink: &Ink,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let group = SharedString::from(id);
    let mut el = div()
        .id(id)
        .group(group.clone())
        .relative()
        .flex_shrink_0()
        .size(px(BUTTON_SIZE))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center();
    if checked {
        el = el.bg(ink.select);
    }
    if ink.high_contrast {
        if checked {
            el = el.border_1().border_color(colour_to_rgba(ink.accent));
        } else {
            let line = ink.line;
            el = el.hover(move |s| s.border_1().border_color(line));
        }
    }
    el = el
        .child(state_overlay(id, group, false, ink))
        .children(icon(role, ink.text, ink.accent, window, cx))
        .a11y_button(a11y_name);
    with_tooltip(el, Some(tip))
}

pub fn chevron(
    id: &'static str,
    tip: SharedString,
    open: bool,
    enabled: bool,
    ink: &Ink,
) -> Stateful<Div> {
    let group = SharedString::from(id);
    let colour = colour_to_rgba(if enabled { ink.text } else { ink.disabled });
    let mut el = div()
        .id(id)
        .group(group.clone())
        .relative()
        .flex_shrink_0()
        .w(px(CHEVRON_WIDTH))
        .h(px(BUTTON_SIZE))
        .p_0()
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center();
    if enabled && ink.high_contrast {
        let line = ink.line;
        el = el.hover(move |s| s.border_1().border_color(line));
    }
    if enabled {
        el = el.child(state_overlay(id, group, open, ink));
    }
    el = el
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let chevron_size = size(px(10.0), px(6.0));
                    let origin = point(
                        bounds.origin.x + (bounds.size.width - chevron_size.width) / 2.0,
                        bounds.origin.y + (bounds.size.height - chevron_size.height) / 2.0,
                    );
                    paint_chevron(window, Bounds::new(origin, chevron_size), false, colour);
                },
            )
            .size_full(),
        )
        .a11y_button(tip.clone())
        .aria_expanded(open)
        .a11y_synthetic_children(|builder| {
            builder
                .parent_node()
                .set_has_popup(accesskit::HasPopup::Menu);
        });
    with_tooltip(el, Some(tip))
}

pub fn switch_frame(ink: &Ink) -> Div {
    div()
        .flex_shrink_0()
        .h(px(BUTTON_SIZE + 2.0))
        .flex()
        .flex_row()
        .rounded(px(4.0))
        .border_1()
        .border_color(ink.line)
        .overflow_hidden()
}

#[allow(clippy::too_many_arguments)]
pub fn segment(
    id: &'static str,
    role: &str,
    tip: SharedString,
    checked: bool,
    divider: bool,
    ink: &Ink,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let hover = ink.hover;
    let mut el = div()
        .id(id)
        .relative()
        .flex_shrink_0()
        .size(px(BUTTON_SIZE))
        .flex()
        .items_center()
        .justify_center();
    if checked {
        el = el.bg(ink.select);
    } else {
        el = el.hover(move |s| s.bg(hover));
    }
    if divider {
        el = el.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(px(1.0))
                .bg(ink.line),
        );
    }
    el = el
        .children(icon(role, ink.text, ink.accent, window, cx))
        .role(accesskit::Role::RadioButton)
        .aria_label(tip.clone())
        .aria_toggled(if checked {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        });
    with_tooltip(el, Some(tip))
}

pub fn gap() -> Div {
    div().flex_shrink_0().w(px(GROUP_GAP))
}

pub fn commit_mark(glyph: impl Into<SharedString>, ink: &Ink) -> Div {
    div()
        .min_w(px(9.0))
        .h(px(9.0))
        .px(px(1.0))
        .rounded(px(2.0))
        .bg(colour_to_rgba(ink.accent))
        .text_color(ink.on_accent)
        .text_size(px(8.0))
        .font_weight(gpui::FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(glyph.into())
}
