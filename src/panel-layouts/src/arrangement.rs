use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, OnceLock};

use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_dock::geometry::ScreenRect;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use serde_json::{Map, Value, json};

use crate::presets::{
    PRESET_EDITING, PRESET_KARAOKE, PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING,
};

pub const LAYOUT_SCHEMA: i64 = 1;
pub const PANEL_REGISTRY: i64 = 19;
pub const SAVED_LAYOUTS_SCHEMA: i64 = 1;
pub const MAX_LAYOUT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_NAME_LENGTH: usize = 64;
pub const MAX_PLUGIN_PANELS: usize = 64;
pub const ENGINE_VERSION: &str = "KDDockWidgets 2.4.1";
const MAX_QT_COORD: f64 = 16_777_215.0;

pub const BUILTIN_PRESETS: &[&str] = &[
    PRESET_EDITING,
    PRESET_TIMING,
    PRESET_TRANSLATION,
    PRESET_TYPESETTING,
    PRESET_KARAOKE,
];

pub const PANEL_IDS: &[&str] = &[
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
    "Styles",
    "Template",
    "Spellchecker",
    "Postprocessor",
    "QcNotes",
    "Review",
    "Agent",
    "NodeGraph",
    "NodeInspector",
    "NodeSources",
    "NodeOutput",
    "Explorer",
    "History",
];

const REMOVED_PANELS: &[&str] = &[
    "AudioKaraoke",
    "AudioSpectrum",
    "FixMinorErrors",
    "VideoTools",
];

/// Metadata kept in layout envelopes for a plugin-provided panel placeholder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginPanelInfo {
    pub title: String,
    pub plugin_name: String,
}

fn plugin_panel_store() -> &'static Mutex<BTreeMap<String, PluginPanelInfo>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, PluginPanelInfo>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Formats a plugin panel dock identifier (`plugin:<plugin>/<panel>`).
pub fn plugin_panel_id(plugin: &str, panel: &str) -> String {
    format!("plugin:{plugin}/{panel}")
}

/// Returns true when `name` is a syntactically valid plugin panel identifier.
pub fn is_plugin_panel(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("plugin:") else {
        return false;
    };
    let Some((plugin, panel)) = rest.split_once('/') else {
        return false;
    };
    !plugin.is_empty() && !panel.is_empty() && !panel.contains('/')
}

/// Remembers display metadata for a plugin panel so layout serialization preserves its placeholder.
pub fn remember_plugin_panel(dock: &str, title: &str, plugin_name: &str) {
    if !is_plugin_panel(dock) {
        return;
    }
    let mut store = plugin_panel_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    store.insert(
        dock.to_owned(),
        PluginPanelInfo {
            title: title.chars().take(100).collect(),
            plugin_name: plugin_name.chars().take(80).collect(),
        },
    );
}

/// Returns stored metadata for a plugin panel, if known.
pub fn plugin_panel_info(dock: &str) -> Option<PluginPanelInfo> {
    plugin_panel_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(dock)
        .cloned()
}

/// Clears remembered plugin panel metadata (primarily for test isolation).
pub fn clear_plugin_panel_info(dock: &str) {
    plugin_panel_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(dock);
}

/// Returns true when `name` is a built-in panel ID or a valid plugin panel ID.
pub fn is_known_panel(name: &str) -> bool {
    PANEL_IDS.contains(&name) || is_plugin_panel(name)
}

/// Returns true when `engine` is a restorable docking engine string.
pub fn restorable_engine(engine: &str) -> bool {
    matches!(engine, ENGINE_VERSION | "KDDockWidgets 2.4.0" | "GPUI 1")
}

/// Returns the localized label for a built-in preset name, or `name` verbatim if custom.
pub fn preset_label(name: &str, i18n: &I18n) -> String {
    match name {
        PRESET_EDITING => i18n.get("workspace-editing").into_owned(),
        PRESET_TIMING => i18n.get("workspace-timing").into_owned(),
        PRESET_TRANSLATION => i18n.get("workspace-translation").into_owned(),
        PRESET_TYPESETTING => i18n.get("workspace-typesetting").into_owned(),
        PRESET_KARAOKE => i18n.get("workspace-karaoke").into_owned(),
        _ => name.to_owned(),
    }
}

/// Returns the mode associated with a preset (`"Translation"` or `"Karaoke"`), if any.
pub fn preset_mode(preset: &str) -> Option<&'static str> {
    match preset {
        PRESET_TRANSLATION => Some(PRESET_TRANSLATION),
        PRESET_KARAOKE => Some(PRESET_KARAOKE),
        _ => None,
    }
}

/// Integer 2D point used for screen-relative layout offsets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LayoutPoint {
    pub x: i32,
    pub y: i32,
}

impl LayoutPoint {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Integer 2D rectangle used for window geometry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LayoutRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl LayoutRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn top_left(self) -> LayoutPoint {
        LayoutPoint::new(self.x, self.y)
    }

    pub const fn to_screen_rect(self) -> ScreenRect {
        ScreenRect::new(self.x, self.y, self.width, self.height)
    }
}

/// Per-shell-window name and affinity rewriter so every window stores layouts under window-0 names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShellWindowNames {
    pub window: usize,
}

impl ShellWindowNames {
    pub const fn new(window: usize) -> Self {
        Self { window }
    }

