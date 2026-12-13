use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hikari_settings::tiered_presets::{
    NamedPreset, PresetsFile, TieredPresets, presets_of_rows, rows_of, tier_from_text, tier_text,
};
use hikari_settings::tiers::{ClashChoice, Tier, TieredName};
use hikari_settings::{FileStorage, SettingValue, Settings, ids};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};

/// Shift-times vs timing postprocessor preset family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresetCategory {
    Shift,
    Postprocessor,
}

impl PresetCategory {
    fn list_key(self) -> &'static str {
        match self {
            Self::Shift => ids::SHIFT_TIMES_PRESETS,
            Self::Postprocessor => ids::POSTPROCESSOR_PRESETS,
        }
    }

    fn active_key(self) -> &'static str {
        match self {
            Self::Shift => ids::SHIFT_TIMES_PRESET,
            Self::Postprocessor => ids::POSTPROCESSOR_PRESET,
        }
    }
}

/// Active numeric values applied from shift-times / postprocessor presets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShiftSettings {
    pub time_ms: i64,
    pub lead_in: i64,
    pub lead_out: i64,
}

/// One UI row describing a preset's name, tier, and whether a Project entry hides it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetRow {
    pub tier: Tier,
    pub name: String,
    pub hidden: bool,
}

impl PresetRow {
    pub fn key(&self) -> String {
        let base = format!("{}:{}", tier_text(self.tier), self.name);
        if self.hidden {
            format!("{base} (hidden)")
        } else {
            base
        }
    }
}

impl From<TieredName> for PresetRow {
    fn from(value: TieredName) -> Self {
        Self {
            tier: value.tier,
            name: value.name,
            hidden: value.hidden,
        }
    }
}

/// Manages Shift Times and Postprocessor presets across Project (`.hikari/presets.toml`) and Mine
/// (`settings.toml`) tiers with clash resolution and active-tier resolution.
pub struct TieredShiftPresetStore<'a> {
    store: &'a mut Settings<FileStorage>,
    project_root: Option<PathBuf>,
    settings: ShiftSettings,
    shift_tier: Option<Tier>,
    postprocessor_tier: Option<Tier>,
}

impl<'a> TieredShiftPresetStore<'a> {
    pub fn new(store: &'a mut Settings<FileStorage>) -> Self {
        Self {
            store,
            project_root: None,
            settings: ShiftSettings::default(),
            shift_tier: None,
            postprocessor_tier: None,
        }
    }

    pub fn has_project(&self) -> bool {
        self.project_root.is_some()
    }

    pub fn set_project_root(&mut self, root: Option<PathBuf>) {
        self.project_root = root;
        self.shift_tier = None;
        self.postprocessor_tier = None;
    }

    pub fn settings(&self) -> &ShiftSettings {
        &self.settings
    }

    pub fn set_time_ms(&mut self, time_ms: i64) {
        self.settings.time_ms = time_ms;
    }

    pub fn set_lead_in(&mut self, lead_in: i64) {
        self.settings.lead_in = lead_in;
    }

    fn load_tiered(&self, category: PresetCategory) -> TieredPresets {
        let key = category.list_key();
        let mut tiered = TieredPresets::default();
        if let Some(root) = &self.project_root {
            let file = PresetsFile::open(root.clone());
            for preset in presets_of_rows(&file.list(key)) {
                tiered.save(Tier::Project, preset);
            }
        }
        for preset in presets_of_rows(&self.store.list(key)) {
            tiered.save(Tier::Mine, preset);
        }
        tiered
    }

    fn persist_tier(
        &mut self,
        category: PresetCategory,
        tier: Tier,
        tiered: &TieredPresets,
    ) -> bool {
        let rows = rows_of(tiered.of(tier));
        match tier {
            Tier::Project => {
                let Some(root) = &self.project_root else {
                    return self.persist_tier(category, Tier::Mine, tiered);
                };
                PresetsFile::open(root.clone()).set(category.list_key(), &rows)
            }
            Tier::Mine => {
                let _ = self
                    .store
                    .set(category.list_key(), SettingValue::List(rows));
                self.store.storage_mut().flush()
            }
        }
    }

