use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use hikari_settings::{
    AutomationHotkey, Defaults, FileStorage, NEVER_SYNC, SETTING_DEFINITIONS, SettingType,
    SettingValue, SettingsFile, SettingsStorage as _, find_setting, write_file_atomically,
};
use hikari_subtitle::{Colour, StyleValues, decode_style, style_raw_fields};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value, json};

use crate::error::AccountError;
use crate::sync::workflows::{
    AI_WORKFLOWS_PRESET_CATEGORY, MAX_WORKFLOW_SYNC_BYTES, MAX_WORKFLOW_TEMPLATES,
    sanitize_workflow_template_value, workflow_slug_from_sync_name,
};
use crate::sync::{MAX_PRESET_BYTES, SyncKind, SyncKindId, SyncPayload};

const SAVED_LAYOUTS_FILE: &str = "layouts.json";
const SAVED_LAYOUTS_SCHEMA: i64 = 1;
const SNIPPETS_FILE: &str = "snippets.toml";
const NODE_EFFECTS_DIR: &str = "node-effects";
const PRESETS_DIR: &str = "presets";
const CATALOGS_DIR: &str = "catalogs";
const MAX_LAYOUT_NAME_CHARS: usize = 64;
const VALID_HOTKEY_WINDOWS: [&str; 6] = ["global", "grid", "editor", "video", "audio", "nodeGraph"];

/// Constructs all 6 Stream (c) sync adapters rooted at `user_root` (`UserFolder::root()`).
pub fn default_sync_kinds(user_root: PathBuf) -> Vec<Arc<dyn SyncKind>> {
    vec![
        Arc::new(SettingsSyncKind::new(user_root.clone())),
        Arc::new(ShortcutsSyncKind::new(user_root.clone())),
        Arc::new(LayoutsSyncKind::new(user_root.clone())),
        Arc::new(SnippetsAndNodesSyncKind::new(user_root.clone())),
        Arc::new(PresetsSyncKind::new(user_root.clone())),
        Arc::new(StyleCataloguesSyncKind::new(user_root)),
    ]
}

/// Syncs `settings.toml` keys permitted by [`hikari_settings::SettingDefinition::syncable`].
pub struct SettingsSyncKind {
    user_root: PathBuf,
}

impl SettingsSyncKind {
    pub fn new(user_root: PathBuf) -> Self {
        Self { user_root }
    }
}

