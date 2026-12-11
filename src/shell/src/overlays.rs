use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyView, Bounds, Context, Entity, EventEmitter, MouseButton, MouseDownEvent, Pixels, Point,
    Render, SharedString, Size, Window, WindowId, div, prelude::*, px,
};
use hikari_theme::ThemeMetrics;

use crate::adapters::I18nEntity;
use crate::commands::{CommandAvailability, CommandRegistry};
use crate::keymap::Keymap;
use crate::menu_bar::{MenuItem, parse_mnemonic};
use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
    update_global_occlusion,
};
use crate::theme_bridge::{active_theme, colour_to_rgba};

pub const MAX_TOASTS: usize = 5;
pub const MAX_DIALOG_MEMORY: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogValueType {
    None,
    Text,
    Integer,
    Number,
    Boolean,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DialogValue {
    Empty,
    Text(String),
    Integer(i32),
    Number(f64),
    Boolean(bool),
}

pub fn dialog_value_type(kind: &str) -> DialogValueType {
    match kind {
        "edit" | "textbox" | "dropdown" | "color" | "coloralpha" | "alpha" => DialogValueType::Text,
        "intedit" => DialogValueType::Integer,
        "floatedit" => DialogValueType::Number,
        "checkbox" => DialogValueType::Boolean,
        _ => DialogValueType::None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DialogControl {
    pub kind: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub items: Vec<String>,
    pub label: String,
    pub hint: String,
    pub int_min: i32,
    pub int_max: i32,
    pub number_min: f64,
    pub number_max: f64,
    pub initial: DialogValue,
}

impl Default for DialogControl {
    fn default() -> Self {
        Self {
            kind: String::new(),
            name: String::new(),
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            items: Vec::new(),
            label: String::new(),
            hint: String::new(),
            int_min: i32::MIN,
            int_max: i32::MAX,
            number_min: f64::NEG_INFINITY,
            number_max: f64::INFINITY,
            initial: DialogValue::Empty,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DialogRequest {
    pub controls: Vec<DialogControl>,
    pub buttons: Vec<String>,
    pub button_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DialogResult {
    pub pressed: i32,
    pub values: Vec<DialogValue>,
}

pub type NamedDialogValues = BTreeMap<String, DialogValue>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LastDialogAnswer {
    pub initial: NamedDialogValues,
    pub answer: NamedDialogValues,
    pub pressed: i32,
}

pub fn initial_dialog_result(request: &DialogRequest) -> DialogResult {
    DialogResult {
        pressed: -1,
        values: request.controls.iter().map(|c| c.initial.clone()).collect(),
    }
}

pub fn same_dialog(a: &DialogRequest, b: &DialogRequest) -> bool {
    a.controls.len() == b.controls.len()
        && a.buttons == b.buttons
        && a.button_ids == b.button_ids
        && a.controls.iter().zip(&b.controls).all(|(x, y)| {
            x.kind == y.kind
                && x.name == y.name
                && x.x == y.x
                && x.y == y.y
                && x.width == y.width
                && x.height == y.height
                && x.items == y.items
                && x.label == y.label
                && x.hint == y.hint
        })
}

pub fn is_question(request: &DialogRequest) -> bool {
    request
        .controls
        .iter()
        .all(|c| dialog_value_type(&c.kind) == DialogValueType::None)
}

pub fn cancel_answer(request: &DialogRequest, pressed: i32) -> bool {
    if pressed < 0 {
        return true;
    }
    if request.buttons.is_empty() {
        return pressed == 1;
    }
    let idx = pressed as usize;
    request.button_ids.get(idx).is_some_and(|id| id == "cancel")
}

pub fn accepted_dialog_value(control: &DialogControl, value: &DialogValue) -> Option<DialogValue> {
    match dialog_value_type(&control.kind) {
        DialogValueType::None => None,
        DialogValueType::Text => {
            let DialogValue::Text(s) = value else {
                return None;
            };
            if control.kind == "dropdown" && !control.items.iter().any(|item| item == s) {
                return None;
            }
            Some(DialogValue::Text(s.clone()))
        }
        DialogValueType::Integer => {
            let raw = match value {
                DialogValue::Integer(i) => *i,
                DialogValue::Number(d)
                    if d.is_finite()
                        && d.trunc() == *d
                        && *d >= f64::from(i32::MIN)
                        && *d <= f64::from(i32::MAX) =>
                {
                    *d as i32
                }
                _ => return None,
            };
            Some(DialogValue::Integer(
                raw.clamp(control.int_min, control.int_max),
            ))
        }
        DialogValueType::Number => {
            let raw = match value {
                DialogValue::Number(d) if d.is_finite() => *d,
                DialogValue::Integer(i) => f64::from(*i),
                _ => return None,
            };
            Some(DialogValue::Number(
                raw.clamp(control.number_min, control.number_max),
            ))
        }
        DialogValueType::Boolean => match value {
            DialogValue::Boolean(b) => Some(DialogValue::Boolean(*b)),
            _ => None,
        },
    }
}

pub fn replayed_answer(request: &DialogRequest, recorded: &DialogResult) -> DialogResult {
    let mut out = initial_dialog_result(request);
    out.pressed = recorded.pressed;
    for (i, control) in request.controls.iter().enumerate() {
        if let Some(rec) = recorded.values.get(i)
            && let Some(accepted) = accepted_dialog_value(control, rec)
        {
            out.values[i] = accepted;
        }
    }
    out
}

pub fn named_dialog_values(request: &DialogRequest, result: &DialogResult) -> NamedDialogValues {
    let mut out = NamedDialogValues::new();
    for (i, control) in request.controls.iter().enumerate() {
        let Some(value) = result.values.get(i) else {
            continue;
        };
        if control.name.is_empty()
            || dialog_value_type(&control.kind) == DialogValueType::None
            || matches!(value, DialogValue::Empty)
        {
            continue;
        }
        out.insert(control.name.clone(), value.clone());
    }
    out
}

pub fn filled_by_name(
    request: &DialogRequest,
    mut base: DialogResult,
    values: &NamedDialogValues,
) -> DialogResult {
    base.values
        .resize(request.controls.len(), DialogValue::Empty);
    for (i, control) in request.controls.iter().enumerate() {
        if control.name.is_empty() {
            continue;
        }
        if let Some(val) = values.get(&control.name)
            && let Some(accepted) = accepted_dialog_value(control, val)
        {
            base.values[i] = accepted;
        }
    }
    base
}

pub fn last_dialog_answer(request: &DialogRequest, answer: &DialogResult) -> LastDialogAnswer {
    LastDialogAnswer {
        initial: named_dialog_values(request, &initial_dialog_result(request)),
        answer: named_dialog_values(request, answer),
        pressed: answer.pressed,
    }
}

/// Prefills only fields whose initial default matches the previous run so script-supplied dynamic defaults aren't clobbered.
pub fn safe_prefill(request: &DialogRequest, last: &LastDialogAnswer) -> DialogResult {
    let mut out = initial_dialog_result(request);
    for (i, control) in request.controls.iter().enumerate() {
        if control.name.is_empty() {
            continue;
        }
        let Some(prev_init) = last.initial.get(&control.name) else {
            continue;
        };
        if prev_init != &out.values[i] {
            continue;
        }
        if let Some(prev_ans) = last.answer.get(&control.name)
            && let Some(accepted) = accepted_dialog_value(control, prev_ans)
        {
            out.values[i] = accepted;
        }
    }
    out
}

/// Remembers prior dialog answers keyed by dialog identifier (bounded to [`MAX_DIALOG_MEMORY`]).
#[derive(Debug, Default)]
pub struct DialogMemoryStore {
    answers: HashMap<String, LastDialogAnswer>,
    order: VecDeque<String>,
}

impl DialogMemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.answers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.answers.is_empty()
    }

    pub fn record(
        &mut self,
        dialog_id: impl Into<String>,
        request: &DialogRequest,
        answer: &DialogResult,
    ) {
        if cancel_answer(request, answer.pressed) || is_question(request) {
            return;
        }
        let id = dialog_id.into();
        if self.answers.contains_key(&id) {
            self.order.retain(|k| k != &id);
        } else {
            while self.answers.len() >= MAX_DIALOG_MEMORY {
                if let Some(oldest) = self.order.pop_front() {
                    self.answers.remove(&oldest);
                } else {
                    break;
                }
            }
        }
        self.order.push_back(id.clone());
        self.answers.insert(id, last_dialog_answer(request, answer));
    }

    pub fn prefill(&self, dialog_id: &str, request: &DialogRequest) -> DialogResult {
        match self.answers.get(dialog_id) {
            Some(last) => safe_prefill(request, last),
            None => initial_dialog_result(request),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogButtonRole {
    Primary,
    Secondary,
    Danger,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogButton {
    pub id: Cow<'static, str>,
    pub label_ftl: Cow<'static, str>,
    pub role: DialogButtonRole,
}

impl DialogButton {
    pub fn ok() -> Self {
        Self {
            id: Cow::Borrowed("ok"),
            label_ftl: Cow::Borrowed("main-window-ok"),
            role: DialogButtonRole::Primary,
        }
    }

    pub fn cancel() -> Self {
        Self {
            id: Cow::Borrowed("cancel"),
            label_ftl: Cow::Borrowed("main-window-cancel"),
            role: DialogButtonRole::Cancel,
        }
    }

    pub fn close() -> Self {
        Self {
            id: Cow::Borrowed("close"),
            label_ftl: Cow::Borrowed("main-window-close"),
            role: DialogButtonRole::Secondary,
        }
    }
}

pub type DialogCallback = Box<dyn FnOnce(Option<&str>, &mut gpui::App) + 'static>;

pub struct DialogSpec {
    pub id: String,
    pub title_ftl: Cow<'static, str>,
    pub message: Option<SharedString>,
    pub body: Option<AnyView>,
    pub buttons: Vec<DialogButton>,
    pub dismissible_with_escape: bool,
    pub on_close: Option<DialogCallback>,
}

impl DialogSpec {
    pub fn confirm(
        id: impl Into<String>,
        title_ftl: impl Into<Cow<'static, str>>,
        message: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            title_ftl: title_ftl.into(),
            message: Some(message.into()),
            body: None,
            buttons: vec![DialogButton::cancel(), DialogButton::ok()],
            dismissible_with_escape: true,
            on_close: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogHostEvent {
    Opened(String),
    Closed { id: String, button: Option<String> },
}

/// Modal dialog host supporting stacked dialogs, Escape dismissal, and themed button rows.
pub struct DialogHost {
    i18n: Entity<I18nEntity>,
    stack: Vec<DialogSpec>,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
}

impl EventEmitter<DialogHostEvent> for DialogHost {}

impl DialogHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            stack: Vec::new(),
            window_id: None,
            occlusion_id: None,
        }
    }

    pub fn bind_window(&mut self, window_id: WindowId) {
        self.window_id = Some(window_id);
    }

    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    pub fn top_id(&self) -> Option<&str> {
        self.stack.last().map(|d| d.id.as_str())
    }

    pub fn open(&mut self, spec: DialogSpec, cx: &mut Context<Self>) {
        let id = spec.id.clone();
        self.stack.push(spec);
        if self.occlusion_id.is_none() {
            self.occlusion_id =
                acquire_global_occlusion(self.window_id, OcclusionRegion::Window, cx);
        }
        cx.emit(DialogHostEvent::Opened(id));
        cx.notify();
    }

    pub fn choose(&mut self, button_id: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(mut top) = self.stack.pop() else {
            return false;
        };
        if self.stack.is_empty() {
            release_global_occlusion(&mut self.occlusion_id, cx);
        }
        let chosen = button_id.map(str::to_owned);
        if let Some(cb) = top.on_close.take() {
            cb(button_id, cx);
        }
        cx.emit(DialogHostEvent::Closed {
            id: top.id,
            button: chosen,
        });
        cx.notify();
        true
    }

    pub fn dismiss_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.stack.last().is_some_and(|d| d.dismissible_with_escape) {
            self.choose(None, cx)
        } else {
            false
        }
    }
}

impl Render for DialogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        let Some(top) = self.stack.last() else {
            return div();
        };
        if self.occlusion_id.is_none() {
            self.occlusion_id = acquire_global_occlusion(Some(win_id), OcclusionRegion::Window, cx);
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let danger = colour_to_rgba(roles.danger());
        let control = colour_to_rgba(roles.control());
        let backdrop = colour_to_rgba(roles.background().with_alpha(150));

        let title: SharedString =
            SharedString::from(self.i18n.read(cx).get(top.title_ftl.as_ref()).into_owned());
        let buttons: Vec<(String, SharedString, DialogButtonRole)> = {
            let i18n = self.i18n.read(cx);
            top.buttons
                .iter()
                .map(|b| {
                    (
                        b.id.as_ref().to_owned(),
                        SharedString::from(i18n.get(b.label_ftl.as_ref()).into_owned()),
                        b.role,
                    )
                })
                .collect()
        };

        let mut card = div()
            .min_w(px(360.0))
            .max_w(px(560.0))
            .bg(raised)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(ThemeMetrics::DIALOG_TITLE_BAR_HEIGHT))
                    .px(px(ThemeMetrics::SPACING[2]))
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .text_color(text)
                    .child(title),
            );

        let mut content = div()
            .p(px(ThemeMetrics::SPACING[3]))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]));
        if let Some(msg) = &top.message {
            content = content.child(div().text_color(muted).child(msg.clone()));
        }
        if let Some(body) = &top.body {
            content = content.child(body.clone());
        }
        card = card.child(content);

        let mut footer = div()
            .px(px(ThemeMetrics::SPACING[3]))
            .py(px(ThemeMetrics::SPACING[2]))
            .border_t_1()
            .border_color(border)
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(ThemeMetrics::SPACING[1]));

        for (btn_id, label, role) in buttons {
            let (btn_bg, btn_fg) = match role {
                DialogButtonRole::Primary => (accent, on_accent),
                DialogButtonRole::Danger => (danger, on_accent),
                DialogButtonRole::Secondary | DialogButtonRole::Cancel => (control, text),
            };
            footer = footer.child(
                div()
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .px(px(ThemeMetrics::SPACING[2]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(btn_bg)
                    .text_color(btn_fg)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.choose(Some(&btn_id), cx);
                        }),
                    )
                    .child(label),
            );
        }
        card = card.child(footer);

        div()
            .absolute()
            .inset_0()
            .bg(backdrop)
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SheetSide {
    Left,
    #[default]
    Right,
    Bottom,
}

pub struct SheetSpec {
    pub id: String,
    pub title_ftl: Cow<'static, str>,
    pub side: SheetSide,
    pub extent: Pixels,
    pub body: AnyView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetHostEvent {
    Opened(String),
    Closed(String),
}

/// Anchored slide-over sheet host (one active sheet per window).
pub struct SheetHost {
    i18n: Entity<I18nEntity>,
    active: Option<SheetSpec>,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
}

impl EventEmitter<SheetHostEvent> for SheetHost {}

impl SheetHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            active: None,
            window_id: None,
            occlusion_id: None,
        }
    }

    pub fn bind_window(&mut self, window_id: WindowId) {
        self.window_id = Some(window_id);
    }

    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active.as_ref().map(|s| s.id.as_str())
    }

    pub fn open(&mut self, spec: SheetSpec, cx: &mut Context<Self>) {
        if let Some(prev) = self.active.take() {
            cx.emit(SheetHostEvent::Closed(prev.id));
        }
        let id = spec.id.clone();
        self.active = Some(spec);
        if self.occlusion_id.is_none() {
            self.occlusion_id =
                acquire_global_occlusion(self.window_id, OcclusionRegion::Window, cx);
        }
        cx.emit(SheetHostEvent::Opened(id));
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prev) = self.active.take() else {
            return false;
        };
        release_global_occlusion(&mut self.occlusion_id, cx);
        cx.emit(SheetHostEvent::Closed(prev.id));
        cx.notify();
        true
    }
}

