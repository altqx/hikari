use std::any::Any;
use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Div, Entity,
    FocusHandle, FontWeight, Global, Hsla, IntoElement, KeyDownEvent, ParentElement, Pixels,
    Render, ScrollHandle, SharedString, Styled, TitlebarOptions, WeakEntity, Window, WindowBounds,
    WindowKind, WindowOptions, div, prelude::*, px, size,
};
use hikari_shell::controls::{
    self, Button, CheckBox, FooterRole, LinkButton, ScrollBar, footer_order,
};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle, LocaleChanged, active_theme,
    is_user_guide_key, open_dialog_window,
};
use hikari_theme::{Colour, IconBridge, UiFont};

pub(crate) const BODY_TEXT_PX: f32 = controls::BODY_TEXT;

struct HostedDialog {
    handle: DialogWindowHandle,
    view: Box<dyn Any>,
}

#[derive(Default)]
struct OpenDialogs {
    windows: HashMap<&'static str, AnyWindowHandle>,
    hosted: HashMap<&'static str, HostedDialog>,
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
    crate::windows::last_used(cx).or_else(|| cx.try_global::<OpenDialogs>().and_then(|d| d.main))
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
    let dialogs = cx.try_global::<OpenDialogs>()?;
    dialogs
        .windows
        .iter()
        .find(|(_, h)| h.window_id() == handle.window_id())
        .map(|(id, _)| *id)
        .or_else(|| {
            dialogs
                .hosted
                .iter()
                .find(|(_, entry)| {
                    entry.handle.is_open(cx)
                        && entry
                            .handle
                            .window(cx)
                            .is_some_and(|w| w.window_id() == handle.window_id())
                })
                .map(|(id, _)| *id)
        })
}

pub(crate) fn handle(id: &str, cx: &App) -> Option<AnyWindowHandle> {
    let dialogs = cx.try_global::<OpenDialogs>()?;
    dialogs.windows.get(id).copied().or_else(|| {
        let entry = dialogs.hosted.get(id)?;
        if entry.handle.is_open(cx) {
            entry.handle.window(cx)
        } else {
            None
        }
    })
}

pub(crate) fn hosted_view<V: 'static>(id: &str, cx: &App) -> Option<Entity<V>> {
    let entry = cx.try_global::<OpenDialogs>()?.hosted.get(id)?;
    if !entry.handle.is_open(cx) {
        return None;
    }
    entry.view.downcast_ref::<WeakEntity<V>>()?.upgrade()
}

pub(crate) fn is_open(id: &str, cx: &App) -> bool {
    cx.try_global::<OpenDialogs>().is_some_and(|d| {
        d.windows.contains_key(id)
            || d.hosted
                .get(id)
                .is_some_and(|entry| entry.handle.is_open(cx))
    })
}

pub(crate) fn any_open(cx: &App) -> bool {
    cx.try_global::<OpenDialogs>().is_some_and(|d| {
        !d.windows.is_empty() || d.hosted.values().any(|entry| entry.handle.is_open(cx))
    })
}

pub(crate) fn close(id: &str, cx: &mut App) {
    let handle = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.windows.get(id).copied());
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        return;
    }
    let hosted = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.hosted.get(id).map(|e| e.handle.clone()));
    if let Some(handle) = hosted
        && handle.is_open(cx)
    {
        handle.reject(cx);
    }
}

pub(crate) fn accept(id: &str, cx: &mut App) {
    let hosted = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.hosted.get(id).map(|e| e.handle.clone()));
    if let Some(handle) = hosted
        && handle.is_open(cx)
    {
        handle.accept(cx);
    }
}

fn install_hosted<V: DialogContent>(
    id: &'static str,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> (Entity<V>, DialogWindowSpec),
) {
    let (view, spec) = build(window, cx);
    let weak = view.downgrade();
    if let Some(handle) = open_dialog_window(window, cx, view, spec) {
        cx.default_global::<OpenDialogs>().hosted.insert(
            id,
            HostedDialog {
                handle,
                view: Box::new(weak),
            },
        );
    }
}

