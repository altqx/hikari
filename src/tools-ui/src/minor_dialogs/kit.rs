use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity,
    Focusable, FontWeight, Global, Hsla, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, EditableComboBox, FieldError, Segment, SegmentedButtons, SpinBox,
    TextField,
};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, Modality, active_theme, colour_to_rgba,
    open_dialog_window,
};
use hikari_theme::{Colour, IconBridge, Roles};

use crate::with_app_i18n;

pub(crate) const BODY_MARGIN: f32 = 24.0;
pub(crate) const BODY_SPACING: f32 = 12.0;
pub(crate) const FONT_PX: f32 = 13.0;
pub(crate) const SMALL_FONT_PX: f32 = 12.0;
pub(crate) const DEMI_BOLD: FontWeight = FontWeight::SEMIBOLD;

pub(crate) fn mono_family(cx: &App) -> SharedString {
    let configured = cx
        .try_global::<hikari_shell::FontRegistry>()
        .and_then(|r| r.mono_family().map(|f| SharedString::from(f.to_owned())));
    configured.unwrap_or_else(|| {
        SharedString::new_static(if cfg!(windows) {
            "Consolas"
        } else if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            "DejaVu Sans Mono"
        })
    })
}

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    with_app_i18n(cx, |i18n| SharedString::from(i18n.get(id).into_owned()))
}

pub(crate) fn tr_args(cx: &App, id: &str, args: &[(&str, hikari_i18n::FluentValue<'_>)]) -> String {
    let mut fluent = hikari_i18n::FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    with_app_i18n(cx, |i18n| i18n.format(id, &fluent))
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub panel: Hsla,
    pub raised: Hsla,
    pub field: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub control: Hsla,
    pub select: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub danger: Hsla,
    pub roles: Roles,
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let roles = active_theme(cx).roles;
        let c = |v| Hsla::from(colour_to_rgba(v));
        Self {
            panel: c(roles.panel()),
            raised: c(roles.raised()),
            field: c(roles.field()),
            text: c(roles.text()),
            muted: c(roles.muted()),
            line: c(roles.line()),
            control: c(roles.control()),
            select: c(roles.select()),
            hover: c(roles.hover()),
            pressed: c(roles.pressed()),
            danger: c(roles.danger()),
            roles,
        }
    }
}

pub(crate) fn icon(
    role: &str,
    size_px: f32,
    tint: Colour,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let accent = active_theme(cx).roles.accent();
    IconBridge::try_global(cx)
        .and_then(|b| b.icon_element(role, px(size_px), tint, accent, false, window))
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size_px)).into_any_element())
}

pub(crate) trait DialogBody: DialogContent + Focusable {
    fn title(&self, cx: &App) -> SharedString;
    fn natural_width(&self) -> f32;
    fn resizable(&self) -> bool {
        false
    }
    fn flush(&self) -> bool {
        false
    }
    fn body_width(&self) -> f32 {
        let width = self.natural_width();
        if width > 0.0 && !self.flush() {
            (width - 2.0 * BODY_MARGIN).max(0.0)
        } else {
            width
        }
    }
    fn press_enter(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    fn closed(&mut self, _cx: &mut App) {}
}

#[derive(Default)]
struct OpenDialogs(HashMap<&'static str, DialogWindowHandle>);

impl Global for OpenDialogs {}

pub(crate) fn is_open(id: &str, cx: &App) -> bool {
    cx.try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(id))
        .is_some_and(|h| h.is_open(cx))
}

pub(crate) fn raise_if_open(id: &'static str, cx: &mut App) -> bool {
    if !is_open(id, cx) {
        return false;
    }
    let handle = cx.global::<OpenDialogs>().0[id].clone();
    handle.raise(cx);
    true
}

pub(crate) fn close_dialog(id: &'static str, cx: &mut App) {
    finish(id, false, cx);
}

pub(crate) fn finish(id: &'static str, accepted: bool, cx: &mut App) {
    let handle = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(id).cloned());
    if let Some(handle) = handle {
        if accepted {
            handle.accept(cx);
        } else {
            handle.reject(cx);
        }
    }
}

pub(crate) fn open_dialog<V: DialogBody + 'static>(
    id: &'static str,
    modal: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    cx.defer(move |cx| open_deferred(id, modal, cx, build));
}

// MUST KILL: commands run inside the opener's update, which leaves that window unborrowable until it returns
fn open_deferred<V: DialogBody + 'static>(
    id: &'static str,
    modal: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    if raise_if_open(id, cx) {
        return;
    }
    let mut candidates: Vec<AnyWindowHandle> = Vec::new();
    if let Some(active) = cx.active_window() {
        candidates.push(active);
    }
    for window in cx.windows() {
        if !candidates.contains(&window) {
            candidates.push(window);
        }
    }
    let mut build = Some(build);
    let mut built: Option<(Entity<V>, DialogWindowSpec)> = None;
    let mut opened: Option<DialogWindowHandle> = None;
    for opener in candidates {
        let result = opener.update(cx, |_, window, cx| {
            let (view, spec) = match built.as_ref() {
                Some((view, spec)) => (view.clone(), spec.clone()),
                None => {
                    let build = build.take().expect("dialog builder called once");
                    let view = cx.new(|cx| build(window, cx));
                    cx.observe_release(&view, |view, cx| view.closed(cx))
                        .detach();
                    let (title, resizable, flush) = {
                        let v = view.read(cx);
                        (v.title(cx), v.resizable(), v.flush())
                    };
                    let mut spec = DialogWindowSpec::new(id, title);
                    spec.modality = if modal {
                        Modality::Window
                    } else {
                        Modality::None
                    };
                    spec.resizable = resizable;
                    spec.flush = flush;
                    let enter_view = view.downgrade();
                    spec.on_enter = Some(Rc::new(move |window, cx| {
                        let _ = enter_view.update(cx, |view, cx| view.press_enter(window, cx));
                    }));
                    built = Some((view.clone(), spec.clone()));
                    (view, spec)
                }
            };
            open_dialog_window(window, cx, view, spec)
        });
        if let Ok(Some(handle)) = result {
            opened = Some(handle);
            break;
        }
    }
    if let Some(handle) = opened {
        cx.default_global::<OpenDialogs>().0.insert(id, handle);
    }
}

