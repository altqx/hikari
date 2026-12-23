use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_dock::geometry::ScreenRect;
use hikari_document::{
    Document, DocumentSession, DocumentStore, LAYOUT_KEY, RecoveryContent, RecoveryStore,
    SubtitleDocument, SubtitleFormat, atomic_write,
};
use hikari_hotkeys::{HotkeyWindow, hotkey_id_of, is_retired_hotkey};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::tiers::Tier;
use hikari_workspace::file_write_queue::FileWriteQueue;
use hikari_workspace::side_bars::{SideBarId, SideBars, side_of};
use hikari_workspace::{Session, SessionTab, decode_session_bytes, parse_session};
use serde_json::{Map, Value, json};

use crate::arrangement::{
    BUILTIN_PRESETS, LayoutPoint, LayoutRect, MAX_LAYOUT_BYTES, MAX_NAME_LENGTH, PANEL_IDS,
    SAVED_LAYOUTS_SCHEMA, ShellWindowNames, WorkspaceArrangement, build_envelope,
    keep_floating_payload_on_screens, main_window_position_bytes, move_windows,
    parse_envelope_payload, plugin_panel_info, plugin_panels_in, preset_label, preset_mode,
};
use crate::presets::{PRESET_EDITING, PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING};

pub const SETTLED_SAVE_DELAY_MS: u64 = 2000;
const LEGACY_LAYOUT_KEY: &[u8] = b"Layout";
const MAX_SUBTITLE_READ_BYTES: usize = 64 * 1024 * 1024;

/// State of a docked or floating tab group hosted inside [`DockHostModel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedGroup {
    pub panels: Vec<String>,
    pub current: String,
    pub floating: bool,
    pub floating_window: Option<usize>,
}

/// Summary of one floating window hosting one or more panel groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedFloatingWindow {
    pub groups: Vec<String>,
    pub rect: LayoutRect,
}

/// State of a single panel hosted inside [`DockHostModel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedPanel {
    pub id: String,
    pub open: bool,
    pub floating: bool,
    pub floating_rect: LayoutRect,
    pub group_id: String,
}

/// Lightweight dock host model used by [`WorkspaceLayoutController`] to track window geometry,
/// open/closed/floating panels, tab groups, focus, video playback, and reference-follows-grid coupling.
#[derive(Debug, Clone)]
pub struct DockHostModel {
    pub main_rect: LayoutRect,
    pub screens: Vec<ScreenRect>,
    pub panels: BTreeMap<String, HostedPanel>,
    pub groups: Vec<HostedGroup>,
    pub floating_windows: Vec<HostedFloatingWindow>,
    pub focused_panel: String,
    pub video_playing: bool,
    pub has_reference: bool,
    pub hidden: bool,
    pub names: ShellWindowNames,
}

impl Default for DockHostModel {
    fn default() -> Self {
        Self::new(0)
    }
}

impl DockHostModel {
    pub fn new(window: usize) -> Self {
        let mut panels = BTreeMap::new();
        for (idx, &id) in PANEL_IDS.iter().enumerate() {
            let open = matches!(id, "Video" | "Audio" | "Editor" | "Grid");
            panels.insert(
                id.to_owned(),
                HostedPanel {
                    id: id.to_owned(),
                    open,
                    floating: false,
                    floating_rect: LayoutRect::new(120 + (idx as i32) * 16, 120, 420, 300),
                    group_id: format!("g-{id}"),
                },
            );
        }
        Self {
            main_rect: LayoutRect::new(100, 80, 1280, 800),
            screens: vec![ScreenRect::new(0, 0, 1920, 1080)],
            panels,
            groups: Vec::new(),
            floating_windows: Vec::new(),
            focused_panel: "Grid".to_owned(),
            video_playing: false,
            has_reference: false,
            hidden: false,
            names: ShellWindowNames::new(window),
        }
    }

    pub fn ensure_panel(&mut self, id: &str) {
        self.panels
            .entry(id.to_owned())
            .or_insert_with(|| HostedPanel {
                id: id.to_owned(),
                open: false,
                floating: false,
                floating_rect: LayoutRect::new(160, 140, 420, 300),
                group_id: format!("g-{id}"),
            });
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.panels.get(id).is_some_and(|p| p.open)
    }

    pub fn is_floating(&self, id: &str) -> bool {
        self.panels.get(id).is_some_and(|p| p.open && p.floating)
    }

    pub fn any_panel_floats(&self) -> bool {
        self.panels.values().any(|p| p.open && p.floating)
    }

    pub fn floating_window_count(&self) -> usize {
        if !self.floating_windows.is_empty() {
            self.floating_windows.len()
        } else {
            self.panels
                .values()
                .filter(|p| p.open && p.floating)
                .count()
        }
    }

    /// Returns the active tab groups (either explicitly restored/tabbed or one group per open panel).
    pub fn active_groups(&self) -> Vec<HostedGroup> {
        if !self.groups.is_empty() {
            return self.groups.clone();
        }
        self.panels
            .values()
            .filter(|p| p.open)
            .map(|p| HostedGroup {
                panels: vec![p.id.clone()],
                current: p.id.clone(),
                floating: p.floating,
                floating_window: p.floating.then_some(0),
            })
            .collect()
    }

    /// Returns true when `panel` is the active tab of its group.
    pub fn is_current_tab(&self, panel: &str) -> bool {
        self.active_groups().iter().any(|g| g.current == panel)
    }

    /// Returns true when `a` and `b` share the same tab group.
    pub fn are_tabbed_together(&self, a: &str, b: &str) -> bool {
        self.active_groups()
            .iter()
            .any(|g| g.panels.iter().any(|p| p == a) && g.panels.iter().any(|p| p == b))
    }

    /// Opens `panel` tabbed into the same group as `onto`, optionally making `panel` the current tab.
    pub fn tab_panel_with(&mut self, panel: &str, onto: &str, make_current: bool) {
        self.ensure_panel(panel);
        self.ensure_panel(onto);
        if self.groups.is_empty() {
            self.groups = self.active_groups();
        }
        for g in &mut self.groups {
            g.panels.retain(|p| p != panel);
        }
        self.groups.retain(|g| !g.panels.is_empty());
        if let Some(target) = self
            .groups
            .iter_mut()
            .find(|g| g.panels.iter().any(|p| p == onto))
        {
            target.panels.push(panel.to_owned());
            if make_current {
                target.current = panel.to_owned();
            }
            let floating = target.floating;
            if let Some(p) = self.panels.get_mut(panel) {
                p.open = true;
                p.floating = floating;
            }
        } else {
            if let Some(p) = self.panels.get_mut(onto) {
                p.open = true;
                p.floating = false;
            }
            if let Some(p) = self.panels.get_mut(panel) {
                p.open = true;
                p.floating = false;
            }
            self.groups.push(HostedGroup {
                panels: vec![onto.to_owned(), panel.to_owned()],
                current: if make_current {
                    panel.to_owned()
                } else {
                    onto.to_owned()
                },
                floating: false,
                floating_window: None,
            });
        }
        self.sync_side_effects();
    }

    /// Produces a deterministic structural snapshot matching `layout-fixtures/*/expected-*.json`.
    pub fn describe_docking(&self, preset: &str) -> Value {
        let mut groups: Vec<Value> = self
            .active_groups()
            .into_iter()
            .map(|g| {
                json!({
                    "panels": g.panels,
                    "current": g.current,
                    "floating": g.floating,
                })
            })
            .collect();
        groups.sort_by_key(|v| serde_json::to_string(&v["panels"]).unwrap_or_default());

        let mut floating: Vec<Value> = if !self.floating_windows.is_empty() {
            self.floating_windows
                .iter()
                .map(|fw| {
                    json!({
                        "groups": fw.groups,
                        "width": fw.rect.width,
                        "height": fw.rect.height,
                    })
                })
                .collect()
        } else {
            self.panels
                .values()
                .filter(|p| p.open && p.floating)
                .map(|p| {
                    json!({
                        "groups": [p.id],
                        "width": p.floating_rect.width,
                        "height": p.floating_rect.height,
                    })
                })
                .collect()
        };
        floating.sort_by_key(|v| serde_json::to_string(&v["groups"]).unwrap_or_default());

        let closed: Vec<&str> = PANEL_IDS
            .iter()
            .copied()
            .filter(|id| !self.is_open(id))
            .collect();

        json!({
            "preset": preset,
            "window": {
                "width": self.main_rect.width,
                "height": self.main_rect.height,
            },
            "groups": groups,
            "floatingWindows": floating,
            "closed": closed,
        })
    }

    pub fn set_open(&mut self, id: &str, open: bool) {
        self.ensure_panel(id);
        self.groups.clear();
        self.floating_windows.clear();
        if let Some(p) = self.panels.get_mut(id) {
            p.open = open;
            if !open {
                p.floating = false;
            }
        }
        self.sync_side_effects();
    }

    pub fn set_floating(&mut self, id: &str, floating: bool) {
        self.ensure_panel(id);
        self.groups.clear();
        self.floating_windows.clear();
        if let Some(p) = self.panels.get_mut(id) {
            if floating {
                p.open = true;
            }
            p.floating = floating;
        }
    }

    pub fn set_floating_rect(&mut self, id: &str, rect: LayoutRect) {
        self.ensure_panel(id);
        if let Some(p) = self.panels.get_mut(id) {
            p.floating_rect = rect;
        }
    }

    pub fn floating_rect(&self, id: &str) -> Option<LayoutRect> {
        self.panels
            .get(id)
            .filter(|p| p.open && p.floating)
            .map(|p| p.floating_rect)
    }

    pub fn set_has_reference(&mut self, has_reference: bool) {
        self.has_reference = has_reference;
        if has_reference && self.is_open("Grid") {
            if let Some(p) = self.panels.get_mut("Reference") {
                p.open = true;
            }
        } else if !has_reference && let Some(p) = self.panels.get_mut("Reference") {
            p.open = false;
        }
    }

    pub fn set_focus(&mut self, panel: &str) {
        if self.is_open(panel) {
            self.focused_panel = panel.to_owned();
        }
    }

    pub fn sync_side_effects(&mut self) {
        if !self.is_open("Video") {
            self.video_playing = false;
        }
        if self.has_reference {
            let grid_open = self.is_open("Grid");
            if let Some(ref_panel) = self.panels.get_mut("Reference") {
                ref_panel.open = grid_open;
            }
        }
        if !self.is_open(&self.focused_panel) {
            if self.is_open("Grid") {
                self.focused_panel = "Grid".to_owned();
            } else if let Some(first_open) = self.panels.values().find(|p| p.open) {
                self.focused_panel = first_open.id.clone();
            }
        }
    }