impl SyncKind for SettingsSyncKind {
    fn kind_id(&self) -> SyncKindId {
        SyncKindId::Settings
    }

    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
        let storage = read_settings_files(&self.user_root)?;
        let mut out = BTreeMap::new();
        for def in SETTING_DEFINITIONS {
            if !def.syncable() {
                continue;
            }
            if let Some(value) = storage.read(def) {
                out.insert(def.id.to_owned(), setting_value_to_json(&value));
            }
        }
        Ok(out)
    }

    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        let mut entries = BTreeMap::new();
        for (key, entry) in &payload.entries {
            if let Some(def) = find_setting(key) {
                if !def.syncable() {
                    continue;
                }
                if entry.deleted || json_to_setting_value(&entry.value, def.setting_type).is_some()
                {
                    entries.insert(key.clone(), entry.clone());
                }
            } else if is_valid_unknown_setting_id(key) {
                entries.insert(key.clone(), entry.clone());
            }
        }
        SyncPayload::new(entries)
    }

    fn preserves_unknown_base_key(&self, key: &str) -> bool {
        find_setting(key).is_none() && is_valid_unknown_setting_id(key)
    }

    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
        fs::create_dir_all(&self.user_root).map_err(io_err)?;
        read_settings_files(&self.user_root)?;
        let mut storage = FileStorage::open(&self.user_root);
        let sanitized = self.sanitize_remote(payload);

        let mut synced_active = BTreeSet::new();
        for (key, entry) in &sanitized.entries {
            let Some(def) = find_setting(key) else {
                continue;
            };
            if entry.deleted {
                storage.remove(def);
                continue;
            }
            if let Some(value) = json_to_setting_value(&entry.value, def.setting_type) {
                storage.write(def, value);
                synced_active.insert(def.id);
            }
        }
        for def in SETTING_DEFINITIONS {
            if def.syncable() && !synced_active.contains(def.id) && storage.read(def).is_some() {
                storage.remove(def);
            }
        }
        if storage.is_dirty() && !storage.flush() {
            return Err(AccountError::LocalStorage(
                "failed to flush settings.toml".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Syncs `hotkeys.toml` window overrides and `[automation]` shortcuts.
pub struct ShortcutsSyncKind {
    user_root: PathBuf,
}

impl ShortcutsSyncKind {
    pub fn new(user_root: PathBuf) -> Self {
        Self { user_root }
    }
}

impl SyncKind for ShortcutsSyncKind {
    fn kind_id(&self) -> SyncKindId {
        SyncKindId::Shortcuts
    }

    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
        let storage = read_settings_files(&self.user_root)?;
        let mut out = BTreeMap::new();
        for ov in storage.hotkey_overrides() {
            let key = format!("{}:{}", ov.window, ov.action);
            out.insert(
                key,
                json!({
                    "shortcut": ov.shortcut,
                    "window": ov.window,
                }),
            );
        }
        for auto in storage.automation_hotkeys() {
            let mut obj = JsonMap::new();
            obj.insert("shortcut".to_owned(), Value::String(auto.shortcut));
            obj.insert("window".to_owned(), Value::String(auto.window));
            if !auto.name.is_empty() {
                obj.insert("name".to_owned(), Value::String(auto.name));
            }
            if !auto.script_sha256.is_empty() {
                obj.insert(
                    "script_sha256".to_owned(),
                    Value::String(auto.script_sha256),
                );
            }
            out.insert(format!("automation:{}", auto.id), Value::Object(obj));
        }
        Ok(out)
    }

    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        let mut entries = BTreeMap::new();
        for (key, entry) in &payload.entries {
            let Some((prefix, rest)) = key.split_once(':') else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            if prefix != "automation" && !VALID_HOTKEY_WINDOWS.contains(&prefix) {
                continue;
            }
            if entry.deleted
                || entry
                    .value
                    .get("shortcut")
                    .and_then(Value::as_str)
                    .is_some()
            {
                entries.insert(key.clone(), entry.clone());
            }
        }
        SyncPayload::new(entries)
    }

    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
        fs::create_dir_all(&self.user_root).map_err(io_err)?;
        read_settings_files(&self.user_root)?;
        let mut storage = FileStorage::open(&self.user_root);
        let sanitized = self.sanitize_remote(payload);

        let existing_overrides = storage.hotkey_overrides();
        let mut desired_overrides = BTreeMap::new();
        let mut desired_automation = Vec::new();

        for (key, entry) in &sanitized.entries {
            if entry.deleted {
                continue;
            }
            let Some((prefix, rest)) = key.split_once(':') else {
                continue;
            };
            let Some(shortcut) = entry.value.get("shortcut").and_then(Value::as_str) else {
                continue;
            };
            if prefix == "automation" {
                desired_automation.push(AutomationHotkey {
                    id: rest.to_owned(),
                    shortcut: shortcut.to_owned(),
                    window: entry
                        .value
                        .get("window")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    name: entry
                        .value
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    script_sha256: entry
                        .value
                        .get("script_sha256")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                });
            } else if VALID_HOTKEY_WINDOWS.contains(&prefix) {
                desired_overrides.insert((prefix.to_owned(), rest.to_owned()), shortcut.to_owned());
            }
        }

        for existing in existing_overrides {
            let pair = (existing.window.clone(), existing.action.clone());
            if !desired_overrides.contains_key(&pair) {
                storage.remove_hotkey_override(&existing.window, &existing.action);
            }
        }
        for ((window, action), shortcut) in desired_overrides {
            storage.set_hotkey_override(&window, &action, &shortcut);
        }
        storage.set_automation_hotkeys(&desired_automation);

        if storage.is_dirty() && !storage.flush() {
            return Err(AccountError::LocalStorage(
                "failed to flush hotkeys.toml".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Syncs user-tier saved layouts in `layouts.json`.
pub struct LayoutsSyncKind {
    user_root: PathBuf,
}

impl LayoutsSyncKind {
    pub fn new(user_root: PathBuf) -> Self {
        Self { user_root }
    }

    fn layouts_path(&self) -> PathBuf {
        self.user_root.join(SAVED_LAYOUTS_FILE)
    }
}

impl SyncKind for LayoutsSyncKind {
    fn kind_id(&self) -> SyncKindId {
        SyncKindId::Layouts
    }

    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
        let path = self.layouts_path();
        if !is_regular_file(&path) {
            return Ok(BTreeMap::new());
        }
        let bytes = fs::read(&path).map_err(|e| unreadable(&path, e))?;
        let doc: Value = serde_json::from_slice(&bytes).map_err(|e| unreadable(&path, e))?;
        let mut out = BTreeMap::new();
        if let Some(list) = doc.get("layouts").and_then(Value::as_array) {
            for item in list {
                let Some(name) = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                else {
                    continue;
                };
                out.insert(name.to_owned(), item.clone());
            }
        }
        Ok(out)
    }

    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        let mut entries = BTreeMap::new();
        for (key, entry) in &payload.entries {
            let trimmed = key.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_LAYOUT_NAME_CHARS {
                continue;
            }
            if entry.deleted || entry.value.is_object() {
                entries.insert(trimmed.to_owned(), entry.clone());
            }
        }
        SyncPayload::new(entries)
    }

    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
        fs::create_dir_all(&self.user_root).map_err(io_err)?;
        let sanitized = self.sanitize_remote(payload);
        let mut layouts = Vec::new();
        for (name, entry) in sanitized.entries {
            if entry.deleted {
                continue;
            }
            let Value::Object(mut obj) = entry.value else {
                continue;
            };
            obj.insert("name".to_owned(), Value::String(name));
            layouts.push(Value::Object(obj));
        }
        let doc = json!({
            "schema": SAVED_LAYOUTS_SCHEMA,
            "layouts": layouts,
        });
        let bytes = serde_json::to_vec_pretty(&doc)
            .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
        write_file_atomically(&self.layouts_path(), &bytes, None).map_err(io_err)
    }
}

/// Syncs personal `snippets.toml` and `node-effects/*.json` without ever syncing Lua trust grants.
pub struct SnippetsAndNodesSyncKind {
    user_root: PathBuf,
}

impl SnippetsAndNodesSyncKind {
    pub fn new(user_root: PathBuf) -> Self {
        Self { user_root }
    }

    fn snippets_path(&self) -> PathBuf {
        self.user_root.join(SNIPPETS_FILE)
    }

    fn node_effects_dir(&self) -> PathBuf {
        self.user_root.join(NODE_EFFECTS_DIR)
    }
}

impl SyncKind for SnippetsAndNodesSyncKind {
    fn kind_id(&self) -> SyncKindId {
        SyncKindId::SnippetsAndNodes
    }

    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
        let mut out = BTreeMap::new();
        let snippets_path = self.snippets_path();
        if is_regular_file(&snippets_path) {
            let text =
                fs::read_to_string(&snippets_path).map_err(|e| unreadable(&snippets_path, e))?;
            let table = text
                .parse::<toml::Table>()
                .map_err(|e| unreadable(&snippets_path, e.message()))?;
            for (name, val) in table {
                if name == "version" || !is_safe_name(&name) {
                    continue;
                }
                out.insert(format!("snippet:{name}"), toml_to_json(&val));
            }
        }

        for path in files_in(&self.node_effects_dir())? {
            if !is_regular_file(&path) || path.extension().and_then(|e| e.to_str()) != Some("json")
            {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_safe_name(stem) {
                continue;
            }
            let Some(bytes) = existing(&path, fs::read(&path))? else {
                continue;
            };
            let mut parsed =
                serde_json::from_slice::<Value>(&bytes).map_err(|e| unreadable(&path, e))?;
            strip_lua_trust_fields(&mut parsed);
            out.insert(format!("node:{stem}"), parsed);
        }
        Ok(out)
    }

    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        let mut entries = BTreeMap::new();
        for (key, entry) in &payload.entries {
            let Some((kind, name)) = key.split_once(':') else {
                continue;
            };
            if !matches!(kind, "snippet" | "node") || !is_safe_name(name) {
                continue;
            }
            let mut clean = entry.clone();
            if !clean.deleted && kind == "node" {
                strip_lua_trust_fields(&mut clean.value);
            }
            entries.insert(key.clone(), clean);
        }
        SyncPayload::new(entries)
    }

    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
        let sanitized = self.sanitize_remote(payload);
        let mut snippets = toml::Table::new();
        let mut desired_nodes = BTreeMap::new();

        for (key, entry) in &sanitized.entries {
            if entry.deleted {
                continue;
            }
            let Some((kind, name)) = key.split_once(':') else {
                continue;
            };
            match kind {
                "snippet" => {
                    if let Some(val) = json_to_toml(&entry.value) {
                        snippets.insert(name.to_owned(), val);
                    }
                }
                "node" => {
                    let mut val = entry.value.clone();
                    strip_lua_trust_fields(&mut val);
                    desired_nodes.insert(name.to_owned(), val);
                }
                _ => {}
            }
        }

        let snippets_path = self.snippets_path();
        if snippets.is_empty() {
            if is_regular_file(&snippets_path) {
                let _ = fs::remove_file(&snippets_path);
            }
        } else {
            fs::create_dir_all(&self.user_root).map_err(io_err)?;
            let mut out = String::from("version = 1\n\n");
            let body = toml::to_string_pretty(&snippets)
                .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
            out.push_str(&body);
            write_file_atomically(&snippets_path, out.as_bytes(), None).map_err(io_err)?;
        }

        let node_dir = self.node_effects_dir();
        if !desired_nodes.is_empty() {
            fs::create_dir_all(&node_dir).map_err(io_err)?;
        }
        if let Ok(existing) = fs::read_dir(&node_dir) {
            for entry in existing.flatten() {
                let path = entry.path();
                if is_regular_file(&path)
                    && path.extension().and_then(|e| e.to_str()) == Some("json")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && is_safe_name(stem)
                    && !desired_nodes.contains_key(stem)
                {
                    let _ = fs::remove_file(&path);
                    let _ = fs::remove_file(node_dir.join(format!("{stem}.lua-asks")));
                }
            }
        }
        for (name, value) in desired_nodes {
            let bytes = serde_json::to_vec_pretty(&value)
                .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
            let asks_path = node_dir.join(format!("{name}.lua-asks"));
            if node_graph_contains_lua(&value) {
                write_file_atomically(&asks_path, b"", None).map_err(io_err)?;
            } else if is_regular_file(&asks_path) {
                let _ = fs::remove_file(&asks_path);
            }
            write_file_atomically(&node_dir.join(format!("{name}.json")), &bytes, None)
                .map_err(io_err)?;
        }
        Ok(())
    }
}

