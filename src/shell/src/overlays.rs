use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, App, AvailableSpace, Bounds, Context, Entity,
    EventEmitter, FocusHandle, Global, Modifiers, MouseButton, Pixels, Point, Render, SharedString,
    Size, Subscription, Task, TitlebarOptions, WeakEntity, WeakFocusHandle, Window, WindowBounds,
    WindowId, WindowKind, WindowOptions, accesskit, canvas, div, point, prelude::*, px, size,
};
use hikari_a11y::{ControlA11yExt, LiveRegion};
use hikari_settings::{SettingValue, WindowId as SettingsWindowId, ids};
use hikari_theme::{ThemeMetrics, UiFontStyled as _};
use serde_json::Value as JsonValue;

use crate::adapters::{I18nEntity, LocaleChanged, SettingsEntity};
use crate::app_log::{LogSeverity, log_line};
use crate::commands::{CommandRegistry, CommandVia, note_command_use};
use crate::controls::{
    Button, ButtonKind, ControlColours, DialogCard, FooterRole, ProgressBar, ToolButton,
    control_scope, focus_as_tab, footer_order, push_button_focused, rgba, toast_surface,
};
use crate::dialog_frame::{
    DIALOG_MARGIN_PX, IntMargins, IntRect, IntSize, centred_dialog_rect, find_dialog_geometry,
    replace_dialog_geometry, restored_dialog_rect,
};
use crate::dynamic_menu::fill_open_submenus;
use crate::guide::{GuideSurface, has_guide_page, open_guide};
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::key_router::is_user_guide_key;
use crate::keymap::{Keymap, KeymapHandle, open_shortcut_gesture};
use crate::menu_bar::{MenuItem, RenderedMenuRow};
use crate::menu_help::clear_menu_help;
use crate::menu_hosts::register_context_menu;
use crate::menu_popup::{
    MENU_ROW_HEIGHT, MenuAnchor, MenuKeyOutcome, MenuNav, MenuPopupHost, MenuPopupProps, RowAction,
    capture_shortcut, command_id_of, flip_toggle, literal_args, render_menu_popups, row_action,
};
use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
    update_global_occlusion,
};
use crate::popup_kit::{NoticeSeverity, message_body, spoken_message};
use crate::preferences::ShellPreferences;
use crate::seams_adapters::{SettingsHandle, ToastHandle};
use crate::shell_windows::{
    active_shell_window, is_shell_window_open, next_shell_window, shell_window_of,
};
use crate::theme_bridge::{active_theme, colour_to_rgba};
use crate::window_frame::{FrameMode, frame_mode, granted_frame, is_wayland, resize_edges};