pub(crate) fn body_column() -> Div {
    div().flex().flex_col().gap(px(BODY_SPACING))
}

pub(crate) fn label(text: impl Into<SharedString>) -> Div {
    div().flex_none().child(text.into())
}

pub(crate) fn menu_heading(text: impl Into<SharedString>, inset: bool, cx: &App) -> Div {
    div()
        .when(inset, |d| d.px(px(12.0)))
        .pt(px(4.0))
        .pb(px(2.0))
        .text_size(px((FONT_PX * 0.85).round()))
        .font_weight(FontWeight::BOLD)
        .text_color(Palette::of(cx).muted)
        .child(text.into())
}

pub(crate) fn heading(text: impl Into<SharedString>) -> Div {
    div().font_weight(DEMI_BOLD).child(text.into())
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let button = Button::new(id, text).disabled(!enabled).on_click(on_click);
    if primary { button.primary() } else { button }
}

pub(crate) fn icon_flat_button(
    id: impl Into<ElementId>,
    role: &str,
    text: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, text)
        .flat()
        .icon(SharedString::from(role.to_owned()))
        .on_click(on_click)
}

pub(crate) fn flat_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, text).flat().on_click(on_click)
}

pub(crate) fn checkbox(
    id: impl Into<ElementId>,
    text: Option<SharedString>,
    checked: bool,
    enabled: bool,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> CheckBox {
    CheckBox::new(id, text.unwrap_or_default())
        .checked(checked)
        .disabled(!enabled)
        .on_toggle(move |on, window, cx| on_toggle(&on, window, cx))
}

pub(crate) fn radio(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    checked: bool,
    enabled: bool,
    on_pick: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> CheckBox {
    CheckBox::radio(id, text)
        .checked(checked)
        .disabled(!enabled)
        .on_toggle(move |_, window, cx| on_pick(&(), window, cx))
}

pub(crate) fn segmented(
    id: &'static str,
    choices: Vec<SharedString>,
    current: usize,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> SegmentedButtons {
    SegmentedButtons::new(id, choices.into_iter().map(Segment::new).collect(), current)
        .on_activate(move |index, window, cx| on_pick(&index, window, cx))
}

fn sized(width: Option<f32>) -> Div {
    match width {
        Some(w) => div().w(px(w)).flex_none(),
        None => div().flex_1().min_w_0(),
    }
}

pub(crate) fn text_field(
    state: &Entity<InputState>,
    width: Option<f32>,
    monospace: bool,
    enabled: bool,
    cx: &App,
) -> Div {
    sized(width)
        .when(monospace, |d| d.font_family(mono_family(cx)))
        .child(TextField::new(("text-field", state.entity_id()), state).disabled(!enabled))
}

pub(crate) fn new_input(
    value: impl Into<SharedString>,
    placeholder: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let value: SharedString = value.into();
    cx.new(|cx| {
        let state = InputState::new(window, cx).default_value(value);
        match placeholder {
            Some(p) => state.placeholder(p),
            None => state,
        }
    })
}

pub(crate) fn input_text(state: &Entity<InputState>, cx: &App) -> String {
    state.read(cx).value().to_string()
}

pub(crate) fn spin_box(spin: &Entity<SpinBox>, width: f32) -> Div {
    div().w(px(width)).flex_none().child(spin.clone())
}

pub(crate) fn editable_combo(
    id: &'static str,
    state: &Entity<InputState>,
    items: &[SharedString],
    width: f32,
) -> Div {
    sized(Some(width)).child(EditableComboBox::new(id, state, items.to_vec()))
}

pub(crate) fn combo(
    id: &'static str,
    items: &[SharedString],
    current: Option<usize>,
    width: Option<f32>,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    sized(width).child(
        ComboBox::new(id, items.to_vec(), current)
            .on_select(move |index, window, cx| on_pick(&index, window, cx)),
    )
}

pub(crate) fn list_frame(cx: &App) -> Div {
    let p = Palette::of(cx);
    div()
        .bg(p.field)
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
}

pub(crate) fn notice(text: impl Into<SharedString>, error: bool, window: &Window, cx: &App) -> Div {
    let p = Palette::of(cx);
    let tint = if error {
        p.roles.danger()
    } else {
        p.roles.warning()
    };
    div()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .child(div().mt(px(2.0)).child(icon(
            if error {
                "notice-error"
            } else {
                "notice-warning"
            },
            14.0,
            tint,
            window,
            cx,
        )))
        .child(div().flex_1().child(text.into()))
}

pub(crate) fn field_error(text: impl Into<SharedString>) -> FieldError {
    FieldError::new("field-error", text)
}