    pub fn affinity(self) -> String {
        format!("w{}", self.window)
    }

    pub fn engine_name(self, name: &str) -> String {
        if self.window == 0 {
            name.to_owned()
        } else {
            format!("{name}~{}", self.window)
        }
    }

    pub fn to_engine(self, payload: &[u8]) -> Vec<u8> {
        let affinity = self.affinity();
        rewrite_payload_names(payload, |name| self.engine_name(name), Some(&affinity))
    }

    pub fn to_stored(self, payload: &[u8]) -> Vec<u8> {
        let suffix = self.engine_name("");
        rewrite_payload_names(
            payload,
            |name| {
                if !suffix.is_empty() && name.ends_with(&suffix) {
                    name[..name.len() - suffix.len()].to_owned()
                } else {
                    name.to_owned()
                }
            },
            None,
        )
    }
}

fn rewrite_payload_names(
    payload: &[u8],
    rewrite: impl Fn(&str) -> String,
    affinity: Option<&str>,
) -> Vec<u8> {
    let Ok(Value::Object(mut root)) = serde_json::from_slice::<Value>(payload) else {
        return payload.to_vec();
    };
    let set_affinity = |obj: &mut Map<String, Value>| {
        if let Some(aff) = affinity {
            obj.insert("affinities".into(), json!([aff]));
        } else {
            obj.insert("affinities".into(), json!([]));
        }
    };
    if let Some(Value::Array(mains)) = root.get_mut("mainWindows") {
        for w in mains.iter_mut() {
            if let Some(obj) = w.as_object_mut() {
                if let Some(name) = obj.get("uniqueName").and_then(Value::as_str) {
                    let next = rewrite(name);
                    obj.insert("uniqueName".into(), Value::String(next));
                }
                set_affinity(obj);
                rewrite_frames_in_window(obj, &rewrite);
            }
        }
    }
    if let Some(Value::Array(floats)) = root.get_mut("floatingWindows") {
        for w in floats.iter_mut() {
            if let Some(obj) = w.as_object_mut() {
                if let Some(name) = obj.get("parentMainWindowName").and_then(Value::as_str)
                    && !name.is_empty()
                {
                    let next = rewrite(name);
                    obj.insert("parentMainWindowName".into(), Value::String(next));
                }
                set_affinity(obj);
                rewrite_frames_in_window(obj, &rewrite);
            }
        }
    }
    if let Some(Value::Array(docks)) = root.get_mut("allDockWidgets") {
        for d in docks.iter_mut() {
            if let Some(obj) = d.as_object_mut() {
                if let Some(name) = obj.get("uniqueName").and_then(Value::as_str) {
                    let next = rewrite(name);
                    obj.insert("uniqueName".into(), Value::String(next));
                }
                set_affinity(obj);
                if let Some(pos) = obj.get_mut("lastPosition").and_then(Value::as_object_mut)
                    && let Some(places) = pos.get_mut("placeholders").and_then(Value::as_array_mut)
                {
                    for p in places.iter_mut() {
                        if let Some(po) = p.as_object_mut()
                            && let Some(mw) = po.get("mainWindowUniqueName").and_then(Value::as_str)
                            && !mw.is_empty()
                        {
                            let next = rewrite(mw);
                            po.insert("mainWindowUniqueName".into(), Value::String(next));
                        }
                    }
                }
            }
        }
    }
    if let Some(Value::Array(closed)) = root.get_mut("closedDockWidgets") {
        for d in closed.iter_mut() {
            if let Some(s) = d.as_str() {
                *d = Value::String(rewrite(s));
            } else if let Some(obj) = d.as_object_mut()
                && let Some(name) = obj.get("uniqueName").and_then(Value::as_str)
            {
                let next = rewrite(name);
                obj.insert("uniqueName".into(), Value::String(next));
            }
        }
    }
    serde_json::to_vec(&Value::Object(root)).unwrap_or_else(|_| payload.to_vec())
}

fn rewrite_frames_in_window(window: &mut Map<String, Value>, rewrite: &impl Fn(&str) -> String) {
    let Some(split) = window
        .get_mut("multiSplitterLayout")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let Some(frames) = split.get_mut("frames").and_then(Value::as_object_mut) else {
        return;
    };
    for frame in frames.values_mut() {
        if let Some(fobj) = frame.as_object_mut()
            && let Some(docks) = fobj.get_mut("dockWidgets").and_then(Value::as_array_mut)
        {
            for dock in docks.iter_mut() {
                if let Some(s) = dock.as_str() {
                    *dock = Value::String(rewrite(s));
                } else if let Some(dobj) = dock.as_object_mut()
                    && let Some(name) = dobj.get("uniqueName").and_then(Value::as_str)
                {
                    let next = rewrite(name);
                    dobj.insert("uniqueName".into(), Value::String(next));
                }
            }
        }
    }
}

/// Persisted workspace arrangement envelope: preset, engine payload JSON, saved layout origin, and lock bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceArrangement {
    pub preset: String,
    pub payload: Vec<u8>,
    pub layout: String,
    pub locked: bool,
}

impl Default for WorkspaceArrangement {
    fn default() -> Self {
        Self {
            preset: PRESET_EDITING.to_owned(),
            payload: Vec::new(),
            layout: String::new(),
            locked: false,
        }
    }
}

