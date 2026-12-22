use std::collections::{BTreeMap, HashSet, VecDeque};

use gpui::{
    AnyElement, AnyWindowHandle, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Pixels, Point, PromptButton, PromptLevel, PromptResponse, Render,
    ScrollHandle, SharedString, Size, Subscription, Window, div, prelude::*, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId as SettingsWindowId, ids};
use hikari_theme::UiFontStyled as _;

use hikari_a11y::ControlA11yExt;

use crate::adapters::{I18nEntity, SettingsChanged, SettingsEntity};
use crate::controls::{
    BODY_TEXT, Button, ButtonKind, CONTROL_HEIGHT, CheckBox, ControlColours, DialogCard,
    FooterRole, ScrollBar, ToolButton, control_scope, focus_as_tab, footer_order, rgba,
};
use crate::i18n_layout::{LayoutDirection, LocaleDirectionExt as _};
use crate::menu_placement::fit_menu_origin;
use crate::overlays::{
    close_dialog_window, dialog_window_root, measure_then_open, message_window_options, when_open,
};
use crate::theme_bridge::active_theme;
use crate::window_frame::{frame_mode, granted_frame};

/// Maximum height in logical pixels for expandable details in [`MessageBoxView`].
pub const MESSAGE_BOX_DETAILS_MAX_HEIGHT_PX: f32 = 220.0;
/// Maximum number of simultaneously visible toasts in [`ToastStackHost`].
pub const MAX_VISIBLE_TOAST_STACK: usize = 3;
/// Minimum tooltip timeout in milliseconds.
pub const MIN_TOOLTIP_TIMEOUT_MS: u64 = 10_000;

/// Severity level shared across message boxes, toasts, and inline bars.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NoticeSeverity {
    #[default]
    Info,
    Warning,
    Error,
}

impl NoticeSeverity {
    pub const fn icon_role(self) -> &'static str {
        match self {
            Self::Info => "notice-info",
            Self::Warning => "notice-warning",
            Self::Error => "notice-error",
        }
    }
}

/// Semantic role of a [`MessageChoice`] button.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MessageChoiceRole {
    #[default]
    Accept,
    Reject,
    Destructive,
}

/// One action button in a [`MessageBoxSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageChoice {
    pub id: String,
    pub label: String,
    pub role: MessageChoiceRole,
    pub is_default: bool,
}

impl MessageChoice {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        role: MessageChoiceRole,
        is_default: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            role,
            is_default,
        }
    }

    pub const fn is_danger_button(&self) -> bool {
        matches!(self.role, MessageChoiceRole::Destructive)
    }
}

/// Specification for a structured message box presented by [`MessageBoxView`] or [`MessageHost`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageBoxSpec {
    pub title: String,
    pub text: String,
    pub detail: Option<String>,
    pub severity: NoticeSeverity,
    pub dont_ask: bool,
    pub details: Option<String>,
    pub choices: Vec<MessageChoice>,
}

/// Outcome returned when a message box closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBoxOutcome {
    pub choice_id: String,
    pub dont_ask_again: bool,
}

/// Event emitted when [`MessageBoxView`] finishes with a user choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageBoxEvent {
    Finished(MessageBoxOutcome),
}

pub type MessageBoxCallback = Box<dyn FnOnce(MessageBoxOutcome) + 'static>;
pub type MessageHostCallback =
    Box<dyn FnOnce(MessageBoxOutcome, &mut MessageHost, &mut Context<MessageHost>) + 'static>;

struct ActiveMessage {
    spec: MessageBoxSpec,
    callback: Option<MessageBoxCallback>,
}

/// GPUI message box view enforcing named buttons, non-destructive defaults, and bounded details.
pub struct MessageBoxView {
    i18n: Entity<I18nEntity>,
    active: Option<ActiveMessage>,
    details_expanded: bool,
    dont_ask_checked: bool,
    focus_handle: FocusHandle,
    button_focus: Vec<FocusHandle>,
    focus_pending: bool,
    window: Option<AnyWindowHandle>,
    opening: bool,
    opener: Option<AnyWindowHandle>,
}

impl EventEmitter<MessageBoxEvent> for MessageBoxView {}

impl Focusable for MessageBoxView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MessageBoxView {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            i18n,
            active: None,
            details_expanded: false,
            dont_ask_checked: false,
            focus_handle: cx.focus_handle(),
            button_focus: Vec::new(),
            focus_pending: false,
            window: None,
            opening: false,
            opener: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.active.is_some()
    }

    pub fn spec(&self) -> Option<&MessageBoxSpec> {
        self.active.as_ref().map(|a| &a.spec)
    }

    pub fn title(&self) -> Option<&str> {
        self.spec().map(|s| s.title.as_str())
    }

    pub fn icon_role(&self) -> Option<&'static str> {
        self.spec().map(|s| s.severity.icon_role())
    }

    pub fn details_expanded(&self) -> bool {
        self.details_expanded
    }

    pub fn dont_ask_visible(&self) -> bool {
        self.spec().is_some_and(|s| s.dont_ask)
    }

    pub fn dont_ask_checked(&self) -> bool {
        self.dont_ask_checked
    }

    pub fn effective_choices(&self, cx: &gpui::App) -> Vec<MessageChoice> {
        let Some(spec) = self.spec() else {
            return Vec::new();
        };
        if !spec.choices.is_empty() {
            return spec.choices.clone();
        }
        let ok = self
            .i18n
            .read(cx)
            .runtime()
            .get("main-window-ok")
            .into_owned();
        vec![MessageChoice::new(
            "ok",
            ok,
            MessageChoiceRole::Accept,
            true,
        )]
    }

    /// Resolves the default button id, never selecting a [`MessageChoiceRole::Destructive`] choice.
    pub fn default_choice_id(&self, cx: &gpui::App) -> Option<String> {
        let choices = self.effective_choices(cx);
        if let Some(choice) = choices
            .iter()
            .find(|c| c.is_default && !c.is_danger_button())
        {
            return Some(choice.id.clone());
        }
        if let Some(reject) = choices
            .iter()
            .find(|c| matches!(c.role, MessageChoiceRole::Reject))
        {
            return Some(reject.id.clone());
        }
        choices
            .iter()
            .find(|c| !c.is_danger_button())
            .or_else(|| choices.first())
            .map(|c| c.id.clone())
    }

    /// Resolves the Escape button id: first `Reject` choice, else default choice.
    pub fn reject_choice_id(&self, cx: &gpui::App) -> Option<String> {
        let choices = self.effective_choices(cx);
        choices
            .iter()
            .find(|c| matches!(c.role, MessageChoiceRole::Reject))
            .map(|c| c.id.clone())
            .or_else(|| self.default_choice_id(cx))
    }

    /// Computes the bounded details viewport height (`<= 220 px`) for `line_height_px`.
    pub fn details_scroll_height_px(&self, line_height_px: f32) -> f32 {
        let Some(details) = self.spec().and_then(|s| s.details.as_deref()) else {
            return 0.0;
        };
        if !self.details_expanded {
            return 0.0;
        }
        let lines = details.lines().count().max(1) as f32;
        (lines * line_height_px).min(MESSAGE_BOX_DETAILS_MAX_HEIGHT_PX)
    }

    pub fn ask(
        &mut self,
        spec: MessageBoxSpec,
        callback: Option<MessageBoxCallback>,
        cx: &mut Context<Self>,
    ) {
        self.active = Some(ActiveMessage { spec, callback });
        self.focus_pending = true;
        self.details_expanded = false;
        self.dont_ask_checked = false;
        cx.notify();
    }

    pub fn toggle_details(&mut self, cx: &mut Context<Self>) {
        if self.spec().and_then(|s| s.details.as_ref()).is_some() {
            self.details_expanded = !self.details_expanded;
            cx.notify();
        }
    }

    pub fn toggle_dont_ask(&mut self, cx: &mut Context<Self>) {
        if self.dont_ask_visible() {
            self.dont_ask_checked = !self.dont_ask_checked;
            cx.notify();
        }
    }

    pub fn choose(&mut self, choice_id: &str, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        let outcome = MessageBoxOutcome {
            choice_id: choice_id.to_owned(),
            dont_ask_again: self.dont_ask_checked,
        };
        self.details_expanded = false;
        self.dont_ask_checked = false;
        self.opening = false;
        if let Some(dialog) = self.window.take() {
            close_dialog_window(dialog, self.opener, "", cx);
        }
        if let Some(cb) = active.callback {
            cb(outcome.clone());
        }
        cx.emit(MessageBoxEvent::Finished(outcome));
        cx.notify();
        true
    }

    pub fn press_enter(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.default_choice_id(cx) else {
            return false;
        };
        self.choose(&id, cx)
    }

    pub fn press_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.reject_choice_id(cx) else {
            return false;
        };
        self.choose(&id, cx)
    }
}

