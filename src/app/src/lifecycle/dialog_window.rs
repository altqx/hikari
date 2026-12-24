use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Div,
    Entity, FocusHandle, FontWeight, Global, Hsla, IntoElement, KeyDownEvent, ParentElement,
    Pixels, Render, ScrollHandle, SharedString, Size, Styled, TitlebarOptions, WeakEntity, Window,
    WindowBounds, WindowId, WindowKind, WindowOptions, accesskit, div, prelude::*, px, size,
};
use hikari_shell::controls::{
    self, Button, CheckBox, ControlColours, DialogCard, FooterRole, LinkButton, ScrollBar,
    focus_outline, footer_order, pressable, push_button_focused,
};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, FrameMode, GuideSurface, I18nHandle,
    LocaleChanged, LocaleDirectionExt as _, active_theme, dialog_text_size, frame_mode,
    granted_frame, has_guide_page, is_user_guide_key, open_dialog_window, open_guide,
    program_direction, resize_edges,
};
use hikari_theme::{Colour, IconBridge, UiFont, UiFontStyled as _};

struct HostedDialog {
    handle: DialogWindowHandle,
    view: Box<dyn Any>,
}

#[derive(Default)]
struct OpenDialogs {
    windows: HashMap<&'static str, AnyWindowHandle>,
    frames: HashMap<WindowId, WeakEntity<DialogFrame>>,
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
    pub closable: bool,
    pub activate: bool,
}

type MayClose = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

struct DialogFrame {
    id: &'static str,
    title: SharedString,
    resizable: bool,
    closable: bool,
    may_close: Option<MayClose>,
    view: Option<AnyView>,
}

impl DialogFrame {
    fn may_close(frame: &WeakEntity<Self>, window: &mut Window, cx: &mut App) -> bool {
        let Some(frame) = frame.upgrade() else {
            return true;
        };
        let frame = frame.read(cx);
        if !frame.closable {
            return false;
        }
        let may_close = frame.may_close.clone();
        may_close.is_none_or(|may_close| may_close(window, cx))
    }
}

impl Render for DialogFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut card = DialogCard::new(self.id, self.title.clone())
            .windowed(granted_frame(window, cx))
            .direction(program_direction(cx))
            .whole_body();
        if has_guide_page(GuideSurface::Window, self.id) {
            let id = self.id;
            card = card.title_button(
                "help",
                tr(cx, "main-window-help-6d7d018d"),
                move |_, _, cx| {
                    open_guide(GuideSurface::Window, id, cx);
                },
            );
        }
        if self.resizable {
            let maximized = window.is_maximized();
            let label = if maximized {
                "main-window-restore"
            } else {
                "main-window-maximise"
            };
            card = card.zoom_button(maximized, tr(cx, label));
        }
        if self.closable {
            let frame = cx.entity().downgrade();
            card = card.on_close(tr(cx, "main-window-close"), move |_, window, cx| {
                if Self::may_close(&frame, window, cx) {
                    window.remove_window();
                }
            });
        }
        let view = self.view.clone();
        let card = card.body(div().flex_1().min_h_0().w_full().children(view));
        div()
            .relative()
            .size_full()
            .ui_font(cx)
            .child(card)
            .when(self.resizable, |root| {
                root.children(resize_edges(window, cx))
            })
    }
}

fn frame_of(window: &Window, cx: &App) -> Option<WeakEntity<DialogFrame>> {
    let dialogs = cx.try_global::<OpenDialogs>()?;
    let id = window.window_handle().window_id();
    dialogs.frames.get(&id).cloned()
}

pub(crate) fn ask_before_close(
    window: &Window,
    cx: &mut App,
    may_close: impl Fn(&mut Window, &mut App) -> bool + 'static,
) {
    if let Some(frame) = frame_of(window, cx) {
        let _ = frame.update(cx, |frame, _| frame.may_close = Some(Rc::new(may_close)));
    }
}

pub(crate) fn set_title(title: SharedString, window: &mut Window, cx: &mut App) {
    window.set_window_title(&title);
    if let Some(frame) = frame_of(window, cx) {
        cx.defer(move |cx| {
            let _ = frame.update(cx, |frame, cx| {
                frame.title = title;
                cx.notify();
            });
        });
    }
}

fn frame_room(frame: FrameMode) -> Size<Pixels> {
    let border = if cfg!(windows) { 0.0 } else { 2.0 };
    match frame {
        FrameMode::Custom => size(px(border), px(DialogCard::TITLE_BAR_HEIGHT + border)),
        FrameMode::System => Size::default(),
    }
}

pub(crate) fn framed_size(content: Size<Pixels>, window: &Window, cx: &App) -> Size<Pixels> {
    content + frame_room(granted_frame(window, cx))
}