impl WorkspaceArrangement {
    pub fn new(preset: impl Into<String>, payload: Vec<u8>) -> Self {
        Self {
            preset: preset.into(),
            payload,
            layout: String::new(),
            locked: false,
        }
    }

    pub fn with_layout(mut self, layout: impl Into<String>) -> Self {
        self.layout = layout.into();
        self
    }

    pub fn with_locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    /// Serializes this arrangement into a compact JSON envelope.
    pub fn serialise(&self) -> Vec<u8> {
        let obj = envelope_object(&self.payload, &self.preset, &self.layout, self.locked);
        serde_json::to_vec(&Value::Object(obj)).unwrap_or_default()
    }

    /// Serializes this arrangement into a pretty-printed JSON envelope for `layout.json`.
    pub fn serialise_indented(&self) -> Vec<u8> {
        let obj = envelope_object(&self.payload, &self.preset, &self.layout, self.locked);
        serde_json::to_vec_pretty(&Value::Object(obj)).unwrap_or_default()
    }

    /// Parses and validates an arrangement envelope.
    pub fn parse(bytes: &[u8], i18n: &I18n) -> Result<Self, String> {
        if bytes.len() <= MAX_LAYOUT_BYTES
            && let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(bytes)
            && !o.contains_key("payload")
            && o.get("schema").and_then(Value::as_i64) == Some(LAYOUT_SCHEMA)
            && let Some(preset) = o.get("preset").and_then(Value::as_str)
            && BUILTIN_PRESETS.contains(&preset)
        {
            return Ok(Self {
                preset: preset.to_owned(),
                payload: Vec::new(),
                layout: o
                    .get("layout")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                locked: o.get("locked").and_then(Value::as_bool).unwrap_or(false),
            });
        }
        let validated = parse_envelope_payload(bytes, i18n)?;
        Ok(Self {
            preset: validated.preset,
            payload: validated.payload,
            layout: validated.layout,
            locked: validated.locked,
        })
    }

    /// Serializes this arrangement for embedding inside a subtitle `[Hikari]` section:
    /// strips screen positions and info, makes geometries relative to the main window, and base64-encodes.
    pub fn serialise_for_file(&self) -> Vec<u8> {
        let stripped = if self.payload.is_empty() {
            Vec::new()
        } else {
            let origin = main_window_position_bytes(&self.payload);
            move_windows(&self.payload, LayoutPoint::new(-origin.x, -origin.y), true)
        };
        let mut copy = self.clone();
        copy.payload = stripped;
        b64_encode(&copy.serialise()).into_bytes()
    }

    /// Decodes and validates a base64-encoded `[Hikari]` layout value and places its windows relative to `origin`.
    pub fn parse_from_file(text: &[u8], origin: LayoutPoint, i18n: &I18n) -> Result<Self, String> {
        let trimmed = trim_ascii(text);
        if trimmed.len() > MAX_LAYOUT_BYTES * 4 / 3 + 4 {
            return Err(fmt_one(
                i18n,
                "workspace-the-file-is-larger-than",
                MAX_LAYOUT_BYTES.to_string(),
            ));
        }
        let decoded = b64_decode(trimmed)
            .filter(|d| !d.is_empty())
            .ok_or_else(|| i18n.get("workspace-it-is-not-a-layout").into_owned())?;
        let mut arrangement = Self::parse(&decoded, i18n)?;
        if !arrangement.payload.is_empty() {
            arrangement.payload = move_windows(&arrangement.payload, origin, false);
        }
        Ok(arrangement)
    }
}

/// Result of validating an envelope and extracting its normalized payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedEnvelope {
    pub payload: Vec<u8>,
    pub preset: String,
    pub layout: String,
    pub locked: bool,
    pub plugin_docks: Vec<String>,
}

/// Builds a pretty-printed envelope JSON for `layout.json`.
pub fn build_envelope(payload: &[u8], preset: &str, layout: &str, locked: bool) -> Vec<u8> {
    let obj = envelope_object(payload, preset, layout, locked);
    serde_json::to_vec_pretty(&Value::Object(obj)).unwrap_or_default()
}

/// Builds a JSON object representing a layout envelope.
pub fn envelope_object(
    payload: &[u8],
    preset: &str,
    layout: &str,
    locked: bool,
) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("schema".into(), json!(LAYOUT_SCHEMA));
    o.insert("panelRegistry".into(), json!(PANEL_REGISTRY));
    o.insert("engine".into(), Value::String(ENGINE_VERSION.to_owned()));
    o.insert("preset".into(), Value::String(preset.to_owned()));
    if !layout.is_empty() {
        o.insert("layout".into(), Value::String(layout.to_owned()));
    }
    if locked {
        o.insert("locked".into(), Value::Bool(true));
    }
    o.insert(
        "panels".into(),
        Value::Array(
            PANEL_IDS
                .iter()
                .map(|id| Value::String((*id).to_owned()))
                .collect(),
        ),
    );
    if payload.is_empty() {
        return o;
    }
    if let Ok(Value::Object(docks)) = serde_json::from_slice::<Value>(payload) {
        let mut plugins = Map::new();
        for dock in plugin_panels_in(&docks) {
            let info = plugin_panel_info(&dock).unwrap_or_default();
            let mut m = Map::new();
            if !info.title.is_empty() {
                m.insert("title".into(), Value::String(info.title));
            }
            if !info.plugin_name.is_empty() {
                m.insert("pluginName".into(), Value::String(info.plugin_name));
            }
            plugins.insert(dock, Value::Object(m));
        }
        o.insert("payload".into(), Value::Object(docks));
        if !plugins.is_empty() {
            o.insert("pluginPanels".into(), Value::Object(plugins));
        }
    }
    o
}