/// Opens a dialog on the shared `DialogHost` over the main window, or raises it if open.
pub(crate) fn open_hosted<V: DialogContent>(
    id: &'static str,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> (Entity<V>, DialogWindowSpec) + 'static,
) {
    if let Some(existing) = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.hosted.get(id).map(|e| e.handle.clone()))
        && existing.is_open(cx)
    {
        existing.raise(cx);
        return;
    }
    let Some(opener) = main_window(cx) else {
        return;
    };
    let mut build = Some(build);
    let opened = opener.update(cx, |_, window, cx| {
        if let Some(build) = build.take() {
            install_hosted(id, window, cx, build);
        }
    });
    if opened.is_err()
        && let Some(build) = build.take()
    {
        cx.defer(move |cx| {
            if let Some(existing) = cx
                .try_global::<OpenDialogs>()
                .and_then(|d| d.hosted.get(id).map(|e| e.handle.clone()))
                && existing.is_open(cx)
            {
                existing.raise(cx);
                return;
            }
            let _ = opener.update(cx, |_, window, cx| {
                install_hosted(id, window, cx, build);
            });
        });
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
    super::telemetry::dialog_opened(spec.id, cx);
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

pub(crate) fn retitle_with_language<V: 'static>(
    title: impl Fn(&App) -> SharedString + 'static,
    window: &Window,
    cx: &mut Context<V>,
) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.subscribe_in(&i18n, window, move |_, _, _: &LocaleChanged, window, cx| {
        window.set_window_title(&title(cx));
        cx.notify();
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
    pub control: Hsla,
    pub raw_text: Colour,
    pub raw_accent: Colour,
    pub raw_warning: Colour,
    pub raw_danger: Colour,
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
        control: c(roles.control()),
        raw_text: roles.text(),
        raw_accent: roles.accent(),
        raw_warning: roles.warning(),
        raw_danger: roles.danger(),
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

pub(crate) fn primary_button(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    _cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, label)
        .primary()
        .disabled(!enabled)
        .on_click(on_click)
}

/// The dialog's default button; `focus` gets Tab focus when the dialog opens, so its ring shows and Enter clicks it.
pub(crate) fn default_button(
    id: &'static str,
    label: SharedString,
    focus: &FocusHandle,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, label)
        .primary()
        .track_focus(focus)
        .on_click(on_click)
}

pub(crate) fn plain_button(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    _cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, label).disabled(!enabled).on_click(on_click)
}

pub(crate) fn danger_button(
    id: &'static str,
    label: SharedString,
    _cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, label).danger().on_click(on_click)
}

pub(crate) fn icon_text_button(
    id: &'static str,
    icon_role: &str,
    label: SharedString,
    enabled: bool,
    _window: &Window,
    _cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, label)
        .icon(SharedString::from(icon_role.to_owned()))
        .min_width(0.0)
        .disabled(!enabled)
        .on_click(on_click)
}

pub(crate) fn link_button(
    id: &'static str,
    icon_role: &str,
    label: SharedString,
    _window: &Window,
    _cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> LinkButton {
    LinkButton::new(id, label)
        .icon(SharedString::from(icon_role.to_owned()))
        .on_click(on_click)
}

pub(crate) fn check_box(
    id: impl Into<gpui::ElementId>,
    checked: bool,
    label: SharedString,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> CheckBox {
    CheckBox::new(id, label)
        .checked(checked)
        .on_toggle(move |_, window, cx| on_toggle(window, cx))
}

/// Footer buttons in Qt's `DialogButtonBox` order for their roles.
pub(crate) fn footer(buttons: Vec<(FooterRole, AnyElement)>) -> Vec<AnyElement> {
    let roles: Vec<FooterRole> = buttons.iter().map(|(role, _)| *role).collect();
    let mut slots: Vec<Option<AnyElement>> = buttons.into_iter().map(|(_, b)| Some(b)).collect();
    footer_order(&roles)
        .into_iter()
        .filter_map(|i| slots[i].take())
        .collect()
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
    let root_focus = focus.clone();
    let mut column = div().size_full().flex().flex_col().child(body);
    if has_footer {
        let mut leading = div().flex().items_center().gap(px(8.0));
        for child in chrome.leading {
            leading = leading.child(child);
        }
        let mut closing = div().flex().items_center().gap(px(8.0));
        for child in chrome.buttons {
            closing = closing.child(child);
        }
        column = column.child(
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
        column = column.child(div().h(px(24.0)));
    }
    div()
        .track_focus(focus)
        .key_context("HikariDialog")
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if is_user_guide_key(&event.keystroke, window, cx) {
                super::open_user_guide(Some(&*window), cx);
                cx.stop_propagation();
                return;
            }
            match event.keystroke.key.as_str() {
                "escape" => on_escape(window, cx),
                "enter" if root_focus.is_focused(window) => on_enter(window, cx),
                _ => return,
            }
            cx.stop_propagation();
        })
        .size_full()
        .flex()
        .flex_col()
        .bg(p.panel)
        .text_color(p.text)
        .child(LabelLines(controls::control_scope(column)))
}

/// A hosted dialog's body in the program font.
pub(crate) fn body_text(content: Div) -> impl IntoElement {
    LabelLines(content)
}

/// The program font with every text, larger headings too, at its own font height as Qt lays it out.
#[derive(IntoElement)]
struct LabelLines(Div);

impl RenderOnce for LabelLines {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let font = UiFont::current(cx);
        self.0
            .font_family(font.family)
            .text_size(font.size)
            .line_height(gpui::relative(font.line_height / font.size))
    }
}

pub(crate) fn close_window(window: &mut Window) {
    window.remove_window();
}

pub(crate) fn scroll_list(
    container: Div,
    id: &'static str,
    scroll: &ScrollHandle,
    bar: ScrollBar,
    end_margin: f32,
    rows: Vec<AnyElement>,
) -> Div {
    let list = div()
        .id(id)
        .absolute()
        .inset_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .py(px(end_margin))
        .children(rows);
    controls::scroll_area(container, list, bar)
}

pub(crate) fn field_box(cx: &App) -> Div {
    let p = palette(cx);
    div().bg(p.field).border_1().border_color(p.line)
}
