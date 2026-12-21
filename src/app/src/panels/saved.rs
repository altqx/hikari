use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Bounds, Pixels, WindowBounds, point, px, size};
use hikari_dock::{BasePanelView, DockLayout, WorkspaceEnvelope};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{Tier, project_path_of};
use serde_json::{Map, Value};

use super::ids;
use super::layout::{PRESET_EDITING, PRESETS};

pub(crate) const SAVED_LAYOUTS_FILE: &str = "layouts.json";
const SAVED_LAYOUTS_STORE: &str = "layouts";
const UNREADABLE_SUFFIX: &str = ".unrestored";
const SAVED_LAYOUTS_SCHEMA: i64 = 1;
const MAX_NAME_LENGTH: usize = 64;
pub(crate) const MAX_LAYOUT_BYTES: usize = 4 * 1024 * 1024;
const QT_HORIZONTAL: i64 = 1;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum QtNode {
    Tabs {
        panels: Vec<String>,
        active: usize,
    },
    Split {
        vertical: bool,
        children: Vec<(QtNode, f32)>,
    },
}

impl QtNode {
    pub(crate) fn panels(&self) -> Vec<&str> {
        match self {
            Self::Tabs { panels, .. } => panels.iter().map(String::as_str).collect(),
            Self::Split { children, .. } => children
                .iter()
                .flat_map(|(child, _)| child.panels())
                .collect(),
        }
    }