/// Syncs user presets under `presets/<category>/<name>` (max 256 KB per preset).
pub struct PresetsSyncKind {
    user_root: PathBuf,
}

impl PresetsSyncKind {
    pub fn new(user_root: PathBuf) -> Self {
        Self { user_root }
    }

    fn presets_dir(&self) -> PathBuf {
        self.user_root.join(PRESETS_DIR)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PresetBlob {
    format: String,
    #[serde(default)]
    ext: String,
    body: Value,
}

impl SyncKind for PresetsSyncKind {
    fn kind_id(&self) -> SyncKindId {
        SyncKindId::Presets
    }

    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
        let root = self.presets_dir();
        let mut out = BTreeMap::new();
        if is_symlink(&root) {
            return Ok(out);
        }
        for path in files_in(&root)? {
            if is_symlink(&path) {
                continue;
            }
            if path.is_dir() {
                let Some(category) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !is_safe_name(category) {
                    continue;
                }
                let mut file_paths = files_in(&path)?;
                if category == AI_WORKFLOWS_PRESET_CATEGORY {
                    file_paths.sort();
                }
                let mut wf_count = 0usize;
                for file_path in file_paths {
                    if category == AI_WORKFLOWS_PRESET_CATEGORY
                        && wf_count >= MAX_WORKFLOW_TEMPLATES
                    {
                        break;
                    }
                    if !is_regular_file(&file_path) {
                        continue;
                    }
                    if let Some((key, val)) = read_preset_file(category, &file_path)? {
                        if category == AI_WORKFLOWS_PRESET_CATEGORY {
                            wf_count += 1;
                        }
                        out.insert(key, val);
                    }
                }
            }
        }
        Ok(out)
    }

    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        let mut entries = BTreeMap::new();
        let mut active_workflows = 0usize;
        for (key, entry) in &payload.entries {
            let Some((category, name)) = key.split_once(':') else {
                continue;
            };
            if !is_safe_name(category) || !is_safe_name(name) {
                continue;
            }
            if category == AI_WORKFLOWS_PRESET_CATEGORY {
                let Some(slug) = workflow_slug_from_sync_name(name) else {
                    continue;
                };
                if entry.deleted {
                    entries.insert(key.clone(), entry.clone());
                    continue;
                }
                if active_workflows >= MAX_WORKFLOW_TEMPLATES {
                    continue;
                }
                let Ok(mut blob) = serde_json::from_value::<PresetBlob>(entry.value.clone()) else {
                    continue;
                };
                if blob.format != "json" || blob.ext != "json" {
                    continue;
                }
                let Some(clean_body) = sanitize_workflow_template_value(slug, &blob.body) else {
                    continue;
                };
                blob.body = clean_body;
                if preset_body_bytes(&blob).is_some_and(|b| b.len() <= MAX_WORKFLOW_SYNC_BYTES)
                    && let Ok(clean_value) = serde_json::to_value(&blob)
                {
                    let mut clean_entry = entry.clone();
                    clean_entry.value = clean_value;
                    entries.insert(key.clone(), clean_entry);
                    active_workflows += 1;
                }
                continue;
            }
            if entry.deleted {
                entries.insert(key.clone(), entry.clone());
                continue;
            }
            let Ok(blob) = serde_json::from_value::<PresetBlob>(entry.value.clone()) else {
                continue;
            };
            if !blob.ext.is_empty() && !is_safe_extension(&blob.ext) {
                continue;
            }
            let Some(file_name) = resolve_preset_file_name(name, &blob.ext) else {
                continue;
            };
            if !is_safe_preset_file_name(&file_name) {
                continue;
            }
            if preset_body_bytes(&blob).is_some_and(|b| b.len() <= MAX_PRESET_BYTES) {
                entries.insert(key.clone(), entry.clone());
            }
        }
        SyncPayload::new(entries)
    }

