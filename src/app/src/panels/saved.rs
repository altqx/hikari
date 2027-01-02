use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Bounds, Pixels, WindowBounds, point, px, size};
use hikari_dock::{
    BasePanelView, DEFAULT_MAX_PANELS, DockLayout, RestoreOutcome, WorkspaceEnvelope,
};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_plugin_runtime::program_downloads::verify_regular_file_no_symlinks;
use hikari_settings::owned_file::with_suffix;
use hikari_settings::{
    ClashAction, ClashChoice, Tier, landing_name_by, numbered_name, other_tier, project_path_of,
    write_file_atomically,
};
use hikari_shell::PluginLayoutFile;
use serde_json::{Map, Value, json};

use super::ids;
use super::layout::{PRESET_EDITING, PRESETS};

pub(crate) const SAVED_LAYOUTS_FILE: &str = "layouts.json";
const SAVED_LAYOUTS_STORE: &str = "layouts";
const UNREADABLE_SUFFIX: &str = ".unrestored";
const SAVED_LAYOUTS_SCHEMA: i64 = 1;
const MAX_NAME_LENGTH: usize = 64;
pub(crate) const MAX_LAYOUT_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const QT_LAYOUT_SCHEMA: i64 = 1;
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

#[derive(Clone, Debug)]
pub(crate) enum Arrangement {
    Envelope(String),
    Qt {
        preset: String,
        locked: bool,
        tree: QtNode,
        floats: Vec<QtFloat>,
    },
    Preset {
        preset: String,
        locked: bool,
    },
}

impl Arrangement {
    pub(crate) fn preset(&self) -> Option<String> {
        let preset = match self {
            Self::Envelope(raw) => serde_json::from_str::<WorkspaceEnvelope>(raw).ok()?.preset,
            Self::Qt { preset, .. } | Self::Preset { preset, .. } => preset.clone(),
        };
        PRESETS.contains(&preset.as_str()).then_some(preset)
    }
}

pub(crate) fn usable(value: &Value) -> Result<Arrangement, &'static str> {
    if !value.is_object() {
        return Err("workspace-it-is-not-a-layout");
    }
    let version = value.get("schema").or_else(|| value.get("version"));
    if version.and_then(Value::as_i64) > Some(QT_LAYOUT_SCHEMA) {
        return Err("workspace-it-was-written-by-a");
    }
    let arrangement = parse_arrangement(value).ok_or(if value.get("payload").is_some() {
        "workspace-it-holds-no-layout"
    } else {
        "workspace-its-format-is-not-known"
    })?;
    if let Arrangement::Envelope(raw) = &arrangement
        && let RestoreOutcome::Rejected { .. } =
            WorkspaceEnvelope::parse_and_validate(raw, DEFAULT_MAX_PANELS)
    {
        return Err("workspace-the-docking-engine-could-not");
    }
    Ok(arrangement)
}

