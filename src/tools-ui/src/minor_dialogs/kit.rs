use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity,
    FocusHandle, Focusable, FontWeight, Global, Hsla, IntoElement, ParentElement as _,
    ScrollHandle, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, EditableComboBox, FieldError, ScrollBar, Segment, SegmentedButtons,
    SpinBox, TextField,
};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, LocaleDirectionExt as _, Modality,
    active_theme, colour_to_rgba, open_dialog_window, program_direction, shell_window_of,
};
use hikari_theme::{Colour, IconBridge, Roles, TypeRole, UiFont, UiFontStyled as _};

use crate::with_app_i18n;

pub(crate) const BODY_MARGIN: f32 = 24.0;
pub(crate) const BODY_SPACING: f32 = 12.0;
pub(crate) const DEMI_BOLD: FontWeight = FontWeight::SEMIBOLD;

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
    pub raised: Hsla,
    pub field: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub select: Hsla,
    pub danger: Hsla,
    pub roles: Roles,
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let roles = active_theme(cx).roles;
        let c = |v| Hsla::from(colour_to_rgba(v));
        Self {
            raised: c(roles.raised()),
            field: c(roles.field()),
            text: c(roles.text()),
            muted: c(roles.muted()),
            line: c(roles.line()),
            select: c(roles.select()),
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
    fn body_width(&self) -> f32 {
        let width = self.natural_width();
        if width > 0.0 {
            (width - 2.0 * BODY_MARGIN).max(0.0)
        } else {
            width
        }
    }
    /// qt-final's `initialFocus`.
    fn initial_focus(&self, _cx: &App) -> Option<FocusHandle> {
        None
    }
    /// Whether qt-final focuses it again with a bare `forceActiveFocus()`, which draws no ring.
    fn plain_initial_focus(&self) -> bool {
        false
    }
    /// qt-final's `defaultButton`, while it is enabled.
    fn default_button(&self, _cx: &App) -> Option<FocusHandle> {
        None
    }
    fn press_enter(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    fn closed(&mut self, _cx: &mut App) {}
    /// qt-final's `onClosing`, under the rules of `DialogWindowSpec::admit_close`.
    fn admit_close(&mut self, _cx: &mut Context<Self>) -> bool {
        true
    }
    /// How far below its natural height a resizable dialog may shrink.
    fn shrink_height(&self) -> f32 {
        0.0
    }
}

#[derive(Default)]
struct OpenDialogs(HashMap<(WindowId, &'static str), DialogWindowHandle>);

impl Global for OpenDialogs {}

pub(crate) fn is_open(id: &'static str, shell: WindowId, cx: &App) -> bool {
    cx.try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(&(shell, id)))
        .is_some_and(|h| h.is_open(cx))
}

pub(crate) fn raise_if_open(id: &'static str, shell: WindowId, cx: &mut App) -> bool {
    if !is_open(id, shell, cx) {
        return false;
    }
    let handle = cx.global::<OpenDialogs>().0[&(shell, id)].clone();
    handle.raise(cx);
    true
}

pub(crate) fn close_dialog(id: &'static str, shell: WindowId, cx: &mut App) {
    finish(id, shell, false, cx);
}

pub(crate) fn finish(id: &'static str, shell: WindowId, accepted: bool, cx: &mut App) {
    let handle = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(&(shell, id)).cloned());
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
    shell: WindowId,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    cx.defer(move |cx| open_deferred(id, modal, shell, cx, build));
}

// MUST KILL: commands run inside the opener's update, which leaves that window unborrowable until it returns
fn open_deferred<V: DialogBody + 'static>(
    id: &'static str,
    modal: bool,
    shell: WindowId,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    if raise_if_open(id, shell, cx) {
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
    candidates.retain(|window| shell_window_of(window.window_id(), cx) == Some(shell));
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
                    let v = view.read(cx);
                    let mut spec = DialogWindowSpec::new(id, v.title(cx));
                    spec.resizable = v.resizable();
                    spec.initial_focus = v.initial_focus(cx);
                    spec.plain_initial_focus = v.plain_initial_focus();
                    spec.default_button = v.default_button(cx);
                    spec.modality = if modal {
                        Modality::Window
                    } else {
                        Modality::None
                    };
                    spec.shrink.height = px(v.shrink_height());
                    let closing_view = view.downgrade();
                    spec.admit_close = Some(Rc::new(move |cx| {
                        closing_view
                            .update(cx, |view, cx| view.admit_close(cx))
                            .unwrap_or(true)
                    }));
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
        cx.default_global::<OpenDialogs>()
            .0
            .insert((shell, id), handle);
    }
}

pub(crate) fn body_column(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(BODY_SPACING))
        .text_align_for(program_direction(cx))
}

/// A row that starts on the side a line starts in the program's language.
pub(crate) fn mirrored_row(cx: &App) -> Div {
    div().flex().flex_row_for(program_direction(cx))
}

/// A caption and its field, in the order a [`caption_grid`] takes them.
pub(crate) fn caption_cells(
    caption: impl IntoElement,
    field: impl IntoElement,
    cx: &App,
) -> [AnyElement; 2] {
    let caption = caption.into_any_element();
    if program_direction(cx).is_rtl() {
        [mirrored_row(cx).child(field).into_any_element(), caption]
    } else {
        [caption, field.into_any_element()]
    }
}

pub(crate) fn caption_grid(cx: &App) -> Div {
    div()
        .grid()
        .grid_cols_max_content(2)
        .when(program_direction(cx).is_rtl(), |d| d.justify_end())
}

/// The scroll bar of a list that fills a positioned frame.
pub(crate) fn list_bar(id: &'static str, scroll: &ScrollHandle, cx: &App) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .end_for(program_direction(cx), px(0.0))
        .child(ScrollBar::vertical(id, scroll))
}

pub(crate) fn label(text: impl Into<SharedString>) -> Div {
    div().flex_none().child(text.into())
}

pub(crate) fn menu_heading(text: impl Into<SharedString>, inset: bool, cx: &App) -> Div {
    div()
        .when(inset, |d| d.px(px(12.0)))
        .pt(px(4.0))
        .pb(px(2.0))
        .type_role(TypeRole::NOTE_BOLD, cx)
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
    name: SharedString,
    state: &Entity<InputState>,
    width: Option<f32>,
    monospace: bool,
    enabled: bool,
    cx: &App,
) -> Div {
    let mut field = TextField::new(("text-field", state.entity_id()), state)
        .aria_label(name)
        .disabled(!enabled);
    if monospace {
        let font = UiFont::current(cx);
        field = field.font(font.mono_family, f32::from(font.size));
    }
    sized(width).child(field)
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
    name: SharedString,
    description: Option<SharedString>,
    state: &Entity<InputState>,
    items: &[SharedString],
    width: f32,
) -> Div {
    let field = EditableComboBox::new(id, state, items.to_vec()).aria_label(name);
    sized(Some(width)).child(match description {
        Some(description) => field.aria_description(description),
        None => field,
    })
}

pub(crate) fn combo(
    id: &'static str,
    name: SharedString,
    items: &[SharedString],
    current: Option<usize>,
    width: Option<f32>,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    sized(width).child(
        ComboBox::new(id, items.to_vec(), current)
            .aria_label(name)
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
    mirrored_row(cx)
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
