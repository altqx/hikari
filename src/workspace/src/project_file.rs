use crate::project_keys::{KeyName, ProjectKeyNames};
use crate::toml_file::{
    erase_toml, format_toml_file, format_toml_file_inline, from_toml, id_segments,
    inline_table_paths, parse_toml_file, patch_toml_node, patch_toml_path, patch_toml_setting,
    put_toml, toml_node, toml_parent_mut, toml_value_to_json,
};
use hikari_settings::{
    FileProblem, MemoryStorage, SETTING_DEFINITIONS, SettingDefinition, SettingValue,
    SettingsStorage, convert, find_setting, load_owned_file, read_owned_file,
    write_file_atomically,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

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
/// Only projectable settings are read, and only `project.toml` is written, one changed key at a time.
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

    pub fn open(root: impl Into<PathBuf>) -> Self {
        let mut this = Self {
            root: root.into(),
            tables: [toml::Table::new(), toml::Table::new()],
            writable: true,
            write_failed: false,
            problems: Vec::new(),
            refused: Vec::new(),
            credentials: Vec::new(),
        };
        this.load(ProjectFileKind::Shared);
        this.load(ProjectFileKind::Local);
        this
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
        if !self.writable {
            return false;
        }
        let file = self.path(ProjectFileKind::Shared);
        let bytes = read_owned_file(&file);
        if bytes.is_none() && value.is_none() {
            return true;
        }
        let text = with_current_export_format(
            bytes.unwrap_or_else(|| format_toml_file(&toml::Table::new(), Self::VERSION)),
        );
        let path = vec![
            String::from("plugins"),
            plugin.to_owned(),
            setting.to_owned(),
        ];
        let patched = match patch_toml_path(&text, &path, value) {
            Some(p) => p,
            None => {
                let Ok(mut table) = parse_toml_file(&text, Self::VERSION) else {
                    return false;
                };
                if !matches!(table.get("plugins"), Some(toml::Value::Table(_))) {
                    table.insert(
                        String::from("plugins"),
                        toml::Value::Table(toml::Table::new()),
                    );
                }
                let plugins = table
                    .get_mut("plugins")
                    .and_then(toml::Value::as_table_mut)
                    .expect("plugins table");
                if !matches!(plugins.get(plugin), Some(toml::Value::Table(_))) {
                    plugins.insert(plugin.to_owned(), toml::Value::Table(toml::Table::new()));
                }
                let own = plugins
                    .get_mut(plugin)
                    .and_then(toml::Value::as_table_mut)
                    .expect("plugin table");
                if let Some(val) = value {
                    own.insert(setting.to_owned(), val.clone());
                } else {
                    own.remove(setting);
                }
                format_toml_file_inline(&table, Self::VERSION, &inline_table_paths(&text))
            }
        };
        if fs::create_dir_all(self.root.join(".hikari")).is_err() {
            return false;
        }
        if write_file_atomically(&file, patched.as_bytes(), None).is_err() {
            return false;
        }
        if let Ok(parsed) = parse_toml_file(&patched, Self::VERSION) {
            self.tables[ProjectFileKind::Shared.index()] = parsed;
        }
        true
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
        if !self.writable {
            return false;
        }
        let file = self.path(ProjectFileKind::Shared);
        let bytes = read_owned_file(&file);
        if bytes.is_none() && value.is_none() {
            return true;
        }
        let text = with_current_export_format(
            bytes.unwrap_or_else(|| format_toml_file(&toml::Table::new(), Self::VERSION)),
        );
        let patched = match patch_toml_node(&text, id, value) {
            Some(p) => p,
            None => {
                let Ok(mut table) = parse_toml_file(&text, Self::VERSION) else {
                    return false;
                };
                if let Some(val) = value {
                    if let Some(leaf) = id_segments(id).last() {
                        toml_parent_mut(&mut table, id).insert((*leaf).to_owned(), val.clone());
                    }
                } else {
                    erase_toml(&mut table, id);
                }
                let mut inline = inline_table_paths(&text);
                if value.is_some_and(toml::Value::is_table) {
                    inline.insert(id_segments(id).into_iter().map(str::to_owned).collect());
                }
                format_toml_file_inline(&table, Self::VERSION, &inline)
            }
        };
        if fs::create_dir_all(self.root.join(".hikari")).is_err() {
            return false;
        }
        if write_file_atomically(&file, patched.as_bytes(), None).is_err() {
            return false;
        }
        if let Ok(parsed) = parse_toml_file(&patched, Self::VERSION) {
            self.tables[ProjectFileKind::Shared.index()] = parsed;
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
        let file = self.path(ProjectFileKind::Shared);
        let bytes = read_owned_file(&file);
        if bytes.is_none() && value.is_none() {
            self.write_failed = false;
            return;
        }
        let text = with_current_export_format(
            bytes.unwrap_or_else(|| format_toml_file(&toml::Table::new(), Self::VERSION)),
        );
        let patched = match patch_toml_setting(&text, setting.id, value.as_ref()) {
            Some(p) => p,
            None => {
                let Ok(mut table) = parse_toml_file(&text, Self::VERSION) else {
                    return;
                };
                if let Some(val) = &value {
                    if let Some(leaf) = id_segments(setting.id).last() {
                        put_toml(toml_parent_mut(&mut table, setting.id), leaf, val);
                    }
                } else {
                    erase_toml(&mut table, setting.id);
                }
                format_toml_file_inline(&table, Self::VERSION, &inline_table_paths(&text))
            }
        };
        if fs::create_dir_all(self.root.join(".hikari")).is_err() {
            return;
        }
        if write_file_atomically(&file, patched.as_bytes(), None).is_err() {
            return;
        }
        if let Ok(parsed) = parse_toml_file(&patched, Self::VERSION) {
            self.tables[ProjectFileKind::Shared.index()] = parsed;
        }
        self.write_failed = false;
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
