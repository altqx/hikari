use std::collections::{BTreeMap, BTreeSet, HashSet};

use gpui::{Axis, Bounds, Pixels, Point, Size, WindowBounds, point, px, size};
use gpui_component::dock::{DockAreaState, DockPlacement, DockState, PanelInfo, PanelState};
use serde::{Deserialize, Serialize};

use crate::error::DockError;
use crate::floating::collect_state_panel_names;
use crate::geometry::{ScreenRect, reachable_on_screens};
use crate::header::DOCK_HEADER_HEIGHT;
use crate::place::PanelPlace;

pub const ENVELOPE_SCHEMA_VERSION: usize = 1;
pub const DEFAULT_MAX_PANELS: usize = 64;
const MIN_WINDOW_WIDTH: f32 = 240.0;
const MIN_WINDOW_HEIGHT: f32 = 100.0;

/// Serializable window geometry preserving restore size across windowed, maximized, and fullscreen states.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SavedWindowBounds {
    Windowed {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    Maximized {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    Fullscreen {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

impl SavedWindowBounds {
    pub fn from_gpui(bounds: WindowBounds) -> Self {
        let unpack = |b: Bounds<Pixels>| {
            (
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            )
        };
        match bounds {
            WindowBounds::Windowed(b) => {
                let (x, y, width, height) = unpack(b);
                Self::Windowed {
                    x,
                    y,
                    width,
                    height,
                }
            }
            WindowBounds::Maximized(b) => {
                let (x, y, width, height) = unpack(b);
                Self::Maximized {
                    x,
                    y,
                    width,
                    height,
                }
            }
            WindowBounds::Fullscreen(b) => {
                let (x, y, width, height) = unpack(b);
                Self::Fullscreen {
                    x,
                    y,
                    width,
                    height,
                }
            }
        }
    }

    pub fn to_gpui(&self) -> WindowBounds {
        let pack = |x: f32, y: f32, w: f32, h: f32| Bounds {
            origin: Point { x: px(x), y: px(y) },
            size: Size {
                width: px(w.max(MIN_WINDOW_WIDTH)),
                height: px(h.max(MIN_WINDOW_HEIGHT)),
            },
        };
        match *self {
            Self::Windowed {
                x,
                y,
                width,
                height,
            } => WindowBounds::Windowed(pack(x, y, width, height)),
            Self::Maximized {
                x,
                y,
                width,
                height,
            } => WindowBounds::Maximized(pack(x, y, width, height)),
            Self::Fullscreen {
                x,
                y,
                width,
                height,
            } => WindowBounds::Fullscreen(pack(x, y, width, height)),
        }
    }

    pub fn default_floating(offset_index: usize) -> Self {
        let offset = (offset_index as f32) * 32.0;
        Self::Windowed {
            x: 160.0 + offset,
            y: 120.0 + offset,
            width: 480.0,
            height: 360.0,
        }
    }

    pub fn is_valid(&self) -> bool {
        let (x, y, w, h) = self.rect();
        x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0
    }

    pub fn rect(&self) -> (f32, f32, f32, f32) {
        match *self {
            Self::Windowed {
                x,
                y,
                width,
                height,
            }
            | Self::Maximized {
                x,
                y,
                width,
                height,
            }
            | Self::Fullscreen {
                x,
                y,
                width,
                height,
            } => (x, y, width, height),
        }
    }

    fn with_rect(&self, x: f32, y: f32, width: f32, height: f32) -> Self {
        match *self {
            Self::Windowed { .. } => Self::Windowed {
                x,
                y,
                width,
                height,
            },
            Self::Maximized { .. } => Self::Maximized {
                x,
                y,
                width,
                height,
            },
            Self::Fullscreen { .. } => Self::Fullscreen {
                x,
                y,
                width,
                height,
            },
        }
    }

    /// Clamps bounds so the window stays completely reachable inside `available`.
    pub fn clamp_to_bounds(&self, available: Bounds<Pixels>) -> Self {
        let (mut x, mut y, mut w, mut h) = self.rect();
        let avail_x = f32::from(available.origin.x);
        let avail_y = f32::from(available.origin.y);
        let avail_w = f32::from(available.size.width).max(MIN_WINDOW_WIDTH);
        let avail_h = f32::from(available.size.height).max(MIN_WINDOW_HEIGHT);

        w = w.clamp(MIN_WINDOW_WIDTH, avail_w);
        h = h.clamp(MIN_WINDOW_HEIGHT, avail_h);
        x = x.clamp(avail_x, avail_x + avail_w - w);
        y = y.clamp(avail_y, avail_y + avail_h - h);
        self.with_rect(x, y, w, h)
    }

    pub(crate) fn reachable_on(&self, screens: &[ScreenRect], fallback: ScreenRect) -> Self {
        let frame = ScreenRect::from_gpui(self.to_bounds());
        let fitted = reachable_on_screens(frame, DOCK_HEADER_HEIGHT as i32, screens, fallback);
        if fitted == frame {
            return self.clone();
        }
        let b = fitted.to_gpui();
        self.with_rect(
            b.origin.x.into(),
            b.origin.y.into(),
            b.size.width.into(),
            b.size.height.into(),
        )
    }

    /// Converts screen coordinates to an offset relative to `main_origin` for file-portable layouts.
    pub fn relative_to(&self, main_origin: Point<Pixels>) -> Self {
        let (x, y, w, h) = self.rect();
        self.with_rect(
            x - f32::from(main_origin.x),
            y - f32::from(main_origin.y),
            w,
            h,
        )
    }

    /// Resolves a main-window-relative offset back into screen coordinates.
    pub fn resolve_from(&self, main_origin: Point<Pixels>) -> Self {
        let (x, y, w, h) = self.rect();
        self.with_rect(
            x + f32::from(main_origin.x),
            y + f32::from(main_origin.y),
            w,
            h,
        )
    }

    pub fn to_bounds(&self) -> Bounds<Pixels> {
        let (x, y, w, h) = self.rect();
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        }
    }
}

/// Persisted state for one floating panel window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloatingPanelState {
    pub panel_name: String,
    pub last_placement: DockPlacement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<SavedWindowBounds>,
    #[serde(default = "default_true")]
    pub open: bool,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub state: serde_json::Value,
}

/// Persisted state for one floating OS window and its embedded dock layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloatingWindowState {
    pub dock: DockAreaState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<SavedWindowBounds>,
    #[serde(default = "default_true")]
    pub open: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<FloatingPanelState>,
}

