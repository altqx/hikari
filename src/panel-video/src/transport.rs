use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Rgba, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, px,
};
use hikari_shell::{
    LayoutDirection, LocaleDirectionExt as _, active_theme, colour_to_rgba, text_tooltip,
};
use hikari_theme::{Colour, IconBridge};

pub const ICON_BUTTON_SIZE: f32 = 24.0;
pub const ICON_SIZE: f32 = 16.0;
pub const TRANSPORT_MIN_HEIGHT: f32 = 34.0;
pub const SEEK_SLIDER_HEIGHT: f32 = 20.0;
pub const VOLUME_SLIDER_WIDTH: f32 = 110.0;
pub const CONTROLS_SPACING: f32 = 2.0;

const HANDLE_SIZE: f32 = 12.0;
const HANDLE_PRESSED_SIZE: f32 = 14.0;
const MARK_HEIGHT: f32 = 10.0;
const MARK_POINTER_WIDTH: f32 = 7.0;
const GROOVE_HEIGHT: f32 = 3.0;

#[derive(Clone, Copy)]
pub struct TransportPalette {
    pub text: Colour,
    pub muted: Rgba,
    pub disabled: Colour,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub select: Rgba,
    pub line: Rgba,
    pub accent: Rgba,
    pub accent_colour: Colour,
    pub warning: Colour,
    pub panel: Rgba,
    pub control: Rgba,
    pub field: Rgba,
}

impl TransportPalette {
    pub fn from_app(cx: &App) -> Self {
        let roles = active_theme(cx).roles;
        Self {
            text: roles.text(),
            muted: colour_to_rgba(roles.muted()),
            disabled: roles.disabled(),
            hover: colour_to_rgba(roles.hover()),
            pressed: colour_to_rgba(roles.pressed()),
            select: colour_to_rgba(roles.select()),
            line: colour_to_rgba(roles.line()),
            accent: colour_to_rgba(roles.accent()),
            accent_colour: roles.accent(),
            warning: roles.warning(),
            panel: colour_to_rgba(roles.panel()),
            control: colour_to_rgba(roles.control()),
            field: colour_to_rgba(roles.field()),
        }
    }

    pub fn ink(&self, enabled: bool) -> Colour {
        if enabled { self.text } else { self.disabled }
    }
}

pub fn icon(
    role: &str,
    size: f32,
    colour: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    IconBridge::try_global(cx)?
        .icon_element(role, px(size), colour, accent, false, window)
        .map(IntoElement::into_any_element)
}

/// Qt `IconToolButton`: 24 px square, 16 px icon, hover and pressed overlays, `select` fill when checked.
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    id: impl Into<ElementId>,
    role: &str,
    label: SharedString,
    enabled: bool,
    checked: bool,
    pal: &TransportPalette,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let ink = pal.ink(enabled);
    let mut button = div()
        .id(id)
        .flex_shrink_0()
        .size(px(ICON_BUTTON_SIZE))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .children(icon(role, ICON_SIZE, ink, pal.accent_colour, window, cx));
    if checked && enabled {
        button = button.bg(pal.select);
    }
    if enabled {
        let (hover, pressed) = (pal.hover, pal.pressed);
        button = button
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed));
    }
    hikari_a11y::ControlA11yExt::a11y_button(button, label)
}

pub fn tool_separator(pal: &TransportPalette) -> Div {
    div()
        .flex_shrink_0()
        .w(px(14.0))
        .h(px(ICON_BUTTON_SIZE))
        .flex()
        .justify_center()
        .child(div().w(px(1.0)).h_full().bg(pal.line))
}

type DrawnSlider = (Bounds<Pixels>, LayoutDirection);

/// Shared slider geometry recorded at paint time so pointer handlers can map x to a ratio.
#[derive(Clone, Default)]
pub struct SliderBounds(Rc<Cell<Option<DrawnSlider>>>);