    fn preserves_unknown_base_key(&self, key: &str) -> bool {
        key.split_once(':').is_some_and(|(category, name)| {
            let dir = self.presets_dir().join(category);
            is_safe_name(category)
                && is_safe_name(name)
                && !is_symlink(&self.presets_dir())
                && !is_symlink(&dir)
                && is_unsyncable_preset_file(category, &dir.join(name))
        })
    }

    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
        let sanitized = self.sanitize_remote(payload);
        let root = self.presets_dir();
        if is_symlink(&root) {
            return Ok(());
        }
        let mut desired_paths = BTreeSet::new();

        for (key, entry) in &sanitized.entries {
            if entry.deleted {
                continue;
            }
            let Some((category, name)) = key.split_once(':') else {
                continue;
            };
            let Ok(blob) = serde_json::from_value::<PresetBlob>(entry.value.clone()) else {
                continue;
            };
            let Some(file_name) = resolve_preset_file_name(name, &blob.ext) else {
                continue;
            };
            let Some(bytes) = preset_body_bytes(&blob) else {
                continue;
            };
            let dir = root.join(category);
            if is_symlink(&root) || is_symlink(&dir) {
                continue;
            }
            fs::create_dir_all(&dir).map_err(io_err)?;
            let path = dir.join(&file_name);
            if is_symlink(&path) || is_unsyncable_preset_file(category, &path) {
                continue;
            }
            write_file_atomically(&path, &bytes, None).map_err(io_err)?;
            desired_paths.insert(path);
        }