    pub fn rows(&self, category: PresetCategory) -> Vec<PresetRow> {
        self.load_tiered(category)
            .rows()
            .into_iter()
            .map(PresetRow::from)
            .collect()
    }

    pub fn visible_names(&self, category: PresetCategory) -> Vec<String> {
        self.rows(category)
            .into_iter()
            .filter(|r| !r.hidden)
            .map(|r| r.name)
            .collect()
    }

    pub fn active_tier(&self, category: PresetCategory) -> Option<Tier> {
        let override_tier = match category {
            PresetCategory::Shift => self.shift_tier,
            PresetCategory::Postprocessor => self.postprocessor_tier,
        };
        if override_tier.is_some() {
            return override_tier;
        }
        let active_name = self.store.text(category.active_key());
        if active_name.is_empty() {
            return None;
        }
        self.load_tiered(category).find(&active_name, None)
    }

    pub fn apply(&mut self, category: PresetCategory, name: &str, tier: Option<Tier>) -> bool {
        let tiered = self.load_tiered(category);
        let Some(resolved_tier) = tiered.find(name, tier) else {
            return false;
        };
        let Some(preset) = tiered.preset(name, Some(resolved_tier)) else {
            return false;
        };
        if let Some(ms) = preset.values.get("timeMs").and_then(JsonValue::as_i64) {
            self.settings.time_ms = ms;
        }
        if let Some(lead_in) = preset.values.get("leadIn").and_then(JsonValue::as_i64) {
            self.settings.lead_in = lead_in;
        }
        if let Some(lead_out) = preset.values.get("leadOut").and_then(JsonValue::as_i64) {
            self.settings.lead_out = lead_out;
        }
        match category {
            PresetCategory::Shift => self.shift_tier = Some(resolved_tier),
            PresetCategory::Postprocessor => self.postprocessor_tier = Some(resolved_tier),
        }
        let _ = self
            .store
            .set(category.active_key(), SettingValue::Text(name.to_owned()));
        true
    }

    pub fn save(&mut self, category: PresetCategory, name: &str, requested_tier: Tier) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let effective_tier = if requested_tier == Tier::Project && !self.has_project() {
            Tier::Mine
        } else {
            requested_tier
        };
        let mut values = JsonMap::new();
        match category {
            PresetCategory::Shift => {
                values.insert("timeMs".to_owned(), JsonValue::from(self.settings.time_ms));
            }
            PresetCategory::Postprocessor => {
                values.insert("leadIn".to_owned(), JsonValue::from(self.settings.lead_in));
                values.insert(
                    "leadOut".to_owned(),
                    JsonValue::from(self.settings.lead_out),
                );
            }
        }
        let mut tiered = self.load_tiered(category);
        tiered.save(
            effective_tier,
            NamedPreset {
                name: trimmed.to_owned(),
                values,
            },
        );
        if !self.persist_tier(category, effective_tier, &tiered) {
            return false;
        }
        match category {
            PresetCategory::Shift => self.shift_tier = Some(effective_tier),
            PresetCategory::Postprocessor => self.postprocessor_tier = Some(effective_tier),
        }
        let _ = self.store.set(
            category.active_key(),
            SettingValue::Text(trimmed.to_owned()),
        );
        true
    }

    pub fn rename(&mut self, category: PresetCategory, from: &str, to: &str, tier: Tier) -> bool {
        let tiered_check = self.load_tiered(category);
        if tiered_check.hidden(from, tier) {
            return false;
        }
        let mut tiered = tiered_check;
        if !tiered.rename(tier, from, to) {
            return false;
        }
        self.persist_tier(category, tier, &tiered)
    }

    pub fn delete(&mut self, category: PresetCategory, name: &str, tier: Tier) -> bool {
        let mut tiered = self.load_tiered(category);
        if tiered.hidden(name, tier) {
            return false;
        }
        if !tiered.remove(tier, name) {
            return false;
        }
        self.persist_tier(category, tier, &tiered)
    }

    pub fn clash(&self, category: PresetCategory, name: &str, from: Tier) -> Option<String> {
        self.load_tiered(category).clash(name, from)
    }

    pub fn copy_to_other_tier(
        &mut self,
        category: PresetCategory,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
    ) -> Option<String> {
        let mut tiered = self.load_tiered(category);
        let landed = tiered.send(name, from, choice, false)?;
        let to = match from {
            Tier::Project => Tier::Mine,
            Tier::Mine => Tier::Project,
        };
        self.persist_tier(category, to, &tiered).then_some(landed)
    }

    pub fn move_to_other_tier(
        &mut self,
        category: PresetCategory,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
    ) -> Option<String> {
        let mut tiered = self.load_tiered(category);
        let landed = tiered.send(name, from, choice, true)?;
        let to = match from {
            Tier::Project => Tier::Mine,
            Tier::Mine => Tier::Project,
        };
        let ok_to = self.persist_tier(category, to, &tiered);
        let ok_from = self.persist_tier(category, from, &tiered);
        (ok_to && ok_from).then_some(landed)
    }

    pub fn set_timing_preset(&mut self, name: &str) {
        let _ = self.store.set(
            ids::POSTPROCESSOR_TIMING_PRESET,
            SettingValue::Text(name.to_owned()),
        );
    }

    pub fn timing_preset(&self) -> String {
        self.store.text(ids::POSTPROCESSOR_TIMING_PRESET)
    }
}

