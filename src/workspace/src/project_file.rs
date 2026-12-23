use crate::project_keys::{KeyName, ProjectKeyNames};
use crate::toml_file::{
    edit_toml_file, format_toml_file, from_toml, parse_toml_file, patch_toml_setting,
    patch_toml_value_only, path_of, toml_from_setting, toml_node, toml_value_to_json,
};
use hikari_settings::{
    FileProblem, MemoryStorage, SETTING_DEFINITIONS, SettingDefinition, SettingValue,
    SettingsStorage, convert, find_setting, load_owned_file, read_owned_file, write_in_project,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// Why a project file stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotChanged {
    /// Its layout can't take the change without losing comments or other keys.
    WouldLoseText,
    NotWritten,
}

const CREDENTIAL_WORDS: &[&str] = &[
    "key",
    "token",
    "secret",
    "password",
    "passwd",
    "credential",
    "auth",
    "bearer",
    "cookie",
    "session",
    "url",
    "endpoint",
    "base",
];

const SECRET_PREFIXES: &[&str] = &["sk-", "sk_", "AIza", "ghp_", "gho_", "xox", "Bearer "];

/// Maps export format ids written by 0.1.0-beta.4 to their current ids.
pub fn current_export_format(id: &str) -> &str {
    match id {
        "txt" => "text",
        "mdvd" => "microdvd",
        "tmp" => "tmplayer",
        other => other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectFileKind {
    Shared = 0,
    Local = 1,
}

impl ProjectFileKind {
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginTable {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
    /// `[plugins."<id>"]` as a JSON object, keyed by plugin id.
    pub settings_json: BTreeMap<String, String>,
}

/// A key `project.toml` holds instead of naming one: an `[ai.keys]` provider's or a `[keys]` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectKeyValue {
    pub provider: String,
    pub in_keys_table: bool,
    pub key: String,
}

/// A Project's settings: `.hikari/project.toml`, with `.hikari/project.local.toml` over it.
/// Only projectable settings are read. `project.toml` is written, one changed key at a time, and
/// `project.local.toml` only for a mux preset it sets.
#[derive(Debug, Clone)]
pub struct ProjectFile {
    root: PathBuf,
    tables: [toml::Table; 2],
    writable: bool,
    write_failed: bool,
    problems: Vec<FileProblem>,
    refused: Vec<String>,
    credentials: Vec<String>,
}

impl ProjectFile {
    pub const VERSION: i64 = 1;

    /// Reads the Project's files, and renames one that can't be read so that a new one can take its place.
    pub fn open(root: impl Into<PathBuf>) -> Self {
        let mut this = Self::empty(root.into());
        this.load(ProjectFileKind::Shared);
        this.load(ProjectFileKind::Local);
        this
    }

    /// The Project's `[plugins]` table, from the files that can be read. Changes nothing on disk.
    pub fn read_plugins(root: impl Into<PathBuf>) -> PluginTable {
        let mut this = Self::empty(root.into());
        for file in [ProjectFileKind::Shared, ProjectFileKind::Local] {
            let text = read_owned_file(&this.path(file));
            let table = text.and_then(|text| parse_toml_file(&text, Self::VERSION).ok());
            this.tables[file.index()] = table.unwrap_or_default();
        }
        this.plugins()
    }

    fn empty(root: PathBuf) -> Self {
        Self {
            root,
            tables: [toml::Table::new(), toml::Table::new()],
            writable: true,
            write_failed: false,
            problems: Vec::new(),
            refused: Vec::new(),
            credentials: Vec::new(),
        }
    }

    pub fn path(&self, file: ProjectFileKind) -> PathBuf {
        let name = match file {
            ProjectFileKind::Shared => "project.toml",
            ProjectFileKind::Local => "project.local.toml",
        };
        self.root.join(".hikari").join(name)
    }

    /// The file a projectable setting's value comes from.
    pub fn source(&self, setting: &SettingDefinition) -> Option<ProjectFileKind> {
        if !setting.projectable() || self.credentials.iter().any(|c| c == setting.id) {
            return None;
        }
        for file in [ProjectFileKind::Local, ProjectFileKind::Shared] {
            if let Some(node) = toml_node(&self.tables[file.index()], setting.id)
                && from_toml(node).is_some()
            {
                return Some(file);
            }
        }
        None
    }

    /// Every projectable setting either file sets: the project tier a window's settings read.
    pub fn settings_tier(&self) -> MemoryStorage {
        let mut tier = MemoryStorage::default();
        for setting in SETTING_DEFINITIONS {
            if let Some(value) = self.read(setting) {
                tier.write(setting, value);
            }
        }
        tier
    }

    pub fn last_write_failed(&self) -> bool {
        self.write_failed
    }

    /// True when either file has a top-level table named `name`.
    pub fn has_table(&self, name: &str) -> bool {
        self.tables
            .iter()
            .any(|table| table.get(name).is_some_and(toml::Value::is_table))
    }

    /// `fonts = [...]`, resolved against the Project folder; `project.local.toml`'s list replaces
    /// `project.toml`'s.
    pub fn font_folders(&self) -> Vec<PathBuf> {
        for file in [ProjectFileKind::Local, ProjectFileKind::Shared] {
            let Some(list) = self.tables[file.index()]
                .get("fonts")
                .and_then(toml::Value::as_array)
            else {
                continue;
            };
            let mut out = Vec::new();
            for node in list {
                if let Some(folder) = node.as_str()
                    && !folder.is_empty()
                {
                    out.push(clean_path(&self.root.join(folder)));
                }
            }
            return out;
        }
        Vec::new()
    }

    /// `project.local.toml`'s lists replace `project.toml`'s, and its plugin settings override key
    /// by key.
    pub fn plugins(&self) -> PluginTable {
        let mut out = PluginTable::default();
        let mut settings: BTreeMap<String, toml::Table> = BTreeMap::new();
        for file in [ProjectFileKind::Shared, ProjectFileKind::Local] {
            let Some(table) = self.tables[file.index()]
                .get("plugins")
                .and_then(toml::Value::as_table)
            else {
                continue;
            };
            if let Some(list) = table.get("enabled").and_then(toml::Value::as_array) {
                out.enabled = non_empty_strings(list);
            }
            if let Some(list) = table.get("disabled").and_then(toml::Value::as_array) {
                out.disabled = non_empty_strings(list);
            }
            for (key, node) in table {
                if let Some(values) = node.as_table() {
                    let entry = settings.entry(key.clone()).or_default();
                    for (setting, value) in values {
                        entry.insert(setting.clone(), value.clone());
                    }
                }
            }
        }
        for (id, table) in settings {
            let json = serde_json::to_string(&toml_value_to_json(&toml::Value::Table(table)))
                .unwrap_or_else(|_| String::from("{}"));
            out.settings_json.insert(id, json);
        }
        out
    }

    /// Sets `project.toml`'s `[plugins."<plugin>"]` entry; `None` removes it.
    pub fn set_plugin_setting(
        &mut self,
        plugin: &str,
        setting: &str,
        value: Option<&toml::Value>,
    ) -> bool {
        let path = ["plugins", plugin, setting].map(str::to_owned);
        self.store_path(&path, value)
    }

    /// `[mux]`, with `project.local.toml`'s keys and named presets over `project.toml`'s.
    pub fn mux(&self) -> toml::Table {
        let mut merged = toml::Table::new();
        for file in [ProjectFileKind::Shared, ProjectFileKind::Local] {
            let Some(mux) = self.tables[file.index()]
                .get("mux")
                .and_then(toml::Value::as_table)
            else {
                continue;
            };
            for (key, node) in mux {
                match (merged.get_mut(key), node) {
                    (Some(toml::Value::Table(shared)), toml::Value::Table(local))
                        if ["preset", "files"].contains(&key.as_str()) =>
                    {
                        shared.extend(local.clone());
                    }
                    _ => {
                        merged.insert(key.clone(), node.clone());
                    }
                }
            }
        }
        merged
    }

    /// Replaces `[mux.preset."<name>"]`, or the keys of `[mux]` itself without a name. What
    /// `project.local.toml` sets is replaced there, because its values win.
    pub fn set_mux_preset(&mut self, name: Option<&str>, preset: &toml::Table) -> bool {
        self.set_mux_table(name.map(|name| ["preset", name]), preset)
    }

    /// Makes `picks` the choices kept for one file, `[mux.files."<path from the root>"]`, in the
    /// file that has them now. Only the keys that differ are written, and nothing else changes.
    pub fn set_mux_file(&mut self, file: &str, picks: &toml::Table) -> Result<(), NotChanged> {
        let place = ["mux", "files", file];
        let kept_in = |kind: ProjectFileKind| {
            place
                .iter()
                .try_fold(&self.tables[kind.index()], |table, key| {
                    table.get(*key)?.as_table()
                })
        };
        let kind = match kept_in(ProjectFileKind::Local) {
            Some(_) => ProjectFileKind::Local,
            None => ProjectFileKind::Shared,
        };
        let old = kept_in(kind).cloned().unwrap_or_default();
        let keys: BTreeSet<&String> = old.keys().chain(picks.keys()).collect();
        let changed: Vec<&String> = keys
            .into_iter()
            .filter(|key| old.get(*key) != picks.get(*key))
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        if kind == ProjectFileKind::Shared && !self.writable {
            return Err(NotChanged::NotWritten);
        }
        let mut text = self.text_of(kind);
        for key in changed {
            let path: Vec<String> = place
                .iter()
                .chain([&key.as_str()])
                .map(|part| (*part).to_owned())
                .collect();
            text = patch_toml_value_only(&text, &path, picks.get(key))
                .ok_or(NotChanged::WouldLoseText)?;
        }
        if self.write_text(kind, &text) {
            Ok(())
        } else {
            Err(NotChanged::NotWritten)
        }
    }

    fn set_mux_table(&mut self, inner: Option<[&str; 2]>, table: &toml::Table) -> bool {
        let mut place = vec!["mux".to_owned()];
        place.extend(inner.into_iter().flatten().map(str::to_owned));
        let set_in = |file: ProjectFileKind| {
            place
                .iter()
                .try_fold(&self.tables[file.index()], |table, key| {
                    table.get(key)?.as_table()
                })
                .cloned()
        };
        let (shared, local) = (
            set_in(ProjectFileKind::Shared),
            set_in(ProjectFileKind::Local),
        );
        let is_all_local = inner.is_some() && local.is_some();
        let shared = shared.filter(|_| !is_all_local).unwrap_or_default();
        let local = local.unwrap_or_default();
        let is_preset_key = |key: &str| inner.is_some() || !["preset", "files"].contains(&key);

        let mut edits = Vec::new();
        for (file, old) in [
            (ProjectFileKind::Shared, &shared),
            (ProjectFileKind::Local, &local),
        ] {
            let gone = old
                .keys()
                .filter(|key| is_preset_key(key) && !table.contains_key(*key));
            edits.extend(gone.map(|key| (file, key, None)));
        }
        edits.extend(table.iter().map(|(key, node)| {
            let file = if is_all_local || local.contains_key(key) {
                ProjectFileKind::Local
            } else {
                ProjectFileKind::Shared
            };
            (file, key, Some(node))
        }));
        edits.into_iter().all(|(file, key, node)| {
            let mut path = place.clone();
            path.push(key.clone());
            self.store_in(file, &path, node)
        })
    }

    /// `[export]` as a JSON object, `project.local.toml`'s keys over `project.toml`'s; empty
    /// without the table.
    pub fn export_json(&self) -> String {
        if !self.has_table("export") {
            return String::new();
        }
        let mut merged = toml::Table::new();
        for file in [ProjectFileKind::Shared, ProjectFileKind::Local] {
            if let Some(table) = self.tables[file.index()]
                .get("export")
                .and_then(toml::Value::as_table)
            {
                for (key, node) in table {
                    merged.insert(key.clone(), node.clone());
                }
            }
        }
        serde_json::to_string(&toml_value_to_json(&toml::Value::Table(merged)))
            .unwrap_or_else(|_| String::from("{}"))
    }

    pub fn ai_key_names(&self) -> ProjectKeyNames {
        let mut out = ProjectKeyNames::default();
        for file in [ProjectFileKind::Shared, ProjectFileKind::Local] {
            let Some(keys) = self.tables[file.index()]
                .get("ai")
                .and_then(toml::Value::as_table)
                .and_then(|ai| ai.get("keys"))
                .and_then(toml::Value::as_table)
            else {
                continue;
            };
            for (provider, node) in keys {
                if let Some(table) = node.as_table()
                    && names_only(table)
                {
                    let name = key_name_of(table);
                    if !name.is_empty() {
                        out.by_provider.insert(provider.clone(), name);
                    }
                    continue;
                }
                if file == ProjectFileKind::Shared {
                    out.values_found.push(provider.clone());
                }
            }
        }
        if self.tables[ProjectFileKind::Shared.index()]
            .get("keys")
            .is_some_and(toml::Value::is_table)
        {
            out.values_found.push(String::from("keys"));
        }
        out
    }

    pub fn ai_key_values(&self) -> Vec<ProjectKeyValue> {
        let mut out = Vec::new();
        let shared = &self.tables[ProjectFileKind::Shared.index()];
        if let Some(keys) = shared
            .get("ai")
            .and_then(toml::Value::as_table)
            .and_then(|ai| ai.get("keys"))
            .and_then(toml::Value::as_table)
        {
            for (provider, node) in keys {
                if let Some(text) = node.as_str() {
                    out.push(ProjectKeyValue {
                        provider: provider.clone(),
                        in_keys_table: false,
                        key: text.to_owned(),
                    });
                } else if let Some(table) = node.as_table()
                    && !names_only(table)
                {
                    out.push(ProjectKeyValue {
                        provider: provider.clone(),
                        in_keys_table: false,
                        key: first_secret_string(table),
                    });
                }
            }
        }
        if let Some(keys) = shared.get("keys").and_then(toml::Value::as_table) {
            for (entry, node) in keys {
                if let Some(text) = node.as_str() {
                    out.push(ProjectKeyValue {
                        provider: entry.clone(),
                        in_keys_table: true,
                        key: text.to_owned(),
                    });
                }
            }
        }
        out
    }

    /// Sets `project.toml`'s `[ai.keys]` entry for `provider_id`; an empty name removes it.
    pub fn set_ai_key_name(&mut self, provider_id: &str, name: &KeyName) -> bool {
        let id = format!("ai.keys.{provider_id}");
        if name.is_empty() {
            return self.store_node(&id, None);
        }
        let mut table = toml::Table::new();
        if !name.env.is_empty() {
            table.insert(String::from("env"), toml::Value::String(name.env.clone()));
        }
        if !name.entry.is_empty() {
            table.insert(
                String::from("entry"),
                toml::Value::String(name.entry.clone()),
            );
        }
        let value = toml::Value::Table(table);
        self.store_node(&id, Some(&value))
    }

    /// Removes `project.toml`'s `[keys]` entry.
    pub fn remove_keys_entry(&mut self, entry: &str) -> bool {
        self.store_node(&format!("keys.{entry}"), None)
    }

    pub fn problems(&self) -> &[FileProblem] {
        &self.problems
    }

    /// Settings present in the files that a Project may never set; they stay in the file, unused.
    pub fn refused(&self) -> &[String] {
        &self.refused
    }

    /// `[translation]` entries that look like a key, token, address, or other credential.
    pub fn credentials(&self) -> &[String] {
        &self.credentials
    }

    fn load(&mut self, file: ProjectFileKind) {
        let path = self.path(file);
        let mut parsed_table = None;
        let loaded = load_owned_file(&path, |text| {
            let mut table = parse_toml_file(text, Self::VERSION)?;
            if let Some(renamed) = renamed_export_format(&table)
                && let Some(export) = table.get_mut("export").and_then(toml::Value::as_table_mut)
            {
                export.insert(String::from("format"), toml::Value::String(renamed));
            }
            parsed_table = Some(table);
            Ok(())
        });
        if let Some(table) = parsed_table {
            self.tables[file.index()] = table;
        }
        if let Some(problem) = loaded.problem {
            if file == ProjectFileKind::Shared {
                self.writable = problem.kept_as.is_some();
            }
            self.problems.push(problem);
        }
        collect_refused(&self.tables[file.index()], "", &mut self.refused);
        collect_credentials(&self.tables[file.index()], &mut self.credentials);
    }

    fn store_node(&mut self, id: &str, value: Option<&toml::Value>) -> bool {
        self.store_path(&path_of(id), value)
    }

    fn store_path(&mut self, path: &[String], value: Option<&toml::Value>) -> bool {
        self.store_in(ProjectFileKind::Shared, path, value)
    }

    fn store_in(
        &mut self,
        kind: ProjectFileKind,
        path: &[String],
        value: Option<&toml::Value>,
    ) -> bool {
        if kind == ProjectFileKind::Shared && !self.writable {
            return false;
        }
        if value.is_none() && read_owned_file(&self.path(kind)).is_none() {
            return true;
        }
        edit_toml_file(&self.text_of(kind), Self::VERSION, path, value)
            .is_some_and(|edited| self.write_text(kind, &edited))
    }

    fn text_of(&self, kind: ProjectFileKind) -> String {
        let text = read_owned_file(&self.path(kind));
        with_current_export_format(
            text.unwrap_or_else(|| format_toml_file(&toml::Table::new(), Self::VERSION)),
        )
    }

    fn write_text(&mut self, kind: ProjectFileKind, text: &str) -> bool {
        if write_in_project(&self.root, &self.path(kind), text.as_bytes()).is_err() {
            return false;
        }
        if let Ok(parsed) = parse_toml_file(text, Self::VERSION) {
            self.tables[kind.index()] = parsed;
        }
        true
    }

    fn store(&mut self, setting: &SettingDefinition, value: Option<SettingValue>) {
        self.write_failed = true;
        if !setting.projectable() || !self.writable {
            return;
        }
        if let Some(SettingValue::Text(text)) = &value
            && is_model_setting(setting.id)
            && is_credential_value(text)
        {
            return;
        }
        let value = value.as_ref().map(toml_from_setting);
        self.write_failed = !self.store_node(setting.id, value.as_ref());
    }
}

impl SettingsStorage for ProjectFile {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        let file = self.source(setting)?;
        let node = toml_node(&self.tables[file.index()], setting.id)?;
        Some(convert(&from_toml(node)?, setting.setting_type))
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        let converted = convert(&value, setting.setting_type);
        self.store(setting, Some(converted));
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        self.store(setting, None);
    }
}

fn renamed_export_format(table: &toml::Table) -> Option<String> {
    let format = table
        .get("export")
        .and_then(toml::Value::as_table)
        .and_then(|e| e.get("format"))
        .and_then(toml::Value::as_str)?;
    let current = current_export_format(format);
    (current != format).then(|| current.to_owned())
}

fn with_current_export_format(text: String) -> String {
    let Ok(table) = parse_toml_file(&text, ProjectFile::VERSION) else {
        return text;
    };
    let Some(renamed) = renamed_export_format(&table) else {
        return text;
    };
    let value = SettingValue::Text(renamed);
    patch_toml_setting(&text, "export.format", Some(&value)).unwrap_or(text)
}

fn key_name_of(table: &toml::Table) -> KeyName {
    KeyName {
        env: table
            .get("env")
            .and_then(toml::Value::as_str)
            .unwrap_or("")
            .to_owned(),
        entry: table
            .get("entry")
            .and_then(toml::Value::as_str)
            .unwrap_or("")
            .to_owned(),
    }
}

fn names_only(table: &toml::Table) -> bool {
    table.keys().all(|field| field == "env" || field == "entry")
}

fn first_secret_string(table: &toml::Table) -> String {
    for (field, node) in table {
        if field != "env"
            && field != "entry"
            && let Some(text) = node.as_str()
        {
            return text.to_owned();
        }
    }
    String::new()
}

fn is_credential_value(value: &str) -> bool {
    value.contains("://")
        || value.bytes().any(|b| b.is_ascii_whitespace())
        || SECRET_PREFIXES.iter().any(|p| value.starts_with(p))
}

fn is_model_setting(id: &str) -> bool {
    id == "translation.translator" || id == "translation.reviewer"
}

fn collect_credentials(table: &toml::Table, out: &mut Vec<String>) {
    let Some(translation) = table.get("translation").and_then(toml::Value::as_table) else {
        return;
    };
    for (key, node) in translation {
        let id = format!("translation.{key}");
        let is_cred = if is_model_setting(&id) {
            node.as_str().is_some_and(is_credential_value)
        } else {
            let lowered = key.to_ascii_lowercase();
            find_setting(&id).is_none()
                && CREDENTIAL_WORDS.iter().any(|word| lowered.contains(word))
        };
        if is_cred {
            out.push(id);
        }
    }
}

fn collect_refused(table: &toml::Table, prefix: &str, out: &mut Vec<String>) {
    for (key, node) in table {
        let id = format!("{prefix}{key}");
        if let Some(inner) = node.as_table() {
            collect_refused(inner, &format!("{id}."), out);
            continue;
        }
        if let Some(setting) = find_setting(&id)
            && !setting.projectable()
        {
            out.push(id);
        }
    }
}

fn non_empty_strings(list: &[toml::Value]) -> Vec<String> {
    list.iter()
        .filter_map(toml::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
