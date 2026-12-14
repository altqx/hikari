use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Div,
    FocusHandle, FontWeight, Global, Hsla, IntoElement, KeyDownEvent, ParentElement, Pixels,
    Render, SharedString, Stateful, Styled, TitlebarOptions, Window, WindowBounds, WindowKind,
    WindowOptions, div, prelude::*, px, size,
};
use hikari_shell::{I18nHandle, active_theme};
use hikari_theme::{Colour, IconBridge, ThemeMetrics};

pub(crate) const BODY_TEXT_PX: f32 = 13.0;

// MUST KILL: becomes hikari_shell::UiFont::label_height(cx) (W15); 15 is Liberation Sans, this host's Tahoma.
pub(crate) fn label_height(_cx: &App) -> Pixels {
    px(15.0)
}

#[derive(Default)]
struct OpenDialogs {
    windows: HashMap<&'static str, AnyWindowHandle>,
    main: Option<AnyWindowHandle>,
    main_bounds: Option<Bounds<Pixels>>,
    opening: HashSet<&'static str>,
}

impl Global for OpenDialogs {}

pub(crate) fn set_main_window(window: &Window, cx: &mut App) {
    let dialogs = cx.default_global::<OpenDialogs>();
    dialogs.main = Some(window.window_handle());
    dialogs.main_bounds = Some(window.bounds());
}

pub(crate) fn note_opener(window: Option<&mut Window>, cx: &mut App) {
    if let Some(window) = window
        && main_window(cx)
            .is_some_and(|main| main.window_id() == window.window_handle().window_id())
    {
        cx.default_global::<OpenDialogs>().main_bounds = Some(window.bounds());
    }
}

pub(crate) fn main_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<OpenDialogs>().and_then(|d| d.main)
}

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => SharedString::from(i18n.0.read(cx).get(id).into_owned()),
        None => SharedString::from(id.to_owned()),
    }
}

pub(crate) fn tr_args(cx: &App, id: &str, args: &[(&str, String)]) -> SharedString {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return SharedString::from(id.to_owned());
    };
    let mut fluent = hikari_i18n::FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    SharedString::from(i18n.0.read(cx).format(id, &fluent))
}

pub(crate) fn tr_count(cx: &App, id: &str, count: i64, args: &[(&str, String)]) -> SharedString {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return SharedString::from(id.to_owned());
    };
    let mut fluent = hikari_i18n::FluentArgs::new();
    fluent.set("count", count);
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    SharedString::from(i18n.0.read(cx).format(id, &fluent))
}

pub(crate) fn id_of(handle: AnyWindowHandle, cx: &App) -> Option<&'static str> {
    cx.try_global::<OpenDialogs>()?
        .windows
        .iter()
        .find(|(_, h)| h.window_id() == handle.window_id())
        .map(|(id, _)| *id)
}

pub(crate) fn handle(id: &str, cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<OpenDialogs>()?.windows.get(id).copied()
}

pub(crate) fn is_open(id: &str, cx: &App) -> bool {
    cx.try_global::<OpenDialogs>()
        .is_some_and(|d| d.windows.contains_key(id))
}

pub(crate) fn close(id: &str, cx: &mut App) {
    let handle = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.windows.get(id).copied());
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

pub(crate) struct DialogSpec {
    pub id: &'static str,
    pub title: SharedString,
    pub width: f32,
    pub height: f32,
    pub resizable: bool,
    pub activate: bool,
}

/// Opens a top-level dialog window centred over the main window, or raises the one already open.
pub(crate) fn open_dialog<V: Render + 'static>(
    spec: DialogSpec,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    let dialogs = cx.default_global::<OpenDialogs>();
    if dialogs.opening.contains(spec.id) {
        return;
    }
    if let Some(handle) = dialogs.windows.get(spec.id).copied() {
        if spec.activate {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        return;
    }
    dialogs.opening.insert(spec.id);

    let dialog_size = size(px(spec.width), px(spec.height));
    let bounds = match dialogs.main_bounds {
        Some(owner) => Bounds::centered_at(owner.center(), dialog_size),
        None => Bounds::centered(None, dialog_size, cx),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(spec.title),
            ..Default::default()
        }),
        focus: spec.activate,
        show: true,
        kind: WindowKind::Floating,
        is_movable: true,
        is_resizable: spec.resizable,
        is_minimizable: false,
        window_min_size: Some(dialog_size),
        ..Default::default()
    };
    let id = spec.id;
    let opened = cx.open_window(options, move |window, cx| {
        let handle = window.window_handle();
        let dialogs = cx.default_global::<OpenDialogs>();
        dialogs.opening.remove(id);
        dialogs.windows.insert(id, handle);
        let window_id = handle.window_id();
        cx.on_window_closed(move |cx, closed| {
            if closed == window_id && cx.has_global::<OpenDialogs>() {
                let dialogs = cx.global_mut::<OpenDialogs>();
                if dialogs
                    .windows
                    .get(id)
                    .is_some_and(|h| h.window_id() == window_id)
                {
                    dialogs.windows.remove(id);
                }
            }
        })
        .detach();
        cx.new(|cx| build(window, cx))
    });
    cx.spawn(async move |cx| {
        if opened.await.is_err() {
            let _ = cx.update(|cx| cx.default_global::<OpenDialogs>().opening.remove(id));
        }
    })
    .detach();
}