    /// Serializes the current dock state into a valid layout payload (window-0 stored names).
    pub fn serialize_payload(&self) -> Vec<u8> {
        let mut main_frames = Map::new();
        let mut main_children = Vec::new();
        let mut floating_windows = Vec::new();
        let mut all_docks = Vec::new();
        let mut closed_docks = Vec::new();

        let docked_open: Vec<&HostedPanel> = self
            .panels
            .values()
            .filter(|p| p.open && !p.floating)
            .collect();
        let floated_open: Vec<&HostedPanel> = self
            .panels
            .values()
            .filter(|p| p.open && p.floating)
            .collect();

        let share = if docked_open.is_empty() {
            1.0
        } else {
            1.0 / (docked_open.len() as f64)
        };
        let item_w = if docked_open.is_empty() {
            self.main_rect.width
        } else {
            (self.main_rect.width / (docked_open.len() as i32)).max(1)
        };

        for (i, panel) in docked_open.iter().enumerate() {
            let fid = format!("f-{}", panel.id);
            main_frames.insert(
                fid.clone(),
                json!({
                    "id": fid,
                    "isNull": false,
                    "options": 0,
                    "currentTabIndex": 0,
                    "dockWidgets": [{ "uniqueName": panel.id }],
                }),
            );
            main_children.push(json!({
                "isContainer": false,
                "isVisible": true,
                "guestId": fid,
                "sizingInfo": {
                    "geometry": {
                        "x": (i as i32) * item_w,
                        "y": 0,
                        "width": item_w,
                        "height": self.main_rect.height.max(1),
                    },
                    "percentageWithinParent": share,
                }
            }));
        }

        let mut float_index_by_panel = BTreeMap::new();
        for (fidx, panel) in floated_open.iter().enumerate() {
            float_index_by_panel.insert(panel.id.as_str(), fidx as i64);
            let fid = format!("ff-{}", panel.id);
            let mut frames = Map::new();
            frames.insert(
                fid.clone(),
                json!({
                    "id": fid,
                    "isNull": false,
                    "options": 0,
                    "currentTabIndex": 0,
                    "dockWidgets": [{ "uniqueName": panel.id }],
                }),
            );
            let r = panel.floating_rect;
            floating_windows.push(json!({
                "parentIndex": 0,
                "parentMainWindowName": "Classic",
                "affinities": [],
                "geometry": { "x": r.x, "y": r.y, "width": r.width, "height": r.height },
                "normalGeometry": { "x": r.x, "y": r.y, "width": r.width, "height": r.height },
                "multiSplitterLayout": {
                    "frames": frames,
                    "layout": {
                        "isContainer": true,
                        "isVisible": true,
                        "orientation": 1,
                        "children": [{
                            "isContainer": false,
                            "isVisible": true,
                            "guestId": fid,
                            "sizingInfo": {
                                "geometry": { "x": 0, "y": 0, "width": r.width, "height": r.height },
                                "percentageWithinParent": 1.0,
                            }
                        }]
                    }
                }
            }));
        }

        for panel in self.panels.values() {
            let mut placeholders = Vec::new();
            if let Some(&fidx) = float_index_by_panel.get(panel.id.as_str()) {
                placeholders.push(json!({
                    "isFloatingWindow": true,
                    "indexOfFloatingWindow": fidx,
                    "itemIndex": 0,
                }));
            } else {
                placeholders.push(json!({
                    "isFloatingWindow": false,
                    "mainWindowUniqueName": "Classic",
                    "itemIndex": 0,
                }));
            }
            let r = panel.floating_rect;
            all_docks.push(json!({
                "uniqueName": panel.id,
                "affinities": [],
                "lastPosition": {
                    "tabIndex": 0,
                    "lastFloatingGeometry": { "x": r.x, "y": r.y, "width": r.width, "height": r.height },
                    "placeholders": placeholders,
                }
            }));
            if !panel.open {
                closed_docks.push(Value::String(panel.id.clone()));
            }
        }

        let main_window = json!({
            "uniqueName": "Classic",
            "affinities": [],
            "geometry": {
                "x": self.main_rect.x,
                "y": self.main_rect.y,
                "width": self.main_rect.width,
                "height": self.main_rect.height,
            },
            "normalGeometry": {
                "x": self.main_rect.x,
                "y": self.main_rect.y,
                "width": self.main_rect.width,
                "height": self.main_rect.height,
            },
            "multiSplitterLayout": {
                "frames": main_frames,
                "layout": {
                    "isContainer": true,
                    "isVisible": true,
                    "orientation": 1,
                    "children": main_children,
                }
            }
        });

        let payload = json!({
            "serializationVersion": 3,
            "mainWindows": [main_window],
            "floatingWindows": floating_windows,
            "allDockWidgets": all_docks,
            "closedDockWidgets": closed_docks,
        });
        let engine_bytes = self
            .names
            .to_engine(&serde_json::to_vec(&payload).unwrap_or_default());
        self.names.to_stored(&engine_bytes)
    }

    /// Restores the dock state from a validated stored payload JSON blob.
    pub fn restore_payload(&mut self, payload: &[u8], in_place: bool) -> bool {
        let engine_bytes = self.names.to_engine(payload);
        let stored_bytes = self.names.to_stored(&engine_bytes);
        let (clamped, _) = keep_floating_payload_on_screens(&stored_bytes, &self.screens, 80, 30);
        let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&clamped) else {
            return false;
        };
        let Some(Value::Array(mains)) = root.get("mainWindows") else {
            return false;
        };
        let Some(main_obj) = mains.first().and_then(Value::as_object) else {
            return false;
        };
        if !in_place && let Some(geom) = main_obj.get("geometry").and_then(Value::as_object) {
            let w = geom.get("width").and_then(Value::as_i64).unwrap_or(0) as i32;
            let h = geom.get("height").and_then(Value::as_i64).unwrap_or(0) as i32;
            if w > 0 && h > 0 {
                self.main_rect = LayoutRect::new(
                    geom.get("x").and_then(Value::as_i64).unwrap_or(0) as i32,
                    geom.get("y").and_then(Value::as_i64).unwrap_or(0) as i32,
                    w,
                    h,
                );
            }
        }

        for dock in plugin_panels_in(&root) {
            self.ensure_panel(&dock);
        }
        for panel in self.panels.values_mut() {
            panel.open = false;
            panel.floating = false;
        }
        self.groups.clear();
        self.floating_windows.clear();

        let extract_frame_group =
            |frame: &Value, floating: bool, fw_idx: Option<usize>| -> Option<HostedGroup> {
                let fobj = frame.as_object()?;
                let docks = fobj.get("dockWidgets").and_then(Value::as_array)?;
                let mut names = Vec::with_capacity(docks.len());
                for d in docks {
                    let name = d
                        .as_object()
                        .and_then(|o| o.get("uniqueName"))
                        .and_then(Value::as_str)
                        .or_else(|| d.as_str())
                        .unwrap_or_default();
                    if !name.is_empty() {
                        names.push(name.to_owned());
                    }
                }
                if names.is_empty() {
                    return None;
                }
                let cur_idx = fobj
                    .get("currentTabIndex")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let current = names
                    .get(cur_idx)
                    .or_else(|| names.first())
                    .cloned()
                    .unwrap_or_default();
                Some(HostedGroup {
                    panels: names,
                    current,
                    floating,
                    floating_window: fw_idx,
                })
            };

        if let Some(frames) = main_obj
            .get("multiSplitterLayout")
            .and_then(Value::as_object)
            .and_then(|s| s.get("frames"))
            .and_then(Value::as_object)
        {
            for frame in frames.values() {
                if let Some(group) = extract_frame_group(frame, false, None) {
                    for name in &group.panels {
                        self.ensure_panel(name);
                        if let Some(p) = self.panels.get_mut(name) {
                            p.open = true;
                            p.floating = false;
                        }
                    }
                    self.groups.push(group);
                }
            }
        }

        if let Some(Value::Array(floats)) = root.get("floatingWindows") {
            for (fw_idx, fw) in floats.iter().enumerate() {
                let Some(fobj) = fw.as_object() else {
                    continue;
                };
                let rect = fobj
                    .get("geometry")
                    .and_then(Value::as_object)
                    .map(|g| {
                        LayoutRect::new(
                            g.get("x").and_then(Value::as_i64).unwrap_or(100) as i32,
                            g.get("y").and_then(Value::as_i64).unwrap_or(100) as i32,
                            g.get("width").and_then(Value::as_i64).unwrap_or(420).max(1) as i32,
                            g.get("height")
                                .and_then(Value::as_i64)
                                .unwrap_or(300)
                                .max(1) as i32,
                        )
                    })
                    .unwrap_or(LayoutRect::new(100, 100, 420, 300));
                let mut members = Vec::new();
                if let Some(frames) = fobj
                    .get("multiSplitterLayout")
                    .and_then(Value::as_object)
                    .and_then(|s| s.get("frames"))
                    .and_then(Value::as_object)
                {
                    for frame in frames.values() {
                        if let Some(group) = extract_frame_group(frame, true, Some(fw_idx)) {
                            if let Some(first) = group.panels.first() {
                                members.push(first.clone());
                            }
                            for name in &group.panels {
                                self.ensure_panel(name);
                                if let Some(p) = self.panels.get_mut(name) {
                                    p.open = true;
                                    p.floating = true;
                                    p.floating_rect = rect;
                                }
                            }
                            self.groups.push(group);
                        }
                    }
                }
                if !members.is_empty() {
                    self.floating_windows.push(HostedFloatingWindow {
                        groups: members,
                        rect,
                    });
                }
            }
        }

        self.sync_side_effects();
        true
    }

    /// Ensures every open floating panel has a reachable title strip (`>= 80px` wide) on screens.
    pub fn keep_floating_panels_on_screen(&mut self) -> usize {
        if self.screens.is_empty() {
            return 0;
        }
        let primary = self.screens[0];
        let mut moved = 0usize;
        for panel in self.panels.values_mut() {
            if !panel.open || !panel.floating {
                continue;
            }
            let r = panel.floating_rect;
            let strip = ScreenRect::new(r.x, r.y, r.width, 30.min(r.height));
            let reachable = self
                .screens
                .iter()
                .any(|s| s.intersected(strip).width >= 80);
            if !reachable {
                let w = r.width.min(primary.width).max(1);
                let h = r.height.min(primary.height).max(1);
                let max_x = (primary.x + primary.width - w).max(primary.x);
                let max_y = (primary.y + primary.height - h).max(primary.y);
                panel.floating_rect = LayoutRect::new(
                    r.x.clamp(primary.x, max_x),
                    r.y.clamp(primary.y, max_y),
                    w,
                    h,
                );
                moved += 1;
            }
        }
        moved
    }

    /// Applies one of the built-in presets on top of a base payload.
    pub fn apply_preset_panels(
        &mut self,
        preset: &str,
        default_payload: &[u8],
        in_place: bool,
    ) -> bool {
        if !self.restore_payload(default_payload, in_place) {
            return false;
        }
        match preset {
            PRESET_TIMING => self.set_open("Video", false),
            PRESET_TRANSLATION | PRESET_TYPESETTING => self.set_open("Audio", false),
            _ => {}
        }
        self.sync_side_effects();
        true
    }
}

/// Tier of a saved layout row shown in menus and the Manage Layouts dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedLayoutTier {
    Project,
    Mine,
    Plugin,
}