impl MessageChoiceRole {
    pub const fn footer_role(self) -> FooterRole {
        match self {
            Self::Accept => FooterRole::Accept,
            Self::Destructive => FooterRole::Destructive,
            Self::Reject => FooterRole::Reject,
        }
    }
}

/// `window.prompt` drawn as qt-final's `MessageBox`; install with [`install_prompt_builder`].
pub struct PromptBox {
    message: Entity<MessageBoxView>,
    ids: Vec<String>,
    _finished: Subscription,
}

impl EventEmitter<PromptResponse> for PromptBox {}

impl Focusable for PromptBox {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.message.read(cx).focus_handle.clone()
    }
}

impl Render for PromptBox {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // gpui draws a prompt beside the window's root view, so it inherits no text style.
        div().size_full().ui_font(cx).child(self.message.clone())
    }
}

fn prompt_spec(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    buttons: &[PromptButton],
) -> MessageBoxSpec {
    let default = buttons
        .iter()
        .position(|b| matches!(b, PromptButton::Ok(_)))
        .or_else(|| buttons.iter().position(|b| !b.is_cancel()));
    let choices = buttons
        .iter()
        .enumerate()
        .map(|(ix, button)| {
            let role = if button.is_cancel() {
                MessageChoiceRole::Reject
            } else {
                MessageChoiceRole::Accept
            };
            MessageChoice::new(
                ix.to_string(),
                button.label().to_string(),
                role,
                default == Some(ix),
            )
        })
        .collect();
    MessageBoxSpec {
        title: String::new(),
        text: message.to_owned(),
        detail: detail.map(str::to_owned),
        severity: match level {
            PromptLevel::Info => NoticeSeverity::Info,
            PromptLevel::Warning => NoticeSeverity::Warning,
            PromptLevel::Critical => NoticeSeverity::Error,
        },
        dont_ask: false,
        details: None,
        choices,
    }
}

/// Routes every `window.prompt` through [`PromptBox`] instead of gpui's built-in light prompt.
pub fn install_prompt_builder(cx: &mut gpui::App) {
    cx.set_prompt_builder(|level, message, detail, buttons, handle, window, cx| {
        let i18n = cx
            .try_global::<crate::seams_adapters::I18nHandle>()
            .map(|handle| handle.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        let spec = prompt_spec(level, message, detail, buttons);
        let ids = spec.choices.iter().map(|c| c.id.clone()).collect();
        let message = cx.new(|cx| {
            let mut view = MessageBoxView::new(i18n, cx);
            view.ask(spec, None, cx);
            view
        });
        let prompt = cx.new(|cx| PromptBox {
            _finished: cx.subscribe(&message, |this: &mut PromptBox, _, event, cx| {
                let MessageBoxEvent::Finished(outcome) = event;
                if let Some(ix) = this.ids.iter().position(|id| *id == outcome.choice_id) {
                    cx.emit(PromptResponse(ix));
                }
            }),
            message,
            ids,
        });
        handle.with_view(prompt, window, cx)
    });
}

impl Render for MessageBoxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.opener = Some(window.window_handle());
        let layer = div().id("hikari-message-box-layer");
        if self.window.is_some() || self.opening {
            return layer;
        }
        let (Some((title, card)), Some((_, again))) = (
            self.message_root(false, window, cx),
            self.message_root(false, window, cx),
        ) else {
            return layer;
        };
        self.opening = true;
        let view = cx.entity();
        let frame = frame_mode(cx);
        layer.child(measure_then_open([card, again], move |measured, cx| {
            let options = message_window_options(&measured, frame, title.clone(), cx);
            open_message_window(view, options, title, cx);
        }))
    }
}

