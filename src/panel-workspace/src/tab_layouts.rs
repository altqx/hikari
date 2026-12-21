use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{Context, Render, Window, div, prelude::*, px};
use gpui_component::dock::{DockAreaState, DockPlacement, DockState, PanelInfo, PanelState};
use hikari_dock::{
    ENVELOPE_SCHEMA_VERSION, FloatingPanelState, FloatingWindowState, SavedWindowBounds,
    WorkspaceEnvelope,
};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;
use serde::{Deserialize, Serialize};

pub const PRESET_EDITING: &str = "Editing";
pub const PRESET_TIMING: &str = "Timing";
pub const PRESET_TRANSLATION: &str = "Translation";
pub const PRESET_TYPESETTING: &str = "Typesetting";

pub const CORE_PANELS: &[&str] = &[
    "Video",
    "Audio",
    "Editor",
    "Grid",
    "Reference",
    "Timing",
    "Search",
    "Automation",
    "Original",
    "Log",
    "Spellchecker",
    "Styles",
    "Template",
    "Postprocessor",
    "QcNotes",
    "Review",
    "Agent",
    "NodeGraph",
    "NodeInspector",
    "NodeSources",
    "Explorer",
    "History",
    "Plugins",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelPlacementState {
    pub open_docked: Vec<String>,
    pub floating: Vec<String>,
    pub right_of_grid: Vec<String>,
}

impl PanelPlacementState {
    pub fn preset(name: &str) -> Self {
        let open_docked = match name {
            PRESET_TIMING => vec![
                "Audio".to_owned(),
                "Editor".to_owned(),
                "Grid".to_owned(),
                "Timing".to_owned(),
            ],
            PRESET_TRANSLATION => vec![
                "Video".to_owned(),
                "Editor".to_owned(),
                "Grid".to_owned(),
                "Reference".to_owned(),
            ],
            PRESET_TYPESETTING => vec![
                "Video".to_owned(),
                "Editor".to_owned(),
                "Grid".to_owned(),
                "Styles".to_owned(),
            ],
            _ => vec![
                "Video".to_owned(),
                "Audio".to_owned(),
                "Editor".to_owned(),
                "Grid".to_owned(),
            ],
        };
        Self {
            open_docked,
            floating: Vec::new(),
            right_of_grid: Vec::new(),
        }
    }

    pub fn is_open(&self, panel: &str) -> bool {
        self.open_docked.iter().any(|p| p == panel)
            || self.floating.iter().any(|p| p == panel)
            || self.right_of_grid.iter().any(|p| p == panel)
    }

    pub fn is_floating(&self, panel: &str) -> bool {
        self.floating.iter().any(|p| p == panel)
    }

    pub fn has_place(&self, panel: &str) -> bool {
        self.is_open(panel)
    }

    pub fn tab_count(&self, panel: &str) -> usize {
        self.open_docked
            .iter()
            .filter(|p| p.as_str() == panel)
            .count()
            + self.floating.iter().filter(|p| p.as_str() == panel).count()
            + self
                .right_of_grid
                .iter()
                .filter(|p| p.as_str() == panel)
                .count()
    }

    pub fn dock_right_of_grid(&self) -> Option<&str> {
        self.right_of_grid.last().map(String::as_str)
    }

    pub fn closed_panels(&self) -> Vec<String> {
        CORE_PANELS
            .iter()
            .filter(|&&p| !self.is_open(p))
            .map(|&p| p.to_owned())
            .collect()
    }

    pub fn open_once(&mut self, panel: &str) -> bool {
        if self.is_open(panel) {
            return false;
        }
        self.right_of_grid.push(panel.to_owned());
        true
    }

    pub fn close(&mut self, panel: &str) {
        self.open_docked.retain(|p| p != panel);
        self.floating.retain(|p| p != panel);
        self.right_of_grid.retain(|p| p != panel);
    }

    pub fn set_floating(&mut self, panel: &str, floating: bool) {
        if floating {
            self.open_docked.retain(|p| p != panel);
            self.right_of_grid.retain(|p| p != panel);
            if !self.floating.iter().any(|p| p == panel) {
                self.floating.push(panel.to_owned());
            }
        } else {
            self.floating.retain(|p| p != panel);
            if !self.open_docked.iter().any(|p| p == panel)
                && !self.right_of_grid.iter().any(|p| p == panel)
            {
                self.open_docked.push(panel.to_owned());
            }
        }
    }

    pub fn to_envelope(&self, preset: &str) -> WorkspaceEnvelope {
        let mut children: Vec<PanelState> = self
            .open_docked
            .iter()
            .map(|name| PanelState {
                panel_name: name.clone(),
                info: PanelInfo::panel(serde_json::Value::Null),
                ..PanelState::default()
            })
            .collect();
        if children.is_empty() {
            children.push(PanelState {
                panel_name: "Grid".to_owned(),
                info: PanelInfo::panel(serde_json::Value::Null),
                ..PanelState::default()
            });
        }
        let center = PanelState {
            info: PanelInfo::tabs(0),
            children,
            ..PanelState::default()
        };
        let right_dock = if self.right_of_grid.is_empty() {
            None
        } else {
            let right_children = self
                .right_of_grid
                .iter()
                .map(|name| PanelState {
                    panel_name: name.clone(),
                    info: PanelInfo::panel(serde_json::Value::Null),
                    ..PanelState::default()
                })
                .collect();
            Some(DockState::new(
                PanelState {
                    info: PanelInfo::tabs(0),
                    children: right_children,
                    ..PanelState::default()
                },
                DockPlacement::Right,
                px(280.0),
                true,
            ))
        };
        let dock = DockAreaState {
            version: None,
            center,
            left_dock: None,
            right_dock,
            bottom_dock: None,
        };
        let mut env = WorkspaceEnvelope::new(preset, dock);
        env.floating_windows = self
            .floating
            .iter()
            .enumerate()
            .map(|(idx, name)| {
                FloatingWindowState::from_legacy_panel(FloatingPanelState {
                    panel_name: name.clone(),
                    last_placement: DockPlacement::Center,
                    bounds: Some(SavedWindowBounds::default_floating(idx)),
                    open: true,
                    state: serde_json::Value::Null,
                })
            })
            .collect();
        env
    }

    pub fn from_envelope(env: &WorkspaceEnvelope) -> Self {
        let mut open_docked = Vec::new();
        collect_panel_names(&env.dock.center, &mut open_docked);
        if let Some(left) = &env.dock.left_dock {
            collect_panel_names(left.panel(), &mut open_docked);
        }
        if let Some(bottom) = &env.dock.bottom_dock {
            collect_panel_names(bottom.panel(), &mut open_docked);
        }
        let mut right_of_grid = Vec::new();
        if let Some(right) = &env.dock.right_dock {
            collect_panel_names(right.panel(), &mut right_of_grid);
        }
        let mut floating = Vec::new();
        for fw in env.resolved_floating_windows() {
            if !fw.open {
                continue;
            }
            let before = floating.len();
            collect_panel_names(&fw.dock.center, &mut floating);
            if let Some(left) = &fw.dock.left_dock {
                collect_panel_names(left.panel(), &mut floating);
            }
            if let Some(right) = &fw.dock.right_dock {
                collect_panel_names(right.panel(), &mut floating);
            }
            if let Some(bottom) = &fw.dock.bottom_dock {
                collect_panel_names(bottom.panel(), &mut floating);
            }
            if floating.len() == before {
                for fp in fw.panels {
                    if fp.open && !floating.contains(&fp.panel_name) {
                        floating.push(fp.panel_name);
                    }
                }
            }
        }
        Self {
            open_docked,
            floating,
            right_of_grid,
        }
    }
}

fn collect_panel_names(state: &PanelState, out: &mut Vec<String>) {
    match state.info {
        PanelInfo::Panel(_) => {
            if !state.panel_name.is_empty() {
                out.push(state.panel_name.clone());
            }
        }
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => {
            for child in &state.children {
                collect_panel_names(child, out);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTabLayoutRecord {
    pub path: String,
    pub preset: String,
    pub layout_json: String,
    pub floating_count: usize,
    pub closed_panels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSessionLayouts {
    pub closed: bool,
    pub active_index: usize,
    pub tabs: Vec<SessionTabLayoutRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnusableTabLayoutReason {
    MalformedJson,
    NewerSchema(usize),
    UnknownPanel(String),
    EngineRefused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabRestoreReport {
    pub restored: bool,
    pub preset: String,
    pub notice: String,
    pub backup_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct TabSlot {
    path: String,
    preset: String,
    state: PanelPlacementState,
}

pub type EngineRefusePredicate = Box<dyn Fn(&WorkspaceEnvelope) -> bool + Send + Sync>;

/// Manages per-tab panel arrangements, preset switching, session persistence, and fallback recovery.
pub struct TabLayoutSessionController {
    tabs: Vec<TabSlot>,
    active_index: usize,
    layout_file: PathBuf,
    known_panels: BTreeSet<String>,
    notice: String,
    closed_snapshot: Option<SavedSessionLayouts>,
    engine_refuse_predicate: Option<EngineRefusePredicate>,
}

impl TabLayoutSessionController {
    pub fn new(layout_file: impl Into<PathBuf>) -> Self {
        let known_panels = CORE_PANELS.iter().map(|&p| p.to_owned()).collect();
        Self {
            tabs: vec![TabSlot {
                path: String::new(),
                preset: PRESET_EDITING.to_owned(),
                state: PanelPlacementState::preset(PRESET_EDITING),
            }],
            active_index: 0,
            layout_file: layout_file.into(),
            known_panels,
            notice: String::new(),
            closed_snapshot: None,
            engine_refuse_predicate: None,
        }
    }

    pub fn set_engine_refuse_predicate(&mut self, predicate: EngineRefusePredicate) {
        self.engine_refuse_predicate = Some(predicate);
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active_preset(&self) -> &str {
        &self.tabs[self.active_index].preset
    }

    pub fn active_state(&self) -> &PanelPlacementState {
        &self.tabs[self.active_index].state
    }

    pub fn active_state_mut(&mut self) -> &mut PanelPlacementState {
        &mut self.tabs[self.active_index].state
    }

    pub fn notice(&self) -> &str {
        &self.notice
    }

    pub fn apply_preset(&mut self, preset: &str) {
        let slot = &mut self.tabs[self.active_index];
        slot.preset = preset.to_owned();
        slot.state = PanelPlacementState::preset(preset);
    }

    pub fn open_panel_once(&mut self, panel: &str) -> bool {
        self.tabs[self.active_index].state.open_once(panel)
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        self.active_index = index;
        true
    }

    pub fn add_tab(&mut self, path: impl Into<String>, tl_mode: bool) -> usize {
        let (preset, state) = if tl_mode {
            (
                PRESET_TRANSLATION.to_owned(),
                PanelPlacementState::preset(PRESET_TRANSLATION),
            )
        } else {
            let cur = &self.tabs[self.active_index];
            (cur.preset.clone(), cur.state.clone())
        };
        self.tabs.push(TabSlot {
            path: path.into(),
            preset,
            state,
        });
        self.active_index = self.tabs.len() - 1;
        self.active_index
    }

    /// Opens a batch of files, reusing an untouched initial tab while preserving its live arrangement.
    pub fn open_dropped_files(&mut self, files: &[(String, bool)]) {
        let mut reused_initial = self.tabs.len() == 1 && self.tabs[0].path.is_empty();
        for (path, tl_mode) in files {
            if reused_initial {
                self.tabs[0].path = path.clone();
                if *tl_mode {
                    self.tabs[0].preset = PRESET_TRANSLATION.to_owned();
                    self.tabs[0].state = PanelPlacementState::preset(PRESET_TRANSLATION);
                }
                self.active_index = 0;
                reused_initial = false;
            } else {
                self.add_tab(path.clone(), *tl_mode);
            }
        }
    }

    pub fn snapshot_session(&self, closed: bool) -> SavedSessionLayouts {
        if closed && let Some(snap) = &self.closed_snapshot {
            return snap.clone();
        }
        let tabs = self
            .tabs
            .iter()
            .map(|slot| {
                let env = slot.state.to_envelope(&slot.preset);
                let layout_json = env.to_compact_json().unwrap_or_default();
                SessionTabLayoutRecord {
                    path: slot.path.clone(),
                    preset: slot.preset.clone(),
                    layout_json,
                    floating_count: slot.state.floating.len(),
                    closed_panels: slot.state.closed_panels(),
                }
            })
            .collect();
        SavedSessionLayouts {
            closed,
            active_index: self.active_index,
            tabs,
        }
    }

    /// Snapshots the live shown arrangement on window close before panels are torn down.
    pub fn close_window_and_snapshot(&mut self) -> SavedSessionLayouts {
        let snap = self.snapshot_session(true);
        self.closed_snapshot = Some(snap.clone());
        for slot in &mut self.tabs {
            slot.state.open_docked.clear();
            slot.state.floating.clear();
            slot.state.right_of_grid.clear();
        }
        snap
    }

    pub fn load_session(
        &mut self,
        session: &SavedSessionLayouts,
        i18n: &I18n,
    ) -> Vec<TabRestoreReport> {
        self.notice.clear();
        self.closed_snapshot = None;
        let mut next_tabs = Vec::with_capacity(session.tabs.len());
        let mut reports = Vec::with_capacity(session.tabs.len());
        for rec in &session.tabs {
            let (slot, report) = self.restore_tab_record(rec, i18n);
            if !report.notice.is_empty() {
                self.notice = report.notice.clone();
            }
            next_tabs.push(slot);
            reports.push(report);
        }
        if !next_tabs.is_empty() {
            self.tabs = next_tabs;
            self.active_index = session.active_index.min(self.tabs.len() - 1);
        }
        reports
    }

    fn restore_tab_record(
        &self,
        rec: &SessionTabLayoutRecord,
        i18n: &I18n,
    ) -> (TabSlot, TabRestoreReport) {
        match self.validate_raw_layout(&rec.layout_json) {
            Ok(env) => {
                let state = PanelPlacementState::from_envelope(&env);
                let preset = env.preset.clone();
                (
                    TabSlot {
                        path: rec.path.clone(),
                        preset: preset.clone(),
                        state,
                    },
                    TabRestoreReport {
                        restored: true,
                        preset,
                        notice: String::new(),
                        backup_path: None,
                    },
                )
            }
            Err(reason) => {
                let backup = PathBuf::from(format!(
                    "{}.tab.unrestored",
                    self.layout_file.to_string_lossy()
                ));
                if let Some(parent) = backup.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::write(&backup, rec.layout_json.as_bytes());
                let notice = format_unrestored_notice(i18n, &rec.path, &reason, &backup);
                (
                    TabSlot {
                        path: rec.path.clone(),
                        preset: PRESET_EDITING.to_owned(),
                        state: PanelPlacementState::preset(PRESET_EDITING),
                    },
                    TabRestoreReport {
                        restored: false,
                        preset: PRESET_EDITING.to_owned(),
                        notice,
                        backup_path: Some(backup),
                    },
                )
            }
        }
    }

    fn validate_raw_layout(&self, raw: &str) -> Result<WorkspaceEnvelope, UnusableTabLayoutReason> {
        let value: serde_json::Value =
            serde_json::from_str(raw).map_err(|_| UnusableTabLayoutReason::MalformedJson)?;
        let Some(obj) = value.as_object() else {
            return Err(UnusableTabLayoutReason::MalformedJson);
        };
        let schema_v = obj
            .get("schema")
            .or_else(|| obj.get("version"))
            .and_then(|v| v.as_u64())
            .map(|v| v as usize);
        if let Some(v) = schema_v
            && v > ENVELOPE_SCHEMA_VERSION
        {
            return Err(UnusableTabLayoutReason::NewerSchema(v));
        }
        if let Some(panels) = obj.get("panels").and_then(|v| v.as_array()) {
            for p in panels {
                if let Some(name) = p.as_str()
                    && !self.known_panels.contains(name)
                {
                    return Err(UnusableTabLayoutReason::UnknownPanel(name.to_owned()));
                }
            }
        }
        let env: WorkspaceEnvelope =
            serde_json::from_value(value).map_err(|_| UnusableTabLayoutReason::EngineRefused)?;
        if env.version > ENVELOPE_SCHEMA_VERSION {
            return Err(UnusableTabLayoutReason::NewerSchema(env.version));
        }
        let state = PanelPlacementState::from_envelope(&env);
        let mut names = HashSet::new();
        for n in state
            .open_docked
            .iter()
            .chain(state.floating.iter())
            .chain(state.right_of_grid.iter())
        {
            names.insert(n.as_str());
        }
        for name in names {
            if !self.known_panels.contains(name) {
                return Err(UnusableTabLayoutReason::UnknownPanel(name.to_owned()));
            }
        }
        if self
            .engine_refuse_predicate
            .as_ref()
            .is_some_and(|pred| pred(&env))
        {
            return Err(UnusableTabLayoutReason::EngineRefused);
        }
        Ok(env)
    }
}

fn format_unrestored_notice(
    i18n: &I18n,
    tab_path: &str,
    reason: &UnusableTabLayoutReason,
    backup_path: &Path,
) -> String {
    let reason_text = match reason {
        UnusableTabLayoutReason::MalformedJson => {
            i18n.get("workspace-it-is-not-a-layout").into_owned()
        }
        UnusableTabLayoutReason::NewerSchema(_) => {
            i18n.get("workspace-it-was-written-by-a").into_owned()
        }
        UnusableTabLayoutReason::UnknownPanel(panel) => {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(panel.clone()));
            i18n.format("workspace-it-names-an-unknown-panel", &args)
        }
        UnusableTabLayoutReason::EngineRefused => i18n
            .get("workspace-the-docking-engine-could-not")
            .into_owned(),
    };

    let head = if matches!(reason, UnusableTabLayoutReason::EngineRefused) || tab_path.is_empty() {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(reason_text));
        i18n.format("workspace-the-panel-layout-of-this", &args)
    } else {
        let name = Path::new(&tab_path.replace('\\', "/"))
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tab_path.to_owned());
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(name));
        args.set("arg2", FluentValue::from(reason_text));
        i18n.format("workspace-the-panel-layout-of-was", &args)
    };

    let mut backup_args = FluentArgs::new();
    backup_args.set(
        "arg1",
        FluentValue::from(backup_path.to_string_lossy().into_owned()),
    );
    let kept = i18n.format("workspace-the-layout-is-kept-at", &backup_args);
    format!("{head} {kept}")
}

/// Thin L3 view displaying the active tab's layout preset name and any restore notice.
pub struct TabLayoutsBar {
    preset_label: String,
    notice: String,
}

impl TabLayoutsBar {
    pub fn new(i18n: &I18n, preset: &str, notice: impl Into<String>) -> Self {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(preset.to_owned()));
        Self {
            preset_label: i18n.format("workspace-layout", &args),
            notice: notice.into(),
        }
    }

    pub fn preset_label(&self) -> &str {
        &self.preset_label
    }

    pub fn notice(&self) -> &str {
        &self.notice
    }
}

impl Render for TabLayoutsBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let warn = colour_to_rgba(roles.warning());

        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[2]))
            .px(px(ThemeMetrics::SPACING[1]))
            .bg(bg)
            .text_color(text)
            .child(self.preset_label.clone());
        if !self.notice.is_empty() {
            bar = bar.child(div().text_color(warn).child(self.notice.clone()));
        }
        bar
    }
}