pub const MAX_TOASTS: usize = 3;
/// How long an info toast stays before it fades, as in qt-final's `ToastStack`.
pub const TOAST_FADE_AFTER: Duration = Duration::from_millis(5_000);
const HELD_FADE_CHECK: Duration = Duration::from_millis(500);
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
    /// Smaller, muted text under the message.
    pub detail: Option<SharedString>,
    /// The icon beside the message, as qt-final's `MessageBox` severity.
    pub severity: NoticeSeverity,
    pub body: Option<AnyView>,
    pub buttons: Vec<DialogButton>,
    pub button_state: Option<DialogButtonState>,
    pub button_min_widths: HashMap<Cow<'static, str>, f32>,
    /// The button Enter presses while it is enabled; `None` means the first `Primary` button.
    pub default_button: Option<Cow<'static, str>>,
    /// Focused when the dialog opens; `None` focuses the default button, else the dialog.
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
            detail: None,
            severity: NoticeSeverity::default(),
            body: None,
            buttons: Vec::new(),
            button_state: None,
            button_min_widths: HashMap::new(),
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

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn severity(mut self, severity: NoticeSeverity) -> Self {
        self.severity = severity;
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

    /// Lets the body drive button labels and enabled state, e.g. Save that is disabled while
    /// the name is invalid and reads "Replace" when the name exists. The dialog window keeps the
    /// width measured at open, so a label longer than its first value can clip.
    pub fn button_state(
        mut self,
        state: impl Fn(&str, &gpui::App) -> Option<DialogButtonLook> + 'static,
    ) -> Self {
        self.button_state = Some(Rc::new(state));
        self
    }

    /// Gives button `id` a least width, sized for its longest label, so a later
    /// [`Self::button_state`] label never clips in the window measured at open.
    pub fn button_min_width(mut self, id: impl Into<Cow<'static, str>>, min_width: f32) -> Self {
        self.button_min_widths.insert(id.into(), min_width);
        self
    }

    fn look(&self, button: &DialogButton, cx: &gpui::App) -> Option<DialogButtonLook> {
        self.button_state
            .as_ref()
            .and_then(|state| state(&button.id, cx))
    }

    fn default_slot(&self) -> Option<usize> {
        match &self.default_button {
            Some(id) => self.buttons.iter().position(|b| b.id == *id),
            None => {
                let first = |role| self.buttons.iter().position(|b| b.role == role);
                first(DialogButtonRole::Primary)
                    .or_else(|| first(DialogButtonRole::Cancel).filter(|_| self.is_message_box()))
            }
        }
    }

    fn is_message_box(&self) -> bool {
        self.message.is_some() && self.body.is_none()
    }

    /// In qt-final's `MessageBox` the filled button is the default one, Cancel included.
    fn button_kind(&self, index: usize) -> ButtonKind {
        let role = self.buttons[index].role;
        if !self.is_message_box() || role == DialogButtonRole::Danger {
            role.button_kind()
        } else if self.default_slot() == Some(index) {
            ButtonKind::Primary
        } else {
            ButtonKind::Normal
        }
    }

    fn default_index(&self, cx: &gpui::App) -> Option<usize> {
        let index = self.default_slot()?;
        let enabled = self
            .look(&self.buttons[index], cx)
            .is_none_or(|look| look.enabled);
        enabled.then_some(index)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogHostEvent {
    Opened(String),
    Closed { id: String, button: Option<String> },
}

/// How far a dialog blocks other windows, as qt-final's `Window.modality`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Modality {
    #[default]
    None,
    Window,
    Application,
}

pub type DialogAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// Whether a dialog may close now.
pub type AdmitClose = Rc<dyn Fn(&mut gpui::App) -> bool>;

/// qt-final's `DialogWindow` properties for [`open_dialog_window`].
#[derive(Clone)]
pub struct DialogWindowSpec {
    /// Key of the remembered geometry in `workspace.dialogGeometry`; empty remembers nothing.
    pub dialog_id: String,
    /// The guide page the title bar's Help button opens, when there is one; `dialog_id` if unset.
    pub guide_id: Option<String>,
    pub title: SharedString,
    /// The Fluent id of a title that follows the language; shown instead of `title`.
    pub title_ftl: Option<&'static str>,
    /// What a screen reader says after the title when the dialog opens.
    pub spoken_message: Option<SharedString>,
    pub modality: Modality,
    pub resizable: bool,
    pub closable: bool,
    pub flush: bool,
    pub footer_rule: bool,
    pub footer_margin: Option<f32>,
    pub smallest_width: Option<Pixels>,
    pub smallest_height: Option<Pixels>,
    /// How far below its natural size a resizable dialog without `smallest_*` may shrink, as Qt's
    /// `Layout.minimumHeight` below `Layout.preferredHeight`.
    pub shrink: Size<Pixels>,
    pub initial_focus: Option<FocusHandle>,
    /// Focuses `initial_focus` without Tab's reason, as qt-final dialogs that call a bare
    /// `forceActiveFocus()` after `open()` do, so it draws no focus ring.
    pub plain_initial_focus: bool,
    pub default_button: Option<FocusHandle>,
    /// Enter when no push button has focus, as qt-final's `enter()` clicking `defaultButton`.
    pub on_enter: Option<DialogAction>,
    pub on_accept: Option<DialogAction>,
    /// Escape, the close button and the window manager's close, when `closable`.
    pub on_reject: Option<DialogAction>,
    /// Asked before `on_reject`; `false` keeps the dialog open, as qt-final's `close.accepted = false`.
    /// It runs while the [`DialogHost`] is borrowed: only decide here, and open a question or use
    /// the dialog's handle from `cx.defer`.
    pub admit_close: Option<AdmitClose>,
}

impl DialogWindowSpec {
    pub fn new(dialog_id: impl Into<String>, title: impl Into<SharedString>) -> Self {
        Self {
            dialog_id: dialog_id.into(),
            guide_id: None,
            title: title.into(),
            title_ftl: None,
            spoken_message: None,
            modality: Modality::None,
            resizable: false,
            closable: true,
            flush: false,
            footer_rule: false,
            footer_margin: None,
            smallest_width: None,
            smallest_height: None,
            shrink: Size::default(),
            initial_focus: None,
            plain_initial_focus: false,
            default_button: None,
            on_enter: None,
            on_accept: None,
            on_reject: None,
            admit_close: None,
        }
    }

    /// A dialog whose title follows a language switch while it is open.
    pub fn titled(dialog_id: impl Into<String>, title_ftl: &'static str) -> Self {
        Self {
            title_ftl: Some(title_ftl),
            ..Self::new(dialog_id, "")
        }
    }
}

/// A view shown by [`open_dialog_window`]. Its render is the dialog's body; the footer row
/// is laid out by the dialog as qt-final's `leadingActions` and `buttons`.
pub trait DialogContent: Render {
    fn leading_actions(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    fn buttons(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Vec<AnyElement> {
        Vec::new()
    }
}

type FooterParts = Rc<dyn Fn(&mut Window, &mut gpui::App) -> (Vec<AnyElement>, Vec<AnyElement>)>;

enum DialogBody {
    Spec {
        spec: DialogSpec,
        button_focus: Vec<FocusHandle>,
    },
    View {
        view: AnyView,
        footer: FooterParts,
        spec: DialogWindowSpec,
    },
}

/// The DialogWindow properties every kind of dialog has.
#[derive(Clone)]
struct DialogFacts {
    dialog_id: String,
    modality: Modality,
    resizable: bool,
    closable: bool,
    flush: bool,
    footer_rule: bool,
    footer_margin: Option<f32>,
    smallest_width: Option<Pixels>,
    smallest_height: Option<Pixels>,
    shrink: Size<Pixels>,
}

enum Outcome {
    Button(Option<String>),
    Accept,
    Reject,
}

struct OpenDialog {
    body: DialogBody,
    serial: u64,
    window: Option<AnyWindowHandle>,
    opening: bool,
    focus: FocusHandle,
    focus_pending: bool,
}

impl OpenDialog {
    fn id(&self) -> &str {
        match &self.body {
            DialogBody::Spec { spec, .. } => &spec.id,
            DialogBody::View { spec, .. } => &spec.dialog_id,
        }
    }

    fn guide_id(&self) -> &str {
        match &self.body {
            DialogBody::Spec { spec, .. } => &spec.id,
            DialogBody::View { spec, .. } => spec.guide_id.as_ref().unwrap_or(&spec.dialog_id),
        }
    }

    fn facts(&self) -> DialogFacts {
        match &self.body {
            DialogBody::Spec { spec, .. } => DialogFacts {
                dialog_id: spec.id.clone(),
                modality: Modality::Window,
                resizable: false,
                closable: spec.dismissible_with_escape,
                flush: false,
                footer_rule: false,
                footer_margin: None,
                smallest_width: None,
                smallest_height: None,
                shrink: Size::default(),
            },
            DialogBody::View { spec, .. } => DialogFacts {
                dialog_id: spec.dialog_id.clone(),
                modality: spec.modality,
                resizable: spec.resizable,
                closable: spec.closable,
                flush: spec.flush,
                footer_rule: spec.footer_rule,
                footer_margin: spec.footer_margin,
                smallest_width: spec.smallest_width,
                smallest_height: spec.smallest_height,
                shrink: spec.shrink,
            },
        }
    }
}

#[derive(Default)]
struct DialogHosts(HashMap<WindowId, WeakEntity<DialogHost>>);

impl Global for DialogHosts {}

pub(crate) fn dialog_host_of(window: WindowId, cx: &gpui::App) -> Option<Entity<DialogHost>> {
    let hosts = &cx.try_global::<DialogHosts>()?.0;
    if let Some(host) = hosts.get(&window).and_then(WeakEntity::upgrade) {
        return Some(host);
    }
    hosts.values().filter_map(WeakEntity::upgrade).find(|host| {
        host.read(cx)
            .dialog_windows()
            .iter()
            .any(|w| w.window_id() == window)
    })
}

pub(crate) fn any_dialog_host(cx: &gpui::App) -> Option<Entity<DialogHost>> {
    let hosts = &cx.try_global::<DialogHosts>()?.0;
    hosts.values().find_map(WeakEntity::upgrade)
}

/// Whether any window has a modal dialog over it.
pub fn is_modal_dialog_open(cx: &gpui::App) -> bool {
    cx.try_global::<DialogHosts>().is_some_and(|hosts| {
        let mut open = hosts.0.values().filter_map(WeakEntity::upgrade);
        open.any(|host| host.read(cx).is_modal_open())
    })
}

/// Opens `view` as a dialog window over `window`, placed, framed and keyed as qt-final's
/// `DialogWindow`. `window` must render a [`DialogHost`], or be a dialog window of one; the host
/// measures the dialog before its window opens. `None` when there is no host.
pub fn open_dialog_window<V: DialogContent>(
    window: &mut Window,
    cx: &mut gpui::App,
    view: Entity<V>,
    spec: DialogWindowSpec,
) -> Option<DialogWindowHandle> {
    let host = dialog_host_of(window.window_handle().window_id(), cx)?;
    let parts = view.clone();
    let footer: FooterParts = Rc::new(move |window, cx| {
        parts.update(cx, |view, cx| {
            (view.leading_actions(window, cx), view.buttons(window, cx))
        })
    });
    let serial = host.update(cx, |host, cx| {
        host.push(
            DialogBody::View {
                view: view.into(),
                footer,
                spec,
            },
            cx,
        )
    });
    Some(DialogWindowHandle {
        host: host.downgrade(),
        serial,
    })
}

/// An open dialog from [`open_dialog_window`].
#[derive(Clone)]
pub struct DialogWindowHandle {
    host: WeakEntity<DialogHost>,
    serial: u64,
}

impl DialogWindowHandle {
    /// qt-final's `accept()`: `on_accept`, then the window closes.
    pub fn accept(&self, cx: &mut gpui::App) {
        self.finish(Outcome::Accept, cx);
    }

    /// qt-final's `reject()`: the window closes, then `on_reject`.
    pub fn reject(&self, cx: &mut gpui::App) {
        self.finish(Outcome::Reject, cx);
    }

    /// A second open while shown: bring the window back to the front and activate it.
    pub fn raise(&self, cx: &mut gpui::App) {
        if let Some(window) = self.window(cx) {
            window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        }
    }

    /// Renames the dialog and its window, as qt-final's titles follow a language switch.
    pub fn set_title(&self, title: impl Into<SharedString>, cx: &mut gpui::App) {
        let Some(host) = self.host.upgrade() else {
            return;
        };
        host.update(cx, |host, cx| {
            let Some(index) = host.position(self.serial) else {
                return;
            };
            if let DialogBody::View { spec, .. } = &mut host.stack[index].body {
                spec.title = title.into();
                spec.title_ftl = None;
                cx.notify();
            }
        });
    }

    pub fn is_open(&self, cx: &gpui::App) -> bool {
        self.host
            .upgrade()
            .is_some_and(|host| host.read(cx).position(self.serial).is_some())
    }

    pub fn window(&self, cx: &gpui::App) -> Option<AnyWindowHandle> {
        let host = self.host.upgrade()?;
        let host = host.read(cx);
        host.stack[host.position(self.serial)?].window
    }

    fn finish(&self, outcome: Outcome, cx: &mut gpui::App) {
        if let Some(host) = self.host.upgrade() {
            host.update(cx, |host, cx| host.finish(self.serial, outcome, cx));
        }
    }
}

/// Dialogs over one window, each in its own window as qt-final's `DialogWindow`: [`DialogSpec`]
/// dialogs and views from [`open_dialog_window`], with Escape dismissal and themed button rows.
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

    /// Whether a window- or application-modal dialog is up, which keeps menus shut behind it.
    pub fn is_modal_open(&self) -> bool {
        self.stack
            .iter()
            .any(|d| d.facts().modality != Modality::None)
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    pub fn top_id(&self) -> Option<&str> {
        self.stack.last().map(OpenDialog::id)
    }

    /// The dialog windows open over this host's window, oldest first.
    pub fn dialog_windows(&self) -> Vec<AnyWindowHandle> {
        self.stack.iter().filter_map(|d| d.window).collect()
    }

    /// Queues `spec`; its window opens over the opener once the opener has measured it.
    pub fn open(&mut self, spec: DialogSpec, cx: &mut Context<Self>) {
        let button_focus = spec
            .buttons
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        self.push(DialogBody::Spec { spec, button_focus }, cx);
    }

    fn push(&mut self, body: DialogBody, cx: &mut Context<Self>) -> u64 {
        self.next_serial += 1;
        let dialog = OpenDialog {
            body,
            serial: self.next_serial,
            window: None,
            opening: false,
            focus: cx.focus_handle(),
            focus_pending: true,
        };
        let id = dialog.id().to_owned();
        self.stack.push(dialog);
        cx.emit(DialogHostEvent::Opened(id));
        cx.notify();
        self.next_serial
    }

    fn position(&self, serial: u64) -> Option<usize> {
        self.stack.iter().position(|d| d.serial == serial)
    }

    fn is_top(&self, serial: u64) -> bool {
        self.stack.last().is_some_and(|d| d.serial == serial)
    }

    /// Closes the top dialog as if `button_id` was pressed; `None` dismisses it.
    pub fn choose(&mut self, button_id: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(top) = self.stack.last() else {
            return false;
        };
        let outcome = match (&top.body, button_id) {
            (DialogBody::Spec { .. }, button) => Outcome::Button(button.map(str::to_owned)),
            (DialogBody::View { .. }, None) => Outcome::Reject,
            (DialogBody::View { .. }, Some(_)) => Outcome::Accept,
        };
        self.finish(top.serial, outcome, cx)
    }

    fn finish(&mut self, serial: u64, outcome: Outcome, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.position(serial) else {
            return false;
        };
        if let (Outcome::Reject, DialogBody::View { spec, .. }) =
            (&outcome, &self.stack[index].body)
            && let Some(admit_close) = spec.admit_close.clone()
            && !admit_close(cx)
        {
            return false;
        }
        let dialog = self.stack.remove(index);
        let id = dialog.id().to_owned();
        if let Some(window) = dialog.window {
            let back = self.stack.last().and_then(|d| d.window).or(self.opener);
            close_dialog_window(window, back, &dialog.facts().dialog_id, cx);
        }
        let button = match (dialog.body, outcome) {
            (DialogBody::Spec { mut spec, .. }, Outcome::Button(button)) => {
                if let Some(cb) = spec.on_close.take() {
                    let button = button.clone();
                    cx.defer(move |cx| cb(button.as_deref(), cx));
                }
                button
            }
            (DialogBody::Spec { mut spec, .. }, Outcome::Accept | Outcome::Reject) => {
                if let Some(cb) = spec.on_close.take() {
                    cx.defer(move |cx| cb(None, cx));
                }
                None
            }
            (DialogBody::View { spec, .. }, outcome) => {
                let action = match outcome {
                    Outcome::Accept => spec.on_accept,
                    Outcome::Reject | Outcome::Button(None) => spec.on_reject,
                    Outcome::Button(Some(_)) => spec.on_accept,
                };
                if let (Some(action), Some(opener)) = (action, self.opener) {
                    cx.defer(move |cx| {
                        opener.update(cx, |_, window, cx| action(window, cx)).ok();
                    });
                }
                None
            }
        };
        cx.emit(DialogHostEvent::Closed { id, button });
        cx.notify();
        true
    }

    /// Enter on the top dialog: its default button, as qt-final's `DialogWindow.enter()`.
    pub fn press_enter(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(top) = self.stack.last() else {
            return false;
        };
        match &top.body {
            DialogBody::Spec { spec, .. } => {
                let Some(id) = spec
                    .default_index(cx)
                    .map(|index| spec.buttons[index].id.to_string())
                else {
                    return false;
                };
                self.choose(Some(&id), cx)
            }
            DialogBody::View { spec, .. } => {
                let (Some(action), Some(window)) = (spec.on_enter.clone(), top.window) else {
                    return false;
                };
                cx.defer(move |cx| {
                    window.update(cx, |_, window, cx| action(window, cx)).ok();
                });
                true
            }
        }
    }

    /// Presses the top dialog's default button, as Enter does; `false` when it is disabled.
    pub fn accept(&mut self, cx: &mut Context<Self>) -> bool {
        self.press_enter(cx)
    }

    pub fn dismiss_escape(&mut self, cx: &mut Context<Self>) -> bool {
        match self.stack.last() {
            Some(top) if top.facts().closable => {
                self.finish(top.serial, Outcome::Reject, cx);
                true
            }
            _ => false,
        }
    }

    fn title(&self, index: usize, cx: &gpui::App) -> SharedString {
        let title_ftl = match &self.stack[index].body {
            DialogBody::Spec { spec, .. } => spec.title_ftl.as_ref(),
            DialogBody::View { spec, .. } => match spec.title_ftl {
                Some(title_ftl) => title_ftl,
                None => return spec.title.clone(),
            },
        };
        SharedString::from(self.i18n.read(cx).get(title_ftl).into_owned())
    }

    fn card(
        &self,
        index: usize,
        frame: FrameMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dialog = &self.stack[index];
        let serial = dialog.serial;
        let facts = dialog.facts();
        let entity = cx.entity();
        let mut card = DialogCard::new(
            gpui::ElementId::from((
                gpui::ElementId::from("hikari-dialog"),
                dialog.id().to_owned(),
            )),
            self.title(index, cx),
        )
        .windowed(frame)
        .direction(self.i18n.read(cx).direction())
        .grows(facts.resizable && facts.smallest_height.is_none())
        .fits_screen(!facts.resizable)
        .flush(facts.flush)
        .footer_rule(facts.footer_rule)
        .footer_margin(facts.footer_margin);
        let word = |key: &str| SharedString::from(self.i18n.read(cx).get(key).into_owned());
        if has_guide_page(GuideSurface::Window, dialog.guide_id()) {
            let guide_id = dialog.guide_id().to_owned();
            card = card.title_button(
                "help",
                word("main-window-help-6d7d018d"),
                move |_, _, cx| {
                    open_guide(GuideSurface::Window, &guide_id, cx);
                },
            );
        }
        if facts.resizable {
            let maximized = window.is_maximized();
            let label = word(if maximized {
                "main-window-restore"
            } else {
                "main-window-maximise"
            });
            card = card.zoom_button(maximized, label);
        }
        if facts.closable {
            let closer = entity.clone();
            let close_label = word("main-window-close");
            card = card.on_close(close_label, move |_, _, cx| {
                closer.update(cx, |this, cx| {
                    this.finish(serial, Outcome::Reject, cx);
                });
            });
        }
        match &dialog.body {
            DialogBody::Spec { spec, button_focus } => {
                if let Some(msg) = &spec.message {
                    let dir = self.i18n.read(cx).direction();
                    card = card.body(message_body(
                        spec.severity,
                        msg.clone(),
                        spec.detail.clone(),
                        None,
                        dir,
                        window,
                        cx,
                    ));
                }
                if let Some(body) = &spec.body {
                    card = card.body(body.clone());
                }
                let buttons: Vec<(String, SharedString, DialogButtonRole, bool)> = spec
                    .buttons
                    .iter()
                    .map(|b| {
                        let look = spec.look(b, cx);
                        let enabled = look.as_ref().is_none_or(|l| l.enabled);
                        let label = look.and_then(|l| l.label).unwrap_or_else(|| {
                            SharedString::from(
                                self.i18n.read(cx).get(b.label_ftl.as_ref()).into_owned(),
                            )
                        });
                        (b.id.as_ref().to_owned(), label, b.role, enabled)
                    })
                    .collect();
                let roles: Vec<FooterRole> =
                    buttons.iter().map(|(_, _, r, _)| r.footer_role()).collect();
                for index in footer_order(&roles) {
                    let (btn_id, label, _, enabled) = buttons[index].clone();
                    let min_width = spec.button_min_widths.get(btn_id.as_str()).copied();
                    let chooser = entity.clone();
                    let mut button = Button::new(("hikari-dialog-btn", index), label)
                        .kind(spec.button_kind(index))
                        .disabled(!enabled)
                        .track_focus(&button_focus[index])
                        .on_click(move |_, _, cx| {
                            chooser.update(cx, |this, cx| {
                                this.finish(serial, Outcome::Button(Some(btn_id.clone())), cx);
                            });
                        });
                    if let Some(min_width) = min_width {
                        button = button.min_width(min_width);
                    }
                    card = card.button(button);
                }
            }
            DialogBody::View { view, footer, .. } => {
                let (leading, buttons) = footer(window, cx);
                card = card.body(view.clone());
                for element in leading {
                    card = card.leading(element);
                }
                for element in buttons {
                    card = card.button(element);
                }
            }
        }
        card.into_any_element()
    }

    fn render_dialog(
        &mut self,
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, bool, AnyElement)> {
        let index = self.position(serial)?;
        let dialog = &mut self.stack[index];
        let focus = dialog.focus.clone();
        if std::mem::take(&mut dialog.focus_pending) {
            let (first, plain) = match &dialog.body {
                DialogBody::Spec { spec, button_focus } => (
                    spec.initial_focus.clone().or_else(|| {
                        spec.default_index(cx)
                            .map(|index| button_focus[index].clone())
                    }),
                    false,
                ),
                DialogBody::View { spec, .. } => (
                    spec.initial_focus
                        .clone()
                        .or_else(|| spec.default_button.clone()),
                    spec.plain_initial_focus && spec.initial_focus.is_some(),
                ),
            };
            match first {
                Some(first) if plain => {
                    window.defer(cx, move |window, cx| window.focus(&first, cx))
                }
                Some(first) => window.defer(cx, move |window, cx| focus_as_tab(&first, window, cx)),
                None => window.focus(&focus, cx),
            }
        }
        let message = match &dialog.body {
            DialogBody::Spec { spec, .. } => spec
                .message
                .as_ref()
                .map(|message| spoken_message(message, spec.detail.as_ref())),
            DialogBody::View { spec, .. } => spec.spoken_message.clone(),
        };
        let is_alert = match &dialog.body {
            DialogBody::Spec { spec, .. } => spec
                .buttons
                .iter()
                .any(|b| b.role == DialogButtonRole::Danger),
            DialogBody::View { .. } => false,
        };
        let facts = dialog.facts();
        let id = dialog.id().to_owned();
        let guide_id = dialog.guide_id().to_owned();
        let title = self.title(index, cx);
        let card = self.card(index, granted_frame(window, cx), window, cx);
        let keys = cx.entity();
        let root = control_scope(
            div()
                .id(SharedString::from(format!("hikari-dialog-frame-{id}")))
                .track_focus(&focus)
                .w_full()
                .when(facts.resizable, |root| root.h_full())
                .a11y_dialog(title.clone(), facts.modality != Modality::None, is_alert)
                .when_some(message, |root, message| root.aria_description(message))
                .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                    if is_user_guide_key(&event.keystroke, window, cx) {
                        open_guide(GuideSurface::Window, &guide_id, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let key = event.keystroke.key.as_str();
                    if key == "enter" && push_button_focused(window, cx) {
                        return;
                    }
                    let handled = keys.update(cx, |this, cx| {
                        if !this.is_top(serial) {
                            return false;
                        }
                        match key {
                            "escape" => this.dismiss_escape(cx),
                            "enter" => this.press_enter(cx),
                            _ => false,
                        }
                    });
                    if handled {
                        cx.stop_propagation();
                    }
                })
                .child(card),
        );
        Some((title, !facts.resizable, root.into_any_element()))
    }

    fn measure_and_open(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let dialog = &mut self.stack[index];
        dialog.opening = true;
        let serial = dialog.serial;
        let facts = dialog.facts();
        let frame = frame_mode(cx);
        let title = self.title(index, cx);
        let drawn = granted_frame(window, cx);
        let cards = [
            self.card(index, drawn, window, cx),
            self.card(index, drawn, window, cx),
        ];
        let natural_cell = Rc::clone(&self.last_card_bounds);
        let host = cx.entity();
        measure_then_open(cards, move |measured, cx| {
            natural_cell.set(Some(Bounds::new(Point::default(), measured.natural)));
            let placed = place_dialog(&facts, &measured, cx);
            let options = dialog_window_options(&placed, &facts, frame, title.clone());
            open_dialog_window_for(host, serial, options, title, cx);
        })
    }
}

/// Lays a card out in the opener as its own window will. As qt-final's `DialogWindow`, it takes
/// the card's natural width up to the room on screen and its height at that width. `cards` are
/// two copies of the card, one per layout pass.
pub(crate) fn measure_then_open(
    cards: [AnyElement; 2],
    open: impl FnOnce(Measured, &mut gpui::App) + 'static,
) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            let opener = window.bounds();
            let area = window
                .display(cx)
                .map_or(opener, |display| display.visible_bounds());
            let room = area.size.width - px(2.0 * DIALOG_MARGIN_PX as f32);
            let [wide, fitted] = cards;
            let mut wide = div().ui_font(cx).child(wide).into_any_element();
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
            let mut fitted = div().w(width).ui_font(cx).child(fitted).into_any_element();
            let natural = fitted.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let measured = Measured {
                natural,
                opener,
                area,
            };
            cx.defer(move |cx| open(measured, cx));
        },
        |_, _, _, _| {},
    )
    .size_0()
}