impl MessageBoxView {
    fn message_root(
        &mut self,
        live: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, AnyElement)> {
        let spec = self.spec().cloned()?;
        let c = ControlColours::active(cx);
        let (details_label, dont_ask_label, copy_label, close_label) = {
            let i18n = self.i18n.read(cx);
            let runtime = i18n.runtime();
            (
                runtime.get("main-window-details").into_owned(),
                runtime.get("main-window-don-t-ask-again").into_owned(),
                runtime.get("main-window-copy-details").into_owned(),
                runtime.get("main-window-close").into_owned(),
            )
        };
        let dir = self.i18n.read(cx).direction();
        let choices = self.effective_choices(cx);
        let default_id = self.default_choice_id(cx);
        let entity = cx.entity();
        let ink = match spec.severity {
            NoticeSeverity::Error => c.danger,
            NoticeSeverity::Warning => c.warning,
            NoticeSeverity::Info => c.text,
        };

        let mut column = div()
            .flex_1()
            .min_w_0()
            .mt(px(4.0))
            .text_align_for(dir)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(BODY_TEXT * 14.0 / 13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(spec.text.clone()),
            );
        if let Some(detail) = spec.detail.clone().filter(|d| !d.is_empty()) {
            column = column.child(div().text_color(rgba(c.muted)).child(detail));
        }
        if spec.dont_ask {
            let toggler = entity.clone();
            column = column.child(
                div().mt(px(8.0)).child(
                    CheckBox::new("hikari-message-box-dont-ask", dont_ask_label)
                        .checked(self.dont_ask_checked)
                        .on_toggle(move |_, _, cx| {
                            toggler.update(cx, |this, cx| this.toggle_dont_ask(cx));
                        }),
                ),
            );
        }
        let mut icon_slot = div().flex_shrink_0();
        if let Some(icon) = message_icon(spec.severity, ink, window, cx) {
            icon_slot = icon_slot.child(icon);
        }
        let closer = entity.clone();
        let mut card = DialogCard::new("hikari-message-box-card", spec.title.clone())
            .windowed(granted_frame(window, cx))
            .direction(dir)
            .on_close(close_label, move |_, _, cx| {
                closer.update(cx, |this, cx| this.press_escape(cx));
            })
            .body(
                div()
                    .mt(px(8.0))
                    .w(px(420.0))
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(16.0))
                    .child(icon_slot)
                    .child(column),
            );
        if let Some(details) = spec.details.clone() {
            let expanded = self.details_expanded;
            let toggler = entity.clone();
            let mut disclosure = div()
                .id("hikari-message-box-disclosure")
                .role(gpui::accesskit::Role::Button)
                .aria_label(details_label.clone())
                .aria_expanded(expanded)
                .h(px(CONTROL_HEIGHT))
                .px(px(12.0))
                .rounded(px(4.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .hover({
                    let hover = c.hover;
                    move |s| s.bg(rgba(hover))
                })
                .on_click(move |_, _, cx| {
                    toggler.update(cx, |this, cx| this.toggle_details(cx));
                });
            if let Some(chevron) = message_icon_role(
                if expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.0,
                c.text,
                window,
                cx,
            ) {
                disclosure = disclosure.child(chevron);
            }
            disclosure = disclosure.child(details_label);
            let mut section = div()
                .map(|section| match dir {
                    LayoutDirection::Ltr => section.ml(px(48.0)),
                    LayoutDirection::Rtl => section.mr(px(48.0)),
                })
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().flex().flex_row_for(dir).child(disclosure));
            if expanded {
                let copied = details.clone();
                section = section.child(
                    div()
                        .relative()
                        .bg(rgba(c.field))
                        .border_1()
                        .border_color(rgba(c.line))
                        .child(
                            div()
                                .id("hikari-message-box-details-scroll")
                                .max_h(px(MESSAGE_BOX_DETAILS_MAX_HEIGHT_PX - 16.0))
                                .overflow_y_scroll()
                                .pl(px(10.0))
                                .pt(px(8.0))
                                .pb(px(8.0))
                                .pr(px(38.0))
                                .font_family("monospace")
                                .child(details),
                        )
                        .child(
                            div().absolute().top(px(4.0)).right(px(4.0)).child(
                                ToolButton::new("hikari-message-box-copy", "edit-copy", copy_label)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copied.clone(),
                                        ));
                                    }),
                            ),
                        ),
                );
            }
            card = card.body(section);
        }
        let roles: Vec<FooterRole> = choices.iter().map(|ch| ch.role.footer_role()).collect();
        while self.button_focus.len() < choices.len() {
            self.button_focus.push(cx.focus_handle().tab_stop(true));
        }
        let button_focus = self.button_focus[..choices.len()].to_vec();
        let default_index = choices
            .iter()
            .position(|ch| default_id.as_deref() == Some(ch.id.as_str()));
        if live
            && std::mem::take(&mut self.focus_pending)
            && let Some(index) = default_index
        {
            let first = button_focus[index].clone();
            window.defer(cx, move |window, cx| focus_as_tab(&first, window, cx));
        }
        for index in footer_order(&roles) {
            let choice = choices[index].clone();
            let kind = if default_id.as_deref() == Some(choice.id.as_str()) {
                ButtonKind::Primary
            } else if choice.is_danger_button() {
                ButtonKind::Danger
            } else {
                ButtonKind::Normal
            };
            let chooser = entity.clone();
            let id = choice.id.clone();
            card = card.button(
                Button::new(
                    SharedString::from(format!("hikari-message-box-choice-{}", choice.id)),
                    choice.label,
                )
                .kind(kind)
                .track_focus(&button_focus[index])
                .on_click(move |_, _, cx| {
                    chooser.update(cx, |this, cx| {
                        this.choose(&id, cx);
                    });
                }),
            );
        }

        let root = control_scope(
            div()
                .id("hikari-message-box")
                .track_focus(&self.focus_handle)
                .w_full()
                .text_color(rgba(c.text))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let on_other_button = button_focus
                        .iter()
                        .enumerate()
                        .any(|(i, f)| Some(i) != default_index && f.is_focused(window));
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            this.press_escape(cx);
                        }
                        "enter" if !on_other_button => {
                            this.press_enter(cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .id("hikari-message-box-dialog")
                        .a11y_dialog(
                            spec.title.clone(),
                            true,
                            spec.severity != NoticeSeverity::Info,
                        )
                        .child(card),
                ),
        );
        Some((spec.title.clone().into(), root.into_any_element()))
    }
}

struct MessageWindow {
    view: Entity<MessageBoxView>,
    title: SharedString,
}

impl Render for MessageWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self
            .view
            .update(cx, |view, cx| view.message_root(true, window, cx));
        let content = content.map(|(title, content)| {
            if title != self.title {
                window.set_window_title(&title);
                self.title = title;
            }
            content
        });
        dialog_window_root(content, true, cx)
    }
}

fn open_message_window(
    view: Entity<MessageBoxView>,
    options: gpui::WindowOptions,
    title: SharedString,
    cx: &mut gpui::App,
) {
    if !view.read(cx).is_visible() {
        return;
    }
    let shown = view.clone();
    let owner = view.read(cx).opener.map(|opener| opener.window_id());
    let opened = cx.open_window(options, move |window, cx| {
        crate::shell_windows::adopt_window(window, owner, cx);
        let closer = shown.clone();
        window.on_window_should_close(cx, move |_, cx| {
            closer.update(cx, |view, cx| view.press_escape(cx));
            false
        });
        cx.new(|_| MessageWindow { view: shown, title })
    });
    when_open(opened, cx, move |opened, cx| {
        let Some(handle) = opened else {
            view.update(cx, |view, cx| view.press_escape(cx));
            return;
        };
        let kept = view.update(cx, |view, _| {
            let visible = view.is_visible();
            if visible {
                view.window = Some(handle);
            }
            visible
        });
        if !kept {
            close_dialog_window(handle, None, "", cx);
        }
    });
}

