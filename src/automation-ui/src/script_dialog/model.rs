use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;

use gpui::App;
pub use hikari_automation::DialogReply;
use hikari_i18n::{FluentArgs, I18n, Pseudo};
use hikari_lua_protocol::{
    DialogControl, DialogRequest, DialogResult, DialogValue, DialogValueType, dialog_value_type,
    initial_dialog_result,
};
use hikari_settings::{ClashChoice, Tier, TieredName};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::colour::{
    ScriptColour, format_colour_field, format_legacy_colour, parse_colour_input,
    parse_legacy_colour,
};
use crate::dialog_memory::{
    NamedDialogValues, ScriptDialogMemory, accepted_dialog_value, dialog_geometry_id,
    dialog_value_of, named_dialog_values,
};

pub const GRID_MAX_CELLS: i32 = 256;
const WHEEL_NOTCH_UNITS: f32 = 120.0;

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

pub(crate) fn sync_active_i18n(language: &str, pseudo: Pseudo) {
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

pub(crate) fn tr(id: &str) -> String {
    with_i18n(|i18n| i18n.get(id).into_owned())
}

pub(crate) fn tr_count(id: &str, count: usize) -> String {
    with_i18n(|i18n| {
        let mut args = FluentArgs::new();
        args.set("count", count);
        i18n.format(id, &args)
    })
}

pub(crate) fn tr_1(id: &str, arg1: &str) -> String {
    with_i18n(|i18n| {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        i18n.format(id, &args)
    })
}

pub(crate) fn tr_2(id: &str, arg1: &str, arg2: &str) -> String {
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
    pub mnemonic_range: Option<Range<usize>>,
}

/// Parses an Aegisub `&` mnemonic label where `&&` is a literal `&`.
pub fn parse_mnemonic_label(raw: &str) -> ParsedMnemonicLabel {
    let mut plain = String::with_capacity(raw.len());
    let mut mnemonic = None;
    let mut mnemonic_start = None;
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
                    mnemonic_start = Some(plain.len());
                }
                plain.push(next);
            }
        } else {
            plain.push(ch);
        }
    }
    let mnemonic_range = mnemonic_start.and_then(|start| {
        plain
            .grapheme_indices(true)
            .find(|&(idx, cluster)| idx <= start && start < idx + cluster.len())
            .map(|(idx, cluster)| idx..idx + cluster.len())
    });
    ParsedMnemonicLabel {
        plain,
        mnemonic,
        mnemonic_range,
    }
}

/// `value` as JavaScript's `String(value)` wrote it, which is how qt-final showed numbers.
pub fn format_float_shortest(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0".to_owned();
    }
    let size = value.abs();
    if size >= 1e21 {
        format!("{value:e}").replace('e', "e+")
    } else if size < 1e-6 {
        format!("{value:e}")
    } else {
        format!("{value}")
    }
}

