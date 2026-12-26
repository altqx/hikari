use std::collections::BTreeMap;

use hikari_document::DocumentSession;
use hikari_i18n::{FluentArgs, I18n};

use crate::catalogue_text::{FormattedSegment, format_inline_code, plain_without_backticks};
use crate::controller::{CanvasWireItem, CatalogueEntry, NodeEffectsController, SnippetItem};

pub const ADD_POPUP_VIEWPORT_HEIGHT: f32 = 240.0;
pub const SHIFT_ADD_OFFSET: f64 = 24.0;

pub const CATEGORY_CHIPS: &[(&str, &str)] = &[
    ("all", "All"),
    ("units", "Units"),
    ("values", "Values"),
    ("math", "Math"),
    ("colour", "Colour"),
    ("tags", "Tags"),
    ("drawings", "Drawings"),
    ("text", "Text"),
    ("audio", "Audio"),
    ("groups", "Groups"),
    ("lua", "Lua"),
    ("output", "Output"),
    ("snippets", "Snippets"),
];

fn chip_matches_category(chip: &str, category: &str) -> bool {
    match chip {
        "all" => true,
        "colour" => category == "colours",
        other => category == other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedWireOrigin {
    pub from_node: String,
    pub from_port: String,
    pub port_type: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AddPopupMode {
    Free,
    FromWire(DroppedWireOrigin),
    InsertIntoWire(CanvasWireItem),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddPopupRowKind {
    Heading,
    Node,
    Snippet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddPopupRow {
    pub kind: AddPopupRowKind,
    pub title: String,
    pub category: String,
    pub node_type: Option<String>,
    pub summary: String,
    pub trailing_hint: String,
    pub snippet_tier: Option<String>,
    pub snippet_name: Option<String>,
    pub snippet_plugin: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AddPopupPreview {
    pub title: String,
    pub kind: AddPopupRowKind,
    pub summary_segments: Vec<FormattedSegment>,
    pub summary_plain: String,
    pub inputs: Vec<(String, String)>,
    pub outputs: Vec<(String, String)>,
    pub content_height: f32,
    pub viewport_height: f32,
}

impl AddPopupPreview {
    pub fn scrolls(&self) -> bool {
        self.content_height > self.viewport_height
    }
}

#[derive(Debug, Clone)]
pub struct AddNodePopupState {
    pub open: bool,
    pub at: (f64, f64),
    pub mode: AddPopupMode,
    pub query: String,
    pub chip: String,
    pub selected_index: usize,
    pub viewport_height: f32,
}

impl Default for AddNodePopupState {
    fn default() -> Self {
        Self {
            open: false,
            at: (0.0, 0.0),
            mode: AddPopupMode::Free,
            query: String::new(),
            chip: "all".to_owned(),
            selected_index: 0,
            viewport_height: ADD_POPUP_VIEWPORT_HEIGHT,
        }
    }
}

impl AddNodePopupState {
    pub fn open_at(
        &mut self,
        at: (f64, f64),
        wire: Option<DroppedWireOrigin>,
        initial_query: &str,
        ctrl: &NodeEffectsController,
        i18n: &I18n,
    ) {
        self.open = true;
        self.at = at;
        self.mode = match wire {
            Some(origin) => AddPopupMode::FromWire(origin),
            None => AddPopupMode::Free,
        };
        self.query = initial_query.to_owned();
        self.chip = "all".to_owned();
        self.select_first_item(ctrl, i18n);
    }

    pub fn open_for_insert(
        &mut self,
        at: (f64, f64),
        wire: CanvasWireItem,
        ctrl: &NodeEffectsController,
        i18n: &I18n,
    ) {
        self.open = true;
        self.at = at;
        self.mode = AddPopupMode::InsertIntoWire(wire);
        self.query.clear();
        self.chip = "all".to_owned();
        self.select_first_item(ctrl, i18n);
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn shows_chips(&self) -> bool {
        matches!(self.mode, AddPopupMode::Free)
    }

    pub fn shows_keys_hint(&self) -> bool {
        self.open
    }

    pub fn set_query(
        &mut self,
        query: impl Into<String>,
        ctrl: &NodeEffectsController,
        i18n: &I18n,
    ) {
        self.query = query.into();
        self.select_first_item(ctrl, i18n);
    }

    pub fn set_chip(&mut self, chip: &str, ctrl: &NodeEffectsController, i18n: &I18n) {
        if CATEGORY_CHIPS.iter().any(|(id, _)| *id == chip) {
            self.chip = chip.to_owned();
            self.select_first_item(ctrl, i18n);
        }
    }

    pub fn next_chip(&mut self, ctrl: &NodeEffectsController, i18n: &I18n) {
        let idx = CATEGORY_CHIPS
            .iter()
            .position(|(id, _)| *id == self.chip)
            .unwrap_or(0);
        let next = (idx + 1) % CATEGORY_CHIPS.len();
        self.chip = CATEGORY_CHIPS[next].0.to_owned();
        self.select_first_item(ctrl, i18n);
    }

    pub fn prev_chip(&mut self, ctrl: &NodeEffectsController, i18n: &I18n) {
        let idx = CATEGORY_CHIPS
            .iter()
            .position(|(id, _)| *id == self.chip)
            .unwrap_or(0);
        let prev = if idx == 0 {
            CATEGORY_CHIPS.len() - 1
        } else {
            idx - 1
        };
        self.chip = CATEGORY_CHIPS[prev].0.to_owned();
        self.select_first_item(ctrl, i18n);
    }

    pub fn lead_text(&self, ctrl: &NodeEffectsController, i18n: &I18n) -> String {
        match &self.mode {
            AddPopupMode::InsertIntoWire(w) => {
                let mut args = FluentArgs::new();
                args.set("arg1", w.from_node.as_str());
                args.set("arg2", w.from_port.as_str());
                args.set("arg3", w.to_node.as_str());
                args.set("arg4", w.to_port.as_str());
                i18n.format("node-effects-inserts-between-and", &args)
            }
            AddPopupMode::FromWire(w) => {
                let mut args = FluentArgs::new();
                args.set("arg1", w.from_node.as_str());
                args.set("arg2", w.from_port.as_str());
                i18n.format("node-effects-wired-from", &args)
            }
            AddPopupMode::Free => {
                let q = self.query.trim();
                if q.is_empty() {
                    i18n.get("node-effects-adds-at-the-pointer").into_owned()
                } else {
                    let count = self
                        .rows(ctrl, i18n)
                        .iter()
                        .filter(|r| r.kind != AddPopupRowKind::Heading)
                        .count();
                    let mut args = FluentArgs::new();
                    args.set("count", count);
                    i18n.format("node-effects-result-s-tab-next-category", &args)
                }
            }
        }
    }

    pub fn result_count(&self, ctrl: &NodeEffectsController, i18n: &I18n) -> usize {
        self.rows(ctrl, i18n)
            .iter()
            .filter(|r| r.kind != AddPopupRowKind::Heading)
            .count()
    }

    pub fn rows(&self, ctrl: &NodeEffectsController, i18n: &I18n) -> Vec<AddPopupRow> {
        let catalogue = ctrl.catalogue_entries();
        let snippets = ctrl.snippets();
        let q = self.query.trim().to_ascii_lowercase();

        match &self.mode {
            AddPopupMode::FromWire(origin) => {
                let fits = ctrl.inputs_taking(&origin.port_type);
                let mut args = FluentArgs::new();
                args.set("arg1", origin.port_type.as_str());
                args.set("arg2", origin.from_node.as_str());
                args.set("arg3", origin.from_port.as_str());
                let heading = i18n.format("node-effects-nodes-with-a-input-for", &args);
                let mut out = vec![heading_row(&heading)];
                let filtered: Vec<&CatalogueEntry> = catalogue
                    .iter()
                    .filter(|e| fits.contains_key(&e.node_type))
                    .collect();
                append_filtered_nodes(&mut out, &filtered, &q, i18n);
                out
            }
            AddPopupMode::InsertIntoWire(wire) => {
                let taking = ctrl.inputs_taking(&wire.port_type);
                let feeding = ctrl.outputs_feeding(&wire.to_node, &wire.to_port);
                let mut args = FluentArgs::new();
                args.set("arg1", wire.from_node.as_str());
                args.set("arg2", wire.from_port.as_str());
                args.set("arg3", wire.to_node.as_str());
                args.set("arg4", wire.to_port.as_str());
                let heading = i18n.format("node-effects-nodes-that-fit", &args);
                let mut out = vec![heading_row(&heading)];
                let filtered: Vec<&CatalogueEntry> = catalogue
                    .iter()
                    .filter(|e| {
                        taking.contains_key(&e.node_type) && feeding.contains_key(&e.node_type)
                    })
                    .collect();
                append_filtered_nodes(&mut out, &filtered, &q, i18n);
                out
            }
            AddPopupMode::Free => self.free_rows(ctrl, &catalogue, &snippets, &q, i18n),
        }
    }

    fn free_rows(
        &self,
        ctrl: &NodeEffectsController,
        catalogue: &[CatalogueEntry],
        snippets: &[SnippetItem],
        q: &str,
        i18n: &I18n,
    ) -> Vec<AddPopupRow> {
        let mut out = Vec::new();
        if q.is_empty() {
            if self.chip == "snippets" {
                if !snippets.is_empty() {
                    let heading = i18n.get("node-effects-snippets-3f1ec35a");
                    out.push(heading_row(heading.as_ref()));
                    for s in snippets {
                        out.push(snippet_row(s, String::new()));
                    }
                }
                return out;
            }
            if self.chip == "all" {
                let recent = ctrl.recent();
                if !recent.is_empty() {
                    let heading = i18n.get("node-effects-recently-added");
                    out.push(heading_row(heading.as_ref()));
                    for (node_type, _) in recent {
                        if let Some(entry) = catalogue.iter().find(|e| e.node_type == node_type) {
                            out.push(node_row(entry, entry.category_title.clone()));
                        }
                    }
                }
            }
            let mut by_category: BTreeMap<usize, (String, Vec<&CatalogueEntry>)> = BTreeMap::new();
            let mut order_map: BTreeMap<String, usize> = BTreeMap::new();
            for entry in catalogue {
                if !chip_matches_category(&self.chip, &entry.category) {
                    continue;
                }
                let next_idx = order_map.len();
                let ord = *order_map.entry(entry.category.clone()).or_insert(next_idx);
                by_category
                    .entry(ord)
                    .or_insert_with(|| (entry.category_title.clone(), Vec::new()))
                    .1
                    .push(entry);
            }
            for (_, (cat_title, entries)) in by_category {
                out.push(heading_row(&cat_title));
                for entry in entries {
                    out.push(node_row(entry, String::new()));
                }
            }
            if self.chip == "all" && !snippets.is_empty() {
                let heading = i18n.get("node-effects-snippets-3f1ec35a");
                out.push(heading_row(heading.as_ref()));
                for s in snippets {
                    out.push(snippet_row(s, String::new()));
                }
            }
            return out;
        }

        let mut name_matches = Vec::new();
        let mut desc_matches = Vec::new();
        if self.chip != "snippets" {
            for entry in catalogue {
                if !chip_matches_category(&self.chip, &entry.category) {
                    continue;
                }
                if entry.title.to_ascii_lowercase().contains(q)
                    || entry.node_type.to_ascii_lowercase().contains(q)
                {
                    name_matches.push(node_row(entry, entry.category_title.clone()));
                } else if plain_without_backticks(&entry.summary)
                    .to_ascii_lowercase()
                    .contains(q)
                {
                    let mut args = FluentArgs::new();
                    args.set("arg1", entry.category_title.as_str());
                    desc_matches.push(node_row(
                        entry,
                        i18n.format("node-effects-in-its-description", &args),
                    ));
                }
            }
        }
        if self.chip == "all" || self.chip == "snippets" {
            let snippet_hint = i18n.get("node-effects-snippet-108a97f0").into_owned();
            for s in snippets {
                let title = s.title.as_deref().unwrap_or(&s.name);
                if title.to_ascii_lowercase().contains(q) {
                    name_matches.push(snippet_row(s, snippet_hint.clone()));
                }
            }
        }
        out.extend(name_matches);
        out.extend(desc_matches);
        out
    }

    pub fn select_first_item(&mut self, ctrl: &NodeEffectsController, i18n: &I18n) {
        let rows = self.rows(ctrl, i18n);
        self.selected_index = rows
            .iter()
            .position(|r| r.kind != AddPopupRowKind::Heading)
            .unwrap_or(0);
    }

    pub fn current(&self, ctrl: &NodeEffectsController, i18n: &I18n) -> Option<AddPopupRow> {
        let rows = self.rows(ctrl, i18n);
        rows.get(self.selected_index)
            .filter(|r| r.kind != AddPopupRowKind::Heading)
            .cloned()
            .or_else(|| {
                rows.into_iter()
                    .find(|r| r.kind != AddPopupRowKind::Heading)
            })
    }

    pub fn move_down(&mut self, ctrl: &NodeEffectsController, i18n: &I18n) {
        let rows = self.rows(ctrl, i18n);
        if rows.is_empty() {
            return;
        }
        for offset in 1..=rows.len() {
            let idx = (self.selected_index + offset) % rows.len();
            if rows[idx].kind != AddPopupRowKind::Heading {
                self.selected_index = idx;
                return;
            }
        }
    }

    pub fn move_up(&mut self, ctrl: &NodeEffectsController, i18n: &I18n) {
        let rows = self.rows(ctrl, i18n);
        if rows.is_empty() {
            return;
        }
        for offset in 1..=rows.len() {
            let idx = (self.selected_index + rows.len() - offset) % rows.len();
            if rows[idx].kind != AddPopupRowKind::Heading {
                self.selected_index = idx;
                return;
            }
        }
    }

    pub fn preview(&self, ctrl: &NodeEffectsController, i18n: &I18n) -> Option<AddPopupPreview> {
        let row = self.current(ctrl, i18n)?;
        match row.kind {
            AddPopupRowKind::Node => {
                let node_type = row.node_type.as_deref()?;
                let entry = ctrl
                    .catalogue_entries()
                    .into_iter()
                    .find(|e| e.node_type == node_type)?;
                let summary_segments = format_inline_code(&entry.summary);
                let summary_plain = plain_without_backticks(&entry.summary);
                let port_rows = entry.inputs.len() + entry.outputs.len();
                let summary_lines = ((summary_plain.len() as f32) / 36.0).ceil().max(1.0);
                let content_height = 56.0 + summary_lines * 18.0 + (port_rows as f32) * 22.0;
                Some(AddPopupPreview {
                    title: entry.title,
                    kind: AddPopupRowKind::Node,
                    summary_segments,
                    summary_plain,
                    inputs: entry.inputs,
                    outputs: entry.outputs,
                    content_height,
                    viewport_height: self.viewport_height,
                })
            }
            AddPopupRowKind::Snippet => {
                let tier = row.snippet_tier.as_deref().unwrap_or("user");
                let name = row.snippet_name.as_deref().unwrap_or(&row.title);
                let count = ctrl.snippet_node_count(tier, name);
                let mut args = FluentArgs::new();
                args.set("count", count);
                let summary = match tier {
                    "project" => i18n.format("node-effects-saved-in-this-project-s", &args),
                    "plugin" => {
                        args.set("arg1", row.snippet_plugin.as_deref().unwrap_or(""));
                        i18n.format("node-effects-from-the-plugin-its-node", &args)
                    }
                    _ => i18n.format("node-effects-saved-in-your-library-its", &args),
                };
                Some(AddPopupPreview {
                    title: row.title,
                    kind: AddPopupRowKind::Snippet,
                    summary_segments: format_inline_code(&summary),
                    summary_plain: summary,
                    inputs: Vec::new(),
                    outputs: Vec::new(),
                    content_height: 96.0,
                    viewport_height: self.viewport_height,
                })
            }
            AddPopupRowKind::Heading => None,
        }
    }

    pub fn accept(
        &mut self,
        keep_open: bool,
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
        i18n: &I18n,
    ) -> Option<String> {
        let row = self.current(ctrl, i18n)?;
        let added = match (&self.mode, &row.kind) {
            (AddPopupMode::FromWire(origin), AddPopupRowKind::Node) => {
                let node_type = row.node_type.as_deref()?;
                let id = ctrl.add_node(
                    node_type,
                    self.at.0,
                    self.at.1,
                    Some(&origin.from_node),
                    Some(&origin.from_port),
                    session,
                )?;
                self.close();
                return Some(id);
            }
            (AddPopupMode::InsertIntoWire(wire), AddPopupRowKind::Node) => {
                let node_type = row.node_type.as_deref()?;
                let id = ctrl.insert_node_on_wire(
                    node_type,
                    self.at,
                    (&wire.from_node, &wire.from_port),
                    (&wire.to_node, &wire.to_port),
                    session,
                )?;
                self.close();
                return Some(id);
            }
            (AddPopupMode::Free, AddPopupRowKind::Node) => {
                let node_type = row.node_type.as_deref()?;
                ctrl.add_node(node_type, self.at.0, self.at.1, None, None, session)?
            }
            (AddPopupMode::Free, AddPopupRowKind::Snippet) => {
                let tier = row.snippet_tier.as_deref().unwrap_or("user");
                let name = row.snippet_name.as_deref().unwrap_or(&row.title);
                ctrl.add_snippet(tier, name, self.at.0, self.at.1, session)?
            }
            _ => return None,
        };
        if keep_open && matches!(self.mode, AddPopupMode::Free) {
            self.at = (self.at.0 + SHIFT_ADD_OFFSET, self.at.1 + SHIFT_ADD_OFFSET);
            self.query.clear();
            self.select_first_item(ctrl, i18n);
        } else {
            self.close();
        }
        Some(added)
    }
}

fn heading_row(title: &str) -> AddPopupRow {
    AddPopupRow {
        kind: AddPopupRowKind::Heading,
        title: title.to_owned(),
        category: String::new(),
        node_type: None,
        summary: String::new(),
        trailing_hint: String::new(),
        snippet_tier: None,
        snippet_name: None,
        snippet_plugin: None,
    }
}

fn node_row(entry: &CatalogueEntry, trailing_hint: String) -> AddPopupRow {
    AddPopupRow {
        kind: AddPopupRowKind::Node,
        title: entry.title.clone(),
        category: entry.category.clone(),
        node_type: Some(entry.node_type.clone()),
        summary: entry.summary.clone(),
        trailing_hint,
        snippet_tier: None,
        snippet_name: None,
        snippet_plugin: None,
    }
}

fn snippet_row(s: &SnippetItem, trailing_hint: String) -> AddPopupRow {
    AddPopupRow {
        kind: AddPopupRowKind::Snippet,
        title: s.title.clone().unwrap_or_else(|| s.name.clone()),
        category: "snippets".to_owned(),
        node_type: None,
        summary: String::new(),
        trailing_hint,
        snippet_tier: Some(s.tier.clone()),
        snippet_name: Some(s.name.clone()),
        snippet_plugin: s.plugin.clone(),
    }
}

fn append_filtered_nodes(
    out: &mut Vec<AddPopupRow>,
    entries: &[&CatalogueEntry],
    q: &str,
    i18n: &I18n,
) {
    if q.is_empty() {
        for entry in entries {
            out.push(node_row(entry, entry.category_title.clone()));
        }
        return;
    }
    let mut name_matches = Vec::new();
    let mut desc_matches = Vec::new();
    for entry in entries {
        if entry.title.to_ascii_lowercase().contains(q)
            || entry.node_type.to_ascii_lowercase().contains(q)
        {
            name_matches.push(node_row(entry, entry.category_title.clone()));
        } else if plain_without_backticks(&entry.summary)
            .to_ascii_lowercase()
            .contains(q)
        {
            let mut args = FluentArgs::new();
            args.set("arg1", entry.category_title.as_str());
            desc_matches.push(node_row(
                entry,
                i18n.format("node-effects-in-its-description", &args),
            ));
        }
    }
    out.extend(name_matches);
    out.extend(desc_matches);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryDialogRow {
    pub tier: String,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct NodeLibraryDialogState {
    pub selected_tier: Option<String>,
    pub selected_name: Option<String>,
    pub problem: Option<String>,
    pub offer_rename: bool,
    pub renaming: bool,
    pub rename_text: String,
}

impl NodeLibraryDialogState {
    pub fn rows(&self, ctrl: &NodeEffectsController) -> Vec<LibraryDialogRow> {
        let mut out = Vec::new();
        for tier in ctrl.library() {
            for name in tier.graphs {
                out.push(LibraryDialogRow {
                    tier: tier.tier.clone(),
                    name,
                });
            }
        }
        out
    }

    pub fn select(&mut self, tier: &str, name: &str) {
        self.selected_tier = Some(tier.to_owned());
        self.selected_name = Some(name.to_owned());
        self.problem = None;
        self.offer_rename = false;
        self.renaming = false;
        self.rename_text = name.to_owned();
    }

    pub fn move_button_label(&self, i18n: &I18n) -> String {
        let key = match self.selected_tier.as_deref() {
            Some("project") => "node-effects-move-to-yours",
            _ => "node-effects-move-to-project",
        };
        i18n.get(key).into_owned()
    }

    pub fn move_selected(&mut self, ctrl: &NodeEffectsController, i18n: &I18n) -> bool {
        let (Some(tier), Some(name)) =
            (self.selected_tier.as_deref(), self.selected_name.as_deref())
        else {
            return false;
        };
        let target = if tier == "project" { "user" } else { "project" };
        if ctrl.library_holds(target, name) {
            let mut args = FluentArgs::new();
            args.set("arg1", name);
            let key = if target == "project" {
                "node-effects-this-project-already-has-rename"
            } else {
                "node-effects-yours-already-has-rename-one"
            };
            self.problem = Some(i18n.format(key, &args));
            self.offer_rename = true;
            return false;
        }
        let moved = ctrl.move_in_library(tier, name);
        if moved {
            self.selected_tier = Some(target.to_owned());
            self.problem = None;
            self.offer_rename = false;
        }
        moved
    }

    pub fn begin_rename(&mut self) {
        if let Some(name) = &self.selected_name {
            self.renaming = true;
            self.rename_text = name.clone();
        }
    }

    pub fn commit_rename(&mut self, ctrl: &NodeEffectsController, i18n: &I18n) -> bool {
        let (Some(tier), Some(from)) =
            (self.selected_tier.as_deref(), self.selected_name.as_deref())
        else {
            return false;
        };
        if let Some(err) = ctrl.library_name_problem(tier, from, &self.rename_text) {
            self.problem = Some(i18n.get(err.message_id()).into_owned());
            return false;
        }
        if ctrl.rename_in_library(tier, from, &self.rename_text) {
            self.selected_name = Some(self.rename_text.clone());
            self.renaming = false;
            self.problem = None;
            self.offer_rename = false;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_popup_and_library_dialog_use_supplied_locale() {
        let ctrl = NodeEffectsController::new();
        let mut popup = AddNodePopupState::default();
        let en = I18n::bundled();
        let mut pl = I18n::bundled();
        assert!(pl.set_language("pl"));

        popup.open_at((0.0, 0.0), None, "", &ctrl, &pl);
        let pl_lead = popup.lead_text(&ctrl, &pl);
        let en_lead = popup.lead_text(&ctrl, &en);
        assert_ne!(pl_lead, en_lead);
        assert_eq!(pl_lead, pl.get("node-effects-adds-at-the-pointer"));

        let mut dialog = NodeLibraryDialogState::default();
        dialog.select("user", "glow");
        let pl_move = dialog.move_button_label(&pl);
        let en_move = dialog.move_button_label(&en);
        assert_ne!(pl_move, en_move);
        assert_eq!(pl_move, pl.get("node-effects-move-to-project"));
    }
}
