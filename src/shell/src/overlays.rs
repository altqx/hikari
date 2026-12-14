use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyView, Bounds, Context, Entity, EventEmitter, FocusHandle, Global, Pixels, Point, Render,
    SharedString, Size, Subscription, Window, WindowId, accesskit, canvas, div, prelude::*, px,
};
use hikari_a11y::{ControlA11yExt, LiveRegion};
use hikari_theme::ThemeMetrics;
use serde_json::Value as JsonValue;

use crate::adapters::{I18nEntity, LocaleChanged};
use crate::commands::CommandRegistry;
use crate::controls::{
    Button, ButtonKind, ControlColours, DialogCard, FooterRole, ProgressBar, ToolButton,
    control_scope, focus_as_tab, footer_order, popover_surface, rgba,
};
use crate::dynamic_menu::fill_open_submenus;
use crate::hotkey_capture::HotkeyCaptureMode;
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::keymap::{Keymap, KeymapHandle, open_shortcut_gesture};
use crate::menu_bar::{MenuItem, RenderedMenuRow};
use crate::menu_help::set_menu_help;
use crate::menu_hosts::{register_context_menu, register_dialog_host};
use crate::menu_popup::{
    MENU_ROW_HEIGHT, MenuAnchor, MenuKeyOutcome, MenuNav, MenuPopupHost, MenuPopupProps,
    command_id_of, literal_args, render_menu_popups,
};
use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
    update_global_occlusion,
};
use crate::preferences::ShellPreferences;
use crate::theme_bridge::{active_theme, colour_to_rgba};

pub const MAX_TOASTS: usize = 3;
/// How long an info toast stays before it fades, as in qt-final's `ToastStack`.
pub const TOAST_FADE_AFTER: Duration = Duration::from_millis(5_000);
const TOAST_WIDTH: f32 = 360.0;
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
#[derive(Debug)]
pub struct DialogMemoryStore {
    answers: HashMap<String, LastDialogAnswer>,
    order: VecDeque<String>,
    fill_last_answers: bool,
}

impl Default for DialogMemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl Global for DialogMemoryStore {}

fn dialog_value_from_json(value: &JsonValue) -> DialogValue {
    match value {
        JsonValue::Null => DialogValue::Empty,
        JsonValue::Bool(b) => DialogValue::Boolean(*b),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64()
                && let Ok(i32_val) = i32::try_from(i)
            {
                DialogValue::Integer(i32_val)
            } else {
                DialogValue::Number(n.as_f64().unwrap_or(0.0))
            }
        }
        JsonValue::String(s) => DialogValue::Text(s.clone()),
        other => DialogValue::Text(other.to_string()),
    }
}

fn named_values_from_json(value: Option<&JsonValue>) -> NamedDialogValues {
    let mut out = NamedDialogValues::new();
    let Some(JsonValue::Object(map)) = value else {
        return out;
    };
    for (k, v) in map {
        out.insert(k.clone(), dialog_value_from_json(v));
    }
    out
}

impl DialogMemoryStore {
    pub fn new() -> Self {
        Self {
            answers: HashMap::new(),
            order: VecDeque::new(),
            fill_last_answers: true,
        }
    }

    pub fn fill_last_answers(&self) -> bool {
        self.fill_last_answers
    }

    pub fn set_fill_last_answers(&mut self, enabled: bool) {
        self.fill_last_answers = enabled;
    }

    pub fn clear(&mut self) {
        self.answers.clear();
        self.order.clear();
    }

    /// Replaces stored dialog answers from `automation.dialogAnswers` setting rows (`"<key>\t<json>"`).
    pub fn load_setting_rows(&mut self, rows: &[String]) {
        self.clear();
        for row in rows {
            let Some((key, raw_json)) = row.split_once('\t') else {
                continue;
            };
            if key.is_empty() {
                continue;
            }
            let Ok(JsonValue::Object(obj)) = serde_json::from_str::<JsonValue>(raw_json) else {
                continue;
            };
            let initial = named_values_from_json(obj.get("sent"));
            let answer = named_values_from_json(obj.get("answered"));
            let pressed = obj.get("button").and_then(|v| v.as_i64()).unwrap_or(-1) as i32;
            if self.answers.len() >= MAX_DIALOG_MEMORY {
                break;
            }
            let id = key.to_owned();
            if self.answers.contains_key(&id) {
                self.order.retain(|k| k != &id);
            }
            self.order.push_back(id.clone());
            self.answers.insert(
                id,
                LastDialogAnswer {
                    initial,
                    answer,
                    pressed,
                },
            );
        }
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
        if !self.fill_last_answers {
            return initial_dialog_result(request);
        }
        match self.answers.get(dialog_id) {
            Some(last) => safe_prefill(request, last),
            None => initial_dialog_result(request),
        }
    }
}

/// Qt's `DialogButtonBox` roles: Primary = Accept, Secondary = Action, Danger = Destructive,
/// Cancel = Reject. The footer orders buttons by role the way qt-final did on the platform,
/// not by their order in [`DialogSpec::buttons`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogButtonRole {
    Primary,
    Secondary,
    Danger,
    Cancel,
}

