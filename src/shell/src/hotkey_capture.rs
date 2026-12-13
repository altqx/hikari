use std::sync::Arc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Global, KeyDownEvent, Keystroke,
    MouseButton, Pixels, Point, Render, SharedString, Window, div, prelude::*, px,
};
use hikari_hotkeys::{HotkeyAnswer, HotkeyConflict};
use hikari_i18n::FluentArgs;
use hikari_theme::ThemeMetrics;

use crate::adapters::I18nEntity;
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::keymap::{
    HotkeyCapture, HotkeyWindow, capture_hotkey, capture_refusal_text, display_shortcut,
    hotkey_label, hotkey_name, hotkey_symbol,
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
    Anchored(Point<Pixels>),
    Compact,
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

/// Interactive shortcut capture popup supporting anchored and compact modes, inline refusals, and conflict prompts.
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
    actions_focus: FocusHandle,
    i18n: Entity<I18nEntity>,
}

impl EventEmitter<HotkeyCaptureEvent> for HotkeyCapturePopup {}

impl HotkeyCapturePopup {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            opened: false,
            mode: HotkeyCaptureMode::Compact,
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
            keys_focus: cx.focus_handle(),
            actions_focus: cx.focus_handle(),
            i18n,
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

    pub fn is_compact(&self) -> bool {
        matches!(self.mode, HotkeyCaptureMode::Compact)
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

    pub fn actions_focus_handle(&self) -> &FocusHandle {
        &self.actions_focus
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

    /// Opens the popup to capture a shortcut for `request`, focusing the capture box when `window` is provided.
    pub fn open(
        &mut self,
        request: HotkeyCaptureRequest,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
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
        if let Some(win) = window {
            win.focus(&self.keys_focus, cx);
        }
        cx.emit(HotkeyCaptureEvent::Opened);
        cx.notify();
    }

    /// Opens the capture popup for a built-in command ID, resolving its localized display title automatically.
    #[allow(clippy::too_many_arguments)]
    pub fn capture_for_command(
        &mut self,
        command_id: i32,
        default_window: HotkeyWindow,
        offer_windows: bool,
        mode: HotkeyCaptureMode,
        on_capture: HotkeyCaptureCallback,
        on_clear: Option<HotkeyClearCallback>,
        window: Option<&mut Window>,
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
                mode,
                on_capture: Some(on_capture),
                on_clear,
            },
            window,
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
        self.close_internal();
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
        self.close_internal();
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
        self.close_internal();
        cx.emit(HotkeyCaptureEvent::Cancelled);
        cx.notify();
        if let Some(cb) = cb {
            cb(HotkeyAnswer::Cancel, &mut *cx);
        }
        true
    }

    /// Handles a key press while the capture box is focused.
    pub fn handle_key_down(
        &mut self,
        ks: &Keystroke,
        window: Option<&mut Window>,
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
            if let Some(win) = window {
                win.focus(&self.actions_focus, cx);
            }
            cx.notify();
            return true;
        }

        if key_lower == "escape" && no_mods {
            self.cancel(cx);
            return true;
        }

        self.on_answer = None;
        self.conflict = None;

        if let Some(validator) = self.custom_validator.as_ref()
            && let Some(message) = validator(ks, self.selected_window, self.command_id)
        {
            self.refusal = message;
            self.keys.clear();
            cx.notify();
            return true;
        }

        match capture_hotkey(ks, self.selected_window, self.command_id) {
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
                        self.close_internal();
                    }
                } else {
                    self.close_internal();
                }
                cx.notify();
                true
            }
        }
    }

    fn close_internal(&mut self) {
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

impl Render for HotkeyCapturePopup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.opened {
            return div();
        }
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let dir = self.i18n.read(cx).direction();
        let title_text = SharedString::from(self.title(cx));
        let placeholder_text = SharedString::from(
            self.i18n
                .read(cx)
                .get("hotkeys-press-the-keys-21f193b7")
                .into_owned(),
        );
        let in_label = SharedString::from(self.i18n.read(cx).get("hotkeys-in").into_owned());
        let clear_label = SharedString::from(self.i18n.read(cx).get("hotkeys-clear").into_owned());
        let cancel_label =
            SharedString::from(self.i18n.read(cx).get("hotkeys-cancel").into_owned());
        let keys_focused = self.keys_focus.is_focused(window);

        let keys_box = {
            let mut box_el = div()
                .id("hotkey-capture-keys")
                .track_focus(&self.keys_focus)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .h(px(48.0))
                .w_full()
                .px(px(10.0))
                .bg(colour_to_rgba(roles.field()))
                .border_color(colour_to_rgba(if keys_focused {
                    roles.focus()
                } else {
                    roles.line()
                }))
                .rounded(px(ThemeMetrics::RADIUS))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if this.handle_key_down(&event.keystroke, Some(window), cx) {
                        cx.stop_propagation();
                    }
                }));
            box_el = if keys_focused {
                box_el.border_2()
            } else {
                box_el.border_1()
            };
            if self.keys.is_empty() {
                box_el = box_el.child(
                    div()
                        .text_sm()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(placeholder_text),
                );
            } else {
                for (index, part) in split_key_parts(&self.keys).into_iter().enumerate() {
                    if index > 0 {
                        box_el = box_el.child(
                            div()
                                .text_sm()
                                .text_color(colour_to_rgba(roles.muted()))
                                .child("+"),
                        );
                    }
                    box_el = box_el.child(
                        div()
                            .px(px(10.0))
                            .py(px(4.0))
                            .bg(colour_to_rgba(roles.raised()))
                            .border_1()
                            .border_color(colour_to_rgba(roles.control()))
                            .rounded(px(3.0))
                            .text_sm()
                            .text_color(colour_to_rgba(roles.text()))
                            .child(SharedString::from(part.to_owned())),
                    );
                }
            }
            box_el
        };

        let mut card = div()
            .id("hotkey-capture-card")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .w(px(if self.is_anchored() { 288.0 } else { 340.0 }))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir)
            .child(div().text_sm().child(title_text))
            .child(keys_box);

        if self.offer_windows {
            let mut scope_row = div()
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(in_label),
                );
            for win_scope in HotkeyWindow::ALL {
                let selected = self.selected_window == win_scope;
                let label =
                    SharedString::from(self.i18n.read(cx).get(win_scope.fluent_id()).into_owned());
                scope_row = scope_row.child(
                    div()
                        .id(SharedString::from(format!(
                            "hotkey-capture-window-{}",
                            win_scope.toml_table_name()
                        )))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(if selected {
                            roles.accent()
                        } else {
                            roles.control()
                        }))
                        .text_xs()
                        .text_color(colour_to_rgba(if selected {
                            roles.on_accent()
                        } else {
                            roles.text()
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.set_selected_window(win_scope, cx);
                                window.focus(&this.keys_focus, cx);
                            }),
                        )
                        .child(label),
                );
            }
            card = card.child(scope_row);
        }

        if !self.refusal.is_empty() {
            card = card.child(
                div()
                    .id("hotkey-capture-refusal")
                    .text_xs()
                    .text_color(colour_to_rgba(roles.warning()))
                    .child(SharedString::from(self.refusal.clone())),
            );
        }

        if let Some(question) = self.question_text(cx) {
            card = card.child(
                div()
                    .id("hotkey-capture-question")
                    .text_xs()
                    .text_color(colour_to_rgba(roles.warning()))
                    .child(SharedString::from(question)),
            );

            let mut buttons = div()
                .id("hotkey-capture-conflict-actions")
                .track_focus(&self.actions_focus)
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .gap(px(6.0));
            if let Some(label) = self.switch_button_label(cx) {
                buttons = buttons.child(
                    div()
                        .id("hotkey-capture-switch")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(roles.accent()))
                        .text_xs()
                        .text_color(colour_to_rgba(roles.on_accent()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.answer(HotkeyAnswer::Switch, cx);
                            }),
                        )
                        .child(SharedString::from(label)),
                );
            }
            if let Some(label) = self.delete_button_label(cx) {
                buttons = buttons.child(
                    div()
                        .id("hotkey-capture-delete")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(roles.control()))
                        .text_xs()
                        .text_color(colour_to_rgba(roles.text()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.answer(HotkeyAnswer::Delete, cx);
                            }),
                        )
                        .child(SharedString::from(label)),
                );
            }
            if let Some(label) = self.set_anyway_button_label(cx) {
                buttons = buttons.child(
                    div()
                        .id("hotkey-capture-set-anyway")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(roles.control()))
                        .text_xs()
                        .text_color(colour_to_rgba(roles.text()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.answer(HotkeyAnswer::SetAnyway, cx);
                            }),
                        )
                        .child(SharedString::from(label)),
                );
            }
            card = card.child(buttons);
        }

        let mut footer = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .gap(px(6.0));
        if self.on_clear.is_some() {
            footer = footer.child(
                div()
                    .id("hotkey-capture-clear")
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.control()))
                    .text_xs()
                    .text_color(colour_to_rgba(roles.text()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.clear(cx);
                        }),
                    )
                    .child(clear_label),
            );
        } else {
            footer = footer.child(div());
        }
        footer = footer.child(
            div()
                .id("hotkey-capture-cancel")
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(colour_to_rgba(roles.control()))
                .text_xs()
                .text_color(colour_to_rgba(roles.text()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.cancel(cx);
                    }),
                )
                .child(cancel_label),
        );
        card = card.child(footer);

        match self.mode {
            HotkeyCaptureMode::Anchored(origin) => {
                div().absolute().left(origin.x).top(origin.y).child(card)
            }
            HotkeyCaptureMode::Compact => div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        }
    }
}

/// Global handle holding the shared [`HotkeyCapturePopup`] overlay entity.
#[derive(Clone)]
pub struct HotkeyCaptureHandle(pub Entity<HotkeyCapturePopup>);

impl Global for HotkeyCaptureHandle {}
