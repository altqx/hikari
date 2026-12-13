use hikari_i18n::{FluentArgs, I18n};
use serde_json::Value;

use crate::controller::{FormFieldRow, FormModel, InspectorModel, NodeEffectsController};
use crate::with_bundled_i18n;

pub const FIELD_CONTROL_HEIGHT: f32 = 24.0;
pub const MAX_INSPECTOR_LABEL_WIDTH: f32 = 125.0;
pub const INSPECTOR_PADDING: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldControlKind {
    SliderWithNumber,
    SegmentedChoices,
    ChoiceList,
    NumberScrub,
    Checkbox,
    Colour,
    PointWithPick,
    Fade7,
    TagList,
    CodeEditor,
    Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedFieldLayout {
    pub name: String,
    pub display_label: String,
    pub port_badge: Option<String>,
    pub label_truncated: bool,
    pub control: FieldControlKind,
    pub control_height: f32,
    pub control_right_x: f32,
    pub range_visible: bool,
    pub range_text: String,
    pub show_new_seed: bool,
    pub trust_notice: Option<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedInspectorLayout {
    pub header_title: String,
    pub label_width: f32,
    pub show_selection_actions: bool,
    pub show_values_section: bool,
    pub fields: Vec<ComputedFieldLayout>,
    pub output_labels: Vec<(String, bool)>,
    pub value_labels: Vec<(String, bool)>,
}

pub fn display_field_label(row: &FormFieldRow) -> String {
    let raw = row.label.as_deref().unwrap_or(&row.name);
    let spaced = raw.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => {
            let mut out = first.to_uppercase().to_string();
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

pub fn classify_field_control(
    node_type: &str,
    row: &FormFieldRow,
    available_control_width: f32,
) -> FieldControlKind {
    if row.code {
        return FieldControlKind::CodeEditor;
    }
    match row.kind.as_str() {
        "Bool" => FieldControlKind::Checkbox,
        "Colour" => FieldControlKind::Colour,
        "Point" => FieldControlKind::PointWithPick,
        "Fade7" => FieldControlKind::Fade7,
        "TagList" => FieldControlKind::TagList,
        "Choice" | "Style" | "Font" => {
            if row.name == "scope" {
                return FieldControlKind::ChoiceList;
            }
            let has_groups = row.choice_items.iter().any(|c| c.group.is_some());
            if has_groups || row.choices.len() > 4 || row.choices.is_empty() {
                return FieldControlKind::ChoiceList;
            }
            let needed: f32 = row
                .choice_items
                .iter()
                .map(|c| (c.label.chars().count() as f32) * 7.5 + 16.0)
                .sum();
            if needed <= available_control_width {
                FieldControlKind::SegmentedChoices
            } else {
                FieldControlKind::ChoiceList
            }
        }
        "Number" | "Integer" | "Alpha" | "Time" => {
            if row.minimum == Some(0.0) && row.maximum == Some(1.0) && row.kind == "Number" {
                FieldControlKind::SliderWithNumber
            } else {
                FieldControlKind::NumberScrub
            }
        }
        _ => {
            if node_type == "tags.tag" && row.name == "tag" {
                FieldControlKind::ChoiceList
            } else {
                FieldControlKind::Text
            }
        }
    }
}

pub fn compute_inspector_layout(
    form: &FormModel,
    inspector: Option<&InspectorModel>,
    panel_width: f32,
    trusted: bool,
) -> ComputedInspectorLayout {
    with_bundled_i18n(|i18n| {
        compute_inspector_layout_i18n(form, inspector, panel_width, trusted, i18n)
    })
}

pub fn compute_inspector_layout_i18n(
    form: &FormModel,
    inspector: Option<&InspectorModel>,
    panel_width: f32,
    trusted: bool,
    i18n: &I18n,
) -> ComputedInspectorLayout {
    let header_title = if form.count > 1 && form.one_type {
        let mut args = FluentArgs::new();
        args.set("count", form.count);
        args.set("arg1", form.title.as_str());
        i18n.format("node-effects-nodes-927e4992", &args)
    } else if form.count > 1 {
        let mut args = FluentArgs::new();
        args.set("count", form.count);
        i18n.format("node-effects-nodes-c6df613e", &args)
    } else {
        form.title.clone()
    };

    let char_w = 6.5_f32;
    let mut max_label_w = 64.0_f32;
    for f in &form.fields {
        let lbl = display_field_label(f);
        max_label_w = max_label_w.max((lbl.chars().count() as f32) * char_w + 14.0);
    }
    if let Some(insp) = inspector {
        for (name, _) in &insp.outputs {
            max_label_w = max_label_w.max((name.chars().count() as f32) * char_w + 10.0);
        }
        for (name, _) in &insp.values {
            max_label_w = max_label_w.max((name.chars().count() as f32) * char_w + 10.0);
        }
    }
    let label_width = max_label_w.min(MAX_INSPECTOR_LABEL_WIDTH);
    let control_x = INSPECTOR_PADDING + label_width + 8.0;
    let control_right_x = (panel_width - INSPECTOR_PADDING).max(control_x + 60.0);
    let available_control_width = (control_right_x - control_x).max(60.0);

    let mut fields = Vec::with_capacity(form.fields.len());
    for f in &form.fields {
        let display_label = display_field_label(f);
        let label_truncated = ((display_label.chars().count() as f32) * char_w) > label_width;
        let port_badge = f.label.as_ref().map(|_| f.name.clone());
        let control = classify_field_control(&form.node_type, f, available_control_width);
        let range_text = f.suffix.clone().unwrap_or_else(|| f.range.clone());
        let range_visible = f.problem.is_none() && !range_text.is_empty();
        let trust_notice = if !trusted
            && ((form.node_type == "tags.move" && f.name == "path_expression")
                || (form.node_type == "lua.code" && f.name == "code"))
        {
            Some(
                "Nothing runs until you trust the file’s Lua: choose Preview in the notice above."
                    .to_owned(),
            )
        } else {
            None
        };
        fields.push(ComputedFieldLayout {
            name: f.name.clone(),
            display_label,
            port_badge,
            label_truncated,
            control,
            control_height: FIELD_CONTROL_HEIGHT,
            control_right_x,
            range_visible,
            range_text,
            show_new_seed: f.name == "seed",
            trust_notice,
            problem: f.problem.clone(),
        });
    }

    let mut output_labels = Vec::new();
    let mut value_labels = Vec::new();
    if let Some(insp) = inspector {
        for (name, _) in &insp.outputs {
            let truncated = ((name.chars().count() as f32) * char_w) > label_width;
            output_labels.push((name.clone(), truncated));
        }
        for (name, _) in &insp.values {
            let truncated = ((name.chars().count() as f32) * char_w) > label_width;
            value_labels.push((name.clone(), truncated));
        }
    }

    ComputedInspectorLayout {
        header_title,
        label_width,
        show_selection_actions: form.count > 1,
        show_values_section: form.count == 1,
        fields,
        output_labels,
        value_labels,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NumberScrubInteraction {
    pub field: String,
    pub refusal: Option<String>,
    pub state_text: String,
}

impl NumberScrubInteraction {
    pub fn new(field: impl Into<String>, changed: bool) -> Self {
        Self {
            field: field.into(),
            refusal: None,
            state_text: if changed {
                with_bundled_i18n(|i18n| {
                    i18n.get("node-effects-changed-from-the-default")
                        .into_owned()
                })
            } else {
                String::new()
            },
        }
    }

    pub fn step_by(
        &mut self,
        delta: f64,
        ctrl: &mut NodeEffectsController,
        session: &hikari_document::DocumentSession,
    ) -> bool {
        let current = ctrl
            .form(session.document())
            .and_then(|f| f.fields.into_iter().find(|r| r.name == self.field))
            .and_then(|r| r.value)
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let next = current + delta;
        self.apply_value(&Value::from(next), ctrl, session)
    }

    pub fn scrub_drag(
        &mut self,
        dx_pixels: f64,
        ctrl: &mut NodeEffectsController,
        session: &hikari_document::DocumentSession,
    ) -> bool {
        let steps = (dx_pixels / 4.0).round();
        self.step_by(steps, ctrl, session)
    }

    pub fn type_text(
        &mut self,
        typed: &str,
        ctrl: &mut NodeEffectsController,
        session: &hikari_document::DocumentSession,
    ) -> bool {
        let val = Value::String(typed.to_owned());
        self.apply_value(&val, ctrl, session)
    }

    pub fn reset(
        &mut self,
        ctrl: &mut NodeEffectsController,
        session: &hikari_document::DocumentSession,
    ) {
        ctrl.reset_selected_field(&self.field, session);
        self.refusal = None;
        self.state_text.clear();
    }

    fn apply_value(
        &mut self,
        val: &Value,
        ctrl: &mut NodeEffectsController,
        session: &hikari_document::DocumentSession,
    ) -> bool {
        if let Some(err) = ctrl.field_refusal(&self.field, val) {
            self.refusal = Some(err);
            return false;
        }
        let ok = ctrl.set_selected_field(&self.field, val, session);
        if ok {
            self.refusal = None;
            self.state_text = with_bundled_i18n(|i18n| {
                i18n.get("node-effects-changed-from-the-default")
                    .into_owned()
            });
        }
        ok
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeBarProblemsPill {
    pub count: usize,
    pub worst_severity: String,
    pub label: String,
    pub popup_heading: String,
    pub apply_enabled: bool,
}

pub fn mode_bar_problems_pill(ctrl: &NodeEffectsController) -> ModeBarProblemsPill {
    with_bundled_i18n(|i18n| mode_bar_problems_pill_i18n(ctrl, i18n))
}

pub fn mode_bar_problems_pill_i18n(
    ctrl: &NodeEffectsController,
    i18n: &I18n,
) -> ModeBarProblemsPill {
    let probs = ctrl.problems();
    let count = probs.len();
    let has_error = probs.iter().any(|p| p.severity == "error");
    let worst_severity = if has_error {
        "error".to_owned()
    } else if count > 0 {
        "warning".to_owned()
    } else {
        String::new()
    };
    let mut args = FluentArgs::new();
    args.set("count", count);
    let label = i18n.format("node-effects-problem-s", &args);
    let popup_heading = if has_error {
        i18n.format("node-effects-problem-s-apply-waits-until", &args)
    } else {
        label.clone()
    };
    ModeBarProblemsPill {
        count,
        worst_severity,
        label,
        popup_heading,
        apply_enabled: ctrl.can_apply(),
    }
}
