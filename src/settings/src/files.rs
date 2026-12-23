use crate::convert::convert;
use crate::definitions::SETTING_DEFINITIONS;
use crate::hub::{BindingId, Hub, WindowId};
use crate::migrations::{
    AUDIO_HOTKEYS_SETTING, AUTOMATION_HOTKEYS_SETTING, FOLDED_SETTINGS, GRID_TAGS_MODE_SETTING,
    GridTagsMode, HOTKEYS_SETTING, RENAMED_SETTINGS, RETIRED_HIDE_TAGS_SETTING, RETIRED_SETTINGS,
    fold_into, grid_tags_mode_of_hide_tags,
};
use crate::owned_file::{
    FileProblem, FileState, FolderLock, ParseFailure, check_file_version, line_column_at,
    load_owned_file, load_owned_file_in_place, read_owned_file, with_suffix, write_file_atomically,
};
use crate::qt_import::apply_ini_into_storage;
use crate::schema::{SettingDefinition, SettingDisposition, SettingScope, find_setting};
use crate::settings::{Defaults, SetError};
use crate::storage::{MemoryStorage, SettingsStorage};
use crate::value::{SettingType, SettingValue};
use hikari_hotkeys::{
    Hotkey, HotkeyKey, HotkeyMap, HotkeyWindow, accel_of_qt_keys, hotkey_id_of, hotkey_lines,
    hotkey_name, hotkey_symbol, load_default_hotkeys, qt_keys_of_accel, read_hotkey_lines,
};
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Supported format version for `settings.toml`, `hotkeys.toml`, and `state.json`.
pub const FORMAT_VERSION: i64 = 1;

const WINDOW_TABLES: [&str; 6] = ["global", "grid", "editor", "video", "audio", "nodeGraph"];
const AUTOMATION_TABLE: &str = "automation";
const TAG_BUTTON_SLOTS_KEY: &str = "editor.tagButton";

const REMEMBERED_IDS: &[&str] = &[
    "automation.dialogAnswers",
    "automation.lastScript",
    "colourPicker.recentColours",
    "find.recentFinds",
    "find.recentReplacements",
    "findInSubs.recentFilters",
    "findInSubs.recentPaths",
    "grid.splitEvery",
    "lyrics.importOptions",
    "privacy.usageDataId",
    "qcNotes.lastSection",
    "selectLines.recentSelections",
    "styles.lastCatalog",
    "tags.removeOptions",
    "textImport.options",
    "tracking.extendOptions",
    "tracking.motionOptions",
    "typesetting.layerOptions",
    "updater.skippedVersion",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsFile {
    Settings = 0,
    Hotkeys = 1,
    State = 2,
}

impl SettingsFile {
    pub const ALL: [Self; 3] = [Self::Settings, Self::Hotkeys, Self::State];

    pub fn file_name(self) -> &'static str {
        match self {
            Self::Settings => "settings.toml",
            Self::Hotkeys => "hotkeys.toml",
            Self::State => "state.json",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

fn remembered_by_the_app(id: &str) -> bool {
    id.starts_with("recent.")
        || id.starts_with("starPrompt.")
        || REMEMBERED_IDS.binary_search(&id).is_ok()
}

fn chosen_workspace_setting(id: &str) -> bool {
    matches!(
        id,
        "toolbar.actions" | "toolbar.alignment" | "program.tabTextMaxChars"
    )
}

/// Which persistent file stores `setting`.
pub fn file_of(setting: &SettingDefinition) -> SettingsFile {
    let id = setting.id;
    if id == HOTKEYS_SETTING || id == AUDIO_HOTKEYS_SETTING || id == AUTOMATION_HOTKEYS_SETTING {
        return SettingsFile::Hotkeys;
    }
    if remembered_by_the_app(id)
        || (setting.scope == SettingScope::Workspace && !chosen_workspace_setting(id))
    {
        return SettingsFile::State;
    }
    SettingsFile::Settings
}

/// One shortcut override stored in `hotkeys.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyOverride {
    pub window: String,
    pub action: String,
    pub shortcut: String,
}

/// One automation macro or plugin shortcut stored under `[automation]` in `hotkeys.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationHotkey {
    pub id: String,
    pub shortcut: String,
    pub window: String,
    pub name: String,
    pub script_sha256: String,
}

/// Result of [`FileStorage::reload_settings`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reloaded {
    pub changed: Vec<&'static str>,
    pub failure: Option<ParseFailure>,
}

pub(crate) fn parse_toml_document(text: &str, supported: i64) -> Result<toml::Table, ParseFailure> {
    let mut table: toml::Table = text.parse().map_err(|err: toml::de::Error| {
        let (line, column) = err
            .span()
            .map(|span| line_column_at(text, span.start))
            .unwrap_or((0, 0));
        ParseFailure {
            line,
            column,
            message: err.message().to_owned(),
        }
    })?;
    let version = match table.get("version") {
        Some(toml::Value::Integer(v)) => Some(*v),
        Some(_) => {
            return Err(ParseFailure {
                line: 0,
                column: 0,
                message: String::from("Its version is not a whole number."),
            });
        }
        None => None,
    };
    if let Some(failure) = check_file_version(version, supported) {
        return Err(failure);
    }
    table.remove("version");
    Ok(table)
}