fn message_icon_role(
    role: &str,
    size: f32,
    ink: hikari_theme::Colour,
    window: &Window,
    cx: &gpui::App,
) -> Option<gpui::Img> {
    let bridge = hikari_theme::IconBridge::try_global(cx)?;
    let accent = if role == "notice-info" {
        active_theme(cx).roles.accent()
    } else {
        ink
    };
    bridge.icon_element(role, px(size), ink, accent, false, window)
}

fn message_icon(
    severity: NoticeSeverity,
    ink: hikari_theme::Colour,
    window: &Window,
    cx: &gpui::App,
) -> Option<gpui::Img> {
    message_icon_role(severity.icon_role(), 32.0, ink, window, cx)
}

struct QueuedMessage {
    spec: MessageBoxSpec,
    callback: Option<MessageHostCallback>,
}

/// Serializes message box prompts one at a time in FIFO order, including re-entrant `ask` calls.
pub struct MessageHost {
    box_view: Entity<MessageBoxView>,
    queue: VecDeque<QueuedMessage>,
    active_callback: Option<MessageHostCallback>,
    presenting: bool,
    _box_sub: Subscription,
}

impl MessageHost {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let box_view = cx.new(|cx| MessageBoxView::new(i18n, cx));
        let sub = cx.subscribe(&box_view, |host, _view, event: &MessageBoxEvent, cx| {
            let MessageBoxEvent::Finished(outcome) = event;
            let cb = host.active_callback.take();
            if let Some(cb) = cb {
                cb(outcome.clone(), host, cx);
            }
            host.presenting = false;
            host.pump(cx);
        });
        Self {
            box_view,
            queue: VecDeque::new(),
            active_callback: None,
            presenting: false,
            _box_sub: sub,
        }
    }

    pub fn box_view(&self) -> &Entity<MessageBoxView> {
        &self.box_view
    }

    pub fn queued_len(&self) -> usize {
        self.queue.len()
    }

    pub fn ask(
        &mut self,
        spec: MessageBoxSpec,
        callback: Option<MessageHostCallback>,
        cx: &mut Context<Self>,
    ) {
        self.queue.push_back(QueuedMessage { spec, callback });
        if !self.presenting {
            self.pump(cx);
        }
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.queue.pop_front() else {
            self.presenting = false;
            return;
        };
        self.presenting = true;
        self.active_callback = next.callback;
        self.box_view.update(cx, |view, cx| {
            view.ask(next.spec, None, cx);
        });
    }
}

/// Presentation mode chosen by [`PopoverHost`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PopoverMode {
    #[default]
    InWindow,
    Windowed,
}

/// Lifecycle events emitted by [`PopoverHost`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverEvent {
    Opened,
    Kept,
    Reverted,
}

/// Anchored popover host with flip-above placement, windowed fallback, child dropdowns, and toggle-close.
pub struct PopoverHost {
    opened: bool,
    mode: PopoverMode,
    anchor_id: Option<String>,
    anchor_bounds: Option<Bounds<Pixels>>,
    origin: Point<Pixels>,
    size: Size<Pixels>,
    child_list_open: bool,
    focused_anchor_id: Option<String>,
    focus_handle: FocusHandle,
}

impl EventEmitter<PopoverEvent> for PopoverHost {}

impl Focusable for PopoverHost {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PopoverHost {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            opened: false,
            mode: PopoverMode::InWindow,
            anchor_id: None,
            anchor_bounds: None,
            origin: Point::default(),
            size: Size::default(),
            child_list_open: false,
            focused_anchor_id: None,
            focus_handle: cx.focus_handle(),
        }
    }

    pub const fn is_open(&self) -> bool {
        self.opened
    }

    pub const fn mode(&self) -> PopoverMode {
        self.mode
    }

    pub const fn origin(&self) -> Point<Pixels> {
        self.origin
    }

    pub const fn anchor_bounds(&self) -> Option<Bounds<Pixels>> {
        self.anchor_bounds
    }

    pub const fn size(&self) -> Size<Pixels> {
        self.size
    }

    pub const fn is_child_list_open(&self) -> bool {
        self.child_list_open
    }

    pub fn focused_anchor_id(&self) -> Option<&str> {
        self.focused_anchor_id.as_deref()
    }

    /// Opens the popover at `anchor` (or centered in `viewport` when `anchor` is `None`).
    pub fn open_at(
        &mut self,
        anchor_id: Option<&str>,
        anchor: Option<Bounds<Pixels>>,
        viewport: Size<Pixels>,
        content_size: Size<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.opened {
            self.keep(cx);
        }
        self.anchor_id = anchor_id.map(str::to_owned);
        self.anchor_bounds = anchor;
        self.size = content_size;
        self.child_list_open = false;

        let vp_w = f32::from(viewport.width);
        let vp_h = f32::from(viewport.height);
        let content_w = f32::from(content_size.width);
        let content_h = f32::from(content_size.height);

        if let Some(a) = anchor {
            let a_top = f32::from(a.origin.y);
            let a_bottom = a_top + f32::from(a.size.height);
            let fits_below = a_bottom + content_h <= vp_h;
            let fits_above = a_top - content_h >= 0.0;
            if content_w > vp_w || (!fits_below && !fits_above) {
                self.mode = PopoverMode::Windowed;
                self.origin = Point {
                    x: a.origin.x,
                    y: px(a_bottom),
                };
            } else {
                self.mode = PopoverMode::InWindow;
                let available = Bounds {
                    origin: Point::default(),
                    size: viewport,
                };
                self.origin = fit_menu_origin(
                    available,
                    a,
                    Point {
                        x: a.origin.x,
                        y: px(a_bottom),
                    },
                    content_size,
                );
            }
        } else {
            self.mode = PopoverMode::InWindow;
            self.origin = Point {
                x: px((vp_w - content_w) / 2.0),
                y: px(((vp_h - content_h) / 2.0).max(0.0)),
            };
        }

        self.opened = true;
        cx.emit(PopoverEvent::Opened);
        cx.notify();
    }

    /// Handles a click on an anchor button: closes without reopening if this anchor owns the popover.
    pub fn toggle_anchor(
        &mut self,
        anchor_id: &str,
        anchor: Bounds<Pixels>,
        viewport: Size<Pixels>,
        content_size: Size<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.opened && self.anchor_id.as_deref() == Some(anchor_id) {
            self.keep(cx);
            return;
        }
        self.open_at(Some(anchor_id), Some(anchor), viewport, content_size, cx);
    }

    pub fn open_child_list(&mut self, cx: &mut Context<Self>) {
        if self.opened {
            self.child_list_open = true;
            cx.notify();
        }
    }

    /// Clicks outside both the popover and any open child dropdown list, closing both and keeping.
    pub fn click_outside(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened {
            return false;
        }
        self.child_list_open = false;
        self.keep(cx)
    }

    pub fn keep(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened {
            return false;
        }
        self.opened = false;
        self.child_list_open = false;
        self.focused_anchor_id = self.anchor_id.clone();
        cx.emit(PopoverEvent::Kept);
        cx.notify();
        true
    }

    pub fn revert(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened {
            return false;
        }
        self.opened = false;
        self.child_list_open = false;
        self.focused_anchor_id = self.anchor_id.clone();
        cx.emit(PopoverEvent::Reverted);
        cx.notify();
        true
    }
}