/// One step in a saved export recipe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportRecipeStep {
    pub id: String,
    pub enabled: bool,
    #[serde(default)]
    pub options: BTreeMap<String, JsonValue>,
}

/// Ordered sequence of export filter/Lua steps saved as a recipe.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExportRecipe {
    pub steps: Vec<ExportRecipeStep>,
}

impl ExportRecipe {
    pub fn to_json_value(&self) -> JsonValue {
        serde_json::to_value(&self.steps).unwrap_or(JsonValue::Array(Vec::new()))
    }

    pub fn from_json_value(value: &JsonValue) -> Self {
        let steps = serde_json::from_value(value.clone()).unwrap_or_default();
        Self { steps }
    }
}

/// Export recipes stored across Project (`.hikari/presets.toml`) and Mine (`settings.toml`) tiers.
pub struct TieredExportRecipes<'a> {
    store: &'a mut Settings<FileStorage>,
    project_root: Option<PathBuf>,
}

impl<'a> TieredExportRecipes<'a> {
    pub fn new(store: &'a mut Settings<FileStorage>) -> Self {
        Self {
            store,
            project_root: None,
        }
    }

    pub fn set_project_root(&mut self, root: Option<PathBuf>) {
        self.project_root = root;
    }

    fn load_tiered(&self) -> TieredPresets {
        let mut tiered = TieredPresets::default();
        if let Some(root) = &self.project_root {
            for preset in
                presets_of_rows(&PresetsFile::open(root.clone()).list(ids::EXPORT_RECIPES))
            {
                tiered.save(Tier::Project, preset);
            }
        }
        for preset in presets_of_rows(&self.store.list(ids::EXPORT_RECIPES)) {
            tiered.save(Tier::Mine, preset);
        }
        tiered
    }

    fn persist_tier(&mut self, tier: Tier, tiered: &TieredPresets) -> bool {
        let rows = rows_of(tiered.of(tier));
        match tier {
            Tier::Project => {
                let Some(root) = &self.project_root else {
                    return self.persist_tier(Tier::Mine, tiered);
                };
                PresetsFile::open(root.clone()).set(ids::EXPORT_RECIPES, &rows)
            }
            Tier::Mine => {
                let _ = self
                    .store
                    .set(ids::EXPORT_RECIPES, SettingValue::List(rows));
                self.store.storage_mut().flush()
            }
        }
    }