pub(crate) fn format_toml_document(table: &toml::Table, version: i64) -> String {
    let mut out = format!("version = {version}\n");
    if !table.is_empty()
        && let Ok(body) = toml::to_string_pretty(table)
    {
        out.push('\n');
        out.push_str(&body);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn parse_state_document(
    text: &str,
    supported: i64,
) -> Result<JsonMap<String, JsonValue>, ParseFailure> {
    let parsed: JsonValue = serde_json::from_str(text).map_err(|err| ParseFailure {
        line: err.line(),
        column: err.column(),
        message: err.to_string(),
    })?;
    let JsonValue::Object(mut map) = parsed else {
        return Err(ParseFailure {
            line: 1,
            column: 1,
            message: String::from("It is not a JSON object."),
        });
    };
    let version = match map.get("version") {
        Some(JsonValue::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(f) = n.as_f64()
                && f.fract() == 0.0
                && f.abs() < 9.0e15
            {
                Some(f as i64)
            } else {
                return Err(ParseFailure {
                    line: 0,
                    column: 0,
                    message: String::from("Its version is not a whole number."),
                });
            }
        }
        Some(_) => {
            return Err(ParseFailure {
                line: 0,
                column: 0,
                message: String::from("Its version is not a whole number."),
            });
        }
        None => None,
    };
    if let Some(failure) = check_file_version(version, supported) {
        return Err(failure);
    }
    map.remove("version");
    Ok(map)
}

fn format_state_document(state: &JsonMap<String, JsonValue>, version: i64) -> String {
    if state.is_empty() {
        return format!("{{\n    \"version\": {version}\n}}\n");
    }
    let body = serde_json::to_string_pretty(state).unwrap_or_else(|_| String::from("{}"));
    let mut out = String::with_capacity(body.len() + 32);
    if let Some(nl) = body.find('\n') {
        out.push_str(&body[..=nl]);
        out.push_str(&format!("  \"version\": {version},\n"));
        out.push_str(&body[nl + 1..]);
    } else {
        out.push_str(&body);
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub(crate) fn toml_node<'a>(root: &'a toml::Table, id: &str) -> Option<&'a toml::Value> {
    let mut parts = id.split('.');
    let first = parts.next()?;
    let mut current = root.get(first)?;
    for part in parts {
        current = current.as_table()?.get(part)?;
    }
    Some(current)
}

pub(crate) fn toml_put_value(root: &mut toml::Table, id: &str, value: toml::Value) {
    let segments: Vec<&str> = id.split('.').collect();
    let mut table = root;
    for &seg in &segments[..segments.len() - 1] {
        let entry = table
            .entry(seg.to_owned())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if !entry.is_table() {
            *entry = toml::Value::Table(toml::Table::new());
        }
        table = entry.as_table_mut().expect("inserted table");
    }
    if let Some(&leaf) = segments.last() {
        table.insert(leaf.to_owned(), value);
    }
}

fn toml_erase_segments(table: &mut toml::Table, segments: &[&str]) -> bool {
    let Some((&head, tail)) = segments.split_first() else {
        return false;
    };
    if tail.is_empty() {
        return table.remove(head).is_some();
    }
    let Some(toml::Value::Table(child)) = table.get_mut(head) else {
        return false;
    };
    let removed = toml_erase_segments(child, tail);
    if child.is_empty() {
        table.remove(head);
    }
    removed
}

pub(crate) fn toml_erase(root: &mut toml::Table, id: &str) -> bool {
    let segments: Vec<&str> = id.split('.').collect();
    toml_erase_segments(root, &segments)
}

pub(crate) fn setting_from_toml(node: &toml::Value) -> Option<SettingValue> {
    match node {
        toml::Value::Boolean(b) => Some(SettingValue::Bool(*b)),
        toml::Value::Integer(i) => Some(SettingValue::Int(*i)),
        toml::Value::Float(f) => Some(SettingValue::Int(f.round() as i64)),
        toml::Value::String(s) => Some(SettingValue::Text(s.clone())),
        toml::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for entry in arr {
                if let toml::Value::String(s) = entry {
                    out.push(s.clone());
                } else if let Some(v) = setting_from_toml(entry)
                    && !matches!(v, SettingValue::List(_))
                    && let SettingValue::Text(s) = convert(&v, SettingType::String)
                {
                    out.push(s);
                }
            }
            Some(SettingValue::List(out))
        }
        _ => None,
    }
}

fn toml_from_setting(value: &SettingValue) -> toml::Value {
    match value {
        SettingValue::Bool(b) => toml::Value::Boolean(*b),
        SettingValue::Int(i) => toml::Value::Integer(*i),
        SettingValue::Text(s) => toml::Value::String(s.clone()),
        SettingValue::List(list) => toml::Value::Array(
            list.iter()
                .map(|s| toml::Value::String(s.clone()))
                .collect(),
        ),
    }
}

fn json_node<'a>(root: &'a JsonMap<String, JsonValue>, id: &str) -> Option<&'a JsonValue> {
    let mut parts = id.split('.');
    let first = parts.next()?;
    let mut current = root.get(first)?;
    for part in parts {
        current = current.as_object()?.get(part)?;
    }
    Some(current)
}

fn json_put_segments(
    map: &mut JsonMap<String, JsonValue>,
    segments: &[&str],
    value: Option<JsonValue>,
) {
    let Some((&head, tail)) = segments.split_first() else {
        return;
    };
    if tail.is_empty() {
        match value {
            Some(v) => {
                map.insert(head.to_owned(), v);
            }
            None => {
                map.remove(head);
            }
        }
        return;
    }
    if value.is_none() && !matches!(map.get(head), Some(JsonValue::Object(_))) {
        return;
    }
    let child = map
        .entry(head.to_owned())
        .or_insert_with(|| JsonValue::Object(JsonMap::new()));
    if !child.is_object() {
        *child = JsonValue::Object(JsonMap::new());
    }
    if let Some(obj) = child.as_object_mut() {
        json_put_segments(obj, tail, value);
        if obj.is_empty() {
            map.remove(head);
        }
    }
}

fn json_put(root: &mut JsonMap<String, JsonValue>, id: &str, value: Option<JsonValue>) {
    let segments: Vec<&str> = id.split('.').collect();
    json_put_segments(root, &segments, value);
}

fn setting_from_json(value: &JsonValue) -> Option<SettingValue> {
    match value {
        JsonValue::Bool(b) => Some(SettingValue::Bool(*b)),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(SettingValue::Int(i))
            } else {
                n.as_f64().map(|f| SettingValue::Int(f.round() as i64))
            }
        }
        JsonValue::String(s) => Some(SettingValue::Text(s.clone())),
        JsonValue::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for entry in arr {
                if let JsonValue::String(s) = entry {
                    out.push(s.clone());
                } else if let Some(v) = setting_from_json(entry)
                    && !matches!(v, SettingValue::List(_))
                    && let SettingValue::Text(s) = convert(&v, SettingType::String)
                {
                    out.push(s);
                }
            }
            Some(SettingValue::List(out))
        }
        _ => None,
    }
}

fn json_from_setting(value: &SettingValue) -> JsonValue {
    match value {
        SettingValue::Bool(b) => JsonValue::Bool(*b),
        SettingValue::Int(i) => JsonValue::from(*i),
        SettingValue::Text(s) => JsonValue::String(s.clone()),
        SettingValue::List(list) => {
            JsonValue::Array(list.iter().cloned().map(JsonValue::String).collect())
        }
    }
}

fn json_of_toml(node: &toml::Value) -> JsonValue {
    match node {
        toml::Value::Boolean(b) => JsonValue::Bool(*b),
        toml::Value::Integer(i) => JsonValue::from(*i),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(JsonValue::Number)
            .unwrap_or(JsonValue::Null),
        toml::Value::String(s) => JsonValue::String(s.clone()),
        toml::Value::Array(arr) => JsonValue::Array(arr.iter().map(json_of_toml).collect()),
        toml::Value::Table(tbl) => {
            let mut out = JsonMap::new();
            for (k, v) in tbl {
                out.insert(k.clone(), json_of_toml(v));
            }
            JsonValue::Object(out)
        }
        toml::Value::Datetime(dt) => JsonValue::String(dt.to_string()),
    }
}

fn toml_of_json(v: &JsonValue) -> Option<toml::Value> {
    match v {
        JsonValue::Bool(b) => Some(toml::Value::Boolean(*b)),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(toml::Value::Integer(i))
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f.abs() < 9.0e15 {
                    Some(toml::Value::Integer(f as i64))
                } else {
                    Some(toml::Value::Float(f))
                }
            } else {
                None
            }
        }
        JsonValue::String(s) => Some(toml::Value::String(s.clone())),
        JsonValue::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(toml_of_json(item)?);
            }
            Some(toml::Value::Array(out))
        }
        JsonValue::Object(map) => {
            let mut out = toml::Table::new();
            for (k, item) in map {
                out.insert(k.clone(), toml_of_json(item)?);
            }
            Some(toml::Value::Table(out))
        }
        JsonValue::Null => None,
    }
}

fn keyed_rows(rows: &[String]) -> Option<Vec<(&str, &str)>> {
    let mut out = Vec::with_capacity(rows.len());
    let mut seen = BTreeSet::new();
    for row in rows {
        let (key, rest) = row.split_once('\t')?;
        if key.is_empty() || !seen.insert(key) {
            return None;
        }
        out.push((key, rest));
    }
    Some(out)
}

pub(crate) fn dialog_preset_rows(table: &toml::Table) -> Vec<String> {
    table
        .iter()
        .map(|(key, presets)| {
            let json = serde_json::to_string(&json_of_toml(presets)).unwrap_or_default();
            format!("{key}\t{json}")
        })
        .collect()
}