/// Control category checked for right-click context menu policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuFieldKind {
    PlainTextField,
    SpinBox,
}

/// Returns whether right-clicking `kind` opens a text context menu (`false` for spin boxes).
pub const fn field_opens_context_menu(kind: ContextMenuFieldKind) -> bool {
    matches!(kind, ContextMenuFieldKind::PlainTextField)
}

/// Tooltip timing derived from the platform wake-up delay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolTipTiming {
    pub delay_ms: u64,
    pub timeout_ms: u64,
}

impl ToolTipTiming {
    pub const fn from_platform_delay(wake_up_delay_ms: u64) -> Self {
        Self {
            delay_ms: wake_up_delay_ms,
            timeout_ms: MIN_TOOLTIP_TIMEOUT_MS,
        }
    }
}

/// Log record written for every toast posted to [`ToastStackHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastLogRecord {
    pub id: u64,
    pub severity: NoticeSeverity,
    pub title: String,
    pub body: String,
}

/// Visible toast entry inside [`ToastStackHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackedToast {
    pub id: u64,
    pub severity: NoticeSeverity,
    pub title: String,
    pub body: String,
    pub posted_at_ms: u64,
}

/// Events emitted by [`ToastStackHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastStackEvent {
    OpenLogRequested { entry_index: usize },
}

/// Three-deep toast stack that evicts info before warnings/errors, folds overflow, and logs everything.
pub struct ToastStackHost {
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    entries: Vec<StackedToast>,
    log: Vec<ToastLogRecord>,
    folded: usize,
    fade_after_ms: u64,
    next_id: u64,
    _settings_sub: Subscription,
}

impl EventEmitter<ToastStackEvent> for ToastStackHost {}

impl ToastStackHost {
    pub fn new(
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(&settings, |this, settings, _: &SettingsChanged, cx| {
            if !settings
                .read(cx)
                .boolean(ids::NOTICES_TOASTS, SettingsWindowId(0))
            {
                this.entries.clear();
                this.folded = 0;
                cx.notify();
            }
        });
        Self {
            settings,
            i18n,
            entries: Vec::new(),
            log: Vec::new(),
            folded: 0,
            fade_after_ms: 4_000,
            next_id: 1,
            _settings_sub: sub,
        }
    }

    pub fn set_fade_after_ms(&mut self, ms: u64) {
        self.fade_after_ms = ms;
    }

    pub fn entries(&self) -> &[StackedToast] {
        &self.entries
    }

    pub fn folded(&self) -> usize {
        self.folded
    }

    pub fn more_banner_visible(&self) -> bool {
        self.folded > 0
    }

    pub fn more_banner_label(&self, cx: &gpui::App) -> String {
        let mut args = FluentArgs::new();
        args.set("count", self.folded);
        self.i18n
            .read(cx)
            .runtime()
            .format("main-window-more-notice-s", &args)
    }

    pub fn log_records(&self) -> &[ToastLogRecord] {
        &self.log
    }

    pub fn log_history_text(&self) -> String {
        self.log
            .iter()
            .map(|r| {
                if r.body.is_empty() {
                    r.title.clone()
                } else {
                    format!("{}: {}", r.title, r.body)
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn warning_count(&self) -> usize {
        self.log
            .iter()
            .filter(|r| r.severity == NoticeSeverity::Warning)
            .count()
    }

    pub fn error_count(&self) -> usize {
        self.log
            .iter()
            .filter(|r| r.severity == NoticeSeverity::Error)
            .count()
    }

    /// Posts a toast at `now_ms`, returning its id (`0` when `notices.toasts` is disabled).
    pub fn post(
        &mut self,
        severity: NoticeSeverity,
        title: impl Into<String>,
        body: impl Into<String>,
        now_ms: u64,
        cx: &mut Context<Self>,
    ) -> u64 {
        let title = title.into();
        let body = body.into();
        let id = self.next_id;
        self.next_id += 1;
        self.log.push(ToastLogRecord {
            id,
            severity,
            title: title.clone(),
            body: body.clone(),
        });

        let enabled = self
            .settings
            .read(cx)
            .boolean(ids::NOTICES_TOASTS, SettingsWindowId(0));
        if !enabled {
            return 0;
        }

        self.entries.insert(
            0,
            StackedToast {
                id,
                severity,
                title,
                body,
                posted_at_ms: now_ms,
            },
        );
        while self.entries.len() > MAX_VISIBLE_TOAST_STACK {
            if let Some(oldest_info) = self
                .entries
                .iter()
                .rposition(|e| e.severity == NoticeSeverity::Info)
            {
                self.entries.remove(oldest_info);
            } else {
                self.entries.pop();
                self.folded += 1;
            }
        }
        cx.notify();
        id
    }

    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        let removed = self.entries.len() != before;
        if removed {
            cx.notify();
        }
        removed
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.entries.clear();
        self.folded = 0;
        cx.notify();
    }

    /// Opens the Log from the folded overflow banner and resets `folded` to zero.
    pub fn open_log_from_more(&mut self, cx: &mut Context<Self>) {
        self.folded = 0;
        cx.emit(ToastStackEvent::OpenLogRequested { entry_index: 0 });
        cx.notify();
    }

    /// Opens the Log focused on the newest logged entry from a toast's Details action.
    pub fn open_log_for_details(&mut self, cx: &mut Context<Self>) {
        let entry_index = self.log.len();
        cx.emit(ToastStackEvent::OpenLogRequested { entry_index });
        cx.notify();
    }

    /// Expires `Info` toasts older than `fade_after_ms`; warnings and errors remain until dismissed.
    pub fn tick(&mut self, now_ms: u64, cx: &mut Context<Self>) -> usize {
        let before = self.entries.len();
        let fade_after = self.fade_after_ms;
        self.entries.retain(|entry| {
            entry.severity != NoticeSeverity::Info
                || now_ms.saturating_sub(entry.posted_at_ms) < fade_after
        });
        let expired = before - self.entries.len();
        if expired > 0 {
            cx.notify();
        }
        expired
    }
}

/// Events emitted by [`InlineBarHost`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineBarEvent {
    Closed,
}

/// Inline notification bar with severity icon role, optional action slot, and `closable` toggle.
pub struct InlineBarHost {
    severity: NoticeSeverity,
    closable: bool,
    action_id: Option<String>,
    closed: bool,
}

impl EventEmitter<InlineBarEvent> for InlineBarHost {}

impl InlineBarHost {
    pub fn new(severity: NoticeSeverity, closable: bool, action_id: Option<String>) -> Self {
        Self {
            severity,
            closable,
            action_id,
            closed: false,
        }
    }

    pub const fn severity(&self) -> NoticeSeverity {
        self.severity
    }

    pub const fn icon_role(&self) -> &'static str {
        self.severity.icon_role()
    }

    pub fn set_severity(&mut self, severity: NoticeSeverity, cx: &mut Context<Self>) {
        self.severity = severity;
        cx.notify();
    }

    pub const fn closable(&self) -> bool {
        self.closable
    }

    pub fn set_closable(&mut self, closable: bool, cx: &mut Context<Self>) {
        self.closable = closable;
        cx.notify();
    }

    pub const fn close_button_visible(&self) -> bool {
        self.closable
    }

    pub fn action_id(&self) -> Option<&str> {
        self.action_id.as_deref()
    }

    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn click_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.closable {
            return false;
        }
        self.closed = true;
        cx.emit(InlineBarEvent::Closed);
        cx.notify();
        true
    }
}

