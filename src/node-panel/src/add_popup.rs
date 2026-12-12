use std::collections::BTreeMap;

use hikari_document::DocumentSession;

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
    ) {
        self.open = true;
        self.at = at;
        self.mode = match wire {
            Some(origin) => AddPopupMode::FromWire(origin),
            None => AddPopupMode::Free,
        };
        self.query = initial_query.to_owned();
        self.chip = "all".to_owned();
        self.select_first_item(ctrl);
    }

    pub fn open_for_insert(
        &mut self,
        at: (f64, f64),
        wire: CanvasWireItem,
        ctrl: &NodeEffectsController,
    ) {
        self.open = true;
        self.at = at;
        self.mode = AddPopupMode::InsertIntoWire(wire);
        self.query.clear();
        self.chip = "all".to_owned();
        self.select_first_item(ctrl);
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

    pub fn set_query(&mut self, query: impl Into<String>, ctrl: &NodeEffectsController) {
        self.query = query.into();
        self.select_first_item(ctrl);
    }

    pub fn set_chip(&mut self, chip: &str, ctrl: &NodeEffectsController) {
        if CATEGORY_CHIPS.iter().any(|(id, _)| *id == chip) {
            self.chip = chip.to_owned();
            self.select_first_item(ctrl);
        }
    }

    pub fn next_chip(&mut self, ctrl: &NodeEffectsController) {
        let idx = CATEGORY_CHIPS
            .iter()
            .position(|(id, _)| *id == self.chip)
            .unwrap_or(0);
        let next = (idx + 1) % CATEGORY_CHIPS.len();
        self.chip = CATEGORY_CHIPS[next].0.to_owned();
        self.select_first_item(ctrl);
    }

    pub fn prev_chip(&mut self, ctrl: &NodeEffectsController) {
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
        self.select_first_item(ctrl);
    }

    pub fn lead_text(&self, ctrl: &NodeEffectsController) -> String {
        match &self.mode {
            AddPopupMode::InsertIntoWire(w) => format!(
                "Inserts between {} › {} and {} › {}",
                w.from_node, w.from_port, w.to_node, w.to_port
            ),
            AddPopupMode::FromWire(w) => {
                format!("Connects from {} › {}", w.from_node, w.from_port)
            }
            AddPopupMode::Free => {
                let q = self.query.trim();
                if q.is_empty() {
                    "Adds at the pointer".to_owned()
                } else {
                    let count = self.result_count(ctrl);
                    let noun = if count == 1 { "result" } else { "results" };
                    format!("{count} {noun}")
                }
            }
        }
    }

    pub fn result_count(&self, ctrl: &NodeEffectsController) -> usize {
        self.rows(ctrl)
            .iter()
            .filter(|r| r.kind != AddPopupRowKind::Heading)
            .count()
    }

    pub fn rows(&self, ctrl: &NodeEffectsController) -> Vec<AddPopupRow> {
        let catalogue = ctrl.catalogue_entries();
        let snippets = ctrl.snippets();
        let q = self.query.trim().to_ascii_lowercase();

        match &self.mode {
            AddPopupMode::FromWire(origin) => {
                let fits = ctrl.inputs_taking(&origin.port_type);
                let heading = format!(
                    "Nodes with a {} input, for {} › {}",
                    origin.port_type, origin.from_node, origin.from_port
                );
                let mut out = vec![heading_row(&heading)];
                let filtered: Vec<&CatalogueEntry> = catalogue
                    .iter()
                    .filter(|e| fits.contains_key(&e.node_type))
                    .collect();
                append_filtered_nodes(&mut out, &filtered, &q);
                out
            }
            AddPopupMode::InsertIntoWire(wire) => {
                let taking = ctrl.inputs_taking(&wire.port_type);
                let feeding = ctrl.outputs_feeding(&wire.to_node, &wire.to_port);
                let heading = format!(
                    "Nodes that fit {} › {} → {} › {}",
                    wire.from_node, wire.from_port, wire.to_node, wire.to_port
                );
                let mut out = vec![heading_row(&heading)];
                let filtered: Vec<&CatalogueEntry> = catalogue
                    .iter()
                    .filter(|e| {
                        taking.contains_key(&e.node_type) && feeding.contains_key(&e.node_type)
                    })
                    .collect();
                append_filtered_nodes(&mut out, &filtered, &q);
                out
            }
            AddPopupMode::Free => self.free_rows(ctrl, &catalogue, &snippets, &q),
        }
    }

    fn free_rows(
        &self,
        ctrl: &NodeEffectsController,
        catalogue: &[CatalogueEntry],
        snippets: &[SnippetItem],
        q: &str,
    ) -> Vec<AddPopupRow> {
        let mut out = Vec::new();
        if q.is_empty() {
            if self.chip == "snippets" {
                if !snippets.is_empty() {
                    out.push(heading_row("Snippets"));
                    for s in snippets {
                        out.push(snippet_row(s, String::new()));
                    }
                }
                return out;
            }
            if self.chip == "all" {
                let recent = ctrl.recent();
                if !recent.is_empty() {
                    out.push(heading_row("Recently added"));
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
                out.push(heading_row("Snippets"));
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
                    desc_matches.push(node_row(
                        entry,
                        format!("{} · in its description", entry.category_title),
                    ));
                }
            }
        }
        if self.chip == "all" || self.chip == "snippets" {
            for s in snippets {
                let title = s.title.as_deref().unwrap_or(&s.name);
                if title.to_ascii_lowercase().contains(q) {
                    name_matches.push(snippet_row(s, "Snippet".to_owned()));
                }
            }
        }
        out.extend(name_matches);
        out.extend(desc_matches);
        out
    }

    pub fn select_first_item(&mut self, ctrl: &NodeEffectsController) {
        let rows = self.rows(ctrl);
        self.selected_index = rows
            .iter()
            .position(|r| r.kind != AddPopupRowKind::Heading)
            .unwrap_or(0);
    }

    pub fn current(&self, ctrl: &NodeEffectsController) -> Option<AddPopupRow> {
        let rows = self.rows(ctrl);
        rows.get(self.selected_index)
            .filter(|r| r.kind != AddPopupRowKind::Heading)
            .cloned()
            .or_else(|| {
                rows.into_iter()
                    .find(|r| r.kind != AddPopupRowKind::Heading)
            })
    }

    pub fn move_down(&mut self, ctrl: &NodeEffectsController) {
        let rows = self.rows(ctrl);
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

    pub fn move_up(&mut self, ctrl: &NodeEffectsController) {
        let rows = self.rows(ctrl);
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

    pub fn preview(&self, ctrl: &NodeEffectsController) -> Option<AddPopupPreview> {
        let row = self.current(ctrl)?;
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
                let noun = if count == 1 { "node" } else { "nodes" };
                let where_text = match tier {
                    "project" => "Saved in this project’s library.".to_owned(),
                    "plugin" => format!(
                        "From the {} plugin.",
                        row.snippet_plugin.as_deref().unwrap_or("plugin")
                    ),
                    _ => "Saved in your library.".to_owned(),
                };
                let summary = format!("{where_text} Its {count} {noun} go in as one group.");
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
    ) -> Option<String> {
        let row = self.current(ctrl)?;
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
            self.select_first_item(ctrl);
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

fn append_filtered_nodes(out: &mut Vec<AddPopupRow>, entries: &[&CatalogueEntry], q: &str) {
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
            desc_matches.push(node_row(
                entry,
                format!("{} · in its description", entry.category_title),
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

    pub fn move_button_label(&self) -> &'static str {
        match self.selected_tier.as_deref() {
            Some("project") => "Move to your library",
            _ => "Move to project",
        }
    }

    pub fn move_selected(&mut self, ctrl: &NodeEffectsController) -> bool {
        let (Some(tier), Some(name)) =
            (self.selected_tier.as_deref(), self.selected_name.as_deref())
        else {
            return false;
        };
        let target = if tier == "project" { "user" } else { "project" };
        if ctrl.library_holds(target, name) {
            self.problem = Some(if target == "project" {
                format!("This project already has “{name}”. Rename one of them, then move it.")
            } else {
                format!("Your library already has “{name}”. Rename one of them, then move it.")
            });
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

    pub fn commit_rename(&mut self, ctrl: &NodeEffectsController) -> bool {
        let (Some(tier), Some(from)) =
            (self.selected_tier.as_deref(), self.selected_name.as_deref())
        else {
            return false;
        };
        if let Some(err) = ctrl.library_name_problem(tier, from, &self.rename_text) {
            self.problem = Some(err);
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