/// Collects every unique plugin panel ID referenced in `payload`.
pub fn plugin_panels_in(payload: &Map<String, Value>) -> Vec<String> {
    let mut found = Vec::new();
    let mut take = |dock: &Value| {
        let name = dock_name(dock);
        if is_plugin_panel(name) && !found.iter().any(|existing| existing == name) {
            found.push(name.to_owned());
        }
    };
    for list in ["allDockWidgets", "closedDockWidgets"] {
        if let Some(Value::Array(arr)) = payload.get(list) {
            for dock in arr {
                take(dock);
            }
        }
    }
    for list in ["mainWindows", "floatingWindows"] {
        if let Some(Value::Array(arr)) = payload.get(list) {
            for window in arr {
                if let Some(frames) = window
                    .as_object()
                    .and_then(|w| w.get("multiSplitterLayout"))
                    .and_then(Value::as_object)
                    .and_then(|s| s.get("frames"))
                    .and_then(Value::as_object)
                {
                    for frame in frames.values() {
                        if let Some(docks) = frame
                            .as_object()
                            .and_then(|f| f.get("dockWidgets"))
                            .and_then(Value::as_array)
                        {
                            for dock in docks {
                                take(dock);
                            }
                        }
                    }
                }
            }
        }
    }
    found
}