/// What the opener measured for a dialog about to open.
pub(crate) struct Measured {
    pub natural: Size<Pixels>,
    pub opener: Bounds<Pixels>,
    pub area: Bounds<Pixels>,
}

struct Placed {
    bounds: Bounds<Pixels>,
    minimum: Size<Pixels>,
}

fn int_size(size: Size<Pixels>) -> IntSize {
    IntSize::new(
        f32::from(size.width).ceil() as i32,
        f32::from(size.height).ceil() as i32,
    )
}

fn pixel_rect(rect: IntRect) -> Bounds<Pixels> {
    Bounds::new(
        point(px(rect.x as f32), px(rect.y as f32)),
        size(px(rect.width as f32), px(rect.height as f32)),
    )
}

fn saved_dialog_rows(cx: &gpui::App) -> Option<(Entity<SettingsEntity>, Vec<String>)> {
    let settings = cx.try_global::<SettingsHandle>()?.0.clone();
    let rows = settings
        .read(cx)
        .list(ids::WORKSPACE_DIALOG_GEOMETRY, SettingsWindowId(0));
    Some((settings, rows))
}

/// qt-final's `DialogPlacement::place`: a remembered rect still on a screen, else centred 20 px
/// below the opener's centre; on Wayland the compositor places it and only the size is ours.
fn place_dialog(facts: &DialogFacts, measured: &Measured, cx: &gpui::App) -> Placed {
    let natural = int_size(measured.natural);
    let below = |natural: i32, shrink: Pixels| (natural - f32::from(shrink).floor() as i32).max(0);
    let smallest = IntSize::new(
        facts.smallest_width.map_or_else(
            || below(natural.width, facts.shrink.width),
            |w| f32::from(w).ceil() as i32,
        ),
        facts.smallest_height.map_or_else(
            || below(natural.height, facts.shrink.height),
            |h| f32::from(h).ceil() as i32,
        ),
    );
    let area = int_rect(measured.area);
    let room = area
        .size()
        .shrunk_by(IntMargins::uniform(if facts.resizable {
            0
        } else {
            DIALOG_MARGIN_PX
        }));
    let minimum = smallest.bounded_to(room);
    let saved = (!facts.dialog_id.is_empty())
        .then(|| saved_dialog_rows(cx))
        .flatten()
        .and_then(|(_, rows)| find_dialog_geometry(&rows, &facts.dialog_id));
    let centred = centred_dialog_rect(
        int_rect(measured.opener),
        natural.expanded_to(minimum),
        area,
        IntMargins::default(),
    );
    let rect = if is_wayland() {
        let size = match saved {
            Some(saved) if facts.resizable => {
                saved.size().expanded_to(minimum).bounded_to(area.size())
            }
            _ => centred.size(),
        };
        IntRect::from_point_size(centred.origin(), size)
    } else {
        let screens: Vec<IntRect> = cx
            .displays()
            .iter()
            .map(|display| int_rect(display.visible_bounds()))
            .collect();
        saved
            .and_then(|saved| {
                restored_dialog_rect(
                    saved,
                    natural,
                    minimum,
                    facts.resizable,
                    &screens,
                    IntMargins::default(),
                )
            })
            .unwrap_or(centred)
    };
    Placed {
        bounds: pixel_rect(rect),
        minimum: size(px(minimum.width as f32), px(minimum.height as f32)),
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

/// Remembers `dialog`'s rect under `dialog_id` as qt-final's `DialogPlacement::remember`, closes
/// it after the current update, and activates the window under it.
pub(crate) fn close_dialog_window(
    dialog: AnyWindowHandle,
    back: Option<AnyWindowHandle>,
    dialog_id: &str,
    cx: &mut gpui::App,
) {
    let dialog_id = dialog_id.to_owned();
    cx.defer(move |cx| {
        let shown = dialog
            .update(cx, |_, window, _| {
                (!window.is_maximized() && !window.is_fullscreen()).then(|| window.bounds())
            })
            .ok()
            .flatten();
        if let (Some(bounds), false) = (shown, dialog_id.is_empty())
            && let Some((settings, rows)) = saved_dialog_rows(cx)
        {
            let next = replace_dialog_geometry(rows.clone(), &dialog_id, int_rect(bounds));
            if next != rows {
                settings.update(cx, |store, cx| {
                    let _ = store.set(ids::WORKSPACE_DIALOG_GEOMETRY, SettingValue::List(next), cx);
                });
            }
        }
        dialog
            .update(cx, |_, window, _| window.remove_window())
            .ok();
        if let Some(back) = back {
            back.update(cx, |_, window, _| window.activate_window())
                .ok();
        }
    });
}

/// A dialog window's root: `content` at the window's width and its own height. A fixed-size
/// window follows that height as qt-final's `DialogWindow` follows its content.
pub(crate) fn dialog_window_root(
    content: Option<AnyElement>,
    follow_height: bool,
    cx: &gpui::App,
) -> gpui::Div {
    let c = ControlColours::active(cx);
    let fit = canvas(
        move |bounds, window, cx| {
            let viewport = window.viewport_size();
            if follow_height && (bounds.size.height - viewport.height).abs() >= px(1.0) {
                let wanted = size(viewport.width, bounds.size.height);
                hikari_dock::resize_on_screen(window, wanted, cx);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    div()
        .size_full()
        .bg(rgba(c.panel))
        .ui_font(cx)
        .text_color(rgba(c.text))
        .children(content.map(|content| {
            div()
                .relative()
                .w_full()
                .when(!follow_height, |root| root.h_full())
                .flex_none()
                .child(content)
                .child(fit)
        }))
}

fn dialog_window_options(
    placed: &Placed,
    facts: &DialogFacts,
    frame: FrameMode,
    title: SharedString,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(placed.bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            appears_transparent: frame == FrameMode::Custom,
            ..Default::default()
        }),
        kind: match facts.modality {
            Modality::None => WindowKind::Floating,
            Modality::Window | Modality::Application => WindowKind::Dialog,
        },
        is_resizable: facts.resizable,
        is_minimizable: false,
        window_min_size: facts.resizable.then_some(placed.minimum),
        window_decorations: Some(frame.decorations()),
        application_modal: facts.modality == Modality::Application,
        ..Default::default()
    }
}

/// The options [`MessageBoxView`](crate::MessageBoxView) opens its window with.
pub(crate) fn message_window_options(
    measured: &Measured,
    frame: FrameMode,
    title: SharedString,
    cx: &gpui::App,
) -> WindowOptions {
    let facts = DialogFacts {
        dialog_id: String::new(),
        modality: Modality::Window,
        resizable: false,
        closable: true,
        flush: false,
        footer_rule: false,
        footer_margin: None,
        smallest_width: None,
        smallest_height: None,
        shrink: Size::default(),
    };
    dialog_window_options(&place_dialog(&facts, measured, cx), &facts, frame, title)
}

fn open_dialog_window_for(
    host: Entity<DialogHost>,
    serial: u64,
    options: WindowOptions,
    title: SharedString,
    cx: &mut gpui::App,
) {
    if host.read(cx).position(serial).is_none() {
        return;
    }
    let view_host = host.clone();
    let owner = host.read(cx).window_id;
    let opened = cx.open_window(options, move |window, cx| {
        crate::shell_windows::adopt_window(window, owner, cx);
        let closer = view_host.clone();
        window.on_window_should_close(cx, move |_, cx| {
            closer.update(cx, |host, cx| {
                let closable = host
                    .position(serial)
                    .is_some_and(|index| host.stack[index].facts().closable);
                if closable {
                    host.finish(serial, Outcome::Reject, cx);
                }
            });
            false
        });
        let i18n = view_host.read(cx).i18n.clone();
        let keymap = cx
            .try_global::<KeymapHandle>()
            .map_or_else(Keymap::with_defaults, |k| k.0.read(cx).keymap().clone());
        let context_menu = cx.new(|_| ContextMenuHost::new(i18n, keymap));
        cx.new(|cx| DialogWindow {
            host: view_host,
            serial,
            title,
            context_menu,
            _focus_lost: cx.on_focus_lost(window, |_, window, cx| {
                if let Some(nearest) = window.focus_lost_restore_target(cx) {
                    window.focus(&nearest, cx);
                }
            }),
        })
    });
    when_open(opened, cx, move |opened, cx| match opened {
        Some(handle) => {
            let kept = host.update(cx, |host, _| {
                let dialog = host.stack.iter_mut().find(|d| d.serial == serial);
                dialog.map(|dialog| dialog.window.replace(handle)).is_some()
            });
            if !kept {
                close_dialog_window(handle, None, "", cx);
            }
        }
        None => host.update(cx, |host, cx| {
            host.finish(serial, Outcome::Reject, cx);
        }),
    });
}

struct DialogWindow {
    host: Entity<DialogHost>,
    serial: u64,
    title: SharedString,
    context_menu: Entity<ContextMenuHost>,
    _focus_lost: Subscription,
}

impl Render for DialogWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let serial = self.serial;
        let content = self
            .host
            .update(cx, |host, cx| host.render_dialog(serial, window, cx));
        let mut follow_height = true;
        let content = content.map(|(title, fixed, content)| {
            if title != self.title {
                window.set_window_title(&title);
                self.title = title;
            }
            follow_height = fixed;
            content
        });
        dialog_window_root(content, follow_height, cx)
            .when(!follow_height, |root| {
                root.relative().children(resize_edges(window, cx))
            })
            .child(self.context_menu.clone())
    }
}

impl Render for DialogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        self.opener = Some(window.window_handle());
        let host = cx.entity().downgrade();
        let hosts = &mut cx.default_global::<DialogHosts>().0;
        hosts.retain(|_, host| host.upgrade().is_some());
        hosts.insert(win_id, host);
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
            Some(index) if !self.stack[index].opening => {
                layer.child(self.measure_and_open(index, window, cx))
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
        let close_label =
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

/// One flat button of a notice, as an entry of qt-final's toast `actions`. Pressing it runs
/// `action` and dismisses the notice.
#[derive(Clone)]
pub struct ToastButton {
    pub label_ftl: Cow<'static, str>,
    pub action: Option<ToastAction>,
}

impl ToastButton {
    pub fn new(label_ftl: impl Into<Cow<'static, str>>, action: Option<ToastAction>) -> Self {
        Self {
            label_ftl: label_ftl.into(),
            action,
        }
    }
}

fn single_button(
    label_ftl: Option<Cow<'static, str>>,
    action: Option<ToastAction>,
) -> Vec<ToastButton> {
    label_ftl
        .map(|label_ftl| ToastButton { label_ftl, action })
        .into_iter()
        .collect()
}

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
    logged: Logged,
    actions: Vec<ToastButton>,
    window: Option<SettingsWindowId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Logged {
    No,
    Yes { details: Option<i32> },
}

pub struct ToastItem {
    pub id: u64,
    pub level: ToastLevel,
    pub message: SharedString,
    pub text: SharedString,
    pub progress: Option<f32>,
    /// A progress toast stays until it is dismissed, even while it has no bar.
    pub persistent: bool,
    /// The Log entry its Details button opens.
    pub details: Option<i32>,
    pub actions: Vec<ToastButton>,
    pub expires_at: Option<Instant>,
    /// The shell window that shows it.
    pub window: SettingsWindowId,
    focus: FocusHandle,
}

impl ToastItem {
    fn fades(&self) -> bool {
        matches!(self.level, ToastLevel::Info | ToastLevel::Success) && !self.persistent
    }

    fn spoken(&self) -> SharedString {
        if self.text.is_empty() {
            self.message.clone()
        } else {
            format!("{}: {}", self.message, self.text).into()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastHostEvent {
    Shown(u64),
    Dismissed(u64),
    /// The Log should open, at `entry` when a notice's details are wanted.
    OpenLogRequested {
        entry: Option<i32>,
    },
}

#[derive(Default)]
struct WindowNotices {
    folded: usize,
    drawn: bool,
    closed: Vec<FocusHandle>,
    focus_outside: Option<WeakFocusHandle>,
}

/// The notices of every shell window. Each window shows its own, at most [`MAX_TOASTS`].
pub struct ToastHost {
    i18n: Entity<I18nEntity>,
    toasts: VecDeque<ToastItem>,
    next_id: u64,
    enabled: bool,
    windows: BTreeMap<SettingsWindowId, WindowNotices>,
    hovered: Option<u64>,
    fade: Option<Task<()>>,
    pinned: Vec<PinnedCard>,
    _i18n_sub: Option<Subscription>,
}

struct PinnedCard {
    order: u32,
    view: AnyView,
    is_shown: Box<dyn Fn(&gpui::App) -> bool>,
    _changes: Subscription,
}

impl EventEmitter<ToastHostEvent> for ToastHost {}

impl ToastHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            toasts: VecDeque::new(),
            next_id: 1,
            enabled: true,
            windows: BTreeMap::new(),
            hovered: None,
            fade: None,
            pinned: Vec::new(),
            _i18n_sub: None,
        }
    }

    /// Keeps `view` below the notices while `is_shown`, as the cards in qt-final's `ToastStack`;
    /// the lowest `order` is on top. Turning notices off doesn't hide it.
    pub fn pin<V: Render>(
        &mut self,
        order: u32,
        view: Entity<V>,
        is_shown: impl Fn(&V) -> bool + 'static,
        cx: &mut Context<Self>,
    ) {
        let watched = view.downgrade();
        self.pinned.push(PinnedCard {
            order,
            _changes: cx.observe(&view, |_, _, cx| cx.notify()),
            view: view.into(),
            is_shown: Box::new(move |cx| {
                watched
                    .upgrade()
                    .is_some_and(|view| is_shown(view.read(cx)))
            }),
        });
        self.pinned.sort_by_key(|card| card.order);
        cx.notify();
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
            for window in self.windows.values_mut() {
                window.folded = 0;
            }
            while !self.toasts.is_empty() {
                self.close_at(0, cx);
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
                logged: Logged::No,
                actions: single_button(action_label_ftl, action),
                window: None,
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
        self.push_notice_with_actions(level, title, text, Vec::new(), cx)
    }

    /// [`push_notice`](Self::push_notice) with a row of flat `actions` in the given order, as
    /// qt-final's `notices.show(…, actions)`.
    pub fn push_notice_with_actions(
        &mut self,
        level: ToastLevel,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        actions: Vec<ToastButton>,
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
                logged: Logged::No,
                actions,
                window: None,
            },
            cx,
        )
    }

    /// A notice the Log already holds, to be shown as a toast.
pub struct LoggedToast {
    pub level: ToastLevel,
    pub title: SharedString,
    pub text: SharedString,
    pub details: Option<i32>,
    pub window: Option<SettingsWindowId>,
    pub actions: Vec<ToastButton>,
}

/// Pushes a notice the Log holds already. `details` is its entry when it has more to say.
    /// Without an open `window` the active one shows it.
    pub fn push_logged(&mut self, toast: LoggedToast, cx: &mut Context<Self>) -> u64 {
        self.push_item(
            NewToast {
                level: toast.level,
                message: toast.title,
                text: toast.text,
                progress: None,
                persistent: false,
                ttl: None,
                logged: Logged::Yes {
                    details: toast.details,
                },
                actions: toast.actions,
                window: toast.window,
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
                logged: Logged::No,
                actions: single_button(action_label_ftl, action),
                window: None,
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
        let details = match toast.logged {
            Logged::Yes { details } => details,
            Logged::No => {
                if !toast.persistent {
                    log_toast(&toast, cx);
                }
                None
            }
        };
        if !self.enabled
            || cx
                .try_global::<ShellPreferences>()
                .is_some_and(|prefs| !prefs.toasts_enabled)
        {
            return 0;
        }
        let id = self.next_id;
        self.next_id += 1;
        let window = toast
            .window
            .filter(|window| is_shell_window_open(*window, cx))
            .unwrap_or_else(|| active_shell_window(cx));
        self.make_room(window, cx);
        let fades = matches!(toast.level, ToastLevel::Info | ToastLevel::Success)
            && !toast.persistent
            && toast.ttl.is_none();
        let ttl = toast.ttl.or(fades.then_some(TOAST_FADE_AFTER));
        let expires_at = ttl.map(|d| Instant::now() + d);
        self.toasts.push_back(ToastItem {
            id,
            level: toast.level,
            message: toast.message,
            text: toast.text,
            progress: toast.progress,
            persistent: toast.persistent,
            details,
            actions: toast.actions,
            expires_at,
            window,
            focus: cx.focus_handle(),
        });
        self.schedule_prune(cx);
        cx.emit(ToastHostEvent::Shown(id));
        cx.notify();
        id
    }

    fn make_room(&mut self, window: SettingsWindowId, cx: &mut Context<Self>) {
        while self.toasts_in(window).count() >= MAX_TOASTS {
            let in_window = |toast: &ToastItem| toast.window == window;
            let oldest_fading = self.toasts.iter().position(|t| in_window(t) && t.fades());
            if oldest_fading.is_none() {
                self.windows.entry(window).or_default().folded += 1;
            }
            let Some(index) = oldest_fading.or_else(|| self.toasts.iter().position(in_window))
            else {
                return;
            };
            self.close_at(index, cx);
        }
    }

    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(pos) = self.toasts.iter().position(|t| t.id == id) else {
            return false;
        };
        self.close_at(pos, cx);
        true
    }

    fn close_at(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(toast) = self.toasts.remove(index) {
            self.windows
                .entry(toast.window)
                .or_default()
                .closed
                .push(toast.focus);
            cx.emit(ToastHostEvent::Dismissed(toast.id));
            cx.notify();
        }
    }

    /// Closes what the window `closed` showed; a running task's progress moves to `heir`.
    fn forget_window(
        &mut self,
        closed: SettingsWindowId,
        heir: SettingsWindowId,
        cx: &mut Context<Self>,
    ) {
        for toast in self.toasts.iter_mut().filter(|t| t.window == closed) {
            if toast.persistent {
                toast.window = heir;
            }
        }
        while let Some(index) = self.toasts.iter().position(|t| t.window == closed) {
            self.close_at(index, cx);
        }
        self.windows.remove(&closed);
        cx.notify();
    }

    fn give_focus_back(
        &mut self,
        shown_in: SettingsWindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let holds_focus = |notice: &FocusHandle| notice.contains_focused(window, cx);
        let is_in_a_notice = self
            .toasts_in(shown_in)
            .any(|toast| holds_focus(&toast.focus));
        let notices = self.windows.entry(shown_in).or_default();
        if notices.closed.drain(..).any(|notice| holds_focus(&notice)) {
            let outside = notices.focus_outside.as_ref().and_then(|f| f.upgrade());
            if let Some(outside) = outside.filter(|outside| outside.is_rendered(window)) {
                window.focus(&outside, cx);
            }
        } else if !is_in_a_notice {
            notices.focus_outside = window.focused(cx).map(|focus| focus.downgrade());
        }
    }

    fn is_fade_held(&self, toast: &ToastItem, cx: &App) -> bool {
        let is_drawn = self.windows.get(&toast.window).is_some_and(|w| w.drawn);
        !is_drawn || is_modal_dialog_open(cx)
    }

    fn restart_fades(&mut self, window: SettingsWindowId, now: Instant, cx: &mut Context<Self>) {
        for toast in self.toasts.iter_mut().filter(|t| t.window == window) {
            if let Some(expires_at) = &mut toast.expires_at {
                *expires_at = now + TOAST_FADE_AFTER;
            }
        }
        self.schedule_prune(cx);
    }

    fn schedule_prune(&mut self, cx: &mut Context<Self>) {
        let next = self
            .toasts
            .iter()
            .filter(|toast| self.hovered != Some(toast.id))
            .filter_map(|toast| {
                let left = toast.expires_at?.saturating_duration_since(Instant::now());
                Some(if self.is_fade_held(toast, cx) {
                    left.min(HELD_FADE_CHECK)
                } else {
                    left
                })
            })
            .min();
        self.fade = next.map(|after| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |host, cx| host.prune_expired(Instant::now(), cx));
            })
        });
    }

    /// What `window` shows, the oldest first.
    pub fn toasts_in(
        &self,
        window: SettingsWindowId,
    ) -> impl DoubleEndedIterator<Item = &ToastItem> {
        self.toasts.iter().filter(move |t| t.window == window)
    }

    /// How many notices `window` closed unread to make room.
    pub fn folded_in(&self, window: SettingsWindowId) -> usize {
        self.windows.get(&window).map_or(0, |w| w.folded)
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
        }
        self.hovered = id;
        self.schedule_prune(cx);
        cx.notify();
    }

    fn open_log_from_more(&mut self, window: SettingsWindowId, cx: &mut Context<Self>) {
        self.windows.entry(window).or_default().folded = 0;
        cx.emit(ToastHostEvent::OpenLogRequested { entry: None });
        cx.notify();
    }

    pub fn open_details(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(entry) = self.toast(id).and_then(|toast| toast.details) {
            cx.emit(ToastHostEvent::OpenLogRequested { entry: Some(entry) });
        }
    }

    /// Closes the notices whose time is over. Before the first draw and under a modal dialog
    /// nobody can read them, so their time starts again.
    pub fn prune_expired(&mut self, now: Instant, cx: &mut Context<Self>) -> usize {
        let held: Vec<bool> = self
            .toasts
            .iter()
            .map(|toast| self.is_fade_held(toast, cx))
            .collect();
        for (toast, _) in self.toasts.iter_mut().zip(held).filter(|(_, held)| *held) {
            if let Some(expires_at) = &mut toast.expires_at {
                *expires_at = now + TOAST_FADE_AFTER;
            }
        }
        let mut removed = 0;
        let mut idx = 0;
        while idx < self.toasts.len() {
            if self.hovered != Some(self.toasts[idx].id)
                && self.toasts[idx].expires_at.is_some_and(|exp| now >= exp)
            {
                self.close_at(idx, cx);
                removed += 1;
            } else {
                idx += 1;
            }
        }
        self.schedule_prune(cx);
        removed
    }

    pub fn trigger_action(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        self.trigger(id, 0, cx)
    }

    /// Presses the notice's `index`th action: dismisses the notice, then runs the action, which may post notices itself.
    pub fn trigger(&mut self, id: u64, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(pos) = self.toasts.iter().position(|t| t.id == id) else {
            return false;
        };
        let action = self.toasts[pos]
            .actions
            .get(index)
            .and_then(|button| button.action.clone());
        self.close_at(pos, cx);
        if let Some(action) = action {
            cx.defer(move |cx| action(cx));
        }
        true
    }
}