/// Per-row resolution chosen in [`ClashReviewDialog`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClashAction {
    #[default]
    Replace,
    Skip,
    Rename,
}

impl ClashAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Skip => "skip",
            Self::Rename => "rename",
        }
    }
}

/// One conflicting item shown in [`ClashReviewDialog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClashRow {
    pub name: String,
    pub difference: String,
    pub suggestion: String,
    pub action: ClashAction,
    pub new_name: String,
}

impl ClashRow {
    pub fn new(
        name: impl Into<String>,
        difference: impl Into<String>,
        suggestion: impl Into<String>,
    ) -> Self {
        let suggestion = suggestion.into();
        Self {
            name: name.into(),
            difference: difference.into(),
            new_name: suggestion.clone(),
            suggestion,
            action: ClashAction::Replace,
        }
    }
}

/// Configuration for [`ClashReviewDialog::open`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClashReviewSpec {
    pub title: String,
    pub text: String,
    pub rows: Vec<ClashRow>,
    pub added: usize,
    pub can_rename: bool,
}

/// Final per-row answer returned by [`ClashReviewDialog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClashRowResult {
    pub name: String,
    pub action: ClashAction,
    pub new_name: String,
}

pub type ClashReviewCallback = Box<dyn FnOnce(Option<Vec<ClashRowResult>>) + 'static>;

/// Per-row clash resolution dialog supporting apply-all, comma-free rename validation, and Esc cancel.
pub struct ClashReviewDialog {
    visible: bool,
    title: String,
    text: String,
    rows: Vec<ClashRow>,
    added: usize,
    can_rename: bool,
    callback: Option<ClashReviewCallback>,
}

impl Default for ClashReviewDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl ClashReviewDialog {
    pub fn new() -> Self {
        Self {
            visible: false,
            title: String::new(),
            text: String::new(),
            rows: Vec::new(),
            added: 0,
            can_rename: true,
            callback: None,
        }
    }

    pub const fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn rows(&self) -> &[ClashRow] {
        &self.rows
    }

    pub const fn can_rename(&self) -> bool {
        self.can_rename
    }

    pub fn open(
        &mut self,
        spec: ClashReviewSpec,
        callback: Option<ClashReviewCallback>,
        cx: &mut Context<Self>,
    ) {
        self.title = spec.title;
        self.text = spec.text;
        self.rows = spec.rows;
        self.added = spec.added;
        self.can_rename = spec.can_rename;
        self.callback = callback;
        self.visible = true;
        cx.notify();
    }

    pub fn written_count(&self) -> usize {
        self.added
            + self
                .rows
                .iter()
                .filter(|r| r.action != ClashAction::Skip)
                .count()
    }

    pub fn is_complete(&self) -> bool {
        self.rows
            .iter()
            .all(|r| r.action != ClashAction::Rename || !r.new_name.trim().is_empty())
    }

    pub fn set_all_action(&mut self, action: ClashAction, cx: &mut Context<Self>) {
        if action == ClashAction::Rename && !self.can_rename {
            return;
        }
        for row in &mut self.rows {
            row.action = action;
            if action == ClashAction::Rename && row.new_name.is_empty() {
                row.new_name = row.suggestion.clone();
            }
        }
        cx.notify();
    }

    pub fn set_row_action(&mut self, index: usize, action: ClashAction, cx: &mut Context<Self>) {
        if action == ClashAction::Rename && !self.can_rename {
            return;
        }
        if let Some(row) = self.rows.get_mut(index) {
            row.action = action;
            if action == ClashAction::Rename && row.new_name.is_empty() {
                row.new_name = row.suggestion.clone();
            }
            cx.notify();
        }
    }

    /// Sets a row's rename value, stripping commas disallowed in ASS style names.
    pub fn set_row_name(&mut self, index: usize, name: &str, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.new_name = name.chars().filter(|&c| c != ',').collect();
            cx.notify();
        }
    }

    pub fn append_row_name(&mut self, index: usize, typed: &str, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(index) {
            for ch in typed.chars() {
                if ch != ',' {
                    row.new_name.push(ch);
                }
            }
            cx.notify();
        }
    }

    pub fn finish(&mut self, accept: bool, cx: &mut Context<Self>) -> bool {
        if !self.visible {
            return false;
        }
        if accept && !self.is_complete() {
            return false;
        }
        self.visible = false;
        let result = if accept {
            Some(
                self.rows
                    .iter()
                    .map(|r| ClashRowResult {
                        name: r.name.clone(),
                        action: r.action,
                        new_name: r.new_name.clone(),
                    })
                    .collect(),
            )
        } else {
            None
        };
        if let Some(cb) = self.callback.take() {
            cb(result);
        }
        cx.notify();
        true
    }
}

/// Events emitted by [`ChooseStylesPopover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChooseStylesEvent {
    Changed(Vec<String>),
    Acted(Vec<String>),
}

/// Multi-select style chooser popover with live apply, Esc revert, filter search, and 50k-style speed.
pub struct ChooseStylesPopover {
    i18n: Entity<I18nEntity>,
    opened: bool,
    all_styles: Vec<String>,
    checked: HashSet<String>,
    initial_checked: HashSet<String>,
    counts: BTreeMap<String, usize>,
    search: String,
    action_text: Option<String>,
    highlighted_shown: Option<usize>,
    search_focused: bool,
}

impl EventEmitter<ChooseStylesEvent> for ChooseStylesPopover {}