        if let Ok(categories) = fs::read_dir(&root) {
            for cat in categories.flatten() {
                let cat_path = cat.path();
                if is_symlink(&cat_path) || !cat_path.is_dir() {
                    continue;
                }
                let Some(category) = cat_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !is_safe_name(category) {
                    continue;
                }
                if let Ok(files) = fs::read_dir(&cat_path) {
                    for file in files.flatten() {
                        let file_path = file.path();
                        if !desired_paths.contains(&file_path)
                            && is_syncable_preset_file(category, &file_path)
                        {
                            let _ = fs::remove_file(&file_path);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Syncs personal style catalogues (`catalogs/*.sty`, Yours tier only).
pub struct StyleCataloguesSyncKind {
    user_root: PathBuf,
}

impl StyleCataloguesSyncKind {
    pub fn new(user_root: PathBuf) -> Self {
        Self { user_root }
    }

    fn catalogs_dir(&self) -> PathBuf {
        self.user_root.join(CATALOGS_DIR)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ColourJson {
    r: i64,
    g: i64,
    b: i64,
    a: i64,
}

impl From<Colour> for ColourJson {
    fn from(c: Colour) -> Self {
        Self {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
    }
}

impl From<ColourJson> for Colour {
    fn from(c: ColourJson) -> Self {
        Self {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StyleJson {
    name: String,
    fontname: String,
    fontsize: String,
    primary: ColourJson,
    secondary: ColourJson,
    outline: ColourJson,
    back: ColourJson,
    bold: bool,
    italic: bool,
    underline: bool,
    strike_out: bool,
    scale_x: String,
    scale_y: String,
    spacing: String,
    angle: String,
    border_style: i32,
    outline_width: String,
    shadow: String,
    alignment: String,
    margin_left: String,
    margin_right: String,
    margin_vertical: String,
    encoding: String,
}

impl From<&StyleValues> for StyleJson {
    fn from(s: &StyleValues) -> Self {
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        Self {
            name: text(&s.name),
            fontname: text(&s.fontname),
            fontsize: text(&s.fontsize),
            primary: s.primary.into(),
            secondary: s.secondary.into(),
            outline: s.outline.into(),
            back: s.back.into(),
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
            strike_out: s.strike_out,
            scale_x: text(&s.scale_x),
            scale_y: text(&s.scale_y),
            spacing: text(&s.spacing),
            angle: text(&s.angle),
            border_style: s.border_style,
            outline_width: text(&s.outline_width),
            shadow: text(&s.shadow),
            alignment: text(&s.alignment),
            margin_left: text(&s.margin_left),
            margin_right: text(&s.margin_right),
            margin_vertical: text(&s.margin_vertical),
            encoding: text(&s.encoding),
        }
    }
}

impl From<StyleJson> for StyleValues {
    fn from(s: StyleJson) -> Self {
        Self {
            name: s.name.into_bytes(),
            fontname: s.fontname.into_bytes(),
            fontsize: s.fontsize.into_bytes(),
            primary: s.primary.into(),
            secondary: s.secondary.into(),
            outline: s.outline.into(),
            back: s.back.into(),
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
            strike_out: s.strike_out,
            scale_x: s.scale_x.into_bytes(),
            scale_y: s.scale_y.into_bytes(),
            spacing: s.spacing.into_bytes(),
            angle: s.angle.into_bytes(),
            border_style: s.border_style,
            outline_width: s.outline_width.into_bytes(),
            shadow: s.shadow.into_bytes(),
            alignment: s.alignment.into_bytes(),
            margin_left: s.margin_left.into_bytes(),
            margin_right: s.margin_right.into_bytes(),
            margin_vertical: s.margin_vertical.into_bytes(),
            encoding: s.encoding.into_bytes(),
            complete: true,
            ssa_tertiary_colour: None,
            ssa_alpha_level: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CatalogueJson {
    styles: Vec<StyleJson>,
}

impl SyncKind for StyleCataloguesSyncKind {
    fn kind_id(&self) -> SyncKindId {
        SyncKindId::StyleCatalogues
    }

    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
        let mut out = BTreeMap::new();
        for path in files_in(&self.catalogs_dir())? {
            if !is_regular_file(&path) || path.extension().and_then(|e| e.to_str()) != Some("sty") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_safe_name(stem) {
                continue;
            }
            let Some(bytes) = existing(&path, fs::read(&path))? else {
                continue;
            };
            let styles: Vec<StyleJson> = read_sty_catalog(&bytes)
                .iter()
                .map(StyleJson::from)
                .collect();
            let val = serde_json::to_value(CatalogueJson { styles })
                .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
            out.insert(stem.to_owned(), val);
        }
        Ok(out)
    }

    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        let mut entries = BTreeMap::new();
        for (key, entry) in &payload.entries {
            if !is_safe_name(key) {
                continue;
            }
            if entry.deleted || serde_json::from_value::<CatalogueJson>(entry.value.clone()).is_ok()
            {
                entries.insert(key.clone(), entry.clone());
            }
        }
        SyncPayload::new(entries)
    }

    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
        let sanitized = self.sanitize_remote(payload);
        let dir = self.catalogs_dir();
        let mut desired = BTreeSet::new();

        for (name, entry) in &sanitized.entries {
            if entry.deleted {
                continue;
            }
            let Ok(cat) = serde_json::from_value::<CatalogueJson>(entry.value.clone()) else {
                continue;
            };
            fs::create_dir_all(&dir).map_err(io_err)?;
            let styles: Vec<StyleValues> = cat.styles.into_iter().map(StyleValues::from).collect();
            let bytes = write_sty_catalog(&styles);
            write_file_atomically(&dir.join(format!("{name}.sty")), &bytes, None)
                .map_err(io_err)?;
            desired.insert(name.clone());
        }

        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_regular_file(&path)
                    && path.extension().and_then(|e| e.to_str()) == Some("sty")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && is_safe_name(stem)
                    && !desired.contains(stem)
                {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        Ok(())
    }
}

fn read_sty_catalog(mut bytes: &[u8]) -> Vec<StyleValues> {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        bytes = rest;
    }
    let mut out = Vec::new();
    for line in bytes.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"Style: ") {
            out.push(decode_style(line, false));
        }
    }
    out
}

fn write_sty_catalog(styles: &[StyleValues]) -> Vec<u8> {
    let mut out = Vec::from(&b"\xEF\xBB\xBF"[..]);
    for style in styles {
        let fields = style_raw_fields(style);
        out.extend_from_slice(b"Style: ");
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            out.extend_from_slice(field);
        }
        out.extend_from_slice(b"\r\n");
    }
    out
}

fn read_preset_file_bounded(path: &Path, limit: usize) -> io::Result<Option<String>> {
    use std::io::Read as _;
    let sym = fs::symlink_metadata(path)?;
    if sym.file_type().is_symlink() || !sym.file_type().is_file() || sym.len() as usize > limit {
        return Ok(None);
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        #[cfg(all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64",
                target_arch = "s390x"
            )
        ))]
        const NOFOLLOW_NONBLOCK: i32 = 0x20000 | 0x800;
        #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
        const NOFOLLOW_NONBLOCK: i32 = 0x8000 | 0x800;
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        const NOFOLLOW_NONBLOCK: i32 = 0x0100 | 0x0004;
        #[cfg(not(any(
            all(
                target_os = "linux",
                any(
                    target_arch = "x86_64",
                    target_arch = "x86",
                    target_arch = "riscv64",
                    target_arch = "s390x",
                    target_arch = "aarch64",
                    target_arch = "arm"
                )
            ),
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd"
        )))]
        const NOFOLLOW_NONBLOCK: i32 = 0;
        if NOFOLLOW_NONBLOCK != 0 {
            opts.custom_flags(NOFOLLOW_NONBLOCK);
        }
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if (meta.dev(), meta.ino()) != (sym.dev(), sym.ino()) {
            return Ok(None);
        }
    }
    let mut buf = Vec::new();
    file.take((limit as u64) + 1).read_to_end(&mut buf)?;
    if buf.len() > limit {
        return Ok(None);
    }
    Ok(String::from_utf8(buf).ok())
}

fn read_preset_file(category: &str, path: &Path) -> Result<Option<(String, Value)>, AccountError> {
    let limit = if category == AI_WORKFLOWS_PRESET_CATEGORY {
        MAX_WORKFLOW_SYNC_BYTES
    } else {
        MAX_PRESET_BYTES
    };
    let Some(file_name) = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| is_safe_preset_file_name(n))
    else {
        return Ok(None);
    };
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_owned();
    let Some(text) = existing(path, read_preset_file_bounded(path, limit))?.flatten() else {
        return Ok(None);
    };
    let blob = if category == AI_WORKFLOWS_PRESET_CATEGORY {
        let Some(stem) = workflow_slug_from_sync_name(file_name) else {
            return Ok(None);
        };
        let parsed = serde_json::from_str::<Value>(&text).map_err(|e| unreadable(path, e))?;
        let Some(clean) = sanitize_workflow_template_value(stem, &parsed) else {
            return Ok(None);
        };
        PresetBlob {
            format: "json".to_owned(),
            ext,
            body: clean,
        }
    } else if ext == "json"
        && let Ok(parsed) = serde_json::from_str::<Value>(&text)
    {
        PresetBlob {
            format: "json".to_owned(),
            ext,
            body: parsed,
        }
    } else {
        PresetBlob {
            format: "text".to_owned(),
            ext,
            body: Value::String(text),
        }
    };
    let encoded =
        serde_json::to_value(blob).map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
    Ok(Some((format!("{category}:{file_name}"), encoded)))
}