impl DialogButtonRole {
    pub const fn footer_role(self) -> FooterRole {
        match self {
            Self::Primary => FooterRole::Accept,
            Self::Danger => FooterRole::Destructive,
            Self::Secondary => FooterRole::Action,
            Self::Cancel => FooterRole::Reject,
        }
    }

    pub const fn button_kind(self) -> ButtonKind {
        match self {
            Self::Primary => ButtonKind::Primary,
            Self::Danger => ButtonKind::Danger,
            Self::Secondary | Self::Cancel => ButtonKind::Normal,
        }
    }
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

/// A button's label and enabled state as the dialog body sees them right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogButtonLook {
    pub label: Option<SharedString>,
    pub enabled: bool,
}

/// Re-read on every render with a button id; `None` keeps the button's static label, enabled.
pub type DialogButtonState = Rc<dyn Fn(&str, &gpui::App) -> Option<DialogButtonLook>>;

pub struct DialogSpec {
    pub id: String,
    pub title_ftl: Cow<'static, str>,
    pub message: Option<SharedString>,
    pub body: Option<AnyView>,
    pub buttons: Vec<DialogButton>,
    pub button_state: Option<DialogButtonState>,
    /// The button Enter presses while it is enabled; `None` means the first `Primary` button.
    pub default_button: Option<Cow<'static, str>>,
    /// Focused when the dialog opens; `None` focuses the dialog card. Focus returns on close.
    pub initial_focus: Option<FocusHandle>,
    pub dismissible_with_escape: bool,
    pub on_close: Option<DialogCallback>,
}

impl DialogSpec {
    pub fn new(id: impl Into<String>, title_ftl: impl Into<Cow<'static, str>>) -> Self {
        Self {
            id: id.into(),
            title_ftl: title_ftl.into(),
            message: None,
            body: None,
            buttons: Vec::new(),
            button_state: None,
            default_button: None,
            initial_focus: None,
            dismissible_with_escape: true,
            on_close: None,
        }
    }