    pub(crate) fn to_layout(
        &self,
        panel: &dyn Fn(&str) -> Option<Arc<dyn BasePanelView>>,
        cx: &App,
    ) -> Option<DockLayout> {
        match self {
            Self::Tabs { panels, active } => {
                let views: Vec<_> = panels.iter().filter_map(|name| panel(name)).collect();
                let active = (*active).min(views.len().checked_sub(1)?);
                Some(
                    views
                        .into_iter()
                        .fold(DockLayout::tabs(), |tabs, view| tabs.panel_view(view, cx))
                        .active_index(active),
                )
            }
            Self::Split { vertical, children } => {
                let mut present: Vec<_> = children
                    .iter()
                    .filter_map(|(child, size)| child.to_layout(panel, cx).map(|c| (c, *size)))
                    .collect();
                if present.len() < 2 {
                    return present.pop().map(|(child, _)| child);
                }
                let split = if *vertical {
                    DockLayout::v_split()
                } else {
                    DockLayout::h_split()
                };
                Some(present.into_iter().fold(split, |split, (child, size)| {
                    split.child(child, Some(px(size)))
                }))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QtFloat {
    pub(crate) tree: QtNode,
    pub(crate) bounds: Option<WindowBounds>,
}

pub(crate) enum Arrangement {
    Envelope(String),
    Qt {
        preset: String,
        tree: QtNode,
        floats: Vec<QtFloat>,
    },
}

impl Arrangement {
    pub(crate) fn preset(&self) -> Option<String> {
        let preset = match self {
            Self::Envelope(raw) => serde_json::from_str::<WorkspaceEnvelope>(raw).ok()?.preset,
            Self::Qt { preset, .. } => preset.clone(),
        };
        PRESETS.contains(&preset.as_str()).then_some(preset)
    }
}

pub(crate) fn parse_arrangement(value: &Value) -> Option<Arrangement> {
    if value.get("dock").is_some() {
        let envelope: WorkspaceEnvelope = serde_json::from_value(value.clone()).ok()?;
        return envelope.to_json().ok().map(Arrangement::Envelope);
    }
    let payload = value.get("payload")?;
    let main = payload.get("mainWindows")?.as_array()?.first()?;
    let tree = qt_splitter(main)?;
    let floats = payload
        .get("floatingWindows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|window| window.get("isVisible").and_then(Value::as_bool) != Some(false))
        .filter_map(|window| {
            Some(QtFloat {
                tree: qt_splitter(window)?,
                bounds: qt_window_bounds(window),
            })
        })
        .collect();
    let preset = value
        .get("preset")
        .and_then(Value::as_str)
        .unwrap_or(PRESET_EDITING)
        .to_owned();
    Some(Arrangement::Qt {
        preset,
        tree,
        floats,
    })
}

fn qt_splitter(window: &Value) -> Option<QtNode> {
    let splitter = window.get("multiSplitterLayout")?;
    qt_item(
        splitter.get("layout")?,
        splitter.get("frames")?.as_object()?,
    )
}

const QT_WINDOW_MAXIMIZED: i64 = 0x2;

pub(crate) fn qt_main_window_bounds(value: &Value) -> Option<WindowBounds> {
    let main = value
        .get("payload")?
        .get("mainWindows")?
        .as_array()?
        .iter()
        .find(|w| w.get("uniqueName").and_then(Value::as_str) == Some("Classic"))?;
    qt_window_bounds(main)
}

fn qt_window_bounds(window: &Value) -> Option<WindowBounds> {
    let rect = |key: &str| -> Option<Bounds<Pixels>> {
        let r = window.get(key)?;
        let num = |k: &str| r.get(k).and_then(Value::as_f64).map(|v| px(v as f32));
        let origin = point(num("x")?, num("y")?);
        let (width, height) = (num("width")?, num("height")?);
        (width > px(0.0) && height > px(0.0)).then(|| Bounds::new(origin, size(width, height)))
    };
    let state = window
        .get("windowState")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if state & QT_WINDOW_MAXIMIZED != 0 {
        Some(WindowBounds::Maximized(
            rect("normalGeometry").or_else(|| rect("geometry"))?,
        ))
    } else {
        Some(WindowBounds::Windowed(rect("geometry")?))
    }
}

pub(crate) fn parse_arrangement_text(raw: &str) -> Option<Arrangement> {
    parse_arrangement(&serde_json::from_str(raw).ok()?)
}

fn qt_item(item: &Value, frames: &Map<String, Value>) -> Option<QtNode> {
    if item.get("isContainer").and_then(Value::as_bool) == Some(true) {
        let vertical = item.get("orientation").and_then(Value::as_i64) != Some(QT_HORIZONTAL);
        let mut children: Vec<(QtNode, f32)> = item
            .get("children")?
            .as_array()?
            .iter()
            .filter_map(|child| {
                let node = qt_item(child, frames)?;
                let geometry = child.get("sizingInfo")?.get("geometry")?;
                let extent = geometry
                    .get(if vertical { "height" } else { "width" })?
                    .as_f64()?;
                Some((node, extent as f32))
            })
            .collect();
        return match children.len() {
            0 => None,
            1 => children.pop().map(|(node, _)| node),
            _ => Some(QtNode::Split { vertical, children }),
        };
    }
    if item.get("isVisible").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let frame = frames.get(item.get("guestId")?.as_str()?)?;
    let panels: Vec<String> = frame
        .get("dockWidgets")?
        .as_array()?
        .iter()
        .filter_map(|dock| {
            dock.as_str()
                .or_else(|| dock.get("uniqueName").and_then(Value::as_str))
        })
        .map(|name| rust_panel_name(name).to_owned())
        .collect();
    if panels.is_empty() {
        return None;
    }
    let active = frame
        .get("currentTabIndex")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    Some(QtNode::Tabs { panels, active })
}

pub(crate) const QT_PANEL_NAMES: [(&str, &str); 14] = [
    ("Video", ids::VIDEO),
    ("Audio", ids::AUDIO),
    ("Editor", ids::EDITOR),
    ("Grid", ids::GRID),
    ("Timing", ids::TIMING),
    ("Search", ids::SEARCH),
    ("Automation", ids::AUTOMATION),
    ("Styles", ids::STYLES),
    ("Template", ids::TEMPLATE),
    ("Spellchecker", ids::SPELLCHECKER),
    ("QcNotes", ids::QC_NOTES),
    ("Agent", ids::AGENT),
    ("NodeGraph", ids::NODE_EFFECTS),
    ("Explorer", ids::EXPLORER),
];

pub(crate) fn rust_panel_name(qt: &str) -> &str {
    QT_PANEL_NAMES
        .iter()
        .find(|(name, _)| *name == qt)
        .map_or(qt, |(_, rust)| rust)
}

pub(crate) fn qt_panel_name(rust: &str) -> &str {
    QT_PANEL_NAMES
        .iter()
        .find(|(_, name)| *name == rust)
        .map_or(rust, |(qt, _)| qt)
}

pub(crate) fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LayoutNotice {
    PanelLayoutKept {
        problem: &'static str,
        kept: PathBuf,
    },
    PanelLayoutLocked {
        path: PathBuf,
    },
    PanelLayoutNotWritten {
        path: PathBuf,
    },
    SavedKept {
        problem: String,
        kept: PathBuf,
    },
    SavedSkipped {
        kept: PathBuf,
    },
    SavedLocked {
        path: PathBuf,
    },
}

pub(crate) fn keep_aside(path: &Path) -> Option<PathBuf> {
    let kept = with_suffix(path, UNREADABLE_SUFFIX);
    fs::copy(path, &kept).ok().map(|_| kept)
}

enum ParseProblem {
    Newer,
    Unknown,
    NotLayouts,
    TooLarge,
}

impl ParseProblem {
    fn text(&self, i18n: &I18n) -> String {
        match self {
            Self::Newer => i18n.get("workspace-it-was-written-by-a").into_owned(),
            Self::Unknown => i18n.get("workspace-its-format-is-not-known").into_owned(),
            Self::NotLayouts => i18n.get("workspace-it-is-not-a-layouts").into_owned(),
            Self::TooLarge => with_arg(
                i18n,
                "workspace-the-file-is-larger-than",
                MAX_LAYOUT_BYTES.to_string(),
            ),
        }
    }
}

#[derive(Debug, Default)]
struct TierFile {
    records: Vec<Map<String, Value>>,
}

impl TierFile {
    fn read(path: &Path, i18n: &I18n, notices: &mut Vec<LayoutNotice>) -> Self {
        let raw = match fs::read(path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(_) => return Self::locked(path, notices),
        };
        let parsed = if raw.len() > MAX_LAYOUT_BYTES {
            Err(ParseProblem::TooLarge)
        } else {
            std::str::from_utf8(&raw)
                .map_err(|_| ParseProblem::NotLayouts)
                .and_then(Self::parse)
        };
        match parsed {
            Ok((file, false)) => file,
            Ok((file, true)) => match keep_aside(path) {
                Some(kept) => {
                    notices.push(LayoutNotice::SavedSkipped { kept });
                    file
                }
                None => Self::locked(path, notices),
            },
            Err(problem) => match keep_aside(path) {
                Some(kept) => {
                    notices.push(LayoutNotice::SavedKept {
                        problem: problem.text(i18n),
                        kept,
                    });
                    Self::default()
                }
                None => Self::locked(path, notices),
            },
        }
    }

    fn locked(path: &Path, notices: &mut Vec<LayoutNotice>) -> Self {
        notices.push(LayoutNotice::SavedLocked {
            path: path.to_path_buf(),
        });
        Self {
            records: Vec::new(),
        }
    }

    fn parse(raw: &str) -> Result<(Self, bool), ParseProblem> {
        let root: Value = serde_json::from_str(raw).map_err(|_| ParseProblem::NotLayouts)?;
        let Some(root) = root.as_object() else {
            return Err(ParseProblem::NotLayouts);
        };
        match root.get("schema").and_then(Value::as_i64) {
            Some(SAVED_LAYOUTS_SCHEMA) => {}
            Some(schema) if schema > SAVED_LAYOUTS_SCHEMA => return Err(ParseProblem::Newer),
            _ => return Err(ParseProblem::Unknown),
        }
        let Some(list) = root.get("layouts").and_then(Value::as_array) else {
            return Err(ParseProblem::NotLayouts);
        };
        let mut file = Self::default();
        let mut skipped = false;
        for value in list {
            let record = value.as_object().filter(|record| {
                record_name(record)
                    .is_some_and(|name| !unusable_name(name) && file.index(name).is_none())
            });
            match record {
                Some(record) => file.records.push(record.clone()),
                None => skipped = true,
            }
        }
        Ok((file, skipped))
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.records.iter().filter_map(record_name)
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.records
            .iter()
            .position(|record| record_name(record).is_some_and(|n| same_name(n, name)))
    }

    fn named(&self, name: &str) -> Option<&str> {
        self.index(name)
            .and_then(|ix| record_name(&self.records[ix]))
    }

    fn arrangement(&self, name: &str) -> Option<Arrangement> {
        let record = &self.records[self.index(name)?];
        parse_arrangement(record.get("arrangement")?)
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SavedLayoutRow {
    pub(crate) name: String,
    pub(crate) tier: Tier,
    pub(crate) hidden: bool,
}

#[derive(Debug, Default)]
pub(crate) struct SavedLayouts {
    mine: TierFile,
    project: Option<(PathBuf, TierFile)>,
    notices: Vec<LayoutNotice>,
}

impl SavedLayouts {
    pub(crate) fn read(
        user_folder: Option<&Path>,
        project_root: Option<&Path>,
        i18n: &I18n,
    ) -> Self {
        let mut notices = Vec::new();
        let mine = user_folder
            .map(|folder| TierFile::read(&folder.join(SAVED_LAYOUTS_FILE), i18n, &mut notices))
            .unwrap_or_default();
        let mut layouts = Self {
            mine,
            project: None,
            notices,
        };
        layouts.set_project_root(project_root, i18n);
        layouts
    }

    pub(crate) fn set_project_root(&mut self, root: Option<&Path>, i18n: &I18n) {
        let mut notices = Vec::new();
        self.project = root
            .and_then(|root| project_path_of(SAVED_LAYOUTS_STORE, root))
            .map(|path| {
                let file = TierFile::read(&path, i18n, &mut notices);
                (path, file)
            });
        for notice in notices {
            self.notice(notice);
        }
    }

    fn notice(&mut self, notice: LayoutNotice) {
        if !self.notices.contains(&notice) {
            self.notices.push(notice);
        }
    }

    pub(crate) fn dismiss_notices(&mut self) {
        self.notices.clear();
    }

    pub(crate) fn has_project(&self) -> bool {
        self.project.is_some()
    }

    fn tier(&self, tier: Tier) -> Option<&TierFile> {
        match tier {
            Tier::Project => self.project.as_ref().map(|(_, file)| file),
            Tier::Mine => Some(&self.mine),
        }
    }

    pub(crate) fn rows(&self) -> Vec<SavedLayoutRow> {
        let project: Vec<&str> = self
            .tier(Tier::Project)
            .map(|file| file.names().collect())
            .unwrap_or_default();
        let project_rows = project.iter().map(|name| SavedLayoutRow {
            name: (*name).to_owned(),
            tier: Tier::Project,
            hidden: false,
        });
        let mine_rows = self.mine.names().map(|name| SavedLayoutRow {
            name: name.to_owned(),
            tier: Tier::Mine,
            hidden: project.iter().any(|p| same_name(p, name)),
        });
        project_rows.chain(mine_rows).collect()
    }

    fn resolve(&self, name: &str) -> Option<&TierFile> {
        [Tier::Project, Tier::Mine]
            .into_iter()
            .filter_map(|tier| self.tier(tier))
            .find(|file| file.index(name).is_some())
    }

    pub(crate) fn named(&self, name: &str) -> Option<&str> {
        self.resolve(name)?.named(name)
    }

    pub(crate) fn arrangement(&self, name: &str) -> Option<Arrangement> {
        self.resolve(name)?.arrangement(name)
    }
}

fn unusable_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed.chars().count() > MAX_NAME_LENGTH
        || trimmed.contains(['\n', '\r', '\t'])
        || PRESETS.iter().any(|preset| same_name(trimmed, preset))
}

fn record_name(record: &Map<String, Value>) -> Option<&str> {
    record.get("name").and_then(Value::as_str)
}

fn with_arg(i18n: &I18n, id: &str, arg1: String) -> String {
    with_args(i18n, id, &[arg1])
}

fn with_args(i18n: &I18n, id: &str, values: &[String]) -> String {
    let mut args = FluentArgs::new();
    for (ix, value) in values.iter().enumerate() {
        args.set(format!("arg{}", ix + 1), FluentValue::from(value.clone()));
    }
    i18n.format(id, &args)
}

#[cfg(test)]
mod tests {
    use super::*;

    const QT_LAYOUTS: &str = r#"{
      "schema": 1,
      "layouts": [
        {"name": "Wide grid", "arrangement": {
          "schema": 1, "engine": "KDDockWidgets 2.5.1", "preset": "Timing",
          "payload": {"mainWindows": [{"multiSplitterLayout": {
            "frames": {
              "110": {"currentTabIndex": 0, "dockWidgets": ["Grid"]},
              "154": {"currentTabIndex": 1, "dockWidgets": ["Video", "Styles"]},
              "213": {"currentTabIndex": 0, "dockWidgets": ["Editor"]},
              "294": {"currentTabIndex": 0, "dockWidgets": [{"uniqueName": "Audio"}]}
            },
            "layout": {"isContainer": true, "orientation": 2, "children": [
              {"isContainer": true, "orientation": 1, "sizingInfo": {"geometry": {"width": 960, "height": 439}}, "children": [
                {"isContainer": false, "isVisible": true, "guestId": "154", "sizingInfo": {"geometry": {"width": 421, "height": 439}}},
                {"isContainer": true, "orientation": 2, "sizingInfo": {"geometry": {"width": 538, "height": 439}}, "children": [
                  {"isContainer": false, "isVisible": true, "guestId": "294", "sizingInfo": {"geometry": {"width": 538, "height": 208}}},
                  {"isContainer": false, "isVisible": false, "sizingInfo": {"geometry": {"width": 717, "height": 140}}},
                  {"isContainer": false, "isVisible": true, "guestId": "213", "sizingInfo": {"geometry": {"width": 538, "height": 230}}}
                ]}
              ]},
              {"isContainer": true, "orientation": 1, "sizingInfo": {"geometry": {"width": 960, "height": 306}}, "children": [
                {"isContainer": false, "isVisible": false, "sizingInfo": {"geometry": {"width": 256, "height": 306}}},
                {"isContainer": false, "isVisible": true, "guestId": "110", "sizingInfo": {"geometry": {"width": 960, "height": 306}}}
              ]},
              {"isContainer": false, "isVisible": false, "sizingInfo": {"geometry": {"width": 1280, "height": 160}}}
            ]}
          }}],
          "floatingWindows": [
            {"isVisible": true, "windowState": 0, "geometry": {"x": 2, "y": 61, "width": 1280, "height": 376},
             "multiSplitterLayout": {
              "frames": {
                "7790": {"currentTabIndex": 1, "dockWidgets": ["Styles", "Template"]},
                "8084": {"currentTabIndex": 0, "dockWidgets": ["Search"]}
              },
              "layout": {"isContainer": true, "orientation": 1, "children": [
                {"isContainer": false, "isVisible": true, "guestId": "7790", "sizingInfo": {"geometry": {"width": 578, "height": 323}}},
                {"isContainer": false, "isVisible": true, "guestId": "8084", "sizingInfo": {"geometry": {"width": 683, "height": 323}}}
              ]}
            }}
          ]}
        }}
      ]
    }"#;

    fn tabs(panels: &[&str], active: usize) -> QtNode {
        QtNode::Tabs {
            panels: panels.iter().map(|p| (*p).to_owned()).collect(),
            active,
        }
    }

    #[test]
    fn qt_saved_layouts_convert() {
        let (saved, skipped) = TierFile::parse(QT_LAYOUTS)
            .ok()
            .expect("qt-final layouts.json parses");
        assert!(!skipped);
        let Some(Arrangement::Qt {
            preset,
            tree,
            floats,
        }) = saved.arrangement("wide GRID")
        else {
            panic!("the Qt record converts");
        };
        assert_eq!(preset, "Timing");
        assert_eq!(
            tree,
            QtNode::Split {
                vertical: true,
                children: vec![
                    (
                        QtNode::Split {
                            vertical: false,
                            children: vec![
                                (tabs(&[ids::VIDEO, ids::STYLES], 1), 421.0),
                                (
                                    QtNode::Split {
                                        vertical: true,
                                        children: vec![
                                            (tabs(&[ids::AUDIO], 0), 208.0),
                                            (tabs(&[ids::EDITOR], 0), 230.0),
                                        ],
                                    },
                                    538.0,
                                ),
                            ],
                        },
                        439.0,
                    ),
                    (tabs(&[ids::GRID], 0), 306.0),
                ],
            }
        );
        assert_eq!(
            floats,
            vec![QtFloat {
                tree: QtNode::Split {
                    vertical: false,
                    children: vec![
                        (tabs(&[ids::STYLES, ids::TEMPLATE], 1), 578.0),
                        (tabs(&[ids::SEARCH], 0), 683.0),
                    ],
                },
                bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(2.0), px(61.0)),
                    size(px(1280.0), px(376.0)),
                ))),
            }]
        );
    }
}