/// Opens a top-level dialog window centred over the main window, or raises the one already open.
pub(crate) fn open_dialog<V: Render + 'static>(
    spec: DialogSpec,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    let frame = frame_mode(cx);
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

    let dialog_size = size(px(spec.width), px(spec.height)) + frame_room(frame);
    let bounds = match dialogs.main_bounds {
        Some(owner) => {
            hikari_dock::opened_on_screen(Bounds::centered_at(owner.center(), dialog_size), cx)
        }
        None => Bounds::centered(None, dialog_size, cx),
    };
    super::telemetry::dialog_opened(spec.id, cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(spec.title.clone()),
            appears_transparent: frame == FrameMode::Custom,
            ..Default::default()
        }),
        focus: spec.activate,
        show: true,
        kind: WindowKind::Floating,
        is_movable: true,
        is_resizable: spec.resizable,
        is_minimizable: false,
        window_min_size: Some(bounds.size),
        window_decorations: Some(frame.decorations()),
        ..Default::default()
    };
    let id = spec.id;
    let root = DialogFrame {
        id,
        title: spec.title,
        resizable: spec.resizable,
        closable: spec.closable,
        may_close: None,
        view: None,
    };
    let opened = cx.open_window(options, move |window, cx| {
        let handle = window.window_handle();
        let window_id = handle.window_id();
        let root = cx.new(|_| root);
        let dialogs = cx.default_global::<OpenDialogs>();
        dialogs.opening.remove(id);
        dialogs.windows.insert(id, handle);
        dialogs.frames.insert(window_id, root.downgrade());
        cx.on_window_closed(move |cx, closed| {
            if closed == window_id && cx.has_global::<OpenDialogs>() {
                let dialogs = cx.global_mut::<OpenDialogs>();
                dialogs.frames.remove(&window_id);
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
        let closing = root.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            DialogFrame::may_close(&closing, window, cx)
        });
        let view = cx.new(|cx| build(window, cx));
        root.update(cx, |root, _| root.view = Some(view.into()));
        root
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
        set_title(title(cx), window, cx);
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
        .text_size(dialog_text_size(11.0, cx))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette(cx).muted)
        .child(text)
}

/// A row that starts at the side the program language reads from.
pub(crate) fn row(cx: &App) -> Div {
    div().flex().flex_row_for(program_direction(cx))
}

type Toggle = Rc<dyn Fn(&mut Window, &mut App)>;

/// The header of qt-final's `FormSection`: Space, Enter and a click fold the section.
#[derive(IntoElement)]
pub(crate) struct SectionToggle {
    id: &'static str,
    title: SharedString,
    summary: SharedString,
    open: bool,
    on_toggle: Toggle,
}

impl SectionToggle {
    pub fn new(
        id: &'static str,
        title: SharedString,
        summary: SharedString,
        open: bool,
        on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id,
            title,
            summary,
            open,
            on_toggle: Rc::new(on_toggle),
        }
    }
}

pub(crate) fn section_toggle_height(cx: &App) -> f32 {
    (f32::from(UiFont::label_height(cx)) + 2.0).max(20.0)
}

impl RenderOnce for SectionToggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        let dir = program_direction(cx);
        let chevron = match (self.open, dir.is_rtl()) {
            (true, _) => "chevron-down",
            (false, true) => "chevron-left",
            (false, false) => "chevron-right",
        };
        let glyph = icon(chevron, 16.0, p.raw_text, p.raw_text, window, cx);
        let head = row(cx)
            .id(self.id)
            .role(accesskit::Role::Button)
            .aria_label(self.title.clone())
            .aria_toggled(if self.open {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            })
            .relative()
            .items_center()
            .gap(px(4.0))
            .h(px(section_toggle_height(cx)))
            .min_w_0()
            .cursor_pointer()
            .children(glyph.map(|glyph| div().flex_none().child(glyph)))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::BOLD)
                    .child(self.title),
            )
            .child(
                div()
                    .ms_for(dir, px(4.0))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_align_by(&self.summary)
                    .text_color(p.muted)
                    .child(self.summary),
            );
        let on_enter = Rc::clone(&self.on_toggle);
        let on_press = self.on_toggle;
        let (head, ring) = pressable(
            &self.id.into(),
            head,
            move |window, cx| on_press(window, cx),
            window,
            cx,
        );
        head.on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
                on_enter(window, cx);
                cx.stop_propagation();
            }
        })
        .when(ring, |head| {
            head.child(focus_outline(4.0, 0.0, &ControlColours::active(cx)))
        })
    }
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
    let mut column = div().size_full().flex().flex_col().child(body);
    if has_footer {
        let mut leading = row(cx).items_center().gap(px(8.0));
        for child in chrome.leading {
            leading = leading.child(child);
        }
        let mut closing = row(cx).items_center().gap(px(8.0));
        for child in chrome.buttons {
            closing = closing.child(child);
        }
        column = column.child(
            row(cx)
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
    let root = div()
        .track_focus(focus)
        .key_context("HikariDialog")
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if is_user_guide_key(&event.keystroke, window, cx) {
                super::open_user_guide(Some(&*window), cx);
                cx.stop_propagation();
                return;
            }
            if event.keystroke.modifiers.modified() {
                return;
            }
            match event.keystroke.key.as_str() {
                "escape" => on_escape(window, cx),
                "enter" if !push_button_focused(window, cx) => on_enter(window, cx),
                _ => return,
            }
            cx.stop_propagation();
        })
        .size_full()
        .flex()
        .flex_col()
        .bg(p.panel)
        .text_color(p.text)
        .text_align_for(program_direction(cx))
        .child(LabelLines(column));
    controls::control_scope(div().size_full()).child(root)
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

pub(crate) fn footer_button_height(cx: &App) -> f32 {
    controls::CONTROL_HEIGHT.max(f32::from(UiFont::label_height(cx)) + 6.0)
}

pub(crate) fn grow_window(height: f32, window: &mut Window, cx: &App) {
    let width = window.bounds().size.width;
    let height = framed_size(size(width, px(height)), window, cx).height;
    if window.bounds().size.height < height {
        hikari_dock::resize_on_screen(window, size(width, height), cx);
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
