use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Global,
    Keystroke, Pixels, Render, SharedString, Subscription, Window, accesskit, div, prelude::*, px,
};
use hikari_hotkeys::{HotkeyAnswer, HotkeyConflict};
use hikari_i18n::FluentArgs;
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use crate::adapters::I18nEntity;
use crate::controls::{Button, ComboBox, Popover, control_scope, icon_element};
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::key_router::RECORDS_KEYS_CONTEXT;
use crate::keymap::{
    HotkeyCapture, HotkeyWindow, PressDetails, capture_hotkey, capture_refusal_text,
    display_shortcut, hotkey_label, hotkey_name, hotkey_symbol, pressed_keystroke,
};
use crate::overlays::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, Modality, open_dialog_window,
};
use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Splits a display shortcut (for example `"Ctrl+Shift+Num++"`) into individual keycap tokens.
pub fn split_key_parts(text: &str) -> Vec<&str> {
    const MODIFIERS: [&str; 5] = ["Ctrl", "Shift", "Alt", "Meta", "Num"];
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('+') {
        if at == 0 || at + 1 == rest.len() || !MODIFIERS.contains(&&rest[..at]) {
            break;
        }
        parts.push(&rest[..at]);
        rest = &rest[at + 1..];
    }
    parts.push(rest);
    parts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyCaptureMode {
    Anchored(Bounds<Pixels>),
    Window,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyCaptureConflict {
    pub message: String,
    pub can_switch: bool,
    pub can_set_anyway: bool,
    pub commands: Vec<String>,
}

impl From<&HotkeyConflict> for HotkeyCaptureConflict {
    fn from(conflict: &HotkeyConflict) -> Self {
        Self {
            message: conflict.message.clone(),
            can_switch: conflict.can_switch,
            can_set_anyway: conflict.can_set_anyway,
            commands: conflict.commands.clone(),
        }
    }
}

pub type HotkeyCaptureCallback =
    Box<dyn FnMut(String, HotkeyWindow, &mut HotkeyCapturePopup, &mut Context<HotkeyCapturePopup>)>;
pub type HotkeyConflictCallback = Box<dyn FnOnce(HotkeyAnswer, &mut App)>;
pub type HotkeyClearCallback = Box<dyn FnOnce(&mut App)>;
pub type CustomCaptureValidator =
    Arc<dyn Fn(&Keystroke, HotkeyWindow, Option<i32>) -> Option<String> + Send + Sync>;

pub struct HotkeyCaptureRequest {
    pub action_name: String,
    pub default_window: HotkeyWindow,
    pub offer_windows: bool,
    pub command_id: Option<i32>,
    pub mode: HotkeyCaptureMode,
    pub on_capture: Option<HotkeyCaptureCallback>,
    pub on_clear: Option<HotkeyClearCallback>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyCaptureEvent {
    Opened,
    Captured { accel: String, window: HotkeyWindow },
    Answered(HotkeyAnswer),
    Cleared,
    Cancelled,
}

/// Interactive shortcut capture form, in a popover or its own dialog window, with inline refusals and conflict prompts.
pub struct HotkeyCapturePopup {
    opened: bool,
    mode: HotkeyCaptureMode,
    action_name: String,
    default_window: HotkeyWindow,
    selected_window: HotkeyWindow,
    offer_windows: bool,
    command_id: Option<i32>,
    keys: String,
    refusal: String,
    conflict: Option<HotkeyCaptureConflict>,
    asking: bool,
    on_capture: Option<HotkeyCaptureCallback>,
    on_answer: Option<HotkeyConflictCallback>,
    on_clear: Option<HotkeyClearCallback>,
    custom_validator: Option<CustomCaptureValidator>,
    keys_focus: FocusHandle,
    window_choice_focus: FocusHandle,
    dialog: Option<DialogWindowHandle>,
    i18n: Entity<I18nEntity>,
    _keys: Subscription,
}

impl EventEmitter<HotkeyCaptureEvent> for HotkeyCapturePopup {}

impl HotkeyCapturePopup {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let popup = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let taken = popup
                .update(cx, |popup, cx| {
                    popup.keys_focus.is_focused(window)
                        && popup.handle_keystroke(
                            &event.keystroke,
                            PressDetails::of(event, window),
                            cx,
                        )
                })
                .unwrap_or(false);
            if taken {
                cx.stop_propagation();
            }
        });
        Self {
            opened: false,
            mode: HotkeyCaptureMode::Window,
            action_name: String::new(),
            default_window: HotkeyWindow::Global,
            selected_window: HotkeyWindow::Global,
            offer_windows: true,
            command_id: None,
            keys: String::new(),
            refusal: String::new(),
            conflict: None,
            asking: false,
            on_capture: None,
            on_answer: None,
            on_clear: None,
            custom_validator: None,
            keys_focus: cx.focus_handle().tab_stop(true),
            window_choice_focus: cx.focus_handle().tab_stop(false),
            dialog: None,
            i18n,
            _keys: keys,
        }
    }

    pub fn set_custom_validator(&mut self, validator: Option<CustomCaptureValidator>) {
        self.custom_validator = validator;
    }

    pub fn is_open(&self) -> bool {
        self.opened
    }

    pub fn mode(&self) -> HotkeyCaptureMode {
        self.mode
    }

    pub fn is_anchored(&self) -> bool {
        matches!(self.mode, HotkeyCaptureMode::Anchored(_))
    }

    pub fn offer_windows(&self) -> bool {
        self.offer_windows
    }

    pub fn selected_window(&self) -> HotkeyWindow {
        self.selected_window
    }

    pub fn set_selected_window(&mut self, window: HotkeyWindow, cx: &mut Context<Self>) {
        if self.selected_window != window {
            self.selected_window = window;
            cx.notify();
        }
    }

    pub fn action_name(&self) -> &str {
        &self.action_name
    }

    pub fn keys(&self) -> &str {
        &self.keys
    }

    pub fn refusal(&self) -> &str {
        &self.refusal
    }

    pub fn conflict(&self) -> Option<&HotkeyCaptureConflict> {
        self.conflict.as_ref()
    }

    pub fn keys_focus_handle(&self) -> &FocusHandle {
        &self.keys_focus
    }

    pub fn title(&self, cx: &App) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", self.action_name.clone());
        self.i18n.read(cx).format("hotkeys-keys-for", &args)
    }

    pub fn question_text(&self, cx: &App) -> Option<String> {
        let conflict = self.conflict.as_ref()?;
        if !conflict.commands.is_empty() {
            let mut args = FluentArgs::new();
            args.set("arg1", self.keys.clone());
            args.set("arg2", conflict.commands.join(", "));
            Some(
                self.i18n
                    .read(cx)
                    .format("hotkeys-is-already-used-by", &args),
            )
        } else {
            Some(conflict.message.clone())
        }
    }

    pub fn switch_button_label(&self, cx: &App) -> Option<String> {
        let conflict = self.conflict.as_ref()?;
        if !conflict.can_switch {
            return None;
        }
        let i18n = self.i18n.read(cx);
        if conflict.commands.len() == 1 {
            let mut args = FluentArgs::new();
            args.set("arg1", conflict.commands[0].clone());
            Some(i18n.format("hotkeys-swap-with", &args))
        } else {
            Some(i18n.get("hotkeys-swap").into_owned())
        }
    }

    pub fn delete_button_label(&self, cx: &App) -> Option<String> {
        let conflict = self.conflict.as_ref()?;
        let i18n = self.i18n.read(cx);
        if conflict.commands.len() == 1 {
            let mut args = FluentArgs::new();
            args.set("arg1", conflict.commands[0].clone());
            Some(i18n.format("hotkeys-take-it-from", &args))
        } else {
            Some(i18n.get("hotkeys-take-it").into_owned())
        }
    }

    pub fn set_anyway_button_label(&self, cx: &App) -> Option<String> {
        let conflict = self.conflict.as_ref()?;
        if !conflict.can_set_anyway {
            return None;
        }
        Some(self.i18n.read(cx).get("hotkeys-keep-both").into_owned())
    }

    /// Opens the capture form for `request` over `window` and focuses its key box.
    pub fn open(
        &mut self,
        request: HotkeyCaptureRequest,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.close_dialog(cx);
        self.opened = true;
        self.mode = request.mode;
        self.action_name = request.action_name;
        self.default_window = request.default_window;
        self.selected_window = request.default_window;
        self.offer_windows = request.offer_windows;
        self.command_id = request.command_id;
        self.keys.clear();
        self.refusal.clear();
        self.conflict = None;
        self.asking = false;
        self.on_capture = request.on_capture;
        self.on_answer = None;
        self.on_clear = request.on_clear;
        if let Some(window) = window {
            match self.mode {
                HotkeyCaptureMode::Anchored(_) => window.focus(&self.keys_focus, cx),
                HotkeyCaptureMode::Window => self.open_dialog(window, cx),
            }
        }
        cx.emit(HotkeyCaptureEvent::Opened);
        cx.notify();
    }

    fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let popup = cx.weak_entity();
        let mut spec = DialogWindowSpec::new("hotkeyCapture", self.title(cx));
        spec.modality = Modality::Window;
        spec.initial_focus = Some(self.keys_focus.clone());
        spec.plain_initial_focus = true;
        spec.on_reject = Some(Rc::new(move |_, cx| {
            popup.update(cx, |popup, cx| popup.cancel(cx)).ok();
        }));
        let form = cx.entity();
        self.dialog = open_dialog_window(window, cx, form, spec);
        if self.dialog.is_none() {
            self.close_internal(cx);
        }
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog.take() {
            dialog.accept(cx);
        }
    }

    /// Opens the capture window for a built-in command ID, resolving its localized display title automatically.
    pub(crate) fn capture_for_command(
        &mut self,
        command_id: i32,
        default_window: HotkeyWindow,
        offer_windows: bool,
        on_capture: HotkeyCaptureCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action_name = {
            let i18n = self.i18n.read(cx);
            hotkey_label(command_id, i18n.runtime())
                .map(|s| s.into_owned())
                .or_else(|| hotkey_name(command_id).map(str::to_owned))
                .or_else(|| hotkey_symbol(command_id).map(str::to_owned))
                .unwrap_or_else(|| command_id.to_string())
        };
        self.open(
            HotkeyCaptureRequest {
                action_name,
                default_window,
                offer_windows,
                command_id: Some(command_id),
                mode: HotkeyCaptureMode::Window,
                on_capture: Some(on_capture),
                on_clear: None,
            },
            Some(window),
            cx,
        );
    }

    /// Shows an inline conflict question on the open capture form and waits for `answer()`.
    pub fn ask(
        &mut self,
        conflict: HotkeyCaptureConflict,
        on_answer: HotkeyConflictCallback,
        cx: &mut Context<Self>,
    ) {
        self.conflict = Some(conflict);
        self.on_answer = Some(on_answer);
        self.asking = true;
        cx.notify();
    }

    /// Resolves the active conflict prompt with `answer` and closes the popup.
    pub fn answer(&mut self, answer: HotkeyAnswer, cx: &mut Context<Self>) -> bool {
        if !self.opened || self.conflict.is_none() {
            return false;
        }
        let cb = self.on_answer.take();
        self.close_internal(cx);
        cx.emit(HotkeyCaptureEvent::Answered(answer));
        cx.notify();
        if let Some(cb) = cb {
            cb(answer, &mut *cx);
        }
        true
    }

    /// Triggers the optional Clear callback and closes the popup.
    pub fn clear(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened {
            return false;
        }
        let Some(cb) = self.on_clear.take() else {
            return false;
        };
        self.close_internal(cx);
        cx.emit(HotkeyCaptureEvent::Cleared);
        cx.notify();
        cb(&mut *cx);
        true
    }

    /// Cancels capture, notifying any active conflict callback with [`HotkeyAnswer::Cancel`].
    pub fn cancel(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened {
            return false;
        }
        let cb = self.on_answer.take();
        self.close_internal(cx);
        cx.emit(HotkeyCaptureEvent::Cancelled);
        cx.notify();
        if let Some(cb) = cb {
            cb(HotkeyAnswer::Cancel, &mut *cx);
        }
        true
    }

    /// Handles a key press while the capture box is focused.
    fn handle_keystroke(
        &mut self,
        ks: &Keystroke,
        details: PressDetails,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.opened {
            return false;
        }
        let key_lower = ks.key.to_ascii_lowercase();
        let no_mods = !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && !ks.modifiers.platform;

        if self.conflict.is_some()
            && key_lower == "tab"
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            return false;
        }

        if key_lower == "escape" && no_mods {
            self.cancel(cx);
            return true;
        }

        self.on_answer = None;
        self.conflict = None;

        let pressed = pressed_keystroke(ks, details);
        if let Some(validator) = self.custom_validator.as_ref()
            && let Some(message) = validator(&pressed, self.selected_window, self.command_id)
        {
            self.refusal = message;
            self.keys.clear();
            cx.notify();
            return true;
        }

        match capture_hotkey(&pressed, self.selected_window, self.command_id) {
            HotkeyCapture::Ignored => true,
            HotkeyCapture::Refused(refusal) => {
                self.refusal =
                    capture_refusal_text(refusal, self.i18n.read(cx).runtime()).into_owned();
                self.keys.clear();
                cx.notify();
                true
            }
            HotkeyCapture::Accepted(accel) => {
                self.refusal.clear();
                let shown = display_shortcut(&accel);
                self.keys = if shown.is_empty() {
                    accel.clone()
                } else {
                    shown
                };
                let effective_window = if self.offer_windows {
                    self.selected_window
                } else {
                    self.default_window
                };
                self.asking = false;
                let callback = self.on_capture.take();
                cx.emit(HotkeyCaptureEvent::Captured {
                    accel: accel.clone(),
                    window: effective_window,
                });
                if let Some(mut cb) = callback {
                    cb(accel, effective_window, self, cx);
                    if self.asking {
                        self.on_capture = Some(cb);
                    } else {
                        self.close_internal(cx);
                    }
                } else {
                    self.close_internal(cx);
                }
                cx.notify();
                true
            }
        }
    }

    fn close_internal(&mut self, cx: &mut Context<Self>) {
        self.close_dialog(cx);
        self.opened = false;
        self.asking = false;
        self.conflict = None;
        self.on_capture = None;
        self.on_answer = None;
        self.on_clear = None;
    }
}