impl FloatingWindowState {
    /// Wraps a legacy single-panel [`FloatingPanelState`] as a one-panel floating window.
    pub fn from_legacy_panel(panel: FloatingPanelState) -> Self {
        let bounds = panel.bounds.clone();
        let open = panel.open;
        let leaf = PanelState {
            panel_name: panel.panel_name.clone(),
            children: Vec::new(),
            info: PanelInfo::panel(panel.state.clone()),
        };
        let tabs = PanelState {
            panel_name: "TabPanel".to_owned(),
            children: vec![leaf],
            info: PanelInfo::tabs(0),
        };
        let center = PanelState {
            panel_name: "StackPanel".to_owned(),
            children: vec![tabs],
            info: PanelInfo::stack(Vec::new(), Axis::Horizontal),
        };
        Self {
            dock: DockAreaState {
                version: None,
                center,
                left_dock: None,
                right_dock: None,
                bottom_dock: None,
            },
            bounds,
            open,
            panels: vec![panel],
        }
    }
}

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Versioned HikariSub arrangement envelope shared by `layout.json`, `layouts.json`,
/// Session `Layout:` lines (ADR 0020), and ASS `[Hikari]` sections.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceEnvelope {
    pub version: usize,
    pub preset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_layout: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    pub dock: DockAreaState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floating: Vec<FloatingPanelState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floating_windows: Vec<FloatingWindowState>,
    /// Where each floating or closed panel was docked.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, PanelPlace>,
    /// The last window bounds of each panel that floated and doesn't now.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub float_bounds: BTreeMap<String, SavedWindowBounds>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub closed_floating: BTreeSet<String>,
}