impl ChooseStylesPopover {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            opened: false,
            all_styles: Vec::new(),
            checked: HashSet::new(),
            initial_checked: HashSet::new(),
            counts: BTreeMap::new(),
            search: String::new(),
            action_text: None,
            highlighted_shown: None,
            search_focused: false,
        }
    }

    pub const fn is_open(&self) -> bool {
        self.opened
    }

    pub const fn search_focused(&self) -> bool {
        self.search_focused
    }

    pub fn counts(&self) -> &BTreeMap<String, usize> {
        &self.counts
    }

    pub fn open_for(
        &mut self,
        styles: Vec<String>,
        selected: Vec<String>,
        counts: BTreeMap<String, usize>,
        action_text: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.all_styles = styles;
        let checked: HashSet<String> = selected.into_iter().collect();
        self.initial_checked = checked.clone();
        self.checked = checked;
        self.counts = counts;
        self.search.clear();
        self.action_text = action_text;
        self.highlighted_shown = None;
        self.opened = true;
        self.search_focused = true;
        cx.notify();
    }

    pub fn set_search(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.search = query.into();
        self.highlighted_shown = None;
        cx.notify();
    }

    pub fn shown(&self) -> Vec<&str> {
        if self.search.is_empty() {
            return self.all_styles.iter().map(String::as_str).collect();
        }
        let needle = self.search.to_lowercase();
        self.all_styles
            .iter()
            .filter(|s| s.to_lowercase().contains(&needle))
            .map(String::as_str)
            .collect()
    }

    pub fn checked_names(&self) -> Vec<String> {
        self.all_styles
            .iter()
            .filter(|s| self.checked.contains(s.as_str()))
            .cloned()
            .collect()
    }

    pub fn selection_summary(&self, cx: &gpui::App) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", self.checked.len());
        args.set("arg2", self.all_styles.len());
        self.i18n
            .read(cx)
            .runtime()
            .format("main-window-of-selected", &args)
    }

    pub fn action_enabled(&self) -> bool {
        !self.checked.is_empty()
    }

    pub fn toggle_style(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.checked.remove(name) {
            self.checked.insert(name.to_owned());
        }
        if self.action_text.is_none() {
            cx.emit(ChooseStylesEvent::Changed(self.checked_names()));
        }
        cx.notify();
    }

    pub fn select_all_shown(&mut self, cx: &mut Context<Self>) {
        if self.search.is_empty() {
            self.checked = self.all_styles.iter().cloned().collect();
        } else {
            let needle = self.search.to_lowercase();
            for style in &self.all_styles {
                if style.to_lowercase().contains(&needle) {
                    self.checked.insert(style.clone());
                }
            }
        }
        if self.action_text.is_none() {
            cx.emit(ChooseStylesEvent::Changed(self.checked_names()));
        }
        cx.notify();
    }

    pub fn select_none_shown(&mut self, cx: &mut Context<Self>) {
        if self.search.is_empty() {
            self.checked.clear();
        } else {
            let needle = self.search.to_lowercase();
            self.checked.retain(|s| !s.to_lowercase().contains(&needle));
        }
        if self.action_text.is_none() {
            cx.emit(ChooseStylesEvent::Changed(self.checked_names()));
        }
        cx.notify();
    }

    pub fn move_highlight_down(&mut self, cx: &mut Context<Self>) {
        let len = self.shown().len();
        if len == 0 {
            return;
        }
        self.highlighted_shown = Some(match self.highlighted_shown {
            None => 0,
            Some(i) => (i + 1).min(len - 1),
        });
        cx.notify();
    }

    pub fn toggle_highlighted(&mut self, cx: &mut Context<Self>) {
        if let Some(idx) = self.highlighted_shown {
            let name = self.shown().get(idx).map(|s| (*s).to_owned());
            if let Some(name) = name {
                self.toggle_style(&name, cx);
            }
        }
    }

    pub fn act(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened || (self.action_text.is_some() && self.checked.is_empty()) {
            return false;
        }
        self.opened = false;
        self.search_focused = false;
        if self.action_text.is_some() {
            cx.emit(ChooseStylesEvent::Acted(self.checked_names()));
        }
        cx.notify();
        true
    }

    pub fn press_enter(&mut self, cx: &mut Context<Self>) -> bool {
        if self.action_text.is_some() {
            self.act(cx)
        } else {
            self.opened = false;
            self.search_focused = false;
            cx.notify();
            true
        }
    }

    pub fn revert(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened {
            return false;
        }
        self.opened = false;
        self.search_focused = false;
        if self.action_text.is_none() && self.checked != self.initial_checked {
            self.checked = self.initial_checked.clone();
            cx.emit(ChooseStylesEvent::Changed(self.checked_names()));
        }
        cx.notify();
        true
    }
}

/// One selectable row in [`ListChooser`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListChooserRow {
    pub text: String,
    pub detail: Option<String>,
}

impl ListChooserRow {
    pub fn simple(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            detail: None,
        }
    }

    pub fn with_detail(text: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            detail: Some(detail.into()),
        }
    }
}

/// Request specification for [`ListChooser::choose`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListChooserSpec {
    pub title: String,
    pub text: Option<String>,
    pub rows: Vec<ListChooserRow>,
    pub accept_text: Option<String>,
    pub anchored: bool,
}

pub type ListChooserCallback = Box<dyn FnOnce(Option<usize>) + 'static>;

/// Single-row chooser rendered as an anchored popover or unanchored compact dialog with bounded list scroll.
pub struct ListChooser {
    i18n: Entity<I18nEntity>,
    opened: bool,
    in_popover: bool,
    title: String,
    text: Option<String>,
    rows: Vec<ListChooserRow>,
    accept_text: Option<String>,
    current: usize,
    callback: Option<ListChooserCallback>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
}

impl Focusable for ListChooser {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ListChooser {
    pub const ROW_HEIGHT_PX: f32 = 28.0;
    pub const MAX_LIST_HEIGHT_PX: f32 = 8.0 * Self::ROW_HEIGHT_PX;
    pub const COMPACT_LIST_WIDTH_PX: f32 = 352.0;

    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            i18n,
            opened: false,
            in_popover: false,
            title: String::new(),
            text: None,
            rows: Vec::new(),
            accept_text: None,
            current: 0,
            callback: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    pub const fn is_open(&self) -> bool {
        self.opened
    }

    pub const fn in_popover(&self) -> bool {
        self.in_popover
    }

    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub fn accept_label(&self, cx: &gpui::App) -> String {
        self.accept_text.clone().unwrap_or_else(|| {
            self.i18n
                .read(cx)
                .runtime()
                .get("main-window-ok")
                .into_owned()
        })
    }

    pub fn content_height_px(&self) -> f32 {
        self.rows.len() as f32 * Self::ROW_HEIGHT_PX
    }

    pub fn list_height_px(&self) -> f32 {
        self.content_height_px().min(Self::MAX_LIST_HEIGHT_PX)
    }

    pub fn scrollbar_visible(&self) -> bool {
        self.content_height_px() > self.list_height_px()
    }

    pub fn choose(
        &mut self,
        spec: ListChooserSpec,
        callback: Option<ListChooserCallback>,
        cx: &mut Context<Self>,
    ) {
        self.title = spec.title;
        self.text = spec.text;
        self.rows = spec.rows;
        self.accept_text = spec.accept_text;
        self.in_popover = spec.anchored;
        self.current = 0;
        self.callback = callback;
        self.opened = true;
        cx.notify();
    }