fn is_syncable_preset_file(category: &str, path: &Path) -> bool {
    if category == AI_WORKFLOWS_PRESET_CATEGORY {
        return matches!(read_preset_file(category, path), Ok(Some(_)));
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() as usize > MAX_PRESET_BYTES {
        return false;
    }
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !is_safe_preset_file_name(file_name) {
        return false;
    }
    fs::read_to_string(path).is_ok()
}

fn is_unsyncable_preset_file(category: &str, path: &Path) -> bool {
    is_regular_file(path) && !is_syncable_preset_file(category, path)
}

fn resolve_preset_file_name(name: &str, ext: &str) -> Option<String> {
    if !is_safe_name(name) {
        return None;
    }
    if ext.is_empty() {
        return Some(name.to_owned());
    }
    if !is_safe_extension(ext) {
        return None;
    }
    let suffix = format!(".{ext}");
    if name.ends_with(&suffix) && name.len() > suffix.len() {
        Some(name.to_owned())
    } else {
        Some(format!("{name}.{ext}"))
    }
}

fn is_safe_preset_file_name(file_name: &str) -> bool {
    if !is_safe_name(file_name) {
        return false;
    }
    let path = Path::new(file_name);
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    if !is_safe_name(stem) {
        return false;
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => is_safe_extension(ext),
        None => true,
    }
}

fn is_valid_unknown_setting_id(id: &str) -> bool {
    if id.is_empty()
        || id.len() > 128
        || id.starts_with('.')
        || id.ends_with('.')
        || id.contains("..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    !NEVER_SYNC.iter().any(|rule| {
        if rule.ends_with('.') {
            id.starts_with(rule)
        } else {
            id == *rule
        }
    })
}