impl Render for SheetHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        let Some(sheet) = &self.active else {
            return div();
        };
        if self.occlusion_id.is_none() {
            self.occlusion_id = acquire_global_occlusion(Some(win_id), OcclusionRegion::Window, cx);
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let hover_bg = colour_to_rgba(roles.hover());
        let backdrop = colour_to_rgba(roles.background().with_alpha(96));

        let title: SharedString = SharedString::from(
            self.i18n
                .read(cx)
                .get(sheet.title_ftl.as_ref())
                .into_owned(),
        );
        let close_label: SharedString =
            SharedString::from(self.i18n.read(cx).get("main-window-close").into_owned());

        let header = div()
            .h(px(ThemeMetrics::DIALOG_TITLE_BAR_HEIGHT))
            .px(px(ThemeMetrics::SPACING[2]))
            .border_b_1()
            .border_color(border)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .text_color(text)
            .child(title)
            .child(
                div()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            this.close(cx);
                        }),
                    )
                    .child(close_label),
            );

        let mut panel = div()
            .bg(raised)
            .border_color(border)
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().child(sheet.body.clone()));

        let mut root = div().absolute().inset_0().bg(backdrop).flex();
        match sheet.side {
            SheetSide::Left => {
                panel = panel.w(sheet.extent).h_full().border_r_1();
                root = root.flex_row().justify_start();
            }
            SheetSide::Right => {
                panel = panel.w(sheet.extent).h_full().border_l_1();
                root = root.flex_row().justify_end();
            }
            SheetSide::Bottom => {
                panel = panel.h(sheet.extent).w_full().border_t_1();
                root = root.flex_col().justify_end();
            }
        }
        root.child(panel)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToastLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