    pub fn confirm(
        id: impl Into<String>,
        title_ftl: impl Into<Cow<'static, str>>,
        message: impl Into<SharedString>,
    ) -> Self {
        Self::new(id, title_ftl)
            .message(message)
            .buttons(vec![DialogButton::cancel(), DialogButton::ok()])
    }

    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub fn body(mut self, body: impl Into<AnyView>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn buttons(mut self, buttons: Vec<DialogButton>) -> Self {
        self.buttons = buttons;
        self
    }

    pub fn default_button(mut self, id: impl Into<Cow<'static, str>>) -> Self {
        self.default_button = Some(id.into());
        self
    }

    pub fn initial_focus(mut self, focus: FocusHandle) -> Self {
        self.initial_focus = Some(focus);
        self
    }

    /// Runs with the pressed button id, or `None` for Escape.
    pub fn on_close(
        mut self,
        on_close: impl FnOnce(Option<&str>, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_close = Some(Box::new(on_close));
        self
    }

    fn look(&self, button: &DialogButton, cx: &gpui::App) -> Option<DialogButtonLook> {
        self.button_state
            .as_ref()
            .and_then(|state| state(&button.id, cx))
    }

    fn default_index(&self, cx: &gpui::App) -> Option<usize> {
        let index = match &self.default_button {
            Some(id) => self.buttons.iter().position(|b| b.id == *id),
            None => self
                .buttons
                .iter()
                .position(|b| b.role == DialogButtonRole::Primary),
        }?;
        let enabled = self
            .look(&self.buttons[index], cx)
            .is_none_or(|look| look.enabled);
        enabled.then_some(index)
    }

    fn default_button_id(&self, cx: &gpui::App) -> Option<String> {
        self.default_index(cx)
            .map(|index| self.buttons[index].id.to_string())
    }

    /// Lets the body drive button labels and enabled state, e.g. Save that is disabled while
    /// the name is invalid and reads "Replace" when the name exists.
    pub fn button_state(
        mut self,
        state: impl Fn(&str, &gpui::App) -> Option<DialogButtonLook> + 'static,
    ) -> Self {
        self.button_state = Some(Rc::new(state));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogHostEvent {
    Opened(String),
    Closed { id: String, button: Option<String> },
}

struct OpenDialog {
    spec: DialogSpec,
    focused: bool,
    focus_before: Option<FocusHandle>,
}

/// Modal dialog host supporting stacked dialogs, Enter and Escape, and qt-final's button rows.
pub struct DialogHost {
    i18n: Entity<I18nEntity>,
    stack: Vec<OpenDialog>,
    hidden_questions: BTreeSet<String>,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
    last_card_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: Option<FocusHandle>,
    button_focus: Vec<FocusHandle>,
    restore_focus: Option<FocusHandle>,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<DialogHostEvent> for DialogHost {}

impl DialogHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            stack: Vec::new(),
            hidden_questions: BTreeSet::new(),
            window_id: None,
            occlusion_id: None,
            last_card_bounds: Rc::new(Cell::new(None)),
            focus: None,
            button_focus: Vec::new(),
            restore_focus: None,
            _i18n_sub: None,
        }
    }

    pub fn last_card_bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_card_bounds.get()
    }

    pub fn set_hidden_questions(
        &mut self,
        ids: impl IntoIterator<Item = String>,
        cx: &mut Context<Self>,
    ) {
        self.hidden_questions = ids.into_iter().filter(|id| !id.is_empty()).collect();
        cx.notify();
    }

    pub fn is_question_hidden(&self, id: &str, cx: &gpui::App) -> bool {
        self.hidden_questions.contains(id)
            || cx
                .try_global::<ShellPreferences>()
                .is_some_and(|prefs| prefs.is_question_hidden(id))
    }

    /// Opens `spec` unless its ID is hidden by `notices.hiddenQuestions`.
    pub fn open_question(&mut self, spec: DialogSpec, cx: &mut Context<Self>) -> bool {
        if self.is_question_hidden(&spec.id, cx) {
            return false;
        }
        self.open(spec, cx);
        true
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
        self.stack.last().map(|d| d.spec.id.as_str())
    }

    pub fn open(&mut self, spec: DialogSpec, cx: &mut Context<Self>) {
        let id = spec.id.clone();
        self.stack.push(OpenDialog {
            spec,
            focused: false,
            focus_before: None,
        });
        if self.occlusion_id.is_none() {
            self.occlusion_id =
                acquire_global_occlusion(self.window_id, OcclusionRegion::Window, cx);
        }
        cx.emit(DialogHostEvent::Opened(id));
        cx.notify();
    }

    pub fn choose(&mut self, button_id: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(OpenDialog {
            spec: mut top,
            focus_before,
            ..
        }) = self.stack.pop()
        else {
            return false;
        };
        if self.stack.is_empty() {
            release_global_occlusion(&mut self.occlusion_id, cx);
        }
        self.restore_focus = focus_before;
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

    /// Presses the top dialog's default button, as Enter does; `false` when it is disabled.
    pub fn accept(&mut self, cx: &mut Context<Self>) -> bool {
        match self.stack.last().and_then(|d| d.spec.default_button_id(cx)) {
            Some(id) => self.choose(Some(&id), cx),
            None => false,
        }
    }

    /// Enter on the dialog: the same as [`Self::accept`].
    pub fn press_enter(&mut self, cx: &mut Context<Self>) -> bool {
        self.accept(cx)
    }

    pub fn dismiss_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .stack
            .last()
            .is_some_and(|d| d.spec.dismissible_with_escape)
        {
            self.choose(None, cx)
        } else {
            false
        }
    }

    fn sync_focus(
        &mut self,
        default_button: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        let own = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        if let Some(previous) = self.restore_focus.take() {
            window.focus(&previous, cx);
        }
        if let Some(top) = self.stack.last_mut()
            && !top.focused
        {
            top.focused = true;
            top.focus_before = window.focused(cx);
            match (top.spec.initial_focus.clone(), default_button) {
                (Some(initial), _) => window.focus(&initial, cx),
                (None, Some(button)) => {
                    window.defer(cx, move |window, cx| focus_as_tab(&button, window, cx))
                }
                (None, None) => window.focus(&own, cx),
            }
        }
        own
    }
}

impl Render for DialogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        register_dialog_host(win_id, cx.weak_entity(), cx);
        let count = self.stack.last().map_or(0, |top| top.spec.buttons.len());
        while self.button_focus.len() < count {
            self.button_focus.push(cx.focus_handle().tab_stop(true));
        }
        let button_focus = self.button_focus[..count].to_vec();
        let default_index = self.stack.last().and_then(|top| top.spec.default_index(cx));
        let focus = self.sync_focus(
            default_index.map(|index| button_focus[index].clone()),
            window,
            cx,
        );
        if self.stack.is_empty() {
            return div().id("hikari-dialog-layer");
        }
        if self.occlusion_id.is_none() {
            self.occlusion_id = acquire_global_occlusion(Some(win_id), OcclusionRegion::Window, cx);
        }
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let Some(OpenDialog { spec: top, .. }) = self.stack.last() else {
            return div().id("hikari-dialog-layer");
        };
        let title: SharedString =
            SharedString::from(self.i18n.read(cx).get(top.title_ftl.as_ref()).into_owned());
        let close_label: SharedString =
            SharedString::from(self.i18n.read(cx).get("main-window-close").into_owned());
        let buttons: Vec<(String, SharedString, DialogButtonRole, bool)> = top
            .buttons
            .iter()
            .map(|b| {
                let look = top.look(b, cx);
                let enabled = look.as_ref().is_none_or(|l| l.enabled);
                let label = look.and_then(|l| l.label).unwrap_or_else(|| {
                    SharedString::from(self.i18n.read(cx).get(b.label_ftl.as_ref()).into_owned())
                });
                (b.id.as_ref().to_owned(), label, b.role, enabled)
            })
            .collect();
        let is_alert = buttons
            .iter()
            .any(|(_, _, role, _)| *role == DialogButtonRole::Danger);
        let roles: Vec<FooterRole> = buttons
            .iter()
            .map(|(_, _, role, _)| role.footer_role())
            .collect();
        let entity = cx.entity();
        let mut card = DialogCard::new(
            gpui::ElementId::from((gpui::ElementId::from("hikari-dialog"), top.id.clone())),
            title.clone(),
        );
        if top.dismissible_with_escape {
            let closer = entity.clone();
            card = card.on_close(close_label, move |_, _, cx| {
                closer.update(cx, |this, cx| {
                    this.dismiss_escape(cx);
                });
            });
        }
        if let Some(msg) = &top.message {
            card = card.body(div().max_w(px(420.0)).child(msg.clone()));
        }
        if let Some(body) = &top.body {
            card = card.body(body.clone());
        }
        for index in footer_order(&roles) {
            let (btn_id, label, role, enabled) = buttons[index].clone();
            let chooser = entity.clone();
            let button = Button::new(("hikari-dialog-btn", index), label)
                .kind(role.button_kind())
                .disabled(!enabled)
                .track_focus(&button_focus[index])
                .on_click(move |_, _, cx| {
                    chooser.update(cx, |this, cx| {
                        this.choose(Some(&btn_id), cx);
                    });
                });
            card = card.button(button);
        }