pub(crate) fn dialog_preset_table(rows: &[String]) -> Option<toml::Table> {
    let pairs = keyed_rows(rows)?;
    let mut presets = toml::Table::new();
    for (key, rest) in pairs {
        let parsed: JsonValue = serde_json::from_str(rest).ok()?;
        let JsonValue::Array(_) = parsed else {
            return None;
        };
        let toml_val = toml_of_json(&parsed)?;
        let round_tripped = serde_json::to_string(&json_of_toml(&toml_val)).ok()?;
        if round_tripped != rest {
            return None;
        }
        presets.insert(key.to_owned(), toml_val);
    }
    Some(presets)
}

fn tag_button_slot(setting: &SettingDefinition) -> Option<usize> {
    if setting.scope != SettingScope::Collection {
        return None;
    }
    let digits = setting.id.strip_prefix(TAG_BUTTON_SLOTS_KEY)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let one_based: usize = digits.parse().ok()?;
    one_based.checked_sub(1)
}

fn tag_button_text(tag: &str, kind: i64, name: &str, icon: &str) -> String {
    let mut text = format!("{{\n\t{tag}\n\t{kind}\n\t{name}");
    if !icon.is_empty() {
        text.push_str("\n\t");
        text.push_str(icon);
    }
    text.push_str("\n}");
    text
}

fn tag_button_table(text: &str) -> toml::Table {
    let mut out = toml::Table::new();
    if let Some(body) = text.strip_prefix("{\n").and_then(|s| s.strip_suffix("\n}")) {
        let entries: Vec<&str> = body.split('\n').collect();
        if (entries.len() == 3 || entries.len() == 4) && entries.iter().all(|e| e.starts_with('\t'))
        {
            let tag = &entries[0][1..];
            let kind_text = &entries[1][1..];
            let name = &entries[2][1..];
            let icon = if entries.len() == 4 {
                &entries[3][1..]
            } else {
                ""
            };
            if !kind_text.is_empty()
                && kind_text.len() < 10
                && kind_text.bytes().all(|b| b.is_ascii_digit())
                && let Ok(kind) = kind_text.parse::<i64>()
                && tag_button_text(tag, kind, name, icon) == text
            {
                out.insert(String::from("tag"), toml::Value::String(tag.to_owned()));
                out.insert(String::from("type"), toml::Value::Integer(kind));
                out.insert(String::from("name"), toml::Value::String(name.to_owned()));
                if !icon.is_empty() {
                    out.insert(String::from("icon"), toml::Value::String(icon.to_owned()));
                }
                return out;
            }
        }
    }
    out.insert(String::from("text"), toml::Value::String(text.to_owned()));
    out
}

fn tag_button_from_table(slot: &toml::Table) -> Option<String> {
    if slot.is_empty() {
        return None;
    }
    if let Some(toml::Value::String(text)) = slot.get("text") {
        return Some(text.clone());
    }
    let tag = slot.get("tag").and_then(|v| v.as_str()).unwrap_or("");
    let kind = slot.get("type").and_then(|v| v.as_integer()).unwrap_or(0);
    let name = slot.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let icon = slot.get("icon").and_then(|v| v.as_str()).unwrap_or("");
    Some(tag_button_text(tag, kind, name, icon))
}

fn first_shortcut(node: &toml::Value) -> Option<&str> {
    match node {
        toml::Value::String(s) => Some(s.as_str()),
        toml::Value::Array(arr) => arr.first().and_then(|v| v.as_str()),
        _ => None,
    }
}

fn hotkey_text(accel: &str) -> String {
    let keys = qt_keys_of_accel(accel);
    if !keys.is_empty() && accel_of_qt_keys(&keys) == accel {
        keys
    } else {
        accel.to_owned()
    }
}

fn accel_of_hotkey_text(text: &str) -> String {
    let accel = accel_of_qt_keys(text);
    if !accel.is_empty() && qt_keys_of_accel(&accel) == text {
        accel
    } else {
        text.to_owned()
    }
}

fn hotkey_label(id: i32) -> String {
    match hotkey_symbol(id) {
        Some(symbol) => symbol.to_owned(),
        None => id.to_string(),
    }
}

fn hotkey_id_of_label(label: &str) -> Option<i32> {
    if !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()) {
        return if label.len() < 10 {
            label.parse::<i32>().ok()
        } else {
            None
        };
    }
    hotkey_id_of(label)
}

fn defaults_of(audio: bool) -> HotkeyMap {
    let mut map = HotkeyMap::new();
    load_default_hotkeys(&mut map, audio);
    map.retain(|key, _| (key.window == HotkeyWindow::Audio) == audio);
    map
}

fn read_hotkey_rows(file: &toml::Table, audio: bool) -> Option<Vec<String>> {
    let mut map = defaults_of(audio);
    let mut any = false;
    for window in HotkeyWindow::ALL {
        if (window == HotkeyWindow::Audio) != audio {
            continue;
        }
        let Some(toml::Value::Table(table)) = file.get(window.toml_table_name()) else {
            continue;
        };
        for (key, node) in table {
            let (Some(id), Some(text)) = (hotkey_id_of_label(key), first_shortcut(node)) else {
                continue;
            };
            any = true;
            let at = HotkeyKey { id, window };
            if text.is_empty() {
                map.remove(&at);
            } else {
                map.insert(
                    at,
                    Hotkey {
                        name: String::new(),
                        accel: accel_of_hotkey_text(text),
                    },
                );
            }
        }
    }
    if !any {
        return None;
    }
    Some(hotkey_lines(&map, audio))
}

fn write_hotkey_rows(file: &mut toml::Table, audio: bool, rows: Option<&[String]>) {
    let mut stored = HotkeyMap::new();
    if let Some(lines) = rows {
        read_hotkey_lines(&mut stored, lines);
    }
    let defaults = defaults_of(audio);
    for window in HotkeyWindow::ALL {
        if (window == HotkeyWindow::Audio) != audio {
            continue;
        }
        let table_name = window.toml_table_name();
        let mut table = toml::Table::new();
        if let Some(toml::Value::Table(old)) = file.get(table_name) {
            for (key, node) in old {
                if hotkey_id_of_label(key).is_none() && node.is_str() {
                    table.insert(key.clone(), node.clone());
                }
            }
        }
        if rows.is_some() {
            let mut changes: BTreeMap<HotkeyKey, String> = BTreeMap::new();
            for (&at, hotkey) in &stored {
                if at.window == window
                    && at.id >= 100
                    && !hotkey.accel.is_empty()
                    && defaults
                        .get(&at)
                        .is_none_or(|def| def.accel != hotkey.accel)
                {
                    changes.insert(at, hotkey_text(&hotkey.accel));
                }
            }
            for (&at, hotkey) in &defaults {
                if at.window == window
                    && !hotkey.accel.is_empty()
                    && stored.get(&at).is_none_or(|cur| cur.accel.is_empty())
                {
                    changes.insert(at, String::new());
                }
            }
            for (at, text) in changes {
                table.insert(hotkey_label(at.id), toml::Value::String(text));
            }
        }
        if table.is_empty() {
            file.remove(table_name);
        } else {
            file.insert(table_name.to_owned(), toml::Value::Table(table));
        }
    }
}

fn is_bare_toml_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn format_toml_key(key: &str) -> String {
    if is_bare_toml_key(key) {
        key.to_owned()
    } else {
        toml::Value::String(key.to_owned()).to_string()
    }
}

