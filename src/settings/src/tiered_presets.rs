use crate::files::{
    dialog_preset_rows, dialog_preset_table, format_toml_document, parse_toml_document,
    setting_from_toml, toml_erase, toml_node, toml_put_value,
};
use crate::owned_file::{read_owned_file, write_in_project};
use crate::tiers::{
    ClashAction, ClashChoice, HasTierMark, Tier, TieredName, hide_by_name, items_in, landing_name,
    landing_name_by, other_tier, project_path_of, resolve_by_name,
};
use crate::value::SettingValue;
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const DIALOG_PRESETS_SETTING: &str = "automation.dialogPresets";

/// One named preset stored as `{"name": "...", "values": {...}}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedPreset {
    pub name: String,
    pub values: JsonMap<String, JsonValue>,
}

impl NamedPreset {
    pub fn from_fields(name: impl Into<String>, fields: &[(&str, SettingValue)]) -> Self {
        let mut values = JsonMap::new();
        for (key, val) in fields {
            let json = match val {
                SettingValue::Bool(b) => JsonValue::Bool(*b),
                SettingValue::Int(n) => JsonValue::from(*n),
                SettingValue::Text(s) => JsonValue::String(s.clone()),
                SettingValue::List(list) => {
                    JsonValue::Array(list.iter().cloned().map(JsonValue::String).collect())
                }
            };
            values.insert((*key).to_owned(), json);
        }
        Self {
            name: name.into(),
            values,
        }
    }

    pub fn field_bool(&self, key: &str) -> Option<bool> {
        self.values.get(key).and_then(JsonValue::as_bool)
    }

    pub fn field_i64(&self, key: &str) -> Option<i64> {
        self.values.get(key).and_then(JsonValue::as_i64)
    }

    pub fn field_str(&self, key: &str) -> Option<&str> {
        self.values.get(key).and_then(JsonValue::as_str)
    }
}

/// Parses `[{"name", "values"}]`, dropping nameless entries.
pub fn presets_of(stored: &[JsonValue]) -> Vec<NamedPreset> {
    let mut out = Vec::new();
    for entry in stored {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(name) = obj.get("name").and_then(JsonValue::as_str) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let values = obj
            .get("values")
            .and_then(JsonValue::as_object)
            .cloned()
            .unwrap_or_default();
        out.push(NamedPreset {
            name: name.to_owned(),
            values,
        });
    }
    out
}

pub fn json_of(presets: &[NamedPreset]) -> Vec<JsonValue> {
    presets
        .iter()
        .map(|preset| {
            let mut obj = JsonMap::new();
            obj.insert("name".to_owned(), JsonValue::String(preset.name.clone()));
            obj.insert(
                "values".to_owned(),
                JsonValue::Object(preset.values.clone()),
            );
            JsonValue::Object(obj)
        })
        .collect()
}

/// Parses a `StringList` setting's rows (one compact JSON preset per entry).
pub fn presets_of_rows(rows: &[String]) -> Vec<NamedPreset> {
    let values: Vec<JsonValue> = rows
        .iter()
        .filter_map(|row| serde_json::from_str::<JsonValue>(row).ok())
        .collect();
    presets_of(&values)
}

pub fn rows_of(presets: &[NamedPreset]) -> Vec<String> {
    json_of(presets)
        .into_iter()
        .filter_map(|value| serde_json::to_string(&value).ok())
        .collect()
}

/// Named preset list with a Project tier hiding Mine entries of the same name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TieredPresets {
    project: Vec<NamedPreset>,
    mine: Vec<NamedPreset>,
}

impl TieredPresets {
    pub fn of(&self, tier: Tier) -> &[NamedPreset] {
        match tier {
            Tier::Project => &self.project,
            Tier::Mine => &self.mine,
        }
    }

    pub fn of_mut(&mut self, tier: Tier) -> &mut Vec<NamedPreset> {
        match tier {
            Tier::Project => &mut self.project,
            Tier::Mine => &mut self.mine,
        }
    }