    pub fn move_down(&mut self, cx: &mut Context<Self>) {
        if !self.rows.is_empty() && self.current + 1 < self.rows.len() {
            self.current += 1;
            self.scroll.scroll_to_item(self.current);
            cx.notify();
        }
    }

    pub fn move_up(&mut self, cx: &mut Context<Self>) {
        if self.current > 0 {
            self.current -= 1;
            self.scroll.scroll_to_item(self.current);
            cx.notify();
        }
    }

    pub fn pick(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        if !self.opened || index >= self.rows.len() {
            return false;
        }
        self.opened = false;
        if let Some(cb) = self.callback.take() {
            cb(Some(index));
        }
        cx.notify();
        true
    }

    pub fn press_enter(&mut self, cx: &mut Context<Self>) -> bool {
        self.pick(self.current, cx)
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.opened {
            return false;
        }
        self.opened = false;
        if let Some(cb) = self.callback.take() {
            cb(None);
        }
        cx.notify();
        true
    }
}

impl Render for ListChooser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.opened {
            return div().id("hikari-list-chooser");
        }
        let c = ControlColours::active(cx);
        let framed = !self.in_popover;
        let list_focused = self.focus_handle.is_focused(window);
        let entity = cx.entity();
        let mut list = div()
            .id("hikari-list-chooser-list")
            .role(gpui::accesskit::Role::List)
            .aria_label(self.title.clone())
            .h(px(self.list_height_px()))
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col();
        for (index, row) in self.rows.iter().enumerate() {
            let highlighted = index == self.current;
            let (ink, detail_ink) = if highlighted {
                (c.on_accent, c.on_accent)
            } else {
                (c.text, c.muted)
            };
            let picker = entity.clone();
            let in_popover = self.in_popover;
            let mut item = div()
                .id(("hikari-list-chooser-row", index))
                .role(gpui::accesskit::Role::ListItem)
                .aria_label(row.text.clone())
                .flex_shrink_0()
                .w_full()
                .h(px(Self::ROW_HEIGHT_PX))
                .px(px(6.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .text_color(rgba(ink))
                .on_click(move |event, _, cx| {
                    picker.update(cx, |this, cx| {
                        if in_popover || event.click_count() > 1 {
                            this.pick(index, cx);
                        } else {
                            this.current = index;
                            cx.notify();
                        }
                    });
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(row.text.clone()),
                );
            if highlighted {
                item = item.bg(rgba(c.accent));
            }
            if let Some(detail) = &row.detail {
                item = item.child(div().text_color(rgba(detail_ink)).child(detail.clone()));
            }
            list = list.child(item);
        }
        let mut frame = div().w(px(if framed {
            Self::COMPACT_LIST_WIDTH_PX
        } else {
            200.0
        }));
        if framed {
            frame = frame
                .p(px(3.0))
                .bg(rgba(c.field))
                .border_1()
                .border_color(rgba(if list_focused { c.focus } else { c.line }));
        }
        frame = frame.child(div().flex().flex_row().child(list).when(
            self.scrollbar_visible(),
            |row| {
                row.child(ScrollBar::vertical(
                    "hikari-list-chooser-scroll",
                    &self.scroll,
                ))
            },
        ));

        let keys = cx.listener(|this, event: &KeyDownEvent, _window, cx| {
            match event.keystroke.key.as_str() {
                "down" => this.move_down(cx),
                "up" => this.move_up(cx),
                "enter" => {
                    this.press_enter(cx);
                }
                "escape" => {
                    this.cancel(cx);
                }
                _ => return,
            }
            cx.stop_propagation();
        });
        let surface = if framed {
            let (accept, cancel_label) = (
                self.accept_label(cx),
                self.i18n
                    .read(cx)
                    .runtime()
                    .get("main-window-cancel")
                    .into_owned(),
            );
            let mut card = DialogCard::new("hikari-list-chooser-card", self.title.clone());
            if let Some(text) = &self.text {
                card = card.body(
                    div()
                        .mt(px(4.0))
                        .text_size(px(BODY_TEXT * 14.0 / 13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text.clone()),
                );
            }
            let taker = entity.clone();
            let canceller = entity.clone();
            card.body(frame)
                .button(
                    Button::new("hikari-list-chooser-take", accept)
                        .primary()
                        .disabled(self.rows.is_empty())
                        .on_click(move |_, _, cx| {
                            taker.update(cx, |this, cx| {
                                this.press_enter(cx);
                            });
                        }),
                )
                .button(
                    Button::new("hikari-list-chooser-cancel", cancel_label).on_click(
                        move |_, _, cx| {
                            canceller.update(cx, |this, cx| {
                                this.cancel(cx);
                            });
                        },
                    ),
                )
                .into_any_element()
        } else {
            crate::controls::popover_surface(&c)
                .p(px(4.0))
                .child(frame)
                .into_any_element()
        };
        control_scope(
            div()
                .id("hikari-list-chooser")
                .track_focus(&self.focus_handle)
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgba(c.text))
                .on_key_down(keys)
                .child(surface),
        )
    }
}

/// Proleptic Gregorian calendar date for [`DatePicker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl CalendarDate {
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1..=12).contains(&month) {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }

    pub const fn ymd_int(self) -> i32 {
        self.year * 10_000 + self.month as i32 * 100 + self.day as i32
    }

    pub fn format_short(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn parse_short(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let mut parts = trimmed.split('-');
        let y: i32 = parts.next()?.parse().ok()?;
        let m: u8 = parts.next()?.parse().ok()?;
        let d: u8 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Self::new(y, m, d)
    }

    pub fn add_days(self, delta: i64) -> Self {
        let days = civil_to_days(self.year, self.month, self.day) + delta;
        let (year, month, day) = days_to_civil(days);
        Self { year, month, day }
    }

    /// Day of the week, 0 for Sunday.
    pub fn weekday(self) -> u8 {
        (civil_to_days(self.year, self.month, self.day) + 4).rem_euclid(7) as u8
    }

    pub fn back_days(self, days: u32) -> Self {
        self.add_days(-(days as i64))
    }

    /// Moves `months` calendar months earlier, clamping day to the target month's end.
    pub fn back_months(self, months: u32) -> Self {
        let total = self.year * 12 + (self.month as i32 - 1) - months as i32;
        let year = total.div_euclid(12);
        let month = (total.rem_euclid(12) + 1) as u8;
        let day = self.day.min(days_in_month(year, month));
        Self { year, month, day }
    }

    /// Moves `months` calendar months later, clamping day to the target month's end.
    pub fn forward_months(self, months: u32) -> Self {
        let total = self.year * 12 + (self.month as i32 - 1) + months as i32;
        let year = total.div_euclid(12);
        let month = (total.rem_euclid(12) + 1) as u8;
        let day = self.day.min(days_in_month(year, month));
        Self { year, month, day }
    }
}

pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn civil_to_days(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn days_to_civil(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m as u8, d as u8)
}