        let card_bounds = Rc::clone(&self.last_card_bounds);
        let wrapper = div()
            .id(SharedString::from(format!(
                "hikari-dialog-frame-{}",
                top.id
            )))
            .relative()
            .a11y_dialog(title, true, is_alert)
            .child(
                canvas(
                    move |bounds, _, _| {
                        card_bounds.set(Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(card);

        let keys = entity;
        control_scope(
            div()
                .id("hikari-dialog-layer")
                .track_focus(&focus)
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let on_other_button = button_focus
                        .iter()
                        .enumerate()
                        .any(|(i, f)| Some(i) != default_index && f.is_focused(window));
                    let handled = match event.keystroke.key.as_str() {
                        "escape" => keys.update(cx, |this, cx| this.dismiss_escape(cx)),
                        "enter" if !on_other_button => keys.update(cx, |this, cx| this.accept(cx)),
                        _ => false,
                    };
                    if handled {
                        cx.stop_propagation();
                    }
                })
                .child(wrapper),
        )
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
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<SheetHostEvent> for SheetHost {}

impl SheetHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            active: None,
            window_id: None,
            occlusion_id: None,
            _i18n_sub: None,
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
        let panel_bg = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let backdrop = colour_to_rgba(roles.background().with_alpha(96));

        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let dir = self.i18n.read(cx).direction();
        let title: SharedString = SharedString::from(
            self.i18n
                .read(cx)
                .get(sheet.title_ftl.as_ref())
                .into_owned(),
        );
        let close_label: SharedString =
            SharedString::from(self.i18n.read(cx).get("main-window-close").into_owned());

        let header = div()
            .id(SharedString::from(format!(
                "hikari-sheet-title-{}",
                sheet.id
            )))
            .role(accesskit::Role::TitleBar)
            .aria_label(title.clone())
            .h(px(ThemeMetrics::DIALOG_TITLE_BAR_HEIGHT))
            .pl(px(ThemeMetrics::SPACING[2]))
            .pr(px(ThemeMetrics::SPACING[0]))
            .border_b_1()
            .border_color(border)
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .text_align_for(dir)
            .text_color(text)
            .child(title.clone())
            .child(
                ToolButton::new("hikari-sheet-close", "window-close", close_label).on_click(
                    cx.listener(|this, _, _window, cx| {
                        this.close(cx);
                    }),
                ),
            );

        let mut panel = div()
            .id(SharedString::from(format!("hikari-sheet-{}", sheet.id)))
            .a11y_dialog(title, true, false)
            .bg(panel_bg)
            .border_color(border)
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().child(sheet.body.clone()));

        let mut root = div().absolute().inset_0().bg(backdrop).flex();
        match dir.flip_sheet_side(sheet.side) {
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

fn sanitize_progress(progress: Option<f32>) -> Option<f32> {
    progress
        .filter(|p| p.is_finite())
        .map(|p| p.clamp(0.0, 1.0))
}

struct NewToast {
    level: ToastLevel,
    message: SharedString,
    text: SharedString,
    progress: Option<f32>,
    persistent: bool,
    ttl: Option<Duration>,
    action_label_ftl: Option<Cow<'static, str>>,
    action: Option<ToastAction>,
}

pub struct ToastItem {
    pub id: u64,
    pub level: ToastLevel,
    pub message: SharedString,
    pub text: SharedString,
    pub progress: Option<f32>,
    /// A progress toast stays until it is dismissed, even while it has no bar.
    pub persistent: bool,
    pub action_label_ftl: Option<Cow<'static, str>>,
    pub action: Option<ToastAction>,
    pub expires_at: Option<Instant>,
}

impl ToastItem {
    fn fades(&self) -> bool {
        matches!(self.level, ToastLevel::Info | ToastLevel::Success) && !self.persistent
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastHostEvent {
    Shown(u64),
    Dismissed(u64),
    OpenLogRequested,
}

/// Bounded stack of transient toast notifications styled from `hikari-theme`.
pub struct ToastHost {
    i18n: Entity<I18nEntity>,
    toasts: VecDeque<ToastItem>,
    next_id: u64,
    enabled: bool,
    folded: usize,
    hovered: Option<u64>,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<ToastHostEvent> for ToastHost {}

impl ToastHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            toasts: VecDeque::new(),
            next_id: 1,
            enabled: true,
            folded: 0,
            hovered: None,
            _i18n_sub: None,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Applies `notices.toasts` live; turning toasts off clears any currently visible toasts.
    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            self.folded = 0;
            while let Some(evicted) = self.toasts.pop_front() {
                cx.emit(ToastHostEvent::Dismissed(evicted.id));
            }
        }
        cx.notify();
    }

    pub fn len(&self) -> usize {
        self.toasts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    pub fn toast(&self, id: u64) -> Option<&ToastItem> {
        self.toasts.iter().find(|t| t.id == id)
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
        self.push_item(
            NewToast {
                level,
                message: message.into(),
                text: SharedString::default(),
                progress: None,
                persistent: false,
                ttl,
                action_label_ftl,
                action,
            },
            cx,
        )
    }

    /// Pushes a notice like qt-final's `ToastStack.post`: a semibold `title` over muted `text`.
    pub fn push_notice(
        &mut self,
        level: ToastLevel,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.push_item(
            NewToast {
                level,
                message: title.into(),
                text: text.into(),
                progress: None,
                persistent: false,
                ttl: None,
                action_label_ftl: None,
                action: None,
            },
            cx,
        )
    }

    /// Pushes a persistent progress toast with an optional finite `0.0..=1.0` bar and action button (for example Cancel).
    pub fn push_progress(
        &mut self,
        level: ToastLevel,
        message: impl Into<SharedString>,
        progress: Option<f32>,
        action_label_ftl: Option<Cow<'static, str>>,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.push_item(
            NewToast {
                level,
                message: message.into(),
                text: SharedString::default(),
                progress: sanitize_progress(progress),
                persistent: true,
                ttl: None,
                action_label_ftl,
                action,
            },
            cx,
        )
    }

    /// Updates a live progress toast's label and clamped `0.0..=1.0` fraction in place without re-emitting `Shown`.
    pub fn update_progress(
        &mut self,
        id: u64,
        message: impl Into<SharedString>,
        progress: Option<f32>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(toast) = self.toasts.iter_mut().find(|t| t.id == id) else {
            return false;
        };
        toast.message = message.into();
        toast.progress = sanitize_progress(progress);
        cx.notify();
        true
    }

    fn push_item(&mut self, toast: NewToast, cx: &mut Context<Self>) -> u64 {
        if !self.enabled
            || cx
                .try_global::<ShellPreferences>()
                .is_some_and(|prefs| !prefs.toasts_enabled)
        {
            return 0;
        }
        let id = self.next_id;
        self.next_id += 1;
        while self.toasts.len() >= MAX_TOASTS {
            let oldest_fading = self.toasts.iter().position(ToastItem::fades);
            if oldest_fading.is_none() {
                self.folded += 1;
            }
            if let Some(evicted) = self.toasts.remove(oldest_fading.unwrap_or(0)) {
                cx.emit(ToastHostEvent::Dismissed(evicted.id));
            }
        }
        let fades = matches!(toast.level, ToastLevel::Info | ToastLevel::Success)
            && !toast.persistent
            && toast.ttl.is_none();
        let ttl = toast.ttl.or(fades.then_some(TOAST_FADE_AFTER));
        let expires_at = ttl.map(|d| Instant::now() + d);
        if let Some(ttl) = ttl {
            self.schedule_prune(ttl, cx);
        }
        self.toasts.push_back(ToastItem {
            id,
            level: toast.level,
            message: toast.message,
            text: toast.text,
            progress: toast.progress,
            persistent: toast.persistent,
            action_label_ftl: toast.action_label_ftl,
            action: toast.action,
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

    fn schedule_prune(&self, after: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |host, cx| host.prune_expired(Instant::now(), cx));
        })
        .detach();
    }

    pub fn folded(&self) -> usize {
        self.folded
    }

    /// The pointer resting on a toast holds its fade, as in Qt; leaving restarts the full delay.
    pub fn set_hovered(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        if self.hovered == id {
            return;
        }
        if let Some(left) = self.hovered
            && let Some(toast) = self.toasts.iter_mut().find(|t| t.id == left)
            && toast.expires_at.is_some()
        {
            toast.expires_at = Some(Instant::now() + TOAST_FADE_AFTER);
            self.schedule_prune(TOAST_FADE_AFTER, cx);
        }
        self.hovered = id;
        cx.notify();
    }

    pub fn open_log_from_more(&mut self, cx: &mut Context<Self>) {
        self.folded = 0;
        cx.emit(ToastHostEvent::OpenLogRequested);
        cx.notify();
    }

    pub fn prune_expired(&mut self, now: Instant, cx: &mut Context<Self>) -> usize {
        let mut removed = 0;
        let mut idx = 0;
        while idx < self.toasts.len() {
            if self.hovered != Some(self.toasts[idx].id)
                && self.toasts[idx].expires_at.is_some_and(|exp| now >= exp)
            {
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let dir = self.i18n.read(cx).direction();
        let latest_polite = self
            .toasts
            .iter()
            .rev()
            .find(|t| matches!(t.level, ToastLevel::Info | ToastLevel::Success))
            .map(|t| t.message.clone())
            .unwrap_or_default();
        let latest_assertive = self
            .toasts
            .iter()
            .rev()
            .find(|t| matches!(t.level, ToastLevel::Warning | ToastLevel::Error))
            .map(|t| t.message.clone())
            .unwrap_or_default();
        if self.toasts.is_empty() && self.folded == 0 {
            return div()
                .child(LiveRegion::polite(
                    "hikari-toast-live-polite",
                    latest_polite,
                ))
                .child(LiveRegion::assertive(
                    "hikari-toast-live-assertive",
                    latest_assertive,
                ));
        }
        let colours = ControlColours::active(cx);
        let mut stack = div()
            .absolute()
            .bottom(px(
                ThemeMetrics::STATUS_BAR_HEIGHT + ThemeMetrics::SPACING[2]
            ))
            .w(px(TOAST_WIDTH))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(LiveRegion::polite(
                "hikari-toast-live-polite",
                latest_polite,
            ))
            .child(LiveRegion::assertive(
                "hikari-toast-live-assertive",
                latest_assertive,
            ));
        stack = if dir.is_rtl() {
            stack.left(px(ThemeMetrics::SPACING[2]))
        } else {
            stack.right(px(ThemeMetrics::SPACING[2]))
        };

        let dismiss_label: SharedString =
            SharedString::from(self.i18n.read(cx).get("main-window-dismiss").into_owned());
        let entity = cx.entity();

        for toast in self.toasts.iter().rev() {
            let id = toast.id;
            let (icon_role, ink) = match toast.level {
                ToastLevel::Info | ToastLevel::Success => ("notice-info", colours.text),
                ToastLevel::Warning => ("notice-warning", colours.warning),
                ToastLevel::Error => ("notice-error", colours.danger),
            };
            let action_label = toast
                .action_label_ftl
                .as_ref()
                .map(|ftl| SharedString::from(self.i18n.read(cx).get(ftl.as_ref()).into_owned()));
            let card_role = match toast.level {
                ToastLevel::Warning | ToastLevel::Error => accesskit::Role::Alert,
                ToastLevel::Info | ToastLevel::Success => accesskit::Role::Status,
            };
            let mut content = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(toast.message.clone()),
                );
            if !toast.text.is_empty() {
                content = content.child(
                    div()
                        .text_color(rgba(colours.muted))
                        .child(toast.text.clone()),
                );
            }
            if let Some(frac) = toast.progress {
                content = content.child(div().mt(px(4.0)).child(ProgressBar::new(
                    ("hikari-toast-progress", id as usize),
                    Some(frac),
                )));
            }
            if let Some(lbl) = action_label {
                let actor = entity.clone();
                content = content.child(
                    div()
                        .mt(px(4.0))
                        .ml(px(-6.0))
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .child(
                            Button::new(("hikari-toast-action", id as usize), lbl)
                                .flat()
                                .min_width(0.0)
                                .on_click(move |_, _, cx| {
                                    actor.update(cx, |this, cx| {
                                        this.trigger_action(id, cx);
                                    });
                                }),
                        ),
                );
            }
            let mut icon_slot = div().mt(px(1.0)).flex_shrink_0();
            if let Some(icon) = toast_icon(icon_role, ink, window, cx) {
                icon_slot = icon_slot.child(icon);
            }
            let dismisser = entity.clone();
            let card = popover_surface(&colours)
                .id(("hikari-toast", id as usize))
                .role(card_role)
                .aria_label(toast.message.clone())
                .w_full()
                .pt(px(10.0))
                .pb(px(10.0))
                .pl(px(12.0))
                .pr(px(6.0))
                .text_align_for(dir)
                .text_color(rgba(colours.text))
                .hover({
                    let raised = colours.raised;
                    move |s| s.bg(rgba(raised))
                })
                .on_hover({
                    let hoverer = entity.clone();
                    move |hovered: &bool, _, cx| {
                        let hovered = *hovered;
                        hoverer.update(cx, |this, cx| {
                            if hovered {
                                this.set_hovered(Some(id), cx);
                            } else if this.hovered == Some(id) {
                                this.set_hovered(None, cx);
                            }
                        });
                    }
                })
                .flex()
                .flex_row_for(dir)
                .items_start()
                .gap(px(10.0))
                .child(icon_slot)
                .child(content)
                .child(
                    ToolButton::new(
                        ("hikari-toast-dismiss", id as usize),
                        "tab-close",
                        dismiss_label.clone(),
                    )
                    .icon_size(14.0)
                    .on_click(move |_, _, cx| {
                        dismisser.update(cx, |this, cx| {
                            this.dismiss(id, cx);
                        });
                    }),
                );
            stack = stack.child(card);
        }
        if self.folded > 0 {
            let more = {
                let mut args = hikari_i18n::FluentArgs::new();
                args.set("count", self.folded);
                self.i18n
                    .read(cx)
                    .runtime()
                    .format("main-window-more-notice-s", &args)
            };
            let open_log: SharedString = SharedString::from(
                self.i18n
                    .read(cx)
                    .get("main-window-open-the-log")
                    .into_owned(),
            );
            let opener = entity.clone();
            stack = stack.child(
                div()
                    .w_full()
                    .py(px(4.0))
                    .pl(px(12.0))
                    .pr(px(4.0))
                    .bg(rgba(colours.panel))
                    .border_1()
                    .border_color(rgba(colours.line))
                    .rounded(px(4.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().text_color(rgba(colours.muted)).child(more))
                    .child(
                        Button::new("hikari-toast-more-log", open_log)
                            .flat()
                            .icon("log")
                            .min_width(0.0)
                            .on_click(move |_, _, cx| {
                                opener.update(cx, |this, cx| this.open_log_from_more(cx));
                            }),
                    ),
            );
        }

        stack
    }
}

fn toast_icon(
    role: &str,
    ink: hikari_theme::Colour,
    window: &Window,
    cx: &gpui::App,
) -> Option<gpui::Img> {
    let bridge = hikari_theme::IconBridge::try_global(cx)?;
    let theme = active_theme(cx);
    let accent = if role == "notice-info" {
        theme.roles.accent()
    } else {
        ink
    };
    bridge.icon_element(role, px(16.0), ink, accent, false, window)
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

/// Handles a context-menu row itself: `(command_id, args)`. Returns `false` to fall back to the command registry.
pub type ContextMenuHandler = Rc<dyn Fn(&str, &JsonValue, &mut Window, &mut gpui::App) -> bool>;

#[derive(Clone)]
pub struct ContextMenuSpec {
    pub anchor: Point<Pixels>,
    pub items: Vec<MenuItem>,
    /// Hang the menu below these bounds (⋯ buttons, the Menu key at a row) instead of at `anchor`.
    pub anchor_bounds: Option<Bounds<Pixels>>,
    pub on_activate: Option<ContextMenuHandler>,
}

impl std::fmt::Debug for ContextMenuSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenuSpec")
            .field("anchor", &self.anchor)
            .field("items", &self.items)
            .field("anchor_bounds", &self.anchor_bounds)
            .field("on_activate", &self.on_activate.is_some())
            .finish()
    }
}

impl ContextMenuSpec {
    pub fn new(anchor: Point<Pixels>, items: Vec<MenuItem>) -> Self {
        Self {
            anchor,
            items,
            anchor_bounds: None,
            on_activate: None,
        }
    }

    pub fn below(mut self, bounds: Bounds<Pixels>) -> Self {
        self.anchor_bounds = Some(bounds);
        self
    }

    pub fn on_activate(
        mut self,
        handler: impl Fn(&str, &JsonValue, &mut Window, &mut gpui::App) -> bool + 'static,
    ) -> Self {
        self.on_activate = Some(Rc::new(handler));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuEvent {
    Opened,
    Closed,
    CommandTriggered(String),
}

/// Per-window context-menu host; panels open it through [`crate::show_context_menu`].
pub struct ContextMenuHost {
    i18n: Entity<I18nEntity>,
    keymap: Keymap,
    active: Option<ContextMenuSpec>,
    nav: MenuNav,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
    _i18n_sub: Option<Subscription>,
    last_rendered_rows: Vec<RenderedMenuRow>,
}

impl EventEmitter<ContextMenuEvent> for ContextMenuHost {}

impl ContextMenuHost {
    pub fn new(i18n: Entity<I18nEntity>, keymap: Keymap) -> Self {
        Self {
            i18n,
            keymap,
            active: None,
            nav: MenuNav::default(),
            window_id: None,
            occlusion_id: None,
            _i18n_sub: None,
            last_rendered_rows: Vec::new(),
        }
    }

    pub fn last_rendered_rows(&self) -> &[RenderedMenuRow] {
        &self.last_rendered_rows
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

    pub fn highlighted_item(&self) -> Option<usize> {
        self.nav.highlighted(0)
    }

    pub fn open_submenu(&self) -> Option<usize> {
        self.nav.open_path().first().copied()
    }

    pub fn submenu_highlighted(&self) -> Option<usize> {
        (self.nav.depth() > 0)
            .then(|| self.nav.deepest_highlight())
            .flatten()
    }

    pub fn open(&mut self, spec: ContextMenuSpec, cx: &mut Context<Self>) {
        let approx = Bounds {
            origin: spec.anchor_bounds.map_or(spec.anchor, |b| b.bottom_left()),
            size: Size {
                width: px(220.0),
                height: px(spec.items.len().max(1) as f32 * MENU_ROW_HEIGHT + 4.0),
            },
        };
        self.active = Some(spec);
        self.nav = MenuNav::opened();
        if self.occlusion_id.is_some() {
            update_global_occlusion(self.occlusion_id, OcclusionRegion::Rect(approx), cx);
        } else {
            self.occlusion_id =
                acquire_global_occlusion(self.window_id, OcclusionRegion::Rect(approx), cx);
        }
        cx.emit(ContextMenuEvent::Opened);
        cx.notify();
    }

    pub fn open_anchored(
        &mut self,
        spec: ContextMenuSpec,
        anchor_bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.open(spec.below(anchor_bounds), cx);
    }

    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active.take().is_some() {
            self.nav = MenuNav::default();
            release_global_occlusion(&mut self.occlusion_id, cx);
            if let Some(window) = self.window_id {
                set_menu_help(window, None, cx);
            }
            cx.emit(ContextMenuEvent::Closed);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn with_nav<R>(&mut self, f: impl FnOnce(&[MenuItem], &mut MenuNav) -> R) -> Option<R> {
        let spec = self.active.as_ref()?;
        Some(f(&spec.items, &mut self.nav))
    }

    /// Moves keyboard highlight by `delta` (`+1` Down, `-1` Up) in the deepest open level.
    pub fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let items = self.active.as_ref().map(|s| s.items.clone());
        let Some(items) = items else {
            return false;
        };
        let moved = self.nav.move_highlight(&items, delta, cx);
        if moved {
            cx.notify();
        }
        moved
    }

    /// Opens the submenu at the highlighted row (Right arrow) and highlights its first row.
    pub fn open_highlighted_submenu(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(items) = self.active.as_ref().map(|s| s.items.clone()) else {
            return false;
        };
        let opened = self.nav.open_highlighted_submenu(&items, cx);
        if opened {
            cx.notify();
        }
        opened
    }

    /// Closes the deepest open submenu (Left arrow).
    pub fn close_submenu(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.with_nav(|_, nav| nav.close_submenu()).unwrap_or(false);
        if closed {
            cx.notify();
        }
        closed
    }

    /// Activates the highlighted row or opens a highlighted submenu (Return / Space).
    pub fn activate_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(items) = self.active.as_ref().map(|s| s.items.clone()) else {
            return false;
        };
        match self.nav.activate_highlighted(&items, cx) {
            Some(item) => {
                self.activate_item(item, false, window, cx);
                true
            }
            None => {
                cx.notify();
                false
            }
        }
    }

    /// Routes a key press while the menu is open. Returns `true` when consumed.
    pub fn handle_key(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(items) = self.active.as_ref().map(|s| s.items.clone()) else {
            return false;
        };
        let rtl = self.i18n.read(cx).direction().is_rtl();
        let outcome = self
            .nav
            .handle_key(&items, keystroke, self.i18n.read(cx).runtime(), rtl, cx);
        match outcome {
            MenuKeyOutcome::Activate(item) => self.activate_item(item, false, window, cx),
            MenuKeyOutcome::Dismiss => {
                self.close(cx);
            }
            MenuKeyOutcome::Unhandled => return false,
            MenuKeyOutcome::Handled | MenuKeyOutcome::NextMenu | MenuKeyOutcome::PreviousMenu => {
                cx.notify()
            }
        }
        true
    }

    pub fn display_shortcut_for_command(&self, command_id: &str, cx: &gpui::App) -> Option<String> {
        cx.try_global::<KeymapHandle>()
            .and_then(|h| h.0.read(cx).display_shortcut_for(command_id, None))
            .or_else(|| self.keymap.display_shortcut_for(command_id, None))
    }

    pub fn click_command_item(
        &mut self,
        command_id: String,
        shift_held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if shift_held {
            self.close(cx);
            let _ = open_shortcut_gesture(
                &command_id,
                None,
                true,
                HotkeyCaptureMode::Compact,
                Some(window),
                cx,
            );
            return;
        }
        self.trigger(command_id, JsonValue::Null, window, cx);
    }

    fn activate_item(
        &mut self,
        item: MenuItem,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command_id) = command_id_of(&item).map(str::to_owned) else {
            return;
        };
        if shift && !command_id.is_empty() && matches!(item, MenuItem::Command { .. }) {
            self.click_command_item(command_id, true, window, cx);
        } else {
            self.trigger(command_id, literal_args(&item), window, cx);
        }
    }

    fn trigger(
        &mut self,
        command_id: String,
        args: JsonValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handler = self.active.as_ref().and_then(|s| s.on_activate.clone());
        self.close(cx);
        cx.emit(ContextMenuEvent::CommandTriggered(command_id.clone()));
        let handled = handler.is_some_and(|h| h(&command_id, &args, window, cx));
        if !handled && !command_id.is_empty() {
            let _ = CommandRegistry::dispatch_global(&command_id, &args, Some(window), cx);
        }
    }
}

impl MenuPopupHost for ContextMenuHost {
    fn menu_parts(&mut self) -> Option<(&[MenuItem], &mut MenuNav)> {
        let spec = self.active.as_ref()?;
        Some((spec.items.as_slice(), &mut self.nav))
    }

    fn menu_activate(
        &mut self,
        item: MenuItem,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_item(item, shift, window, cx);
    }

    fn menu_dismiss(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
    }
}

impl Render for ContextMenuHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        register_context_menu(win_id, cx.entity().downgrade(), cx);
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let mut rows = Vec::new();
        if let Some(active) = self.active.as_mut() {
            fill_open_submenus(&mut active.items, &mut self.nav, cx);
        }
        let Some(spec) = self.active.clone() else {
            self.last_rendered_rows.clear();
            return div();
        };
        let dir = self.i18n.read(cx).direction();
        let name = SharedString::from(
            self.i18n
                .read(cx)
                .get("main-window-context-menu")
                .into_owned(),
        );
        let keymap = self.keymap.clone();
        let mut nav = std::mem::take(&mut self.nav);
        let popups = render_menu_popups(
            MenuPopupProps {
                root: &spec.items,
                anchor: spec
                    .anchor_bounds
                    .map_or(MenuAnchor::Point(spec.anchor), MenuAnchor::Below),
                a11y_name: name,
                id_prefix: "hikari-ctx",
                keymap: &keymap,
                i18n: self.i18n.clone(),
                direction: dir,
            },
            &mut nav,
            &mut rows,
            window,
            cx,
        );
        self.nav = nav;
        if let Some(bounds) = self.nav.popup_bounds() {
            update_global_occlusion(self.occlusion_id, OcclusionRegion::Rect(bounds), cx);
        }
        self.last_rendered_rows = rows;
        div().child(popups)
    }
}