    pub fn rows(&self) -> Vec<TieredName> {
        let project: Vec<&str> = self.project.iter().map(|p| p.name.as_str()).collect();
        let mine: Vec<&str> = self.mine.iter().map(|p| p.name.as_str()).collect();
        hide_by_name(&project, &mine)
    }

    pub fn find(&self, name: &str, tier: Option<Tier>) -> Option<Tier> {
        if let Some(t) = tier {
            return self.of(t).iter().any(|p| p.name == name).then_some(t);
        }
        let project: Vec<&str> = self.project.iter().map(|p| p.name.as_str()).collect();
        let mine: Vec<&str> = self.mine.iter().map(|p| p.name.as_str()).collect();
        resolve_by_name(&project, &mine, name)
    }

    pub fn preset(&self, name: &str, tier: Option<Tier>) -> Option<&NamedPreset> {
        let at = self.find(name, tier)?;
        self.of(at).iter().find(|p| p.name == name)
    }

    pub fn hidden(&self, name: &str, tier: Tier) -> bool {
        tier == Tier::Mine && self.project.iter().any(|p| p.name == name)
    }

    /// Replaces a preset of the same name in `tier`, or appends it.
    pub fn save(&mut self, tier: Tier, preset: NamedPreset) {
        let list = self.of_mut(tier);
        if let Some(existing) = list.iter_mut().find(|p| p.name == preset.name) {
            *existing = preset;
        } else {
            list.push(preset);
        }
    }

    /// Renames `from` to `to` within `tier`; returns `false` if missing or `to` is taken.
    pub fn rename(&mut self, tier: Tier, from: &str, to: &str) -> bool {
        let list = self.of_mut(tier);
        if to != from && list.iter().any(|p| p.name == to) {
            return false;
        }
        let Some(existing) = list.iter_mut().find(|p| p.name == from) else {
            return false;
        };
        existing.name = to.to_owned();
        true
    }

    pub fn remove(&mut self, tier: Tier, name: &str) -> bool {
        let list = self.of_mut(tier);
        let before = list.len();
        list.retain(|p| p.name != name);
        list.len() < before
    }

    /// Suggested rename when the other tier already has `name`.
    pub fn clash(&self, name: &str, from: Tier) -> Option<String> {
        let target = self.of(other_tier(from));
        if !target.iter().any(|p| p.name == name) {
            return None;
        }
        let taken: Vec<&str> = target.iter().map(|p| p.name.as_str()).collect();
        let choice = ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        };
        Some(landing_name(&taken, name, &choice).unwrap_or_else(|| name.to_owned()))
    }

    /// Copies or moves `name` to the other tier, returning its landed name or `None` when skipped.
    pub fn send(
        &mut self,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
        move_item: bool,
    ) -> Option<String> {
        let values = self.preset(name, Some(from))?.values.clone();
        let to = other_tier(from);
        let taken: Vec<String> = self.of(to).iter().map(|p| p.name.clone()).collect();
        let landed = landing_name(&taken, name, choice)?;
        if move_item {
            self.remove(from, name);
        }
        self.save(
            to,
            NamedPreset {
                name: landed.clone(),
                values,
            },
        );
        Some(landed)
    }
}

pub const fn tier_text(tier: Tier) -> &'static str {
    match tier {
        Tier::Project => "project",
        Tier::Mine => "mine",
    }
}

pub fn tier_from_text(text: &str) -> Option<Tier> {
    match text {
        "project" => Some(Tier::Project),
        "mine" => Some(Tier::Mine),
        _ => None,
    }
}

/// The tier remembered for `bucket` in `workspace.saveTiers` rows (`"<bucket>\t<tier>"`).
pub fn remembered_save_tier(rows: &[String], bucket: &str) -> Option<Tier> {
    rows.iter().find_map(|row| {
        row.strip_prefix(bucket)
            .and_then(|rest| rest.strip_prefix('\t'))
            .and_then(tier_from_text)
    })
}

