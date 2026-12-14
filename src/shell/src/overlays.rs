use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, AvailableSpace, Bounds, Context, Entity, EventEmitter,
    FocusHandle, Global, MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Size,
    Subscription, TitlebarOptions, Window, WindowBounds, WindowId, WindowKind, WindowOptions,
    accesskit, canvas, div, point, prelude::*, px, size,
};
use hikari_a11y::{ControlA11yExt, LiveRegion};
use hikari_theme::ThemeMetrics;
use serde_json::Value as JsonValue;

use crate::adapters::{I18nEntity, LocaleChanged};
use crate::commands::{CommandAvailability, CommandRegistry};
use crate::controls::{
    Button, ButtonKind, ControlColours, DialogCard, FooterRole, ProgressBar, ToolButton,
    control_scope, focus_as_tab, footer_order, popover_surface, rgba,
};
use crate::dialog_frame::{DIALOG_MARGIN_PX, IntMargins, IntRect, IntSize, centred_dialog_rect};
use crate::hotkey_capture::HotkeyCaptureMode;
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::keymap::{Keymap, KeymapHandle, open_shortcut_gesture};
use crate::menu_bar::{MenuItem, RenderedMenuRow, menu_row_colours, parse_mnemonic};
use crate::menu_placement::fit_menu_origin;
use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
    update_global_occlusion,
};
use crate::preferences::ShellPreferences;
use crate::theme_bridge::{active_theme, colour_to_rgba};
use crate::window_frame::{FrameMode, frame_mode};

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

struct OpenDialog {
    spec: DialogSpec,
    serial: u64,
    window: Option<AnyWindowHandle>,
    opening: bool,
    focus: FocusHandle,
    button_focus: Vec<FocusHandle>,
    focus_pending: bool,
}