fn preset_body_bytes(blob: &PresetBlob) -> Option<Vec<u8>> {
    match blob.format.as_str() {
        "json" => serde_json::to_vec_pretty(&blob.body).ok(),
        "text" => blob.body.as_str().map(|s| s.as_bytes().to_vec()),
        _ => None,
    }
}

fn setting_value_to_json(value: &SettingValue) -> Value {
    match value {
        SettingValue::Bool(b) => Value::Bool(*b),
        SettingValue::Int(i) => Value::from(*i),
        SettingValue::Text(s) => Value::String(s.clone()),
        SettingValue::List(list) => Value::Array(list.iter().cloned().map(Value::String).collect()),
    }
}

fn json_to_setting_value(value: &Value, expected: SettingType) -> Option<SettingValue> {
    match (expected, value) {
        (SettingType::Bool, Value::Bool(b)) => Some(SettingValue::Bool(*b)),
        (SettingType::Int, Value::Number(n)) => n.as_i64().map(SettingValue::Int),
        (SettingType::String, Value::String(s)) => Some(SettingValue::Text(s.clone())),
        (SettingType::StringList, Value::Array(arr)) => {
            let mut list = Vec::with_capacity(arr.len());
            for item in arr {
                list.push(item.as_str()?.to_owned());
            }
            Some(SettingValue::List(list))
        }
        _ => None,
    }
}

fn toml_to_json(val: &toml::Value) -> Value {
    match val {
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Integer(i) => Value::from(*i),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Array(arr) => Value::Array(arr.iter().map(toml_to_json).collect()),
        toml::Value::Table(tbl) => {
            let mut map = JsonMap::new();
            for (k, v) in tbl {
                map.insert(k.clone(), toml_to_json(v));
            }
            Value::Object(map)
        }
        toml::Value::Datetime(dt) => Value::String(dt.to_string()),
    }
}