/// Validates an envelope byte slice and returns its normalized payload and metadata.
pub fn parse_envelope_payload(file: &[u8], i18n: &I18n) -> Result<ValidatedEnvelope, String> {
    if file.len() > MAX_LAYOUT_BYTES {
        return Err(fmt_one(
            i18n,
            "workspace-the-file-is-larger-than",
            MAX_LAYOUT_BYTES.to_string(),
        ));
    }
    let unreadable = || i18n.get("workspace-it-is-not-a-layout").into_owned();
    let Value::Object(raw) = serde_json::from_slice::<Value>(file).map_err(|_| unreadable())?
    else {
        return Err(unreadable());
    };
    let o = envelope_without_removed_panels(raw);

    let schema = o.get("schema").and_then(Value::as_i64).unwrap_or(-1);
    if schema != LAYOUT_SCHEMA {
        return Err(if schema > LAYOUT_SCHEMA {
            i18n.get("workspace-it-was-written-by-a").into_owned()
        } else {
            i18n.get("workspace-its-format-is-not-known").into_owned()
        });
    }
    if o.get("panelRegistry").and_then(Value::as_i64).unwrap_or(-1) > PANEL_REGISTRY {
        return Err(i18n.get("workspace-it-names-panels-from-a").into_owned());
    }
    let engine = o.get("engine").and_then(Value::as_str).unwrap_or_default();
    if !restorable_engine(engine) {
        return Err(fmt_one(
            i18n,
            "workspace-it-was-made-with",
            engine.to_owned(),
        ));
    }
    if let Some(Value::Array(panels)) = o.get("panels") {
        for panel in panels {
            let name = panel.as_str().unwrap_or_default();
            if !PANEL_IDS.contains(&name) {
                return Err(fmt_one(
                    i18n,
                    "workspace-it-names-an-unknown-panel",
                    name.to_owned(),
                ));
            }
        }
    }
    let Some(Value::Object(payload)) = o.get("payload") else {
        return Err(i18n.get("workspace-it-holds-no-layout").into_owned());
    };
    if payload.is_empty() {
        return Err(i18n.get("workspace-it-holds-no-layout").into_owned());
    }
    let plugin_docks = plugin_panels_in(payload);
    let main_windows = payload
        .get("mainWindows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let has_classic = main_windows.iter().any(|w| {
        w.as_object()
            .and_then(|o| o.get("uniqueName"))
            .and_then(Value::as_str)
            == Some("Classic")
    });
    if !has_classic {
        return Err(i18n
            .get("workspace-it-holds-no-classic-arrangement")
            .into_owned());
    }
    let floating_windows = payload
        .get("floatingWindows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let panels = PANEL_IDS.len() + plugin_docks.len();
    let too_many = || i18n.get("workspace-it-holds-more-windows-or").into_owned();
    if main_windows.len() > 1
        || floating_windows.len() > panels
        || plugin_docks.len() > MAX_PLUGIN_PANELS
    {
        return Err(too_many());
    }

    let mut groups = 0usize;
    let mut grouped = HashSet::new();
    let empty_obj = Map::new();
    for w in main_windows.iter().chain(floating_windows.iter()) {
        let Some(wobj) = w.as_object() else {
            return Err(unreadable());
        };
        if !no_affinities(wobj) {
            return Err(unreadable());
        }
        if !readable_rect(wobj.get("geometry")) || !readable_rect(wobj.get("normalGeometry")) {
            return Err(unreadable());
        }
        let split = wobj
            .get("multiSplitterLayout")
            .and_then(Value::as_object)
            .unwrap_or(&empty_obj);
        let frames = split
            .get("frames")
            .and_then(Value::as_object)
            .unwrap_or(&empty_obj);
        groups += frames.len();
        for frame in frames.values() {
            if let Some(docks) = frame
                .as_object()
                .and_then(|f| f.get("dockWidgets"))
                .and_then(Value::as_array)
            {
                for dock in docks {
                    let name = dock_name(dock);
                    if !is_known_panel(name) {
                        return Err(fmt_one(
                            i18n,
                            "workspace-it-names-an-unknown-panel",
                            name.to_owned(),
                        ));
                    }
                    if !grouped.insert(name.to_owned()) {
                        return Err(too_many());
                    }
                }
            }
        }
        for (key, val) in frames {
            let Some(f) = val.as_object() else {
                return Err(unreadable());
            };
            let id_matches = f.get("id").and_then(Value::as_str) == Some(key.as_str());
            let is_null_false = f.get("isNull") == Some(&Value::Bool(false));
            let central = (f.get("options").and_then(Value::as_i64).unwrap_or(0) & 2) != 0;
            if key.is_empty() || !id_matches || !is_null_false || central {
                return Err(unreadable());
            }
        }
        let root_val = split.get("layout");
        if let Some(rv) = root_val
            && !rv.is_object()
        {
            return Err(unreadable());
        }
        let mut items = 0usize;
        let mut placed = HashSet::new();
        let mut pending = Vec::new();
        pending.push(
            root_val
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        );
        while let Some(item) = pending.pop() {
            items += 1;
            if items > 4 * panels {
                return Err(too_many());
            }
            if !readable_item(&item) {
                return Err(unreadable());
            }
            if let Some(guest) = item.get("guestId").and_then(Value::as_str)
                && !guest.is_empty()
                && (!frames.contains_key(guest) || !placed.insert(guest.to_owned()))
            {
                return Err(unreadable());
            }
            if let Some(Value::Array(children)) = item.get("children") {
                for child in children {
                    let Some(cobj) = child.as_object() else {
                        return Err(unreadable());
                    };
                    pending.push(cobj.clone());
                }
            }
        }
        if placed.len() != frames.len() {
            return Err(unreadable());
        }
    }
    if groups > panels {
        return Err(too_many());
    }

    for f in &floating_windows {
        let Some(fobj) = f.as_object() else {
            return Err(unreadable());
        };
        let bad_parent_index = fobj.get("parentIndex").is_some_and(|v| {
            !v.as_f64()
                .is_some_and(|n| (n - -1.0).abs() < f64::EPSILON || n.abs() < f64::EPSILON)
        });
        let bad_parent_name = fobj
            .get("parentMainWindowName")
            .is_some_and(|v| !v.as_str().is_some_and(|s| s.is_empty() || s == "Classic"));
        if bad_parent_index || bad_parent_name {
            return Err(i18n.get("workspace-it-puts-a-floating-panel").into_owned());
        }
    }

    let mut docks = HashSet::new();
    if let Some(Value::Array(all_docks)) = payload.get("allDockWidgets") {
        let nowhere = || i18n.get("workspace-it-puts-a-panel-in").into_owned();
        for d in all_docks {
            let Some(dobj) = d.as_object() else {
                return Err(unreadable());
            };
            let name = dobj
                .get("uniqueName")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !is_known_panel(name) {
                return Err(fmt_one(
                    i18n,
                    "workspace-it-names-an-unknown-panel",
                    name.to_owned(),
                ));
            }
            if !no_affinities(dobj) {
                return Err(unreadable());
            }
            let pos = dobj
                .get("lastPosition")
                .and_then(Value::as_object)
                .unwrap_or(&empty_obj);
            let places = pos
                .get("placeholders")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if !docks.insert(name.to_owned()) || places.len() > 1 + floating_windows.len() {
                return Err(too_many());
            }
            if !readable_rect(pos.get("lastFloatingGeometry")) {
                return Err(unreadable());
            }
            if !readable_index(pos.get("tabIndex"), -1.0, MAX_QT_COORD) {
                return Err(unreadable());
            }
            for place in places {
                let Some(p) = place.as_object() else {
                    return Err(nowhere());
                };
                if !readable_index(p.get("itemIndex"), -1.0, MAX_QT_COORD) {
                    return Err(unreadable());
                }
                let is_floating = p.get("isFloatingWindow") == Some(&Value::Bool(true));
                let bad_place = if is_floating {
                    let idx = p.get("indexOfFloatingWindow");
                    let max_idx = floating_windows.len() as f64 - 1.0;
                    idx.is_none() || !readable_index(idx, -1.0, max_idx)
                } else {
                    p.get("mainWindowUniqueName").and_then(Value::as_str) != Some("Classic")
                };
                if bad_place {
                    return Err(nowhere());
                }
            }
        }
    }

    let mut closed = HashSet::new();
    if let Some(Value::Array(closed_arr)) = payload.get("closedDockWidgets") {
        for d in closed_arr {
            let name = dock_name(d);
            if !is_known_panel(name) {
                return Err(fmt_one(
                    i18n,
                    "workspace-it-names-an-unknown-panel",
                    name.to_owned(),
                ));
            }
            if !closed.insert(name.to_owned()) {
                return Err(too_many());
            }
        }
    }

    if let Some(Value::Object(kept)) = o.get("pluginPanels") {
        for dock in &plugin_docks {
            if let Some(Value::Object(info)) = kept.get(dock) {
                let title = info
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let plugin_name = info
                    .get("pluginName")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !title.is_empty() && plugin_panel_info(dock).is_none() {
                    remember_plugin_panel(dock, title, plugin_name);
                }
            }
        }
    }

    let preset = o
        .get("preset")
        .and_then(Value::as_str)
        .filter(|p| BUILTIN_PRESETS.contains(p))
        .unwrap_or(PRESET_EDITING)
        .to_owned();
    let layout = o
        .get("layout")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let locked = o.get("locked").and_then(Value::as_bool).unwrap_or(false);
    let normalized = serde_json::to_vec(&Value::Object(payload.clone())).unwrap_or_default();
    Ok(ValidatedEnvelope {
        payload: normalized,
        preset,
        layout,
        locked,
        plugin_docks,
    })
}

