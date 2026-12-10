use gpui::{Bounds, Pixels, Point, Size, WindowBounds, point, px, size};
use gpui_component::dock::{DockAreaState, DockPlacement, PanelInfo, PanelState};
use serde::{Deserialize, Serialize};

pub const ENVELOPE_VERSION: usize = 1;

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
                width: px(w.max(240.)),
                height: px(h.max(160.)),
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

    pub fn to_bounds_size(&self) -> Bounds<Pixels> {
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
            } => Bounds {
                origin: point(px(x), px(y)),
                size: size(px(width), px(height)),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloatingPanelState {
    pub panel_name: String,
    pub last_placement: DockPlacement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<SavedWindowBounds>,
    #[serde(default = "default_true")]
    pub open: bool,
    #[serde(default)]
    pub data: serde_json::Value,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceEnvelope {
    pub version: usize,
    pub preset: String,
    pub dock: DockAreaState,
    #[serde(default)]
    pub floating: Vec<FloatingPanelState>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RestoreOutcome {
    Restored(WorkspaceEnvelope),
    FellBackToDefault {
        rejected_text: String,
        reason: String,
    },
}

impl WorkspaceEnvelope {
    pub fn to_json(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn parse_or_reject(raw: &str) -> RestoreOutcome {
        let parsed: WorkspaceEnvelope = match serde_json::from_str(raw) {
            Ok(env) => env,
            Err(err) => {
                return RestoreOutcome::FellBackToDefault {
                    rejected_text: raw.to_string(),
                    reason: format!("malformed layout JSON: {err}"),
                };
            }
        };
        if let Err(reason) = parsed.validate() {
            return RestoreOutcome::FellBackToDefault {
                rejected_text: raw.to_string(),
                reason,
            };
        }
        RestoreOutcome::Restored(parsed)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != ENVELOPE_VERSION {
            return Err(format!(
                "unsupported envelope version {} (expected {})",
                self.version, ENVELOPE_VERSION
            ));
        }
        if count_leaf_panels(&self.dock.center) == 0 {
            return Err("center dock region contains no panels".to_string());
        }
        for fp in &self.floating {
            if fp.panel_name.is_empty() {
                return Err("floating panel entry has empty panel_name".to_string());
            }
        }
        Ok(())
    }
}

pub fn count_leaf_panels(state: &PanelState) -> usize {
    match state.info {
        PanelInfo::Panel(_) => usize::from(!state.panel_name.is_empty()),
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => {
            state.children.iter().map(count_leaf_panels).sum()
        }
    }
}