fn json_to_toml(val: &Value) -> Option<toml::Value> {
    match val {
        Value::Bool(b) => Some(toml::Value::Boolean(*b)),
        Value::Number(n) => n
            .as_i64()
            .map(toml::Value::Integer)
            .or_else(|| n.as_f64().map(toml::Value::Float)),
        Value::String(s) => Some(toml::Value::String(s.clone())),
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(json_to_toml(item)?);
            }
            Some(toml::Value::Array(out))
        }
        Value::Object(map) => {
            let mut out = toml::Table::new();
            for (k, v) in map {
                out.insert(k.clone(), json_to_toml(v)?);
            }
            Some(toml::Value::Table(out))
        }
        Value::Null => None,
    }
}

fn strip_lua_trust_fields(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("lua_approved");
            map.remove("luaApproved");
            for child in map.values_mut() {
                strip_lua_trust_fields(child);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                strip_lua_trust_fields(item);
            }
        }
        _ => {}
    }
}

const MAX_NODE_GRAPH_DEPTH: usize = 32;

fn node_graph_contains_lua(value: &Value) -> bool {
    node_graph_contains_lua_inner(value, 0)
}

fn node_graph_contains_lua_inner(value: &Value, depth: usize) -> bool {
    if depth > MAX_NODE_GRAPH_DEPTH {
        return true;
    }
    let Some(graph) = value.as_object() else {
        return true;
    };
    let Some(nodes) = graph.get("nodes").and_then(Value::as_array) else {
        return true;
    };
    for node in nodes {
        if node_contains_lua(node, depth) {
            return true;
        }
    }
    false
}

fn node_contains_lua(node: &Value, depth: usize) -> bool {
    let Some(map) = node.as_object() else {
        return true;
    };
    let Some(node_type) = map
        .get("type")
        .or_else(|| map.get("kind"))
        .or_else(|| map.get("op"))
        .and_then(Value::as_str)
    else {
        return true;
    };
    if node_type.to_ascii_lowercase().contains("lua")
        || map.contains_key("lua")
        || map.contains_key("lua_code")
    {
        return true;
    }
    if field_has_path_expression(map.get("path_expression")) {
        return true;
    }
    let fields_map = match map.get("fields") {
        Some(Value::Object(fields)) => Some(fields),
        Some(_) => return true,
        None => None,
    };
    if let Some(fields) = fields_map {
        if fields.contains_key("lua")
            || fields.contains_key("lua_code")
            || field_has_path_expression(fields.get("path_expression"))
        {
            return true;
        }
        if node_type == "tags.move"
            && let Some(mode) = fields.get("mode")
            && !mode.is_string()
        {
            return true;
        }
        if let Some(inner_graph) = fields.get("graph") {
            if node_graph_contains_lua_inner(inner_graph, depth + 1) {
                return true;
            }
        } else if node_type == "groups.group" {
            return true;
        }
    } else if node_type == "groups.group" {
        return true;
    }
    false
}

fn field_has_path_expression(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}

fn is_safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.bytes().any(|b| {
            b < 0x20
                || b == 0x7f
                || matches!(
                    b,
                    b'/' | b'\\' | b':' | b'<' | b'>' | b'"' | b'|' | b'?' | b'*'
                )
        })
    {
        return false;
    }
    if is_windows_reserved_name(name) {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn is_windows_reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name);
    let upper = base.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn is_safe_extension(ext: &str) -> bool {
    !ext.is_empty()
        && ext.len() <= 16
        && ext
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn io_err(err: io::Error) -> AccountError {
    AccountError::LocalStorage(err.to_string())
}

fn unreadable(path: &Path, reason: impl Display) -> AccountError {
    AccountError::LocalStorage(format!("{}: {reason}", path.display()))
}

fn existing<T>(path: &Path, result: io::Result<T>) -> Result<Option<T>, AccountError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(unreadable(path, err)),
    }
}

fn files_in(dir: &Path) -> Result<Vec<PathBuf>, AccountError> {
    let Some(entries) = existing(dir, fs::read_dir(dir))? else {
        return Ok(Vec::new());
    };
    entries
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()
        .map_err(|e| unreadable(dir, e))
}

fn read_settings_files(user_root: &Path) -> Result<FileStorage, AccountError> {
    let storage = FileStorage::read_only(user_root, Defaults::default());
    let state_file = storage.path(SettingsFile::State);
    if let Some(problem) = storage.problems().iter().find(|p| p.file != state_file) {
        return Err(unreadable(&problem.file, &problem.failure.message));
    }
    Ok(storage)
}
