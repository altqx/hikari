use gpui::{
    AnyElement, App, Div, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Rgba, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, anchored, canvas, deferred, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Input, InputState};
use gpui_component::{Sizable as _, Size};
use hikari_fonts::{PickerResolution, PickerResolutionKind};
use hikari_shell::{CONTROL_HEIGHT, active_theme, colour_to_rgba, control_colours, themed_icon};

use crate::collector_view::{BODY_TEXT_PX, tr, tr_args};

pub(crate) const SMALL_TEXT_PX: f32 = 11.0;
pub(crate) const NOTE_TEXT_PX: f32 = 12.0;
pub(crate) const MENU_ROW_HEIGHT: f32 = 27.0;

pub(crate) type PickHandler = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>;

pub(crate) fn tr_arg(cx: &App, id: &str, arg: &str) -> String {
    tr_args(cx, id, &[("arg1", arg.to_owned())])
}

pub(crate) fn small_label(text: impl Into<SharedString>, colour: Rgba) -> Div {
    div()
        .text_size(px(SMALL_TEXT_PX))
        .text_color(colour)
        .child(text.into())
}

pub(crate) fn chip(
    id: &'static str,
    icon: &str,
    text: String,
    on: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let c = control_colours(cx);
    let base = if on { c.select } else { c.raised };
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(CONTROL_HEIGHT))
        .pl(px(8.0))
        .pr(px(6.0))
        .rounded_full()
        .border_1()
        .border_color(if on { c.accent } else { c.control })
        .bg(base)
        .cursor_pointer()
        .hover(move |s| s.bg(blend(base, c.hover)))
        .text_color(c.text)
        .when_some(themed_icon(icon, 14.0, c.text, window, cx), |el, i| {
            el.child(i)
        })
        .child(
            div()
                .max_w(px(200.0))
                .truncate()
                .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                .child(text),
        )
        .when_some(
            themed_icon("chevron-down", 14.0, c.text, window, cx),
            |el, i| el.child(i),
        )
}

pub(crate) fn blend(base: Rgba, over: Rgba) -> Rgba {
    let a = over.a;
    Rgba {
        r: base.r + (over.r - base.r) * a,
        g: base.g + (over.g - base.g) * a,
        b: base.b + (over.b - base.b) * a,
        a: base.a.max(a),
    }
}

pub(crate) fn popup_frame(id: &'static str, cx: &App) -> Stateful<Div> {
    let c = control_colours(cx);
    div()
        .id(id)
        .flex()
        .flex_col()
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(c.line)
        .bg(c.raised)
        .text_color(c.text)
        .shadow_md()
}

pub(crate) fn menu_row(id: impl Into<ElementId>, enabled: bool, cx: &App) -> Stateful<Div> {
    let c = control_colours(cx);
    div()
        .id(id)
        .h(px(MENU_ROW_HEIGHT))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .whitespace_nowrap()
        .text_color(if enabled { c.text } else { c.disabled })
        .when(enabled, |el| {
            el.cursor_pointer().hover(move |s| s.bg(c.select))
        })
}

pub(crate) fn menu_separator(cx: &App) -> Div {
    div().my(px(4.0)).h(px(1.0)).bg(control_colours(cx).line)
}

pub(crate) fn radio_mark(checked: bool, cx: &App) -> Div {
    let c = control_colours(cx);
    div()
        .size(px(14.0))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(c.text)
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |el| {
            el.child(div().size(px(8.0)).rounded_full().bg(c.text))
        })
}

pub(crate) fn below(anchor: AnyElement, popup: Option<AnyElement>, offset_x: f32) -> Div {
    div()
        .relative()
        .child(anchor)
        .when_some(popup, |el, popup| {
            el.child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.0)).child(
                        div()
                            .pt(px(CONTROL_HEIGHT + 2.0))
                            .ml(px(offset_x))
                            .child(popup),
                    ),
                )
                .with_priority(1),
            )
        })
}

pub(crate) fn tr_pair(cx: &App, id: &str, resolution: &PickerResolution) -> String {
    tr_args(
        cx,
        id,
        &[
            ("arg1", resolution.family.clone()),
            ("arg2", resolution.file.clone()),
        ],
    )
}

pub(crate) fn body_input(state: &Entity<InputState>) -> Input {
    Input::new(state)
        .appearance(false)
        .with_size(Size::Size(px(BODY_TEXT_PX / 0.875)))
        .h(px(22.0))
}

pub(crate) fn check_glyph(colour: Rgba) -> impl IntoElement {
    div().text_color(colour).text_size(px(12.0)).child("✓")
}