/// Ensures every floating window in `payload` has at least `min_strip_px` of its top `strip_h` px
/// reachable on one of `screens`, moving any off-screen floating window back onto the primary screen.
pub fn keep_floating_payload_on_screens(
    payload: &[u8],
    screens: &[ScreenRect],
    min_strip_px: i32,
    strip_h: i32,
) -> (Vec<u8>, usize) {
    if screens.is_empty() {
        return (payload.to_vec(), 0);
    }
    let Ok(Value::Object(mut root)) = serde_json::from_slice::<Value>(payload) else {
        return (payload.to_vec(), 0);
    };
    let Some(Value::Array(floats)) = root.get_mut("floatingWindows") else {
        return (payload.to_vec(), 0);
    };
    let mut moved = 0usize;
    let primary = screens[0];
    for w in floats.iter_mut() {
        let Some(obj) = w.as_object_mut() else {
            continue;
        };
        let Some(rect) = read_rect_opt(obj.get("geometry")) else {
            continue;
        };
        if rect.width <= 0 || rect.height <= 0 {
            continue;
        }
        let strip = ScreenRect::new(rect.x, rect.y, rect.width, strip_h.min(rect.height));
        let reachable = screens
            .iter()
            .any(|s| s.intersected(strip).width >= min_strip_px);
        if reachable {
            continue;
        }
        let clamped_w = rect.width.min(primary.width).max(1);
        let clamped_h = rect.height.min(primary.height).max(1);
        let max_x = (primary.x + primary.width - clamped_w).max(primary.x);
        let max_y = (primary.y + primary.height - clamped_h).max(primary.y);
        let new_x = rect.x.clamp(primary.x, max_x);
        let new_y = rect.y.clamp(primary.y, max_y);
        let updated = LayoutRect::new(new_x, new_y, clamped_w, clamped_h);
        write_rect(obj, "geometry", updated);
        if obj.contains_key("normalGeometry") {
            write_rect(obj, "normalGeometry", updated);
        }
        moved += 1;
    }
    let out = serde_json::to_vec(&Value::Object(root)).unwrap_or_else(|_| payload.to_vec());
    (out, moved)
}

/// Extracts the `"Classic"` main window top-left coordinate from a payload JSON blob.
pub fn main_window_position_bytes(payload: &[u8]) -> LayoutPoint {
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(payload) else {
        return LayoutPoint::default();
    };
    let Some(Value::Array(mains)) = root.get("mainWindows") else {
        return LayoutPoint::default();
    };
    for w in mains {
        if let Some(obj) = w.as_object()
            && obj.get("uniqueName").and_then(Value::as_str) == Some("Classic")
            && let Some(rect) = read_rect_opt(obj.get("geometry"))
        {
            return rect.top_left();
        }
    }
    LayoutPoint::default()
}

/// Shifts window and last-floating coordinates in `payload` by `by`.
/// When `for_file` is true, screen metadata is stripped and the main window's origin is normalized to `(0, 0)`.
pub fn move_windows(payload: &[u8], by: LayoutPoint, for_file: bool) -> Vec<u8> {
    let Ok(Value::Object(mut o)) = serde_json::from_slice::<Value>(payload) else {
        return payload.to_vec();
    };
    let shift_list = |root: &mut Map<String, Value>, key: &str, is_main: bool| {
        let Some(Value::Array(list)) = root.get_mut(key) else {
            return;
        };
        for item in list.iter_mut() {
            let Some(window) = item.as_object_mut() else {
                continue;
            };
            let normal_delta = if for_file && is_main {
                let normal_pos = read_rect_opt(window.get("normalGeometry"))
                    .map(LayoutRect::top_left)
                    .unwrap_or_default();
                LayoutPoint::new(-normal_pos.x, -normal_pos.y)
            } else {
                by
            };
            move_rect(window, "geometry", by);
            move_rect(window, "normalGeometry", normal_delta);
            if for_file {
                window.remove("screenIndex");
                window.remove("screenSize");
            }
        }
    };
    shift_list(&mut o, "mainWindows", true);
    shift_list(&mut o, "floatingWindows", false);
    if let Some(Value::Array(docks)) = o.get_mut("allDockWidgets") {
        for dock in docks.iter_mut() {
            if let Some(dobj) = dock.as_object_mut()
                && let Some(pos) = dobj.get_mut("lastPosition").and_then(Value::as_object_mut)
            {
                move_rect(pos, "lastFloatingGeometry", by);
            }
        }
    }
    if for_file {
        o.remove("screenInfo");
    }
    serde_json::to_vec(&Value::Object(o)).unwrap_or_else(|_| payload.to_vec())
}