fn format_hotkeys_document(file: &toml::Table, version: i64) -> String {
    let mut out = format!("version = {version}\n");
    let mut root = toml::Table::new();
    let mut rest = toml::Table::new();
    for (key, node) in file {
        if key == AUTOMATION_TABLE || WINDOW_TABLES.contains(&key.as_str()) {
            continue;
        }
        if node.is_table() {
            rest.insert(key.clone(), node.clone());
        } else {
            root.insert(key.clone(), node.clone());
        }
    }
    if !root.is_empty()
        && let Ok(body) = toml::to_string_pretty(&root)
    {
        out.push_str(&body);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    for window in WINDOW_TABLES {
        let Some(toml::Value::Table(table)) = file.get(window) else {
            continue;
        };
        out.push_str("\n[");
        out.push_str(window);
        out.push_str("]\n");
        for (key, node) in table {
            out.push_str(&format_toml_key(key));
            out.push_str(" = ");
            out.push_str(&node.to_string());
            if let Some(id) = hotkey_id_of_label(key)
                && let Some(name) = hotkey_name(id)
                && !name.is_empty()
            {
                out.push_str("  # ");
                out.push_str(name);
            }
            out.push('\n');
        }
    }
    if let Some(toml::Value::Table(table)) = file.get(AUTOMATION_TABLE) {
        out.push_str("\n[");
        out.push_str(AUTOMATION_TABLE);
        out.push_str("]\n");
        for (key, node) in table {
            out.push_str(&format_toml_key(key));
            out.push_str(" = ");
            if let Some(entry) = node.as_table() {
                out.push_str("{ ");
                for (idx, (field, value)) in entry.iter().enumerate() {
                    if idx > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format_toml_key(field));
                    out.push_str(" = ");
                    out.push_str(&value.to_string());
                }
                out.push_str(" }\n");
            } else {
                out.push_str(&node.to_string());
                out.push('\n');
            }
        }
    }
    if !rest.is_empty()
        && let Ok(body) = toml::to_string_pretty(&rest)
    {
        out.push('\n');
        out.push_str(&body);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn read_automation_hotkeys(file: &toml::Table) -> Option<Vec<String>> {
    let Some(toml::Value::Table(table)) = file.get(AUTOMATION_TABLE) else {
        return None;
    };
    let mut rows = Vec::with_capacity(table.len());
    for (id, node) in table {
        match node {
            toml::Value::String(shortcut) => {
                rows.push(format!("{id}\t{shortcut}\t\t"));
            }
            toml::Value::Table(entry) => {
                let shortcut = entry
                    .get("shortcut")
                    .or_else(|| entry.get("keys"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let window = entry.get("window").and_then(|v| v.as_str()).unwrap_or("");
                let name = entry
                    .get("name")
                    .or_else(|| entry.get("macro"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let sha256 = entry.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
                if sha256.is_empty() {
                    rows.push(format!("{id}\t{shortcut}\t{window}\t{name}"));
                } else {
                    rows.push(format!("{id}\t{shortcut}\t{window}\t{name}\t{sha256}"));
                }
            }
            _ => {}
        }
    }
    if rows.is_empty() { None } else { Some(rows) }
}

fn write_automation_hotkeys(file: &mut toml::Table, rows: Option<&[String]>) {
    file.remove(AUTOMATION_TABLE);
    let Some(rows) = rows else {
        return;
    };
    let mut table = toml::Table::new();
    for row in rows {
        let mut parts = row.splitn(5, '\t');
        let id = parts.next().unwrap_or("");
        if id.is_empty() {
            continue;
        }
        let shortcut = parts.next().unwrap_or("");
        let window = parts.next().unwrap_or("");
        let name = parts.next().unwrap_or("");
        let sha256 = parts.next().unwrap_or("");
        let mut entry = toml::Table::new();
        entry.insert(
            String::from("shortcut"),
            toml::Value::String(shortcut.to_owned()),
        );
        if !window.is_empty() {
            entry.insert(
                String::from("window"),
                toml::Value::String(window.to_owned()),
            );
        }
        if !name.is_empty() {
            entry.insert(String::from("name"), toml::Value::String(name.to_owned()));
        }
        if !sha256.is_empty() {
            entry.insert(
                String::from("sha256"),
                toml::Value::String(sha256.to_owned()),
            );
        }
        table.insert(id.to_owned(), toml::Value::Table(entry));
    }
    if !table.is_empty() {
        file.insert(String::from(AUTOMATION_TABLE), toml::Value::Table(table));
    }
}

/// Persistent settings storage backed by `settings.toml`, `hotkeys.toml`, and `state.json`.
pub struct FileStorage {
    folder: PathBuf,
    defaults: Defaults,
    settings: toml::Table,
    hotkeys: toml::Table,
    state: JsonMap<String, JsonValue>,
    dirty: [bool; 3],
    changed: [BTreeSet<&'static str>; 3],
    writable: [bool; 3],
    is_read_only: bool,
    settings_unreadable: bool,
    ini_unreadable: bool,
    pending_ini: Option<PathBuf>,
    converted: bool,
    imported_ini_count: usize,
    file_problem: Option<String>,
    problems: Vec<FileProblem>,
    ignored: Vec<String>,
}

impl FileStorage {
    /// Opens the three settings files in `folder`, running one-time TOML schema migrations.
    pub fn open(folder: impl AsRef<Path>) -> Self {
        Self::open_with_defaults(folder, Defaults::default())
    }

    /// Opens the three settings files in `folder` using `defaults` for default omission.
    pub fn open_with_defaults(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        let mut storage = Self::empty(folder, defaults);
        storage.load();
        storage
    }

    /// Reads the settings of `folder` and never changes a file there: one that can't be read keeps
    /// its name, and nothing is saved.
    pub fn read_only(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        let mut storage = Self {
            is_read_only: true,
            ..Self::empty(folder, defaults)
        };
        storage.load();
        storage
    }

    fn empty(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        Self {
            folder: folder.as_ref().to_path_buf(),
            defaults,
            settings: toml::Table::new(),
            hotkeys: toml::Table::new(),
            state: JsonMap::new(),
            dirty: [false; 3],
            changed: [BTreeSet::new(), BTreeSet::new(), BTreeSet::new()],
            writable: [true; 3],
            is_read_only: false,
            settings_unreadable: false,
            ini_unreadable: false,
            pending_ini: None,
            converted: false,
            imported_ini_count: 0,
            file_problem: None,
            problems: Vec::new(),
            ignored: Vec::new(),
        }
    }

    /// True when any of the three settings files or `hikari.ini` exists in `folder`.
    pub fn exists(folder: &Path) -> bool {
        SettingsFile::ALL
            .iter()
            .any(|file| folder.join(file.file_name()).exists())
            || folder.join("hikari.ini").exists()
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn path(&self, file: SettingsFile) -> PathBuf {
        self.folder.join(file.file_name())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.iter().any(|&d| d)
    }

    pub fn converted(&self) -> bool {
        self.converted
    }

    pub(crate) fn imported_ini_count(&self) -> usize {
        self.imported_ini_count
    }

    pub fn file_problem(&self) -> Option<&str> {
        self.file_problem.as_deref()
    }

    pub fn problems(&self) -> &[FileProblem] {
        &self.problems
    }

    pub fn ignored(&self) -> &[String] {
        &self.ignored
    }

    pub fn hotkey_overrides(&self) -> Vec<HotkeyOverride> {
        let mut out = Vec::new();
        for window in WINDOW_TABLES {
            let Some(toml::Value::Table(table)) = self.hotkeys.get(window) else {
                continue;
            };
            for (action, node) in table {
                if let Some(shortcut) = first_shortcut(node) {
                    out.push(HotkeyOverride {
                        window: window.to_owned(),
                        action: action.clone(),
                        shortcut: shortcut.to_owned(),
                    });
                }
            }
        }
        out
    }

    pub fn set_hotkey_override(&mut self, window: &str, action: &str, shortcut: &str) {
        if !WINDOW_TABLES.contains(&window) || action.is_empty() {
            return;
        }
        let entry = self
            .hotkeys
            .entry(window.to_owned())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if !entry.is_table() {
            *entry = toml::Value::Table(toml::Table::new());
        }
        if let Some(table) = entry.as_table_mut() {
            table.insert(action.to_owned(), toml::Value::String(shortcut.to_owned()));
            self.dirty[SettingsFile::Hotkeys.index()] = true;
        }
    }

    pub fn remove_hotkey_override(&mut self, window: &str, action: &str) {
        if let Some(toml::Value::Table(table)) = self.hotkeys.get_mut(window)
            && table.remove(action).is_some()
        {
            if table.is_empty() {
                self.hotkeys.remove(window);
            }
            self.dirty[SettingsFile::Hotkeys.index()] = true;
        }
    }

    pub fn automation_hotkeys(&self) -> Vec<AutomationHotkey> {
        let Some(toml::Value::Table(table)) = self.hotkeys.get(AUTOMATION_TABLE) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(table.len());
        for (id, node) in table {
            match node {
                toml::Value::String(shortcut) => out.push(AutomationHotkey {
                    id: id.clone(),
                    shortcut: shortcut.clone(),
                    window: String::new(),
                    name: String::new(),
                    script_sha256: String::new(),
                }),
                toml::Value::Table(entry) => out.push(AutomationHotkey {
                    id: id.clone(),
                    shortcut: entry
                        .get("shortcut")
                        .or_else(|| entry.get("keys"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    window: entry
                        .get("window")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    name: entry
                        .get("name")
                        .or_else(|| entry.get("macro"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    script_sha256: entry
                        .get("sha256")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                }),
                _ => {}
            }
        }
        out
    }

    pub fn set_automation_hotkeys(&mut self, macros: &[AutomationHotkey]) {
        let rows: Vec<String> = macros
            .iter()
            .map(|m| {
                if m.script_sha256.is_empty() {
                    format!("{}\t{}\t{}\t{}", m.id, m.shortcut, m.window, m.name)
                } else {
                    format!(
                        "{}\t{}\t{}\t{}\t{}",
                        m.id, m.shortcut, m.window, m.name, m.script_sha256
                    )
                }
            })
            .collect();
        write_automation_hotkeys(
            &mut self.hotkeys,
            if rows.is_empty() { None } else { Some(&rows) },
        );
        self.dirty[SettingsFile::Hotkeys.index()] = true;
    }

    /// Snapshots all stored values into a [`MemoryStorage`].
    pub fn to_memory_storage(&self) -> MemoryStorage {
        let mut mem = MemoryStorage::default();
        for setting in SETTING_DEFINITIONS {
            if setting.disposition == SettingDisposition::Excluded {
                continue;
            }
            if let Some(value) = self.read(setting) {
                mem.write(setting, value);
            }
        }
        mem
    }

    fn load(&mut self) {
        for file in SettingsFile::ALL {
            let path = self.path(file);
            let parse = |text: &str| {
                match file {
                    SettingsFile::Settings => {
                        self.settings = parse_toml_document(text, FORMAT_VERSION)?;
                    }
                    SettingsFile::Hotkeys => {
                        self.hotkeys = parse_toml_document(text, FORMAT_VERSION)?;
                    }
                    SettingsFile::State => {
                        self.state = parse_state_document(text, FORMAT_VERSION)?;
                    }
                }
                Ok(())
            };
            let loaded = match self.is_read_only {
                true => load_owned_file_in_place(&path, parse),
                false => load_owned_file(&path, parse),
            };
            if loaded.state == FileState::Broken
                && let Some(problem) = loaded.problem
            {
                if problem.kept_as.is_none() {
                    self.writable[file.index()] = false;
                }
                self.problems.push(problem);
            }
        }
        let settings_path = self.path(SettingsFile::Settings);
        let ini_path = self.folder.join("hikari.ini");
        if !settings_path.exists() && fs::symlink_metadata(&ini_path).is_ok() {
            match read_owned_file(&ini_path) {
                Some(ini_text) => {
                    self.imported_ini_count =
                        apply_ini_into_storage(&ini_text, self.defaults, self);
                    self.pending_ini = Some(ini_path);
                    self.mark_all_dirty();
                    let _ = self.flush();
                }
                None => {
                    self.ini_unreadable = true;
                    self.problems.push(FileProblem {
                        file: ini_path,
                        kept_as: None,
                        failure: ParseFailure {
                            line: 0,
                            column: 0,
                            message: String::from("It could not be read."),
                        },
                    });
                }
            }
        }
        self.apply_toml_migrations();
        for window in WINDOW_TABLES {
            if let Some(toml::Value::Table(table)) = self.hotkeys.get(window) {
                for (key, node) in table {
                    if let toml::Value::Array(arr) = node
                        && arr.len() > 1
                    {
                        self.ignored
                            .push(format!("{window}.{key}: only the first shortcut is used"));
                    }
                }
            }
        }
    }

    fn apply_toml_migrations(&mut self) {
        for &id in RETIRED_SETTINGS {
            if toml_erase(&mut self.settings, id) {
                self.dirty[SettingsFile::Settings.index()] = true;
            }
            if json_node(&self.state, id).is_some() {
                json_put(&mut self.state, id, None);
                self.dirty[SettingsFile::State.index()] = true;
            }
        }
        for renamed in RENAMED_SETTINGS {
            if let Some(value) = toml_node(&self.settings, renamed.from).cloned() {
                if toml_node(&self.settings, renamed.to).is_none() {
                    toml_put_value(&mut self.settings, renamed.to, value);
                }
                toml_erase(&mut self.settings, renamed.from);
                self.dirty[SettingsFile::Settings.index()] = true;
            }
        }
        for folded in FOLDED_SETTINGS {
            if let Some(node) = toml_node(&self.settings, folded.from).cloned() {
                if let Some(val) = setting_from_toml(&node)
                    && let SettingValue::Text(text) = convert(&val, SettingType::String)
                    && let Some(target) = find_setting(folded.to)
                {
                    let current = match self.read(target) {
                        Some(SettingValue::List(list)) => list,
                        _ => Vec::new(),
                    };
                    let updated = fold_into(current, folded, &text);
                    self.put(target, &SettingValue::List(updated));
                }
                toml_erase(&mut self.settings, folded.from);
                self.dirty[SettingsFile::Settings.index()] = true;
            }
        }
        if let Some(hide_node) = toml_node(&self.settings, RETIRED_HIDE_TAGS_SETTING).cloned() {
            if toml_node(&self.settings, GRID_TAGS_MODE_SETTING).is_none() {
                let hide = hide_node.as_bool().unwrap_or(false);
                let swap =
                    toml_node(&self.settings, "grid.tagsSwapCharacter").and_then(|v| v.as_str());
                let mode = grid_tags_mode_of_hide_tags(hide, swap);
                if mode != GridTagsMode::Show {
                    toml_put_value(
                        &mut self.settings,
                        GRID_TAGS_MODE_SETTING,
                        toml::Value::Integer(mode as i64),
                    );
                }
            }
            toml_erase(&mut self.settings, RETIRED_HIDE_TAGS_SETTING);
            self.dirty[SettingsFile::Settings.index()] = true;
        }
        if let Some(toml::Value::Table(star_prompt)) = self.settings.remove("starPrompt") {
            for (key, node) in star_prompt {
                let id = format!("starPrompt.{key}");
                if json_node(&self.state, &id).is_none()
                    && let Some(val) = setting_from_toml(&node)
                {
                    json_put(&mut self.state, &id, Some(json_from_setting(&val)));
                }
            }
            self.dirty[SettingsFile::Settings.index()] = true;
            self.dirty[SettingsFile::State.index()] = true;
        }
    }

    /// Re-reads `settings.toml` after external edits, keeping uncommitted changes.
    pub fn reload_settings(&mut self) -> Reloaded {
        let Some(bytes) = read_owned_file(&self.path(SettingsFile::Settings)) else {
            return Reloaded::default();
        };
        let parsed = match parse_toml_document(&bytes, FORMAT_VERSION) {
            Ok(table) => table,
            Err(failure) => {
                self.settings_unreadable = true;
                self.file_problem = Some(failure.message.clone());
                return Reloaded {
                    changed: Vec::new(),
                    failure: Some(failure),
                };
            }
        };
        let before: Vec<(&'static SettingDefinition, Option<SettingValue>)> = SETTING_DEFINITIONS
            .iter()
            .filter(|s| {
                s.disposition != SettingDisposition::Excluded
                    && file_of(s) == SettingsFile::Settings
            })
            .map(|s| (s, self.read(s)))
            .collect();
        let pending: Vec<(&'static SettingDefinition, Option<SettingValue>)> = self.changed
            [SettingsFile::Settings.index()]
        .iter()
        .filter_map(|id| find_setting(id).map(|s| (s, self.read(s))))
        .collect();

        self.settings = parsed;
        for (setting, value) in pending {
            match value {
                Some(v) => self.put(setting, &v),
                None => self.erase(setting),
            }
        }
        self.settings_unreadable = false;
        self.file_problem = None;
        let changed = before
            .into_iter()
            .filter_map(|(setting, prev)| (self.read(setting) != prev).then_some(setting.id))
            .collect();
        Reloaded {
            changed,
            failure: None,
        }
    }

    /// Flushes every dirty file atomically to disk, merging concurrent on-disk edits.
    pub fn flush(&mut self) -> bool {
        self.flush_with_permissions(None)
    }

    pub(crate) fn flush_with_permissions(&mut self, permissions_of: Option<&Path>) -> bool {
        if self.ini_unreadable || self.is_read_only {
            return false;
        }
        let Ok(Some(_lock)) = FolderLock::try_lock(&self.folder) else {
            return false;
        };
        if let Some(ini_path) = self.pending_ini.clone() {
            for file in SettingsFile::ALL {
                let path = self.path(file);
                if let Ok(meta) = fs::symlink_metadata(&path)
                    && !meta.is_file()
                {
                    return false;
                }
                self.writable[file.index()] = true;
            }
            let perm_src = permissions_of.or(Some(ini_path.as_path()));
            let mut created = Vec::new();
            for file in [
                SettingsFile::Hotkeys,
                SettingsFile::State,
                SettingsFile::Settings,
            ] {
                let path = self.path(file);
                let existed = path.exists();
                if !self.write_file(file, perm_src) {
                    for p in created {
                        let _ = fs::remove_file(p);
                    }
                    self.mark_all_dirty();
                    return false;
                }
                if !existed {
                    created.push(path);
                }
            }
            let old = with_suffix(&ini_path, ".old");
            if old.exists() {
                let _ = fs::remove_file(&old);
            }
            if fs::rename(&ini_path, &old).is_err() {
                self.mark_all_dirty();
                return false;
            }
            self.pending_ini = None;
            self.converted = true;
            return true;
        }

        let mut all_ok = true;
        for file in [
            SettingsFile::Hotkeys,
            SettingsFile::State,
            SettingsFile::Settings,
        ] {
            if self.dirty[file.index()] {
                if !self.writable[file.index()] {
                    let path = self.path(file);
                    let unblocked = match fs::symlink_metadata(&path) {
                        Ok(meta) => meta.is_file(),
                        Err(_) => true,
                    };
                    if unblocked {
                        self.writable[file.index()] = true;
                    }
                }
                all_ok = self.write_file(file, permissions_of) && all_ok;
            }
        }
        all_ok
    }

    pub(crate) fn mark_all_dirty(&mut self) {
        self.dirty = [true; 3];
    }

    fn merge_from_disk(&mut self, file: SettingsFile) {
        let idx = file.index();
        if self.changed[idx].is_empty() {
            return;
        }
        let Some(bytes) = read_owned_file(&self.path(file)) else {
            return;
        };
        let ours: Vec<(&'static SettingDefinition, Option<SettingValue>)> = self.changed[idx]
            .iter()
            .filter_map(|id| find_setting(id).map(|s| (s, self.read(s))))
            .collect();
        match file {
            SettingsFile::State => {
                let Ok(state) = parse_state_document(&bytes, FORMAT_VERSION) else {
                    return;
                };
                self.state = state;
            }
            SettingsFile::Settings => {
                let Ok(table) = parse_toml_document(&bytes, FORMAT_VERSION) else {
                    return;
                };
                self.settings = table;
            }
            SettingsFile::Hotkeys => {
                let Ok(table) = parse_toml_document(&bytes, FORMAT_VERSION) else {
                    return;
                };
                self.hotkeys = table;
            }
        }
        for (setting, value) in ours {
            match value {
                Some(v) => self.put(setting, &v),
                None => self.erase(setting),
            }
        }
    }

    fn write_file(&mut self, file: SettingsFile, permissions_of: Option<&Path>) -> bool {
        let idx = file.index();
        if !self.writable[idx] || (file == SettingsFile::Settings && self.settings_unreadable) {
            return false;
        }
        self.merge_from_disk(file);
        let text = match file {
            SettingsFile::Settings => format_toml_document(&self.settings, FORMAT_VERSION),
            SettingsFile::Hotkeys => format_hotkeys_document(&self.hotkeys, FORMAT_VERSION),
            SettingsFile::State => format_state_document(&self.state, FORMAT_VERSION),
        };
        if write_file_atomically(&self.path(file), text.as_bytes(), permissions_of).is_err() {
            return false;
        }
        self.dirty[idx] = false;
        self.changed[idx].clear();
        true
    }

    fn put(&mut self, setting: &SettingDefinition, value: &SettingValue) {
        match file_of(setting) {
            SettingsFile::Hotkeys => {
                let rows = match value {
                    SettingValue::List(list) => Some(list.as_slice()),
                    _ => None,
                };
                if setting.id == AUTOMATION_HOTKEYS_SETTING {
                    write_automation_hotkeys(&mut self.hotkeys, rows);
                } else {
                    write_hotkey_rows(&mut self.hotkeys, setting.id == AUDIO_HOTKEYS_SETTING, rows);
                }
            }
            SettingsFile::State => {
                let mut node = json_from_setting(value);
                if let SettingValue::List(list) = value {
                    if matches!(
                        setting.id,
                        "workspace.dialogGeometry"
                            | "workspace.pickerFolders"
                            | "workspace.saveTiers"
                    ) && let Some(rows) = keyed_rows(list)
                    {
                        let mut object = JsonMap::new();
                        for (key, rest) in rows {
                            let entry = if setting.id == "workspace.dialogGeometry" {
                                let nums: Vec<i64> = rest
                                    .split(',')
                                    .filter_map(|p| {
                                        let n = p.parse::<i64>().ok()?;
                                        (n.to_string() == p).then_some(n)
                                    })
                                    .collect();
                                if nums.len() == 4 && rest.matches(',').count() == 3 {
                                    JsonValue::Array(
                                        nums.into_iter().map(JsonValue::from).collect(),
                                    )
                                } else {
                                    JsonValue::String(rest.to_owned())
                                }
                            } else {
                                JsonValue::String(rest.to_owned())
                            };
                            object.insert(key.to_owned(), entry);
                        }
                        node = JsonValue::Object(object);
                    } else if setting.id == "automation.dialogAnswers" {
                        let mut answers = Vec::with_capacity(list.len());
                        for row in list {
                            let structured = row.split_once('\t').and_then(|(key, rest)| {
                                let JsonValue::Object(mut obj) =
                                    serde_json::from_str::<JsonValue>(rest).ok()?
                                else {
                                    return None;
                                };
                                if obj.contains_key("key") {
                                    return None;
                                }
                                let compact = serde_json::to_string(&obj).ok()?;
                                if compact != rest {
                                    return None;
                                }
                                obj.insert(String::from("key"), JsonValue::String(key.to_owned()));
                                Some(JsonValue::Object(obj))
                            });
                            answers
                                .push(structured.unwrap_or_else(|| JsonValue::String(row.clone())));
                        }
                        node = JsonValue::Array(answers);
                    }
                }
                json_put(&mut self.state, setting.id, Some(node));
            }
            SettingsFile::Settings => {
                if let Some(slot) = tag_button_slot(setting) {
                    let SettingValue::Text(text) = value else {
                        return;
                    };
                    let editor = self
                        .settings
                        .entry(String::from("editor"))
                        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
                    if !editor.is_table() {
                        *editor = toml::Value::Table(toml::Table::new());
                    }
                    let editor_tbl = editor.as_table_mut().expect("editor table");
                    let slots = editor_tbl
                        .entry(String::from("tagButton"))
                        .or_insert_with(|| toml::Value::Array(Vec::new()));
                    if !slots.is_array() {
                        *slots = toml::Value::Array(Vec::new());
                    }
                    let array = slots.as_array_mut().expect("tagButton array");
                    while array.len() <= slot {
                        array.push(toml::Value::Table(toml::Table::new()));
                    }
                    array[slot] = toml::Value::Table(tag_button_table(text));
                    return;
                }
                if setting.id == "automation.dialogPresets"
                    && let SettingValue::List(list) = value
                    && let Some(presets) = dialog_preset_table(list)
                {
                    toml_put_value(&mut self.settings, setting.id, toml::Value::Table(presets));
                    return;
                }
                toml_put_value(&mut self.settings, setting.id, toml_from_setting(value));
            }
        }
    }

    fn erase(&mut self, setting: &SettingDefinition) {
        match file_of(setting) {
            SettingsFile::Hotkeys => {
                if setting.id == AUTOMATION_HOTKEYS_SETTING {
                    write_automation_hotkeys(&mut self.hotkeys, None);
                } else {
                    write_hotkey_rows(&mut self.hotkeys, setting.id == AUDIO_HOTKEYS_SETTING, None);
                }
            }
            SettingsFile::State => {
                json_put(&mut self.state, setting.id, None);
            }
            SettingsFile::Settings => {
                if let Some(slot) = tag_button_slot(setting) {
                    if let Some(toml::Value::Table(editor)) = self.settings.get_mut("editor")
                        && let Some(toml::Value::Array(array)) = editor.get_mut("tagButton")
                        && slot < array.len()
                    {
                        array[slot] = toml::Value::Table(toml::Table::new());
                        while array
                            .last()
                            .and_then(|v| v.as_table())
                            .is_some_and(|t| t.is_empty())
                        {
                            array.pop();
                        }
                        if array.is_empty() {
                            editor.remove("tagButton");
                        }
                        if editor.is_empty() {
                            self.settings.remove("editor");
                        }
                    }
                    return;
                }
                toml_erase(&mut self.settings, setting.id);
            }
        }
    }
}

impl SettingsStorage for FileStorage {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        let raw = match file_of(setting) {
            SettingsFile::Hotkeys => {
                let rows = if setting.id == AUTOMATION_HOTKEYS_SETTING {
                    read_automation_hotkeys(&self.hotkeys)
                } else {
                    read_hotkey_rows(&self.hotkeys, setting.id == AUDIO_HOTKEYS_SETTING)
                };
                rows.map(SettingValue::List)
            }
            SettingsFile::State => {
                let node = json_node(&self.state, setting.id)?;
                if matches!(
                    setting.id,
                    "workspace.dialogGeometry" | "workspace.pickerFolders" | "workspace.saveTiers"
                ) && let JsonValue::Object(obj) = node
                {
                    let mut rows = Vec::with_capacity(obj.len());
                    for (k, v) in obj {
                        let rest = match v {
                            JsonValue::String(s) => s.clone(),
                            JsonValue::Array(arr) => arr
                                .iter()
                                .filter_map(|n| n.as_i64().map(|i| i.to_string()))
                                .collect::<Vec<_>>()
                                .join(","),
                            _ => String::new(),
                        };
                        rows.push(format!("{k}\t{rest}"));
                    }
                    Some(SettingValue::List(rows))
                } else if setting.id == "automation.dialogAnswers"
                    && let JsonValue::Array(arr) = node
                {
                    let mut rows = Vec::with_capacity(arr.len());
                    for entry in arr {
                        match entry {
                            JsonValue::String(s) => rows.push(s.clone()),
                            JsonValue::Object(obj) => {
                                let mut copy = obj.clone();
                                let key = copy
                                    .remove("key")
                                    .and_then(|v| v.as_str().map(str::to_owned))
                                    .unwrap_or_default();
                                let compact = serde_json::to_string(&copy).unwrap_or_default();
                                rows.push(format!("{key}\t{compact}"));
                            }
                            _ => {}
                        }
                    }
                    Some(SettingValue::List(rows))
                } else {
                    setting_from_json(node)
                }
            }
            SettingsFile::Settings => {
                if let Some(slot) = tag_button_slot(setting) {
                    let array = toml_node(&self.settings, TAG_BUTTON_SLOTS_KEY)?.as_array()?;
                    let table = array.get(slot)?.as_table()?;
                    return tag_button_from_table(table)
                        .map(|t| convert(&SettingValue::Text(t), setting.setting_type));
                }
                let node = toml_node(&self.settings, setting.id)?;
                if setting.id == "automation.dialogPresets"
                    && let toml::Value::Table(tbl) = node
                {
                    Some(SettingValue::List(dialog_preset_rows(tbl)))
                } else {
                    setting_from_toml(node)
                }
            }
        }?;
        Some(convert(&raw, setting.setting_type))
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        let typed = convert(&value, setting.setting_type);
        if self.read(setting).as_ref() == Some(&typed) {
            return;
        }
        let file = file_of(setting);
        if typed == self.defaults.value(setting) && file != SettingsFile::Hotkeys {
            self.remove(setting);
            return;
        }
        self.put(setting, &typed);
        self.changed[file.index()].insert(setting.id);
        self.dirty[file.index()] = true;
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        if self.read(setting).is_none() {
            return;
        }
        self.erase(setting);
        let file = file_of(setting);
        self.changed[file.index()].insert(setting.id);
        self.dirty[file.index()] = true;
    }
}

/// Parses a `project.toml` file into a [`MemoryStorage`] suitable for [`Hub::open_window`] or
/// [`LayeredStorage::set_project`](crate::LayeredStorage::set_project).
pub fn load_project_toml(text: &str) -> Result<MemoryStorage, ParseFailure> {
    let table = parse_toml_document(text, FORMAT_VERSION)?;
    let mut mem = MemoryStorage::default();
    for setting in SETTING_DEFINITIONS {
        if setting.disposition == SettingDisposition::Excluded || !setting.projectable() {
            continue;
        }
        if let Some(node) = toml_node(&table, setting.id)
            && let Some(value) = setting_from_toml(node)
        {
            mem.write(setting, convert(&value, setting.setting_type));
        }
    }
    Ok(mem)
}

/// Reads and parses a `project.toml` file from disk.
pub fn load_project_file(path: &Path) -> Result<MemoryStorage, FileProblem> {
    let text = read_owned_file(path).ok_or_else(|| FileProblem {
        file: path.to_path_buf(),
        kept_as: None,
        failure: ParseFailure {
            line: 0,
            column: 0,
            message: String::from("It could not be read."),
        },
    })?;
    load_project_toml(&text).map_err(|failure| FileProblem {
        file: path.to_path_buf(),
        kept_as: None,
        failure,
    })
}

/// Persistent settings store combining [`FileStorage`] with [`Hub`] change dispatch.
pub struct FileStore {
    files: FileStorage,
    hub: Hub,
    first_start: bool,
}

impl FileStore {
    pub fn open(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        let first_start = !FileStorage::exists(folder.as_ref());
        Self::of(
            FileStorage::open_with_defaults(folder, defaults),
            defaults,
            first_start,
        )
    }

    /// See [`FileStorage::read_only`].
    pub fn read_only(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        Self::of(FileStorage::read_only(folder, defaults), defaults, false)
    }

    fn of(files: FileStorage, defaults: Defaults, first_start: bool) -> Self {
        let mut hub = Hub::new(defaults);
        hub.reload(files.to_memory_storage());
        Self {
            files,
            hub,
            first_start,
        }
    }

    /// Whether the folder had no settings file when it was opened.
    pub fn first_start(&self) -> bool {
        self.first_start
    }

    pub fn files(&self) -> &FileStorage {
        &self.files
    }

    pub fn files_mut(&mut self) -> &mut FileStorage {
        &mut self.files
    }

    pub fn hub(&self) -> &Hub {
        &self.hub
    }

    pub fn hub_mut(&mut self) -> &mut Hub {
        &mut self.hub
    }

    pub fn bind(
        &mut self,
        setting: &'static SettingDefinition,
        window: WindowId,
        apply: impl FnMut(&SettingValue) + 'static,
    ) -> BindingId {
        self.hub.bind(setting, window, apply)
    }

    pub fn unbind(&mut self, binding: BindingId) {
        self.hub.unbind(binding);
    }

    pub fn open_window(&mut self, window: WindowId, project: Option<MemoryStorage>, trusted: bool) {
        self.hub.open_window(window, project, trusted);
    }

    pub fn close_window(&mut self, window: WindowId) {
        self.hub.close_window(window);
    }

    pub fn set_project(&mut self, window: WindowId, project: Option<MemoryStorage>) {
        self.hub.set_project(window, project);
    }

    pub fn set_trusted(&mut self, window: WindowId, trusted: bool) {
        self.hub.set_trusted(window, trusted);
    }

    pub fn value(&self, id: &str, window: WindowId) -> SettingValue {
        self.hub.value_by_id(id, window)
    }

    pub fn boolean(&self, id: &str, window: WindowId) -> bool {
        self.hub.boolean(id, window)
    }

    pub fn integer(&self, id: &str, window: WindowId) -> i64 {
        self.hub.integer(id, window)
    }

    pub fn text(&self, id: &str, window: WindowId) -> String {
        self.hub.text(id, window)
    }

    pub fn list(&self, id: &str, window: WindowId) -> Vec<String> {
        self.hub.list(id, window)
    }

    pub fn set(&mut self, id: &str, value: impl Into<SettingValue>) -> Result<(), SetError> {
        let value = value.into();
        self.hub.set(id, value.clone())?;
        if let Some(setting) = find_setting(id) {
            let converted = convert(&value, setting.setting_type);
            if converted == self.hub.defaults().value(setting) {
                self.files.remove(setting);
            } else {
                self.files.write(setting, converted);
            }
        }
        Ok(())
    }

    pub fn reset(&mut self, id: &str) {
        self.hub.reset(id);
        if let Some(setting) = find_setting(id) {
            self.files.remove(setting);
        }
    }

    pub fn reset_all(&mut self) {
        for setting in SETTING_DEFINITIONS {
            if setting.disposition != SettingDisposition::Excluded {
                self.files.remove(setting);
            }
        }
        self.hub.reset_all();
    }

    pub fn reload_settings(&mut self) -> Reloaded {
        let reloaded = self.files.reload_settings();
        if reloaded.failure.is_none() && !reloaded.changed.is_empty() {
            self.hub.reload(self.files.to_memory_storage());
        }
        reloaded
    }

    pub fn flush(&mut self) -> bool {
        self.files.flush()
    }

    pub fn is_dirty(&self) -> bool {
        self.files.is_dirty()
    }

    pub fn problems(&self) -> &[FileProblem] {
        self.files.problems()
    }

    pub fn ignored(&self) -> &[String] {
        self.files.ignored()
    }
}

fn canonical_folder_key(folder: &Path) -> PathBuf {
    fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

fn shared_registry() -> &'static Mutex<HashMap<PathBuf, Weak<Mutex<FileStorage>>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<FileStorage>>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Process-wide shared handle to a folder's [`FileStorage`], keyed by canonical folder path.
#[derive(Clone)]
pub struct SharedFileStorage {
    inner: Arc<Mutex<FileStorage>>,
}

impl SharedFileStorage {
    pub fn open(folder: impl AsRef<Path>) -> Self {
        Self::open_with_defaults(folder, Defaults::default())
    }

    pub fn open_with_defaults(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        let folder = folder.as_ref();
        let key = canonical_folder_key(folder);
        {
            let mut reg = shared_registry().lock().unwrap_or_else(|e| e.into_inner());
            reg.retain(|_, weak| weak.strong_count() > 0);
            if let Some(existing) = reg.get(&key).and_then(Weak::upgrade) {
                return Self { inner: existing };
            }
        }
        let opened = Arc::new(Mutex::new(FileStorage::open_with_defaults(
            folder, defaults,
        )));
        let mut reg = shared_registry().lock().unwrap_or_else(|e| e.into_inner());
        reg.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = reg.get(&key).and_then(Weak::upgrade) {
            return Self { inner: existing };
        }
        reg.insert(key, Arc::downgrade(&opened));
        Self { inner: opened }
    }

    pub fn read_value(&self, id: &str) -> SettingValue {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(def) = find_setting(id) else {
            return SettingValue::Text(String::new());
        };
        guard.read(def).unwrap_or_else(|| guard.defaults.value(def))
    }

    pub fn integer(&self, id: &str) -> i64 {
        match self.read_value(id) {
            SettingValue::Int(n) => n,
            other => match convert(&other, SettingType::Int) {
                SettingValue::Int(n) => n,
                _ => 0,
            },
        }
    }

    pub fn set(&self, id: &str, value: impl Into<SettingValue>) -> Result<(), SetError> {
        let Some(def) = find_setting(id) else {
            return Err(SetError::NotFound);
        };
        if def.disposition == SettingDisposition::Excluded {
            return Err(SetError::Excluded);
        }
        let converted = convert(&value.into(), def.setting_type);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if converted == guard.defaults.value(def) {
            guard.remove(def);
        } else {
            guard.write(def, converted);
        }
        Ok(())
    }

    pub fn flush(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).flush()
    }

    pub fn reload_settings(&self) -> Reloaded {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reload_settings()
    }

    pub fn converted(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .converted()
    }

    pub fn file_problem(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .file_problem()
            .map(str::to_owned)
    }

    pub fn problems(&self) -> Vec<FileProblem> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .problems()
            .to_vec()
    }
}

impl SettingsStorage for SharedFileStorage {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .read(setting)
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(setting, value);
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(setting);
    }
}
