use gpui::{
    App, AppContext as _, Bounds, Context, Div, ElementId, Focusable, IntoElement, Point, Render,
    SharedString, Size, Stateful, TitlebarOptions, Window, WindowBounds, WindowKind, WindowOptions,
    div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_theme::ThemeMetrics;

use crate::widgets::Palette;

/// Opens `build`'s view in its own floating dialog window titled `title`, like qt-final `DialogWindow`.
pub(crate) fn open_dialog_window<V: Render + Focusable>(
    title: SharedString,
    size: (f32, f32),
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    let bounds = Bounds {
        origin: Point::new(px(160.0), px(120.0)),
        size: Size::new(px(size.0), px(size.1)),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: WindowKind::Floating,
        is_movable: true,
        is_resizable: true,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| build(window, cx));
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view
    })
    .detach();
}

/// The qt-final `DialogWindow` body: 24 px margins, 12 px spacing, and a footer of leading
/// actions on the left and buttons on the right.
pub(crate) fn dialog_frame(
    p: &Palette,
    body: impl IntoElement,
    leading: Vec<gpui::AnyElement>,
    buttons: Vec<gpui::AnyElement>,
) -> Div {
    div()
        .size_full()
        .bg(p.panel)
        .text_color(p.text)
        .text_size(px(13.0))
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .pt(px(24.0))
                .px(px(24.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(body),
        )
        .child(
            div()
                .m(px(24.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .children(leading)
                .child(div().flex_1())
                .children(buttons),
        )
}

pub(crate) fn push_button(
    id: impl Into<ElementId>,
    text: SharedString,
    primary: bool,
    enabled: bool,
    p: &Palette,
) -> Stateful<Div> {
    let (bg, fg, border) = match (primary, enabled) {
        (_, false) => (p.raised, p.disabled, p.line),
        (true, true) => (p.accent, p.on_accent, p.accent),
        (false, true) => (p.raised, p.text, p.control),
    };
    let hover = p.hover;
    div()
        .id(id)
        .h(px(28.0))
        .min_w(px(80.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .when(primary, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
        .when(enabled && !primary, move |d| d.hover(move |s| s.bg(hover)))
        .a11y_button(text.clone())
        .child(text)
}

pub(crate) fn icon_push_button(
    id: impl Into<ElementId>,
    role: &str,
    p: &Palette,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let hover = p.hover;
    div()
        .id(id)
        .h(px(22.0))
        .w(px(38.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(p.control)
        .bg(p.raised)
        .hover(move |s| s.bg(hover))
        .children(crate::widgets::icon(role, 16.0, p.roles.text(), window, cx))
}

pub(crate) fn check_box(
    id: impl Into<ElementId>,
    text: SharedString,
    checked: bool,
    p: &Palette,
) -> Stateful<Div> {
    let mut mark = div()
        .w(px(16.0))
        .h(px(16.0))
        .rounded(px(3.0))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.0))
        .border_color(if checked { p.accent } else { p.control })
        .bg(if checked { p.accent } else { p.field });
    if checked {
        mark = mark.text_color(p.on_accent).child("✓");
    }
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .a11y_checkbox(text.clone(), checked)
        .child(mark)
        .child(text)
}

pub(crate) fn combo_box(
    id: impl Into<ElementId>,
    text: SharedString,
    width: f32,
    open: bool,
    p: &Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.0))
        .w(px(width))
        .pl(px(8.0))
        .pr(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(if open { p.accent } else { p.control })
        .bg(p.field)
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text),
        )
        .child(crate::widgets::chevron(p.text))
}

pub(crate) fn spin_box(
    id: &'static str,
    value: i32,
    p: &Palette,
    on_step: impl Fn(i32, &mut Window, &mut App) + 'static + Clone,
) -> Div {
    let text = p.text;
    let step = |dir: i32, ix: usize| {
        let on_step = on_step.clone();
        div()
            .id((id, ix))
            .w_full()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(crate::widgets::chevron_pointing(text, dir > 0))
            .on_click(move |_, window, cx| on_step(dir, window, cx))
    };
    div()
        .h(px(24.0))
        .w(px(96.0))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(p.control)
        .bg(p.field)
        .child(
            div()
                .flex_1()
                .px(px(8.0))
                .flex()
                .justify_center()
                .child(SharedString::from(value.to_string())),
        )
        .child(
            div()
                .w(px(16.0))
                .h_full()
                .flex()
                .flex_col()
                .child(step(1, 1))
                .child(step(-1, 0)),
        )
}