pub(crate) fn forget_notices(closed: SettingsWindowId, cx: &mut App) {
    let heir = next_shell_window(closed, cx);
    if heir != closed
        && let Some(notices) = cx.try_global::<ToastHandle>().map(|h| h.0.clone())
    {
        notices.update(cx, |host, cx| host.forget_window(closed, heir, cx));
    }
}

fn log_toast(toast: &NewToast, cx: &mut App) {
    let severity = match toast.level {
        ToastLevel::Info | ToastLevel::Success => LogSeverity::Info,
        ToastLevel::Warning => LogSeverity::Warning,
        ToastLevel::Error => LogSeverity::Error,
    };
    let (title, text) = if toast.text.is_empty() {
        ("", &*toast.message)
    } else {
        (&*toast.message, &*toast.text)
    };
    log_line(cx, severity, title, text);
}

impl Render for ToastHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let shown_in = shell_window_of(window.window_handle().window_id(), cx)
            .unwrap_or_else(|| active_shell_window(cx));
        let notices = self.windows.entry(shown_in).or_default();
        if !std::mem::replace(&mut notices.drawn, true) {
            self.restart_fades(shown_in, Instant::now(), cx);
        }
        self.give_focus_back(shown_in, window, cx);
        let folded = self.folded_in(shown_in);
        let dir = self.i18n.read(cx).direction();
        let latest_polite = self
            .toasts_in(shown_in)
            .rev()
            .find(|t| matches!(t.level, ToastLevel::Info | ToastLevel::Success))
            .map(ToastItem::spoken)
            .unwrap_or_default();
        let latest_assertive = self
            .toasts_in(shown_in)
            .rev()
            .find(|t| matches!(t.level, ToastLevel::Warning | ToastLevel::Error))
            .map(ToastItem::spoken)
            .unwrap_or_default();
        let pinned: Vec<AnyView> = self
            .pinned
            .iter()
            .filter(|card| (card.is_shown)(cx))
            .map(|card| card.view.clone())
            .collect();
        if self.toasts_in(shown_in).next().is_none() && folded == 0 && pinned.is_empty() {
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
                crate::status_bar::status_bar_height(cx) + ThemeMetrics::SPACING[2]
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
        let details_label: SharedString =
            SharedString::from(self.i18n.read(cx).get("main-window-details").into_owned());
        let entity = cx.entity();

        for toast in self.toasts_in(shown_in).rev() {
            let id = toast.id;
            let (icon_role, ink) = match toast.level {
                ToastLevel::Info | ToastLevel::Success => ("notice-info", colours.text),
                ToastLevel::Warning => ("notice-warning", colours.warning),
                ToastLevel::Error => ("notice-error", colours.danger),
            };
            let action_labels: Vec<SharedString> = toast
                .actions
                .iter()
                .map(|b| {
                    SharedString::from(self.i18n.read(cx).get(b.label_ftl.as_ref()).into_owned())
                })
                .collect();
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
                        .text_align_by(&toast.message)
                        .child(toast.message.clone()),
                );
            if !toast.text.is_empty() {
                content = content.child(
                    div()
                        .text_align_by(&toast.text)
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
            if toast.details.is_some() || !action_labels.is_empty() {
                let details = toast.details.map(|_| {
                    let opener = entity.clone();
                    Button::new(("hikari-toast-details", id as usize), details_label.clone())
                        .flat()
                        .icon("log")
                        .min_width(0.0)
                        .on_click(move |_, _, cx| {
                            opener.update(cx, |this, cx| this.open_details(id, cx));
                        })
                });
                let row = action_labels.into_iter().enumerate().map(|(index, label)| {
                    let actor = entity.clone();
                    Button::new(
                        SharedString::from(format!("hikari-toast-action-{id}-{index}")),
                        label,
                    )
                    .flat()
                    .min_width(0.0)
                    .elide()
                    .on_click(move |_, _, cx| {
                        actor.update(cx, |this, cx| {
                            this.trigger(id, index, cx);
                        });
                    })
                });
                content = content.child(
                    div()
                        .mt(px(4.0))
                        .ml(px(-6.0))
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .children(details)
                        .children(row),
                );
            }
            let mut icon_slot = div().mt(px(1.0)).flex_shrink_0();
            if let Some(icon) = toast_icon(icon_role, ink, window, cx) {
                icon_slot = icon_slot.child(icon);
            }
            let dismisser = entity.clone();
            let card = toast_surface(&colours)
                .id(("hikari-toast", id as usize))
                .occlude()
                .child(crate::cuts_into_web_views())
                .track_focus(&toast.focus)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .role(card_role)
                .aria_label(toast.spoken())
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
        if folded > 0 {
            let more = {
                let mut args = hikari_i18n::FluentArgs::new();
                args.set("count", folded);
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
                    .occlude()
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
                    .child(crate::cuts_into_web_views())
                    .child(div().flex_1().text_color(rgba(colours.muted)).child(more))
                    .child(
                        Button::new("hikari-toast-more-log", open_log)
                            .flat()
                            .icon("log")
                            .min_width(0.0)
                            .on_click(move |_, _, cx| {
                                opener.update(cx, |this, cx| this.open_log_from_more(shown_in, cx));
                            }),
                    ),
            );
        }

        stack.children(pinned)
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
    pub anchor: MenuAnchor,
    pub items: Vec<MenuItem>,
    pub first_row_highlighted: bool,
    pub on_activate: Option<ContextMenuHandler>,
}

impl std::fmt::Debug for ContextMenuSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenuSpec")
            .field("anchor", &self.anchor)
            .field("items", &self.items)
            .field("on_activate", &self.on_activate.is_some())
            .finish()
    }
}

