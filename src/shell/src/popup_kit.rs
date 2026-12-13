use std::collections::{BTreeMap, HashSet, VecDeque};

use gpui::{
    Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Pixels, Point,
    Render, Size, Subscription, Window, div, prelude::*, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId as SettingsWindowId, ids};

use crate::adapters::{I18nEntity, SettingsChanged, SettingsEntity};
use crate::menu_placement::fit_menu_origin;
use crate::theme_bridge::{active_theme, colour_to_rgba};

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

impl Render for MessageBoxView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(spec) = self.spec().cloned() else {
            return div().id("hikari-message-box");
        };
        let theme = active_theme(cx);
        let bg = colour_to_rgba(theme.roles.panel());
        let border = colour_to_rgba(theme.roles.line());
        let text_col = colour_to_rgba(theme.roles.text());
        let details_label = self
            .i18n
            .read(cx)
            .runtime()
            .get("main-window-details")
            .into_owned();
        let dont_ask_label = self
            .i18n
            .read(cx)
            .runtime()
            .get("main-window-don-t-ask-again")
            .into_owned();
        let choices = self.effective_choices(cx);

        let mut root = div()
            .id("hikari-message-box")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                if event.keystroke.key == "escape" {
                    this.press_escape(cx);
                } else if event.keystroke.key == "enter" {
                    this.press_enter(cx);
                }
            }))
            .flex()
            .flex_col()
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_color(text_col)
            .child(spec.title)
            .child(spec.text);

        if let Some(detail) = spec.detail {
            root = root.child(detail);
        }
        if let Some(details) = spec.details {
            root = root.child(details_label);
            if self.details_expanded {
                root = root.child(
                    div()
                        .id("hikari-message-box-details-scroll")
                        .max_h(px(MESSAGE_BOX_DETAILS_MAX_HEIGHT_PX))
                        .overflow_y_scroll()
                        .child(details),
                );
            }
        }
        if spec.dont_ask {
            root = root.child(dont_ask_label);
        }
        let mut buttons = div().flex().flex_row();
        for choice in choices {
            buttons = buttons.child(choice.label);
        }
        root.child(buttons)
    }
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
}

impl Focusable for ListChooser {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ListChooser {
    pub const ROW_HEIGHT_PX: f32 = 28.0;
    pub const MAX_LIST_HEIGHT_PX: f32 = 220.0;
    pub const COMPACT_LIST_WIDTH_PX: f32 = 300.0;
    pub const SCROLLBAR_WIDTH_PX: f32 = 10.0;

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

    pub fn row_width_px(&self) -> f32 {
        if self.scrollbar_visible() {
            Self::COMPACT_LIST_WIDTH_PX - Self::SCROLLBAR_WIDTH_PX
        } else {
            Self::COMPACT_LIST_WIDTH_PX
        }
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
            cx.notify();
        }
    }

    pub fn move_up(&mut self, cx: &mut Context<Self>) {
        if self.current > 0 {
            self.current -= 1;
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.opened {
            return div().id("hikari-list-chooser");
        }
        let theme = active_theme(cx);
        let bg = colour_to_rgba(theme.roles.panel());
        let border = colour_to_rgba(theme.roles.line());
        let text_col = colour_to_rgba(theme.roles.text());

        let mut list = div()
            .id("hikari-list-chooser-list")
            .w(px(Self::COMPACT_LIST_WIDTH_PX))
            .max_h(px(Self::MAX_LIST_HEIGHT_PX))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for row in &self.rows {
            list = list.child(div().w(px(self.row_width_px())).child(row.text.clone()));
        }

        div()
            .id("hikari-list-chooser")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                match event.keystroke.key.as_str() {
                    "down" => this.move_down(cx),
                    "up" => this.move_up(cx),
                    "enter" => {
                        this.press_enter(cx);
                    }
                    "escape" => {
                        this.cancel(cx);
                    }
                    _ => {}
                }
            }))
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_color(text_col)
            .child(self.title.clone())
            .child(list)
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

/// Typed + calendar-popover date picker with keyboard navigation, shortcuts, and month clamping.
pub struct DatePicker {
    i18n: Entity<I18nEntity>,
    today: CalendarDate,
    date: CalendarDate,
    pending: CalendarDate,
    shown_year: i32,
    shown_month: u8,
    field_text: String,
    popover_open: bool,
}

impl DatePicker {
    pub fn new(i18n: Entity<I18nEntity>, today: CalendarDate) -> Self {
        Self {
            i18n,
            today,
            date: today,
            pending: today,
            shown_year: today.year,
            shown_month: today.month,
            field_text: today.format_short(),
            popover_open: false,
        }
    }

    pub const fn date(&self) -> CalendarDate {
        self.date
    }

    pub const fn pending(&self) -> CalendarDate {
        self.pending
    }

    pub const fn shown_year(&self) -> i32 {
        self.shown_year
    }

    pub const fn shown_month(&self) -> u8 {
        self.shown_month
    }

    pub fn field_text(&self) -> &str {
        &self.field_text
    }

    pub const fn is_popover_open(&self) -> bool {
        self.popover_open
    }

    pub fn shortcut_week_ago_label(&self, cx: &gpui::App) -> String {
        self.i18n
            .read(cx)
            .runtime()
            .get("main-window-a-week-ago")
            .into_owned()
    }

    pub fn set_date(&mut self, date: CalendarDate, cx: &mut Context<Self>) {
        self.date = date;
        self.pending = date;
        self.shown_year = date.year;
        self.shown_month = date.month;
        self.field_text = date.format_short();
        cx.notify();
    }

    pub fn set_field_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.field_text = text.into();
        cx.notify();
    }

    pub fn commit_field_text(&mut self, cx: &mut Context<Self>) {
        if let Some(parsed) = CalendarDate::parse_short(&self.field_text) {
            self.set_date(parsed, cx);
        } else {
            self.field_text = self.date.format_short();
            cx.notify();
        }
    }

    pub fn open_calendar(&mut self, cx: &mut Context<Self>) {
        if let Some(parsed) = CalendarDate::parse_short(&self.field_text) {
            self.date = parsed;
            self.pending = parsed;
            self.shown_year = parsed.year;
            self.shown_month = parsed.month;
        } else {
            self.pending = self.date;
            self.shown_year = self.date.year;
            self.shown_month = self.date.month;
        }
        self.popover_open = true;
        cx.notify();
    }

    pub fn show_month(&mut self, date: CalendarDate, cx: &mut Context<Self>) {
        self.shown_year = date.year;
        self.shown_month = date.month;
        cx.notify();
    }

    pub fn move_pending_days(&mut self, delta: i64, cx: &mut Context<Self>) {
        self.pending = self.pending.add_days(delta);
        self.shown_year = self.pending.year;
        self.shown_month = self.pending.month;
        cx.notify();
    }

    pub fn move_pending_months(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.pending = if delta >= 0 {
            self.pending.forward_months(delta as u32)
        } else {
            self.pending.back_months((-delta) as u32)
        };
        self.shown_year = self.pending.year;
        self.shown_month = self.pending.month;
        cx.notify();
    }

    pub fn commit_calendar(&mut self, cx: &mut Context<Self>) {
        self.set_date(self.pending, cx);
        self.popover_open = false;
        cx.notify();
    }

    pub fn cancel_calendar(&mut self, cx: &mut Context<Self>) {
        self.pending = self.date;
        self.popover_open = false;
        cx.notify();
    }

    pub fn pick_week_ago(&mut self, cx: &mut Context<Self>) {
        let target = self.today.back_days(7);
        self.set_date(target, cx);
        self.popover_open = false;
        cx.notify();
    }
}