pub(crate) struct Palette {
    pub panel: Hsla,
    pub field: Hsla,
    pub raised: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub danger: Hsla,
    pub control: Hsla,
    pub disabled: Hsla,
    pub focus: Hsla,
    pub raw_text: Colour,
    pub raw_accent: Colour,
    pub raw_warning: Colour,
    pub raw_danger: Colour,
    pub raw_muted: Colour,
}

pub(crate) fn palette(cx: &App) -> Palette {
    let roles = active_theme(cx).roles;
    let c = |colour: Colour| -> Hsla { colour.to_hsla() };
    Palette {
        panel: c(roles.panel()),
        field: c(roles.field()),
        raised: c(roles.raised()),
        text: c(roles.text()),
        muted: c(roles.muted()),
        line: c(roles.line()),
        accent: c(roles.accent()),
        on_accent: c(roles.on_accent()),
        hover: c(roles.hover()),
        pressed: c(roles.pressed()),
        danger: c(roles.danger()),
        control: c(roles.control()),
        disabled: c(roles.disabled()),
        focus: c(roles.focus()),
        raw_text: roles.text(),
        raw_accent: roles.accent(),
        raw_warning: roles.warning(),
        raw_danger: roles.danger(),
        raw_muted: roles.muted(),
    }
}

pub(crate) fn over(base: Hsla, top: Hsla) -> Hsla {
    let (b, t) = (base.to_rgb(), top.to_rgb());
    let mix = |under: f32, above: f32| under + (above - under) * t.a;
    gpui::Rgba {
        r: mix(b.r, t.r),
        g: mix(b.g, t.g),
        b: mix(b.b, t.b),
        a: b.a,
    }
    .into()
}

pub(crate) fn darker(colour: Hsla, factor: f32) -> Hsla {
    Hsla {
        l: (colour.l / factor).clamp(0.0, 1.0),
        ..colour
    }
}

pub(crate) fn icon(
    role: &str,
    logical: f32,
    colour: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let bridge = IconBridge::try_global(cx)?;
    bridge
        .icon_element(role, px(logical), colour, accent, false, window)
        .map(IntoElement::into_any_element)
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

fn button_base(id: &'static str, enabled: bool, filled: bool, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let dark = p.panel.l < 0.5;
    let base = div()
        .id(id)
        .min_w(px(80.0))
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(ThemeMetrics::RADIUS));
    if filled && enabled {
        let hover = darker(p.accent, if dark { 1.1 } else { 1.15 });
        let down = darker(p.accent, if dark { 1.25 } else { 1.35 });
        base.bg(p.accent)
            .text_color(p.on_accent)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(down))
    } else if !enabled {
        let base = base
            .border_1()
            .border_color(if filled { p.line } else { p.disabled })
            .text_color(p.disabled);
        if filled {
            base.font_weight(FontWeight::SEMIBOLD)
        } else {
            base
        }
    } else {
        let (hover, pressed) = (over(p.raised, p.hover), over(p.raised, p.pressed));
        base.bg(p.raised)
            .border_1()
            .border_color(p.control)
            .text_color(p.text)
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
    }
}

fn clickable(
    button: Stateful<Div>,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    if !enabled {
        return button;
    }
    let handler: ClickHandler = Box::new(on_click);
    button
        .cursor_pointer()
        .on_click(move |event, window, cx| handler(event, window, cx))
}

pub(crate) fn primary_button(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    clickable(button_base(id, enabled, true, cx), enabled, on_click).child(label)
}

pub(crate) fn default_button(
    id: &'static str,
    label: SharedString,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let ring = palette(cx).focus;
    div()
        .relative()
        .flex_none()
        .child(primary_button(id, label, true, cx, on_click))
        .child(
            div()
                .absolute()
                .top(px(-1.0))
                .left(px(-1.0))
                .right(px(-1.0))
                .bottom(px(-1.0))
                .border_1()
                .border_color(ring),
        )
}

pub(crate) fn plain_button(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    clickable(button_base(id, enabled, false, cx), enabled, on_click).child(label)
}

