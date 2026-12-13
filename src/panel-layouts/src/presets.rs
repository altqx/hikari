use std::collections::BTreeMap;

use gpui::px;
use gpui_component::dock::{DockAreaState, DockPlacement, DockState, PanelInfo, PanelState};
use hikari_dock::WorkspaceEnvelope;

pub const PRESET_EDITING: &str = "Editing";
pub const PRESET_TIMING: &str = "Timing";
pub const PRESET_TRANSLATION: &str = "Translation";
pub const PRESET_TYPESETTING: &str = "Typesetting";
pub const PRESET_KARAOKE: &str = "Karaoke";

pub const PRESET_NAMES: [&str; 5] = [
    PRESET_EDITING,
    PRESET_TIMING,
    PRESET_TRANSLATION,
    PRESET_TYPESETTING,
    PRESET_KARAOKE,
];

/// Returns the mode attached to a preset (`"Translation"` or `"Karaoke"`), or `None`.
pub fn preset_mode(name: &str) -> Option<&'static str> {
    match name {
        PRESET_TRANSLATION => Some(PRESET_TRANSLATION),
        PRESET_KARAOKE => Some(PRESET_KARAOKE),
        _ => None,
    }
}

/// Panel bounding rectangle inside a window viewport for preset layout geometry checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl PanelRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }
}

/// Canonical panel membership and layout geometry for one of the five shipped presets.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetArrangement {
    pub preset: String,
    pub open_panels: Vec<String>,
    pub closed_places: BTreeMap<String, PanelPlace>,
    pub tabbed_groups: Vec<Vec<String>>,
    pub rects: BTreeMap<String, PanelRect>,
}

/// Remembered dock position for a panel when closed and reopened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelPlace {
    TabbedWith(String),
    Above(String),
    RightOf(String),
}

impl PresetArrangement {
    /// Builds the shipped arrangement for `preset` inside a `(width, height)` middle area.
    pub fn for_preset(preset: &str, width: f32, height: f32) -> Self {
        let mut rects = BTreeMap::new();
        let mut closed_places = BTreeMap::new();
        let mut tabbed_groups = Vec::new();
        let open_panels: Vec<String> = match preset {
            PRESET_TIMING => {
                let top_h = (height * 0.42).round();
                let left_w = (width * 0.55).round();
                rects.insert("Audio".into(), PanelRect::new(0.0, 0.0, left_w, top_h));
                rects.insert(
                    "Editor".into(),
                    PanelRect::new(left_w, 0.0, width - left_w, top_h),
                );
                rects.insert(
                    "Grid".into(),
                    PanelRect::new(0.0, top_h, width, height - top_h),
                );
                vec!["Audio".into(), "Editor".into(), "Grid".into()]
            }
            PRESET_TRANSLATION => {
                let top_h = (height * 0.45).round();
                let video_w = (width * 0.45).round();
                let right_w = width - video_w;
                let orig_h = (top_h * 0.46).round();
                rects.insert("Video".into(), PanelRect::new(0.0, 0.0, video_w, top_h));
                rects.insert(
                    "Original".into(),
                    PanelRect::new(video_w, 0.0, right_w, orig_h),
                );
                rects.insert(
                    "Editor".into(),
                    PanelRect::new(video_w, orig_h, right_w, top_h - orig_h),
                );
                rects.insert(
                    "Grid".into(),
                    PanelRect::new(0.0, top_h, width, height - top_h),
                );
                vec![
                    "Video".into(),
                    "Original".into(),
                    "Editor".into(),
                    "Grid".into(),
                ]
            }
            PRESET_TYPESETTING => {
                let top_h = (height * 0.56).round();
                let video_w = (width * 0.58).round();
                let right_w = width - video_w;
                let styles_h = (top_h * 0.55).round();
                rects.insert("Video".into(), PanelRect::new(0.0, 0.0, video_w, top_h));
                rects.insert(
                    "Styles".into(),
                    PanelRect::new(video_w, 0.0, right_w, styles_h),
                );
                rects.insert(
                    "Editor".into(),
                    PanelRect::new(video_w, styles_h, right_w, top_h - styles_h),
                );
                rects.insert(
                    "Grid".into(),
                    PanelRect::new(0.0, top_h, width, height - top_h),
                );
                closed_places.insert("Audio".into(), PanelPlace::Above("Editor".into()));
                vec![
                    "Video".into(),
                    "Styles".into(),
                    "Editor".into(),
                    "Grid".into(),
                ]
            }
            PRESET_KARAOKE => {
                let grid_h = (22.0 * 7.5_f32).min(height * 0.25).round();
                let audio_h = ((height - grid_h) * 0.34).round();
                let top_h = (height - audio_h - grid_h).max(160.0);
                let video_w = (width * 0.42).round();
                let template_w = width - video_w;
                rects.insert("Video".into(), PanelRect::new(0.0, 0.0, video_w, top_h));
                rects.insert(
                    "Template".into(),
                    PanelRect::new(video_w, 0.0, template_w, top_h),
                );
                rects.insert("Audio".into(), PanelRect::new(0.0, top_h, width, audio_h));
                rects.insert(
                    "Grid".into(),
                    PanelRect::new(0.0, top_h + audio_h, width, grid_h),
                );
                tabbed_groups.push(vec!["Template".into(), "Editor".into()]);
                closed_places.insert("Editor".into(), PanelPlace::TabbedWith("Template".into()));
                vec![
                    "Video".into(),
                    "Template".into(),
                    "Audio".into(),
                    "Grid".into(),
                ]
            }
            _ => {
                let top_h = (height * 0.48).round();
                let video_w = (width * 0.46).round();
                let right_w = width - video_w;
                let audio_h = (top_h * 0.48).round();
                rects.insert("Video".into(), PanelRect::new(0.0, 0.0, video_w, top_h));
                rects.insert(
                    "Audio".into(),
                    PanelRect::new(video_w, 0.0, right_w, audio_h),
                );
                rects.insert(
                    "Editor".into(),
                    PanelRect::new(video_w, audio_h, right_w, top_h - audio_h),
                );
                rects.insert(
                    "Grid".into(),
                    PanelRect::new(0.0, top_h, width, height - top_h),
                );
                closed_places.insert("Styles".into(), PanelPlace::TabbedWith("Editor".into()));
                vec![
                    "Video".into(),
                    "Audio".into(),
                    "Editor".into(),
                    "Grid".into(),
                ]
            }
        };
        Self {
            preset: if PRESET_NAMES.contains(&preset) {
                preset.to_owned()
            } else {
                PRESET_EDITING.to_owned()
            },
            open_panels,
            closed_places,
            tabbed_groups,
            rects,
        }
    }