impl SavedLayoutTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Mine => "mine",
            Self::Plugin => "plugin",
        }
    }
}

/// Plugin-provided read-only layout descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginLayoutSource {
    pub title: String,
    pub plugin_name: String,
    pub path: PathBuf,
}

/// Public row describing one saved or plugin layout in UI lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedLayoutRow {
    pub name: String,
    pub usable: bool,
    pub problem: String,
    pub tier: SavedLayoutTier,
    pub hidden: bool,
    pub icon_role: String,
}

/// Menu item state for lock-aware layout commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutMenuItem {
    pub id: String,
    pub enabled: bool,
    pub checked: bool,
    pub reason: String,
}

/// Choice for how a newly added tab receives its initial arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabStart {
    Copy,
    Translation,
}

/// Clash entry reported when copying or moving a saved layout to the other tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutClash {
    pub name: String,
    pub suggestion: String,
}

/// Resolution choice for a layout clash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutClashChoice {
    Replace,
    Skip,
    Rename(String),
}

#[derive(Debug, Clone)]
struct SavedLayoutRecord {
    name: String,
    arrangement: Option<WorkspaceArrangement>,
    problem: String,
    raw_record: Map<String, Value>,
    tier: Tier,
    hidden: bool,
}

#[derive(Debug, Clone)]
struct PluginLayoutRecord {
    name: String,
    arrangement: Option<WorkspaceArrangement>,
    problem: String,
}

#[derive(Debug, Clone, Default)]
struct TabSlot {
    arrangement: Option<WorkspaceArrangement>,
    unplaced: bool,
}

#[derive(Debug, Clone)]
struct SavedLayoutsSnapshot {
    saved: Vec<SavedLayoutRecord>,
    tabs: BTreeMap<u64, TabSlot>,
    layout: String,
    last_saved: Vec<u8>,
}

/// Controller managing workspace layout persistence, backups, settled saves, saved layouts
/// (Project / Mine / Plugin tiers), per-tab arrangements, file-embedded layouts, and layout locking.
pub struct WorkspaceLayoutController {
    layout_file: Option<PathBuf>,
    saved_file: Option<PathBuf>,
    project_saved_file: Option<PathBuf>,
    host: DockHostModel,
    i18n: I18n,
    default_payload: Vec<u8>,
    preset: String,
    layout: String,
    locked: bool,
    loaded: bool,
    arranged: bool,
    file_locked: bool,
    saved_locked: bool,
    project_locked: bool,
    plugin_layouts_pending: bool,
    last_saved: Vec<u8>,
    panel_notices: Vec<String>,
    saved_notices: Vec<String>,
    reserved_names: Vec<String>,
    saved: Vec<SavedLayoutRecord>,
    plugin_sources: Vec<PluginLayoutSource>,
    plugin_layouts: Vec<PluginLayoutRecord>,
    tabs: BTreeMap<u64, TabSlot>,
    current_tab: Option<u64>,
    dirty_since_ms: Option<u64>,
    serialisations: Arc<AtomicU64>,
    writes: FileWriteQueue,
    side_bars: SideBars,
}

impl WorkspaceLayoutController {
    pub fn new(
        layout_file: Option<PathBuf>,
        saved_layouts_file: Option<PathBuf>,
        i18n: I18n,
    ) -> Self {
        let saved_file = saved_layouts_file.or_else(|| {
            layout_file
                .as_ref()
                .and_then(|p| p.parent())
                .map(|dir| dir.join("layouts.json"))
        });
        let mut ctrl = Self {
            layout_file,
            saved_file,
            project_saved_file: None,
            host: DockHostModel::new(0),
            i18n,
            default_payload: Vec::new(),
            preset: PRESET_EDITING.to_owned(),
            layout: String::new(),
            locked: false,
            loaded: false,
            arranged: false,
            file_locked: false,
            saved_locked: false,
            project_locked: false,
            plugin_layouts_pending: false,
            last_saved: Vec::new(),
            panel_notices: Vec::new(),
            saved_notices: Vec::new(),
            reserved_names: Vec::new(),
            saved: Vec::new(),
            plugin_sources: Vec::new(),
            plugin_layouts: Vec::new(),
            tabs: BTreeMap::new(),
            current_tab: None,
            dirty_since_ms: None,
            serialisations: Arc::new(AtomicU64::new(0)),
            writes: FileWriteQueue::new(),
            side_bars: SideBars::default(),
        };
        ctrl.read_saved_layouts();
        ctrl
    }

    pub fn set_shell_window(&mut self, window: usize) {
        self.host.names = ShellWindowNames::new(window);
    }

    pub fn names(&self) -> ShellWindowNames {
        self.host.names
    }