pub type ToastAction = Arc<dyn Fn(&mut gpui::App) + Send + Sync>;

pub struct ToastItem {
    pub id: u64,
    pub level: ToastLevel,
    pub message: SharedString,
    pub action_label_ftl: Option<Cow<'static, str>>,
    pub action: Option<ToastAction>,
    pub expires_at: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastHostEvent {
    Shown(u64),
    Dismissed(u64),
}

/// Bounded stack of transient toast notifications styled from `hikari-theme`.
pub struct ToastHost {
    i18n: Entity<I18nEntity>,
    toasts: VecDeque<ToastItem>,
    next_id: u64,
}

impl EventEmitter<ToastHostEvent> for ToastHost {}

impl ToastHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            toasts: VecDeque::new(),
            next_id: 1,
        }
    }

    pub fn len(&self) -> usize {
        self.toasts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    pub fn push(
        &mut self,
        level: ToastLevel,
        message: impl Into<SharedString>,
        ttl: Option<Duration>,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.push_with_action(level, message, ttl, None, None, cx)
    }

    pub fn push_with_action(
        &mut self,
        level: ToastLevel,
        message: impl Into<SharedString>,
        ttl: Option<Duration>,
        action_label_ftl: Option<Cow<'static, str>>,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        while self.toasts.len() >= MAX_TOASTS {
            if let Some(evicted) = self.toasts.pop_front() {
                cx.emit(ToastHostEvent::Dismissed(evicted.id));
            }
        }
        let expires_at = ttl.map(|d| Instant::now() + d);
        self.toasts.push_back(ToastItem {
            id,
            level,
            message: message.into(),
            action_label_ftl,
            action,
            expires_at,
        });
        cx.emit(ToastHostEvent::Shown(id));
        cx.notify();
        id
    }

    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(pos) = self.toasts.iter().position(|t| t.id == id) else {
            return false;
        };
        self.toasts.remove(pos);
        cx.emit(ToastHostEvent::Dismissed(id));
        cx.notify();
        true
    }

    pub fn prune_expired(&mut self, now: Instant, cx: &mut Context<Self>) -> usize {
        let mut removed = 0;
        let mut idx = 0;
        while idx < self.toasts.len() {
            if self.toasts[idx].expires_at.is_some_and(|exp| now >= exp) {
                if let Some(gone) = self.toasts.remove(idx) {
                    cx.emit(ToastHostEvent::Dismissed(gone.id));
                    removed += 1;
                }
            } else {
                idx += 1;
            }
        }
        if removed > 0 {
            cx.notify();
        }
        removed
    }

    pub fn trigger_action(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(pos) = self.toasts.iter().position(|t| t.id == id) else {
            return false;
        };
        let action = self.toasts[pos].action.clone();
        self.toasts.remove(pos);
        if let Some(cb) = action {
            cb(cx);
        }
        cx.emit(ToastHostEvent::Dismissed(id));
        cx.notify();
        true
    }
}