/// Result of parsing and validating a serialized [`WorkspaceEnvelope`].
#[derive(Clone, Debug, PartialEq)]
pub enum RestoreOutcome {
    Restored(Box<WorkspaceEnvelope>),
    Rejected {
        rejected_text: String,
        reason: String,
    },
}

impl WorkspaceEnvelope {
    pub fn new(preset: impl Into<String>, dock: DockAreaState) -> Self {
        Self {
            version: ENVELOPE_SCHEMA_VERSION,
            preset: preset.into(),
            saved_layout: None,
            locked: false,
            dock,
            floating: Vec::new(),
            floating_windows: Vec::new(),
            places: BTreeMap::new(),
            float_bounds: BTreeMap::new(),
            closed_floating: BTreeSet::new(),
        }
    }

    /// Returns all floating windows, upgrading any legacy `floating` entries into one-panel windows.
    pub fn resolved_floating_windows(&self) -> Vec<FloatingWindowState> {
        let mut windows = self.floating_windows.clone();
        windows.extend(
            self.floating
                .iter()
                .cloned()
                .map(FloatingWindowState::from_legacy_panel),
        );
        windows
    }

    pub fn to_json(&self) -> Result<String, DockError> {
        serde_json::to_string_pretty(self).map_err(|err| DockError::Serialization(err.to_string()))
    }

    pub fn to_compact_json(&self) -> Result<String, DockError> {
        serde_json::to_string(self).map_err(|err| DockError::Serialization(err.to_string()))
    }

    /// Returns a copy with floating window bounds expressed relative to `main_origin` (WS2 file form).
    pub fn for_file(&self, main_origin: Point<Pixels>) -> Self {
        let mut copy = self.clone();
        for fp in &mut copy.floating {
            if let Some(bounds) = &fp.bounds {
                fp.bounds = Some(bounds.relative_to(main_origin));
            }
        }
        for fw in &mut copy.floating_windows {
            if let Some(bounds) = &fw.bounds {
                fw.bounds = Some(bounds.relative_to(main_origin));
            }
            for fp in &mut fw.panels {
                if let Some(bounds) = &fp.bounds {
                    fp.bounds = Some(bounds.relative_to(main_origin));
                }
            }
        }
        for bounds in copy.float_bounds.values_mut() {
            *bounds = bounds.relative_to(main_origin);
        }
        copy
    }

    /// Resolves a file-form envelope's floating bounds against `main_origin` and clamps them to `available`.
    pub fn resolve_from_file(
        &self,
        main_origin: Point<Pixels>,
        available: Option<Bounds<Pixels>>,
    ) -> Self {
        let mut copy = self.clone();
        let resolve = |bounds: &SavedWindowBounds| {
            let resolved = bounds.resolve_from(main_origin);
            match available {
                Some(area) => resolved.clamp_to_bounds(area),
                None => resolved,
            }
        };
        for fp in &mut copy.floating {
            if let Some(bounds) = &fp.bounds {
                fp.bounds = Some(resolve(bounds));
            }
        }
        for fw in &mut copy.floating_windows {
            if let Some(bounds) = &fw.bounds {
                fw.bounds = Some(resolve(bounds));
            }
            for fp in &mut fw.panels {
                if let Some(bounds) = &fp.bounds {
                    fp.bounds = Some(resolve(bounds));
                }
            }
        }
        for bounds in copy.float_bounds.values_mut() {
            *bounds = resolve(bounds);
        }
        copy
    }