pub(crate) fn danger_button(
    id: &'static str,
    label: SharedString,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let danger = p.danger;
    let base = div()
        .id(id)
        .min_w(px(80.0))
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(p.raised)
        .border_1()
        .border_color(danger)
        .text_color(danger)
        .hover(move |s| s.bg(danger.opacity(0.12)))
        .active(move |s| s.bg(danger.opacity(0.24)));
    clickable(base, true, on_click).child(label)
}

pub(crate) fn icon_text_button(
    id: &'static str,
    icon_role: &str,
    label: SharedString,
    enabled: bool,
    window: &Window,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let colour = if enabled { p.raw_text } else { p.raw_muted };
    let mut button =
        clickable(button_base(id, enabled, false, cx), enabled, on_click).min_w(px(0.0));
    if let Some(glyph) = icon(icon_role, 16.0, colour, p.raw_accent, window, cx) {
        button = button.child(glyph);
    }
    button.child(label)
}

pub(crate) fn link_button(
    id: &'static str,
    icon_role: &str,
    label: SharedString,
    window: &Window,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let mut row = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(2.0))
        .text_color(p.accent)
        .cursor_pointer()
        .hover(|s| s.underline())
        .on_click(on_click);
    if let Some(glyph) = icon(icon_role, 14.0, p.raw_accent, p.raw_accent, window, cx) {
        row = row.child(glyph);
    }
    row.child(label)
}

pub(crate) fn check_box(
    id: impl Into<gpui::ElementId>,
    checked: bool,
    label: SharedString,
    cx: &App,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let ink = p.on_accent;
    let mark = div()
        .size(px(14.0))
        .flex_none()
        .rounded(px(3.0))
        .border_1()
        .border_color(if checked { p.accent } else { p.control })
        .bg(if checked { p.accent } else { p.field })
        .when(checked, |s| {
            s.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let at = |x: f32, y: f32| bounds.origin + gpui::point(px(x), px(y));
                        let mut path = gpui::PathBuilder::stroke(px(1.6));
                        path.move_to(at(3.0, 6.8));
                        path.line_to(at(6.0, 9.8));
                        path.line_to(at(11.4, 4.0));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, ink);
                        }
                    },
                )
                .size_full(),
            )
        });
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(24.0))
        .cursor_pointer()
        .child(mark)
        .child(label)
        .on_click(move |_: &ClickEvent, window, cx| on_toggle(window, cx))
}

pub(crate) fn section_label(text: SharedString, cx: &App) -> Div {
    div()
        .text_size(px(BODY_TEXT_PX * 11.0 / 13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette(cx).muted)
        .child(text)
}

pub(crate) struct DialogChrome {
    pub body: Vec<AnyElement>,
    pub leading: Vec<AnyElement>,
    pub buttons: Vec<AnyElement>,
    pub flush: bool,
}

/// Lays out a Qt `DialogWindow`: a 24 px padded body column (spacing 12) and a footer row.
pub(crate) fn dialog_chrome(
    chrome: DialogChrome,
    focus: &FocusHandle,
    cx: &App,
    on_escape: impl Fn(&mut Window, &mut App) + 'static,
    on_enter: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let p = palette(cx);
    let pad = if chrome.flush { 0.0 } else { 24.0 };
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .flex_1()
        .min_h_0()
        .pt(px(pad))
        .px(px(pad));
    for child in chrome.body {
        body = body.child(child);
    }
    let has_footer = !chrome.buttons.is_empty() || !chrome.leading.is_empty();
    let mut root = div()
        .track_focus(focus)
        .key_context("HikariDialog")
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            match event.keystroke.key.as_str() {
                "escape" => on_escape(window, cx),
                "enter" => on_enter(window, cx),
                _ => return,
            }
            cx.stop_propagation();
        })
        .size_full()
        .flex()
        .flex_col()
        .bg(p.panel)
        .text_color(p.text)
        .text_size(px(BODY_TEXT_PX))
        .line_height(gpui::relative(f32::from(label_height(cx)) / BODY_TEXT_PX))
        .child(body);
    if has_footer {
        let mut leading = div().flex().items_center().gap(px(8.0));
        for child in chrome.leading {
            leading = leading.child(child);
        }
        let mut closing = div().flex().items_center().gap(px(8.0));
        for child in chrome.buttons {
            closing = closing.child(child);
        }
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .p(px(24.0))
                .child(leading)
                .child(div().flex_1())
                .child(closing),
        );
    } else {
        root = root.child(div().h(px(24.0)));
    }
    root
}

pub(crate) fn close_window(window: &mut Window) {
    window.remove_window();
}

pub(crate) fn field_box(cx: &App) -> Div {
    let p = palette(cx);
    div().bg(p.field).border_1().border_color(p.line)
}