    pub fn host(&self) -> &DockHostModel {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut DockHostModel {
        &mut self.host
    }

    pub fn side_bars(&self) -> &SideBars {
        &self.side_bars
    }

    pub fn set_side_bars(&mut self, bars: SideBars) {
        self.side_bars = bars;
    }

    pub fn in_side_bar(&self, panel: &str) -> bool {
        side_of(&self.side_bars, panel).is_some()
    }

    /// Returns true when `panel` is visibly shown either docked/floating or as the active tab of an
    /// expanded side bar.
    pub fn panel_shown(&self, panel: &str) -> bool {
        if self.host.is_open(panel) {
            return true;
        }
        match side_of(&self.side_bars, panel) {
            Some(SideBarId::First) => {
                !self.side_bars.first.hidden && self.side_bars.first.shown == panel
            }
            Some(SideBarId::Second) => {
                !self.side_bars.second.hidden && self.side_bars.second.shown == panel
            }
            None => false,
        }
    }

    pub fn i18n(&self) -> &I18n {
        &self.i18n
    }

    pub fn file_writes(&self) -> &FileWriteQueue {
        &self.writes
    }

    pub fn serialisations(&self) -> u64 {
        self.serialisations.load(Ordering::Relaxed)
    }

    pub fn preset(&self) -> &str {
        &self.preset
    }

    pub fn layout(&self) -> &str {
        &self.layout
    }

    pub fn layout_label(&self) -> String {
        if !self.layout.is_empty() {
            self.layout.clone()
        } else {
            preset_label(&self.preset, &self.i18n)
        }
    }

    pub fn locked(&self) -> bool {
        self.locked
    }

    pub fn arranged(&self) -> bool {
        self.arranged
    }

    pub fn has_project(&self) -> bool {
        self.project_saved_file.is_some()
    }

    pub fn notice(&self) -> String {
        self.saved_notices
            .iter()
            .chain(self.panel_notices.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn dismiss_notice(&mut self) {
        self.panel_notices.clear();
        self.saved_notices.clear();
    }

    pub fn dismiss_panel_notice(&mut self) {
        self.panel_notices.clear();
    }

    pub fn has_backup(&self) -> bool {
        self.backup_file().is_some_and(|p| p.exists())
    }

    fn backup_file(&self) -> Option<PathBuf> {
        self.layout_file.as_ref().map(|p| append_suffix(p, ".bak"))
    }

    fn serialise_window(&self) -> Vec<u8> {
        self.serialisations.fetch_add(1, Ordering::Relaxed);
        self.host.serialize_payload()
    }

    pub fn capture_default(&mut self) {
        self.default_payload = self.serialise_window();
    }

    pub fn mark_arranged(&mut self) {
        self.arranged = true;
    }

    /// Marks the dock geometry/open-state dirty at `now_ms`, restarting the 2-second settle timer.
    pub fn notify_layout_changed(&mut self, now_ms: u64) {
        self.dirty_since_ms = Some(now_ms);
    }

    /// Advances the settled-save timer to `now_ms`, writing once after `SETTLED_SAVE_DELAY_MS` of quiet.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let Some(since) = self.dirty_since_ms else {
            return false;
        };
        if now_ms.saturating_sub(since) < SETTLED_SAVE_DELAY_MS {
            return false;
        }
        self.dirty_since_ms = None;
        self.save()
    }

    /// Restores `layout.json` (if present and valid), keeping unreadable/invalid files aside at `.unrestored`.
    pub fn restore_saved(&mut self) -> bool {
        self.loaded = true;
        let restored = self.restore_saved_file();
        let origin = main_window_position_bytes(&self.serialise_window());
        for tab in self.tabs.values_mut() {
            if std::mem::take(&mut tab.unplaced)
                && let Some(arr) = tab.arrangement.as_mut()
                && !arr.payload.is_empty()
            {
                arr.payload = move_windows(&arr.payload, origin, false);
            }
        }
        if let Some(id) = self.current_tab {
            let existing = self.tabs.get(&id).and_then(|t| t.arrangement.clone());
            if let Some(arr) = existing {
                self.show_arrangement(&arr);
            } else {
                let shown = self.shown_arrangement();
                self.tabs.entry(id).or_default().arrangement = Some(shown);
            }
        }
        let shown = self.shown_arrangement();
        for (&id, tab) in &mut self.tabs {
            if tab.arrangement.is_none() && self.current_tab != Some(id) {
                tab.arrangement = Some(shown.clone());
            }
        }
        self.arranged = true;
        restored
    }

    fn restore_saved_file(&mut self) -> bool {
        let Some(path) = self.layout_file.clone() else {
            return false;
        };
        let (bytes, unreadable) = read_limited(&path);
        if bytes.is_none() && !unreadable {
            return false;
        }
        let parsed = bytes
            .as_deref()
            .map(|b| parse_envelope_payload(b, &self.i18n));
        let (ok, problem, validated) = match parsed {
            Some(Ok(v)) => {
                let restored = self.host.restore_payload(&v.payload, false);
                if restored {
                    (true, String::new(), Some(v))
                } else {
                    (
                        false,
                        self.i18n
                            .get("workspace-the-docking-engine-could-not")
                            .into_owned(),
                        None,
                    )
                }
            }
            Some(Err(err)) => (false, err, None),
            None => (
                false,
                self.i18n
                    .get("workspace-the-docking-engine-could-not")
                    .into_owned(),
                None,
            ),
        };
        if !ok {
            let kept = append_suffix(&path, ".unrestored");
            self.last_saved = self.serialise_window();
            if unreadable || !keep_aside(&path, &kept) {
                self.file_locked = true;
                self.add_panel_notice(fmt_one(
                    &self.i18n,
                    "workspace-the-saved-panel-layout-at",
                    path.display().to_string(),
                ));
            } else {
                self.add_panel_notice(fmt_two(
                    &self.i18n,
                    "workspace-the-saved-panel-layout-was",
                    problem,
                    kept.display().to_string(),
                ));
            }
            return false;
        }
        if let Some(v) = validated {
            self.last_saved = self.serialise_window();
            self.preset = v.preset;
            self.layout = self.known_layout(&v.layout);
            self.take_lock(v.locked);
        }
        true
    }

    /// Queues an asynchronous atomic write of the current arrangement to `layout.json`.
    pub fn save(&mut self) -> bool {
        if self.host.hidden || !self.loaded || self.file_locked {
            return false;
        }
        let Some(path) = self.layout_file.clone() else {
            return false;
        };
        let payload = self.serialise_window();
        if payload.is_empty() || payload == self.last_saved {
            return false;
        }
        let envelope = build_envelope(&payload, &self.preset, &self.layout, self.locked);
        let backup = self.backup_file();
        let path_for_write = path.clone();
        self.last_saved = payload;
        let written_ok = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let written_flag = Arc::clone(&written_ok);
        self.writes.put(
            "layout",
            move || {
                if let Some(ref bak) = backup
                    && path_for_write.is_file()
                {
                    let _ = keep_aside(&path_for_write, bak);
                }
                let ok = write_atomically(&path_for_write, &envelope);
                written_flag.store(ok, Ordering::Relaxed);
                ok
            },
            None,
        );
        if path.is_dir() {
            self.writes.finish_writes();
            if !written_ok.load(Ordering::Relaxed) {
                self.last_saved.clear();
                self.add_panel_notice(fmt_one(
                    &self.i18n,
                    "workspace-the-panel-layout-could-not",
                    path.display().to_string(),
                ));
                return false;
            }
        } else {
            self.panel_notices.retain(|n| {
                !n.contains(&fmt_one(
                    &self.i18n,
                    "workspace-the-panel-layout-could-not",
                    path.display().to_string(),
                ))
            });
        }
        true
    }

    /// Writes the current arrangement synchronously before returning (used on application quit).
    pub fn save_for_quit(&mut self) -> bool {
        self.dirty_since_ms = None;
        if self.host.hidden || !self.loaded || self.file_locked {
            self.writes.finish_writes();
            return false;
        }
        let Some(path) = self.layout_file.clone() else {
            self.writes.finish_writes();
            return false;
        };
        self.writes.finish_writes();
        let payload = self.serialise_window();
        if payload.is_empty() {
            return false;
        }
        let envelope = build_envelope(&payload, &self.preset, &self.layout, self.locked);
        if let Some(bak) = self.backup_file()
            && path.is_file()
        {
            let _ = keep_aside(&path, &bak);
        }
        if write_atomically(&path, &envelope) {
            self.last_saved = payload;
            true
        } else {
            self.add_panel_notice(fmt_one(
                &self.i18n,
                "workspace-the-panel-layout-could-not",
                path.display().to_string(),
            ));
            false
        }
    }

    /// Applies one of the built-in presets, unlocking if unlocked, and persists.
    pub fn apply_preset(&mut self, name: &str) -> bool {
        if self.locked || !BUILTIN_PRESETS.contains(&name) || self.default_payload.is_empty() {
            return false;
        }
        let done = self
            .host
            .apply_preset_panels(name, &self.default_payload, true);
        if name == PRESET_TIMING {
            self.apply_timing_history_placement();
        } else {
            self.sync_history_with_postprocessor();
        }
        self.dismiss_panel_notice();
        self.take_lock(false);
        self.preset = name.to_owned();
        self.layout.clear();
        self.last_saved.clear();
        self.sync_current_tab();
        self.save();
        done
    }

    fn apply_timing_history_placement(&mut self) {
        if let Some(edge) = side_of(&self.side_bars, "Postprocessor") {
            let bar = match edge {
                SideBarId::First => &mut self.side_bars.first,
                SideBarId::Second => &mut self.side_bars.second,
            };
            bar.hidden = false;
            bar.shown = "Postprocessor".to_owned();
            if side_of(&self.side_bars, "History").is_none() {
                let bar = match edge {
                    SideBarId::First => &mut self.side_bars.first,
                    SideBarId::Second => &mut self.side_bars.second,
                };
                if let Some(pos) = bar.panels.iter().position(|p| p == "Postprocessor") {
                    bar.panels.insert(pos + 1, "History".to_owned());
                } else {
                    bar.panels.push("History".to_owned());
                }
            }
            self.host.set_open("Postprocessor", false);
            self.host.set_open("History", false);
        } else {
            self.host.set_open("Postprocessor", true);
            self.host.tab_panel_with("History", "Postprocessor", false);
        }
    }

    fn sync_history_with_postprocessor(&mut self) {
        let post_in_bar = self.in_side_bar("Postprocessor");
        let post_open = self.host.is_open("Postprocessor");
        if post_in_bar {
            if let Some(edge) = side_of(&self.side_bars, "Postprocessor")
                && side_of(&self.side_bars, "History").is_none()
            {
                let bar = match edge {
                    SideBarId::First => &mut self.side_bars.first,
                    SideBarId::Second => &mut self.side_bars.second,
                };
                if let Some(pos) = bar.panels.iter().position(|p| p == "Postprocessor") {
                    bar.panels.insert(pos + 1, "History".to_owned());
                }
            }
            self.host.set_open("History", post_open);
        } else {
            self.side_bars.first.panels.retain(|p| p != "History");
            self.side_bars.second.panels.retain(|p| p != "History");
            if self.side_bars.first.shown == "History" {
                self.side_bars.first.shown.clear();
            }
            if self.side_bars.second.shown == "History" {
                self.side_bars.second.shown.clear();
            }
            self.host.set_open("History", post_open);
        }
    }

    /// Resets the current tab's arrangement back to its saved layout origin or active preset.
    pub fn reset_current_layout(&mut self) -> bool {
        if self.locked {
            return false;
        }
        if !self.layout.is_empty() && self.arrangement_named(&self.layout).is_some() {
            let name = self.layout.clone();
            return self.apply_saved_layout(&name);
        }
        let preset = self.preset.clone();
        self.apply_preset(&preset)
    }

    /// Restores the previous layout from `layout.json.bak` and swaps the backup.
    pub fn restore_backup(&mut self) -> bool {
        self.writes.finish_writes();
        let Some(bak) = self.backup_file() else {
            return false;
        };
        let (Some(bytes), false) = read_limited(&bak) else {
            return false;
        };
        let Ok(validated) = parse_envelope_payload(&bytes, &self.i18n) else {
            return false;
        };
        if !self.host.restore_payload(&validated.payload, false) {
            return false;
        }
        self.take_lock(validated.locked);
        self.preset = validated.preset;
        self.layout = self.known_layout(&validated.layout);
        self.last_saved.clear();
        self.dismiss_panel_notice();
        self.sync_current_tab();
        self.save();
        true
    }

    /// Locks or unlocks the layout. Refuses to lock while any panel floats.
    pub fn set_locked(&mut self, locked: bool) -> bool {
        if locked && self.host.any_panel_floats() {
            return false;
        }
        self.take_lock(locked);
        self.save();
        true
    }

    fn take_lock(&mut self, locked: bool) {
        let effective = locked && !self.host.any_panel_floats();
        if effective != self.locked {
            self.locked = effective;
            self.last_saved.clear();
        }
    }

    /// Reason string preventing lock (`"Dock floating panels to lock the layout"`), or empty.
    pub fn lock_reason(&self) -> String {
        if self.host.any_panel_floats() {
            self.i18n
                .get("workspace-dock-floating-panels-to-lock")
                .into_owned()
        } else {
            String::new()
        }
    }

    /// Returns lock-aware menu item state for panel-moving and layout commands.
    pub fn menu_item_state(&self, id: &str) -> LayoutMenuItem {
        let locked_reason = self.i18n.get("workspace-layout-is-locked").into_owned();
        let lock_reason = self.lock_reason();
        match id {
            "viewLayoutLock" => LayoutMenuItem {
                id: id.to_owned(),
                enabled: !self.host.any_panel_floats(),
                checked: self.locked,
                reason: lock_reason,
            },
            "viewLayoutSaveAs" | "switcherSaveAs" => LayoutMenuItem {
                id: id.to_owned(),
                enabled: true,
                checked: false,
                reason: String::new(),
            },
            "viewLayoutManage" | "switcherManage" => LayoutMenuItem {
                id: id.to_owned(),
                enabled: !self.saved_layouts().is_empty(),
                checked: false,
                reason: String::new(),
            },
            "gridTagsHideMenuItem" => LayoutMenuItem {
                id: id.to_owned(),
                enabled: true,
                checked: false,
                reason: String::new(),
            },
            "viewLayoutPresetEditing"
            | "viewLayoutPresetTiming"
            | "viewLayoutPresetTranslation"
            | "viewLayoutPresetTypesetting"
            | "viewLayoutPresetKaraoke"
            | "switcherPresetEditing"
            | "switcherPresetTiming"
            | "switcherPresetTranslation"
            | "switcherPresetTypesetting"
            | "switcherPresetKaraoke" => {
                let preset_name = id
                    .strip_prefix("viewLayoutPreset")
                    .or_else(|| id.strip_prefix("switcherPreset"))
                    .unwrap_or_default();
                LayoutMenuItem {
                    id: id.to_owned(),
                    enabled: !self.locked,
                    checked: self.layout.is_empty() && self.preset == preset_name,
                    reason: if self.locked {
                        locked_reason
                    } else {
                        String::new()
                    },
                }
            }
            "viewLayoutReset" | "switcherReset" | "panelShowGrid" | "panelCloseGrid"
            | "panelFloatGrid" | "movePanel" | "viewResetSideBars" | "showExplorer" => {
                LayoutMenuItem {
                    id: id.to_owned(),
                    enabled: !self.locked,
                    checked: false,
                    reason: if self.locked {
                        locked_reason
                    } else {
                        String::new()
                    },
                }
            }
            _ => LayoutMenuItem {
                id: id.to_owned(),
                enabled: true,
                checked: false,
                reason: String::new(),
            },
        }
    }

    /// Shows a panel triggered by an explicit command (e.g. Find) even when the layout is locked,
    /// without floating it or unlocking the layout.
    pub fn show_panel_for_command(&mut self, panel: &str) {
        self.host.ensure_panel(panel);
        if let Some(p) = self.host.panels.get_mut(panel) {
            p.open = true;
            p.floating = false;
        }
        self.host.sync_side_effects();
    }

    /// Registers additional localized preset names (e.g. `"Edycja"` in Polish) that saved layouts
    /// may not use.
    pub fn reserve_preset_names(&mut self, names: Vec<String>) {
        if self.reserved_names == names {
            return;
        }
        self.reserved_names = names;
        self.reload_saved_layouts();
    }

    /// Sets the project-tier `layouts.json` path (or `None` when no project is open) and reloads.
    pub fn set_project_layouts_file(&mut self, file: Option<PathBuf>) {
        self.project_saved_file = file;
        self.reload_saved_layouts();
    }

    /// Sets the list of plugin-provided layout files and marks plugin layouts loaded.
    pub fn set_plugin_layouts(&mut self, sources: Vec<PluginLayoutSource>) {
        self.plugin_sources = sources;
        self.plugin_layouts_pending = false;
        self.read_plugin_layouts();
        self.reconcile_layout_origins();
    }

    pub fn wait_for_plugin_layouts(&mut self) {
        self.plugin_layouts_pending = true;
    }

    pub fn reload_saved_layouts(&mut self) {
        self.read_saved_layouts();
        self.reconcile_layout_origins();
    }

    fn reconcile_layout_origins(&mut self) {
        self.layout = self.known_layout(&self.layout);
        let tab_ids: Vec<u64> = self.tabs.keys().copied().collect();
        for id in tab_ids {
            let next_layout = self
                .tabs
                .get(&id)
                .and_then(|t| t.arrangement.as_ref())
                .map(|a| self.known_layout(&a.layout));
            if let (Some(next), Some(tab)) = (next_layout, self.tabs.get_mut(&id))
                && let Some(arr) = tab.arrangement.as_mut()
            {
                arr.layout = next;
            }
        }
    }

    /// Lists all visible saved and plugin layouts in UI order (Project, then Mine, then Plugin).
    pub fn saved_layouts(&self) -> Vec<SavedLayoutRow> {
        let mut out = Vec::with_capacity(self.saved.len() + self.plugin_layouts.len());
        for s in &self.saved {
            out.push(SavedLayoutRow {
                name: s.name.clone(),
                usable: s.arrangement.is_some(),
                problem: s.problem.clone(),
                tier: match s.tier {
                    Tier::Project => SavedLayoutTier::Project,
                    Tier::Mine => SavedLayoutTier::Mine,
                },
                hidden: s.hidden,
                icon_role: String::new(),
            });
        }
        for p in &self.plugin_layouts {
            if self.saved_layout_index(&p.name).is_some() {
                continue;
            }
            out.push(SavedLayoutRow {
                name: p.name.clone(),
                usable: p.arrangement.is_some(),
                problem: p.problem.clone(),
                tier: SavedLayoutTier::Plugin,
                hidden: false,
                icon_role: "plugins".to_owned(),
            });
        }
        out
    }

    /// Returns the existing saved layout name matching `name` case-insensitively, if any.
    pub fn saved_layout_named(&self, name: &str) -> Option<String> {
        self.saved_layout_index(name)
            .map(|i| self.saved[i].name.clone())
    }

    /// Validates a candidate saved layout name, returning an empty string when valid.
    pub fn layout_name_problem(&self, name: &str, renaming: &str) -> String {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return self.i18n.get("workspace-enter-a-name-for-the").into_owned();
        }
        if trimmed.chars().count() > MAX_NAME_LENGTH {
            return fmt_one(
                &self.i18n,
                "workspace-the-name-is-longer-than",
                MAX_NAME_LENGTH.to_string(),
            );
        }
        if trimmed.chars().any(|c| c == '\n' || c == '\r' || c == '\t') {
            return self
                .i18n
                .get("workspace-the-name-cannot-hold-line")
                .into_owned();
        }
        for &preset in BUILTIN_PRESETS {
            if same_layout_name(trimmed, preset) {
                return fmt_one(
                    &self.i18n,
                    "workspace-is-a-built-in-layout",
                    preset.to_owned(),
                );
            }
            let localized = preset_label(preset, &self.i18n);
            if same_layout_name(trimmed, &localized) {
                return fmt_one(&self.i18n, "workspace-is-a-built-in-layout", localized);
            }
        }
        for reserved in &self.reserved_names {
            if same_layout_name(trimmed, reserved) {
                return fmt_one(
                    &self.i18n,
                    "workspace-is-a-built-in-layout",
                    reserved.clone(),
                );
            }
        }
        if !renaming.is_empty()
            && !same_layout_name(trimmed, renaming.trim())
            && let Some(existing) = self.saved_layout_named(trimmed)
        {
            return fmt_one(
                &self.i18n,
                "workspace-a-layout-named-already-exists",
                existing,
            );
        }
        String::new()
    }