impl SliderBounds {
    #[cfg(test)]
    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.0.get().map(|(bounds, _)| bounds)
    }

    pub fn ratio_at(&self, x: Pixels) -> Option<f32> {
        let (b, dir) = self.0.get()?;
        let width = f32::from(b.size.width) - HANDLE_SIZE;
        if width <= 0.0 {
            return Some(0.0);
        }
        let from_left = ((f32::from(x - b.origin.x) - HANDLE_SIZE / 2.0) / width).clamp(0.0, 1.0);
        Some(ratio_from_left(from_left, dir))
    }

    fn recorder(&self, dir: LayoutDirection) -> impl IntoElement {
        let cell = Rc::clone(&self.0);
        canvas(
            move |bounds, _, _| cell.set(Some((bounds, dir))),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

const fn ratio_from_left(ratio: f32, dir: LayoutDirection) -> f32 {
    if dir.is_rtl() { 1.0 - ratio } else { ratio }
}

/// Qt `Slider` (Fusion, themed): 3 px groove in `line`, accent fill, 12 px handle (14 px pressed).
pub fn slider(
    id: impl Into<ElementId>,
    ratio: f32,
    enabled: bool,
    pressed: bool,
    bounds: &SliderBounds,
    dir: LayoutDirection,
    pal: &TransportPalette,
) -> Stateful<Div> {
    let ratio = ratio.clamp(0.0, 1.0);
    let handle = if pressed {
        HANDLE_PRESSED_SIZE
    } else {
        HANDLE_SIZE
    };
    let groove_colour: Hsla = if enabled {
        pal.line.into()
    } else {
        colour_to_rgba(pal.disabled).into()
    };
    let handle_fill = colour_to_rgba(pal.ink(enabled));
    let handle_border = if enabled {
        pal.control
    } else {
        colour_to_rgba(pal.disabled)
    };
    let hover = pal.hover;
    let handle_left = gpui::relative(ratio_from_left(ratio, dir));
    let mut groove = div()
        .absolute()
        .left_0()
        .right_0()
        .top(gpui::relative(0.5))
        .mt(px(-GROOVE_HEIGHT / 2.0))
        .h(px(GROOVE_HEIGHT))
        .rounded(px(GROOVE_HEIGHT / 2.0))
        .bg(groove_colour);
    if enabled {
        groove = groove.flex().flex_row_for(dir).child(
            div()
                .h_full()
                .flex_shrink_0()
                .w(gpui::relative(ratio))
                .rounded(px(GROOVE_HEIGHT / 2.0))
                .bg(pal.accent),
        );
    }
    let handle_el = div()
        .id("handle")
        .absolute()
        .top(gpui::relative(0.5))
        .mt(px(-handle / 2.0))
        .left(handle_left)
        .ml(px(-(HANDLE_SIZE / 2.0) - (handle - HANDLE_SIZE) / 2.0))
        .size(px(handle))
        .rounded_full()
        .bg(handle_fill)
        .border_1()
        .border_color(handle_border)
        .child(
            div()
                .size_full()
                .rounded_full()
                .border_2()
                .border_color(pal.panel),
        );
    let handle_el = if enabled && !pressed {
        handle_el.hover(move |s| {
            s.shadow(vec![gpui::BoxShadow {
                color: hover.into(),
                offset: gpui::point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(3.0),
                inset: false,
            }])
        })
    } else {
        handle_el
    };
    div()
        .id(id)
        .relative()
        .child(bounds.recorder(dir))
        .child(groove)
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(HANDLE_SIZE / 2.0))
                .right(px(HANDLE_SIZE / 2.0))
                .child(handle_el),
        )
}

/// A place on a [`slider`], from 0 to 1, with its tooltip.
pub(crate) struct SliderMark {
    pub ratio: f32,
    pub name: SharedString,
}

/// 1 px marks over a [`slider`], where its handle's middle is at the same ratio.
pub(crate) fn slider_marks(
    marks: impl Iterator<Item = SliderMark>,
    dir: LayoutDirection,
    pal: &TransportPalette,
) -> Div {
    let ink = pal.muted;
    let marks = marks.enumerate().map(|(index, mark)| {
        div()
            .id(("slider-mark", index))
            .absolute()
            .top(gpui::relative(0.5))
            .mt(px(-MARK_HEIGHT / 2.0))
            .left(gpui::relative(ratio_from_left(mark.ratio, dir)))
            .ml(px(-MARK_POINTER_WIDTH / 2.0))
            .w(px(MARK_POINTER_WIDTH))
            .h(px(MARK_HEIGHT))
            .flex()
            .justify_center()
            .child(div().w(px(1.0)).h_full().bg(ink))
            .tooltip(text_tooltip(mark.name))
    });
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(HANDLE_SIZE / 2.0))
        .right(px(HANDLE_SIZE / 2.0))
        .children(marks)
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn a_right_to_left_slider_starts_at_its_right_end() {
        let bounds = Bounds::new(point(px(20.0), px(0.0)), size(px(212.0), px(20.0)));
        let slider = SliderBounds::default();
        for (dir, at_left, at_quarter) in [
            (LayoutDirection::Ltr, 0.0, 0.25),
            (LayoutDirection::Rtl, 1.0, 0.75),
        ] {
            slider.0.set(Some((bounds, dir)));
            assert_eq!(slider.ratio_at(px(0.0)), Some(at_left));
            assert_eq!(slider.ratio_at(px(76.0)), Some(at_quarter));
        }
    }
}