impl Render for ToastHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.toasts.is_empty() {
            return div();
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let text = colour_to_rgba(roles.text());
        let border = colour_to_rgba(roles.line());
        let accent = colour_to_rgba(roles.accent());

        let mut stack = div()
            .absolute()
            .bottom(px(
                ThemeMetrics::STATUS_BAR_HEIGHT + ThemeMetrics::SPACING[2]
            ))
            .right(px(ThemeMetrics::SPACING[2]))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]));

        let close_label: SharedString =
            SharedString::from(self.i18n.read(cx).get("main-window-close").into_owned());

        for toast in &self.toasts {
            let id = toast.id;
            let (bg_colour, border_colour) = match toast.level {
                ToastLevel::Info => (roles.raised(), roles.line()),
                ToastLevel::Success => (
                    theme.success_fill().composite(roles.raised()),
                    roles.success(),
                ),
                ToastLevel::Warning => (roles.raised(), roles.warning()),
                ToastLevel::Error => (
                    theme.danger_fill().composite(roles.raised()),
                    roles.danger(),
                ),
            };
            let action_label = toast
                .action_label_ftl
                .as_ref()
                .map(|ftl| SharedString::from(self.i18n.read(cx).get(ftl.as_ref()).into_owned()));
            let mut card = div()
                .min_w(px(260.0))
                .max_w(px(420.0))
                .px(px(ThemeMetrics::SPACING[2]))
                .py(px(ThemeMetrics::SPACING[1]))
                .rounded(px(ThemeMetrics::POPUP_RADIUS))
                .bg(colour_to_rgba(bg_colour))
                .border_1()
                .border_color(colour_to_rgba(border_colour))
                .text_color(text)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(ThemeMetrics::SPACING[2]))
                .child(toast.message.clone());

            let mut actions = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ThemeMetrics::SPACING[1]));
            if let Some(lbl) = action_label {
                actions = actions.child(
                    div()
                        .text_color(accent)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.trigger_action(id, cx);
                            }),
                        )
                        .child(lbl),
                );
            }
            actions = actions.child(
                div()
                    .px(px(ThemeMetrics::SPACING[0]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.dismiss(id, cx);
                        }),
                    )
                    .child(close_label.clone()),
            );
            card = card.child(actions);
            stack = stack.child(card);
        }

        stack
    }
}