    /// Saves the current arrangement under `name` into `tier` (`Tier::Mine` when no project is open).
    pub fn save_layout_as(&mut self, name: &str, tier: Tier) -> bool {
        let trimmed = name.trim();
        if !self.loaded || !self.layout_name_problem(trimmed, "").is_empty() {
            return false;
        }
        let target_tier = if self.has_project() { tier } else { Tier::Mine };
        let before = self.snapshot_saved_layouts();
        let mut arrangement = self.shown_arrangement();
        arrangement.layout = trimmed.to_owned();
        let raw_record = saved_record_json(trimmed, &arrangement);
        if let Some(idx) = self.tier_layout_index(trimmed, target_tier) {
            let prev_name = self.saved[idx].name.clone();
            self.rename_layout_origin(&prev_name, trimmed);
            self.saved[idx] = SavedLayoutRecord {
                name: trimmed.to_owned(),
                arrangement: Some(arrangement),
                problem: String::new(),
                raw_record,
                tier: target_tier,
                hidden: false,
            };
        } else {
            let insert_at = self.tier_end(target_tier);
            self.saved.insert(
                insert_at,
                SavedLayoutRecord {
                    name: trimmed.to_owned(),
                    arrangement: Some(arrangement),
                    problem: String::new(),
                    raw_record,
                    tier: target_tier,
                    hidden: false,
                },
            );
        }
        self.layout = trimmed.to_owned();
        self.last_saved.clear();
        self.commit_saved_layouts(before)
    }

    /// Applies a saved or plugin layout by name (case-insensitive).
    pub fn apply_saved_layout(&mut self, name: &str) -> bool {
        let Some(arrangement) = self.arrangement_named(name).cloned() else {
            return false;
        };
        if !self.loaded || self.default_payload.is_empty() {
            return false;
        }
        self.dismiss_panel_notice();
        let shown = self.show_arrangement(&arrangement);
        self.save();
        shown
    }

    /// Renames a user/project saved layout (refuses plugin-only layouts).
    pub fn rename_saved_layout(&mut self, from: &str, to: &str) -> bool {
        let Some(idx) = self.saved_layout_index(from) else {
            return false;
        };
        let trimmed = to.trim();
        if !self.layout_name_problem(trimmed, from).is_empty() {
            return false;
        }
        let before = self.snapshot_saved_layouts();
        let prev_name = self.saved[idx].name.clone();
        self.rename_layout_origin(&prev_name, trimmed);
        let rec = &mut self.saved[idx];
        rec.name = trimmed.to_owned();
        if let Some(arr) = rec.arrangement.as_mut() {
            arr.layout = trimmed.to_owned();
            rec.raw_record = saved_record_json(trimmed, arr);
        } else {
            rec.raw_record
                .insert("name".into(), Value::String(trimmed.to_owned()));
        }
        self.commit_saved_layouts(before)
    }

    /// Deletes a user/project saved layout (refuses plugin-only layouts).
    pub fn delete_saved_layout(&mut self, name: &str) -> bool {
        let Some(idx) = self.saved_layout_index(name) else {
            return false;
        };
        let before = self.snapshot_saved_layouts();
        let prev_name = self.saved[idx].name.clone();
        self.saved.remove(idx);
        self.mark_hidden_layouts();
        let remaining_plugin = self.plugin_layout_named(&prev_name).map(|p| p.name.clone());
        self.rename_layout_origin(&prev_name, remaining_plugin.as_deref().unwrap_or(""));
        self.commit_saved_layouts(before)
    }

    /// Reports any name clash when copying or moving `name` from `from` tier into the other tier.
    pub fn layout_clashes(&self, name: &str, from: Tier) -> Vec<LayoutClash> {
        let to = other_tier(from);
        if self.tier_layout_index(name, to).is_none() {
            return Vec::new();
        }
        let mut n = 2usize;
        let mut suggestion = format!("{name} ({n})");
        while self.tier_layout_index(&suggestion, to).is_some()
            || !self.layout_name_problem(&suggestion, "").is_empty()
        {
            n += 1;
            suggestion = format!("{name} ({n})");
        }
        vec![LayoutClash {
            name: name.to_owned(),
            suggestion,
        }]
    }

    /// Copies a saved layout from `from` to the other tier using `choice` on clash.
    pub fn copy_layout(
        &mut self,
        name: &str,
        from: Tier,
        choice: Option<LayoutClashChoice>,
    ) -> Option<String> {
        self.transfer_layout(name, from, choice, false)
    }

    /// Moves a saved layout from `from` to the other tier using `choice` on clash.
    pub fn move_layout(
        &mut self,
        name: &str,
        from: Tier,
        choice: Option<LayoutClashChoice>,
    ) -> Option<String> {
        self.transfer_layout(name, from, choice, true)
    }

    fn transfer_layout(
        &mut self,
        name: &str,
        from: Tier,
        choice: Option<LayoutClashChoice>,
        remove_source: bool,
    ) -> Option<String> {
        if !self.has_project() {
            return None;
        }
        let src_idx = self.tier_layout_index(name, from)?;
        let to = other_tier(from);
        let mut target_name = self.saved[src_idx].name.clone();
        if self.tier_layout_index(&target_name, to).is_some() {
            match choice.unwrap_or(LayoutClashChoice::Skip) {
                LayoutClashChoice::Skip => return None,
                LayoutClashChoice::Replace => {}
                LayoutClashChoice::Rename(new_name) => {
                    let trimmed = new_name.trim().to_owned();
                    if !self.layout_name_problem(&trimmed, "").is_empty()
                        || self.tier_layout_index(&trimmed, to).is_some()
                    {
                        return None;
                    }
                    target_name = trimmed;
                }
            }
        }
        let before = self.snapshot_saved_layouts();
        let mut cloned = self.saved[src_idx].clone();
        cloned.name = target_name.clone();
        cloned.tier = to;
        cloned.hidden = false;
        if let Some(arr) = cloned.arrangement.as_mut() {
            arr.layout = target_name.clone();
            cloned.raw_record = saved_record_json(&target_name, arr);
        } else {
            cloned
                .raw_record
                .insert("name".into(), Value::String(target_name.clone()));
        }
        if let Some(existing_idx) = self.tier_layout_index(&target_name, to) {
            self.saved[existing_idx] = cloned;
        } else {
            let insert_at = self.tier_end(to);
            self.saved.insert(insert_at, cloned);
        }
        if remove_source && let Some(idx) = self.tier_layout_index(name, from) {
            self.saved.remove(idx);
        }
        if self.commit_saved_layouts(before) {
            Some(target_name)
        } else {
            None
        }
    }

    /// Registers a tab and captures its initial arrangement.
    pub fn add_tab(&mut self, tab: u64, start: TabStart) {
        let arr = match start {
            TabStart::Copy => self.shown_arrangement(),
            TabStart::Translation => WorkspaceArrangement::new(PRESET_TRANSLATION, Vec::new()),
        };
        self.tabs.insert(
            tab,
            TabSlot {
                arrangement: Some(arr),
                unplaced: false,
            },
        );
        if self.current_tab.is_none() {
            self.current_tab = Some(tab);
        }
    }

    /// Switches the active window to `tab`, saving the outgoing tab's arrangement first.
    pub fn show_tab(&mut self, tab: u64, start: TabStart) {
        if let Some(prev) = self.current_tab
            && prev != tab
            && self.loaded
        {
            let shown = self.shown_arrangement();
            self.tabs.entry(prev).or_default().arrangement = Some(shown);
        }
        self.current_tab = Some(tab);
        if !self.tabs.contains_key(&tab) {
            self.add_tab(tab, start);
        }
        let target = self.tabs.get(&tab).and_then(|t| t.arrangement.clone());
        if self.loaded
            && let Some(arr) = target
        {
            self.show_arrangement(&arr);
        }
    }