impl ContextMenuSpec {
    pub fn new(anchor: Point<Pixels>, items: Vec<MenuItem>) -> Self {
        Self {
            anchor: MenuAnchor::Point(anchor),
            items,
            first_row_highlighted: false,
            on_activate: None,
        }
    }

    pub fn below(mut self, bounds: Bounds<Pixels>) -> Self {
        self.anchor = MenuAnchor::Below(bounds);
        self
    }

    /// Opens upwards from its bottom-left corner at the anchor point given to [`Self::new`].
    pub fn upwards(mut self, max_width: Pixels, max_rows: usize) -> Self {
        if let MenuAnchor::Point(at) = self.anchor {
            self.anchor = MenuAnchor::Above {
                at,
                max_width,
                max_rows,
            };
        }
        self
    }

    pub fn highlight_first_row(mut self) -> Self {
        self.first_row_highlighted = true;
        self
    }

    pub fn below_right(mut self, bounds: Bounds<Pixels>) -> Self {
        self.anchor = MenuAnchor::BelowRight(bounds);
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

    /// Whether the open menu hangs below the button at `trigger`.
    pub fn is_open_below(&self, trigger: Bounds<Pixels>) -> bool {
        let below = [MenuAnchor::Below(trigger), MenuAnchor::BelowRight(trigger)];
        self.active
            .as_ref()
            .is_some_and(|menu| below.contains(&menu.anchor))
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

    /// Replaces the open menu's rows and keeps it open; `false` when no menu is open.
    pub fn set_items(&mut self, items: Vec<MenuItem>, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        active.items = items;
        self.nav.retain_valid(&active.items, cx);
        cx.notify();
        true
    }

    pub fn open(&mut self, spec: ContextMenuSpec, cx: &mut Context<Self>) {
        let width = px(220.0);
        let height = px(spec.items.len().max(1) as f32 * MENU_ROW_HEIGHT + 4.0);
        let approx = Bounds {
            origin: match spec.anchor {
                MenuAnchor::Point(at) => at,
                MenuAnchor::Below(bounds) => bounds.bottom_left(),
                MenuAnchor::BelowRight(bounds) => bounds.bottom_right() - point(width, px(0.0)),
                MenuAnchor::Above { at, .. } => at - point(px(0.0), height),
            },
            size: Size { width, height },
        };
        self.nav = MenuNav::opened();
        if spec.first_row_highlighted {
            self.nav.highlight_first(&spec.items, cx);
        }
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
            clear_menu_help(cx);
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
                self.activate_item(item, Modifiers::default(), window, cx);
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
            MenuKeyOutcome::Activate(item) => {
                self.activate_item(item, Modifiers::default(), window, cx)
            }
            MenuKeyOutcome::Dismiss => {
                self.close(cx);
            }
            MenuKeyOutcome::Unhandled => return false,
            MenuKeyOutcome::Handled
            | MenuKeyOutcome::PastFirstRow
            | MenuKeyOutcome::NextMenu
            | MenuKeyOutcome::PreviousMenu => cx.notify(),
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
            let _ = open_shortcut_gesture(&command_id, window, cx);
            return;
        }
        self.trigger(command_id, JsonValue::Null, window, cx);
    }

    fn activate_item(
        &mut self,
        item: MenuItem,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command_id) = command_id_of(&item).map(str::to_owned) else {
            return;
        };
        match row_action(&item, modifiers, cx) {
            RowAction::Capture if !command_id.is_empty() => {
                self.close(cx);
                capture_shortcut(&item, modifiers, window, cx);
            }
            RowAction::Run { keep_open: true } => {
                self.run(command_id, literal_args(&item), false, window, cx);
                if let Some(active) = self.active.as_mut() {
                    flip_toggle(&mut active.items, &item);
                }
                cx.notify();
            }
            _ => self.trigger(command_id, literal_args(&item), window, cx),
        }
    }

    fn trigger(
        &mut self,
        command_id: String,
        args: JsonValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(command_id, args, true, window, cx);
    }

    fn run(
        &mut self,
        command_id: String,
        args: JsonValue,
        close: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handler = self.active.as_ref().and_then(|s| s.on_activate.clone());
        if close {
            self.close(cx);
        }
        cx.emit(ContextMenuEvent::CommandTriggered(command_id.clone()));
        note_command_use(&command_id, CommandVia::Pointer, cx);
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
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_item(item, modifiers, window, cx);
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
                anchor: spec.anchor,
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