/// `rows` with `bucket`'s `workspace.saveTiers` row replaced by `tier`.
pub fn remember_save_tier(mut rows: Vec<String>, bucket: &str, tier: Tier) -> Vec<String> {
    let prefix = format!("{bucket}\t");
    rows.retain(|row| !row.starts_with(&prefix));
    rows.push(format!("{prefix}{}", tier_text(tier)));
    rows
}

/// Suggested free name in the opposite tier for a clash review row.
pub fn tier_clash_suggestion<T: HasTierMark + Clone>(
    all: &[T],
    current: &T,
    mut name_of: impl FnMut(&T) -> &str,
    same: impl FnMut(&str, &str) -> bool,
) -> String {
    let taken: Vec<String> = items_in(all, other_tier(current.tier_mark().tier))
        .iter()
        .map(|item| name_of(item).to_owned())
        .collect();
    let current_name = name_of(current).to_owned();
    let choice = ClashChoice {
        action: ClashAction::Rename,
        new_name: String::new(),
    };
    landing_name_by(&taken, &current_name, &choice, same).unwrap_or(current_name)
}

/// Project presets store (`.hikari/presets.toml`) created lazily on first write.
#[derive(Debug, Clone)]
pub struct PresetsFile {
    root: PathBuf,
    table: toml::Table,
    readable: bool,
}

impl PresetsFile {
    pub const VERSION: i64 = 1;

    /// Opens the Project's presets file; an empty root represents no active Project.
    pub fn open(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        let table = read_table(&root);
        Self {
            readable: table.is_some(),
            table: table.unwrap_or_default(),
            root,
        }
    }

    /// `false` when there is a file that can't be read; it is left as it is and never written.
    pub fn is_readable(&self) -> bool {
        self.readable
    }

    pub fn empty() -> Self {
        Self::open(Path::new(""))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self) -> Option<PathBuf> {
        project_path_of("shiftPresets", &self.root)
    }

    pub fn list(&self, id: &str) -> Vec<String> {
        let Some(node) = toml_node(&self.table, id) else {
            return Vec::new();
        };
        if id == DIALOG_PRESETS_SETTING
            && let Some(tbl) = node.as_table()
        {
            return dialog_preset_rows(tbl);
        }
        if let Some(SettingValue::List(list)) = setting_from_toml(node) {
            return list;
        }
        Vec::new()
    }

    /// Changes one list of the file as it is on disk now; [`Self::list`] keeps giving the others as
    /// they were when the file was opened.
    pub fn set(&mut self, id: &str, rows: &[String]) -> bool {
        if self.root.as_os_str().is_empty() {
            return false;
        }
        let (Some(path), Some(mut updated)) = (self.path(), read_table(&self.root)) else {
            return false;
        };
        put_rows(&mut updated, id, rows);
        let formatted = format_toml_document(&updated, Self::VERSION);
        if write_in_project(&self.root, &path, formatted.as_bytes()).is_err() {
            return false;
        }
        if self.readable {
            put_rows(&mut self.table, id, rows);
        } else {
            self.table = updated;
            self.readable = true;
        }
        true
    }
}

fn put_rows(table: &mut toml::Table, id: &str, rows: &[String]) {
    if rows.is_empty() {
        toml_erase(table, id);
    } else if id == DIALOG_PRESETS_SETTING
        && let Some(presets) = dialog_preset_table(rows)
    {
        toml_put_value(table, id, toml::Value::Table(presets));
    } else {
        let rows = rows.iter().cloned().map(toml::Value::String).collect();
        toml_put_value(table, id, toml::Value::Array(rows));
    }
}

fn read_table(root: &Path) -> Option<toml::Table> {
    let path = (!root.as_os_str().is_empty())
        .then(|| project_path_of("shiftPresets", root))
        .flatten();
    let Some(path) = path else {
        return Some(toml::Table::new());
    };
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(toml::Table::new()),
        _ => parse_toml_document(&read_owned_file(&path)?, PresetsFile::VERSION).ok(),
    }
}