fn parse_decimal(text: &str) -> Option<f64> {
    let normalized = text.trim().replacen(',', ".", 1);
    if !normalized
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-' | b'e' | b'E'))
    {
        return None;
    }
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn decimals(value: f64) -> Option<usize> {
    let text = format_float_shortest(value);
    if text.contains('e') {
        return None;
    }
    Some(text.split_once('.').map_or(0, |(_, frac)| frac.len()))
}

#[derive(Debug, Clone, Default, PartialEq)]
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
    pub selected: Option<usize>,
    pub bad: bool,
    wheel_rest: f32,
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
        let mut int_value = control.int_value;
        let mut number_value = control.number;
        let mut checked = control.checked;
        match initial {
            DialogValue::Text(s) => text = s.clone(),
            DialogValue::Integer(i) => int_value = *i,
            DialogValue::Number(d) => number_value = *d,
            DialogValue::Boolean(b) => checked = *b,
            DialogValue::None => {}
        }
        let int_value = int_value.max(control.int_min).min(control.int_max);
        let number_value = number_value.max(control.number_min).min(control.number_max);

        let colour = if is_colour_kind(&spec.kind) {
            parse_legacy_colour(&text)
        } else {
            ScriptColour::default()
        };

        let selected = (spec.kind == "dropdown")
            .then(|| spec.items.iter().position(|item| item == &text))
            .flatten();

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
            selected,
            bad: false,
            wheel_rest: 0.0,
        }
    }

    fn is_int(&self) -> bool {
        self.spec.kind == "intedit"
    }

    fn bounds(&self) -> (f64, f64) {
        if self.is_int() {
            (f64::from(self.spec.int_min), f64::from(self.spec.int_max))
        } else {
            (self.spec.number_min, self.spec.number_max)
        }
    }

    fn limits(&self) -> (Option<f64>, Option<f64>) {
        let (low, high) = self.bounds();
        let (lowest, highest) = if self.is_int() {
            (f64::from(i32::MIN), f64::from(i32::MAX))
        } else {
            (f64::MIN, f64::MAX)
        };
        (
            (low > lowest).then_some(low),
            (high < highest).then_some(high),
        )
    }

    /// How far one step goes; `None` for a float without a step, which only takes typed values.
    pub fn step(&self) -> Option<f64> {
        if self.is_int() {
            Some(1.0)
        } else {
            (self.spec.kind == "floatedit" && self.spec.step > 0.0).then_some(self.spec.step)
        }
    }

    fn typed(&self) -> Option<f64> {
        let value = parse_decimal(&self.text)?;
        Some(if self.is_int() { value.trunc() } else { value })
    }

    fn number(&self) -> f64 {
        if self.is_int() {
            f64::from(self.int_value)
        } else {
            self.number_value
        }
    }

    fn clamped(&self, value: f64) -> f64 {
        let (low, high) = self.bounds();
        value.max(low).min(high)
    }

    fn set_number(&mut self, value: f64) {
        let value = self.clamped(value);
        if self.is_int() {
            self.int_value = value as i32;
        } else {
            self.number_value = value;
        }
        self.text = format_float_shortest(value);
        self.bad = false;
    }

    pub fn range_text(&self) -> String {
        if !is_numeric_kind(&self.spec.kind) {
            return String::new();
        }
        let shown = format_float_shortest;
        match self.limits() {
            (Some(low), Some(high)) => match self.step().filter(|_| !self.is_int()) {
                Some(step) => tr_3(
                    "automation-to-in-steps-of",
                    &shown(low),
                    &shown(high),
                    &shown(step),
                ),
                None => tr_2("automation-to", &shown(low), &shown(high)),
            },
            (Some(low), None) => tr_1("automation-at-least", &shown(low)),
            (None, Some(high)) => tr_1("automation-at-most", &shown(high)),
            (None, None) => String::new(),
        }
    }

    pub fn placeholder_text(&self) -> String {
        self.range_text().replacen(" to ", " – ", 1)
    }

    /// What leaving the field will do to text that isn't a value in range.
    pub fn overflow_text(&self) -> String {
        if !is_numeric_kind(&self.spec.kind) || self.text.trim().is_empty() {
            return String::new();
        }
        let becomes = match self.typed() {
            None => self.number(),
            Some(typed) if self.bad => self.clamped(typed),
            Some(typed) if self.is_int() && self.text.contains(['.', ',', 'e', 'E']) => typed,
            Some(_) => return String::new(),
        };
        tr_2(
            "automation-becomes-when-you-leave-the",
            &self.text,
            &format_float_shortest(becomes),
        )
    }

    fn strip_parts(&self, overflow: String) -> String {
        let mut parts = vec![self.spec.hint.clone()];
        if is_numeric_kind(&self.spec.kind) {
            let range = self.range_text();
            if !range.is_empty() {
                parts.push(format!("{range}."));
            }
            parts.push(overflow);
        }
        parts.retain(|part| !part.is_empty());
        parts.join(" ")
    }

    pub fn strip_text(&self) -> String {
        self.strip_parts(self.overflow_text())
    }

    pub fn longest_strip_text(&self) -> String {
        let (low, high) = self.limits();
        let sample = format_float_shortest(high.or(low).unwrap_or_else(|| self.number()));
        self.strip_parts(tr_2(
            "automation-becomes-when-you-leave-the",
            &sample,
            &sample,
        ))
    }

    pub fn set_live_text(&mut self, text: String) {
        self.text = text;
        if is_numeric_kind(&self.spec.kind) {
            self.bad = match self.typed() {
                Some(typed) => self.clamped(typed) != typed,
                None => !self.text.trim().is_empty(),
            };
        } else if is_colour_kind(&self.spec.kind) {
            let parsed = parse_colour_input(&self.text, self.spec.kind == "coloralpha");
            self.bad = parsed.is_none();
            self.colour = parsed.unwrap_or(self.colour);
        }
    }

    pub fn commit(&mut self) {
        if is_numeric_kind(&self.spec.kind) {
            self.set_number(self.typed().unwrap_or_else(|| self.number()));
        } else if is_colour_kind(&self.spec.kind) {
            self.set_colour(self.colour);
        }
    }

    pub fn step_number(&mut self, steps: i32) {
        let Some(step) = self.step() else {
            return;
        };
        let from = self
            .typed()
            .map_or_else(|| self.number(), |typed| self.clamped(typed));
        let next = from + f64::from(steps) * step;
        let next = match (decimals(from), decimals(step)) {
            (Some(a), Some(b)) => format!("{next:.*}", a.max(b)).parse().unwrap_or(next),
            _ => next,
        };
        self.set_number(next);
    }

    /// Precision wheels and touchpads send parts of a 120-unit notch.
    pub fn apply_wheel(&mut self, units: f32) {
        self.wheel_rest += units;
        let notches = (self.wheel_rest / WHEEL_NOTCH_UNITS).trunc();
        self.wheel_rest -= notches * WHEEL_NOTCH_UNITS;
        if notches != 0.0 {
            self.step_number(notches as i32);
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

    pub fn select(&mut self, index: usize) {
        if let Some(item) = self.spec.items.get(index) {
            self.text = item.clone();
            self.selected = Some(index);
        }
    }

    pub fn read_value(&self) -> DialogValue {
        match dialog_value_type(&self.spec.kind) {
            DialogValueType::None => DialogValue::None,
            DialogValueType::Text if is_colour_kind(&self.spec.kind) => DialogValue::Text(
                format_legacy_colour(self.colour, self.spec.kind == "coloralpha"),
            ),
            DialogValueType::Text => DialogValue::Text(self.text.clone()),
            DialogValueType::Integer => {
                let typed = self.typed().unwrap_or_else(|| self.number());
                DialogValue::Integer(self.clamped(typed) as i32)
            }
            DialogValueType::Number => {
                let typed = self.typed().unwrap_or_else(|| self.number());
                DialogValue::Number(self.clamped(typed))
            }
            DialogValueType::Boolean => DialogValue::Boolean(self.checked),
        }
    }

    pub fn write_value(&mut self, value: &DialogValue) {
        match value {
            DialogValue::Text(text) if is_colour_kind(&self.spec.kind) => {
                self.set_colour(parse_legacy_colour(text));
            }
            DialogValue::Text(text) => {
                self.text = text.clone();
                self.selected = self.spec.items.iter().position(|item| item == text);
            }
            DialogValue::Integer(value) => self.set_number(f64::from(*value)),
            DialogValue::Number(value) => self.set_number(*value),
            DialogValue::Boolean(checked) => self.checked = *checked,
            DialogValue::None => {}
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DialogShownOptions {
    pub values: Option<DialogResult>,
    pub memory_key: String,
    pub notice: String,
}

/// What Alt and a letter does in a script dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MnemonicTarget {
    Toggle(usize),
    Focus(usize),
    Press(usize),
}

/// An `aegisub.dialog.display` dialog: its values, presets and answer, without a window.
#[derive(Default)]
pub struct ScriptDialogController {
    open: bool,
    title: String,
    request: DialogRequest,
    script_initial: DialogResult,
    controls: Vec<ControlState>,
    ordered_indices: Vec<usize>,
    buttons: Vec<String>,
    enter_button: usize,
    dialog_id: String,
    memory_key: String,
    notice: String,
    memory: Option<ScriptDialogMemory>,
    reply: Option<DialogReply>,
    i18n_language: String,
    i18n_pseudo: Pseudo,
}

impl ScriptDialogController {
    pub fn new() -> Self {
        let (i18n_language, i18n_pseudo) =
            with_i18n(|i18n| (i18n.language().to_owned(), i18n.pseudo()));
        Self {
            i18n_language,
            i18n_pseudo,
            ..Self::default()
        }
    }

    pub fn sync_i18n(&self) {
        sync_active_i18n(&self.i18n_language, self.i18n_pseudo);
    }

    pub fn set_i18n_runtime(&mut self, i18n: &I18n) {
        self.i18n_language = i18n.language().to_owned();
        self.i18n_pseudo = i18n.pseudo();
        self.sync_i18n();
        if self.open && self.request.buttons.is_empty() {
            self.buttons = vec![tr("automation-ok"), tr("automation-cancel")];
        }
    }

    pub fn set_memory(&mut self, memory: Option<ScriptDialogMemory>) {
        self.memory = memory;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn controls(&self) -> &[ControlState] {
        &self.controls
    }

    pub fn control_mut(&mut self, index: usize) -> Option<&mut ControlState> {
        self.controls.get_mut(index)
    }

    /// Control indices from top to bottom, then left to right: the Tab order.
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

    pub fn remembers(&self) -> bool {
        self.memory.is_some() && !self.memory_key.is_empty()
    }

    pub fn has_project(&self) -> bool {
        self.memory
            .as_ref()
            .is_some_and(ScriptDialogMemory::has_project)
    }

    pub fn present(
        &mut self,
        title: impl Into<String>,
        request: DialogRequest,
        reply: DialogReply,
        source: impl Into<String>,
        shown: DialogShownOptions,
    ) {
        self.title = title.into();
        self.memory_key = shown.memory_key;
        self.notice = shown.notice;
        self.script_initial = initial_dialog_result(&request);
        let mut effective = self.script_initial.clone();
        if let Some(prefill) = shown.values {
            for ((control, value), slot) in request
                .controls
                .iter()
                .zip(&prefill.values)
                .zip(&mut effective.values)
            {
                if let Some(coerced) = dialog_value_of(control, value) {
                    *slot = coerced;
                }
            }
        }

        self.controls = request
            .controls
            .iter()
            .zip(&effective.values)
            .enumerate()
            .map(|(i, (control, value))| ControlState::from_control(i, control, value))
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
        self.enter_button = request
            .button_ids
            .iter()
            .take(request.buttons.len())
            .rposition(|id| matches!(id.as_str(), "ok" | "yes" | "save"))
            .unwrap_or(0);
        self.dialog_id = dialog_geometry_id(&source.into(), &request);
        self.request = request;
        self.reply = Some(reply);
        self.open = true;
    }

    pub fn withdraw(&mut self) {
        self.open = false;
        self.reply = None;
    }

    pub fn current_result(&self, pressed: i32) -> DialogResult {
        let known = usize::try_from(pressed).is_ok_and(|index| index < self.buttons.len());
        DialogResult {
            pressed: if known { pressed } else { -1 },
            values: self.controls.iter().map(ControlState::read_value).collect(),
        }
    }

    pub fn finish(&mut self, pressed: i32) -> Option<DialogResult> {
        if !self.open {
            return None;
        }
        self.open = false;
        let result = self.current_result(pressed);
        if let Some(reply) = self.reply.take() {
            reply(result.clone());
        }
        Some(result)
    }

    /// The name of a control: the nearest label to its left in the same row, else its own label or name.
    pub fn name_for(&self, index: usize) -> String {
        let spec = &self.controls[index].spec;
        let label = self
            .controls
            .iter()
            .map(|c| &c.spec)
            .filter(|c| c.kind == "label" && c.y == spec.y && c.x + c.width <= spec.x)
            .rev()
            .max_by_key(|c| c.x)
            .map(|c| parse_mnemonic_label(&c.label).plain)
            .unwrap_or_default();
        let label = label.trim();
        let label = label.strip_suffix(':').unwrap_or(label);
        if !label.is_empty() {
            label.to_owned()
        } else if spec.kind == "checkbox" {
            parse_mnemonic_label(&spec.label).plain
        } else {
            spec.name.clone()
        }
    }

    pub fn mnemonic_target(&self, letter: char) -> Option<MnemonicTarget> {
        let letter = letter.to_lowercase().next();
        for (position, &index) in self.ordered_indices.iter().enumerate() {
            let spec = &self.controls[index].spec;
            if !matches!(spec.kind.as_str(), "label" | "checkbox")
                || letter.is_none()
                || parse_mnemonic_label(&spec.label).mnemonic != letter
            {
                continue;
            }
            if spec.kind == "checkbox" {
                return Some(MnemonicTarget::Toggle(index));
            }
            return self.ordered_indices[position + 1..]
                .iter()
                .find(|&&next| self.controls[next].spec.kind != "label")
                .map(|&next| MnemonicTarget::Focus(next));
        }
        self.buttons
            .iter()
            .position(|label| parse_mnemonic_label(label).mnemonic == letter)
            .filter(|_| letter.is_some())
            .map(MnemonicTarget::Press)
    }

    fn script_state(&self, index: usize) -> ControlState {
        ControlState::from_control(
            index,
            &self.request.controls[index],
            &self.script_initial.values[index],
        )
    }

    pub fn differs(&self, index: usize) -> bool {
        self.controls[index].read_value() != self.script_state(index).read_value()
    }

    pub fn script_value_text(&self, index: usize) -> String {
        match self.script_state(index).read_value() {
            DialogValue::Text(s) if s.is_empty() => tr("automation-empty-value"),
            DialogValue::Text(s) => s,
            DialogValue::Integer(i) => i.to_string(),
            DialogValue::Number(d) => format_float_shortest(d),
            DialogValue::Boolean(true) => tr("automation-ticked"),
            DialogValue::Boolean(false) => tr("automation-not-ticked"),
            DialogValue::None => String::new(),
        }
    }

    pub fn accessible_description(&self, index: usize) -> String {
        let hint = &self.controls[index].spec.hint;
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
        if let (Some(control), Some(value)) = (
            self.controls.get_mut(index),
            self.script_initial.values.get(index),
        ) {
            control.write_value(value);
        }
    }

    pub fn reset_all_to_script(&mut self) {
        for index in 0..self.controls.len() {
            self.reset_control(index);
        }
    }

    fn remembering(&self) -> Option<&ScriptDialogMemory> {
        self.memory.as_ref().filter(|_| self.remembers())
    }

    pub fn has_last_used(&self) -> bool {
        self.remembering()
            .is_some_and(|m| m.last_answer(&self.memory_key).is_some())
    }

    pub fn preset_rows(&self) -> Vec<TieredName> {
        self.remembering()
            .map(|m| m.preset_rows(&self.memory_key))
            .unwrap_or_default()
    }

    fn fill(&mut self, values: &NamedDialogValues) {
        for (control, state) in self.request.controls.iter().zip(&mut self.controls) {
            if !control.name.is_empty()
                && let Some(value) = values.get(&control.name)
                && let Some(accepted) = accepted_dialog_value(control, value)
            {
                state.write_value(&accepted);
            }
        }
    }

    pub fn fill_last_used(&mut self) {
        let last = self
            .remembering()
            .and_then(|m| m.last_answer(&self.memory_key));
        if let Some(last) = last {
            self.fill(&last.answered);
        }
    }

    pub fn fill_preset(&mut self, name: &str, tier: Tier) {
        let preset = self
            .remembering()
            .and_then(|m| m.preset(&self.memory_key, name, Some(tier)));
        if let Some(values) = preset {
            self.fill(&values);
        }
    }

    fn change_memory<R>(
        &mut self,
        cx: &mut App,
        change: impl FnOnce(&mut ScriptDialogMemory, &str) -> R,
    ) -> Option<R> {
        if !self.remembers() {
            return None;
        }
        let key = self.memory_key.clone();
        let memory = self.memory.as_mut()?;
        Some(memory.update_live(cx, |memory| change(memory, &key)))
    }

    pub fn save_preset(&mut self, name: &str, tier: Tier, cx: &mut App) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let values = named_dialog_values(&self.request, &self.current_result(-1));
        self.change_memory(cx, |memory, key| {
            memory.save_preset(key, name, &values, tier);
        });
    }

    pub fn delete_preset(&mut self, name: &str, tier: Tier, cx: &mut App) {
        self.change_memory(cx, |memory, key| {
            memory.delete_preset(key, name, Some(tier));
        });
    }

    /// The free name suggested when the other place already has a preset called `name`.
    pub fn preset_clash(&self, name: &str, from: Tier) -> Option<String> {
        self.remembering()?
            .preset_clash(&self.memory_key, name, from)
    }

    pub fn send_preset(
        &mut self,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
        move_item: bool,
        cx: &mut App,
    ) {
        self.change_memory(cx, |memory, key| {
            memory.send_preset(key, name, from, choice, move_item)
        });
    }

    pub fn save_tier(&self) -> Tier {
        self.memory
            .as_ref()
            .map_or(Tier::Mine, ScriptDialogMemory::preferred_save_tier)
    }

    pub fn set_save_tier(&mut self, tier: Tier, cx: &mut App) {
        self.change_memory(cx, |memory, _| memory.set_preferred_save_tier(tier));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(kind: &str, low: f64, high: f64, step: f64, value: f64) -> ControlState {
        let control = DialogControl {
            kind: kind.into(),
            int_min: low as i32,
            int_max: high as i32,
            number_min: low,
            number_max: high,
            step,
            ..Default::default()
        };
        let value = if kind == "intedit" {
            DialogValue::Integer(value as i32)
        } else {
            DialogValue::Number(value)
        };
        ControlState::from_control(0, &control, &value)
    }

    #[test]
    fn typed_numbers_become_what_the_qt_app_sent() {
        let cases = [
            ("intedit", "12.9", 12.0, false),
            ("intedit", "250", 100.0, true),
            ("intedit", "-1e9", 0.0, true),
            ("intedit", "0x10", 5.0, true),
            ("intedit", "", 5.0, false),
            ("floatedit", " 1,25 ", 1.25, false),
            ("floatedit", "inf", 5.0, true),
            ("floatedit", ".5", 0.5, false),
        ];
        for (kind, text, sent, bad) in cases {
            let mut control = number(kind, 0.0, 100.0, 0.25, 5.0);
            control.set_live_text(text.into());
            let expected = if kind == "intedit" {
                DialogValue::Integer(sent as i32)
            } else {
                DialogValue::Number(sent)
            };
            assert_eq!(
                (control.read_value(), control.bad),
                (expected, bad),
                "{text}"
            );
        }
    }

    #[test]
    fn steps_keep_the_typed_digits_and_stay_in_range() {
        let mut control = number("floatedit", 0.0, 2.0, 0.1, 1.2);
        control.step_number(1);
        assert_eq!(control.text, "1.3");
        control.set_live_text("1.25".into());
        control.step_number(-1);
        assert_eq!(control.text, "1.15");
        control.apply_wheel(-60.0);
        assert_eq!(control.text, "1.15");
        control.apply_wheel(-60.0);
        assert_eq!(control.text, "1.05");
        control.step_number(10);
        assert_eq!(control.text, "2");
    }

    #[test]
    fn alt_letters_reach_the_control_after_a_label_then_the_buttons() {
        let control = |kind: &str, label: &str, x: i32| DialogControl {
            kind: kind.into(),
            label: label.into(),
            x,
            width: 1,
            height: 1,
            ..Default::default()
        };
        let mut dialog = ScriptDialogController::new();
        dialog.present(
            "t",
            DialogRequest {
                controls: vec![
                    control("edit", "", 2),
                    control("label", "R&&D &Name:", 0),
                    control("checkbox", "&Keep", 3),
                ],
                buttons: vec!["&Go".into(), "&Name".into()],
                ..Default::default()
            },
            Box::new(|_| {}),
            "",
            DialogShownOptions::default(),
        );
        assert_eq!(dialog.mnemonic_target('N'), Some(MnemonicTarget::Focus(0)));
        assert_eq!(dialog.mnemonic_target('k'), Some(MnemonicTarget::Toggle(2)));
        assert_eq!(dialog.mnemonic_target('g'), Some(MnemonicTarget::Press(0)));
        assert_eq!(dialog.mnemonic_target('d'), None);
        assert_eq!(dialog.name_for(0), "R&D Name");
    }

    #[test]
    fn mnemonic_label_range_spans_full_grapheme_cluster() {
        let cases = [
            ("&บันทึก", "บันทึก", Some('บ'), Some("บั")),
            ("บันทึก&ทั้งหมด", "บันทึกทั้งหมด", Some('ท'), Some("ทั้")),
            ("&ส่งออกเป็น…", "ส่งออกเป็น…", Some('ส'), Some("ส่")),
            ("&ปิดแท็บ", "ปิดแท็บ", Some('ป'), Some("ปิ")),
            ("ปิดหน้า&ต่าง", "ปิดหน้าต่าง", Some('ต'), Some("ต่")),
            ("&คำ", "คำ", Some('ค'), Some("คำ")),
            ("บ&ันทึก", "บันทึก", Some('\u{0E31}'), Some("บั")),
            ("&திருத்து", "திருத்து", Some('த'), Some("தி")),
            ("&தமிழ்", "தமிழ்", Some('த'), Some("த")),
            (
                "&e\u{0301}dit",
                "e\u{0301}dit",
                Some('e'),
                Some("e\u{0301}"),
            ),
            ("Save &as…", "Save as…", Some('a'), Some("a")),
            (
                "Search && &Replace",
                "Search & Replace",
                Some('r'),
                Some("R"),
            ),
            ("Trail&", "Trail&", None, None),
        ];
        for (raw, expected_plain, expected_key, expected_slice) in cases {
            let parsed = parse_mnemonic_label(raw);
            assert_eq!(parsed.plain, expected_plain, "raw={raw:?}");
            assert_eq!(parsed.mnemonic, expected_key, "raw={raw:?}");
            let slice = parsed.mnemonic_range.map(|range| &parsed.plain[range]);
            assert_eq!(slice, expected_slice, "raw={raw:?}");
        }
    }
}