fn move_rect(holder: &mut Map<String, Value>, key: &str, by: LayoutPoint) {
    let Some(Value::Object(mut rect)) = holder.get(key).cloned() else {
        return;
    };
    let w = rect.get("width").and_then(Value::as_i64).unwrap_or(0);
    let h = rect.get("height").and_then(Value::as_i64).unwrap_or(0);
    if w <= 0 || h <= 0 {
        return;
    }
    let x = rect.get("x").and_then(Value::as_i64).unwrap_or(0) + i64::from(by.x);
    let y = rect.get("y").and_then(Value::as_i64).unwrap_or(0) + i64::from(by.y);
    rect.insert("x".into(), json!(x));
    rect.insert("y".into(), json!(y));
    holder.insert(key.into(), Value::Object(rect));
}

fn read_rect_opt(v: Option<&Value>) -> Option<LayoutRect> {
    let obj = v?.as_object()?;
    Some(LayoutRect {
        x: obj.get("x").and_then(Value::as_i64).unwrap_or(0) as i32,
        y: obj.get("y").and_then(Value::as_i64).unwrap_or(0) as i32,
        width: obj.get("width").and_then(Value::as_i64).unwrap_or(0) as i32,
        height: obj.get("height").and_then(Value::as_i64).unwrap_or(0) as i32,
    })
}

fn write_rect(holder: &mut Map<String, Value>, key: &str, rect: LayoutRect) {
    holder.insert(
        key.into(),
        json!({
            "x": rect.x,
            "y": rect.y,
            "width": rect.width,
            "height": rect.height,
        }),
    );
}

fn dock_name(v: &Value) -> &str {
    v.as_object()
        .and_then(|o| o.get("uniqueName"))
        .and_then(Value::as_str)
        .or_else(|| v.as_str())
        .unwrap_or_default()
}

fn readable_number(v: Option<&Value>) -> bool {
    match v {
        None => true,
        Some(val) => val
            .as_f64()
            .is_some_and(|n| n.is_finite() && n.abs() <= MAX_QT_COORD),
    }
}

fn readable_rect(v: Option<&Value>) -> bool {
    let Some(val) = v else {
        return true;
    };
    let Some(o) = val.as_object() else {
        return false;
    };
    readable_number(o.get("x"))
        && readable_number(o.get("y"))
        && readable_number(o.get("width"))
        && readable_number(o.get("height"))
}

fn readable_index(v: Option<&Value>, first: f64, last: f64) -> bool {
    let Some(val) = v else {
        return true;
    };
    val.as_f64()
        .is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n >= first && n <= last)
}

fn no_affinities(obj: &Map<String, Value>) -> bool {
    let Some(val) = obj.get("affinities") else {
        return true;
    };
    if val.is_null() {
        return true;
    }
    val.as_array().is_some_and(|arr| {
        arr.iter()
            .all(|entry| entry.as_str().is_some_and(str::is_empty))
    })
}

fn readable_item(item: &Map<String, Value>) -> bool {
    let is_opt = |key: &str, check: fn(&Value) -> bool| item.get(key).is_none_or(check);
    let orientation_ok = item
        .get("orientation")
        .is_none_or(|v| v.as_i64().is_some_and(|n| n == 1 || n == 2));
    let sizing_ok = item.get("sizingInfo").is_none_or(|v| {
        v.as_object().is_some_and(|s| {
            readable_rect(s.get("geometry"))
                && readable_rect(s.get("minSize"))
                && readable_rect(s.get("maxSizeHint"))
                && s.get("percentageWithinParent")
                    .is_none_or(|p| p.as_f64().is_some_and(f64::is_finite))
        })
    });
    is_opt("children", Value::is_array)
        && is_opt("isContainer", Value::is_boolean)
        && is_opt("isVisible", Value::is_boolean)
        && is_opt("guestId", Value::is_string)
        && orientation_ok
        && sizing_ok
}

fn without_removed_panels(arr: &[Value]) -> Vec<Value> {
    arr.iter()
        .filter(|v| !REMOVED_PANELS.contains(&dock_name(v)))
        .cloned()
        .collect()
}

