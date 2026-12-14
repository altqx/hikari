use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Global, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, PathBuilder, Rgba, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas, deferred, div, point,
    prelude::FluentBuilder as _, px,
};
use hikari_theme::IconBridge;

use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Theme role colours that the control helpers below paint with.
#[derive(Clone, Copy, Debug)]
pub struct ControlColours {
    pub background: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub field: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub line: Rgba,
    pub control: Rgba,
    pub disabled: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub select: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
}

pub fn control_colours(cx: &App) -> ControlColours {
    let r = active_theme(cx).roles;
    ControlColours {
        background: colour_to_rgba(r.background()),
        panel: colour_to_rgba(r.panel()),
        raised: colour_to_rgba(r.raised()),
        field: colour_to_rgba(r.field()),
        text: colour_to_rgba(r.text()),
        muted: colour_to_rgba(r.muted()),
        line: colour_to_rgba(r.line()),
        control: colour_to_rgba(r.control()),
        disabled: colour_to_rgba(r.disabled()),
        accent: colour_to_rgba(r.accent()),
        on_accent: colour_to_rgba(r.on_accent()),
        select: colour_to_rgba(r.select()),
        hover: colour_to_rgba(r.hover()),
        pressed: colour_to_rgba(r.pressed()),
    }
}

pub const CONTROL_HEIGHT: f32 = 24.0;
pub const CONTROL_RADIUS: f32 = 4.0;

/// A themed icon for `role`, tinted `colour`, or `None` when the role has no artwork.
pub fn themed_icon(
    role: &str,
    size: f32,
    colour: Rgba,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let theme = active_theme(cx);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let tint = hikari_theme::Colour::from_rgba(
        byte(colour.r),
        byte(colour.g),
        byte(colour.b),
        byte(colour.a),
    );
    IconBridge::try_global(cx)?
        .icon_element(role, px(size), tint, theme.roles.accent(), false, window)
        .map(IntoElement::into_any_element)
}

fn stroke(points: Vec<(f32, f32)>, width: f32, colour: Hsla, w: f32, h: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut builder = PathBuilder::stroke(px(width));
            for (i, (x, y)) in points.iter().enumerate() {
                let p = point(bounds.origin.x + px(*x), bounds.origin.y + px(*y));
                if i == 0 {
                    builder.move_to(p);
                } else {
                    builder.line_to(p);
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .w(px(w))
    .h(px(h))
    .flex_shrink_0()
}

/// A `w`×`h` chevron of two 1.5 px bars meeting in the middle, pointing up or down.
pub fn chevron(up: bool, width: f32, height: f32, colour: Rgba) -> impl IntoElement {
    let inset = 0.75;
    let (edge, tip) = if up {
        (height - inset, inset)
    } else {
        (inset, height - inset)
    };
    stroke(
        vec![(inset, edge), (width / 2.0, tip), (width - inset, edge)],
        1.5,
        colour.into(),
        width,
        height,
    )
}

fn check_mark(colour: Rgba) -> impl IntoElement {
    stroke(
        vec![(3.4, 7.0), (6.0, 9.6), (11.2, 4.0)],
        1.6,
        colour.into(),
        14.0,
        14.0,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonRole {
    Normal,
    Primary,
}

/// A 24 px push button with an optional leading icon; `Primary` is the accent-filled default action.
pub fn push_button(
    id: impl Into<ElementId>,
    icon: Option<&str>,
    label: impl Into<SharedString>,
    role: ButtonRole,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let c = control_colours(cx);
    let primary = role == ButtonRole::Primary;
    let ink = if !enabled {
        c.disabled
    } else if primary {
        c.on_accent
    } else {
        c.text
    };
    let overlay = if primary {
        Rgba { a: 0.12, ..c.text }
    } else {
        c.hover
    };
    let pressed = if primary {
        Rgba { a: 0.2, ..c.text }
    } else {
        c.pressed
    };
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(CONTROL_HEIGHT))
        .min_w(px(80.0))
        .px(px(12.0))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(if !enabled {
            c.disabled
        } else if primary {
            c.accent
        } else {
            c.control
        })
        .bg(if !enabled {
            Rgba { a: 0.0, ..c.raised }
        } else if primary {
            c.accent
        } else {
            c.raised
        })
        .text_color(ink)
        .when(primary, |el| el.font_weight(FontWeight::SEMIBOLD))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(blend(if primary { c.accent } else { c.raised }, overlay)))
                .active(move |s| s.bg(blend(if primary { c.accent } else { c.raised }, pressed)))
        })
        .when_some(
            icon.and_then(|role| themed_icon(role, 16.0, ink, window, cx)),
            |el, icon| el.child(icon),
        )
        .child(label.into())
}

