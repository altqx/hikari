use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, ScrollEvent,
    SharedString, Size, Subscription, Task, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
pub use hikari_automation::DialogReply;
use hikari_i18n::{FluentArgs, I18n, Pseudo};
use hikari_lua_protocol::{
    DialogControl, DialogRequest, DialogResult, DialogValue, DialogValueType, dialog_value_type,
    initial_dialog_result,
};
use hikari_settings::{
    ClashChoice, MemoryStorage, SettingsStorage, Tier, TieredName, tier_from_text,
};
use hikari_shell::{
    I18nEntity, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, PopupDropdownGeometry,
    PopupDropdownHandle, PopupDropdownLayout, PopupDropdownOutcome, PopupDropdownSpec,
    PopupDropdownState, active_theme, colour_to_rgba, open_popup_dropdown,
};
use hikari_theme::{ThemeMetrics, UiFontRoot, open_hikari_window};

use crate::colour::{
    ColourPopoverHandle, ColourPopoverOutcome, ColourPopoverSpec, ScriptColour,
    format_colour_field, format_legacy_colour, open_colour_popover, parse_colour_input,
    parse_legacy_colour,
};
use crate::dialog_memory::{
    NamedDialogValues, SavedDialogSize, ScriptDialogMemory, accepted_dialog_value,
    dialog_geometry_id, dialog_value_of, named_dialog_values,
};

pub const GRID_MAX_CELLS: i32 = 256;
const DIALOG_PADDING: f32 = 24.0;
const CELL_GAP: f32 = 8.0;
const LABEL_CHAR_W: f32 = 7.5;
const FIELD_MIN_W: f32 = 110.0;
const TEXTBOX_MIN_H: f32 = 96.0;
const BUTTON_MIN_W: f32 = 76.0;
const BUTTON_GAP: f32 = 8.0;
const HEADER_FOOTER_CHROME_H: f32 = 88.0;
const WHEEL_NOTCH_UNITS: i32 = 120;

thread_local! {
    static ACTIVE_I18N: RefCell<Option<I18n>> = const { RefCell::new(None) };
}

fn with_i18n<R>(f: impl FnOnce(&I18n) -> R) -> R {
    ACTIVE_I18N.with(|cell| {
        let mut guard = cell.borrow_mut();
        let i18n = guard.get_or_insert_with(I18n::bundled);
        f(i18n)
    })
}

fn sync_active_i18n(language: &str, pseudo: Pseudo) {
    ACTIVE_I18N.with(|cell| {
        let mut guard = cell.borrow_mut();
        let i18n = guard.get_or_insert_with(I18n::bundled);
        if i18n.language() != language {
            let _ = i18n.set_language(language);
        }
        if i18n.pseudo() != pseudo {
            i18n.set_pseudo(pseudo);
        }
    });
}

fn tr(id: &str) -> String {
    with_i18n(|i18n| i18n.get(id).into_owned())
}

fn tr_1(id: &str, arg1: &str) -> String {
    with_i18n(|i18n| {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        i18n.format(id, &args)
    })
}

fn tr_2(id: &str, arg1: &str, arg2: &str) -> String {
    with_i18n(|i18n| {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        args.set("arg2", arg2);
        i18n.format(id, &args)
    })
}

fn tr_3(id: &str, arg1: &str, arg2: &str, arg3: &str) -> String {
    with_i18n(|i18n| {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        args.set("arg2", arg2);
        args.set("arg3", arg3);
        i18n.format(id, &args)
    })
}

pub fn is_button_id(id: &str) -> bool {
    matches!(
        id,
        "" | "ok" | "yes" | "save" | "apply" | "close" | "no" | "cancel" | "help" | "reset"
    )
}

/// Validates Aegisub `button_ids` against `buttons`, matching Aegisub's error message on mismatch.
pub fn validate_button_ids(request: &DialogRequest) -> Result<(), String> {
    if request.button_ids.len() > request.buttons.len() {
        for (i, id) in request.button_ids.iter().enumerate() {
            if i >= request.buttons.len() && !id.is_empty() {
                return Err(format!("Invalid button for id {id}"));
            }
        }
    }
    Ok(())
}