/// Modal dialogs, each in its own window over its opener as qt-final's `DialogWindow`, stacked,
/// with Escape dismissal and themed button rows.
pub struct DialogHost {
    i18n: Entity<I18nEntity>,
    stack: Vec<OpenDialog>,
    next_serial: u64,
    hidden_questions: BTreeSet<String>,
    window_id: Option<WindowId>,
    opener: Option<AnyWindowHandle>,
    last_card_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<DialogHostEvent> for DialogHost {}

impl DialogHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            stack: Vec::new(),
            next_serial: 0,
            hidden_questions: BTreeSet::new(),
            window_id: None,
            opener: None,
            last_card_bounds: Rc::new(Cell::new(None)),
            _i18n_sub: None,
        }
    }

    /// The natural size of the last dialog opened, which its window takes.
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

    /// The dialog windows open over this host's window, bottom first.
    pub fn dialog_windows(&self) -> Vec<AnyWindowHandle> {
        self.stack.iter().filter_map(|d| d.window).collect()
    }

    /// Queues `spec`; its window opens over the opener once the opener has measured it.
    pub fn open(&mut self, spec: DialogSpec, cx: &mut Context<Self>) {
        let id = spec.id.clone();
        let button_focus = spec
            .buttons
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        self.next_serial += 1;
        self.stack.push(OpenDialog {
            spec,
            serial: self.next_serial,
            window: None,
            opening: false,
            focus: cx.focus_handle(),
            button_focus,
            focus_pending: true,
        });
        cx.emit(DialogHostEvent::Opened(id));
        cx.notify();
    }

    pub fn choose(&mut self, button_id: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(mut top) = self.stack.pop() else {
            return false;
        };
        if let Some(dialog) = top.window.take() {
            let back = self.stack.last().and_then(|d| d.window).or(self.opener);
            close_dialog_window(dialog, back, cx);
        }
        let chosen = button_id.map(str::to_owned);
        if let Some(cb) = top.spec.on_close.take() {
            cb(button_id, cx);
        }
        cx.emit(DialogHostEvent::Closed {
            id: top.spec.id,
            button: chosen,
        });
        cx.notify();
        true
    }

    /// Enter presses the first primary button, as Qt's default button.
    pub fn press_enter(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.stack.last().and_then(|top| {
            top.spec
                .buttons
                .iter()
                .find(|b| b.role == DialogButtonRole::Primary)
                .map(|b| b.id.to_string())
        }) else {
            return false;
        };
        self.choose(Some(&id), cx)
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

    fn is_top(&self, serial: u64) -> bool {
        self.stack.last().is_some_and(|d| d.serial == serial)
    }

    fn title(&self, level: usize, cx: &gpui::App) -> SharedString {
        let key = self.stack[level].spec.title_ftl.as_ref();
        SharedString::from(self.i18n.read(cx).get(key).into_owned())
    }

    fn card(&self, level: usize, frame: FrameMode, cx: &mut Context<Self>) -> AnyElement {
        let dialog = &self.stack[level];
        let top = &dialog.spec;
        let serial = dialog.serial;
        let close_label: SharedString =
            SharedString::from(self.i18n.read(cx).get("main-window-close").into_owned());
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
        let roles: Vec<FooterRole> = buttons.iter().map(|(_, _, r)| r.footer_role()).collect();
        let entity = cx.entity();
        let mut card = DialogCard::new(
            gpui::ElementId::from((gpui::ElementId::from("hikari-dialog"), top.id.clone())),
            self.title(level, cx),
        )
        .windowed(frame);
        if top.dismissible_with_escape {
            let closer = entity.clone();
            card = card.on_close(close_label, move |_, _, cx| {
                closer.update(cx, |this, cx| {
                    if this.is_top(serial) {
                        this.dismiss_escape(cx);
                    }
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
            let (btn_id, label, role) = buttons[index].clone();
            let chooser = entity.clone();
            let button = Button::new(("hikari-dialog-btn", index), label)
                .kind(role.button_kind())
                .track_focus(&dialog.button_focus[index])
                .on_click(move |_, _, cx| {
                    chooser.update(cx, |this, cx| {
                        if this.is_top(serial) {
                            this.choose(Some(&btn_id), cx);
                        }
                    });
                });
            card = card.button(button);
        }
        card.into_any_element()
    }

    fn render_level(
        &mut self,
        level: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, AnyElement)> {
        let dialog = self.stack.get_mut(level)?;
        let serial = dialog.serial;
        let focus = dialog.focus.clone();
        let button_focus = dialog.button_focus.clone();
        let default_index = dialog
            .spec
            .buttons
            .iter()
            .position(|b| b.role == DialogButtonRole::Primary);
        if std::mem::take(&mut dialog.focus_pending) {
            if let Some(index) = default_index {
                let first = button_focus[index].clone();
                window.defer(cx, move |window, cx| focus_as_tab(&first, window, cx));
            } else {
                window.focus(&focus, cx);
            }
        }
        let is_alert = dialog
            .spec
            .buttons
            .iter()
            .any(|b| b.role == DialogButtonRole::Danger);
        let id = dialog.spec.id.clone();
        let title = self.title(level, cx);
        let card = self.card(level, frame_mode(cx), cx);
        let keys = cx.entity();
        let root = control_scope(
            div()
                .id(SharedString::from(format!("hikari-dialog-frame-{id}")))
                .track_focus(&focus)
                .w_full()
                .a11y_dialog(title.clone(), true, is_alert)
                .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                    let on_other_button = button_focus
                        .iter()
                        .enumerate()
                        .any(|(i, f)| Some(i) != default_index && f.is_focused(window));
                    let handled = keys.update(cx, |this, cx| {
                        if !this.is_top(serial) {
                            return false;
                        }
                        match event.keystroke.key.as_str() {
                            "escape" => this.dismiss_escape(cx),
                            "enter" if !on_other_button => this.press_enter(cx),
                            _ => false,
                        }
                    });
                    if handled {
                        cx.stop_propagation();
                    }
                })
                .child(card),
        );
        Some((title, root.into_any_element()))
    }

    fn measure_and_open(
        &mut self,
        level: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let dialog = &mut self.stack[level];
        dialog.opening = true;
        let serial = dialog.serial;
        let frame = frame_mode(cx);
        let title = self.title(level, cx);
        let cards = [self.card(level, frame, cx), self.card(level, frame, cx)];
        let natural_cell = Rc::clone(&self.last_card_bounds);
        let host = cx.entity();
        measure_then_open(cards, move |bounds, text, cx| {
            natural_cell.set(Some(Bounds::new(Point::default(), bounds.size)));
            let options = dialog_window_options(bounds, frame, title.clone());
            open_dialog_window(host, serial, options, title, text, cx);
        })
    }
}

/// The text style a dialog inherits from where its opener rendered it.
#[derive(Clone)]
pub(crate) struct OpenerText {
    family: SharedString,
    size: gpui::AbsoluteLength,
    line_height: gpui::DefiniteLength,
}

/// Lays a card out in the opener as its own window will, then calls `open` with the window's
/// bounds and the opener's text style. As qt-final's `DialogWindow`, the window takes the card's
/// natural width up to the room on screen, its height at that width, and sits centred 20 px below
/// the opener's centre. `cards` are two copies of the card, one per layout pass.
pub(crate) fn measure_then_open(
    cards: [AnyElement; 2],
    open: impl FnOnce(Bounds<Pixels>, OpenerText, &mut gpui::App) + 'static,
) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            let style = window.text_style();
            let text = OpenerText {
                family: style.font_family,
                size: style.font_size,
                line_height: style.line_height,
            };
            let opener = window.bounds();
            let area = window
                .display(cx)
                .map_or(opener, |display| display.visible_bounds());
            let room = area.size.width - px(2.0 * DIALOG_MARGIN_PX as f32);
            let [mut wide, fitted] = cards;
            let unwrapped = wide.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let width = if unwrapped.width < room {
                unwrapped.width.ceil()
            } else {
                room.floor()
            };
            let mut fitted = div().w(width).child(fitted).into_any_element();
            let natural = fitted.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let bounds = centred_dialog_bounds(opener, natural, area);
            cx.defer(move |cx| open(bounds, text, cx));
        },
        |_, _, _, _| {},
    )
    .size_0()
}