    pub fn rows(&self) -> Vec<PresetRow> {
        self.load_tiered()
            .rows()
            .into_iter()
            .map(PresetRow::from)
            .collect()
    }

    pub fn recipe(&self, name: &str, tier: Option<Tier>) -> Option<ExportRecipe> {
        let tiered = self.load_tiered();
        let preset = tiered.preset(name, tier)?;
        let steps_val = preset
            .values
            .get("steps")
            .cloned()
            .unwrap_or(JsonValue::Array(Vec::new()));
        Some(ExportRecipe::from_json_value(&steps_val))
    }

    pub fn save(&mut self, name: &str, requested_tier: Tier, recipe: &ExportRecipe) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let tier = if requested_tier == Tier::Project && self.project_root.is_none() {
            Tier::Mine
        } else {
            requested_tier
        };
        let mut values = JsonMap::new();
        values.insert("steps".to_owned(), recipe.to_json_value());
        let mut tiered = self.load_tiered();
        tiered.save(
            tier,
            NamedPreset {
                name: trimmed.to_owned(),
                values,
            },
        );
        self.persist_tier(tier, &tiered)
    }

    pub fn rename(&mut self, tier: Tier, from: &str, to: &str) -> bool {
        let trimmed = to.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut tiered = self.load_tiered();
        if !tiered.rename(tier, from, trimmed) {
            return false;
        }
        self.persist_tier(tier, &tiered)
    }

    pub fn remove(&mut self, name: &str, tier: Tier) -> bool {
        let mut tiered = self.load_tiered();
        if !tiered.remove(tier, name) {
            return false;
        }
        self.persist_tier(tier, &tiered)
    }
}

/// Per-dialog-key automation dialog presets stored across Project and Mine tiers.
pub struct TieredDialogPresets<'a> {
    store: &'a mut Settings<FileStorage>,
    project_root: Option<PathBuf>,
}

impl<'a> TieredDialogPresets<'a> {
    pub fn new(store: &'a mut Settings<FileStorage>) -> Self {
        Self {
            store,
            project_root: None,
        }
    }

    pub fn set_project_root(&mut self, root: Option<PathBuf>) {
        self.project_root = root;
    }

    fn parse_map(rows: &[String]) -> BTreeMap<String, Vec<NamedPreset>> {
        let mut map = BTreeMap::new();
        for row in rows {
            let Some((key, json_array)) = row.split_once('\t') else {
                continue;
            };
            let Ok(JsonValue::Array(items)) = serde_json::from_str::<JsonValue>(json_array) else {
                continue;
            };
            let parsed = hikari_settings::tiered_presets::presets_of(&items);
            if !parsed.is_empty() {
                map.insert(key.to_owned(), parsed);
            }
        }
        map
    }

    fn serialize_map(map: &BTreeMap<String, Vec<NamedPreset>>) -> Vec<String> {
        let mut rows = Vec::new();
        for (key, presets) in map {
            if presets.is_empty() {
                continue;
            }
            let array = JsonValue::Array(hikari_settings::tiered_presets::json_of(presets));
            if let Ok(text) = serde_json::to_string(&array) {
                rows.push(format!("{key}\t{text}"));
            }
        }
        rows
    }

    fn load_for_key(&self, dialog_key: &str) -> TieredPresets {
        let mut tiered = TieredPresets::default();
        if let Some(root) = &self.project_root {
            let proj_rows = PresetsFile::open(root.clone()).list(ids::AUTOMATION_DIALOG_PRESETS);
            if let Some(list) = Self::parse_map(&proj_rows).remove(dialog_key) {
                for p in list {
                    tiered.save(Tier::Project, p);
                }
            }
        }
        let mine_rows = self.store.list(ids::AUTOMATION_DIALOG_PRESETS);
        if let Some(list) = Self::parse_map(&mine_rows).remove(dialog_key) {
            for p in list {
                tiered.save(Tier::Mine, p);
            }
        }
        tiered
    }