/// A flat 24 px icon button.
pub fn tool_button(
    id: impl Into<ElementId>,
    icon: &str,
    checked: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let c = control_colours(cx);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(CONTROL_HEIGHT))
        .flex_shrink_0()
        .rounded(px(CONTROL_RADIUS))
        .when(checked, |el| el.bg(c.select))
        .cursor_pointer()
        .hover(move |s| s.bg(blend(if checked { c.select } else { c.panel }, c.hover)))
        .active(move |s| s.bg(blend(if checked { c.select } else { c.panel }, c.pressed)))
        .when_some(themed_icon(icon, 16.0, c.text, window, cx), |el, icon| {
            el.child(icon)
        })
}

/// A 14 px check box, then the label 9 px after it.
pub fn check_box(
    id: impl Into<ElementId>,
    checked: bool,
    enabled: bool,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let c = control_colours(cx);
    let on = checked && enabled;
    let indicator = div()
        .size(px(14.0))
        .flex_shrink_0()
        .rounded(px(3.0))
        .border_1()
        .border_color(if !enabled {
            c.disabled
        } else if checked {
            c.accent
        } else {
            c.control
        })
        .bg(if on { c.accent } else { c.field })
        .when(checked, |el| {
            el.child(check_mark(if enabled { c.on_accent } else { c.disabled }))
        });
    let label: SharedString = label.into();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .min_h(px(CONTROL_HEIGHT))
        .pl(px(1.0))
        .text_color(if enabled { c.text } else { c.disabled })
        .when(enabled, |el| el.cursor_pointer())
        .child(indicator)
        .when(!label.is_empty(), |el| el.child(label))
}

/// The field background and border around caller content (a text input, a value).
pub fn field_frame(focused: bool, enabled: bool, cx: &App) -> Div {
    let c = control_colours(cx);
    div()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .h(px(CONTROL_HEIGHT))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .bg(c.field)
        .border_color(if !enabled {
            c.disabled
        } else if focused {
            c.accent
        } else {
            c.control
        })
}

/// A combo box face: raised box, text 8 px in, 10×5 chevron 8 px from the end.
pub fn combo_face(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    width: f32,
    open: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let c = control_colours(cx);
    div()
        .id(id)
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .w(px(width))
        .h(px(CONTROL_HEIGHT))
        .pl(px(8.0))
        .pr(px(26.0))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(if !enabled {
            c.disabled
        } else if open {
            c.accent
        } else {
            c.control
        })
        .bg(c.raised)
        .text_color(if enabled { c.text } else { c.disabled })
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(blend(c.raised, c.hover)))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(text.into()),
        )
        .child(
            div()
                .absolute()
                .right(px(8.0))
                .top(px((CONTROL_HEIGHT - 2.0 - 5.0) / 2.0))
                .child(chevron(
                    false,
                    10.0,
                    5.0,
                    if enabled { c.muted } else { c.disabled },
                )),
        )
}