    pub fn is_open(&self, panel: &str) -> bool {
        self.open_panels.iter().any(|p| p == panel)
    }

    pub fn has_place(&self, panel: &str) -> bool {
        self.is_open(panel) || self.closed_places.contains_key(panel)
    }

    pub fn close_panel(&mut self, panel: &str) {
        self.open_panels.retain(|p| p != panel);
    }

    pub fn show_panel(&mut self, panel: &str) {
        if self.is_open(panel) {
            return;
        }
        let place = self
            .closed_places
            .get(panel)
            .cloned()
            .or_else(|| (panel == "Styles").then(|| PanelPlace::TabbedWith("Editor".into())));
        match place {
            Some(PanelPlace::TabbedWith(peer)) => {
                if let Some(peer_rect) = self.rects.get(&peer).copied() {
                    self.rects.insert(panel.to_owned(), peer_rect);
                }
                if let Some(group) = self
                    .tabbed_groups
                    .iter_mut()
                    .find(|g| g.iter().any(|p| p == &peer))
                {
                    if !group.iter().any(|p| p == panel) {
                        group.push(panel.to_owned());
                    }
                } else {
                    self.tabbed_groups.push(vec![peer, panel.to_owned()]);
                }
            }
            Some(PanelPlace::Above(peer)) => {
                if let Some(peer_rect) = self.rects.get(&peer).copied() {
                    let half = (peer_rect.height * 0.5).round();
                    self.rects.insert(
                        panel.to_owned(),
                        PanelRect::new(peer_rect.x, peer_rect.y, peer_rect.width, half),
                    );
                    self.rects.insert(
                        peer,
                        PanelRect::new(
                            peer_rect.x,
                            peer_rect.y + half,
                            peer_rect.width,
                            peer_rect.height - half,
                        ),
                    );
                }
            }
            Some(PanelPlace::RightOf(peer)) => {
                if let Some(peer_rect) = self.rects.get(&peer).copied() {
                    let side_w = (peer_rect.width * 0.3).round();
                    self.rects.insert(
                        panel.to_owned(),
                        PanelRect::new(
                            peer_rect.x + peer_rect.width - side_w,
                            peer_rect.y,
                            side_w,
                            peer_rect.height,
                        ),
                    );
                }
            }
            None => {}
        }
        self.open_panels.push(panel.to_owned());
    }

