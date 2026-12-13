use hikari_i18n::{FluentArgs, I18n};
use serde_json::Value;

use crate::catalogue_text::field_display_name;
use crate::controller::{
    FormChoiceItem, FormFieldRow, FormModel, InspectorModel, NodeEffectsController,
};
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
    with_bundled_i18n(|i18n| display_field_label_i18n(row, i18n))
}

pub fn display_field_label_i18n(row: &FormFieldRow, i18n: &I18n) -> String {
    if let Some(custom) = &row.label {
        let spaced = custom.replace('_', " ");
        let mut chars = spaced.chars();
        return match chars.next() {
            Some(first) => {
                let mut out = first.to_uppercase().to_string();
                out.push_str(chars.as_str());
                out
            }
            None => String::new(),
        };
    }
    field_display_name(&row.name, Some(i18n))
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
        let lbl = display_field_label_i18n(f, i18n);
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
pub struct ModeBarProblemRow {
    pub message: String,
    pub severity: String,
    pub icon_role: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeBarProblemsPill {
    pub count: usize,
    pub worst_severity: String,
    pub label: String,
    pub popup_heading: String,
    pub pill_enabled: bool,
    pub apply_enabled: bool,
    pub apply_arrow_enabled: bool,
    pub apply_arrow_quiet: bool,
    pub apply_arrow_filled: bool,
    pub rows: Vec<ModeBarProblemRow>,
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
    let label = if count == 0 {
        i18n.get("node-effects-no-problems").into_owned()
    } else {
        i18n.format("node-effects-problem-s", &args)
    };
    let popup_heading = if has_error {
        i18n.format("node-effects-problem-s-apply-waits-until", &args)
    } else {
        label.clone()
    };
    let rows = probs
        .iter()
        .map(|p| {
            let mut chars = p.message.chars();
            let message = match chars.next() {
                Some(first) => {
                    let mut out = String::with_capacity(p.message.len());
                    for c in first.to_uppercase() {
                        out.push(c);
                    }
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            };
            ModeBarProblemRow {
                message,
                severity: p.severity.clone(),
                icon_role: if p.severity == "error" {
                    "notice-error".to_owned()
                } else {
                    "notice-warning".to_owned()
                },
            }
        })
        .collect();
    let apply_enabled = ctrl.can_apply();
    ModeBarProblemsPill {
        count,
        worst_severity,
        label,
        popup_heading,
        pill_enabled: count > 0,
        apply_enabled,
        apply_arrow_enabled: true,
        apply_arrow_quiet: !apply_enabled,
        apply_arrow_filled: apply_enabled,
        rows,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceDropdownRowKind {
    GroupHeading,
    Option,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceDropdownRow {
    pub kind: ChoiceDropdownRowKind,
    pub id: String,
    pub label: String,
    pub group: Option<String>,
    pub tooltip_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceDropdownKeyOutcome {
    Ignored,
    Updated,
    Confirmed(String),
    Cancelled,
}

/// Interactive state for grouped, searchable choice dropdowns in the Node inspector (#1621).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChoiceDropdownState {
    pub open_field: Option<String>,
    pub search: String,
    pub highlighted_index: usize,
}

impl ChoiceDropdownState {
    pub fn is_open_for(&self, field: &str) -> bool {
        self.open_field.as_deref() == Some(field)
    }

    pub fn open(
        &mut self,
        field: impl Into<String>,
        current_id: Option<&str>,
        items: &[FormChoiceItem],
    ) {
        self.open_field = Some(field.into());
        self.search.clear();
        let rows = self.rows(items);
        self.highlighted_index = current_id
            .and_then(|cur| {
                rows.iter()
                    .position(|r| r.kind == ChoiceDropdownRowKind::Option && r.id == cur)
            })
            .or_else(|| {
                rows.iter()
                    .position(|r| r.kind == ChoiceDropdownRowKind::Option)
            })
            .unwrap_or(0);
    }

    pub fn toggle(
        &mut self,
        field: impl Into<String>,
        current_id: Option<&str>,
        items: &[FormChoiceItem],
    ) {
        let field = field.into();
        if self.open_field.as_deref() == Some(field.as_str()) {
            self.close();
        } else {
            self.open(field, current_id, items);
        }
    }

    pub fn close(&mut self) {
        self.open_field = None;
        self.search.clear();
        self.highlighted_index = 0;
    }

    pub fn rows(&self, items: &[FormChoiceItem]) -> Vec<ChoiceDropdownRow> {
        let q = self.search.trim().to_ascii_lowercase();
        let mut out = Vec::new();
        let mut current_group: Option<&str> = None;
        for item in items {
            if !q.is_empty() {
                let matches_label = item.label.to_ascii_lowercase().contains(&q);
                let matches_id = item.id.to_ascii_lowercase().contains(&q);
                let matches_group = item
                    .group
                    .as_deref()
                    .is_some_and(|g| g.to_ascii_lowercase().contains(&q));
                if !matches_label && !matches_id && !matches_group {
                    continue;
                }
            }
            if let Some(grp) = item.group.as_deref()
                && current_group != Some(grp)
            {
                current_group = Some(grp);
                out.push(ChoiceDropdownRow {
                    kind: ChoiceDropdownRowKind::GroupHeading,
                    id: String::new(),
                    label: grp.to_owned(),
                    group: Some(grp.to_owned()),
                    tooltip_id: None,
                });
            }
            out.push(ChoiceDropdownRow {
                kind: ChoiceDropdownRowKind::Option,
                id: item.id.clone(),
                label: item.label.clone(),
                group: item.group.clone(),
                tooltip_id: Some(item.id.clone()),
            });
        }
        out
    }

    pub fn set_search(&mut self, query: impl Into<String>, items: &[FormChoiceItem]) {
        self.search = query.into();
        self.select_first_option(items);
    }

    pub fn push_char(&mut self, ch: char, items: &[FormChoiceItem]) {
        if !ch.is_control() {
            self.search.push(ch);
            self.select_first_option(items);
        }
    }

    pub fn backspace(&mut self, items: &[FormChoiceItem]) {
        self.search.pop();
        self.select_first_option(items);
    }

    pub fn move_down(&mut self, items: &[FormChoiceItem]) {
        let rows = self.rows(items);
        if rows.is_empty() {
            return;
        }
        for step in 1..=rows.len() {
            let idx = (self.highlighted_index + step) % rows.len();
            if rows[idx].kind == ChoiceDropdownRowKind::Option {
                self.highlighted_index = idx;
                return;
            }
        }
    }

    pub fn move_up(&mut self, items: &[FormChoiceItem]) {
        let rows = self.rows(items);
        if rows.is_empty() {
            return;
        }
        for step in 1..=rows.len() {
            let idx = (self.highlighted_index + rows.len() - step) % rows.len();
            if rows[idx].kind == ChoiceDropdownRowKind::Option {
                self.highlighted_index = idx;
                return;
            }
        }
    }

    pub fn highlighted_option(&self, items: &[FormChoiceItem]) -> Option<ChoiceDropdownRow> {
        let rows = self.rows(items);
        rows.get(self.highlighted_index)
            .filter(|r| r.kind == ChoiceDropdownRowKind::Option)
            .cloned()
            .or_else(|| {
                rows.into_iter()
                    .find(|r| r.kind == ChoiceDropdownRowKind::Option)
            })
    }

    pub fn confirm(&mut self, items: &[FormChoiceItem]) -> Option<String> {
        let chosen = self.highlighted_option(items)?;
        self.close();
        Some(chosen.id)
    }

    pub fn handle_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        items: &[FormChoiceItem],
    ) -> ChoiceDropdownKeyOutcome {
        if self.open_field.is_none() {
            return ChoiceDropdownKeyOutcome::Ignored;
        }
        match key {
            "down" => {
                self.move_down(items);
                ChoiceDropdownKeyOutcome::Updated
            }
            "up" => {
                self.move_up(items);
                ChoiceDropdownKeyOutcome::Updated
            }
            "enter" | "return" => match self.confirm(items) {
                Some(id) => ChoiceDropdownKeyOutcome::Confirmed(id),
                None => ChoiceDropdownKeyOutcome::Updated,
            },
            "escape" => {
                self.close();
                ChoiceDropdownKeyOutcome::Cancelled
            }
            "backspace" => {
                self.backspace(items);
                ChoiceDropdownKeyOutcome::Updated
            }
            _ => {
                let ch = key_char.and_then(|s| s.chars().next()).or_else(|| {
                    (key.chars().count() == 1)
                        .then(|| key.chars().next())
                        .flatten()
                });
                if let Some(ch) = ch
                    && !ch.is_control()
                {
                    self.push_char(ch, items);
                    ChoiceDropdownKeyOutcome::Updated
                } else {
                    ChoiceDropdownKeyOutcome::Ignored
                }
            }
        }
    }

    fn select_first_option(&mut self, items: &[FormChoiceItem]) {
        let rows = self.rows(items);
        self.highlighted_index = rows
            .iter()
            .position(|r| r.kind == ChoiceDropdownRowKind::Option)
            .unwrap_or(0);
    }
}

/// Interactive state for the Node graph rename input box (mutually exclusive with Quick Open).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphRenameBoxState {
    pub opened: bool,
    pub prompt: String,
    pub text: String,
    pub severity: String,
    pub message: String,
}

/// One row inside the Node graph options preset menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeGraphMenuEntry {
    pub id: String,
    pub text: String,
    pub heading: bool,
}

/// One plain export action row inside the Node graph options menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeGraphExportRow {
    pub id: String,
    pub icon_role: String,
    pub checkable: bool,
}

/// Modeled structure of the Node graph "More options" menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeGraphMenuModel {
    pub button_icon_role: String,
    pub button_text: String,
    pub library_title: String,
    pub from_library_text: String,
    pub preset_entries: Vec<NodeGraphMenuEntry>,
    pub export_rows: Vec<NodeGraphExportRow>,
}

pub fn node_graph_menu() -> NodeGraphMenuModel {
    with_bundled_i18n(node_graph_menu_i18n)
}

pub fn node_graph_menu_i18n(i18n: &I18n) -> NodeGraphMenuModel {
    let presets = hikari_node_effects::node_graph_presets();
    let mut preset_entries = Vec::with_capacity(presets.len() + 1);
    preset_entries.push(NodeGraphMenuEntry {
        id: "nodeKaraokeHeading".to_owned(),
        text: i18n.get("node-effects-for-karaoke-lines").into_owned(),
        heading: true,
    });
    for (idx, preset) in presets.iter().enumerate() {
        preset_entries.push(NodeGraphMenuEntry {
            id: format!("nodePreset_{idx}"),
            text: preset.example.to_owned(),
            heading: false,
        });
    }
    let from_library = i18n.get("node-effects-from-the-library").into_owned();
    NodeGraphMenuModel {
        button_icon_role: "panel-menu".to_owned(),
        button_text: i18n.get("node-effects-more-options").into_owned(),
        library_title: from_library.clone(),
        from_library_text: from_library,
        preset_entries,
        export_rows: vec![
            NodeGraphExportRow {
                id: "nodeExportKaraOK".to_owned(),
                icon_role: "export".to_owned(),
                checkable: false,
            },
            NodeGraphExportRow {
                id: "nodeExportStock".to_owned(),
                icon_role: "export".to_owned(),
                checkable: false,
            },
        ],
    }
}

/// Formats the video overlay node badge text for the current preview / source-compare state.
pub fn video_node_badge_text(
    ctrl: &NodeEffectsController,
    doc: &hikari_subtitle::Document<hikari_subtitle::SharedLine>,
    playhead_ms: Option<i64>,
) -> Option<String> {
    with_bundled_i18n(|i18n| video_node_badge_text_i18n(ctrl, doc, playhead_ms, i18n))
}

pub fn video_node_badge_text_i18n(
    ctrl: &NodeEffectsController,
    doc: &hikari_subtitle::Document<hikari_subtitle::SharedLine>,
    playhead_ms: Option<i64>,
    i18n: &I18n,
) -> Option<String> {
    if !ctrl.video_preview() {
        return None;
    }
    let num = ctrl.source_number(doc);
    if ctrl.comparing_source() {
        let mut args = FluentArgs::new();
        args.set("arg1", i18n.get("node-effects-source").into_owned());
        args.set("arg2", num);
        return Some(i18n.format("node-effects-line-e6f3ab74", &args));
    }
    let preview_word = i18n.get("node-effects-preview").into_owned();
    let covered = playhead_ms.is_some_and(|ms| {
        ctrl.source().is_some() && ms >= ctrl.source_start_ms(doc) && ms < ctrl.source_end_ms(doc)
    });
    if playhead_ms.is_some() && !covered {
        let mut args = FluentArgs::new();
        args.set("arg1", preview_word);
        return Some(i18n.format("node-effects-no-source-line-here", &args));
    }
    Some(preview_word)
}
