use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId, Focusable,
    IntoElement, KeyDownEvent, Point, Render, Rgba, SharedString, Size, Stateful, TitlebarOptions,
    Window, WindowBounds, WindowKind, WindowOptions, anchored, deferred, div, point, prelude::*,
    px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{I18nHandle, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

#[derive(Clone, Copy)]
pub(crate) struct Palette {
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
    pub hover: Rgba,
    pub danger: Rgba,
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let r = active_theme(cx).roles;
        Self {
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
            hover: colour_to_rgba(r.hover()),
            danger: colour_to_rgba(r.danger()),
        }
    }
}

pub(crate) struct Tip(pub SharedString);

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        div()
            .px(px(6.0))
            .py(px(4.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .text_color(p.text)
            .text_size(px(12.0))
            .child(self.0.clone())
    }
}

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => SharedString::from(i18n.0.read(cx).get(id).into_owned()),
        None => SharedString::from(id.to_owned()),
    }
}

pub(crate) fn tr_args(cx: &App, id: &str, args: &[(&str, FluentValue<'static>)]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned();
    };
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    i18n.0.read(cx).format(id, &fluent)
}

pub(crate) fn open_dialog_window<V: Render + Focusable>(
    title: SharedString,
    size: (f32, f32),
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> bool {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::new(px(160.0), px(120.0)),
            size: Size::new(px(size.0), px(size.1)),
        })),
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
    true
}

pub(crate) fn dialog_frame(
    p: &Palette,
    body: impl IntoElement,
    leading: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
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
        .when(enabled, |d| d.cursor_pointer())
        .a11y_button(text.clone())
        .child(text)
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

pub(crate) fn form_row(label: SharedString, label_width: f32, field: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_row()
        .gap(px(12.0))
        .child(
            div()
                .w(px(label_width))
                .pt(px(4.0))
                .whitespace_nowrap()
                .child(label),
        )
        .child(field)
}

pub(crate) fn note(text: impl Into<SharedString>, colour: Rgba) -> Div {
    div().text_color(colour).child(text.into())
}

pub(crate) fn text_box(
    id: impl Into<ElementId>,
    text: &str,
    width: f32,
    focused: bool,
    monospace: bool,
    p: &Palette,
) -> Stateful<Div> {
    let caret = if focused { "|" } else { "" };
    div()
        .id(id)
        .h(px(24.0))
        .w(px(width))
        .px(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(if focused { p.accent } else { p.control })
        .bg(p.field)
        .cursor_text()
        .when(monospace, |d| d.font_family("monospace"))
        .child(SharedString::from(text.to_owned()))
        .child(div().text_color(p.accent).child(caret))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_combo(
    id: &'static str,
    text: &str,
    width: f32,
    focused: bool,
    open: bool,
    p: &Palette,
    on_text: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_arrow: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .w(px(width))
        .h(px(24.0))
        .flex()
        .flex_row()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(if focused || open { p.accent } else { p.control })
        .bg(p.field)
        .child(
            div()
                .id((id, 0usize))
                .flex_1()
                .px(px(6.0))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_text()
                .child(SharedString::from(text.to_owned()))
                .child(
                    div()
                        .text_color(p.accent)
                        .child(if focused { "|" } else { "" }),
                )
                .on_click(on_text),
        )
        .child(
            div()
                .id((id, 1usize))
                .w(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(chevron(p.text))
                .on_click(on_arrow),
        )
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
                .overflow_hidden()
                .whitespace_nowrap()
                .child(text),
        )
        .child(chevron(p.text))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn popup_list<V: 'static>(
    id: &'static str,
    at: Option<(f32, f32)>,
    width: f32,
    entries: &[String],
    current: Option<usize>,
    p: &Palette,
    cx: &mut Context<V>,
    on_pick: impl Fn(&mut V, Option<usize>, &mut Window, &mut Context<V>) + Clone + 'static,
) -> AnyElement {
    let mut list = div()
        .id(id)
        .occlude()
        .min_w(px(width))
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.line)
        .bg(p.panel)
        .shadow_md()
        .flex()
        .flex_col();
    for (ix, entry) in entries.iter().enumerate() {
        let pick = on_pick.clone();
        let chosen = current == Some(ix);
        list = list.child(
            div()
                .id((id, ix))
                .h(px(24.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .when(chosen, |d| d.bg(p.raised))
                .hover(|s| s.bg(p.hover))
                .child(SharedString::from(entry.clone()))
                .on_click(cx.listener(move |this, _, window, cx| pick(this, Some(ix), window, cx))),
        );
    }
    let close = on_pick.clone();
    list = list.on_mouse_down_out(cx.listener(move |this, _, window, cx| {
        cx.stop_propagation();
        close(this, None, window, cx);
    }));
    let mut placed = anchored().snap_to_window_with_margin(px(4.0));
    if let Some((x, y)) = at {
        placed = placed.position(point(px(x), px(y)));
    }
    deferred(placed.child(list))
        .with_priority(2)
        .into_any_element()
}

pub(crate) enum TextKey {
    Insert(String),
    Backspace,
    Enter,
    Escape,
    Tab,
    Other,
}

pub(crate) fn text_key(ev: &KeyDownEvent) -> TextKey {
    let ks = &ev.keystroke;
    match ks.key.as_str() {
        "backspace" => TextKey::Backspace,
        "enter" => TextKey::Enter,
        "escape" => TextKey::Escape,
        "tab" => TextKey::Tab,
        _ if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform => TextKey::Other,
        _ => match ks.key_char.as_deref() {
            Some(c) if !c.is_empty() && !c.chars().any(char::is_control) => {
                TextKey::Insert(c.to_owned())
            }
            _ => TextKey::Other,
        },
    }
}

pub(crate) fn chevron(colour: Rgba) -> impl IntoElement {
    chevron_pointing(colour, false)
}

pub(crate) fn chevron_pointing(colour: Rgba, up: bool) -> impl IntoElement {
    let dy = if up { px(-1.75) } else { px(1.75) };
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let c = bounds.center();
            let mut path = gpui::PathBuilder::stroke(px(1.5));
            path.move_to(gpui::point(c.x - px(3.5), c.y - dy));
            path.line_to(gpui::point(c.x, c.y + dy));
            path.line_to(gpui::point(c.x + px(3.5), c.y - dy));
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .size(px(10.0))
    .flex_none()
}