    pub fn forget_tab(&mut self, tab: u64) {
        self.tabs.remove(&tab);
        if self.current_tab == Some(tab) {
            self.current_tab = None;
        }
    }

    pub fn tab_arrangement(&self, tab: u64) -> Option<WorkspaceArrangement> {
        if self.current_tab == Some(tab) && self.loaded {
            return Some(self.shown_arrangement());
        }
        self.tabs.get(&tab).and_then(|t| t.arrangement.clone())
    }

    /// Sets a tab's arrangement from a serialized envelope (e.g. from a session file).
    pub fn set_tab_arrangement(&mut self, tab: u64, serialised: &[u8], title: &str) -> bool {
        match WorkspaceArrangement::parse(serialised, &self.i18n) {
            Ok(arr) => {
                self.give_tab(tab, arr);
                true
            }
            Err(problem) => {
                let notice = if title.is_empty() {
                    fmt_one(&self.i18n, "workspace-the-panel-layout-of-this", problem)
                } else {
                    fmt_two(
                        &self.i18n,
                        "workspace-the-panel-layout-of-was",
                        title.to_owned(),
                        problem,
                    )
                };
                self.add_panel_notice(notice);
                false
            }
        }
    }

    /// Encodes `tab`'s arrangement into the screen-independent base64 file form.
    pub fn file_arrangement(&self, tab: u64) -> Vec<u8> {
        self.tab_arrangement(tab)
            .map(|a| a.serialise_for_file())
            .unwrap_or_default()
    }

    /// Decodes a file-embedded base64 arrangement and assigns it to `tab`.
    pub fn set_file_arrangement(&mut self, tab: u64, text: &[u8]) -> Result<(), String> {
        let origin = if self.loaded {
            main_window_position_bytes(&self.serialise_window())
        } else {
            LayoutPoint::default()
        };
        let arr = WorkspaceArrangement::parse_from_file(text, origin, &self.i18n)?;
        self.give_tab(tab, arr);
        if let Some(slot) = self.tabs.get_mut(&tab) {
            slot.unplaced = !self.loaded;
        }
        Ok(())
    }

    fn give_tab(&mut self, tab: u64, mut arrangement: WorkspaceArrangement) {
        arrangement.layout = self.known_layout(&arrangement.layout);
        self.tabs.insert(
            tab,
            TabSlot {
                arrangement: Some(arrangement.clone()),
                unplaced: false,
            },
        );
        if self.current_tab == Some(tab) && self.loaded {
            self.show_arrangement(&arrangement);
        }
    }

    fn show_arrangement(&mut self, arrangement: &WorkspaceArrangement) -> bool {
        let shown = if arrangement.payload.is_empty() {
            self.host
                .apply_preset_panels(&arrangement.preset, &self.default_payload, true)
        } else {
            self.host.restore_payload(&arrangement.payload, true)
        };
        self.preset = arrangement.preset.clone();
        self.layout = self.known_layout(&arrangement.layout);
        self.take_lock(arrangement.locked);
        self.last_saved.clear();
        shown
    }

    fn shown_arrangement(&self) -> WorkspaceArrangement {
        WorkspaceArrangement {
            preset: self.preset.clone(),
            payload: self.serialise_window(),
            layout: self.layout.clone(),
            locked: self.locked,
        }
    }

    fn sync_current_tab(&mut self) {
        if let Some(id) = self.current_tab {
            let shown = self.shown_arrangement();
            self.tabs.entry(id).or_default().arrangement = Some(shown);
        }
    }

    fn known_layout(&self, name: &str) -> String {
        if let Some(saved) = self.saved_layout_named(name) {
            return saved;
        }
        if let Some(plugin) = self.plugin_layout_named(name) {
            return plugin.name.clone();
        }
        if self.plugin_layouts_pending {
            name.trim().to_owned()
        } else {
            String::new()
        }
    }

    fn saved_layout_index(&self, name: &str) -> Option<usize> {
        let wanted = name.trim();
        self.saved
            .iter()
            .position(|s| !s.hidden && same_layout_name(&s.name, wanted))
    }

    fn tier_layout_index(&self, name: &str, tier: Tier) -> Option<usize> {
        let wanted = name.trim();
        self.saved
            .iter()
            .position(|s| s.tier == tier && same_layout_name(&s.name, wanted))
    }

    fn tier_end(&self, tier: Tier) -> usize {
        match tier {
            Tier::Project => self
                .saved
                .iter()
                .take_while(|s| s.tier == Tier::Project)
                .count(),
            Tier::Mine => self.saved.len(),
        }
    }

    fn plugin_layout_named(&self, name: &str) -> Option<&PluginLayoutRecord> {
        if self.saved_layout_index(name).is_some() {
            return None;
        }
        let wanted = name.trim();
        self.plugin_layouts
            .iter()
            .find(|p| same_layout_name(&p.name, wanted))
    }

    fn arrangement_named(&self, name: &str) -> Option<&WorkspaceArrangement> {
        if let Some(idx) = self.saved_layout_index(name) {
            return self.saved[idx].arrangement.as_ref();
        }
        self.plugin_layout_named(name)
            .and_then(|p| p.arrangement.as_ref())
    }

    fn mark_hidden_layouts(&mut self) {
        let project_names: Vec<String> = self
            .saved
            .iter()
            .filter(|s| s.tier == Tier::Project)
            .map(|s| s.name.clone())
            .collect();
        for s in &mut self.saved {
            s.hidden =
                s.tier == Tier::Mine && project_names.iter().any(|p| same_layout_name(p, &s.name));
        }
    }

    fn rename_layout_origin(&mut self, from: &str, to: &str) {
        for tab in self.tabs.values_mut() {
            if let Some(arr) = tab.arrangement.as_mut()
                && same_layout_name(&arr.layout, from)
            {
                arr.layout = to.to_owned();
            }
        }
        if same_layout_name(&self.layout, from) {
            self.layout = to.to_owned();
            self.last_saved.clear();
        }
    }

    fn snapshot_saved_layouts(&self) -> SavedLayoutsSnapshot {
        SavedLayoutsSnapshot {
            saved: self.saved.clone(),
            tabs: self.tabs.clone(),
            layout: self.layout.clone(),
            last_saved: self.last_saved.clone(),
        }
    }

    fn commit_saved_layouts(&mut self, before: SavedLayoutsSnapshot) -> bool {
        let written = self.write_saved_layouts();
        if !written {
            self.saved = before.saved;
            self.tabs = before.tabs;
            self.layout = before.layout;
            self.last_saved = before.last_saved;
        }
        self.save();
        written
    }

    fn read_saved_layouts(&mut self) {
        self.saved.clear();
        self.project_locked = false;
        self.saved_locked = false;
        let project_path = self.project_saved_file.clone();
        let mine_path = self.saved_file.clone();
        let mut project_locked = false;
        let mut mine_locked = false;
        let mut project = project_path
            .as_deref()
            .map(|p| self.read_layouts_file(p, Tier::Project, &mut project_locked))
            .unwrap_or_default();
        let mut mine = mine_path
            .as_deref()
            .map(|p| self.read_layouts_file(p, Tier::Mine, &mut mine_locked))
            .unwrap_or_default();
        self.project_locked = project_locked;
        self.saved_locked = mine_locked;
        self.saved.append(&mut project);
        self.saved.append(&mut mine);
        self.mark_hidden_layouts();
        self.read_plugin_layouts();
    }