/// Activates the window once gpui has opened it, since gpui on Linux opens windows inactive,
/// then calls `done` with it, or with `None` if it couldn't open.
pub(crate) fn when_open<V: 'static, E: 'static>(
    opening: gpui::Task<Result<gpui::WindowHandle<V>, E>>,
    cx: &mut gpui::App,
    done: impl FnOnce(Option<AnyWindowHandle>, &mut gpui::App) + 'static,
) {
    cx.spawn(async move |cx| {
        let opened = opening.await.ok().map(AnyWindowHandle::from);
        cx.update(|cx| {
            if let Some(opened) = opened {
                opened
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
            done(opened, cx)
        });
    })
    .detach();
}

/// Closes `dialog` after the current update and gives the window under it back its activation.
pub(crate) fn close_dialog_window(
    dialog: AnyWindowHandle,
    back: Option<AnyWindowHandle>,
    cx: &mut gpui::App,
) {
    cx.defer(move |cx| {
        dialog
            .update(cx, |_, window, _| window.remove_window())
            .ok();
        if let Some(back) = back {
            back.update(cx, |_, window, _| window.activate_window())
                .ok();
        }
    });
}

/// A dialog window's root: `content` at the window's width and its own height, the window
/// following that height as qt-final's fixed-size `DialogWindow` follows its content.
pub(crate) fn dialog_window_root(
    content: Option<AnyElement>,
    text: &OpenerText,
    cx: &gpui::App,
) -> gpui::Div {
    let c = ControlColours::active(cx);
    let fit = canvas(
        |bounds, window, _| {
            let viewport = window.viewport_size();
            if (bounds.size.height - viewport.height).abs() >= px(1.0) {
                window.resize(size(viewport.width, bounds.size.height));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    div()
        .size_full()
        .bg(rgba(c.panel))
        .font_family(text.family.clone())
        .text_size(text.size)
        .line_height(text.line_height)
        .text_color(rgba(c.text))
        .children(content.map(|content| {
            div()
                .relative()
                .w_full()
                .flex_none()
                .child(content)
                .child(fit)
        }))
}

/// A modal dialog window over the focused window, framed as `appearance.titleBar` says.
pub(crate) fn dialog_window_options(
    bounds: Bounds<Pixels>,
    frame: FrameMode,
    title: SharedString,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..Default::default()
        }),
        kind: WindowKind::Dialog,
        // MUST KILL: gpui on Linux ignores is_resizable, so users can resize these fixed dialogs
        is_resizable: false,
        is_minimizable: false,
        window_decorations: Some(frame.decorations()),
        ..Default::default()
    }
}

fn int_rect(bounds: Bounds<Pixels>) -> IntRect {
    IntRect::new(
        f32::from(bounds.origin.x).round() as i32,
        f32::from(bounds.origin.y).round() as i32,
        f32::from(bounds.size.width).round() as i32,
        f32::from(bounds.size.height).round() as i32,
    )
}

fn centred_dialog_bounds(
    opener: Bounds<Pixels>,
    natural: Size<Pixels>,
    area: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let natural = IntSize::new(
        f32::from(natural.width).ceil() as i32,
        f32::from(natural.height).ceil() as i32,
    );
    let rect = centred_dialog_rect(
        int_rect(opener),
        natural,
        int_rect(area),
        IntMargins::default(),
    );
    Bounds::new(
        point(px(rect.x as f32), px(rect.y as f32)),
        size(px(rect.width as f32), px(rect.height as f32)),
    )
}

fn open_dialog_window(
    host: Entity<DialogHost>,
    serial: u64,
    options: WindowOptions,
    title: SharedString,
    text: OpenerText,
    cx: &mut gpui::App,
) {
    let Some(level) = host.read(cx).stack.iter().position(|d| d.serial == serial) else {
        return;
    };
    let view_host = host.clone();
    let opened = cx.open_window(options, move |window, cx| {
        let closer = view_host.clone();
        window.on_window_should_close(cx, move |_, cx| {
            closer.update(cx, |host, cx| {
                if host.is_top(serial) {
                    host.dismiss_escape(cx);
                }
            });
            false
        });
        cx.new(|_| DialogWindow {
            host: view_host,
            level,
            title,
            text,
        })
    });
    when_open(opened, cx, move |opened, cx| match opened {
        Some(handle) => {
            let kept = host.update(cx, |host, _| {
                let dialog = host.stack.iter_mut().find(|d| d.serial == serial);
                dialog.map(|dialog| dialog.window.replace(handle)).is_some()
            });
            if !kept {
                close_dialog_window(handle, None, cx);
            }
        }
        None => host.update(cx, |host, cx| {
            if host.is_top(serial) {
                host.choose(None, cx);
            }
        }),
    });
}

struct DialogWindow {
    host: Entity<DialogHost>,
    level: usize,
    title: SharedString,
    text: OpenerText,
}

impl Render for DialogWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let level = self.level;
        let content = self
            .host
            .update(cx, |host, cx| host.render_level(level, window, cx));
        let content = content.map(|(title, content)| {
            if title != self.title {
                window.set_window_title(&title);
                self.title = title;
            }
            content
        });
        dialog_window_root(content, &self.text, cx)
    }
}