/// Maps `button_ids` lookup table `{ id => label }` into `request.button_ids`, rejecting unknown labels.
pub fn apply_button_id_map(
    request: &mut DialogRequest,
    id_to_label: &[(String, String)],
) -> Result<(), String> {
    request.button_ids = vec![String::new(); request.buttons.len()];
    for (id, label) in id_to_label {
        if !is_button_id(id) {
            continue;
        }
        let Some(pos) = request.buttons.iter().position(|b| b == label) else {
            return Err(format!("Invalid button for id {id}"));
        };
        request.button_ids[pos] = id.clone();
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub enum AegisubButtonReturn {
    Cancelled,
    Label(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AegisubDialogAnswer {
    pub button: AegisubButtonReturn,
    pub values: BTreeMap<String, DialogValue>,
}

/// Converts a `DialogResult` into Aegisub's `aegisub.dialog.display` `(button, results)` contract.
pub fn aegisub_dialog_answer(
    request: &DialogRequest,
    result: &DialogResult,
) -> AegisubDialogAnswer {
    let button = if result.pressed < 0 {
        AegisubButtonReturn::Cancelled
    } else if request.buttons.is_empty() {
        if result.pressed == 0 {
            AegisubButtonReturn::Label(String::new())
        } else {
            AegisubButtonReturn::Cancelled
        }
    } else {
        let idx = result.pressed as usize;
        let is_cancel = request.button_ids.get(idx).is_some_and(|id| id == "cancel");
        if is_cancel {
            AegisubButtonReturn::Cancelled
        } else if let Some(label) = request.buttons.get(idx) {
            AegisubButtonReturn::Label(label.clone())
        } else {
            AegisubButtonReturn::Cancelled
        }
    };

    let values = named_dialog_values(request, result);
    AegisubDialogAnswer { button, values }
}

pub fn is_colour_kind(kind: &str) -> bool {
    kind == "color" || kind == "coloralpha"
}

pub fn is_numeric_kind(kind: &str) -> bool {
    kind == "intedit" || kind == "floatedit"
}

pub fn is_growing_kind(kind: &str) -> bool {
    matches!(
        kind,
        "edit"
            | "alpha"
            | "textbox"
            | "intedit"
            | "floatedit"
            | "dropdown"
            | "color"
            | "coloralpha"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMnemonicLabel {
    pub plain: String,
    pub mnemonic: Option<char>,
    pub mnemonic_char_index: Option<usize>,
}

/// Parses an Aegisub `&` mnemonic label where `&&` is a literal `&`.
pub fn parse_mnemonic_label(raw: &str) -> ParsedMnemonicLabel {
    let mut plain = String::with_capacity(raw.len());
    let mut mnemonic = None;
    let mut mnemonic_char_index = None;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '&'
            && let Some(&next) = chars.peek()
        {
            chars.next();
            if next == '&' {
                plain.push('&');
            } else {
                if mnemonic.is_none() {
                    mnemonic = next.to_lowercase().next();
                    mnemonic_char_index = Some(plain.chars().count());
                }
                plain.push(next);
            }
        } else {
            plain.push(ch);
        }
    }
    ParsedMnemonicLabel {
        plain,
        mnemonic,
        mnemonic_char_index,
    }
}

/// Formats a label with HTML-escaped `&` and optional `<u>X</u>` underline when Alt is held.
pub fn format_mnemonic_display(raw: &str, alt_held: bool) -> String {
    let parsed = parse_mnemonic_label(raw);
    let mut out = String::with_capacity(parsed.plain.len() + 8);
    for (idx, ch) in parsed.plain.chars().enumerate() {
        let escaped = match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            _ => "",
        };
        if alt_held && parsed.mnemonic_char_index == Some(idx) {
            out.push_str("<u>");
            if escaped.is_empty() {
                out.push(ch);
            } else {
                out.push_str(escaped);
            }
            out.push_str("</u>");
        } else if escaped.is_empty() {
            out.push(ch);
        } else {
            out.push_str(escaped);
        }
    }
    out
}

pub fn format_float_shortest(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let normalized = if value == 0.0 { 0.0 } else { value };
    format!("{normalized}")
}

fn parse_number_strict(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.starts_with("0x")
        || lowered.starts_with("+0x")
        || lowered.starts_with("-0x")
        || lowered.contains("nan")
        || lowered.contains("inf")
    {
        return None;
    }
    let normalized = trimmed.replace(',', ".");
    let value = normalized.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn decimal_places_of_step(step: f64) -> usize {
    if !step.is_finite() || step <= 0.0 {
        return 0;
    }
    let s = format!("{step}");
    s.split_once('.').map(|(_, frac)| frac.len()).unwrap_or(0)
}

fn round_to_decimals(value: f64, decimals: usize) -> f64 {
    if decimals == 0 {
        return value;
    }
    let factor = 10_f64.powi(decimals.min(12) as i32);
    if !factor.is_finite() {
        return value;
    }
    (value * factor).round() / factor
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogFocusTarget {
    Control(usize),
    ColourSwatch(usize),
    ColourText(usize),
    Button(usize),
}

impl DialogFocusTarget {
    pub fn object_name(self) -> String {
        match self {
            Self::Control(i) => format!("control_{i}"),
            Self::ColourSwatch(_) => "colorPick".to_owned(),
            Self::ColourText(_) => "colorText".to_owned(),
            Self::Button(i) => format!("dialogButton{i}"),
        }
    }

    pub fn control_index(self) -> Option<usize> {
        match self {
            Self::Control(i) | Self::ColourSwatch(i) | Self::ColourText(i) => Some(i),
            Self::Button(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlRowSpec {
    pub index: usize,
    pub kind: String,
    pub name: String,
    pub hint: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub label: String,
    pub int_min: i32,
    pub int_max: i32,
    pub number_min: f64,
    pub number_max: f64,
    pub step: f64,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlState {
    pub spec: ControlRowSpec,
    pub text: String,
    pub int_value: i32,
    pub number_value: f64,
    pub checked: bool,
    pub colour: ScriptColour,
    pub dropdown: Option<PopupDropdownState>,
    pub out_of_range: bool,
    pub bad: bool,
    pub wheel_remainder: i32,
}

impl ControlState {
    fn from_control(index: usize, control: &DialogControl, initial: &DialogValue) -> Self {
        let spec = ControlRowSpec {
            index,
            kind: control.kind.clone(),
            name: control.name.clone(),
            hint: control.hint.clone(),
            x: control.x.clamp(0, GRID_MAX_CELLS - 1),
            y: control.y.clamp(0, GRID_MAX_CELLS - 1),
            width: control.width.clamp(1, GRID_MAX_CELLS),
            height: control.height.clamp(1, GRID_MAX_CELLS),
            label: control.label.clone(),
            int_min: control.int_min,
            int_max: control.int_max,
            number_min: control.number_min,
            number_max: control.number_max,
            step: control.step,
            items: control.items.clone(),
        };

        let mut text = control.text.clone();
        let mut int_value = control.int_value.clamp(control.int_min, control.int_max);
        let mut number_value = control.number.clamp(control.number_min, control.number_max);
        let mut checked = control.checked;

        match initial {
            DialogValue::Text(s) => text = s.clone(),
            DialogValue::Integer(i) => int_value = (*i).clamp(control.int_min, control.int_max),
            DialogValue::Number(d) => {
                number_value = (*d).clamp(control.number_min, control.number_max);
            }
            DialogValue::Boolean(b) => checked = *b,
            DialogValue::None => {}
        }

        let colour = if is_colour_kind(&spec.kind) {
            parse_legacy_colour(&text)
        } else {
            ScriptColour::default()
        };

        let dropdown = if spec.kind == "dropdown" {
            let selected = spec.items.iter().position(|item| item == &text);
            Some(PopupDropdownState::new(spec.items.clone(), selected))
        } else {
            None
        };

        let shown_text = match spec.kind.as_str() {
            "label" => spec.label.clone(),
            "intedit" => int_value.to_string(),
            "floatedit" => format_float_shortest(number_value),
            "color" => format_colour_field(colour, false),
            "coloralpha" => format_colour_field(colour, true),
            _ => text,
        };

        Self {
            spec,
            text: shown_text,
            int_value,
            number_value,
            checked,
            colour,
            dropdown,
            out_of_range: false,
            bad: false,
            wheel_remainder: 0,
        }
    }

    pub fn line_count(&self) -> usize {
        if self.spec.kind == "label" {
            self.spec.label.split('\n').count().max(1)
        } else {
            self.text.split('\n').count().max(1)
        }
    }

    pub fn placeholder_text(&self) -> String {
        match self.spec.kind.as_str() {
            "intedit" => {
                let has_min = self.spec.int_min > i32::MIN;
                let has_max = self.spec.int_max < i32::MAX;
                if has_min && has_max {
                    format!("{} – {}", self.spec.int_min, self.spec.int_max)
                } else {
                    String::new()
                }
            }
            "floatedit" => {
                let has_min = self.spec.number_min > -f64::MAX / 2.0;
                let has_max = self.spec.number_max < f64::MAX / 2.0;
                if has_min && has_max {
                    format!(
                        "{} – {}",
                        format_float_shortest(self.spec.number_min),
                        format_float_shortest(self.spec.number_max)
                    )
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        }
    }

    pub fn range_text(&self) -> String {
        match self.spec.kind.as_str() {
            "intedit" => {
                let has_min = self.spec.int_min > i32::MIN;
                let has_max = self.spec.int_max < i32::MAX;
                if has_min && has_max {
                    tr_2(
                        "automation-to",
                        &self.spec.int_min.to_string(),
                        &self.spec.int_max.to_string(),
                    )
                } else if has_min {
                    tr_1("automation-at-least", &self.spec.int_min.to_string())
                } else if has_max {
                    tr_1("automation-at-most", &self.spec.int_max.to_string())
                } else {
                    String::new()
                }
            }
            "floatedit" => {
                let has_min = self.spec.number_min > -f64::MAX / 2.0;
                let has_max = self.spec.number_max < f64::MAX / 2.0;
                let min_s = format_float_shortest(self.spec.number_min);
                let max_s = format_float_shortest(self.spec.number_max);
                if has_min && has_max && self.spec.step > 0.0 {
                    tr_3(
                        "automation-to-in-steps-of",
                        &min_s,
                        &max_s,
                        &format_float_shortest(self.spec.step),
                    )
                } else if has_min && has_max {
                    tr_2("automation-to", &min_s, &max_s)
                } else if has_min {
                    tr_1("automation-at-least", &min_s)
                } else if has_max {
                    tr_1("automation-at-most", &max_s)
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        }
    }

    pub fn overflow_text(&self) -> String {
        if !is_numeric_kind(&self.spec.kind) {
            return String::new();
        }
        let raw = self.text.trim();
        if raw.is_empty() {
            return String::new();
        }
        let committed = match self.spec.kind.as_str() {
            "intedit" => match parse_number_strict(raw) {
                Some(d) => {
                    let clamped =
                        d.clamp(f64::from(self.spec.int_min), f64::from(self.spec.int_max)) as i32;
                    let canonical = clamped.to_string();
                    if raw != canonical {
                        Some(canonical)
                    } else {
                        None
                    }
                }
                None => Some(self.int_value.to_string()),
            },
            "floatedit" => match parse_number_strict(raw) {
                Some(d) => {
                    let clamped = d.clamp(self.spec.number_min, self.spec.number_max);
                    if (clamped - d).abs() > f64::EPSILON {
                        Some(format_float_shortest(clamped))
                    } else {
                        None
                    }
                }
                None => Some(format_float_shortest(self.number_value)),
            },
            _ => None,
        };
        match committed {
            Some(target) => tr_2("automation-becomes-when-you-leave-the", raw, &target),
            None => String::new(),
        }
    }

    pub fn strip_text(&self) -> String {
        let mut parts = Vec::new();
        if !self.spec.hint.is_empty() {
            parts.push(self.spec.hint.clone());
        }
        if is_numeric_kind(&self.spec.kind) {
            let range = self.range_text();
            if !range.is_empty() {
                parts.push(format!("{range}."));
            }
            let overflow = self.overflow_text();
            if !overflow.is_empty() {
                parts.push(overflow);
            }
        }
        parts.join(" ")
    }

    pub fn longest_strip_text(&self) -> String {
        let mut parts = Vec::new();
        if !self.spec.hint.is_empty() {
            parts.push(self.spec.hint.clone());
        }
        if is_numeric_kind(&self.spec.kind) {
            let range = self.range_text();
            if !range.is_empty() {
                parts.push(format!("{range}."));
            }
            let sample = tr_2("automation-becomes-when-you-leave-the", "9999", "9999");
            parts.push(sample);
        }
        parts.join(" ")
    }

    pub fn set_live_text(&mut self, text: String) {
        self.text = text;
        match self.spec.kind.as_str() {
            "intedit" => {
                if self.text.trim().is_empty() {
                    self.bad = false;
                    self.out_of_range = false;
                } else if let Some(d) = parse_number_strict(&self.text) {
                    self.bad = false;
                    self.out_of_range =
                        d < f64::from(self.spec.int_min) || d > f64::from(self.spec.int_max);
                } else {
                    self.bad = true;
                    self.out_of_range = false;
                }
            }
            "floatedit" => {
                if self.text.trim().is_empty() {
                    self.bad = false;
                    self.out_of_range = false;
                } else if let Some(d) = parse_number_strict(&self.text) {
                    self.bad = false;
                    self.out_of_range = d < self.spec.number_min || d > self.spec.number_max;
                } else {
                    self.bad = true;
                    self.out_of_range = false;
                }
            }
            "color" | "coloralpha" => {
                let with_alpha = self.spec.kind == "coloralpha";
                if let Some(parsed) = parse_colour_input(&self.text, with_alpha, self.colour.a) {
                    self.colour = parsed;
                    self.bad = false;
                } else {
                    self.bad = true;
                }
            }
            "dropdown" => {
                if let Some(dd) = &mut self.dropdown {
                    let idx = self.spec.items.iter().position(|item| item == &self.text);
                    if let Some(i) = idx {
                        dd.select_index(i);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn commit(&mut self) {
        match self.spec.kind.as_str() {
            "intedit" => {
                if let Some(d) = parse_number_strict(&self.text) {
                    self.int_value =
                        d.clamp(f64::from(self.spec.int_min), f64::from(self.spec.int_max)) as i32;
                }
                self.text = self.int_value.to_string();
                self.bad = false;
                self.out_of_range = false;
            }
            "floatedit" => {
                if let Some(d) = parse_number_strict(&self.text) {
                    self.number_value = d.clamp(self.spec.number_min, self.spec.number_max);
                }
                self.text = format_float_shortest(self.number_value);
                self.bad = false;
                self.out_of_range = false;
            }
            "color" | "coloralpha" => {
                let with_alpha = self.spec.kind == "coloralpha";
                if let Some(parsed) = parse_colour_input(&self.text, with_alpha, self.colour.a) {
                    self.colour = parsed;
                }
                self.text = format_colour_field(self.colour, with_alpha);
                self.bad = false;
            }
            _ => {}
        }
    }

    pub fn step_number(&mut self, steps: i32) {
        self.commit();
        match self.spec.kind.as_str() {
            "intedit" => {
                let next = i64::from(self.int_value) + i64::from(steps);
                self.int_value =
                    next.clamp(i64::from(self.spec.int_min), i64::from(self.spec.int_max)) as i32;
                self.text = self.int_value.to_string();
            }
            "floatedit" => {
                let step = if self.spec.step > 0.0 {
                    self.spec.step
                } else {
                    1.0
                };
                let decimals = decimal_places_of_step(step);
                let next = round_to_decimals(self.number_value + f64::from(steps) * step, decimals);
                self.number_value = next.clamp(self.spec.number_min, self.spec.number_max);
                self.text = format_float_shortest(self.number_value);
            }
            _ => {}
        }
    }

    pub fn apply_wheel_angle(&mut self, angle_delta: i32) {
        if !is_numeric_kind(&self.spec.kind) {
            return;
        }
        self.wheel_remainder += angle_delta;
        let notches = self.wheel_remainder / WHEEL_NOTCH_UNITS;
        if notches != 0 {
            self.wheel_remainder -= notches * WHEEL_NOTCH_UNITS;
            self.step_number(notches);
        }
    }

    pub fn set_colour(&mut self, colour: ScriptColour) {
        let with_alpha = self.spec.kind == "coloralpha";
        self.colour = if with_alpha {
            colour
        } else {
            ScriptColour::rgb(colour.r, colour.g, colour.b)
        };
        self.text = format_colour_field(self.colour, with_alpha);
        self.bad = false;
    }

    pub fn set_dropdown_index(&mut self, index: usize) {
        if let Some(item) = self.spec.items.get(index).cloned() {
            self.text = item;
            if let Some(dd) = &mut self.dropdown {
                dd.select_index(index);
            }
        }
    }

    pub fn current_dropdown_index(&self) -> Option<usize> {
        self.dropdown
            .as_ref()
            .and_then(PopupDropdownState::selected)
    }

    pub fn read_value(&self, fallback: &DialogValue) -> DialogValue {
        match dialog_value_type(&self.spec.kind) {
            DialogValueType::None => DialogValue::None,
            DialogValueType::Text => {
                if is_colour_kind(&self.spec.kind) {
                    let with_alpha = self.spec.kind == "coloralpha";
                    let effective = parse_colour_input(&self.text, with_alpha, self.colour.a)
                        .unwrap_or(self.colour);
                    DialogValue::Text(format_legacy_colour(effective, with_alpha))
                } else {
                    DialogValue::Text(self.text.clone())
                }
            }
            DialogValueType::Integer => match parse_number_strict(&self.text) {
                Some(d) => DialogValue::Integer(
                    d.clamp(f64::from(self.spec.int_min), f64::from(self.spec.int_max)) as i32,
                ),
                None => match fallback {
                    DialogValue::Integer(v) if self.text.trim().is_empty() => {
                        DialogValue::Integer(*v)
                    }
                    _ => DialogValue::Integer(self.int_value),
                },
            },
            DialogValueType::Number => match parse_number_strict(&self.text) {
                Some(d) => DialogValue::Number(d.clamp(self.spec.number_min, self.spec.number_max)),
                None => DialogValue::Number(self.number_value),
            },
            DialogValueType::Boolean => DialogValue::Boolean(self.checked),
        }
    }

    pub fn write_value(&mut self, value: &DialogValue) {
        match dialog_value_type(&self.spec.kind) {
            DialogValueType::None => {}
            DialogValueType::Text => {
                if let DialogValue::Text(s) = value {
                    if is_colour_kind(&self.spec.kind) {
                        self.set_colour(parse_legacy_colour(s));
                    } else if self.spec.kind == "dropdown" {
                        if let Some(idx) = self.spec.items.iter().position(|item| item == s) {
                            self.set_dropdown_index(idx);
                        }
                    } else {
                        self.text = s.clone();
                    }
                }
            }
            DialogValueType::Integer => {
                if let DialogValue::Integer(i) = value {
                    self.int_value = (*i).clamp(self.spec.int_min, self.spec.int_max);
                    self.text = self.int_value.to_string();
                    self.bad = false;
                    self.out_of_range = false;
                }
            }
            DialogValueType::Number => {
                if let DialogValue::Number(d) = value {
                    self.number_value = (*d).clamp(self.spec.number_min, self.spec.number_max);
                    self.text = format_float_shortest(self.number_value);
                    self.bad = false;
                    self.out_of_range = false;
                }
            }
            DialogValueType::Boolean => {
                if let DialogValue::Boolean(b) = value {
                    self.checked = *b;
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DialogShownOptions {
    pub values: Option<DialogResult>,
    pub memory_key: String,
    pub notice: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellRect {
    pub control_index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonRect {
    pub index: usize,
    pub x: f32,
    pub width: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DialogLayoutMetrics {
    pub window_width: f32,
    pub window_height: f32,
    pub content_width: f32,
    pub content_height: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub hint_strip_height: f32,
    pub hint_strip_visible: bool,
    pub cells: Vec<CellRect>,
    pub buttons: Vec<ButtonRect>,
    pub growing_columns: BTreeSet<i32>,
}

impl DialogLayoutMetrics {
    pub fn reveal_control(&mut self, control_index: usize) {
        let Some(cell) = self
            .cells
            .iter()
            .find(|c| c.control_index == control_index)
            .copied()
        else {
            return;
        };
        if cell.x < self.scroll_x {
            self.scroll_x = (cell.x - 4.0).max(0.0);
        } else if cell.x + cell.width > self.scroll_x + self.viewport_width {
            let max_x = (self.content_width - self.viewport_width).max(0.0);
            self.scroll_x = (cell.x + cell.width - self.viewport_width + 4.0).clamp(0.0, max_x);
        }
        if cell.y < self.scroll_y {
            self.scroll_y = (cell.y - 4.0).max(0.0);
        } else if cell.y + cell.height > self.scroll_y + self.viewport_height {
            let max_y = (self.content_height - self.viewport_height).max(0.0);
            self.scroll_y = (cell.y + cell.height - self.viewport_height + 4.0).clamp(0.0, max_y);
        }
    }

    pub fn scroll_vertical(&mut self, delta_y: f32) {
        let max_y = (self.content_height - self.viewport_height).max(0.0);
        if max_y <= 0.0 {
            self.scroll_y = 0.0;
            return;
        }
        self.scroll_y = (self.scroll_y + delta_y).clamp(0.0, max_y);
    }

    pub fn cell_in_viewport(&self, control_index: usize) -> Option<(f32, f32, f32, f32)> {
        let cell = self
            .cells
            .iter()
            .find(|c| c.control_index == control_index)?;
        Some((
            cell.x - self.scroll_x,
            cell.y - self.scroll_y,
            cell.width,
            cell.height,
        ))
    }
}

pub fn compute_growing_columns(controls: &[ControlState]) -> BTreeSet<i32> {
    let mut grows = BTreeSet::new();
    for c in controls {
        if is_growing_kind(&c.spec.kind) && c.spec.width == 1 {
            grows.insert(c.spec.x);
        }
    }
    for c in controls {
        if !is_growing_kind(&c.spec.kind) {
            continue;
        }
        let any = (c.spec.x..c.spec.x + c.spec.width).any(|col| grows.contains(&col));
        if !any {
            for col in c.spec.x..c.spec.x + c.spec.width {
                grows.insert(col);
            }
        }
    }
    grows
}

pub fn compute_dialog_layout(
    controls: &[ControlState],
    buttons: &[String],
    has_more_button: bool,
    screen: Size<Pixels>,
    saved_size: Option<SavedDialogSize>,
) -> DialogLayoutMetrics {
    let screen_w = f32::from(screen.width).max(320.0);
    let screen_h = f32::from(screen.height).max(240.0);
    let growing_columns = compute_growing_columns(controls);

    let mut col_widths: BTreeMap<i32, f32> = BTreeMap::new();
    let mut row_heights: BTreeMap<i32, f32> = BTreeMap::new();

    for c in controls {
        let intrinsic_w = match c.spec.kind.as_str() {
            "label" => {
                let longest_line = c
                    .spec
                    .label
                    .split('\n')
                    .map(|l| parse_mnemonic_label(l).plain.chars().count())
                    .max()
                    .unwrap_or(0);
                (longest_line as f32 * LABEL_CHAR_W).min(screen_w * 0.65)
            }
            "checkbox" => {
                26.0 + parse_mnemonic_label(&c.spec.label).plain.chars().count() as f32
                    * LABEL_CHAR_W
            }
            "color" | "coloralpha" => 136.0,
            "dropdown" => {
                let longest = c
                    .spec
                    .items
                    .iter()
                    .map(|s| s.chars().count())
                    .max()
                    .unwrap_or(8);
                (longest as f32 * LABEL_CHAR_W + 32.0).clamp(FIELD_MIN_W, 240.0)
            }
            "textbox" => 220.0,
            _ => FIELD_MIN_W,
        };
        let per_col = intrinsic_w / (c.spec.width.max(1) as f32);
        for col in c.spec.x..c.spec.x + c.spec.width {
            let entry = col_widths.entry(col).or_insert(24.0);
            *entry = entry.max(per_col);
        }

        let intrinsic_h = match c.spec.kind.as_str() {
            "label" => (c.line_count() as f32) * 20.0,
            "textbox" => TEXTBOX_MIN_H.max((c.spec.height as f32) * ThemeMetrics::CONTROL_HEIGHT),
            _ => ThemeMetrics::CONTROL_HEIGHT,
        };
        let per_row = intrinsic_h / (c.spec.height.max(1) as f32);
        for row in c.spec.y..c.spec.y + c.spec.height {
            let entry = row_heights
                .entry(row)
                .or_insert(ThemeMetrics::CONTROL_HEIGHT);
            *entry = entry.max(per_row);
        }
    }

    let ordered_cols: Vec<i32> = col_widths.keys().copied().collect();
    let ordered_rows: Vec<i32> = row_heights.keys().copied().collect();

    let natural_content_w: f32 = ordered_cols.iter().map(|col| col_widths[col]).sum::<f32>()
        + (ordered_cols.len().saturating_sub(1) as f32) * CELL_GAP;
    let natural_content_h: f32 = ordered_rows.iter().map(|row| row_heights[row]).sum::<f32>()
        + (ordered_rows.len().saturating_sub(1) as f32) * CELL_GAP;

    let mut longest_hint = 0usize;
    for c in controls {
        longest_hint = longest_hint.max(c.longest_strip_text().chars().count());
    }
    let hint_strip_visible = longest_hint > 0;
    let hint_strip_height = if hint_strip_visible {
        let lines = ((longest_hint as f32 * LABEL_CHAR_W) / 360.0)
            .ceil()
            .clamp(1.0, 4.0);
        lines * 18.0 + 8.0
    } else {
        0.0
    };

    let button_widths: Vec<f32> = buttons
        .iter()
        .map(|b| {
            let plain = parse_mnemonic_label(b).plain;
            (plain.chars().count() as f32 * LABEL_CHAR_W + 28.0).max(BUTTON_MIN_W)
        })
        .collect();
    let buttons_total_w: f32 = button_widths.iter().sum::<f32>()
        + (button_widths.len().saturating_sub(1) as f32) * BUTTON_GAP
        + if has_more_button { 128.0 } else { 0.0 };

    let desired_w = natural_content_w.max(buttons_total_w) + 2.0 * DIALOG_PADDING;
    let desired_h =
        natural_content_h + hint_strip_height + HEADER_FOOTER_CHROME_H + 2.0 * DIALOG_PADDING;

    let max_w = (screen_w - 32.0).max(260.0);
    let max_h = (screen_h - 48.0).max(200.0);
    let (window_width, window_height) = if let Some(saved) = saved_size {
        (
            (saved.width as f32).clamp(buttons_total_w + 2.0 * DIALOG_PADDING, max_w),
            (saved.height as f32).clamp(160.0, max_h),
        )
    } else {
        (desired_w.min(max_w), desired_h.min(max_h))
    };

    let viewport_width = (window_width - 2.0 * DIALOG_PADDING).max(80.0);
    let viewport_height =
        (window_height - HEADER_FOOTER_CHROME_H - hint_strip_height - 2.0 * DIALOG_PADDING)
            .max(ThemeMetrics::CONTROL_HEIGHT);

    let extra_w = (viewport_width - natural_content_w).max(0.0);
    let growing_present: Vec<i32> = ordered_cols
        .iter()
        .copied()
        .filter(|col| growing_columns.contains(col))
        .collect();
    if extra_w > 0.0 && !growing_present.is_empty() {
        let share = extra_w / growing_present.len() as f32;
        for col in growing_present {
            if let Some(w) = col_widths.get_mut(&col) {
                *w += share;
            }
        }
    }

    let mut col_x: BTreeMap<i32, f32> = BTreeMap::new();
    let mut cursor_x = 0.0;
    for col in &ordered_cols {
        col_x.insert(*col, cursor_x);
        cursor_x += col_widths[col] + CELL_GAP;
    }
    let content_width = (cursor_x - CELL_GAP).max(0.0);

    let mut row_y: BTreeMap<i32, f32> = BTreeMap::new();
    let mut cursor_y = 0.0;
    for row in &ordered_rows {
        row_y.insert(*row, cursor_y);
        cursor_y += row_heights[row] + CELL_GAP;
    }
    let content_height = (cursor_y - CELL_GAP).max(0.0);

    let mut cells = Vec::with_capacity(controls.len());
    for c in controls {
        let x = col_x.get(&c.spec.x).copied().unwrap_or(0.0);
        let y = row_y.get(&c.spec.y).copied().unwrap_or(0.0);
        let last_col = c.spec.x + c.spec.width - 1;
        let width = ordered_cols
            .iter()
            .filter(|col| **col >= c.spec.x && **col <= last_col)
            .map(|col| col_widths[col])
            .sum::<f32>()
            + (ordered_cols
                .iter()
                .filter(|col| **col >= c.spec.x && **col <= last_col)
                .count()
                .saturating_sub(1) as f32)
                * CELL_GAP;
        let last_row = c.spec.y + c.spec.height - 1;
        let height = ordered_rows
            .iter()
            .filter(|row| **row >= c.spec.y && **row <= last_row)
            .map(|row| row_heights[row])
            .sum::<f32>()
            + (ordered_rows
                .iter()
                .filter(|row| **row >= c.spec.y && **row <= last_row)
                .count()
                .saturating_sub(1) as f32)
                * CELL_GAP;
        cells.push(CellRect {
            control_index: c.spec.index,
            x,
            y,
            width,
            height,
        });
    }

    let right_edge = window_width - DIALOG_PADDING;
    let total_btn_span: f32 = button_widths.iter().sum::<f32>()
        + (button_widths.len().saturating_sub(1) as f32) * BUTTON_GAP;
    let mut btn_x = (right_edge - total_btn_span).max(DIALOG_PADDING);
    let mut button_rects = Vec::with_capacity(button_widths.len());
    for (index, width) in button_widths.into_iter().enumerate() {
        button_rects.push(ButtonRect {
            index,
            x: btn_x,
            width,
        });
        btn_x += width + BUTTON_GAP;
    }

    DialogLayoutMetrics {
        window_width,
        window_height,
        content_width,
        content_height,
        viewport_width,
        viewport_height,
        scroll_x: 0.0,
        scroll_y: 0.0,
        hint_strip_height,
        hint_strip_visible,
        cells,
        buttons: button_rects,
        growing_columns,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePresetPopoverState {
    pub open: bool,
    pub name: String,
    pub tier: Tier,
    pub taken: bool,
    pub plain_text_warning: String,
    pub save_button_label: String,
}

impl Default for SavePresetPopoverState {
    fn default() -> Self {
        Self {
            open: false,
            name: String::new(),
            tier: Tier::Mine,
            taken: false,
            plain_text_warning: String::new(),
            save_button_label: tr("automation-save-59776579"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletePresetPrompt {
    pub name: String,
    pub tier: Option<Tier>,
    pub title: String,
    pub plain_text_body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetClashRow {
    pub name: String,
    pub suggestion: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetMenuEntry {
    pub id: String,
    pub name: String,
    pub tier: Tier,
    pub detail_text: String,
    pub enabled: bool,
    pub help: String,
}

/// Seam implemented by UI hosts so `LuaScriptHost` can present and withdraw script dialogs.
pub trait ScriptDialogPresenter {
    fn present_dialog(
        &mut self,
        title: String,
        request: DialogRequest,
        reply: DialogReply,
        source: String,
        shown: DialogShownOptions,
    );
    fn withdraw_dialog(&mut self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKeyResult {
    Ignored,
    Handled,
    Finished(i32),
}

/// Controller for `aegisub.dialog.display` script dialogs, presets, validation, and keyboard rules.
pub struct ScriptDialogController<S: SettingsStorage = MemoryStorage> {
    open: bool,
    title: String,
    request: DialogRequest,
    shown_initial: DialogResult,
    script_initial: DialogResult,
    controls: Vec<ControlState>,
    ordered_indices: Vec<usize>,
    buttons: Vec<String>,
    enter_button: usize,
    dialog_id: String,
    memory_key: String,
    notice: String,
    focus: Option<DialogFocusTarget>,
    hovered_control: Option<usize>,
    alt_held: bool,
    open_dropdown_control: Option<usize>,
    open_colour_control: Option<(usize, ScriptColour)>,
    screen: Size<Pixels>,
    layout: DialogLayoutMetrics,
    memory: Option<ScriptDialogMemory<S>>,
    save_popover: SavePresetPopoverState,
    delete_prompt: Option<DeletePresetPrompt>,
    reply: Option<DialogReply>,
    i18n_language: String,
    i18n_pseudo: Pseudo,
}

impl Default for ScriptDialogController<MemoryStorage> {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptDialogController<MemoryStorage> {
    pub fn new() -> Self {
        Self::with_screen(Size::new(px(1280.0), px(720.0)))
    }
}

impl<S: SettingsStorage> ScriptDialogController<S> {
    pub fn with_screen(screen: Size<Pixels>) -> Self {
        let layout = compute_dialog_layout(&[], &[], false, screen, None);
        Self {
            open: false,
            title: String::new(),
            request: DialogRequest::default(),
            shown_initial: DialogResult::default(),
            script_initial: DialogResult::default(),
            controls: Vec::new(),
            ordered_indices: Vec::new(),
            buttons: Vec::new(),
            enter_button: 0,
            dialog_id: String::new(),
            memory_key: String::new(),
            notice: String::new(),
            focus: None,
            hovered_control: None,
            alt_held: false,
            open_dropdown_control: None,
            open_colour_control: None,
            screen,
            layout,
            memory: None,
            save_popover: {
                sync_active_i18n("", Pseudo::None);
                SavePresetPopoverState::default()
            },
            delete_prompt: None,
            reply: None,
            i18n_language: String::new(),
            i18n_pseudo: Pseudo::None,
        }
    }

    fn sync_i18n(&self) {
        sync_active_i18n(&self.i18n_language, self.i18n_pseudo);
    }

    pub fn set_i18n_runtime(&mut self, i18n: &I18n) {
        let lang = i18n.language();
        let pseudo = i18n.pseudo();
        if self.i18n_language == lang && self.i18n_pseudo == pseudo {
            return;
        }
        self.i18n_language.clear();
        self.i18n_language.push_str(lang);
        self.i18n_pseudo = pseudo;
        self.sync_i18n();
        if self.open && self.request.buttons.is_empty() {
            self.buttons = vec![tr("automation-ok"), tr("automation-cancel")];
            self.recompute_layout();
        }
        if self.save_popover.open {
            self.refresh_save_popover();
        }
    }

    pub fn set_screen(&mut self, screen: Size<Pixels>) {
        self.screen = screen;
        if self.open {
            self.recompute_layout();
        }
    }

    pub fn set_memory(&mut self, memory: Option<ScriptDialogMemory<S>>) {
        self.memory = memory;
        if self.open {
            self.recompute_layout();
        }
    }

    pub fn memory(&self) -> Option<&ScriptDialogMemory<S>> {
        self.memory.as_ref()
    }

    pub fn memory_mut(&mut self) -> Option<&mut ScriptDialogMemory<S>> {
        self.memory.as_mut()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn request(&self) -> &DialogRequest {
        &self.request
    }

    pub fn controls(&self) -> &[ControlState] {
        &self.controls
    }

    pub fn control(&self, index: usize) -> Option<&ControlState> {
        self.controls.get(index)
    }

    pub fn control_mut(&mut self, index: usize) -> Option<&mut ControlState> {
        self.controls.get_mut(index)
    }

    pub fn ordered_control_indices(&self) -> &[usize] {
        &self.ordered_indices
    }

    pub fn buttons(&self) -> &[String] {
        &self.buttons
    }

    pub fn enter_button(&self) -> usize {
        self.enter_button
    }

    pub fn dialog_id(&self) -> &str {
        &self.dialog_id
    }

    pub fn notice(&self) -> &str {
        &self.notice
    }

    pub fn has_notice(&self) -> bool {
        !self.notice.is_empty()
    }

    pub fn layout(&self) -> &DialogLayoutMetrics {
        &self.layout
    }

    pub fn focus(&self) -> Option<DialogFocusTarget> {
        self.focus
    }

    pub fn alt_held(&self) -> bool {
        self.alt_held
    }

    pub fn set_alt_held(&mut self, held: bool) {
        self.alt_held = held;
    }

    pub fn set_hovered(&mut self, control_index: Option<usize>) {
        self.hovered_control = control_index;
    }

    pub fn remembers(&self) -> bool {
        self.memory.is_some() && !self.memory_key.is_empty()
    }

    pub fn more_button_visible(&self) -> bool {
        self.remembers()
    }

    pub fn more_button_label(&self) -> String {
        self.sync_i18n();
        tr("workspace-more-options")
    }

    pub fn has_project(&self) -> bool {
        self.memory
            .as_ref()
            .is_some_and(ScriptDialogMemory::has_project)
    }

    pub fn open_dropdown_control(&self) -> Option<usize> {
        self.open_dropdown_control
    }

    pub fn open_colour_control(&self) -> Option<usize> {
        self.open_colour_control.map(|(i, _)| i)
    }

    pub fn present(
        &mut self,
        title: impl Into<String>,
        request: DialogRequest,
        reply: DialogReply,
        source: impl Into<String>,
        shown: DialogShownOptions,
    ) {
        let source = source.into();
        self.title = title.into();
        self.memory_key = shown.memory_key;
        self.notice = shown.notice;
        self.script_initial = initial_dialog_result(&request);
        let mut effective = self.script_initial.clone();
        if let Some(prefill) = shown.values {
            for (i, control) in request.controls.iter().enumerate() {
                if let Some(v) = prefill.values.get(i)
                    && let Some(coerced) = dialog_value_of(control, v)
                {
                    effective.values[i] = coerced;
                }
            }
        }
        self.shown_initial = effective.clone();

        self.controls = request
            .controls
            .iter()
            .enumerate()
            .map(|(i, c)| ControlState::from_control(i, c, &effective.values[i]))
            .collect();

        let mut ordered: Vec<usize> = (0..self.controls.len()).collect();
        ordered.sort_by_key(|&i| (self.controls[i].spec.y, self.controls[i].spec.x, i));
        self.ordered_indices = ordered;

        self.sync_i18n();
        self.buttons = if request.buttons.is_empty() {
            vec![tr("automation-ok"), tr("automation-cancel")]
        } else {
            request.buttons.clone()
        };

        // Aegisub picks the last button whose id is ok, yes, or save as the Enter default.
        let mut enter = 0;
        for (i, id) in request.button_ids.iter().enumerate() {
            if i < request.buttons.len() && matches!(id.as_str(), "ok" | "yes" | "save") {
                enter = i;
            }
        }
        self.enter_button = enter;
        self.dialog_id = dialog_geometry_id(&source, &request);
        self.request = request;
        self.focus = (!self.buttons.is_empty()).then_some(DialogFocusTarget::Button(enter));
        self.hovered_control = None;
        self.alt_held = false;
        self.open_dropdown_control = None;
        self.open_colour_control = None;
        self.save_popover = SavePresetPopoverState::default();
        self.delete_prompt = None;
        self.reply = Some(reply);
        self.open = true;
        self.recompute_layout();
    }

    fn recompute_layout(&mut self) {
        self.sync_i18n();
        let saved = self
            .memory
            .as_ref()
            .and_then(|m| m.dialog_size(&self.dialog_id));
        self.layout = compute_dialog_layout(
            &self.controls,
            &self.buttons,
            self.more_button_visible(),
            self.screen,
            saved,
        );
    }

    pub fn withdraw(&mut self) {
        if !self.open && self.reply.is_none() {
            return;
        }
        self.open = false;
        self.reply = None;
        self.open_dropdown_control = None;
        self.open_colour_control = None;
        self.save_popover.open = false;
        self.delete_prompt = None;
    }

    pub fn current_result(&self, pressed: i32) -> DialogResult {
        let valid_pressed = if pressed >= 0 && (pressed as usize) < self.buttons.len() {
            pressed
        } else {
            -1
        };
        let values = self
            .controls
            .iter()
            .enumerate()
            .map(|(i, ctrl)| {
                let fallback = self
                    .shown_initial
                    .values
                    .get(i)
                    .unwrap_or(&DialogValue::None);
                ctrl.read_value(fallback)
            })
            .collect();
        DialogResult {
            pressed: valid_pressed,
            values,
        }
    }

    pub fn finish(&mut self, pressed: i32) -> Option<DialogResult> {
        if !self.open {
            return None;
        }
        for c in &mut self.controls {
            c.commit();
        }
        let result = self.current_result(pressed);
        self.open = false;
        self.open_dropdown_control = None;
        self.open_colour_control = None;
        self.save_popover.open = false;
        self.delete_prompt = None;
        if let Some(reply) = self.reply.take() {
            reply(result.clone());
        }
        Some(result)
    }

    pub fn close_without_button(&mut self) -> Option<DialogResult> {
        self.finish(-1)
    }

    pub fn press_button(&mut self, index: usize) -> Option<DialogResult> {
        self.finish(index as i32)
    }

    pub fn focus_chain(&self) -> Vec<DialogFocusTarget> {
        let mut chain = Vec::new();
        for &idx in &self.ordered_indices {
            match self.controls[idx].spec.kind.as_str() {
                "label" => {}
                "color" | "coloralpha" => {
                    chain.push(DialogFocusTarget::ColourSwatch(idx));
                    chain.push(DialogFocusTarget::ColourText(idx));
                }
                _ => chain.push(DialogFocusTarget::Control(idx)),
            }
        }
        for i in 0..self.buttons.len() {
            chain.push(DialogFocusTarget::Button(i));
        }
        chain
    }

    pub fn set_focus(&mut self, target: DialogFocusTarget) {
        if let Some(prev) = self.focus
            && prev != target
            && let Some(prev_idx) = prev.control_index()
            && target.control_index() != Some(prev_idx)
            && let Some(ctrl) = self.controls.get_mut(prev_idx)
        {
            ctrl.commit();
        }
        self.focus = Some(target);
        if let Some(ctrl_idx) = target.control_index() {
            self.layout.reveal_control(ctrl_idx);
        }
    }

    pub fn tab_next(&mut self, reverse: bool) -> Option<DialogFocusTarget> {
        let chain = self.focus_chain();
        if chain.is_empty() {
            return None;
        }
        let next = match self.focus.and_then(|f| chain.iter().position(|&t| t == f)) {
            Some(pos) => {
                if reverse {
                    if pos == 0 { chain.len() - 1 } else { pos - 1 }
                } else {
                    (pos + 1) % chain.len()
                }
            }
            None => 0,
        };
        let target = chain[next];
        self.set_focus(target);
        Some(target)
    }

    pub fn hint_text(&self) -> String {
        self.sync_i18n();
        if let Some(hovered) = self.hovered_control
            && let Some(c) = self.controls.get(hovered)
        {
            let text = c.strip_text();
            if !text.is_empty() {
                return text;
            }
        }
        if let Some(focused) = self.focus.and_then(DialogFocusTarget::control_index)
            && let Some(c) = self.controls.get(focused)
        {
            return c.strip_text();
        }
        String::new()
    }

    pub fn differs(&self, index: usize) -> bool {
        let Some(ctrl) = self.controls.get(index) else {
            return false;
        };
        if dialog_value_type(&ctrl.spec.kind) == DialogValueType::None {
            return false;
        }
        let Some(script) = self.script_initial.values.get(index) else {
            return false;
        };
        let current = ctrl.read_value(script);
        let canonical_script =
            ControlState::from_control(index, &self.request.controls[index], script)
                .read_value(script);
        current != canonical_script
    }

    pub fn script_value_text(&self, index: usize) -> String {
        self.sync_i18n();
        if index >= self.controls.len() {
            return String::new();
        }
        let Some(script) = self.script_initial.values.get(index) else {
            return String::new();
        };
        let value = ControlState::from_control(index, &self.request.controls[index], script)
            .read_value(script);
        match value {
            DialogValue::Text(s) => {
                if s.is_empty() {
                    tr("automation-empty-value")
                } else {
                    s
                }
            }
            DialogValue::Integer(i) => i.to_string(),
            DialogValue::Number(d) => format_float_shortest(d),
            DialogValue::Boolean(b) => {
                if b {
                    tr("automation-ticked")
                } else {
                    tr("automation-not-ticked")
                }
            }
            DialogValue::None => String::new(),
        }
    }

    pub fn accessible_description(&self, index: usize) -> String {
        self.sync_i18n();
        let Some(ctrl) = self.controls.get(index) else {
            return String::new();
        };
        let hint = &ctrl.spec.hint;
        if !self.differs(index) {
            return hint.clone();
        }
        let changed = tr_1(
            "automation-changed-from-the-script-s-1d6d641a",
            &self.script_value_text(index),
        );
        if hint.is_empty() {
            changed
        } else {
            format!("{hint} {changed}")
        }
    }

    pub fn reset_control(&mut self, index: usize) {
        if let (Some(ctrl), Some(script)) = (
            self.controls.get_mut(index),
            self.script_initial.values.get(index),
        ) {
            ctrl.write_value(script);
        }
    }

    pub fn reset_all_to_script(&mut self) {
        for i in 0..self.controls.len() {
            self.reset_control(i);
        }
    }

    pub fn has_last_used(&self) -> bool {
        self.remembers()
            && self
                .memory
                .as_ref()
                .and_then(|m| m.last_answer(&self.memory_key))
                .is_some()
    }

    pub fn presets(&self) -> Vec<String> {
        if !self.remembers() {
            return Vec::new();
        }
        self.memory
            .as_ref()
            .map(|m| m.presets(&self.memory_key))
            .unwrap_or_default()
    }

    pub fn preset_rows(&self) -> Vec<TieredName> {
        if !self.remembers() {
            return Vec::new();
        }
        self.memory
            .as_ref()
            .map(|m| m.preset_rows(&self.memory_key))
            .unwrap_or_default()
    }

    pub fn preset_values(
        &self,
        name: &str,
        tier: Option<Tier>,
    ) -> Option<Vec<Option<DialogValue>>> {
        if !self.remembers() {
            return None;
        }
        let values = self.memory.as_ref()?.preset(&self.memory_key, name, tier)?;
        Some(self.shown_values_from(&values))
    }

    pub fn last_used_values(&self) -> Option<Vec<Option<DialogValue>>> {
        if !self.remembers() {
            return None;
        }
        let last = self.memory.as_ref()?.last_answer(&self.memory_key)?;
        Some(self.shown_values_from(&last.answered))
    }

    fn shown_values_from(&self, values: &NamedDialogValues) -> Vec<Option<DialogValue>> {
        self.request
            .controls
            .iter()
            .map(|c| {
                if c.name.is_empty() {
                    return None;
                }
                let raw = values.get(&c.name)?;
                accepted_dialog_value(c, raw)
            })
            .collect()
    }

    pub fn fill_values(&mut self, values: &[Option<DialogValue>]) {
        for (i, maybe_v) in values.iter().enumerate() {
            if let (Some(v), Some(ctrl)) = (maybe_v, self.controls.get_mut(i)) {
                ctrl.write_value(v);
            }
        }
    }

    pub fn fill_last_used(&mut self) -> bool {
        let Some(values) = self.last_used_values() else {
            return false;
        };
        self.fill_values(&values);
        true
    }

    pub fn fill_preset(&mut self, name: &str, tier: Option<Tier>) -> bool {
        let Some(values) = self.preset_values(name, tier) else {
            return false;
        };
        self.fill_values(&values);
        true
    }

    pub fn save_preset(&mut self, name: &str, tier: Option<Tier>) -> bool {
        let trimmed = name.trim();
        if !self.remembers() || trimmed.is_empty() {
            return false;
        }
        let target_tier = tier.unwrap_or(Tier::Mine);
        let result = self.current_result(-1);
        let named = named_dialog_values(&self.request, &result);
        let key = self.memory_key.clone();
        if let Some(memory) = &mut self.memory {
            memory.save_preset(&key, trimmed, &named, target_tier);
            return true;
        }
        false
    }

    pub fn delete_preset(&mut self, name: &str, tier: Option<Tier>) {
        if !self.remembers() {
            return;
        }
        let key = self.memory_key.clone();
        if let Some(memory) = &mut self.memory {
            memory.delete_preset(&key, name, tier);
        }
    }

    pub fn preset_clashes(&self, name: &str, from: Tier) -> Vec<PresetClashRow> {
        if !self.remembers() {
            return Vec::new();
        }
        let Some(suggestion) = self
            .memory
            .as_ref()
            .and_then(|m| m.preset_clash(&self.memory_key, name, from))
        else {
            return Vec::new();
        };
        vec![PresetClashRow {
            name: name.to_owned(),
            suggestion,
        }]
    }

    pub fn copy_preset(&mut self, name: &str, from: Tier, choice: &ClashChoice) -> Option<String> {
        self.send_preset(name, from, choice, false)
    }

    pub fn move_preset(&mut self, name: &str, from: Tier, choice: &ClashChoice) -> Option<String> {
        self.send_preset(name, from, choice, true)
    }

    fn send_preset(
        &mut self,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
        move_item: bool,
    ) -> Option<String> {
        if !self.remembers() {
            return None;
        }
        let key = self.memory_key.clone();
        self.memory
            .as_mut()?
            .send_preset(&key, name, from, choice, move_item)
    }

    pub fn open_save_preset_popover(&mut self) {
        let tier = self
            .memory
            .as_ref()
            .map(ScriptDialogMemory::preferred_save_tier)
            .unwrap_or(Tier::Mine);
        self.save_popover = SavePresetPopoverState {
            open: true,
            name: String::new(),
            tier,
            taken: false,
            plain_text_warning: String::new(),
            save_button_label: self.save_tier_button_label(tier, false),
        };
    }

    pub fn set_save_preset_name(&mut self, name: impl Into<String>) {
        self.save_popover.name = name.into();
        self.refresh_save_popover();
    }

    pub fn set_save_preset_tier(&mut self, tier: Tier) {
        self.save_popover.tier = tier;
        if let Some(memory) = &mut self.memory {
            memory.set_preferred_save_tier(tier);
        }
        self.refresh_save_popover();
    }

    fn refresh_save_popover(&mut self) {
        self.sync_i18n();
        let trimmed = self.save_popover.name.trim().to_owned();
        let tier = self.save_popover.tier;
        let taken = !trimmed.is_empty()
            && self
                .preset_rows()
                .iter()
                .any(|r| r.name == trimmed && r.tier == tier);
        self.save_popover.taken = taken;
        self.save_popover.plain_text_warning = if taken {
            tr_1("automation-a-preset-named-exists-saving", &trimmed)
        } else {
            String::new()
        };
        self.save_popover.save_button_label = self.save_tier_button_label(tier, taken);
    }

    fn save_tier_button_label(&self, tier: Tier, taken: bool) -> String {
        if self.has_project() {
            match tier {
                Tier::Project => tr("main-window-save-to-project"),
                Tier::Mine => tr("main-window-save-to-yours"),
            }
        } else if taken {
            tr("automation-replace")
        } else {
            tr("automation-save-59776579")
        }
    }

    pub fn save_popover(&self) -> &SavePresetPopoverState {
        &self.save_popover
    }

    pub fn confirm_save_preset_popover(&mut self) -> bool {
        if !self.save_popover.open {
            return false;
        }
        let name = self.save_popover.name.trim().to_owned();
        let tier = self.save_popover.tier;
        self.save_popover.open = false;
        if name.is_empty() {
            return false;
        }
        self.save_preset(&name, Some(tier))
    }

    pub fn revert_save_preset_popover(&mut self) {
        self.save_popover.open = false;
    }

    pub fn ask_delete_preset(&mut self, name: impl Into<String>, tier: Option<Tier>) {
        self.sync_i18n();
        let name = name.into();
        self.delete_prompt = Some(DeletePresetPrompt {
            title: tr("automation-delete-preset"),
            plain_text_body: tr_1("automation-delete-the-preset", &name),
            name,
            tier,
        });
    }

    pub fn delete_prompt(&self) -> Option<&DeletePresetPrompt> {
        self.delete_prompt.as_ref()
    }

    pub fn answer_delete_prompt(&mut self, delete: bool) {
        let Some(prompt) = self.delete_prompt.take() else {
            return;
        };
        if delete {
            self.delete_preset(&prompt.name, prompt.tier);
        }
    }

    pub fn more_menu_row_ids(&self) -> Vec<&'static str> {
        vec!["dialogLastUsed", "dialogPresetsMenu", "|", "dialogReset"]
    }

    pub fn preset_menu_entries(&self) -> Vec<PresetMenuEntry> {
        self.sync_i18n();
        let has_project = self.has_project();
        self.preset_rows()
            .into_iter()
            .map(|row| {
                let id = if has_project {
                    format!(
                        "dialogPreset_{}_{}",
                        match row.tier {
                            Tier::Project => "project",
                            Tier::Mine => "mine",
                        },
                        row.name
                    )
                } else {
                    format!("dialogPreset_{}", row.name)
                };
                let detail_text = if !has_project {
                    String::new()
                } else {
                    match row.tier {
                        Tier::Project => tr("automation-project"),
                        Tier::Mine => tr("automation-yours"),
                    }
                };
                let help = if row.hidden {
                    tr("automation-hidden-by-the-project-s")
                } else {
                    String::new()
                };
                PresetMenuEntry {
                    id,
                    name: row.name,
                    tier: row.tier,
                    detail_text,
                    enabled: !row.hidden,
                    help,
                }
            })
            .collect()
    }

    pub fn presets_menu_row_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .preset_menu_entries()
            .into_iter()
            .map(|e| e.id)
            .collect();
        if !out.is_empty() {
            out.push("|".to_owned());
        }
        out.push("dialogSavePreset".to_owned());
        out.push("|".to_owned());
        if self.has_project() {
            out.push("dialogCopyToProjectMenu".to_owned());
            out.push("dialogCopyToMineMenu".to_owned());
            out.push("dialogMoveToProjectMenu".to_owned());
            out.push("dialogMoveToMineMenu".to_owned());
            out.push("|".to_owned());
        }
        out.push("dialogDeletePresetMenu".to_owned());
        out
    }

    pub fn delete_preset_menu_row_ids(&self) -> Vec<String> {
        let has_project = self.has_project();
        self.preset_rows()
            .into_iter()
            .filter(|row| !row.hidden)
            .map(|row| {
                if has_project {
                    format!(
                        "dialogDeletePreset_{}_{}",
                        match row.tier {
                            Tier::Project => "project",
                            Tier::Mine => "mine",
                        },
                        row.name
                    )
                } else {
                    format!("dialogDeletePreset_{}", row.name)
                }
            })
            .collect()
    }

    pub fn open_dropdown_for(&mut self, control_index: usize) -> Option<PopupDropdownLayout> {
        let ctrl = self.controls.get(control_index)?;
        let dd = ctrl.dropdown.as_ref()?;
        let cell = self.layout.cell_in_viewport(control_index)?;
        let anchor = Bounds {
            origin: Point::new(px(DIALOG_PADDING + cell.0), px(DIALOG_PADDING + cell.1)),
            size: Size::new(px(cell.2), px(cell.3)),
        };
        let screen = Bounds {
            origin: Point::new(px(0.0), px(0.0)),
            size: self.screen,
        };
        let layout = PopupDropdownGeometry::place(
            anchor,
            dd.items().len(),
            dd.max_item_width_estimate(8.5),
            screen,
            px(ThemeMetrics::CONTROL_HEIGHT),
            dd.filters(),
        );
        self.open_dropdown_control = Some(control_index);
        Some(layout)
    }

    pub fn close_dropdown(&mut self) {
        self.open_dropdown_control = None;
    }

    pub fn open_colour_popover_for(&mut self, control_index: usize) -> bool {
        let Some(ctrl) = self.controls.get(control_index) else {
            return false;
        };
        if !is_colour_kind(&ctrl.spec.kind) {
            return false;
        }
        self.open_colour_control = Some((control_index, ctrl.colour));
        true
    }

    pub fn preview_colour_popover(&mut self, colour: ScriptColour) {
        if let Some((idx, _)) = self.open_colour_control
            && let Some(ctrl) = self.controls.get_mut(idx)
        {
            ctrl.set_colour(colour);
        }
    }

    pub fn commit_colour_popover(&mut self) {
        self.open_colour_control = None;
    }

    pub fn revert_colour_popover(&mut self) {
        if let Some((idx, initial)) = self.open_colour_control.take()
            && let Some(ctrl) = self.controls.get_mut(idx)
        {
            ctrl.set_colour(initial);
        }
    }

    pub fn handle_wheel(&mut self, control_index: usize, angle_delta: i32) {
        if let Some(ctrl) = self.controls.get_mut(control_index) {
            ctrl.apply_wheel_angle(angle_delta);
        }
    }

    /// Processes a keyboard event according to the single script-dialog rule set.
    pub fn handle_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        ctrl_mod: bool,
        alt_mod: bool,
        shift_mod: bool,
        keypad: bool,
    ) -> DialogKeyResult {
        if !self.open {
            return DialogKeyResult::Ignored;
        }

        if let Some((idx, _)) = self.open_colour_control {
            match key {
                "escape" => {
                    self.revert_colour_popover();
                    self.set_focus(DialogFocusTarget::ColourSwatch(idx));
                    return DialogKeyResult::Handled;
                }
                "enter" => {
                    self.commit_colour_popover();
                    self.set_focus(DialogFocusTarget::ColourSwatch(idx));
                    return DialogKeyResult::Handled;
                }
                _ => return DialogKeyResult::Ignored,
            }
        }

        if let Some(dd_idx) = self.open_dropdown_control {
            return self.handle_open_dropdown_key(dd_idx, key, key_char, shift_mod);
        }

        if alt_mod && !ctrl_mod {
            let letter = key_char
                .and_then(|s| s.chars().next())
                .or_else(|| {
                    (key.chars().count() == 1)
                        .then(|| key.chars().next())
                        .flatten()
                })
                .and_then(|c| c.to_lowercase().next());
            if let Some(m) = letter {
                return self.trigger_mnemonic(m);
            }
        }

        match key {
            "escape" => {
                self.finish(-1);
                return DialogKeyResult::Finished(-1);
            }
            "tab" => {
                self.tab_next(shift_mod);
                return DialogKeyResult::Handled;
            }
            "enter" => {
                return self.handle_enter(ctrl_mod, keypad);
            }
            "space" | " " => {
                return self.handle_space();
            }
            "up" | "down" | "pageup" | "pagedown" => {
                if let Some(DialogFocusTarget::Control(idx)) = self.focus
                    && let Some(ctrl) = self.controls.get_mut(idx)
                    && is_numeric_kind(&ctrl.spec.kind)
                {
                    let delta = match key {
                        "up" => 1,
                        "down" => -1,
                        "pageup" => 10,
                        "pagedown" => -10,
                        _ => 0,
                    };
                    ctrl.step_number(delta);
                    return DialogKeyResult::Handled;
                }
            }
            "backspace" => {
                if let Some(focus) = self.focus {
                    match focus {
                        DialogFocusTarget::Control(idx)
                            if matches!(
                                self.controls[idx].spec.kind.as_str(),
                                "edit" | "alpha" | "textbox" | "intedit" | "floatedit"
                            ) =>
                        {
                            let mut t = self.controls[idx].text.clone();
                            t.pop();
                            self.controls[idx].set_live_text(t);
                            return DialogKeyResult::Handled;
                        }
                        DialogFocusTarget::ColourText(idx) => {
                            let mut t = self.controls[idx].text.clone();
                            t.pop();
                            self.controls[idx].set_live_text(t);
                            return DialogKeyResult::Handled;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }

        if !ctrl_mod && !alt_mod {
            let text = key_char
                .filter(|s| !s.is_empty())
                .or_else(|| (key.chars().count() == 1).then_some(key));
            if let Some(t) = text
                && let Some(ch) = t.chars().next()
                && !ch.is_control()
            {
                return self.handle_text_input(t, ch);
            }
        }

        DialogKeyResult::Ignored
    }

    fn handle_open_dropdown_key(
        &mut self,
        dd_idx: usize,
        key: &str,
        key_char: Option<&str>,
        shift_mod: bool,
    ) -> DialogKeyResult {
        match key {
            "escape" => {
                self.open_dropdown_control = None;
                self.set_focus(DialogFocusTarget::Control(dd_idx));
                DialogKeyResult::Handled
            }
            "tab" => {
                self.open_dropdown_control = None;
                self.set_focus(DialogFocusTarget::Control(dd_idx));
                self.tab_next(shift_mod);
                DialogKeyResult::Handled
            }
            "enter" => {
                let chosen = self
                    .controls
                    .get_mut(dd_idx)
                    .and_then(|c| c.dropdown.as_mut())
                    .and_then(PopupDropdownState::confirm);
                if let Some(idx) = chosen
                    && let Some(c) = self.controls.get_mut(dd_idx)
                {
                    c.set_dropdown_index(idx);
                }
                self.open_dropdown_control = None;
                self.set_focus(DialogFocusTarget::Control(dd_idx));
                DialogKeyResult::Handled
            }
            "down" | "up" | "home" | "end" | "pagedown" | "pageup" => {
                if let Some(dd) = self
                    .controls
                    .get_mut(dd_idx)
                    .and_then(|c| c.dropdown.as_mut())
                {
                    match key {
                        "down" => dd.move_highlight(1, 10),
                        "up" => dd.move_highlight(-1, 10),
                        "home" => dd.move_home(10),
                        "end" => dd.move_end(10),
                        "pagedown" => dd.move_page(1, 10),
                        "pageup" => dd.move_page(-1, 10),
                        _ => {}
                    }
                }
                DialogKeyResult::Handled
            }
            "backspace" => {
                if let Some(dd) = self
                    .controls
                    .get_mut(dd_idx)
                    .and_then(|c| c.dropdown.as_mut())
                    && dd.filters()
                {
                    dd.backspace_filter();
                }
                DialogKeyResult::Handled
            }
            _ => {
                let text = key_char
                    .filter(|s| !s.is_empty())
                    .or_else(|| (key.chars().count() == 1).then_some(key));
                if let Some(t) = text
                    && let Some(ch) = t.chars().next()
                    && !ch.is_control()
                    && let Some(dd) = self
                        .controls
                        .get_mut(dd_idx)
                        .and_then(|c| c.dropdown.as_mut())
                {
                    if dd.filters() {
                        dd.append_filter_str(t);
                    } else {
                        dd.typeahead_char(ch, 10);
                    }
                    return DialogKeyResult::Handled;
                }
                DialogKeyResult::Ignored
            }
        }
    }

    fn handle_enter(&mut self, ctrl_mod: bool, keypad: bool) -> DialogKeyResult {
        match self.focus {
            Some(DialogFocusTarget::Button(idx)) => {
                let pressed = if keypad { self.enter_button } else { idx };
                self.finish(pressed as i32);
                DialogKeyResult::Finished(pressed as i32)
            }
            Some(DialogFocusTarget::Control(idx))
                if self.controls[idx].spec.kind == "textbox" && !ctrl_mod && !keypad =>
            {
                let mut next = self.controls[idx].text.clone();
                next.push('\n');
                self.controls[idx].set_live_text(next);
                DialogKeyResult::Handled
            }
            _ => {
                let pressed = self.enter_button as i32;
                self.finish(pressed);
                DialogKeyResult::Finished(pressed)
            }
        }
    }

    fn handle_space(&mut self) -> DialogKeyResult {
        match self.focus {
            Some(DialogFocusTarget::Button(idx)) => {
                self.finish(idx as i32);
                DialogKeyResult::Finished(idx as i32)
            }
            Some(DialogFocusTarget::Control(idx)) => match self.controls[idx].spec.kind.as_str() {
                "checkbox" => {
                    self.controls[idx].checked = !self.controls[idx].checked;
                    DialogKeyResult::Handled
                }
                "dropdown" => {
                    self.open_dropdown_for(idx);
                    DialogKeyResult::Handled
                }
                "edit" | "alpha" | "textbox" => {
                    let mut t = self.controls[idx].text.clone();
                    t.push(' ');
                    self.controls[idx].set_live_text(t);
                    DialogKeyResult::Handled
                }
                _ => DialogKeyResult::Ignored,
            },
            _ => DialogKeyResult::Ignored,
        }
    }

    fn handle_text_input(&mut self, text: &str, ch: char) -> DialogKeyResult {
        match self.focus {
            Some(DialogFocusTarget::Control(idx)) => match self.controls[idx].spec.kind.as_str() {
                "edit" | "alpha" | "textbox" | "intedit" | "floatedit" => {
                    let mut next = self.controls[idx].text.clone();
                    next.push_str(text);
                    self.controls[idx].set_live_text(next);
                    DialogKeyResult::Handled
                }
                "dropdown" => {
                    let filters = self.controls[idx]
                        .dropdown
                        .as_ref()
                        .is_some_and(PopupDropdownState::filters);
                    if filters {
                        self.open_dropdown_for(idx);
                        if let Some(dd) = self.controls[idx].dropdown.as_mut() {
                            dd.set_filter(text);
                        }
                        DialogKeyResult::Handled
                    } else if let Some(dd) = self.controls[idx].dropdown.as_mut()
                        && dd.typeahead_char(ch, 10)
                    {
                        if let Some(h) = dd.highlighted() {
                            self.controls[idx].set_dropdown_index(h);
                        }
                        DialogKeyResult::Handled
                    } else {
                        DialogKeyResult::Ignored
                    }
                }
                _ => DialogKeyResult::Ignored,
            },
            Some(DialogFocusTarget::ColourText(idx)) => {
                let mut next = self.controls[idx].text.clone();
                next.push_str(text);
                self.controls[idx].set_live_text(next);
                DialogKeyResult::Handled
            }
            Some(DialogFocusTarget::Button(_))
            | Some(DialogFocusTarget::ColourSwatch(_))
            | None => DialogKeyResult::Ignored,
        }
    }

    fn trigger_mnemonic(&mut self, ch: char) -> DialogKeyResult {
        for (pos, &idx) in self.ordered_indices.iter().enumerate() {
            let kind = self.controls[idx].spec.kind.as_str();
            if kind != "label" && kind != "checkbox" {
                continue;
            }
            let parsed = parse_mnemonic_label(&self.controls[idx].spec.label);
            if parsed.mnemonic != Some(ch) {
                continue;
            }
            if kind == "checkbox" {
                self.controls[idx].checked = !self.controls[idx].checked;
                self.set_focus(DialogFocusTarget::Control(idx));
                return DialogKeyResult::Handled;
            }
            for &next_idx in &self.ordered_indices[pos + 1..] {
                match self.controls[next_idx].spec.kind.as_str() {
                    "label" => continue,
                    "color" | "coloralpha" => {
                        self.set_focus(DialogFocusTarget::ColourSwatch(next_idx));
                        return DialogKeyResult::Handled;
                    }
                    _ => {
                        self.set_focus(DialogFocusTarget::Control(next_idx));
                        return DialogKeyResult::Handled;
                    }
                }
            }
            return DialogKeyResult::Handled;
        }
        for (idx, label) in self.buttons.iter().enumerate() {
            if parse_mnemonic_label(label).mnemonic == Some(ch) {
                self.finish(idx as i32);
                return DialogKeyResult::Finished(idx as i32);
            }
        }
        DialogKeyResult::Ignored
    }
}

impl<S: SettingsStorage> ScriptDialogPresenter for ScriptDialogController<S> {
    fn present_dialog(
        &mut self,
        title: String,
        request: DialogRequest,
        reply: DialogReply,
        source: String,
        shown: DialogShownOptions,
    ) {
        self.present(title, request, reply, source, shown);
    }

    fn withdraw_dialog(&mut self) {
        self.withdraw();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptDialogViewEvent {
    Finished(DialogResult),
    Withdrawn,
}

/// GPUI view hosting a script dialog, floating `WindowKind::PopUp` dropdowns, and colour popovers.
pub struct ScriptDialogView {
    controller: ScriptDialogController<MemoryStorage>,
    i18n: Option<Entity<I18nEntity>>,
    focus_handle: FocusHandle,
    host_window: Option<AnyWindowHandle>,
    active_dropdown: Option<PopupDropdownHandle>,
    active_colour_popover: Option<ColourPopoverHandle>,
    _i18n_sub: Option<Subscription>,
    _window_closed_sub: Option<Subscription>,
}

impl EventEmitter<ScriptDialogViewEvent> for ScriptDialogView {}

impl Focusable for ScriptDialogView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ScriptDialogView {
    pub fn new(
        mut controller: ScriptDialogController<MemoryStorage>,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let i18n_sub = if let Some(ref entity) = i18n {
            controller.set_i18n_runtime(entity.read(cx).runtime());
            Some(cx.subscribe(entity, |this, entity, _: &LocaleChanged, cx| {
                this.controller.set_i18n_runtime(entity.read(cx).runtime());
                cx.notify();
            }))
        } else {
            None
        };
        cx.on_release(|this: &mut ScriptDialogView, cx| {
            this.close_active_popups(cx);
        })
        .detach();
        Self {
            controller,
            i18n,
            focus_handle: cx.focus_handle(),
            host_window: None,
            active_dropdown: None,
            active_colour_popover: None,
            _i18n_sub: i18n_sub,
            _window_closed_sub: None,
        }
    }

    fn set_window_closed_sub(&mut self, sub: Subscription) {
        self._window_closed_sub = Some(sub);
    }

    pub fn close_active_popups(&mut self, cx: &mut App) {
        if let Some(handle) = self.active_dropdown.take() {
            let _ = handle
                .window
                .update(cx, |_, window, _| window.remove_window());
        }
        if let Some(handle) = self.active_colour_popover.take() {
            let _ = handle
                .window
                .update(cx, |_, window, _| window.remove_window());
        }
        self.controller.open_dropdown_control = None;
        self.controller.open_colour_control = None;
    }

    pub fn controller(&self) -> &ScriptDialogController<MemoryStorage> {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut ScriptDialogController<MemoryStorage> {
        &mut self.controller
    }

    pub fn active_dropdown_layout(&self) -> Option<PopupDropdownLayout> {
        self.active_dropdown.as_ref().map(|h| h.layout)
    }

    pub fn active_dropdown_window_id(&self) -> Option<gpui::WindowId> {
        self.active_dropdown.as_ref().map(|h| h.window.window_id())
    }

    pub fn active_colour_popover_window_id(&self) -> Option<gpui::WindowId> {
        self.active_colour_popover
            .as_ref()
            .map(|h| h.window.window_id())
    }

    pub fn open_dropdown_popup(
        &mut self,
        control_index: usize,
        window_origin_screen: Point<Pixels>,
        screen: Bounds<Pixels>,
        initial_filter: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<PopupDropdownHandle, Arc<str>>>> {
        self.close_active_popups(cx);
        let ctrl = self.controller.control(control_index)?;
        let dd = ctrl.dropdown.as_ref()?;
        let cell = self.controller.layout().cell_in_viewport(control_index)?;
        let anchor = Bounds {
            origin: Point::new(px(DIALOG_PADDING + cell.0), px(DIALOG_PADDING + cell.1)),
            size: Size::new(px(cell.2), px(cell.3)),
        };
        let anchor_screen = Bounds {
            origin: Point::new(
                window_origin_screen.x + anchor.origin.x,
                window_origin_screen.y + anchor.origin.y,
            ),
            size: anchor.size,
        };
        let mut spec = PopupDropdownSpec::new(
            dd.items().to_vec(),
            dd.selected(),
            anchor_screen,
            screen,
            SharedString::from(if ctrl.spec.name.is_empty() {
                "dropdown".to_owned()
            } else {
                ctrl.spec.name.clone()
            }),
        );
        spec.host = self.host_window.map(|host| (host, anchor));
        spec.initial_filter = initial_filter;
        spec.i18n = self.i18n.clone();

        let weak = cx.weak_entity();
        self.controller.open_dropdown_control = Some(control_index);
        let task = open_popup_dropdown(
            spec,
            move |outcome, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.active_dropdown = None;
                    this.controller.open_dropdown_control = None;
                    match outcome {
                        PopupDropdownOutcome::Selected(idx) => {
                            if let Some(c) = this.controller.control_mut(control_index) {
                                c.set_dropdown_index(idx);
                            }
                            this.controller
                                .set_focus(DialogFocusTarget::Control(control_index));
                        }
                        PopupDropdownOutcome::Dismissed => {
                            this.controller
                                .set_focus(DialogFocusTarget::Control(control_index));
                        }
                        PopupDropdownOutcome::TabOut => {
                            this.controller
                                .set_focus(DialogFocusTarget::Control(control_index));
                            this.controller.tab_next(false);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
        Some(task)
    }

    pub fn attach_dropdown_handle(&mut self, handle: PopupDropdownHandle, cx: &mut App) {
        if let Some(prev) = self.active_dropdown.replace(handle) {
            let _ = prev
                .window
                .update(cx, |_, window, _| window.remove_window());
        }
    }

    pub fn open_colour_picker_popup(
        &mut self,
        control_index: usize,
        window_origin_screen: Point<Pixels>,
        screen: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<ColourPopoverHandle, Arc<str>>>> {
        self.close_active_popups(cx);
        let ctrl = self.controller.control(control_index)?;
        if !is_colour_kind(&ctrl.spec.kind) {
            return None;
        }
        let initial = ctrl.colour;
        let with_alpha = ctrl.spec.kind == "coloralpha";
        let cell = self.controller.layout().cell_in_viewport(control_index)?;
        let anchor_screen = Bounds {
            origin: Point::new(
                window_origin_screen.x + px(DIALOG_PADDING + cell.0),
                window_origin_screen.y + px(DIALOG_PADDING + cell.1),
            ),
            size: Size::new(px(28.0), px(cell.3)),
        };
        let label = SharedString::from(if ctrl.spec.name.is_empty() {
            "color".to_owned()
        } else {
            ctrl.spec.name.clone()
        });
        self.controller.open_colour_popover_for(control_index);
        let weak_preview = cx.weak_entity();
        let weak_finish = cx.weak_entity();
        let task = open_colour_popover(
            ColourPopoverSpec {
                initial,
                with_alpha,
                anchor_screen,
                screen,
                aria_label: label,
            },
            move |colour, cx| {
                let _ = weak_preview.update(cx, |this, cx| {
                    this.controller.preview_colour_popover(colour);
                    cx.notify();
                });
            },
            move |outcome, cx| {
                let _ = weak_finish.update(cx, |this, cx| {
                    this.active_colour_popover = None;
                    match outcome {
                        ColourPopoverOutcome::Committed(c) => {
                            this.controller.preview_colour_popover(c);
                            this.controller.commit_colour_popover();
                        }
                        ColourPopoverOutcome::Reverted(_) => {
                            this.controller.revert_colour_popover();
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
        Some(task)
    }

    pub fn attach_colour_popover_handle(&mut self, handle: ColourPopoverHandle, cx: &mut App) {
        if let Some(prev) = self.active_colour_popover.replace(handle) {
            let _ = prev
                .window
                .update(cx, |_, window, _| window.remove_window());
        }
    }

    pub fn handle_key_event(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let res = self.controller.handle_key(
            ks.key.as_str(),
            ks.key_char.as_deref(),
            ks.modifiers.control,
            ks.modifiers.alt,
            ks.modifiers.shift,
            false,
        );
        match res {
            DialogKeyResult::Finished(pressed) => {
                self.close_active_popups(cx);
                cx.emit(ScriptDialogViewEvent::Finished(
                    self.controller.current_result(pressed),
                ));
                window.remove_window();
            }
            DialogKeyResult::Handled => {
                cx.notify();
            }
            DialogKeyResult::Ignored => {}
        }
    }
}

impl Render for ScriptDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.host_window = Some(window.window_handle());
        let dir = self
            .i18n
            .as_ref()
            .map(|entity| entity.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        if let Some(ref entity) = self.i18n {
            self.controller.set_i18n_runtime(entity.read(cx).runtime());
        }
        if !self.controller.is_open() {
            return div().id("hikari-script-dialog-closed");
        }

        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.background());
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let danger = colour_to_rgba(roles.danger());
        let control_bg = colour_to_rgba(roles.control());

        let title = SharedString::from(self.controller.title().to_owned());
        let enter_btn = self.controller.enter_button();
        let focus = self.controller.focus();
        let alt_held = self.controller.alt_held();
        let screen_bounds = Bounds {
            origin: Point::new(px(0.0), px(0.0)),
            size: self.controller.screen,
        };
        let win_origin = window.bounds().origin;

        let mut root = div()
            .id("hikari-script-dialog")
            .track_focus(&self.focus_handle)
            .a11y_dialog(title, true, false)
            .size_full()
            .p(px(DIALOG_PADDING))
            .bg(bg)
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key_event(event, window, cx);
                cx.stop_propagation();
            }));

        if self.controller.has_notice() {
            let notice = SharedString::from(self.controller.notice().to_owned());
            root = root.child(
                div()
                    .id("automationDialogNotice")
                    .px(px(ThemeMetrics::SPACING[2]))
                    .py(px(ThemeMetrics::SPACING[1]))
                    .bg(raised)
                    .border_1()
                    .border_color(border)
                    .rounded(px(ThemeMetrics::RADIUS))
                    .text_color(muted)
                    .child(notice),
            );
        }

        let mut grid = div()
            .id("hikari-script-dialog-grid")
            .relative()
            .flex_1()
            .overflow_hidden()
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                let dy = f32::from(event.delta.pixel_delta(px(ThemeMetrics::CONTROL_HEIGHT)).y);
                if dy.abs() > f32::EPSILON {
                    this.controller.layout.scroll_vertical(-dy);
                    cx.notify();
                }
            }));

        for &idx in self.controller.ordered_control_indices() {
            let ctrl = &self.controller.controls()[idx];
            let Some((cx_pos, cy_pos, cw, ch)) = self.controller.layout().cell_in_viewport(idx)
            else {
                continue;
            };
            let differs = self.controller.differs(idx);
            let is_focused = focus.and_then(DialogFocusTarget::control_index) == Some(idx);
            let label_for_a11y = SharedString::from(if !ctrl.spec.label.is_empty() {
                parse_mnemonic_label(&ctrl.spec.label).plain
            } else {
                ctrl.spec.name.clone()
            });
            let border_col = if ctrl.bad || ctrl.out_of_range {
                danger
            } else if is_focused {
                accent
            } else {
                border
            };

            let mut cell = div()
                .id(("control", idx))
                .absolute()
                .left(px(cx_pos))
                .top(px(cy_pos))
                .w(px(cw))
                .h(px(ch))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(4.0));

            if differs {
                cell = cell.child(
                    div()
                        .id(("marker", idx))
                        .w(px(3.0))
                        .h_full()
                        .bg(accent)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.reset_control(idx);
                                cx.notify();
                            }),
                        ),
                );
            }

            let body = match ctrl.spec.kind.as_str() {
                "label" => {
                    let shown = SharedString::from(if alt_held {
                        format_mnemonic_display(&ctrl.spec.label, true)
                    } else {
                        parse_mnemonic_label(&ctrl.spec.label).plain
                    });
                    div()
                        .id(("control_label", idx))
                        .a11y_static_text(shown.clone())
                        .text_color(text)
                        .child(shown)
                }
                "checkbox" => {
                    let shown = SharedString::from(parse_mnemonic_label(&ctrl.spec.label).plain);
                    let checked = ctrl.checked;
                    div()
                        .id(("control_checkbox", idx))
                        .a11y_checkbox(shown.clone(), checked)
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .text_color(text)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.set_focus(DialogFocusTarget::Control(idx));
                                if let Some(c) = this.controller.control_mut(idx) {
                                    c.checked = !c.checked;
                                }
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .size(px(14.0))
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(if checked { accent } else { border_col })
                                .bg(if checked { accent } else { control_bg }),
                        )
                        .child(shown)
                }
                "dropdown" => {
                    let current = SharedString::from(ctrl.text.clone());
                    let expanded = self.controller.open_dropdown_control() == Some(idx);
                    div()
                        .id(("control_dropdown", idx))
                        .a11y_combobox(label_for_a11y, current.clone(), expanded)
                        .flex_1()
                        .h_full()
                        .px(px(ThemeMetrics::SPACING[1]))
                        .bg(control_bg)
                        .border_1()
                        .border_color(border_col)
                        .rounded(px(ThemeMetrics::RADIUS))
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .text_color(text)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.set_focus(DialogFocusTarget::Control(idx));
                                if let Some(task) = this.open_dropdown_popup(
                                    idx,
                                    win_origin,
                                    screen_bounds,
                                    None,
                                    cx,
                                ) {
                                    cx.spawn(async move |weak, cx| {
                                        if let Ok(handle) = task.await {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.attach_dropdown_handle(handle, cx);
                                                cx.notify();
                                            });
                                        }
                                    })
                                    .detach();
                                }
                            }),
                        )
                        .child(current)
                }
                "color" | "coloralpha" => {
                    let swatch = ctrl.colour.to_gpui_rgba();
                    let hex_text = SharedString::from(ctrl.text.clone());
                    div()
                        .id(("control_colour", idx))
                        .flex_1()
                        .h_full()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id(("colorPick", idx))
                                .a11y_button(label_for_a11y.clone())
                                .size(px(ThemeMetrics::CONTROL_HEIGHT))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .border_1()
                                .border_color(border_col)
                                .bg(swatch)
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                        this.controller
                                            .set_focus(DialogFocusTarget::ColourSwatch(idx));
                                        if let Some(task) = this.open_colour_picker_popup(
                                            idx,
                                            win_origin,
                                            screen_bounds,
                                            cx,
                                        ) {
                                            cx.spawn(async move |weak, cx| {
                                                if let Ok(handle) = task.await {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        this.attach_colour_popover_handle(
                                                            handle, cx,
                                                        );
                                                        cx.notify();
                                                    });
                                                }
                                            })
                                            .detach();
                                        }
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id(("colorText", idx))
                                .a11y_text_field(label_for_a11y, hex_text.clone(), false)
                                .flex_1()
                                .h_full()
                                .px(px(ThemeMetrics::SPACING[1]))
                                .bg(control_bg)
                                .border_1()
                                .border_color(border_col)
                                .rounded(px(ThemeMetrics::RADIUS))
                                .flex()
                                .items_center()
                                .text_color(text)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                        this.controller
                                            .set_focus(DialogFocusTarget::ColourText(idx));
                                        cx.notify();
                                    }),
                                )
                                .child(hex_text),
                        )
                }
                _ => {
                    let multiline = ctrl.spec.kind == "textbox";
                    let val = SharedString::from(ctrl.text.clone());
                    let numeric = is_numeric_kind(&ctrl.spec.kind);
                    let mut field = div()
                        .id(("control_input", idx))
                        .a11y_text_field(label_for_a11y, val.clone(), multiline)
                        .flex_1()
                        .h_full()
                        .px(px(ThemeMetrics::SPACING[1]))
                        .bg(control_bg)
                        .border_1()
                        .border_color(border_col)
                        .rounded(px(ThemeMetrics::RADIUS))
                        .flex()
                        .items_center()
                        .text_color(text)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.set_focus(DialogFocusTarget::Control(idx));
                                cx.notify();
                            }),
                        );
                    if numeric {
                        field = field.on_scroll(cx.listener(
                            move |this, event: &ScrollEvent, _window, cx| {
                                let dy = f32::from(
                                    event.delta.pixel_delta(px(ThemeMetrics::CONTROL_HEIGHT)).y,
                                );
                                let angle = if dy > 0.0 {
                                    WHEEL_NOTCH_UNITS
                                } else if dy < 0.0 {
                                    -WHEEL_NOTCH_UNITS
                                } else {
                                    0
                                };
                                if angle != 0 {
                                    this.controller.handle_wheel(idx, angle);
                                    cx.notify();
                                }
                            },
                        ));
                    }
                    field.child(val)
                }
            };

            grid = grid.child(cell.child(body));
        }

        root = root.child(grid);

        if self.controller.layout().hint_strip_visible {
            let hint = SharedString::from(self.controller.hint_text());
            root = root.child(
                div()
                    .id("automationHints")
                    .h(px(self.controller.layout().hint_strip_height))
                    .text_color(muted)
                    .child(hint),
            );
        }

        let mut footer = div()
            .id("hikari-script-dialog-footer")
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .gap(px(BUTTON_GAP));

        if self.controller.more_button_visible() {
            let more_label = SharedString::from(self.controller.more_button_label());
            footer = footer.child(
                div()
                    .id("automationDialogMore")
                    .a11y_button(more_label.clone())
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .px(px(ThemeMetrics::SPACING[2]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control_bg)
                    .text_color(text)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(more_label),
            );
        } else {
            footer = footer.child(div());
        }

        let mut btn_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(BUTTON_GAP));
        for (idx, raw_label) in self.controller.buttons().iter().enumerate() {
            let label = SharedString::from(parse_mnemonic_label(raw_label).plain);
            let is_primary = idx == enter_btn;
            let is_focused = focus == Some(DialogFocusTarget::Button(idx));
            let (btn_bg, btn_fg) = if is_primary {
                (accent, on_accent)
            } else {
                (control_bg, text)
            };
            btn_row = btn_row.child(
                div()
                    .id(("dialogButton", idx))
                    .a11y_button(label.clone())
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .px(px(ThemeMetrics::SPACING[2]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(btn_bg)
                    .border_1()
                    .border_color(if is_focused { accent } else { border })
                    .text_color(btn_fg)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.close_active_popups(cx);
                            if let Some(res) = this.controller.press_button(idx) {
                                cx.emit(ScriptDialogViewEvent::Finished(res));
                                window.remove_window();
                            }
                        }),
                    )
                    .child(label),
            );
        }

        root.child(footer.child(btn_row))
    }
}

pub struct ScriptDialogWindowHandle {
    pub window: WindowHandle<UiFontRoot>,
    pub view: Entity<ScriptDialogView>,
}

/// Opens a dedicated GPUI dialog window hosting `controller`.
pub fn open_script_dialog_window(
    controller: ScriptDialogController<MemoryStorage>,
    i18n: Option<Entity<I18nEntity>>,
    cx: &mut App,
) -> Task<Result<ScriptDialogWindowHandle, Arc<str>>> {
    let layout = controller.layout().clone();
    let title = SharedString::from(controller.title().to_owned());
    let bounds = Bounds {
        origin: Point::new(px(80.0), px(80.0)),
        size: Size::new(px(layout.window_width), px(layout.window_height)),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: WindowKind::Floating,
        is_movable: true,
        is_resizable: true,
        ..Default::default()
    };

    let view_slot: Arc<Mutex<Option<Entity<ScriptDialogView>>>> = Arc::new(Mutex::new(None));
    let view_slot_init = Arc::clone(&view_slot);

    let opening = open_hikari_window(cx, options, move |window, cx| {
        let entity = cx.new(|cx| ScriptDialogView::new(controller, i18n, cx));
        let focus = entity.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        let target_window_id = window.window_handle().window_id();
        let weak_closed = entity.downgrade();
        let closed_sub = cx.on_window_closed(move |cx, closed_id| {
            if closed_id == target_window_id {
                let _ = weak_closed.update(cx, |this: &mut ScriptDialogView, cx| {
                    this.close_active_popups(cx);
                    if let Some(res) = this.controller.close_without_button() {
                        cx.emit(ScriptDialogViewEvent::Finished(res));
                    }
                });
            }
        });
        entity.update(cx, |this, _| this.set_window_closed_sub(closed_sub));
        let weak = entity.downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.close_active_popups(cx);
                if let Some(res) = this.controller.close_without_button() {
                    cx.emit(ScriptDialogViewEvent::Finished(res));
                }
            });
            true
        });
        *view_slot_init.lock().unwrap_or_else(|e| e.into_inner()) = Some(entity.clone());
        entity
    });

    cx.spawn(async move |_cx| {
        let window = opening
            .await
            .map_err(|err| Arc::<str>::from(format!("{err:#}")))?;
        let view = view_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or_else(|| Arc::<str>::from("script dialog view missing"))?;
        Ok(ScriptDialogWindowHandle { window, view })
    })
}

pub fn tier_from_opt_text(text: &str) -> Option<Tier> {
    if text.is_empty() {
        None
    } else {
        tier_from_text(text)
    }
}