    fn read_plugin_layouts(&mut self) {
        self.plugin_layouts.clear();
        for src in &self.plugin_sources {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(src.title.clone()));
            args.set("arg2", FluentValue::from(src.plugin_name.clone()));
            let name = self.i18n.format("workspace-text", &args);
            if self
                .plugin_layouts
                .iter()
                .any(|p| same_layout_name(&p.name, &name))
            {
                continue;
            }
            let (bytes, _) = read_limited(&src.path);
            let (arrangement, problem) = match bytes {
                Some(b) => match WorkspaceArrangement::parse(&b, &self.i18n) {
                    Ok(mut arr) => {
                        arr.layout = name.clone();
                        (Some(arr), String::new())
                    }
                    Err(err) => (None, err),
                },
                None => (
                    None,
                    self.i18n.get("workspace-the-file-can-t-be").into_owned(),
                ),
            };
            self.plugin_layouts.push(PluginLayoutRecord {
                name,
                arrangement,
                problem,
            });
        }
    }

    fn read_layouts_file(
        &mut self,
        path: &Path,
        tier: Tier,
        locked: &mut bool,
    ) -> Vec<SavedLayoutRecord> {
        let (bytes, unreadable) = read_limited(path);
        if unreadable {
            self.lock_saved_layouts(path, locked);
            return Vec::new();
        }
        let Some(bytes) = bytes else {
            return Vec::new();
        };
        let problem = if bytes.len() > MAX_LAYOUT_BYTES {
            Some(fmt_one(
                &self.i18n,
                "workspace-the-file-is-larger-than",
                MAX_LAYOUT_BYTES.to_string(),
            ))
        } else {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(ref o)) => {
                    let schema = o.get("schema").and_then(Value::as_i64).unwrap_or(-1);
                    if schema != SAVED_LAYOUTS_SCHEMA {
                        Some(if schema > SAVED_LAYOUTS_SCHEMA {
                            self.i18n.get("workspace-it-was-written-by-a").into_owned()
                        } else {
                            self.i18n
                                .get("workspace-its-format-is-not-known")
                                .into_owned()
                        })
                    } else if !o.get("layouts").is_some_and(Value::is_array) {
                        Some(self.i18n.get("workspace-it-is-not-a-layouts").into_owned())
                    } else {
                        None
                    }
                }
                _ => Some(self.i18n.get("workspace-it-is-not-a-layouts").into_owned()),
            }
        };
        if let Some(why) = problem {
            let kept = append_suffix(path, ".unrestored");
            if !keep_aside(path, &kept) {
                self.lock_saved_layouts(path, locked);
                return Vec::new();
            }
            self.add_saved_notice(fmt_two(
                &self.i18n,
                "workspace-the-saved-layouts-were-not-2d9ef722",
                why,
                kept.display().to_string(),
            ));
            return Vec::new();
        }

        let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&bytes) else {
            return Vec::new();
        };
        let Some(Value::Array(list)) = root.get("layouts") else {
            return Vec::new();
        };
        let mut out: Vec<SavedLayoutRecord> = Vec::new();
        let mut skipped = false;
        for value in list {
            let Some(record) = value.as_object() else {
                skipped = true;
                continue;
            };
            let name = record
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            let listed = out.iter().any(|s| same_layout_name(&s.name, &name));
            if !self.layout_name_problem(&name, "").is_empty() || listed {
                skipped = true;
                continue;
            }
            let arr_bytes = record
                .get("arrangement")
                .and_then(Value::as_object)
                .and_then(|a| serde_json::to_vec(&Value::Object(a.clone())).ok())
                .unwrap_or_default();
            let (arrangement, problem) = match WorkspaceArrangement::parse(&arr_bytes, &self.i18n) {
                Ok(mut arr) => {
                    arr.layout = name.clone();
                    (Some(arr), String::new())
                }
                Err(err) => (None, err),
            };
            out.push(SavedLayoutRecord {
                name,
                arrangement,
                problem,
                raw_record: record.clone(),
                tier,
                hidden: false,
            });
        }
        if skipped {
            let kept = append_suffix(path, ".unrestored");
            if !keep_aside(path, &kept) {
                self.lock_saved_layouts(path, locked);
                return Vec::new();
            }
            self.add_saved_notice(fmt_one(
                &self.i18n,
                "workspace-some-saved-layouts-were-not",
                kept.display().to_string(),
            ));
        }
        out
    }

    fn lock_saved_layouts(&mut self, path: &Path, locked: &mut bool) {
        *locked = true;
        self.add_saved_notice(fmt_one(
            &self.i18n,
            "workspace-the-saved-layouts-at-could",
            path.display().to_string(),
        ));
    }

    fn write_saved_layouts(&mut self) -> bool {
        self.mark_hidden_layouts();
        let any_project = self.saved.iter().any(|s| s.tier == Tier::Project);
        let project_ok = match self.project_saved_file.clone() {
            None => true,
            Some(path) if !any_project && !path.exists() => true,
            Some(path) => {
                let mut locked = self.project_locked;
                let ok = self.write_layouts_file(&path, Tier::Project, &mut locked);
                self.project_locked = locked;
                ok
            }
        };
        let mine_ok = match self.saved_file.clone() {
            None => true,
            Some(path) => {
                let mut locked = self.saved_locked;
                let ok = self.write_layouts_file(&path, Tier::Mine, &mut locked);
                self.saved_locked = locked;
                ok
            }
        };
        mine_ok && project_ok
    }

    fn write_layouts_file(&mut self, path: &Path, tier: Tier, locked: &mut bool) -> bool {
        if *locked {
            self.lock_saved_layouts(path, locked);
            return false;
        }
        let mut layouts = Vec::new();
        for s in &self.saved {
            if s.tier != tier {
                continue;
            }
            if let Some(ref arr) = s.arrangement {
                layouts.push(Value::Object(saved_record_json(&s.name, arr)));
            } else {
                layouts.push(Value::Object(s.raw_record.clone()));
            }
        }
        let doc = json!({
            "schema": SAVED_LAYOUTS_SCHEMA,
            "layouts": layouts,
        });
        let bytes = serde_json::to_vec_pretty(&doc).unwrap_or_default();
        if bytes.len() > MAX_LAYOUT_BYTES {
            self.add_saved_notice(fmt_one(
                &self.i18n,
                "workspace-the-saved-layouts-were-not-7b0a3cf2",
                MAX_LAYOUT_BYTES.to_string(),
            ));
            return false;
        }
        if !write_atomically(path, &bytes) {
            self.add_saved_notice(fmt_one(
                &self.i18n,
                "workspace-the-saved-layouts-could-not",
                path.display().to_string(),
            ));
            return false;
        }
        let write_err = fmt_one(
            &self.i18n,
            "workspace-the-saved-layouts-could-not",
            path.display().to_string(),
        );
        let size_err = fmt_one(
            &self.i18n,
            "workspace-the-saved-layouts-were-not-7b0a3cf2",
            MAX_LAYOUT_BYTES.to_string(),
        );
        self.saved_notices
            .retain(|n| n != &write_err && n != &size_err);
        true
    }

    fn add_panel_notice(&mut self, text: String) {
        if !self.panel_notices.contains(&text) {
            self.panel_notices.push(text);
        }
    }

    fn add_saved_notice(&mut self, text: String) {
        if !self.saved_notices.contains(&text) {
            self.saved_notices.push(text);
        }
    }
}

/// Retired View/Editor command symbols that are stripped from hotkey settings and rejected on dispatch.
pub const RETIRED_LAYOUT_COMMANDS: &[&str] = &[
    "GLOBAL_VIEW_ALL",
    "GLOBAL_VIEW_VIDEO",
    "GLOBAL_VIEW_AUDIO",
    "GLOBAL_VIEW_ONLY_VIDEO",
    "GLOBAL_VIEW_SUBS",
    "GLOBAL_EDITOR",
];

/// Strips retired View/Editor hotkey bindings from `lines`, returning the kept lines and localized
/// log notices for each removed binding.
pub fn prune_retired_hotkey_lines(lines: &[String], i18n: &I18n) -> (Vec<String>, Vec<String>) {
    let mut kept = Vec::with_capacity(lines.len());
    let mut logs = Vec::new();
    for line in lines {
        let Some((head, accel)) = line.split_once('=') else {
            kept.push(line.clone());
            continue;
        };
        let symbol = head.split_whitespace().next().unwrap_or_default();
        if let Some(id) = hotkey_id_of(symbol)
            && is_retired_hotkey(id)
        {
            if let Some(ftl_id) = retired_hotkey_ftl(symbol) {
                logs.push(fmt_one(i18n, ftl_id, accel.trim().to_owned()));
            }
            continue;
        }
        kept.push(line.clone());
    }
    (kept, logs)
}

/// Returns false for retired commands so global hotkey dispatch never runs them.
pub fn can_run_global_hotkey(symbol: &str) -> bool {
    let Some(id) = hotkey_id_of(symbol) else {
        return false;
    };
    !is_retired_hotkey(id)
}

fn retired_hotkey_ftl(symbol: &str) -> Option<&'static str> {
    match symbol {
        "GLOBAL_VIEW_ALL" => Some("hotkeys-the-shortcut-of-view-all"),
        "GLOBAL_VIEW_VIDEO" => Some("hotkeys-the-shortcut-of-view-video"),
        "GLOBAL_VIEW_AUDIO" => Some("hotkeys-the-shortcut-of-view-audio"),
        "GLOBAL_VIEW_ONLY_VIDEO" => Some("hotkeys-the-shortcut-of-view-only-1def75e6"),
        "GLOBAL_VIEW_SUBS" => Some("hotkeys-the-shortcut-of-view-only-ed718651"),
        "GLOBAL_EDITOR" => Some("hotkeys-the-shortcut-of-enable-disable"),
        _ => None,
    }
}

/// Reads the `[Hikari]` layout property from an ASS document (accepting both `"layout"` and legacy `"Layout"`).
pub fn read_document_file_layout(doc: &SubtitleDocument) -> Option<Vec<u8>> {
    doc.hikari_property(LAYOUT_KEY)
        .or_else(|| doc.hikari_property(LEGACY_LAYOUT_KEY))
        .map(|v| v.to_vec())
}

/// Coordinates opening/saving subtitle files, sessions, autosaves, and recovery bundles with
/// per-tab panel layouts (`[Hikari] layout=...` and `save_layout_in_file`).
pub struct FileLayoutCoordinator {
    pub layouts: WorkspaceLayoutController,
    pub save_layout_in_file: bool,
    pub store: DocumentStore,
    pub recovery: Option<RecoveryStore>,
    next_tab_id: u64,
    tab_order: Vec<u64>,
    tab_paths: BTreeMap<u64, PathBuf>,
    tab_formats: BTreeMap<u64, SubtitleFormat>,
    tab_docs: BTreeMap<u64, hikari_document::DocumentId>,
    tab_raw_bytes: BTreeMap<u64, Vec<u8>>,
    active_tab_index: Option<usize>,
    last_file_notice: Option<String>,
}

impl FileLayoutCoordinator {
    pub fn new(
        layout_file: Option<PathBuf>,
        saved_layouts_file: Option<PathBuf>,
        recovery_dir: Option<PathBuf>,
        i18n: I18n,
    ) -> Self {
        Self {
            layouts: WorkspaceLayoutController::new(layout_file, saved_layouts_file, i18n),
            save_layout_in_file: true,
            store: DocumentStore::new(),
            recovery: recovery_dir.map(|dir| RecoveryStore::new(dir, "session".to_owned(), 5)),
            next_tab_id: 1,
            tab_order: Vec::new(),
            tab_paths: BTreeMap::new(),
            tab_formats: BTreeMap::new(),
            tab_docs: BTreeMap::new(),
            tab_raw_bytes: BTreeMap::new(),
            active_tab_index: None,
            last_file_notice: None,
        }
    }

    pub fn last_file_notice(&self) -> Option<&str> {
        self.last_file_notice.as_deref()
    }

    pub fn tab_count(&self) -> usize {
        self.tab_order.len()
    }

    pub fn tab_id_at(&self, index: usize) -> Option<u64> {
        self.tab_order.get(index).copied()
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        let Some(&tab_id) = self.tab_order.get(index) else {
            return false;
        };
        self.active_tab_index = Some(index);
        self.layouts.show_tab(tab_id, TabStart::Copy);
        true
    }

    pub fn current_tab_id(&self) -> Option<u64> {
        self.active_tab_index
            .and_then(|i| self.tab_order.get(i).copied())
    }

    pub fn session_mut(&mut self, tab_id: u64) -> Option<&mut DocumentSession> {
        let doc_id = *self.tab_docs.get(&tab_id)?;
        self.store.session_mut(doc_id)
    }

    /// Opens a subtitle file (ASS or other format such as SRT) into a new tab or the current tab.
    pub fn open_file(&mut self, path: &Path, into_current_tab: bool) -> Result<u64, String> {
        let bytes = read_bounded_file(path, MAX_SUBTITLE_READ_BYTES)?;
        let is_ass = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ass") || ext.eq_ignore_ascii_case("ssa"));
        let tab_id = if into_current_tab && let Some(existing) = self.current_tab_id() {
            existing
        } else {
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tab_order.push(id);
            self.layouts.add_tab(id, TabStart::Copy);
            self.active_tab_index = Some(self.tab_order.len() - 1);
            self.layouts.show_tab(id, TabStart::Copy);
            id
        };

        self.tab_paths.insert(tab_id, path.to_path_buf());
        if is_ass {
            let loaded = load_ass(&bytes);
            let doc = Document::new(loaded.document);
            let file_layout = read_document_file_layout(&doc);
            let doc_id = self.store.create_unsaved(doc);
            self.tab_docs.insert(tab_id, doc_id);
            self.tab_formats.insert(tab_id, SubtitleFormat::Ass);
            if self.save_layout_in_file
                && let Some(encoded) = file_layout
                && let Err(problem) = self.layouts.set_file_arrangement(tab_id, &encoded)
            {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_owned();
                self.last_file_notice = Some(fmt_two(
                    self.layouts.i18n(),
                    "workspace-the-panel-layout-saved-in",
                    name,
                    problem,
                ));
            }
        } else {
            self.tab_formats.insert(tab_id, SubtitleFormat::Srt);
            self.tab_raw_bytes.insert(tab_id, bytes);
        }
        Ok(tab_id)
    }