/// Clamps a context menu anchor inside `viewport` so menus never clip off the right or bottom edge.
pub fn clamp_popup_origin(
    anchor: Point<Pixels>,
    popup_size: Size<Pixels>,
    viewport: Size<Pixels>,
) -> Point<Pixels> {
    let margin = px(4.0);
    let max_x = (viewport.width - popup_size.width - margin).max(margin);
    let max_y = (viewport.height - popup_size.height - margin).max(margin);
    Point {
        x: anchor.x.clamp(margin, max_x),
        y: anchor.y.clamp(margin, max_y),
    }
}

#[derive(Debug, Clone)]
pub struct ContextMenuSpec {
    pub anchor: Point<Pixels>,
    pub items: Vec<MenuItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuEvent {
    Opened,
    Closed,
    CommandTriggered(String),
}

/// Anchored popup context menu host wired to [`CommandRegistry`], [`Keymap`], and [`I18nEntity`].
pub struct ContextMenuHost {
    i18n: Entity<I18nEntity>,
    keymap: Keymap,
    active: Option<ContextMenuSpec>,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
}

impl EventEmitter<ContextMenuEvent> for ContextMenuHost {}

impl ContextMenuHost {
    pub fn new(i18n: Entity<I18nEntity>, keymap: Keymap) -> Self {
        Self {
            i18n,
            keymap,
            active: None,
            window_id: None,
            occlusion_id: None,
        }
    }