    fn persist_for_key(&mut self, dialog_key: &str, tier: Tier, presets: &[NamedPreset]) -> bool {
        match tier {
            Tier::Project => {
                let Some(root) = &self.project_root else {
                    return false;
                };
                let mut file = PresetsFile::open(root.clone());
                let mut map = Self::parse_map(&file.list(ids::AUTOMATION_DIALOG_PRESETS));
                if presets.is_empty() {
                    map.remove(dialog_key);
                } else {
                    map.insert(dialog_key.to_owned(), presets.to_vec());
                }
                file.set(ids::AUTOMATION_DIALOG_PRESETS, &Self::serialize_map(&map))
            }
            Tier::Mine => {
                let mut map = Self::parse_map(&self.store.list(ids::AUTOMATION_DIALOG_PRESETS));
                if presets.is_empty() {
                    map.remove(dialog_key);
                } else {
                    map.insert(dialog_key.to_owned(), presets.to_vec());
                }
                let _ = self.store.set(
                    ids::AUTOMATION_DIALOG_PRESETS,
                    SettingValue::List(Self::serialize_map(&map)),
                );
                self.store.storage_mut().flush()
            }
        }
    }

    pub fn save_preset(
        &mut self,
        dialog_key: &str,
        name: &str,
        values: JsonMap<String, JsonValue>,
        tier: Tier,
    ) -> bool {
        if tier == Tier::Project && self.project_root.is_none() {
            return false;
        }
        let mut tiered = self.load_for_key(dialog_key);
        tiered.save(
            tier,
            NamedPreset {
                name: name.to_owned(),
                values,
            },
        );
        self.persist_for_key(dialog_key, tier, tiered.of(tier))
    }

    pub fn preset_rows(&self, dialog_key: &str) -> Vec<PresetRow> {
        self.load_for_key(dialog_key)
            .rows()
            .into_iter()
            .map(PresetRow::from)
            .collect()
    }

    pub fn visible_names(&self, dialog_key: &str) -> Vec<String> {
        self.preset_rows(dialog_key)
            .into_iter()
            .filter(|r| !r.hidden)
            .map(|r| r.name)
            .collect()
    }

    pub fn preset(
        &self,
        dialog_key: &str,
        name: &str,
        tier: Option<Tier>,
    ) -> Option<JsonMap<String, JsonValue>> {
        self.load_for_key(dialog_key)
            .preset(name, tier)
            .map(|p| p.values.clone())
    }

    pub fn delete_preset(&mut self, dialog_key: &str, name: &str, tier: Tier) -> bool {
        let mut tiered = self.load_for_key(dialog_key);
        if tiered.hidden(name, tier) {
            return false;
        }
        if !tiered.remove(tier, name) {
            return false;
        }
        self.persist_for_key(dialog_key, tier, tiered.of(tier))
    }

    pub fn preset_clash(&self, dialog_key: &str, name: &str, from: Tier) -> Option<String> {
        self.load_for_key(dialog_key).clash(name, from)
    }

    pub fn send_preset(
        &mut self,
        dialog_key: &str,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
        move_item: bool,
    ) -> Option<String> {
        let mut tiered = self.load_for_key(dialog_key);
        let landed = tiered.send(name, from, choice, move_item)?;
        let to = match from {
            Tier::Project => Tier::Mine,
            Tier::Mine => Tier::Project,
        };
        let ok_to = self.persist_for_key(dialog_key, to, tiered.of(to));
        let ok_from = if move_item {
            self.persist_for_key(dialog_key, from, tiered.of(from))
        } else {
            true
        };
        (ok_to && ok_from).then_some(landed)
    }
}

/// Parses a `"project"` / `"mine"` tier label.
pub fn parse_tier(text: &str) -> Option<Tier> {
    tier_from_text(text)
}

/// Reads all preset names from a `.hikari/presets.toml` list key.
pub fn project_preset_names(project_root: &Path, key: &str) -> Vec<String> {
    presets_of_rows(&PresetsFile::open(project_root).list(key))
        .into_iter()
        .map(|p| p.name)
        .collect()
}