pub type PickHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type StepHandler = Rc<dyn Fn(i64, &mut Window, &mut App)>;
pub type DismissHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A combo box's drop-down list, painted over everything below its face.
pub fn combo_popup(
    id: impl Into<ElementId>,
    items: Vec<SharedString>,
    current: Option<usize>,
    width: f32,
    on_pick: PickHandler,
    on_dismiss: DismissHandler,
    cx: &App,
) -> impl IntoElement {
    let c = control_colours(cx);
    let mut list = div()
        .id(id)
        .flex()
        .flex_col()
        .min_w(px(width))
        .max_h(px(24.0 * 12.0))
        .overflow_y_scroll()
        .py(px(4.0))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(c.line)
        .bg(c.raised)
        .text_color(c.text)
        .shadow_md()
        .on_mouse_down_out({
            let on_dismiss = on_dismiss.clone();
            move |_, window, cx| on_dismiss(window, cx)
        });
    for (index, item) in items.into_iter().enumerate() {
        let on_pick = on_pick.clone();
        list = list.child(
            div()
                .id(("combo-item", index))
                .h(px(24.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .px(px(8.0))
                .whitespace_nowrap()
                .when(current == Some(index), |el| {
                    el.font_weight(FontWeight::SEMIBOLD)
                })
                .hover(move |s| s.bg(c.select))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    on_pick(index, window, cx);
                })
                .child(item),
        );
    }
    deferred(
        anchored()
            .snap_to_window_with_margin(px(8.0))
            .child(div().pt(px(CONTROL_HEIGHT + 2.0)).child(list)),
    )
    .with_priority(1)
}

/// Spin box step arrows: 12×10 boxes 4 px from the end with 8×4 chevrons; `on_step` gets ±1.
pub fn spin_steppers(
    id: impl Into<SharedString>,
    on_step: StepHandler,
    cx: &App,
) -> impl IntoElement {
    let c = control_colours(cx);
    let id: SharedString = id.into();
    let arrow = |up: bool| {
        let on_step = on_step.clone();
        div()
            .id(ElementId::Name(
                format!("{id}-{}", if up { "up" } else { "down" }).into(),
            ))
            .w(px(12.0))
            .h(px(10.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(2.0))
            .cursor_pointer()
            .hover(move |s| s.bg(c.hover))
            .active(move |s| s.bg(c.pressed))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                on_step(if up { 1 } else { -1 }, window, cx);
            })
            .child(chevron(up, 8.0, 4.0, c.muted))
    };
    div()
        .absolute()
        .right(px(3.0))
        .top(px(1.0))
        .flex()
        .flex_col()
        .child(arrow(true))
        .child(arrow(false))
}

fn blend(base: Rgba, over: Rgba) -> Rgba {
    let a = over.a;
    Rgba {
        r: base.r + (over.r - base.r) * a,
        g: base.g + (over.g - base.g) * a,
        b: base.b + (over.b - base.b) * a,
        a: base.a.max(a),
    }
}

const MONOSPACE_FAMILIES: [&str; 7] = [
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Cascadia Mono",
    "Consolas",
    "Menlo",
    "Courier New",
];

struct MonospaceFamily(SharedString);

impl Global for MonospaceFamily {}

/// The app's fixed-width family ([`crate::FontRegistry::mono_family`]), else the first installed common one.
pub fn monospace_family(cx: &mut App) -> SharedString {
    if let Some(family) = cx
        .try_global::<crate::fonts::FontRegistry>()
        .and_then(|r| r.mono_family())
    {
        return SharedString::from(family.to_owned());
    }
    if let Some(found) = cx.try_global::<MonospaceFamily>() {
        return found.0.clone();
    }
    let installed = cx.text_system().all_font_names();
    let family = MONOSPACE_FAMILIES
        .iter()
        .find(|f| installed.iter().any(|name| name == *f))
        .map_or(SharedString::new_static("monospace"), |f| {
            SharedString::new_static(f)
        });
    cx.set_global(MonospaceFamily(family.clone()));
    family
}