pub(crate) fn checkerboard(light: Rgba, dark: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            const CELL: f32 = 10.0;
            window.paint_quad(gpui::fill(bounds, light));
            let origin = bounds.origin;
            let cols = (f32::from(bounds.size.width) / CELL).ceil() as i32;
            let rows = (f32::from(bounds.size.height) / CELL).ceil() as i32;
            for row in 0..rows {
                for col in 0..cols {
                    if (row + col) % 2 == 0 {
                        continue;
                    }
                    let cell = gpui::Bounds::new(
                        gpui::point(
                            origin.x + px(col as f32 * CELL),
                            origin.y + px(row as f32 * CELL),
                        ),
                        gpui::size(px(CELL), px(CELL)),
                    );
                    window.paint_quad(gpui::fill(cell.intersect(&bounds), dark));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

pub(crate) fn resolution_note(
    resolution: Option<&PickerResolution>,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let resolution = resolution?;
    let muted = control_colours(cx).muted;
    let warning_colour = colour_to_rgba(active_theme(cx).roles.warning());
    let (text, warning) = match resolution.kind {
        PickerResolutionKind::Requested => (
            tr_pair(cx, "fonts-drawn-by-the-subtitle-renderer", resolution),
            false,
        ),
        PickerResolutionKind::Substituted => (
            tr_pair(cx, "fonts-not-installed-under-this-name", resolution),
            true,
        ),
        PickerResolutionKind::Fallback => (
            tr_pair(cx, "fonts-not-installed-the-subtitle-renderer", resolution),
            true,
        ),
        PickerResolutionKind::Missing => (tr(cx, "fonts-no-font-answers-this-name"), true),
    };
    Some(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .when(warning, |el| {
                el.when_some(
                    themed_icon("notice-warning", 14.0, warning_colour, window, cx),
                    |el, i| el.child(i),
                )
            })
            .child(
                div()
                    .flex_1()
                    .text_color(if warning { warning_colour } else { muted })
                    .child(text),
            )
            .into_any_element(),
    )
}

/// A row of joined toggle segments; `on_pick` gets the chosen index.
pub(crate) fn segmented(
    id: &'static str,
    labels: &[(String, bool)],
    current: usize,
    segment_width: Option<f32>,
    on_pick: PickHandler,
    cx: &App,
) -> Div {
    let c = control_colours(cx);
    let last = labels.len().saturating_sub(1);
    let mut row = div()
        .flex()
        .flex_row()
        .h(px(CONTROL_HEIGHT))
        .rounded(px(4.0))
        .border_1()
        .border_color(c.control)
        .overflow_hidden();
    for (index, (label, enabled)) in labels.iter().enumerate() {
        let on = index == current;
        let enabled = *enabled;
        let on_pick = on_pick.clone();
        row = row.child(
            div()
                .id((id, index))
                .flex()
                .items_center()
                .justify_center()
                .px(px(12.0))
                .when_some(segment_width, |el, w| el.w(px(w)))
                .when(index < last, |el| el.border_r_1().border_color(c.control))
                .bg(if on { c.select } else { c.raised })
                .text_color(if !enabled { c.disabled } else { c.text })
                .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                .when(enabled && !on, |el| {
                    el.cursor_pointer()
                        .hover(move |s| s.bg(blend(c.raised, c.hover)))
                        .on_click(move |_, window, cx| on_pick(index, window, cx))
                })
                .child(div().truncate().child(label.clone())),
        );
    }
    row
}

/// Sample text in `family` over the checkerboard the subtitle preview draws on.
pub(crate) fn font_sample_preview(
    id: &'static str,
    family: &str,
    text: String,
    text_px: f32,
    height: f32,
    styles: [bool; 4],
    cx: &App,
) -> Stateful<Div> {
    let c = control_colours(cx);
    let light = Rgba {
        r: 0.36,
        g: 0.36,
        b: 0.36,
        a: 1.0,
    };
    let dark = Rgba {
        r: 0.27,
        g: 0.27,
        b: 0.27,
        a: 1.0,
    };
    let [bold, italic, underline, strike] = styles;
    div()
        .id(id)
        .relative()
        .h(px(height))
        .flex_shrink_0()
        .overflow_hidden()
        .border_1()
        .border_color(c.line)
        .bg(c.field)
        .child(checkerboard(light, dark))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .px(px(8.0))
                .whitespace_nowrap()
                .font_family(SharedString::from(family.to_owned()))
                .text_size(px(text_px))
                .when(bold, |el| el.font_weight(FontWeight::BOLD))
                .when(italic, |el| el.italic())
                .when(underline, |el| el.underline())
                .when(strike, |el| el.line_through())
                .text_color(gpui::white())
                .child(text),
        )
}