    pub fn tab_count(&self, panel: &str) -> usize {
        self.tabbed_groups
            .iter()
            .find(|g| g.iter().any(|p| p == panel))
            .map_or(usize::from(self.is_open(panel)), Vec::len)
    }

    pub fn is_panel_visible(&self, panel: &str) -> bool {
        if !self.is_open(panel) {
            return false;
        }
        if let Some(group) = self
            .tabbed_groups
            .iter()
            .find(|g| g.iter().any(|p| p == panel))
        {
            return group
                .iter()
                .rev()
                .find(|p| self.is_open(p))
                .is_some_and(|active| active == panel);
        }
        true
    }

    pub fn to_envelope(&self) -> WorkspaceEnvelope {
        let children: Vec<PanelState> = self
            .open_panels
            .iter()
            .map(|name| PanelState {
                panel_name: name.clone(),
                info: PanelInfo::panel(serde_json::Value::Null),
                ..PanelState::default()
            })
            .collect();
        let center = PanelState {
            info: PanelInfo::tabs(0),
            children,
            ..PanelState::default()
        };
        let dock = DockAreaState {
            version: Some(1),
            center,
            left_dock: None,
            right_dock: None,
            bottom_dock: None,
        };
        WorkspaceEnvelope::new(&self.preset, dock)
    }

    pub fn with_dock_panel(&self, panel_name: &str) -> WorkspaceEnvelope {
        let mut env = self.to_envelope();
        env.dock.right_dock = Some(DockState::new(
            PanelState {
                info: PanelInfo::tabs(0),
                children: vec![PanelState {
                    panel_name: panel_name.to_owned(),
                    info: PanelInfo::panel(serde_json::Value::Null),
                    ..PanelState::default()
                }],
                ..PanelState::default()
            },
            DockPlacement::Right,
            px(280.0),
            true,
        ));
        env
    }
}

/// Signal emitted when switching into or out of a mode-carrying preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetModeEvent {
    Chosen(String),
    Left(String),
}

/// Tracks active preset per tab, saved layout origin presets, and mode transition events.
#[derive(Clone, Debug)]
pub struct PresetModeTracker {
    tabs: Vec<String>,
    active_tab: usize,
    saved_layouts: BTreeMap<String, String>,
    events: Vec<PresetModeEvent>,
}

impl Default for PresetModeTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl PresetModeTracker {
    pub fn new() -> Self {
        Self {
            tabs: vec![PRESET_EDITING.to_owned()],
            active_tab: 0,
            saved_layouts: BTreeMap::new(),
            events: Vec::new(),
        }
    }

    pub fn active_preset(&self) -> &str {
        self.tabs
            .get(self.active_tab)
            .map_or(PRESET_EDITING, String::as_str)
    }

    pub fn add_tab(&mut self) -> usize {
        self.tabs.push(PRESET_EDITING.to_owned());
        self.tabs.len() - 1
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_tab = index;
        }
    }

    pub fn apply_preset(&mut self, preset: &str) {
        let previous = self.active_preset().to_owned();
        let prev_mode = preset_mode(&previous);
        let next_mode = preset_mode(preset);
        if let Some(slot) = self.tabs.get_mut(self.active_tab) {
            *slot = preset.to_owned();
        }
        if prev_mode != next_mode {
            if let Some(left) = prev_mode {
                self.events.push(PresetModeEvent::Left(left.to_owned()));
            }
            if let Some(chosen) = next_mode {
                self.events.push(PresetModeEvent::Chosen(chosen.to_owned()));
            }
        }
    }

    pub fn reset_current_layout(&mut self) -> bool {
        true
    }

    pub fn save_layout_as(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.saved_layouts
            .insert(trimmed.to_owned(), self.active_preset().to_owned());
        true
    }

    pub fn apply_saved_layout(&mut self, name: &str) -> bool {
        let Some(origin_preset) = self.saved_layouts.get(name).cloned() else {
            return false;
        };
        self.apply_preset(&origin_preset);
        true
    }

    pub fn events(&self) -> &[PresetModeEvent] {
        &self.events
    }

    pub fn chosen_modes(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter_map(|e| match e {
                PresetModeEvent::Chosen(m) => Some(m.as_str()),
                PresetModeEvent::Left(_) => None,
            })
            .collect()
    }

    pub fn left_modes(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter_map(|e| match e {
                PresetModeEvent::Left(m) => Some(m.as_str()),
                PresetModeEvent::Chosen(_) => None,
            })
            .collect()
    }
}