pub(crate) fn parse_arrangement(value: &Value) -> Option<Arrangement> {
    if value.get("dock").is_some() {
        let envelope: WorkspaceEnvelope = serde_json::from_value(value.clone()).ok()?;
        return envelope.to_json().ok().map(Arrangement::Envelope);
    }
    let locked = value.get("locked").and_then(Value::as_bool) == Some(true);
    let Some(payload) = value.get("payload") else {
        let preset = value.get("preset").and_then(Value::as_str)?;
        let readable = value.get("schema").and_then(Value::as_i64) == Some(QT_LAYOUT_SCHEMA)
            && PRESETS.contains(&preset);
        return readable.then(|| Arrangement::Preset {
            preset: preset.to_owned(),
            locked,
        });
    };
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
        locked,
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
    ("NodeGraph", ids::NODE_GRAPH),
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
    TabNotRestored {
        title: Option<String>,
        problem: &'static str,
        kept: Option<PathBuf>,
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
    SavedNotWritten {
        path: PathBuf,
    },
    SavedTooLarge,
}

impl LayoutNotice {
    pub(crate) fn text(&self, i18n: &I18n) -> String {
        let shown = |path: &Path| path.display().to_string();
        let about = |id, path: &Path| with_arg(i18n, id, shown(path));
        match self {
            Self::PanelLayoutKept { problem, kept } => with_args(
                i18n,
                "workspace-the-saved-panel-layout-was",
                &[i18n.get(problem).into_owned(), shown(kept)],
            ),
            Self::PanelLayoutLocked { path } => about("workspace-the-saved-panel-layout-at", path),
            Self::PanelLayoutNotWritten { path } => {
                about("workspace-the-panel-layout-could-not", path)
            }
            Self::TabNotRestored {
                title,
                problem,
                kept,
            } => {
                let problem = i18n.get(problem).into_owned();
                let mut text = match title {
                    Some(title) => with_args(
                        i18n,
                        "workspace-the-panel-layout-of-was",
                        &[title.clone(), problem],
                    ),
                    None => with_arg(i18n, "workspace-the-panel-layout-of-this", problem),
                };
                if let Some(kept) = kept {
                    text.push(' ');
                    text.push_str(&about("workspace-the-layout-is-kept-at", kept));
                }
                text
            }
            Self::SavedKept { problem, kept } => with_args(
                i18n,
                "workspace-the-saved-layouts-were-not-2d9ef722",
                &[problem.clone(), shown(kept)],
            ),
            Self::SavedSkipped { kept } => about("workspace-some-saved-layouts-were-not", kept),
            Self::SavedLocked { path } => about("workspace-the-saved-layouts-at-could", path),
            Self::SavedNotWritten { path } => about("workspace-the-saved-layouts-could-not", path),
            Self::SavedTooLarge => with_arg(
                i18n,
                "workspace-the-saved-layouts-were-not-7b0a3cf2",
                MAX_LAYOUT_BYTES.to_string(),
            ),
        }
    }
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
    locked: bool,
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
            locked: true,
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

    fn to_json(&self) -> String {
        serde_json::to_string_pretty(&json!({
            "schema": SAVED_LAYOUTS_SCHEMA,
            "layouts": self.records,
        }))
        .unwrap_or_default()
    }

    fn write(&mut self, path: &Path) -> Result<(), LayoutNotice> {
        let text = self.to_json();
        if text.len() > MAX_LAYOUT_BYTES {
            return Err(LayoutNotice::SavedTooLarge);
        }
        let not_written = || LayoutNotice::SavedNotWritten {
            path: path.to_path_buf(),
        };
        write_file_atomically(path, text.as_bytes(), None).map_err(|_| not_written())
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
        usable(self.records[self.index(name)?].get("arrangement")?).ok()
    }

    fn rows(&self, tier: Tier) -> impl Iterator<Item = SavedLayoutRow> {
        self.records.iter().filter_map(move |record| {
            let arrangement = record.get("arrangement").unwrap_or(&Value::Null);
            Some(SavedLayoutRow {
                name: record_name(record)?.to_owned(),
                source: LayoutSource::Tier(tier),
                hidden: false,
                problem: usable(arrangement).err(),
            })
        })
    }

    fn put(&mut self, name: &str, envelope: &WorkspaceEnvelope) {
        let name = name.trim();
        let Ok(arrangement) = serde_json::to_value(envelope) else {
            return;
        };
        let mut record = Map::new();
        record.insert("name".into(), Value::String(name.to_owned()));
        record.insert("arrangement".into(), arrangement);
        match self.index(name) {
            Some(ix) => self.records[ix] = record,
            None => self.records.push(record),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> bool {
        let Some(ix) = self.index(from) else {
            return false;
        };
        self.records[ix] = renamed(std::mem::take(&mut self.records[ix]), to.trim());
        true
    }

    fn remove(&mut self, name: &str) -> Option<(usize, Map<String, Value>)> {
        self.index(name).map(|ix| (ix, self.records.remove(ix)))
    }

    fn free_name(&self, base: &str) -> String {
        (2..)
            .map(|n| numbered_name(base, n))
            .find(|name| self.index(name).is_none())
            .unwrap_or_default()
    }
}

fn renamed(mut record: Map<String, Value>, to: &str) -> Map<String, Value> {
    if let Some(Value::Object(arrangement)) = record.get_mut("arrangement") {
        for key in ["layout", "saved_layout"] {
            if arrangement.contains_key(key) {
                arrangement.insert(key.into(), Value::String(to.to_owned()));
            }
        }
    }
    record.insert("name".into(), Value::String(to.to_owned()));
    record
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LayoutSource {
    Tier(Tier),
    Plugin(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SavedLayoutRow {
    pub(crate) name: String,
    pub(crate) source: LayoutSource,
    pub(crate) hidden: bool,
    pub(crate) problem: Option<&'static str>,
}

impl SavedLayoutRow {
    pub(crate) fn tier(&self) -> Option<Tier> {
        match self.source {
            LayoutSource::Tier(tier) => Some(tier),
            LayoutSource::Plugin(_) => None,
        }
    }

    pub(crate) fn can_change(&self) -> bool {
        !self.hidden && self.tier().is_some()
    }

    pub(crate) fn can_apply(&self) -> bool {
        !self.hidden && self.problem.is_none()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DeletedLayout {
    tier: Tier,
    path: Option<PathBuf>,
    index: usize,
    record: Map<String, Value>,
}

impl DeletedLayout {
    pub(crate) fn name(&self) -> &str {
        record_name(&self.record).unwrap_or_default()
    }
}

#[derive(Debug)]
struct PluginLayout {
    name: String,
    plugin_name: String,
    arrangement: Result<Arrangement, &'static str>,
}

impl PluginLayout {
    fn read(layout: &PluginLayoutFile, i18n: &I18n) -> Self {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(layout.title.as_str()));
        args.set("arg2", FluentValue::from(layout.plugin_name.as_str()));
        let arrangement = match read_plugin_file(layout) {
            Some(raw) => usable(&serde_json::from_slice(&raw).unwrap_or_default()),
            None => Err("workspace-the-file-can-t-be"),
        };
        Self {
            name: i18n.format("workspace-text", &args),
            plugin_name: layout.plugin_name.clone(),
            arrangement,
        }
    }
}

fn read_plugin_file(layout: &PluginLayoutFile) -> Option<Vec<u8>> {
    let path = verify_regular_file_no_symlinks(&layout.folder, &layout.file)?;
    let file = File::open(path).ok()?;
    let mut raw = Vec::new();
    file.take(MAX_LAYOUT_BYTES as u64 + 1)
        .read_to_end(&mut raw)
        .ok()?;
    (raw.len() <= MAX_LAYOUT_BYTES).then_some(raw)
}

#[derive(Debug, Default)]
pub(crate) struct SavedLayouts {
    mine_path: Option<PathBuf>,
    mine: TierFile,
    project: Option<(PathBuf, TierFile)>,
    plugins: Vec<PluginLayout>,
    notices: Vec<LayoutNotice>,
}

impl SavedLayouts {
    pub(crate) fn read(
        user_folder: Option<&Path>,
        project_root: Option<&Path>,
        i18n: &I18n,
    ) -> Self {
        let mut notices = Vec::new();
        let mine_path = user_folder.map(|folder| folder.join(SAVED_LAYOUTS_FILE));
        let mine = mine_path
            .as_deref()
            .map(|path| TierFile::read(path, i18n, &mut notices))
            .unwrap_or_default();
        let mut layouts = Self {
            mine_path,
            mine,
            project: None,
            plugins: Vec::new(),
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

    pub(crate) fn set_plugin_layouts(&mut self, files: &[PluginLayoutFile], i18n: &I18n) {
        self.plugins.clear();
        for file in files {
            let layout = PluginLayout::read(file, i18n);
            if !self
                .plugins
                .iter()
                .any(|l| same_name(&l.name, &layout.name))
            {
                self.plugins.push(layout);
            }
        }
    }

    pub(crate) fn read_again(&mut self, i18n: &I18n) {
        let mut notices = Vec::new();
        if let Some(path) = &self.mine_path {
            self.mine = TierFile::read(path, i18n, &mut notices);
        }
        if let Some((path, file)) = &mut self.project {
            *file = TierFile::read(path, i18n, &mut notices);
        }
        for notice in notices {
            self.notice(notice);
        }
    }

    fn notice(&mut self, notice: LayoutNotice) {
        if !self.notices.contains(&notice) {
            self.notices.push(notice);
        }
    }

    pub(crate) fn notices(&self) -> &[LayoutNotice] {
        &self.notices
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

    fn tier_mut(&mut self, tier: Tier) -> Option<(Option<&Path>, &mut TierFile)> {
        match tier {
            Tier::Project => self
                .project
                .as_mut()
                .map(|(path, file)| (Some(path.as_path()), file)),
            Tier::Mine => Some((self.mine_path.as_deref(), &mut self.mine)),
        }
    }

    pub(crate) fn rows(&self) -> Vec<SavedLayoutRow> {
        let project = self.tier(Tier::Project);
        let taken = |name: &str| project.is_some_and(|file| file.index(name).is_some());
        let mine = self.mine.rows(Tier::Mine).map(|row| SavedLayoutRow {
            hidden: taken(&row.name),
            ..row
        });
        let plugins = self
            .plugins
            .iter()
            .filter(|layout| self.resolve(&layout.name).is_none())
            .map(|layout| SavedLayoutRow {
                name: layout.name.clone(),
                source: LayoutSource::Plugin(layout.plugin_name.clone()),
                hidden: false,
                problem: layout.arrangement.as_ref().err().copied(),
            });
        let project_rows = project
            .into_iter()
            .flat_map(|file| file.rows(Tier::Project));
        project_rows.chain(mine).chain(plugins).collect()
    }

    fn resolve(&self, name: &str) -> Option<&TierFile> {
        [Tier::Project, Tier::Mine]
            .into_iter()
            .filter_map(|tier| self.tier(tier))
            .find(|file| file.index(name).is_some())
    }

    fn plugin_layout(&self, name: &str) -> Option<&PluginLayout> {
        self.plugins
            .iter()
            .find(|layout| same_name(&layout.name, name))
    }

    pub(crate) fn named(&self, name: &str) -> Option<&str> {
        match self.resolve(name) {
            Some(file) => file.named(name),
            None => self.plugin_layout(name).map(|layout| layout.name.as_str()),
        }
    }

    pub(crate) fn named_in(&self, tier: Tier, name: &str) -> Option<&str> {
        self.tier(tier)?.named(name)
    }

    pub(crate) fn arrangement(&self, name: &str) -> Option<Arrangement> {
        match self.resolve(name) {
            Some(file) => file.arrangement(name),
            None => self.plugin_layout(name)?.arrangement.clone().ok(),
        }
    }

    pub(crate) fn save_tier(&self, wanted: Tier) -> Tier {
        if self.has_project() {
            wanted
        } else {
            Tier::Mine
        }
    }

    pub(crate) fn put(&mut self, tier: Tier, name: &str, envelope: &WorkspaceEnvelope) -> bool {
        let tier = self.save_tier(tier);
        self.edit(tier, |file| {
            file.put(name, envelope);
            true
        })
    }

    pub(crate) fn rename(&mut self, tier: Tier, from: &str, to: &str) -> bool {
        self.edit(tier, |file| file.rename(from, to))
    }

    pub(crate) fn remove(&mut self, tier: Tier, name: &str) -> Option<DeletedLayout> {
        let path = self.tier_path(tier).map(Path::to_path_buf);
        let mut removed = None;
        let is_removed = self.edit(tier, |file| {
            removed = file.remove(name);
            removed.is_some()
        });
        let (index, record) = removed.filter(|_| is_removed)?;
        Some(DeletedLayout {
            tier,
            path,
            index,
            record,
        })
    }

    fn tier_path(&self, tier: Tier) -> Option<&Path> {
        match tier {
            Tier::Project => self.project.as_ref().map(|(path, _)| path.as_path()),
            Tier::Mine => self.mine_path.as_deref(),
        }
    }

    pub(crate) fn holds_file_of(&self, deleted: &DeletedLayout) -> bool {
        self.tier(deleted.tier).is_some() && self.tier_path(deleted.tier) == deleted.path.as_deref()
    }

    pub(crate) fn put_back(&mut self, deleted: &DeletedLayout) -> bool {
        self.holds_file_of(deleted)
            && self.edit(deleted.tier, |file| {
                let is_free = file.index(deleted.name()).is_none();
                if is_free {
                    let at = deleted.index.min(file.records.len());
                    file.records.insert(at, deleted.record.clone());
                }
                is_free
            })
    }

    pub(crate) fn clash(&self, name: &str, from: Tier) -> Option<String> {
        self.tier(from)?.index(name)?;
        let target = self.tier(other_tier(from))?;
        target.named(name).map(|taken| target.free_name(taken))
    }

    pub(crate) fn transfer(
        &mut self,
        name: &str,
        from: Tier,
        moves: bool,
        choice: &ClashChoice,
        i18n: &I18n,
    ) -> Option<String> {
        let to = other_tier(from);
        let source = self.tier(from)?;
        if moves && source.locked {
            return None;
        }
        let record = source.records[source.index(name)?].clone();
        let taken: Vec<&str> = self.tier(to)?.names().collect();
        let landing = landing_name_by(&taken, record_name(&record)?, choice, same_name)?;
        if choice.action == ClashAction::Rename && self.name_problem(&landing, "", i18n).is_some() {
            return None;
        }
        let record = renamed(record, &landing);
        let before = self.tier(to)?.records.clone();
        let sent = self.edit(to, |file| {
            match file.index(&landing) {
                Some(ix) => file.records[ix] = record,
                None => file.records.push(record),
            }
            true
        });
        if !sent {
            return None;
        }
        if moves && self.remove(from, name).is_none() {
            self.edit(to, |file| {
                file.records = before;
                true
            });
            return None;
        }
        Some(landing)
    }

    fn edit(&mut self, tier: Tier, change: impl FnOnce(&mut TierFile) -> bool) -> bool {
        let Some((path, file)) = self.tier_mut(tier) else {
            return false;
        };
        if file.locked {
            return false;
        }
        let before = file.records.clone();
        if !change(file) {
            return false;
        }
        let Some(path) = path.map(Path::to_path_buf) else {
            return true;
        };
        let written = file.write(&path);
        if written.is_err() {
            file.records = before;
        }
        self.notices.retain(|n| {
            !matches!(
                n,
                LayoutNotice::SavedNotWritten { .. } | LayoutNotice::SavedTooLarge
            )
        });
        match written {
            Ok(()) => true,
            Err(notice) => {
                self.notice(notice);
                false
            }
        }
    }

    pub(crate) fn name_problem(&self, name: &str, renaming: &str, i18n: &I18n) -> Option<String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Some(i18n.get("workspace-enter-a-name-for-the").into_owned());
        }
        if trimmed.chars().count() > MAX_NAME_LENGTH {
            return Some(with_arg(
                i18n,
                "workspace-the-name-is-longer-than",
                MAX_NAME_LENGTH.to_string(),
            ));
        }
        if trimmed.contains(['\n', '\r', '\t']) {
            return Some(i18n.get("workspace-the-name-cannot-hold-line").into_owned());
        }
        for preset in PRESETS {
            let label = i18n.get(preset_label_key(preset)).into_owned();
            for built_in in [preset.to_owned(), label] {
                if same_name(trimmed, &built_in) {
                    return Some(with_arg(i18n, "workspace-is-a-built-in-layout", built_in));
                }
            }
        }
        if !renaming.is_empty()
            && !same_name(trimmed, renaming)
            && let Some(existing) = self.resolve(trimmed).and_then(|file| file.named(trimmed))
        {
            return Some(with_arg(
                i18n,
                "workspace-a-layout-named-already-exists",
                existing.to_owned(),
            ));
        }
        None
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

pub(crate) fn preset_label_key(preset: &str) -> &'static str {
    match preset {
        "Timing" => "workspace-timing",
        "Translation" => "workspace-translation",
        "Typesetting" => "workspace-typesetting",
        "Karaoke" => "workspace-karaoke",
        _ => "workspace-editing",
    }
}

pub(super) fn with_arg(i18n: &I18n, id: &str, arg1: String) -> String {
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
pub(super) mod tests {
    use gpui_component::dock::{DockAreaState, PanelInfo, PanelState};

    use super::*;

    pub(in crate::panels) const QT_LAYOUTS: &str = r#"{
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

    fn envelope() -> WorkspaceEnvelope {
        let grid = PanelState {
            panel_name: ids::GRID.to_owned(),
            info: PanelInfo::panel(Value::Null),
            ..Default::default()
        };
        let dock = DockAreaState {
            center: grid,
            ..Default::default()
        };
        WorkspaceEnvelope::new("Editing", dock)
    }

    fn tabs(panels: &[&str], active: usize) -> QtNode {
        QtNode::Tabs {
            panels: panels.iter().map(|p| (*p).to_owned()).collect(),
            active,
        }
    }

    #[test]
    fn qt_saved_layouts_convert_and_survive_rewrites() {
        let (mut saved, skipped) = TierFile::parse(QT_LAYOUTS)
            .ok()
            .expect("qt-final layouts.json parses");
        assert!(!skipped);
        let Some(Arrangement::Qt {
            preset,
            tree,
            floats,
            ..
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

        let qt_record = saved.records[0].clone();
        saved.put("Mine", &envelope());
        let (reread, _) = TierFile::parse(&saved.to_json())
            .ok()
            .expect("rewritten file parses");
        assert_eq!(reread.records[0], qt_record);
        assert!(matches!(
            reread.arrangement("mine"),
            Some(Arrangement::Envelope(_))
        ));

        let mut renamed = reread;
        assert!(renamed.rename("Wide grid", "Tall grid"));
        assert!(renamed.remove("mine").is_some());
        assert_eq!(renamed.names().collect::<Vec<_>>(), ["Tall grid"]);
        assert!(matches!(
            renamed.arrangement("Tall grid"),
            Some(Arrangement::Qt { .. })
        ));
    }

    #[test]
    fn plugin_layouts_are_listed_last_and_unusable_ones_say_why() {
        let i18n = I18n::bundled();
        let dir =
            std::env::temp_dir().join(format!("hikari-plugin-layouts-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a folder");
        let write = |name: &str, text: &str| {
            fs::write(dir.join(name), text).expect("written");
        };
        write(
            SAVED_LAYOUTS_FILE,
            r#"{"schema": 1, "layouts": [
                {"name": "Newer", "arrangement": {"schema": 2, "preset": "Timing"}},
                {"name": "Taken (Kit)", "arrangement": {"schema": 1, "preset": "Timing"}}
            ]}"#,
        );
        write("usable.json", r#"{"schema": 1, "preset": "Karaoke"}"#);
        write("broken.json", "[]");
        let plugin_layout = |title: &str, file: &str| PluginLayoutFile {
            plugin_name: "Kit".into(),
            title: title.into(),
            folder: dir.clone(),
            file: file.into(),
            changed: None,
        };
        let mut layouts = SavedLayouts::read(Some(&dir), None, &i18n);
        layouts.set_plugin_layouts(
            &[
                plugin_layout("Karaoke desk", "usable.json"),
                plugin_layout("Karaoke desk", "usable.json"),
                plugin_layout("Broken", "broken.json"),
                plugin_layout("Gone", "gone.json"),
                plugin_layout("Taken", "usable.json"),
            ],
            &i18n,
        );

        let rows = layouts.rows();
        let listed: Vec<_> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.tier(), row.problem))
            .collect();
        assert_eq!(
            listed,
            [
                (
                    "Newer",
                    Some(Tier::Mine),
                    Some("workspace-it-was-written-by-a")
                ),
                ("Taken (Kit)", Some(Tier::Mine), None),
                ("Karaoke desk (Kit)", None, None),
                ("Broken (Kit)", None, Some("workspace-it-is-not-a-layout")),
                ("Gone (Kit)", None, Some("workspace-the-file-can-t-be")),
            ]
        );
        let preset = |name: &str| match layouts.arrangement(name) {
            Some(Arrangement::Preset { preset, .. }) => Some(preset),
            _ => None,
        };
        assert_eq!(preset("karaoke desk (kit)").as_deref(), Some("Karaoke"));
        assert_eq!(preset("Taken (Kit)").as_deref(), Some("Timing"));
        assert_eq!(preset("Newer"), None);

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(dir.join("usable.json"), dir.join("link.json")).expect("a link");
            symlink(&dir, dir.join("linked")).expect("a link");
            layouts.set_plugin_layouts(
                &[
                    plugin_layout("Linked file", "link.json"),
                    plugin_layout("Linked folder", "linked/usable.json"),
                ],
                &i18n,
            );
            let problems: Vec<_> = layouts
                .rows()
                .iter()
                .filter(|row| row.tier().is_none())
                .map(|row| row.problem)
                .collect();
            assert_eq!(problems, [Some("workspace-the-file-can-t-be"); 2]);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_layout_name_rules_and_tier_edits() {
        let i18n = I18n::bundled();
        let dir =
            std::env::temp_dir().join(format!("hikari-saved-layouts-test-{}", std::process::id()));
        let user_dir = dir.join("user");
        let project_dir = dir.join("project");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&user_dir).expect("user dir");
        fs::create_dir_all(&project_dir).expect("project dir");

        let mut layouts = SavedLayouts::read(Some(&user_dir), Some(&project_dir), &i18n);
        assert!(layouts.has_project());
        assert!(layouts.name_problem("   ", "", &i18n).is_some());
        assert!(
            layouts
                .name_problem(&"a".repeat(MAX_NAME_LENGTH + 1), "", &i18n)
                .is_some()
        );
        assert!(layouts.name_problem("a\nb", "", &i18n).is_some());
        assert!(layouts.name_problem("a\tb", "", &i18n).is_some());
        assert!(layouts.name_problem("editing", "", &i18n).is_some());
        assert!(layouts.name_problem("Timing", "", &i18n).is_some());
        assert!(layouts.name_problem("Custom", "", &i18n).is_none());

        let env = envelope();
        assert!(layouts.put(Tier::Mine, "Wide", &env));
        assert!(layouts.put(Tier::Mine, "wide", &env));
        assert_eq!(layouts.rows().len(), 1);
        assert_eq!(layouts.named_in(Tier::Mine, "WIDE"), Some("wide"));

        assert!(layouts.put(Tier::Project, "WIDE", &env));
        let rows = layouts.rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            SavedLayoutRow {
                name: "WIDE".into(),
                source: LayoutSource::Tier(Tier::Project),
                hidden: false,
                problem: None,
            }
        );
        assert_eq!(
            rows[1],
            SavedLayoutRow {
                name: "wide".into(),
                source: LayoutSource::Tier(Tier::Mine),
                hidden: true,
                problem: None,
            }
        );

        assert!(layouts.name_problem("wide", "", &i18n).is_none());
        assert!(layouts.name_problem("Wide", "WIDE", &i18n).is_none());
        assert!(layouts.put(Tier::Mine, "Compact", &env));
        assert!(layouts.name_problem("wide", "Compact", &i18n).is_some());

        assert!(layouts.rename(Tier::Project, "WIDE", "Theater"));
        assert_eq!(layouts.named_in(Tier::Project, "theater"), Some("Theater"));
        assert!(
            layouts
                .rows()
                .iter()
                .any(|row| row.tier() == Some(Tier::Mine) && row.name == "wide" && !row.hidden)
        );
        let before = fs::read_to_string(user_dir.join(SAVED_LAYOUTS_FILE)).expect("written");
        let deleted = layouts.remove(Tier::Mine, "WIDE").expect("deleted");
        assert_eq!(layouts.named_in(Tier::Mine, "wide"), None);
        assert!(layouts.put_back(&deleted));
        let after = fs::read_to_string(user_dir.join(SAVED_LAYOUTS_FILE)).expect("written");
        assert_eq!(after, before);
        assert!(!layouts.put_back(&deleted), "its name is taken");
        let deleted = layouts.remove(Tier::Project, "Theater").expect("deleted");
        layouts.set_project_root(Some(&user_dir), &i18n);
        assert!(!layouts.put_back(&deleted), "another Project is open");
        layouts.set_project_root(Some(&project_dir), &i18n);
        assert!(layouts.put_back(&deleted));
        assert!(layouts.remove(Tier::Mine, "wide").is_some());

        let rename = |new_name: &str| ClashChoice {
            action: ClashAction::Rename,
            new_name: new_name.into(),
        };
        let replace = ClashChoice {
            action: ClashAction::Replace,
            ..Default::default()
        };
        assert_eq!(layouts.clash("Theater", Tier::Project), None);
        let copied = layouts.transfer("Theater", Tier::Project, false, &replace, &i18n);
        assert_eq!(copied.as_deref(), Some("Theater"));
        assert_eq!(
            layouts.clash("theater", Tier::Mine).as_deref(),
            Some("Theater (2)")
        );
        let skipped = layouts.transfer("Theater", Tier::Mine, true, &ClashChoice::default(), &i18n);
        assert_eq!(skipped, None);
        let moved = layouts.transfer("Theater", Tier::Mine, true, &rename("Theater"), &i18n);
        assert_eq!(moved.as_deref(), Some("Theater (2)"));
        let moved = layouts.transfer("Compact", Tier::Mine, true, &replace, &i18n);
        assert_eq!(moved.as_deref(), Some("Compact"));
        let stored = SavedLayouts::read(Some(&user_dir), Some(&project_dir), &i18n);
        let names = |tier| -> Vec<String> {
            let rows = stored.rows();
            rows.into_iter()
                .filter(|row| row.tier() == Some(tier))
                .map(|row| row.name)
                .collect()
        };
        assert!(names(Tier::Mine).is_empty());
        assert_eq!(names(Tier::Project), ["Theater", "Theater (2)", "Compact"]);

        let _ = fs::remove_dir_all(&dir);
    }
}