    pub fn bind_window(&mut self, window_id: WindowId) {
        self.window_id = Some(window_id);
    }

    pub fn set_keymap(&mut self, keymap: Keymap, cx: &mut Context<Self>) {
        self.keymap = keymap;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub fn open(&mut self, spec: ContextMenuSpec, cx: &mut Context<Self>) {
        let approx = Bounds {
            origin: spec.anchor,
            size: Size {
                width: px(220.0),
                height: px(spec.items.len().max(1) as f32 * ThemeMetrics::CONTROL_HEIGHT + 8.0),
            },
        };
        self.active = Some(spec);
        if self.occlusion_id.is_some() {
            update_global_occlusion(self.occlusion_id, OcclusionRegion::Rect(approx), cx);
        } else {
            self.occlusion_id =
                acquire_global_occlusion(self.window_id, OcclusionRegion::Rect(approx), cx);
        }
        cx.emit(ContextMenuEvent::Opened);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active.take().is_some() {
            release_global_occlusion(&mut self.occlusion_id, cx);
            cx.emit(ContextMenuEvent::Closed);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn trigger_command(&mut self, command_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        cx.emit(ContextMenuEvent::CommandTriggered(command_id.clone()));
        let _ = CommandRegistry::dispatch_global(
            &command_id,
            &serde_json::Value::Null,
            Some(window),
            cx,
        );
    }
}

impl Render for ContextMenuHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        let Some(spec) = &self.active else {
            return div();
        };
        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let disabled_text = colour_to_rgba(roles.disabled());
        let hover_bg = colour_to_rgba(roles.hover());

        let estimated_height = px(spec.items.len() as f32 * ThemeMetrics::CONTROL_HEIGHT + 8.0);
        let popup_size = Size {
            width: px(220.0),
            height: estimated_height,
        };
        let origin = clamp_popup_origin(spec.anchor, popup_size, window.viewport_size());
        let region = OcclusionRegion::Rect(Bounds {
            origin,
            size: popup_size,
        });
        if self.occlusion_id.is_none() {
            self.occlusion_id = acquire_global_occlusion(Some(win_id), region, cx);
        } else {
            update_global_occlusion(self.occlusion_id, region, cx);
        }

        let mut popup = div()
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .min_w(px(220.0))
            .py(px(ThemeMetrics::SPACING[0]))
            .bg(raised)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .flex()
            .flex_col();

        for item in &spec.items {
            match item {
                MenuItem::Separator => {
                    popup = popup.child(
                        div()
                            .h(px(1.0))
                            .my(px(ThemeMetrics::SPACING[0]))
                            .mx(px(ThemeMetrics::SPACING[1]))
                            .bg(border),
                    );
                }
                MenuItem::Command {
                    command_id,
                    label_ftl,
                } => {
                    let (avail, checked) = if let Some(reg) = cx.try_global::<CommandRegistry>() {
                        (
                            reg.availability(command_id, cx),
                            reg.is_checked(command_id, cx),
                        )
                    } else {
                        (CommandAvailability::Enabled, false)
                    };
                    if !avail.is_visible() {
                        continue;
                    }
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    let shortcut = self
                        .keymap
                        .display_shortcut_for(command_id, None)
                        .map(SharedString::from);
                    let enabled = avail.is_enabled();
                    let cmd = command_id.as_ref().to_owned();
                    let mut row = div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .h(px(ThemeMetrics::CONTROL_HEIGHT))
                        .px(px(ThemeMetrics::SPACING[2]))
                        .gap(px(ThemeMetrics::SPACING[3]))
                        .text_color(if enabled { text } else { disabled_text });
                    if enabled {
                        row = row
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                    this.trigger_command(cmd.clone(), window, cx);
                                }),
                            );
                    }
                    let display_label = if checked {
                        SharedString::from(format!("✓ {label_text}"))
                    } else {
                        label_text
                    };
                    row = row.child(display_label);
                    if let Some(sc) = shortcut {
                        row = row.child(div().text_color(muted).child(sc));
                    }
                    popup = popup.child(row);
                }
                MenuItem::LabelOnly { label_ftl } => {
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    popup = popup.child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                            .px(px(ThemeMetrics::SPACING[2]))
                            .text_color(disabled_text)
                            .child(label_text),
                    );
                }
                MenuItem::Submenu { label_ftl, .. } => {
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    popup = popup.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                            .px(px(ThemeMetrics::SPACING[2]))
                            .text_color(text)
                            .child(label_text)
                            .child(div().text_color(muted).child("›")),
                    );
                }
            }
        }

        div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                    this.close(cx);
                }),
            )
            .child(popup)
    }
}