impl Render for DialogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        self.opener = Some(window.window_handle());
        let layer = div().id("hikari-dialog-layer");
        if self.stack.is_empty() {
            return layer;
        }
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |this, _, _: &LocaleChanged, cx| {
                cx.notify();
                for dialog in this.dialog_windows() {
                    dialog.update(cx, |_, window, _| window.refresh()).ok();
                }
            }));
        }
        match self.stack.iter().position(|d| d.window.is_none()) {
            Some(level) if !self.stack[level].opening => {
                layer.child(self.measure_and_open(level, cx))
            }
            _ => layer,
        }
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
    anchor_bounds: Option<Bounds<Pixels>>,
    highlighted_item: Option<usize>,
    open_submenu: Option<usize>,
    submenu_highlighted: Option<usize>,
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
            anchor_bounds: None,
            highlighted_item: None,
            open_submenu: None,
            submenu_highlighted: None,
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
        self.highlighted_item
    }

    pub fn open_submenu(&self) -> Option<usize> {
        self.open_submenu
    }

    pub fn submenu_highlighted(&self) -> Option<usize> {
        self.submenu_highlighted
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
        self.anchor_bounds = None;
        self.highlighted_item = None;
        self.open_submenu = None;
        self.submenu_highlighted = None;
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
        self.open(spec, cx);
        self.anchor_bounds = Some(anchor_bounds);
    }

    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active.take().is_some() {
            self.anchor_bounds = None;
            self.highlighted_item = None;
            self.open_submenu = None;
            self.submenu_highlighted = None;
            release_global_occlusion(&mut self.occlusion_id, cx);
            cx.emit(ContextMenuEvent::Closed);
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Moves keyboard highlight by `delta` (`+1` Down, `-1` Up) in the active menu or open submenu.
    pub fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(spec) = &self.active else {
            return false;
        };
        if let Some(sub_idx) = self.open_submenu
            && let Some(MenuItem::Submenu { items, .. }) = spec.items.get(sub_idx)
        {
            let next = step_selectable_item(items, self.submenu_highlighted, delta);
            if next != self.submenu_highlighted {
                self.submenu_highlighted = next;
                cx.notify();
                return true;
            }
            return false;
        }
        let next = step_selectable_item(&spec.items, self.highlighted_item, delta);
        if next != self.highlighted_item {
            self.highlighted_item = next;
            cx.notify();
            return true;
        }
        false
    }

    /// Opens the submenu at the currently highlighted item (Right arrow) and highlights its first item.
    pub fn open_highlighted_submenu(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(spec) = &self.active else {
            return false;
        };
        let Some(idx) = self.highlighted_item else {
            return false;
        };
        let Some(MenuItem::Submenu { items, .. }) = spec.items.get(idx) else {
            return false;
        };
        self.open_submenu = Some(idx);
        self.submenu_highlighted = step_selectable_item(items, None, 1);
        cx.notify();
        true
    }

    /// Closes an open submenu (Left arrow), returning highlight to its parent item.
    pub fn close_submenu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.open_submenu.take().is_some() {
            self.submenu_highlighted = None;
            cx.notify();
            return true;
        }
        false
    }

    /// Activates the currently highlighted command or opens a highlighted submenu (Return / Space).
    pub fn activate_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(spec) = &self.active else {
            return false;
        };
        if let Some(sub_idx) = self.open_submenu
            && let Some(item_idx) = self.submenu_highlighted
            && let Some(MenuItem::Submenu { items, .. }) = spec.items.get(sub_idx)
        {
            if let Some(MenuItem::Command { command_id, .. }) = items.get(item_idx) {
                let cmd = command_id.as_ref().to_owned();
                self.trigger_command(cmd, window, cx);
                return true;
            }
            return false;
        }
        let Some(idx) = self.highlighted_item else {
            return false;
        };
        match spec.items.get(idx) {
            Some(MenuItem::Command { command_id, .. }) => {
                let cmd = command_id.as_ref().to_owned();
                self.trigger_command(cmd, window, cx);
                true
            }
            Some(MenuItem::Submenu { .. }) => self.open_highlighted_submenu(cx),
            _ => false,
        }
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
        self.trigger_command(command_id, window, cx);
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
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let dir = self.i18n.read(cx).direction();
        self.last_rendered_rows.clear();
        let Some(spec) = &self.active else {
            return div();
        };
        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let hover_bg = colour_to_rgba(roles.hover());

        let estimated_height = px(spec.items.len() as f32 * ThemeMetrics::CONTROL_HEIGHT + 8.0);
        let popup_size = Size {
            width: px(220.0),
            height: estimated_height,
        };
        let viewport = window.viewport_size();
        let origin = if let Some(anchor_bounds) = self.anchor_bounds {
            fit_menu_origin(
                Bounds {
                    origin: Point::default(),
                    size: viewport,
                },
                anchor_bounds,
                spec.anchor,
                popup_size,
            )
        } else {
            clamp_popup_origin(spec.anchor, popup_size, viewport)
        };
        let region = OcclusionRegion::Rect(Bounds {
            origin,
            size: popup_size,
        });
        if self.occlusion_id.is_none() {
            self.occlusion_id = acquire_global_occlusion(Some(win_id), region, cx);
        } else {
            update_global_occlusion(self.occlusion_id, region, cx);
        }

        let context_menu_label = SharedString::from(
            self.i18n
                .read(cx)
                .get("main-window-context-menu")
                .into_owned(),
        );
        let mut popup = div()
            .id("hikari-context-menu")
            .a11y_menu(context_menu_label)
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

        let mut submenu_popup = None;
        let mut rendered_rows = Vec::new();
        for (item_idx, item) in spec.items.iter().enumerate() {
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
                        .display_shortcut_for_command(command_id, cx)
                        .map(SharedString::from);
                    let enabled = avail.is_enabled();
                    let row_colours = menu_row_colours(&theme, enabled);
                    let highlighted = self.highlighted_item == Some(item_idx);
                    let cmd = command_id.as_ref().to_owned();
                    let mut row = div()
                        .id(("hikari-ctx-item", item_idx))
                        .a11y_menu_item(
                            label_text.clone(),
                            shortcut.clone(),
                            checked.then_some(true),
                            !enabled,
                        )
                        .aria_selected(highlighted)
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .justify_between()
                        .h(px(ThemeMetrics::CONTROL_HEIGHT))
                        .px(px(ThemeMetrics::SPACING[2]))
                        .gap(px(ThemeMetrics::SPACING[3]))
                        .text_align_for(dir)
                        .text_color(row_colours.label);
                    if highlighted && enabled {
                        row = row.bg(hover_bg);
                    }
                    if enabled {
                        row = row
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    this.click_command_item(
                                        cmd.clone(),
                                        event.modifiers.shift,
                                        window,
                                        cx,
                                    );
                                }),
                            );
                    }
                    let display_label = if checked {
                        SharedString::from(format!("✓ {label_text}"))
                    } else {
                        label_text
                    };
                    rendered_rows.push(RenderedMenuRow {
                        label: display_label.clone(),
                        enabled,
                        colours: row_colours,
                    });
                    row = row.child(display_label);
                    if let Some(sc) = shortcut {
                        row = row.child(div().text_color(row_colours.shortcut).child(sc));
                    }
                    popup = popup.child(row);
                }
                MenuItem::LabelOnly { label_ftl } => {
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    let row_colours = menu_row_colours(&theme, false);
                    rendered_rows.push(RenderedMenuRow {
                        label: label_text.clone(),
                        enabled: false,
                        colours: row_colours,
                    });
                    popup = popup.child(
                        div()
                            .id(("hikari-ctx-label", item_idx))
                            .a11y_menu_item(label_text.clone(), None, None, true)
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                            .px(px(ThemeMetrics::SPACING[2]))
                            .text_align_for(dir)
                            .text_color(row_colours.label)
                            .child(label_text),
                    );
                }
                MenuItem::Submenu {
                    label_ftl, items, ..
                } => {
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    let expanded = self.open_submenu == Some(item_idx);
                    let highlighted = self.highlighted_item == Some(item_idx);
                    let mut row = div()
                        .id(("hikari-ctx-sub", item_idx))
                        .role(accesskit::Role::MenuItem)
                        .aria_label(label_text.clone())
                        .aria_expanded(expanded)
                        .aria_selected(highlighted)
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .justify_between()
                        .h(px(ThemeMetrics::CONTROL_HEIGHT))
                        .px(px(ThemeMetrics::SPACING[2]))
                        .gap(px(ThemeMetrics::SPACING[3]))
                        .text_align_for(dir)
                        .text_color(text)
                        .child(label_text.clone())
                        .child(div().text_color(muted).child(dir.chevron_forward()));
                    if highlighted {
                        row = row.bg(hover_bg);
                    }
                    popup = popup.child(row);

                    if expanded {
                        let sub_x = if dir.is_rtl() {
                            (origin.x - px(180.0)).max(px(4.0))
                        } else {
                            origin.x + px(220.0)
                        };
                        let mut sub = div()
                            .id(("hikari-ctx-submenu", item_idx))
                            .a11y_menu(label_text)
                            .absolute()
                            .left(sub_x)
                            .top(origin.y + px(item_idx as f32 * ThemeMetrics::CONTROL_HEIGHT))
                            .min_w(px(180.0))
                            .py(px(ThemeMetrics::SPACING[0]))
                            .bg(raised)
                            .border_1()
                            .border_color(border)
                            .rounded(px(ThemeMetrics::POPUP_RADIUS))
                            .flex()
                            .flex_col();
                        for (sub_i, sub_item) in items.iter().enumerate() {
                            match sub_item {
                                MenuItem::Command {
                                    command_id,
                                    label_ftl,
                                } => {
                                    let (avail, checked) =
                                        if let Some(reg) = cx.try_global::<CommandRegistry>() {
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
                                    let sub_label: SharedString = {
                                        let i18n = self.i18n.read(cx).runtime();
                                        let raw = i18n.get(label_ftl.as_ref());
                                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                                    };
                                    let sub_shortcut = self
                                        .display_shortcut_for_command(command_id, cx)
                                        .map(SharedString::from);
                                    let enabled = avail.is_enabled();
                                    let row_colours = menu_row_colours(&theme, enabled);
                                    let sub_highlighted = self.submenu_highlighted == Some(sub_i);
                                    let cmd = command_id.as_ref().to_owned();
                                    let mut sub_row = div()
                                        .id(("hikari-ctx-sub-item", item_idx * 256 + sub_i))
                                        .a11y_menu_item(
                                            sub_label.clone(),
                                            sub_shortcut.clone(),
                                            checked.then_some(true),
                                            !enabled,
                                        )
                                        .aria_selected(sub_highlighted)
                                        .flex()
                                        .flex_row_for(dir)
                                        .items_center()
                                        .justify_between()
                                        .h(px(ThemeMetrics::CONTROL_HEIGHT))
                                        .px(px(ThemeMetrics::SPACING[2]))
                                        .gap(px(ThemeMetrics::SPACING[3]))
                                        .text_align_for(dir)
                                        .text_color(row_colours.label);
                                    if sub_highlighted && enabled {
                                        sub_row = sub_row.bg(hover_bg);
                                    }
                                    if enabled {
                                        sub_row = sub_row
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this,
                                                          event: &MouseDownEvent,
                                                          window,
                                                          cx| {
                                                        this.click_command_item(
                                                            cmd.clone(),
                                                            event.modifiers.shift,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            );
                                    }
                                    let display_label = if checked {
                                        SharedString::from(format!("✓ {sub_label}"))
                                    } else {
                                        sub_label
                                    };
                                    rendered_rows.push(RenderedMenuRow {
                                        label: display_label.clone(),
                                        enabled,
                                        colours: row_colours,
                                    });
                                    sub_row = sub_row.child(display_label);
                                    if let Some(sc) = sub_shortcut {
                                        sub_row = sub_row.child(
                                            div().text_color(row_colours.shortcut).child(sc),
                                        );
                                    }
                                    sub = sub.child(sub_row);
                                }
                                MenuItem::LabelOnly { label_ftl } => {
                                    let sub_label: SharedString = {
                                        let i18n = self.i18n.read(cx).runtime();
                                        let raw = i18n.get(label_ftl.as_ref());
                                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                                    };
                                    let row_colours = menu_row_colours(&theme, false);
                                    rendered_rows.push(RenderedMenuRow {
                                        label: sub_label.clone(),
                                        enabled: false,
                                        colours: row_colours,
                                    });
                                    sub = sub.child(
                                        div()
                                            .id(("hikari-ctx-sub-label", item_idx * 256 + sub_i))
                                            .a11y_menu_item(sub_label.clone(), None, None, true)
                                            .flex()
                                            .flex_row_for(dir)
                                            .items_center()
                                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                                            .px(px(ThemeMetrics::SPACING[2]))
                                            .text_align_for(dir)
                                            .text_color(row_colours.label)
                                            .child(sub_label),
                                    );
                                }
                                MenuItem::Separator => {
                                    sub = sub.child(
                                        div()
                                            .h(px(1.0))
                                            .my(px(ThemeMetrics::SPACING[0]))
                                            .mx(px(ThemeMetrics::SPACING[1]))
                                            .bg(border),
                                    );
                                }
                                MenuItem::Submenu { .. } => {}
                            }
                        }
                        submenu_popup = Some(sub);
                    }
                }
            }
        }

        self.last_rendered_rows = rendered_rows;
        let mut overlay = div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                    this.close(cx);
                }),
            )
            .child(popup);
        if let Some(sub) = submenu_popup {
            overlay = overlay.child(sub);
        }
        overlay
    }
}

fn step_selectable_item(items: &[MenuItem], current: Option<usize>, delta: isize) -> Option<usize> {
    let selectable: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| match item {
            MenuItem::Command { .. } | MenuItem::Submenu { .. } => Some(idx),
            MenuItem::Separator | MenuItem::LabelOnly { .. } => None,
        })
        .collect();
    if selectable.is_empty() {
        return None;
    }
    let Some(cur) = current else {
        return if delta >= 0 {
            selectable.first().copied()
        } else {
            selectable.last().copied()
        };
    };
    let pos = selectable.iter().position(|&idx| idx == cur).unwrap_or(0);
    let len = selectable.len() as isize;
    let next_pos = (pos as isize + delta).rem_euclid(len) as usize;
    Some(selectable[next_pos])
}
