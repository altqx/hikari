use std::collections::HashSet;

use gpui::{Bounds, Pixels, Point, Size, WindowBounds, point, px, size};
use gpui_component::dock::{DockAreaState, DockPlacement, PanelInfo, PanelState};
use serde::{Deserialize, Serialize};

use crate::error::DockError;

pub const ENVELOPE_SCHEMA_VERSION: usize = 1;
pub const DEFAULT_MAX_PANELS: usize = 64;
const MIN_WINDOW_WIDTH: f32 = 240.0;
const MIN_WINDOW_HEIGHT: f32 = 160.0;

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
        }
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
        copy
    }

    /// Resolves a file-form envelope's floating bounds against `main_origin` and clamps them to `available`.
    pub fn resolve_from_file(
        &self,
        main_origin: Point<Pixels>,
        available: Option<Bounds<Pixels>>,
    ) -> Self {
        let mut copy = self.clone();
        for fp in &mut copy.floating {
            if let Some(bounds) = &fp.bounds {
                let resolved = bounds.resolve_from(main_origin);
                fp.bounds = Some(match available {
                    Some(area) => resolved.clamp_to_bounds(area),
                    None => resolved,
                });
            }
        }
        copy
    }

    /// Enforces DK4 lock-layout invariants: a layout read back locked with any open floating panel
    /// comes back unlocked.
    pub fn normalize(&mut self) {
        if self.locked && self.floating.iter().any(|fp| fp.open) {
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
        Ok(())
    }

    pub fn structural_eq(&self, other: &Self) -> bool {
        self.locked == other.locked && self.dock == other.dock && self.floating == other.floating
    }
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