impl Focusable for HotkeyCapturePopup {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.keys_focus.clone()
    }
}

impl DialogContent for HotkeyCapturePopup {}

const POPOVER_FORM_WIDTH: f32 = 288.0;
const WINDOW_FORM_WIDTH: f32 = 340.0;

impl Render for HotkeyCapturePopup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.opened {
            return div();
        }
        match self.mode {
            HotkeyCaptureMode::Window => self.form(WINDOW_FORM_WIDTH, window, cx),
            HotkeyCaptureMode::Anchored(anchor) => {
                let popover = Popover::new("hotkey-capture-popover", Some(anchor), self.title(cx))
                    .show_title(true)
                    .initial_focus(&self.keys_focus)
                    .on_keep(cancel_listener(cx))
                    .on_revert(cancel_listener(cx))
                    .child(self.form(POPOVER_FORM_WIDTH, window, cx));
                control_scope(div()).child(popover)
            }
        }
    }
}

fn cancel_listener(
    cx: &mut Context<HotkeyCapturePopup>,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let popup = cx.weak_entity();
    move |_, cx| {
        popup.update(cx, |popup, cx| popup.cancel(cx)).ok();
    }
}

impl HotkeyCapturePopup {
    fn text(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn form(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w(px(width))
            .type_role(TypeRole::BODY, cx)
            .text_align_for(self.i18n.read(cx).direction())
            .child(self.key_box(window, cx));
        if self.offer_windows {
            form = form.child(self.window_choice(cx));
        }
        if !self.refusal.is_empty() {
            form = form.child(self.warning(self.refusal.clone(), window, cx));
        }
        if let Some(question) = self.question_text(cx) {
            form = form
                .child(self.warning(question, window, cx))
                .child(self.conflict_answers(cx));
        }
        form.child(self.footer(cx))
    }

    fn key_box(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let muted = colour_to_rgba(roles.muted());
        let focused = self.keys_focus.is_focused(window);
        let value = if self.keys.is_empty() {
            self.text("hotkeys-press-the-keys-bd563124", cx)
        } else {
            SharedString::from(self.keys.clone())
        };
        let radius = px(ThemeMetrics::RADIUS);
        let mut keys = div()
            .id("hotkey-capture-keys")
            .key_context(RECORDS_KEYS_CONTEXT)
            .track_focus(&self.keys_focus)
            .role(accesskit::Role::TextInput)
            .aria_label(self.title(cx))
            .aria_value(value)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .h(px(48.0))
            .w_full()
            .rounded(radius)
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(if focused {
                roles.focus()
            } else {
                roles.line()
            }))
            .when(focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset(px(-1.0))
                        .rounded(radius)
                        .border_2()
                        .border_color(colour_to_rgba(roles.focus())),
                )
            });
        if self.keys.is_empty() {
            return keys.child(
                div()
                    .text_color(muted)
                    .child(self.text("hotkeys-press-the-keys-21f193b7", cx)),
            );
        }
        for (index, part) in split_key_parts(&self.keys).into_iter().enumerate() {
            if index > 0 {
                keys = keys.child(div().text_color(muted).child("+"));
            }
            keys = keys.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(28.0))
                    .px(px(10.0))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.control()))
                    .rounded(px(3.0))
                    .type_role(TypeRole::BODY_STRONG, cx)
                    .child(SharedString::from(part.to_owned())),
            );
        }
        keys
    }

    fn window_choice(&self, cx: &mut Context<Self>) -> Div {
        let names = HotkeyWindow::ALL
            .iter()
            .map(|window| self.text(window.fluent_id(), cx))
            .collect();
        let current = HotkeyWindow::ALL
            .iter()
            .position(|window| *window == self.selected_window);
        let popup = cx.weak_entity();
        let choice = ComboBox::new("hotkey-capture-window", names, current)
            .aria_label(self.text("hotkeys-window", cx))
            .track_focus(&self.window_choice_focus)
            .on_select(move |index, window, cx| {
                popup
                    .update(cx, |popup, cx| {
                        popup.set_selected_window(HotkeyWindow::ALL[index], cx);
                        window.focus(&popup.keys_focus, cx);
                    })
                    .ok();
            });
        div()
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .items_center()
            .gap(px(8.0))
            .child(self.text("hotkeys-in", cx))
            .child(div().flex_1().flex().flex_col().child(choice))
    }

    fn warning(&self, message: String, window: &Window, cx: &App) -> AnyElement {
        let colour = active_theme(cx).roles.warning();
        let message = SharedString::from(message);
        div()
            .id("hotkey-capture-warning")
            .role(accesskit::Role::Alert)
            .aria_label(message.clone())
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .items_start()
            .gap(px(8.0))
            .children(icon_element(
                "notice-warning",
                16.0,
                colour,
                false,
                window,
                cx,
            ))
            .child(div().flex_1().min_w_0().child(message))
            .into_any_element()
    }

    fn conflict_answers(&self, cx: &mut Context<Self>) -> Div {
        let popup = cx.weak_entity();
        let answer = |answer: HotkeyAnswer| {
            let popup = popup.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                popup.update(cx, |popup, cx| popup.answer(answer, cx)).ok();
            }
        };
        div()
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .flex_wrap()
            .gap(px(6.0))
            .children(self.switch_button_label(cx).map(|label| {
                Button::new("hotkey-capture-switch", label)
                    .primary()
                    .on_click(answer(HotkeyAnswer::Switch))
            }))
            .children(self.delete_button_label(cx).map(|label| {
                Button::new("hotkey-capture-delete", label).on_click(answer(HotkeyAnswer::Delete))
            }))
            .children(self.set_anyway_button_label(cx).map(|label| {
                Button::new("hotkey-capture-set-anyway", label)
                    .on_click(answer(HotkeyAnswer::SetAnyway))
            }))
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .items_center()
            .gap(px(6.0))
            .children(self.on_clear.is_some().then(|| {
                Button::new("hotkey-capture-clear", self.text("hotkeys-clear", cx))
                    .icon("clear")
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                        this.clear(cx);
                    }))
            }))
            .child(div().flex_1())
            .child(
                Button::new("hotkey-capture-cancel", self.text("hotkeys-cancel", cx)).on_click(
                    cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                        this.cancel(cx);
                    }),
                ),
            )
    }
}

/// Global handle holding the shared [`HotkeyCapturePopup`] overlay entity.
#[derive(Clone)]
pub struct HotkeyCaptureHandle(pub Entity<HotkeyCapturePopup>);

impl Global for HotkeyCaptureHandle {}