    /// Opens a file as a reference subtitle only — never applies its embedded layout to the tab.
    pub fn open_reference(&mut self, path: &Path) -> Result<(), String> {
        let bytes = read_bounded_file(path, MAX_SUBTITLE_READ_BYTES)?;
        let _ = load_ass(&bytes);
        self.layouts.host_mut().set_has_reference(true);
        Ok(())
    }

    /// Saves `tab_id` to `path` (embedding `[Hikari]` layout only for ASS when `save_layout_in_file` is on).
    pub fn save_tab(&mut self, tab_id: u64, path: &Path) -> Result<(), String> {
        let format = self
            .tab_formats
            .get(&tab_id)
            .copied()
            .unwrap_or(SubtitleFormat::Ass);
        if format != SubtitleFormat::Ass {
            if let Some(raw) = self.tab_raw_bytes.get(&tab_id) {
                atomic_write(path, raw, None).map_err(|e| format!("{e:?}"))?;
            }
            return Ok(());
        }
        let doc_id = *self
            .tab_docs
            .get(&tab_id)
            .ok_or_else(|| "missing document".to_owned())?;
        let layout_bytes = if self.save_layout_in_file {
            let encoded = self.layouts.file_arrangement(tab_id);
            (!encoded.is_empty()).then_some(encoded)
        } else {
            None
        };
        let session = self
            .store
            .session(doc_id)
            .ok_or_else(|| "missing session".to_owned())?;
        let mut doc = Document::new(session.parts().clone());
        if let Some(layout) = layout_bytes {
            doc.set_hikari_property(LAYOUT_KEY, layout);
        }
        let encoded = encode_ass(doc.parts(), SaveOptions::default());
        atomic_write(path, &encoded, None).map_err(|e| format!("{e:?}"))?;
        self.tab_paths.insert(tab_id, path.to_path_buf());
        Ok(())
    }

    /// Writes a recovery autosave bundle for `tab_id` including its embedded ASS layout without
    /// mutating the in-memory document's `[Hikari]` section.
    pub fn autosave_now(&self, tab_id: u64) -> Result<bool, String> {
        let Some(ref recovery) = self.recovery else {
            return Ok(false);
        };
        let doc_id = *self
            .tab_docs
            .get(&tab_id)
            .ok_or_else(|| "missing document".to_owned())?;
        let session = self
            .store
            .session(doc_id)
            .ok_or_else(|| "missing session".to_owned())?;
        let mut doc = Document::new(session.parts().clone());
        if self.save_layout_in_file {
            let encoded = self.layouts.file_arrangement(tab_id);
            if !encoded.is_empty() {
                doc.set_hikari_property(LAYOUT_KEY, encoded);
            }
        }
        let bytes = encode_ass(doc.parts(), SaveOptions::default());
        let path = self
            .tab_paths
            .get(&tab_id)
            .cloned()
            .unwrap_or_else(|| PathBuf::from("untitled.ass"));
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("untitled.ass")
            .to_owned();
        let content = RecoveryContent {
            extension: "ass".to_owned(),
            title,
            original_path: path.display().to_string(),
            written_ms: 1,
            bytes,
            draft_row: None,
            draft: None,
            frame_rate: None,
            files: Vec::new(),
        };
        let key = format!("tab-{tab_id}");
        recovery
            .write(&key, &content)
            .map(|_| true)
            .map_err(|e| format!("{e:?}"))
    }

    /// Recovers a bundle from `RecoveryStore` and applies its embedded layout when `save_layout_in_file` is on.
    pub fn recover_bundle(&mut self, key: &str, generation: u64) -> Result<u64, String> {
        let recovery = self
            .recovery
            .as_ref()
            .ok_or_else(|| "no recovery store".to_owned())?;
        let content = recovery
            .read(key, generation)
            .ok_or_else(|| "recovery generation not found".to_owned())?;
        let loaded = load_ass(&content.bytes);
        let doc = Document::new(loaded.document);
        let file_layout = read_document_file_layout(&doc);
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tab_order.push(id);
        self.layouts.add_tab(id, TabStart::Copy);
        self.active_tab_index = Some(self.tab_order.len() - 1);
        self.layouts.show_tab(id, TabStart::Copy);
        let doc_id = self.store.create_unsaved(doc);
        self.tab_docs.insert(id, doc_id);
        self.tab_formats.insert(id, SubtitleFormat::Ass);
        if self.save_layout_in_file
            && let Some(encoded) = file_layout
        {
            let _ = self.layouts.set_file_arrangement(id, &encoded);
        }
        Ok(id)
    }

    /// Opens a legacy autosave ASS file and restores its `[Hikari]` layout if present.
    pub fn open_legacy_autosave(&mut self, path: &Path) -> Result<u64, String> {
        self.open_file(path, false)
    }

    /// Restores a session: session tab arrangement takes precedence over the file's `[Hikari]` layout;
    /// tabs whose session layout is empty (e.g. retried session file) take the file's layout.
    pub fn restore_session(&mut self, session: &Session) -> Result<Vec<u64>, String> {
        let mut opened = Vec::new();
        for tab in &session.tabs {
            let path = PathBuf::from(&tab.subtitles);
            let id = self.open_file(&path, false)?;
            if !tab.layout.is_empty() {
                let _ = self
                    .layouts
                    .set_tab_arrangement(id, tab.layout.as_bytes(), &tab.subtitles);
            }
            opened.push(id);
        }
        Ok(opened)
    }

    /// Parses a JSON session file (`{"tabs": [{"subtitles": ..., "layout": ...}]}`) and restores each tab.
    pub fn open_json_session(&mut self, json_bytes: &[u8]) -> Result<Vec<u64>, String> {
        let val: Value = serde_json::from_slice(json_bytes).map_err(|e| e.to_string())?;
        let tabs_arr = val
            .get("tabs")
            .and_then(Value::as_array)
            .ok_or_else(|| "missing tabs array".to_owned())?;
        let mut tabs = Vec::with_capacity(tabs_arr.len());
        for entry in tabs_arr {
            let subtitles = entry
                .get("subtitles")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let layout = match entry.get("layout") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Object(o)) => {
                    serde_json::to_string(&Value::Object(o.clone())).unwrap_or_default()
                }
                _ => String::new(),
            };
            tabs.push(SessionTab {
                subtitles,
                layout,
                ..SessionTab::default()
            });
        }
        let session = Session {
            header: "HikariSub v1".to_owned(),
            closed: val.get("closed").and_then(Value::as_bool).unwrap_or(false),
            tabs,
        };
        self.restore_session(&session)
    }

    /// Parses a legacy `.kls` session text (ignoring retired `Editor: 0` player flags so the editor
    /// always opens shown) and opens its tabs.
    pub fn open_legacy_session(&mut self, kls_text: &str) -> Result<Vec<u64>, String> {
        let decoded = decode_session_bytes(kls_text.as_bytes())
            .ok_or_else(|| "invalid legacy session".to_owned())?;
        let parsed = parse_session(&decoded).ok_or_else(|| "invalid legacy session".to_owned())?;
        self.restore_session(&parsed)
    }

    /// Saves the current session as JSON (without any retired `"editor"` key) and returns its bytes.
    pub fn save_last_session(&self, path: &Path) -> Result<Vec<u8>, String> {
        let mut tabs_json = Vec::with_capacity(self.tab_order.len());
        for &id in &self.tab_order {
            let subtitles = self
                .tab_paths
                .get(&id)
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let layout = self
                .layouts
                .tab_arrangement(id)
                .map(|a| String::from_utf8_lossy(&a.serialise()).into_owned())
                .unwrap_or_default();
            tabs_json.push(json!({
                "subtitles": subtitles,
                "layout": layout,
            }));
        }
        let doc = json!({
            "schema": 1,
            "tabs": tabs_json,
        });
        let bytes = serde_json::to_vec_pretty(&doc).unwrap_or_default();
        atomic_write(path, &bytes, None).map_err(|e| format!("{e:?}"))?;
        Ok(bytes)
    }

    /// Builds a [`Session`] snapshot of currently open tabs (for JSON/session round-trips).
    pub fn to_session(&self) -> Session {
        let tabs = self
            .tab_order
            .iter()
            .map(|&id| SessionTab {
                subtitles: self
                    .tab_paths
                    .get(&id)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                layout: self
                    .layouts
                    .tab_arrangement(id)
                    .map(|a| String::from_utf8_lossy(&a.serialise()).into_owned())
                    .unwrap_or_default(),
                ..SessionTab::default()
            })
            .collect();
        Session {
            header: "HikariSub v1".to_owned(),
            closed: true,
            tabs,
        }
    }
}

/// Convenience helper returning plugin panel title/plugin metadata remembered during validation.
pub fn remembered_plugin_panel_title(dock: &str) -> Option<(String, String)> {
    plugin_panel_info(dock).map(|i| (i.title, i.plugin_name))
}

/// Checks whether a preset carries an active mode (`"Translation"` or `"Karaoke"`).
pub fn preset_has_mode(preset: &str) -> Option<&'static str> {
    preset_mode(preset)
}

/// Returns the default `HotkeyWindow::Global` action check for retired commands.
pub fn retired_hotkey_window() -> HotkeyWindow {
    HotkeyWindow::Global
}

fn same_layout_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn other_tier(tier: Tier) -> Tier {
    match tier {
        Tier::Project => Tier::Mine,
        Tier::Mine => Tier::Project,
    }
}

fn saved_record_json(name: &str, arrangement: &WorkspaceArrangement) -> Map<String, Value> {
    let mut rec = Map::new();
    rec.insert("name".into(), Value::String(name.to_owned()));
    if let Ok(arr_val) = serde_json::from_slice::<Value>(&arrangement.serialise()) {
        rec.insert("arrangement".into(), arr_val);
    }
    rec
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn read_bounded_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > limit {
        return Err(format!("file exceeds {limit} byte limit"));
    }
    Ok(buf)
}

fn read_limited(path: &Path) -> (Option<Vec<u8>>, bool) {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return (None, false),
        Err(_) => return (None, true),
    };
    if meta.file_type().is_symlink() || meta.is_dir() {
        return (None, true);
    }
    let Ok(file) = File::open(path) else {
        return (None, true);
    };
    let mut buf = Vec::new();
    let mut limited = file.take((MAX_LAYOUT_BYTES + 1) as u64);
    if limited.read_to_end(&mut buf).is_err() {
        return (None, true);
    }
    (Some(buf), false)
}

fn keep_aside(from: &Path, to: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(from) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return false;
    }
    let Ok(file) = File::open(from) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file
        .take((MAX_LAYOUT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_LAYOUT_BYTES
    {
        return false;
    }
    write_atomically(to, &bytes)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> bool {
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        return false;
    }
    atomic_write(path, bytes, None).is_ok()
}

fn fmt_one(i18n: &I18n, id: &str, arg1: String) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(arg1));
    i18n.format(id, &args)
}

fn fmt_two(i18n: &I18n, id: &str, arg1: String, arg2: String) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(arg1));
    args.set("arg2", FluentValue::from(arg2));
    i18n.format(id, &args)
}