    /// Upgrades legacy single-panel `floating` entries into `floating_windows` and enforces DK4
    /// lock-layout invariants: a layout read back locked with any open floating window comes back
    /// unlocked.
    pub fn normalize(&mut self) {
        if !self.floating.is_empty() {
            let legacy = std::mem::take(&mut self.floating);
            self.floating_windows.extend(
                legacy
                    .into_iter()
                    .map(FloatingWindowState::from_legacy_panel),
            );
        }
        if self.locked && self.floating_windows.iter().any(|fw| fw.open) {
            self.locked = false;
        }
    }

    pub fn parse_and_validate(raw: &str, max_panels: usize) -> RestoreOutcome {
        let mut parsed: WorkspaceEnvelope = match serde_json::from_str(raw) {
            Ok(env) => env,
            Err(err) => {
                return RestoreOutcome::Rejected {
                    rejected_text: raw.to_string(),
                    reason: format!("malformed layout JSON: {err}"),
                };
            }
        };
        parsed.drop_docked_copies_of_floats();
        if let Err(reason) = parsed.validate(max_panels) {
            return RestoreOutcome::Rejected {
                rejected_text: raw.to_string(),
                reason,
            };
        }
        parsed.normalize();
        RestoreOutcome::Restored(Box::new(parsed))
    }

    pub fn validate(&self, max_panels: usize) -> Result<(), String> {
        if self.version != ENVELOPE_SCHEMA_VERSION {
            return Err(format!(
                "unsupported envelope version {} (expected {})",
                self.version, ENVELOPE_SCHEMA_VERSION
            ));
        }
        if self.preset.trim().is_empty() {
            return Err("envelope preset name is empty".to_string());
        }
        let mut seen = HashSet::new();
        let mut center_panels = 0usize;
        collect_and_check_panels(&self.dock.center, &mut seen, &mut center_panels, max_panels)?;
        if center_panels == 0 {
            return Err("center dock region contains no panels".to_string());
        }
        for dock in [
            self.dock.left_dock.as_ref(),
            self.dock.right_dock.as_ref(),
            self.dock.bottom_dock.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            let mut region_count = 0usize;
            collect_and_check_panels(dock.panel(), &mut seen, &mut region_count, max_panels)?;
        }
        for fp in &self.floating {
            if fp.panel_name.trim().is_empty() {
                return Err("floating panel entry has empty panel_name".to_string());
            }
            if fp.open && !seen.insert(fp.panel_name.clone()) {
                return Err(format!("duplicate panel '{}' in layout", fp.panel_name));
            }
            if seen.len() > max_panels {
                return Err(format!("layout exceeds maximum of {max_panels} panels"));
            }
            if let Some(bounds) = &fp.bounds
                && !bounds.is_valid()
            {
                return Err(format!(
                    "floating panel '{}' has invalid bounds",
                    fp.panel_name
                ));
            }
        }
        for fw in &self.floating_windows {
            if let Some(bounds) = &fw.bounds
                && !bounds.is_valid()
            {
                return Err("floating window has invalid bounds".to_string());
            }
            let mut window_seen = HashSet::new();
            let mut window_panels = 0usize;
            collect_and_check_panels(
                &fw.dock.center,
                &mut window_seen,
                &mut window_panels,
                max_panels,
            )?;
            for dock in [
                fw.dock.left_dock.as_ref(),
                fw.dock.right_dock.as_ref(),
                fw.dock.bottom_dock.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                let mut region_count = 0usize;
                collect_and_check_panels(
                    dock.panel(),
                    &mut window_seen,
                    &mut region_count,
                    max_panels,
                )?;
                window_panels += region_count;
            }
            let mut meta_seen = HashSet::new();
            for fp in &fw.panels {
                if fp.panel_name.trim().is_empty() {
                    return Err("floating panel entry has empty panel_name".to_string());
                }
                if !meta_seen.insert(fp.panel_name.clone()) {
                    return Err(format!(
                        "duplicate floating panel metadata '{}'",
                        fp.panel_name
                    ));
                }
                if let Some(bounds) = &fp.bounds
                    && !bounds.is_valid()
                {
                    return Err(format!(
                        "floating panel '{}' has invalid bounds",
                        fp.panel_name
                    ));
                }
            }
            if fw.open {
                if window_panels == 0 && fw.panels.is_empty() {
                    return Err("floating window contains no panels".to_string());
                }
                let names: Vec<String> = if window_seen.is_empty() {
                    fw.panels
                        .iter()
                        .filter(|fp| fp.open)
                        .map(|fp| fp.panel_name.clone())
                        .collect()
                } else {
                    window_seen.into_iter().collect()
                };
                for name in names {
                    if !seen.insert(name.clone()) {
                        return Err(format!("duplicate panel '{name}' in layout"));
                    }
                    if seen.len() > max_panels {
                        return Err(format!("layout exceeds maximum of {max_panels} panels"));
                    }
                }
            }
        }
        Ok(())
    }