fn envelope_without_removed_panels(mut env: Map<String, Value>) -> Map<String, Value> {
    if let Some(Value::Array(panels)) = env.get("panels") {
        let kept = without_removed_panels(panels);
        env.insert("panels".into(), Value::Array(kept));
    }
    let Some(Value::Object(mut payload)) = env.get("payload").cloned() else {
        return env;
    };
    if payload.is_empty() {
        return env;
    }
    if let Some(Value::Array(mains)) = payload.get("mainWindows").cloned() {
        let mut out = Vec::with_capacity(mains.len());
        for w in mains {
            if let Value::Object(mut obj) = w {
                let _ = strip_removed_from_window(&mut obj);
                out.push(Value::Object(obj));
            } else {
                out.push(w);
            }
        }
        payload.insert("mainWindows".into(), Value::Array(out));
    }
    let mut floating_index = Vec::new();
    if let Some(Value::Array(floats)) = payload.get("floatingWindows").cloned() {
        let mut out = Vec::new();
        for w in floats {
            if let Value::Object(mut obj) = w {
                if strip_removed_from_window(&mut obj) {
                    floating_index.push(-1i64);
                } else {
                    floating_index.push(out.len() as i64);
                    out.push(Value::Object(obj));
                }
            } else {
                floating_index.push(out.len() as i64);
                out.push(w);
            }
        }
        payload.insert("floatingWindows".into(), Value::Array(out));
    }
    if let Some(Value::Array(docks)) = payload.get("allDockWidgets").cloned() {
        let kept = without_removed_panels(&docks);
        let mut out = Vec::with_capacity(kept.len());
        for d in kept {
            if let Value::Object(mut dobj) = d {
                if let Some(Value::Object(mut pos)) = dobj.get("lastPosition").cloned()
                    && let Some(Value::Array(places)) = pos.get("placeholders").cloned()
                {
                    let mut next_places = Vec::with_capacity(places.len());
                    for place in places {
                        if let Value::Object(mut p) = place {
                            let is_float = p.get("isFloatingWindow") == Some(&Value::Bool(true));
                            let idx = p
                                .get("indexOfFloatingWindow")
                                .and_then(Value::as_i64)
                                .unwrap_or(-1);
                            if is_float && idx >= 0 && (idx as usize) < floating_index.len() {
                                let mapped = floating_index[idx as usize];
                                if mapped < 0 {
                                    continue;
                                }
                                p.insert("indexOfFloatingWindow".into(), json!(mapped));
                            }
                            next_places.push(Value::Object(p));
                        } else {
                            next_places.push(place);
                        }
                    }
                    pos.insert("placeholders".into(), Value::Array(next_places));
                    dobj.insert("lastPosition".into(), Value::Object(pos));
                }
                out.push(Value::Object(dobj));
            } else {
                out.push(d);
            }
        }
        payload.insert("allDockWidgets".into(), Value::Array(out));
    }
    if let Some(Value::Array(closed)) = payload.get("closedDockWidgets").cloned() {
        let kept = without_removed_panels(&closed);
        payload.insert("closedDockWidgets".into(), Value::Array(kept));
    }
    env.insert("payload".into(), Value::Object(payload));
    env
}

fn strip_removed_from_window(window: &mut Map<String, Value>) -> bool {
    let Some(Value::Object(mut split)) = window.get("multiSplitterLayout").cloned() else {
        return false;
    };
    let Some(Value::Object(mut frames)) = split.get("frames").cloned() else {
        return false;
    };
    let keys: Vec<String> = frames.keys().cloned().collect();
    let mut emptied = HashSet::new();
    let mut trimmed = false;
    for id in keys {
        let Some(Value::Object(mut group)) = frames.get(&id).cloned() else {
            continue;
        };
        let Some(Value::Array(docks)) = group.get("dockWidgets").cloned() else {
            continue;
        };
        let kept = without_removed_panels(&docks);
        if kept.len() == docks.len() {
            continue;
        }
        trimmed = true;
        if kept.is_empty() {
            frames.remove(&id);
            emptied.insert(id);
            continue;
        }
        let current_idx = group
            .get("currentTabIndex")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let current_name = docks.get(current_idx).map(dock_name).unwrap_or_default();
        let next_idx = kept
            .iter()
            .position(|d| dock_name(d) == current_name)
            .unwrap_or(0);
        group.insert("dockWidgets".into(), Value::Array(kept));
        group.insert("currentTabIndex".into(), json!(next_idx));
        frames.insert(id, Value::Object(group));
    }
    if !trimmed {
        return false;
    }
    let all_empty = !emptied.is_empty() && frames.is_empty();
    split.insert("frames".into(), Value::Object(frames));
    if !emptied.is_empty()
        && let Some(Value::Object(layout)) = split.get("layout").cloned()
    {
        split.insert(
            "layout".into(),
            Value::Object(hide_groups_in_layout(layout, &emptied)),
        );
    }
    window.insert("multiSplitterLayout".into(), Value::Object(split));
    all_empty
}

fn hide_groups_in_layout(
    mut item: Map<String, Value>,
    emptied: &HashSet<String>,
) -> Map<String, Value> {
    if item.get("isContainer").and_then(Value::as_bool) != Some(true) {
        if let Some(guest) = item.get("guestId").and_then(Value::as_str)
            && emptied.contains(guest)
        {
            item.remove("guestId");
            item.insert("isVisible".into(), Value::Bool(false));
        }
        return item;
    }
    if let Some(Value::Array(children)) = item.get("children").cloned() {
        let next: Vec<Value> = children
            .into_iter()
            .map(|c| match c {
                Value::Object(co) => Value::Object(hide_groups_in_layout(co, emptied)),
                other => other,
            })
            .collect();
        item.insert("children".into(), Value::Array(next));
    }
    item
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

fn fmt_one(i18n: &I18n, id: &str, arg1: String) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(arg1));
    i18n.format(id, &args)
}