    fn drop_docked_copies_of_floats(&mut self) {
        let mut floating = Vec::new();
        for window in self.resolved_floating_windows() {
            if !window.open {
                continue;
            }
            let known = floating.len();
            collect_state_panel_names(&window.dock.center, &mut floating);
            if floating.len() == known {
                let open = window.panels.into_iter().filter(|panel| panel.open);
                floating.extend(open.map(|panel| panel.panel_name));
            }
        }
        if floating.is_empty() {
            return;
        }
        if let Some(center) = without_panels(&self.dock.center, &floating) {
            self.dock.center = center;
        }
        for dock in [
            &mut self.dock.left_dock,
            &mut self.dock.right_dock,
            &mut self.dock.bottom_dock,
        ] {
            *dock = dock.take().and_then(|dock| {
                let panel = without_panels(dock.panel(), &floating)?;
                Some(DockState::new(
                    panel,
                    dock.placement(),
                    dock.size(),
                    dock.open(),
                ))
            });
        }
    }

    pub fn structural_eq(&self, other: &Self) -> bool {
        self.locked == other.locked
            && self.dock == other.dock
            && self.resolved_floating_windows() == other.resolved_floating_windows()
    }
}

fn without_panels(state: &PanelState, gone: &[String]) -> Option<PanelState> {
    if let PanelInfo::Panel(_) = state.info {
        return (!gone.contains(&state.panel_name)).then(|| state.clone());
    }
    let kept: Vec<(usize, PanelState)> = state
        .children
        .iter()
        .enumerate()
        .filter_map(|(ix, child)| Some((ix, without_panels(child, gone)?)))
        .collect();
    if kept.is_empty() && !state.children.is_empty() {
        return None;
    }
    let mut left = state.clone();
    match &mut left.info {
        PanelInfo::Stack { sizes, .. } if sizes.len() == state.children.len() => {
            *sizes = kept.iter().map(|(ix, _)| sizes[*ix]).collect();
        }
        PanelInfo::Tabs { active_index } => {
            let before = kept.iter().filter(|(ix, _)| *ix < *active_index).count();
            *active_index = before.min(kept.len().saturating_sub(1));
        }
        _ => {}
    }
    left.children = kept.into_iter().map(|(_, child)| child).collect();
    Some(left)
}

fn collect_and_check_panels(
    state: &PanelState,
    seen: &mut HashSet<String>,
    region_count: &mut usize,
    max_panels: usize,
) -> Result<(), String> {
    match state.info {
        PanelInfo::Panel(_) => {
            if !state.panel_name.is_empty() {
                if !seen.insert(state.panel_name.clone()) {
                    return Err(format!("duplicate panel '{}' in layout", state.panel_name));
                }
                if seen.len() > max_panels {
                    return Err(format!("layout exceeds maximum of {max_panels} panels"));
                }
                *region_count += 1;
            }
        }
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => {
            if state.children.len() > max_panels {
                return Err(format!(
                    "container exceeds maximum of {max_panels} children"
                ));
            }
            for child in &state.children {
                collect_and_check_panels(child, seen, region_count, max_panels)?;
            }
        }
    }
    Ok(())
}

/// Counts non-empty leaf panels inside a [`PanelState`] tree.
pub fn count_leaf_panels(state: &PanelState) -> usize {
    match state.info {
        PanelInfo::Panel(_) => usize::from(!state.panel_name.is_empty()),
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => {
            state.children.iter().map(count_leaf_panels).sum()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(name: &str) -> PanelState {
        PanelState {
            panel_name: name.to_owned(),
            children: Vec::new(),
            info: PanelInfo::panel(serde_json::Value::Null),
        }
    }

    fn tabs(names: &[&str], active: usize) -> PanelState {
        PanelState {
            panel_name: "TabPanel".to_owned(),
            children: names.iter().map(|n| leaf(n)).collect(),
            info: PanelInfo::tabs(active),
        }
    }

    fn main_dock() -> DockAreaState {
        DockAreaState {
            version: Some(ENVELOPE_SCHEMA_VERSION),
            center: PanelState {
                panel_name: "StackPanel".to_owned(),
                children: vec![tabs(&["Editor", "Grid"], 0)],
                info: PanelInfo::stack(vec![px(800.0)], Axis::Horizontal),
            },
            left_dock: None,
            right_dock: None,
            bottom_dock: None,
        }
    }

    #[test]
    fn floating_window_envelope_roundtrip_and_legacy_migration() {
        let float_dock = DockAreaState {
            version: None,
            center: PanelState {
                panel_name: "StackPanel".to_owned(),
                children: vec![tabs(&["a", "b"], 1), tabs(&["c"], 0)],
                info: PanelInfo::stack(vec![px(420.0), px(380.0)], Axis::Horizontal),
            },
            left_dock: None,
            right_dock: None,
            bottom_dock: None,
        };
        let float_bounds = SavedWindowBounds::Windowed {
            x: 120.0,
            y: 80.0,
            width: 800.0,
            height: 400.0,
        };
        let mut env = WorkspaceEnvelope::new("Editing", main_dock());
        env.floating_windows.push(FloatingWindowState {
            dock: float_dock.clone(),
            bounds: Some(float_bounds.clone()),
            open: true,
            panels: vec![
                FloatingPanelState {
                    panel_name: "a".to_owned(),
                    last_placement: DockPlacement::Right,
                    bounds: None,
                    open: true,
                    state: serde_json::json!({"tab": 0}),
                },
                FloatingPanelState {
                    panel_name: "b".to_owned(),
                    last_placement: DockPlacement::Right,
                    bounds: None,
                    open: true,
                    state: serde_json::Value::Null,
                },
                FloatingPanelState {
                    panel_name: "c".to_owned(),
                    last_placement: DockPlacement::Bottom,
                    bounds: None,
                    open: true,
                    state: serde_json::Value::Null,
                },
            ],
        });

        let json = env.to_json().expect("serialize envelope");
        let parsed_value: serde_json::Value = serde_json::from_str(&json).expect("json value");
        assert!(parsed_value.get("floating_windows").is_some());
        assert!(parsed_value.get("floating").is_none());

        let RestoreOutcome::Restored(roundtripped) =
            WorkspaceEnvelope::parse_and_validate(&json, DEFAULT_MAX_PANELS)
        else {
            panic!("expected valid envelope roundtrip");
        };
        assert_eq!(*roundtripped, env);
        assert_eq!(roundtripped.floating_windows[0].dock, float_dock);
        assert_eq!(
            roundtripped.floating_windows[0].dock.center.children[0]
                .info
                .active_index(),
            Some(1)
        );
        assert_eq!(
            roundtripped.floating_windows[0].dock.center.children[1].children[0].panel_name,
            "c"
        );

        let file_form = env.for_file(point(px(20.0), px(30.0)));
        assert_eq!(
            file_form.floating_windows[0].bounds,
            Some(SavedWindowBounds::Windowed {
                x: 100.0,
                y: 50.0,
                width: 800.0,
                height: 400.0,
            })
        );
        let resolved = file_form.resolve_from_file(point(px(20.0), px(30.0)), None);
        assert_eq!(resolved.floating_windows[0].bounds, Some(float_bounds));

        let legacy = serde_json::json!({
            "version": ENVELOPE_SCHEMA_VERSION,
            "preset": "Editing",
            "locked": true,
            "dock": main_dock(),
            "floating": [
                {
                    "panel_name": "Styles",
                    "last_placement": "right",
                    "bounds": {
                        "mode": "windowed",
                        "x": 200.0,
                        "y": 150.0,
                        "width": 480.0,
                        "height": 360.0
                    },
                    "open": true,
                    "state": {"filter": "default"}
                },
                {
                    "panel_name": "Search",
                    "last_placement": "bottom",
                    "open": true
                }
            ]
        });
        let legacy_raw = serde_json::to_string(&legacy).expect("serialize legacy");
        let RestoreOutcome::Restored(migrated) =
            WorkspaceEnvelope::parse_and_validate(&legacy_raw, DEFAULT_MAX_PANELS)
        else {
            panic!("expected legacy envelope to parse");
        };
        assert!(!migrated.locked);
        assert!(migrated.floating.is_empty());
        assert_eq!(migrated.floating_windows.len(), 2);
        assert_eq!(
            migrated.floating_windows[0].dock.center.children[0].children[0].panel_name,
            "Styles"
        );
        assert_eq!(
            migrated.floating_windows[0].panels[0].last_placement,
            DockPlacement::Right
        );
        assert_eq!(
            migrated.floating_windows[0].panels[0].state,
            serde_json::json!({"filter": "default"})
        );
        assert_eq!(
            migrated.floating_windows[1].dock.center.children[0].children[0].panel_name,
            "Search"
        );
        assert_eq!(
            migrated.floating_windows[1].panels[0].last_placement,
            DockPlacement::Bottom
        );

        let re_dumped: serde_json::Value =
            serde_json::from_str(&migrated.to_json().expect("re-serialize")).expect("value");
        assert!(re_dumped.get("floating").is_none());
        assert_eq!(
            re_dumped["floating_windows"].as_array().map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn a_layout_saved_with_a_docked_copy_of_a_floating_panel_opens_with_the_floating_one() {
        let mut envelope = WorkspaceEnvelope::new("Timing", main_dock());
        envelope.dock.center.children =
            vec![tabs(&["Editor", "video", "Grid"], 2), tabs(&["Styles"], 0)];
        envelope.dock.center.info = PanelInfo::stack(vec![px(500.0), px(300.0)], Axis::Horizontal);
        envelope.dock.left_dock = Some(DockState::new(
            tabs(&["Styles"], 0),
            DockPlacement::Left,
            px(200.0),
            true,
        ));
        for name in ["video", "Styles"] {
            envelope.floating_windows.push(FloatingWindowState {
                dock: DockAreaState {
                    center: tabs(&[name], 0),
                    ..Default::default()
                },
                bounds: None,
                open: true,
                panels: Vec::new(),
            });
        }
        let raw = envelope.to_json().expect("json");
        let RestoreOutcome::Restored(opened) = WorkspaceEnvelope::parse_and_validate(&raw, 40)
        else {
            panic!("the layout is still usable");
        };
        assert_eq!(opened.dock.center.children, [tabs(&["Editor", "Grid"], 1)]);
        assert_eq!(
            opened.dock.center.info,
            PanelInfo::stack(vec![px(500.0)], Axis::Horizontal)
        );
        assert_eq!(opened.dock.left_dock, None);
        assert_eq!(opened.floating_windows, envelope.floating_windows);
    }
}
