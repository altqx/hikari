use crate::project_windows::{
    MAX_PROJECT_FILE_BYTES, PROJECT_FOLDER_NAME, ProjectWindowsCoordinator,
    canonical_existing_path as canonical_if_exists, is_folder_trusted, project_display_name,
    read_bounded_bytes, read_bounded_string, settings_window_id,
};
use crate::windows::ShellWindowId;
use hikari_document::{Command, DocumentId, DocumentSession, DraftChange};
use hikari_i18n::FluentArgs;
use hikari_settings::{
    ClashAction, ClashChoice, NamedPreset, PresetsFile, SettingValue, Tier, TieredName,
    TieredPresets, WindowId, find_setting, hide_by_name, ids, landing_name_by, load_project_file,
    other_tier, presets_of_rows, project_may_set, rows_of, tier_from_text, tier_text,
    write_file_atomically,
};
use hikari_subtitle::{Record, SectionKind};
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// One pending Script Info change presented by the save confirmation dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptInfoChangeRow {
    pub setting_id: String,
    pub ass_key: String,
    pub old_value: String,
    pub new_value: String,
    pub checked: bool,
}

/// Modal state shown before saving when `scriptProperties.askForChange` is enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptInfoOnSaveDialogState {
    pub window: ShellWindowId,
    pub document: DocumentId,
    pub rows: Vec<ScriptInfoChangeRow>,
}

/// User action taken on `ScriptInfoOnSaveDialogState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptInfoOnSaveAction {
    Cancel,
    Skip,
    Ok,
}

/// Setting type declared in a plugin manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginSettingKind {
    Integer,
    String,
    Choice(Vec<(String, String)>),
    List,
    Secret,
}

/// One setting descriptor belonging to an installed plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginManifestSetting {
    pub id: String,
    pub title: String,
    pub kind: PluginSettingKind,
    pub default: JsonValue,
    pub projectable: bool,
}

/// One installed plugin's manifest metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPluginManifest {
    pub id: String,
    pub settings: Vec<PluginManifestSetting>,
}

/// One project-tab plugin setting row for a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPluginSettingRow {
    pub id: String,
    pub title: String,
    pub project: Option<JsonValue>,
}

/// Summary of plugins referenced by a window's `.hikari/project.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPluginsSummary {
    pub trusted: bool,
    pub named: Vec<String>,
    pub missing: Vec<String>,
}

/// Trust banner state for a project window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectTrustBarState {
    pub visible: bool,
    pub dismissed: bool,
    pub reasons: Vec<String>,
    pub text: String,
}

/// Credential-leak warning banner state when a literal secret appears in `project.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectKeyValuesBarState {
    pub visible: bool,
    pub providers: Vec<String>,
    pub text: String,
}

/// One row displayed on the Project AI keys page (never includes the secret value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectAiKeyRow {
    pub id: String,
    pub used: String,
    pub from: String,
}

/// Summary of Project AI keys state for a window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectAiKeysPageState {
    pub visible: bool,
    pub credentials_create_visible: bool,
    pub credentials_open_visible: bool,
    pub rows: Vec<ProjectAiKeyRow>,
}

/// Result of resolving a font family against a window's project font folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontResolutionResult {
    pub kind: String,
    pub file: Option<PathBuf>,
}

/// Outcome of running the Font Collector check on a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontCollectorCheckReport {
    pub directory: Option<PathBuf>,
    pub done: bool,
    pub log_text: String,
}

/// Style catalog manager picker & dialog layout snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleManagerSnapshot {
    pub has_project: bool,
    pub catalog: String,
    pub catalog_tier: String,
    pub catalog_tier_label: String,
    pub catalog_read_only: bool,
    pub catalog_hidden_banner: bool,
    pub store_commands_enabled: bool,
    pub tier_menu_button_visible: bool,
    pub store_styles: Vec<String>,
    pub rows: Vec<TieredName>,
    pub picker_width_px: f32,
    pub max_label_width_px: f32,
    pub padding_px: f32,
    pub any_row_truncated: bool,
}

/// Clash review dialog state shared by style catalogs, font catalogs, layouts, and shift presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierClashRow {
    pub name: String,
    pub suggestion: String,
    pub action: ClashAction,
    pub new_name: String,
}

/// Keyboard-driven tier menu state (Manage Layouts / Font Catalogs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierMenuDialogState {
    pub more_options_text: String,
    pub rename_text: String,
    pub more_options_tab_focus: bool,
    pub list_has_focus: bool,
    pub menu_visible: bool,
}

/// Key event understood by `TierMenuDialogState::handle_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TierMenuKey {
    ShiftF10,
    ContextMenu,
    Escape,
}

/// One shape preset in visual tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectShapePreset {
    pub name: String,
    pub path: String,
    pub origin_x: i32,
    pub origin_y: i32,
}

/// One tag preset in visual tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTagPreset {
    pub name: String,
    pub tag: String,
}

/// Shift-Times preset toolbar & menu UI state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShiftPresetUiState {
    pub has_project: bool,
    pub time_ms: i64,
    pub tier_text: String,
    pub tier_label: String,
    pub rename_enabled: bool,
    pub delete_enabled: bool,
    pub copy_to_tier_text: String,
    pub more_options_text: String,
    pub menu_items: Vec<String>,
    pub save_button_text: String,
}

/// One recent-project entry shown on the Home surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentProjectRow {
    pub path: PathBuf,
    pub name: String,
    pub missing: bool,
}

/// Per-window idle task queue that pauses while hidden and drops pending work when closed.
pub(crate) struct WindowIdleRunner {
    pub running: bool,
    pub visible: bool,
    pub closed: bool,
    pub tasks: Vec<Box<dyn FnOnce()>>,
}

impl Default for WindowIdleRunner {
    fn default() -> Self {
        Self {
            running: true,
            visible: true,
            closed: false,
            tasks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct StyleCatalogChoice {
    name: String,
    tier: Tier,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ShiftPresetChoice {
    name: String,
    tier: Tier,
    time_ms: i64,
}

pub(crate) struct ProjectTiersState {
    pub script_info_dialog: Option<ScriptInfoOnSaveDialogState>,
    pub installed_plugins: BTreeMap<String, InstalledPluginManifest>,
    pub keychain: HashMap<String, String>,
    pub env_overrides: HashMap<String, String>,
    pub trust_dismissed: HashSet<ShellWindowId>,
    pub active_style_catalog: StyleCatalogChoice,
    pub font_catalogs_mine: BTreeMap<String, Vec<String>>,
    pub font_catalogs_project: BTreeMap<String, Vec<String>>,
    pub layouts_mine: BTreeMap<String, JsonValue>,
    pub layouts_project: BTreeMap<String, JsonValue>,
    pub active_layout: String,
    pub shift_choice: ShiftPresetChoice,
    pub shift_mine_presets: Vec<NamedPreset>,
    pub idle_runners: HashMap<ShellWindowId, WindowIdleRunner>,
}

impl Default for ProjectTiersState {
    fn default() -> Self {
        let mut idle_runners = HashMap::new();
        idle_runners.insert(ShellWindowId(0), WindowIdleRunner::default());
        Self {
            script_info_dialog: None,
            installed_plugins: BTreeMap::new(),
            keychain: HashMap::new(),
            env_overrides: HashMap::new(),
            trust_dismissed: HashSet::new(),
            active_style_catalog: StyleCatalogChoice {
                name: "Default".to_owned(),
                tier: Tier::Mine,
            },
            font_catalogs_mine: BTreeMap::new(),
            font_catalogs_project: BTreeMap::new(),
            layouts_mine: BTreeMap::new(),
            layouts_project: BTreeMap::new(),
            active_layout: String::new(),
            shift_choice: ShiftPresetChoice::default(),
            shift_mine_presets: Vec::new(),
            idle_runners,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectAiKeySpec {
    id: String,
    env: Option<String>,
    entry: Option<String>,
    raw_secret: Option<String>,
}

const SCRIPT_INFO_FIELDS: [(&str, &str, &str); 6] = [
    (
        ids::SCRIPT_PROPERTIES_TITLE,
        ids::SCRIPT_PROPERTIES_TITLE_ON,
        "Title",
    ),
    (
        ids::SCRIPT_PROPERTIES_SCRIPT,
        ids::SCRIPT_PROPERTIES_SCRIPT_ON,
        "Original Script",
    ),
    (
        ids::SCRIPT_PROPERTIES_TRANSLATION,
        ids::SCRIPT_PROPERTIES_TRANSLATION_ON,
        "Original Translation",
    ),
    (
        ids::SCRIPT_PROPERTIES_EDITING,
        ids::SCRIPT_PROPERTIES_EDITING_ON,
        "Original Editing",
    ),
    (
        ids::SCRIPT_PROPERTIES_TIMING,
        ids::SCRIPT_PROPERTIES_TIMING_ON,
        "Original Timing",
    ),
    (
        ids::SCRIPT_PROPERTIES_UPDATE,
        ids::SCRIPT_PROPERTIES_UPDATE_ON,
        "Script Updated By",
    ),
];

impl ProjectWindowsCoordinator {
    pub fn user_boolean(&self, id: &str) -> bool {
        self.settings.boolean(id, WindowId(u32::MAX))
    }

    pub fn set_env_override(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.tiers.env_overrides.insert(key.into(), value.into());
    }

    pub fn clear_env_override(&mut self, key: &str) {
        self.tiers.env_overrides.remove(key);
    }

    pub fn install_plugin(&mut self, manifest: InstalledPluginManifest) {
        self.tiers
            .installed_plugins
            .insert(manifest.id.clone(), manifest);
    }

    pub fn set_keychain_secret(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.tiers.keychain.insert(key.into(), value.into());
    }

    pub fn keychain_secret(&self, key: &str) -> Option<&str> {
        self.tiers.keychain.get(key).map(String::as_str)
    }

    pub fn set_user_plugin_setting(
        &mut self,
        plugin_id: &str,
        setting_id: &str,
        json_value: &str,
    ) -> Result<(), String> {
        let Some(manifest) = self.tiers.installed_plugins.get(plugin_id) else {
            return Err(plugin_id.to_owned());
        };
        let Some(def) = manifest.settings.iter().find(|s| s.id == setting_id) else {
            return Err(setting_id.to_owned());
        };
        let parsed: JsonValue = serde_json::from_str(json_value).map_err(|e| e.to_string())?;
        if def.kind == PluginSettingKind::Secret {
            let text = parsed
                .as_str()
                .ok_or_else(|| "string required".to_owned())?;
            self.tiers
                .keychain
                .insert(format!("plugin/{plugin_id}/{setting_id}"), text.to_owned());
        }
        Ok(())
    }

    pub fn reset_user_plugin_setting(&mut self, plugin_id: &str, setting_id: &str) {
        self.tiers
            .keychain
            .remove(&format!("plugin/{plugin_id}/{setting_id}"));
    }

    pub fn plugin_secret_value(&self, plugin_id: &str, setting_id: &str) -> Option<String> {
        self.tiers
            .keychain
            .get(&format!("plugin/{plugin_id}/{setting_id}"))
            .cloned()
    }

    pub fn pending_script_info_changes(
        &self,
        window: ShellWindowId,
        doc: DocumentId,
    ) -> Vec<ScriptInfoChangeRow> {
        let Some(session) = self.store.session(doc) else {
            return Vec::new();
        };
        let wid = settings_window_id(window);
        let mut rows = Vec::new();
        for (value_key, on_key, ass_key) in SCRIPT_INFO_FIELDS {
            if !self.settings.boolean(on_key, wid) {
                continue;
            }
            let desired = self.settings.text(value_key, wid);
            let current = session
                .document()
                .script_info(ass_key.as_bytes())
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            if current != desired {
                rows.push(ScriptInfoChangeRow {
                    setting_id: value_key.to_owned(),
                    ass_key: ass_key.to_owned(),
                    old_value: current,
                    new_value: desired,
                    checked: true,
                });
            }
        }
        rows
    }

    pub fn save_document_with_script_info(&mut self, doc: DocumentId) -> bool {
        let owner = self
            .window_containing_document(doc)
            .unwrap_or(self.active_window);
        let changes = self.pending_script_info_changes(owner, doc);
        self.apply_script_info_rows(doc, &changes);
        self.store.save_sync(doc, None, None, false).is_ok()
    }

    pub fn request_save_subtitles(&mut self, window: ShellWindowId) -> bool {
        let Some(doc) = self.window_active_document(window) else {
            return false;
        };
        let wid = settings_window_id(window);
        let changes = self.pending_script_info_changes(window, doc);
        if self
            .settings
            .boolean(ids::SCRIPT_PROPERTIES_ASK_FOR_CHANGE, wid)
            && !changes.is_empty()
        {
            self.tiers.script_info_dialog = Some(ScriptInfoOnSaveDialogState {
                window,
                document: doc,
                rows: changes,
            });
            return true;
        }
        self.apply_script_info_rows(doc, &changes);
        self.store.save_sync(doc, None, None, false).is_ok()
    }

    pub fn script_info_on_save_dialog(&self) -> Option<&ScriptInfoOnSaveDialogState> {
        self.tiers.script_info_dialog.as_ref()
    }

    pub fn toggle_script_info_dialog_row(&mut self, index: usize, checked: bool) -> bool {
        let Some(dialog) = self.tiers.script_info_dialog.as_mut() else {
            return false;
        };
        let Some(row) = dialog.rows.get_mut(index) else {
            return false;
        };
        row.checked = checked;
        true
    }

    pub fn answer_script_info_dialog(&mut self, action: ScriptInfoOnSaveAction) -> bool {
        let Some(dialog) = self.tiers.script_info_dialog.take() else {
            return false;
        };
        match action {
            ScriptInfoOnSaveAction::Cancel => true,
            ScriptInfoOnSaveAction::Skip => self
                .store
                .save_sync(dialog.document, None, None, false)
                .is_ok(),
            ScriptInfoOnSaveAction::Ok => {
                let checked: Vec<ScriptInfoChangeRow> =
                    dialog.rows.into_iter().filter(|r| r.checked).collect();
                self.apply_script_info_rows(dialog.document, &checked);
                self.store
                    .save_sync(dialog.document, None, None, false)
                    .is_ok()
            }
        }
    }

    fn apply_script_info_rows(&mut self, doc: DocumentId, rows: &[ScriptInfoChangeRow]) {
        if rows.is_empty() {
            return;
        }
        let Some(session) = self.store.session_mut(doc) else {
            return;
        };
        let pairs: Vec<(Vec<u8>, Vec<u8>)> = rows
            .iter()
            .map(|r| {
                (
                    r.ass_key.as_bytes().to_vec(),
                    r.new_value.as_bytes().to_vec(),
                )
            })
            .collect();
        let revision = session.revision();
        let cmd = Command::new(
            b"Script Info on Save".to_vec(),
            revision,
            std::collections::BTreeSet::new(),
            false,
            Box::new(move |d: &mut hikari_document::SubtitleDocument| {
                let mut changed = false;
                for (k, v) in &pairs {
                    changed |= d.set_script_info(k, v.clone());
                }
                changed
            }),
        );
        let _ = session.run(cmd);
    }

    pub fn settings_elsewhere(
        &self,
        window: ShellWindowId,
        project_tab: bool,
        setting_id: &str,
    ) -> String {
        let Some(root) = self.project_root(window) else {
            return String::new();
        };
        if let Some(rest) = setting_id.strip_prefix("plugin.") {
            return self.plugin_setting_elsewhere(window, project_tab, rest);
        }
        let local_path = root.join(PROJECT_FOLDER_NAME).join("project.local.toml");
        let shared_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let trusted = is_folder_trusted(root, &self.settings.list(ids::TRUST_FOLDERS, WindowId(0)));
        let allowed = find_setting(setting_id).is_some_and(|d| project_may_set(d, trusted));
        if allowed && toml_file_has_setting(&local_path, setting_id) {
            return if project_tab {
                self.i18n
                    .get("project-set-in-project-local-toml")
                    .into_owned()
            } else {
                self.i18n.get("project-set-in-this-project").into_owned()
            };
        }
        if allowed && toml_file_has_setting(&shared_path, setting_id) {
            return self.i18n.get("project-set-in-this-project").into_owned();
        }
        if project_tab {
            self.i18n.get("project-uses-yours").into_owned()
        } else {
            String::new()
        }
    }

    fn plugin_setting_elsewhere(
        &self,
        window: ShellWindowId,
        project_tab: bool,
        plugin_and_key: &str,
    ) -> String {
        let Some((plugin_id, key)) = plugin_and_key.rsplit_once('.') else {
            return String::new();
        };
        let Some(root) = self.project_root(window) else {
            return String::new();
        };
        let shared_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let is_set = read_project_plugin_values(&shared_path, plugin_id).contains_key(key);
        if is_set {
            self.i18n.get("project-set-in-this-project").into_owned()
        } else if project_tab {
            self.i18n.get("project-uses-yours").into_owned()
        } else {
            String::new()
        }
    }

    pub fn project_setting_control_enabled(&self, window: ShellWindowId, setting_id: &str) -> bool {
        let Some(root) = self.project_root(window) else {
            return false;
        };
        let local_path = root.join(PROJECT_FOLDER_NAME).join("project.local.toml");
        !toml_file_has_setting(&local_path, setting_id)
    }

    pub fn project_put(
        &mut self,
        window: ShellWindowId,
        setting_id: &str,
        value: SettingValue,
    ) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let trusted =
            is_folder_trusted(&root, &self.settings.list(ids::TRUST_FOLDERS, WindowId(0)));
        let Some(def) = find_setting(setting_id) else {
            return false;
        };
        if !project_may_set(def, trusted) {
            return false;
        }
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let Some((section, key)) = setting_id.rsplit_once('.') else {
            return false;
        };
        let rendered = format_toml_setting_value(&value);
        if !edit_toml_file_preserving_comments(&toml_path, section, key, Some(&rendered)) {
            return false;
        }
        self.reload_window_project_files(window);
        true
    }

    pub fn project_reset_setting(&mut self, window: ShellWindowId, setting_id: &str) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let changed = if let Some(rest) = setting_id.strip_prefix("plugin.") {
            let Some((plugin_id, key)) = rest.rsplit_once('.') else {
                return false;
            };
            let section = format!("plugins.\"{plugin_id}\"");
            edit_toml_file_preserving_comments(&toml_path, &section, key, None)
        } else {
            let Some((section, key)) = setting_id.rsplit_once('.') else {
                return false;
            };
            edit_toml_file_preserving_comments(&toml_path, section, key, None)
        };
        if changed {
            self.reload_window_project_files(window);
        }
        changed
    }

    pub fn project_plugin_settings(
        &self,
        window: ShellWindowId,
        plugin_id: &str,
    ) -> Vec<ProjectPluginSettingRow> {
        let Some(manifest) = self.tiers.installed_plugins.get(plugin_id) else {
            return Vec::new();
        };
        let trusted = self.is_window_project_trusted(window);
        let project_values = if trusted {
            self.project_root(window)
                .map(|root| {
                    read_project_plugin_values(
                        &root.join(PROJECT_FOLDER_NAME).join("project.toml"),
                        plugin_id,
                    )
                })
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        let mut rows: Vec<ProjectPluginSettingRow> = manifest
            .settings
            .iter()
            .filter(|s| s.projectable && s.kind != PluginSettingKind::Secret)
            .map(|s| ProjectPluginSettingRow {
                id: s.id.clone(),
                title: s.title.clone(),
                project: project_values.get(&s.id).cloned(),
            })
            .collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        rows
    }

    pub fn set_project_plugin_setting(
        &mut self,
        window: ShellWindowId,
        plugin_id: &str,
        setting_id: &str,
        json_value: &str,
    ) -> String {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return self
                .i18n
                .get("options-this-window-has-no-project")
                .into_owned();
        };
        let Some(manifest) = self.tiers.installed_plugins.get(plugin_id) else {
            return plugin_id.to_owned();
        };
        let Some(def) = manifest.settings.iter().find(|s| s.id == setting_id) else {
            return setting_id.to_owned();
        };
        if !def.projectable || def.kind == PluginSettingKind::Secret {
            let mut args = FluentArgs::new();
            args.set("arg1", def.title.as_str());
            return self
                .i18n
                .format("options-a-project-can-t-set-0a50e93a", &args);
        }
        let Ok(parsed) = serde_json::from_str::<JsonValue>(json_value) else {
            return setting_id.to_owned();
        };
        if let PluginSettingKind::Choice(options) = &def.kind {
            let valid = parsed
                .as_str()
                .is_some_and(|v| options.iter().any(|(val, _)| val == v));
            if !valid {
                let allowed: Vec<&str> = options.iter().map(|(_, title)| title.as_str()).collect();
                return format!("“{}” must be one of: {}", def.id, allowed.join(", "));
            }
        }
        let rendered = format_toml_json_value(&parsed);
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let section = format!("plugins.\"{plugin_id}\"");
        if !edit_toml_file_preserving_comments(&toml_path, &section, setting_id, Some(&rendered)) {
            let mut args = FluentArgs::new();
            args.set("arg1", "project.toml");
            return self
                .i18n
                .format("documents-could-not-be-saved-d32f0e79", &args);
        }
        self.reload_window_project_files(window);
        String::new()
    }

    pub fn is_window_project_trusted(&self, window: ShellWindowId) -> bool {
        let Some(root) = self.project_root(window) else {
            return false;
        };
        is_folder_trusted(root, &self.settings.list(ids::TRUST_FOLDERS, WindowId(0)))
    }

    pub fn project_trust_reasons(&self, window: ShellWindowId) -> Vec<String> {
        let Some(root) = self.project_root(window) else {
            return Vec::new();
        };
        let mut reasons = Vec::new();
        if root.join(PROJECT_FOLDER_NAME).join("automation").is_dir() {
            reasons.push("scripts".to_owned());
        }
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let (named_plugins, _) = parse_project_plugins(&toml_path);
        if !named_plugins.is_empty() {
            reasons.push("plugins".to_owned());
        }
        let creds = read_credentials_toml(&root.join(PROJECT_FOLDER_NAME).join("credentials.toml"));
        let has_usable_key = parse_project_ai_keys(&toml_path)
            .iter()
            .any(|spec| spec.raw_secret.is_none() && self.resolve_key_spec(spec, &creds).is_some());
        if has_usable_key {
            reasons.push("keys".to_owned());
        }
        reasons
    }

    pub fn project_needs_trust(&self, window: ShellWindowId) -> bool {
        !self.is_window_project_trusted(window) && !self.project_trust_reasons(window).is_empty()
    }

    pub fn project_trust_bar(&self, window: ShellWindowId) -> ProjectTrustBarState {
        let reasons = self.project_trust_reasons(window);
        let needs = !self.is_window_project_trusted(window) && !reasons.is_empty();
        let dismissed = self.tiers.trust_dismissed.contains(&window);
        let name = self
            .project_root(window)
            .map(project_display_name)
            .unwrap_or_default();
        let mut args = FluentArgs::new();
        args.set("arg1", name.as_str());
        let text = if reasons == ["keys"] {
            self.i18n
                .format("project-this-project-has-its-own-b13f822f", &args)
        } else {
            self.i18n
                .format("project-this-project-has-its-own-5d10113c", &args)
        };
        ProjectTrustBarState {
            visible: needs && !dismissed,
            dismissed,
            reasons,
            text,
        }
    }

    pub fn dismiss_project_trust_bar(&mut self, window: ShellWindowId) {
        self.tiers.trust_dismissed.insert(window);
    }

    pub fn clear_project_trust_bar_dismissed(&mut self, window: ShellWindowId) {
        self.tiers.trust_dismissed.remove(&window);
    }

    pub fn trust_project(&mut self, window: ShellWindowId) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let canonical = canonical_if_exists(&root).unwrap_or(root);
        let mut folders = self.settings.list(ids::TRUST_FOLDERS, WindowId(0));
        let native = canonical.to_string_lossy().into_owned();
        if !folders.iter().any(|f| f == &native) {
            folders.push(native);
            let _ = self.settings.set(ids::TRUST_FOLDERS, folders);
        }
        self.tiers.trust_dismissed.remove(&window);
        self.reload_window_project_files(window);
        true
    }

    pub fn project_ai_key(&self, root: &Path, provider: &str) -> Option<String> {
        let canonical = canonical_if_exists(root)?;
        if !is_folder_trusted(
            &canonical,
            &self.settings.list(ids::TRUST_FOLDERS, WindowId(0)),
        ) {
            return None;
        }
        let toml_path = canonical.join(PROJECT_FOLDER_NAME).join("project.toml");
        let creds =
            read_credentials_toml(&canonical.join(PROJECT_FOLDER_NAME).join("credentials.toml"));
        for spec in parse_project_ai_keys(&toml_path) {
            if spec.id == provider && spec.raw_secret.is_none() {
                return self.resolve_key_spec(&spec, &creds).map(|(val, _, _)| val);
            }
        }
        None
    }

    pub fn project_ai_keys(&self, window: ShellWindowId) -> ProjectAiKeysPageState {
        let Some(root) = self.project_root(window) else {
            return ProjectAiKeysPageState::default();
        };
        let trusted = self.is_window_project_trusted(window);
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let creds_path = root.join(PROJECT_FOLDER_NAME).join("credentials.toml");
        let creds = read_credentials_toml(&creds_path);
        let mut rows = Vec::new();
        for spec in parse_project_ai_keys(&toml_path) {
            if spec.raw_secret.is_some() {
                continue;
            }
            let (used, from) = if !trusted {
                ("untrusted".to_owned(), String::new())
            } else if let Some((_, kind, source)) = self.resolve_key_spec(&spec, &creds) {
                (kind, source)
            } else {
                ("missing".to_owned(), String::new())
            };
            rows.push(ProjectAiKeyRow {
                id: spec.id,
                used,
                from,
            });
        }
        let creds_exist = creds_path.is_file();
        ProjectAiKeysPageState {
            visible: true,
            credentials_create_visible: !creds_exist,
            credentials_open_visible: creds_exist,
            rows,
        }
    }

    fn resolve_key_spec(
        &self,
        spec: &ProjectAiKeySpec,
        creds: &HashMap<String, String>,
    ) -> Option<(String, String, String)> {
        if let Some(env_name) = &spec.env {
            let val = self
                .tiers
                .env_overrides
                .get(env_name)
                .cloned()
                .or_else(|| std::env::var(env_name).ok())
                .filter(|v| !v.is_empty());
            if let Some(secret) = val {
                return Some((secret, "env".to_owned(), env_name.clone()));
            }
        }
        if let Some(entry) = &spec.entry
            && let Some(secret) = creds.get(entry).filter(|v| !v.is_empty())
        {
            return Some((
                secret.clone(),
                "file".to_owned(),
                "credentials.toml".to_owned(),
            ));
        }
        None
    }

    pub fn open_project_credentials(&mut self, window: ShellWindowId) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let creds = root.join(PROJECT_FOLDER_NAME).join("credentials.toml");
        if !creds.is_file() {
            return false;
        }
        let target = canonical_if_exists(&creds).unwrap_or(creds);
        self.opened_external_urls.push(target);
        true
    }

    pub fn project_key_values_found(&self, window: ShellWindowId) -> Vec<String> {
        let Some(root) = self.project_root(window) else {
            return Vec::new();
        };
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        parse_project_ai_keys(&toml_path)
            .into_iter()
            .filter(|spec| spec.raw_secret.is_some())
            .map(|spec| spec.id)
            .collect()
    }

    pub fn project_key_values_bar(&self, window: ShellWindowId) -> ProjectKeyValuesBarState {
        let providers = self.project_key_values_found(window);
        let joined = providers.join(", ");
        let mut args = FluentArgs::new();
        args.set("arg1", joined.as_str());
        let text = if providers.is_empty() {
            String::new()
        } else {
            self.i18n
                .format("project-in-project-toml-looks-like", &args)
        };
        ProjectKeyValuesBarState {
            visible: !providers.is_empty(),
            providers,
            text,
        }
    }

    pub fn move_project_keys_to_credentials(&mut self, window: ShellWindowId) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let leaked: Vec<ProjectAiKeySpec> = parse_project_ai_keys(&toml_path)
            .into_iter()
            .filter(|s| s.raw_secret.is_some())
            .collect();
        if leaked.is_empty() {
            return false;
        }
        let creds_path = root.join(PROJECT_FOLDER_NAME).join("credentials.toml");
        let mut existing_creds = read_credentials_toml(&creds_path);
        for spec in &leaked {
            if let Some(secret) = &spec.raw_secret {
                existing_creds.insert(spec.id.clone(), secret.clone());
            }
            let replacement = format!("{{ entry = \"{}\" }}", spec.id);
            if !edit_toml_file_preserving_comments(
                &toml_path,
                "ai.keys",
                &spec.id,
                Some(&replacement),
            ) {
                return false;
            }
        }
        if !write_credentials_toml(&creds_path, &existing_creds) {
            return false;
        }
        let _ = ensure_project_gitignore(&root);
        self.reload_window_project_files(window);
        true
    }

    pub fn create_project_credentials(&mut self, window: ShellWindowId) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let creds_path = root.join(PROJECT_FOLDER_NAME).join("credentials.toml");
        let mut keys = read_credentials_toml(&creds_path);
        for spec in parse_project_ai_keys(&toml_path) {
            let entry_name = spec.entry.unwrap_or(spec.id);
            keys.entry(entry_name).or_default();
        }
        if !write_credentials_toml(&creds_path, &keys) {
            return false;
        }
        ensure_project_gitignore(&root)
    }

    pub fn locked_scripts(&self, window: ShellWindowId) -> Vec<PathBuf> {
        if self.is_window_project_trusted(window) {
            return Vec::new();
        }
        self.project_autoload_scripts_for(window)
    }

    pub fn autoload_scripts(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for &win in self.windows.keys() {
            if self.is_window_project_trusted(win) {
                for script in self.project_autoload_scripts_for(win) {
                    if !out.contains(&script) {
                        out.push(script);
                    }
                }
            }
        }
        out
    }

    pub fn script_shown_in(&self, script: &Path, window: ShellWindowId) -> bool {
        self.is_window_project_trusted(window)
            && self
                .project_autoload_scripts_for(window)
                .iter()
                .any(|p| p == script)
    }

    pub fn script_tier_of(&self, script: &Path, window: ShellWindowId) -> String {
        if self.script_shown_in(script, window) {
            "project".to_owned()
        } else {
            String::new()
        }
    }

    fn project_autoload_scripts_for(&self, window: ShellWindowId) -> Vec<PathBuf> {
        let Some(root) = self.project_root(window) else {
            return Vec::new();
        };
        let dir = root
            .join(PROJECT_FOLDER_NAME)
            .join("automation")
            .join("autoload");
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut scripts = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("lua") {
                scripts.push(canonical_if_exists(&path).unwrap_or(path));
            }
        }
        scripts.sort();
        scripts
    }

    pub fn project_plugins(&self, window: ShellWindowId) -> ProjectPluginsSummary {
        let Some(root) = self.project_root(window) else {
            return ProjectPluginsSummary {
                trusted: false,
                named: Vec::new(),
                missing: Vec::new(),
            };
        };
        let trusted = self.is_window_project_trusted(window);
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let (named, enabled) = parse_project_plugins(&toml_path);
        let missing = if trusted {
            enabled
                .into_iter()
                .filter(|id| !self.tiers.installed_plugins.contains_key(id))
                .collect()
        } else {
            Vec::new()
        };
        ProjectPluginsSummary {
            trusted,
            named,
            missing,
        }
    }

    pub fn project_font_folders(&self, window: ShellWindowId) -> Vec<PathBuf> {
        let Some(root) = self.project_root(window) else {
            return Vec::new();
        };
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let configured = parse_project_font_folders(&toml_path);
        let mut resolved = Vec::new();
        for rel in configured {
            let candidate = root.join(&rel);
            if candidate.is_dir()
                && let Some(canon) = canonical_if_exists(&candidate)
                && !resolved.contains(&canon)
            {
                resolved.push(canon);
            }
        }
        resolved
    }

    pub fn resolve_font_family(&self, window: ShellWindowId, family: &str) -> FontResolutionResult {
        for folder in self.project_font_folders(window) {
            for (fam, path) in scan_font_folder(&folder) {
                if fam.eq_ignore_ascii_case(family) {
                    return FontResolutionResult {
                        kind: "requested".to_owned(),
                        file: Some(path),
                    };
                }
            }
        }
        FontResolutionResult {
            kind: "fallback".to_owned(),
            file: None,
        }
    }

    pub fn all_fonts(&self, window: Option<ShellWindowId>) -> Vec<String> {
        let mut families = Vec::new();
        if let Some(w) = window {
            for folder in self.project_font_folders(w) {
                for (fam, _) in scan_font_folder(&folder) {
                    if !families.contains(&fam) {
                        families.push(fam);
                    }
                }
            }
        }
        families.sort();
        families
    }

    pub fn font_collector_check(&self, window: ShellWindowId) -> FontCollectorCheckReport {
        let folders = self.project_font_folders(window);
        let directory = folders.first().cloned();
        let Some(doc) = self.window_active_document(window) else {
            return FontCollectorCheckReport {
                directory,
                done: true,
                log_text: String::new(),
            };
        };
        let Some(session) = self.store.session(doc) else {
            return FontCollectorCheckReport {
                directory,
                done: true,
                log_text: String::new(),
            };
        };
        let mut requested = Vec::new();
        for line in session.document().lines() {
            let text = String::from_utf8_lossy(&line.text);
            for fam in extract_fn_tags(&text) {
                if !requested.contains(&fam) {
                    requested.push(fam);
                }
            }
        }
        let mut lines = Vec::new();
        for fam in requested {
            let res = self.resolve_font_family(window, &fam);
            let mut args = FluentArgs::new();
            args.set("arg1", fam.as_str());
            if res.kind == "requested" {
                lines.push(self.i18n.format("fonts-found-font-56a2f6c0", &args));
            } else {
                lines.push(self.i18n.format("fonts-cannot-find-font-in-fonts", &args));
            }
        }
        FontCollectorCheckReport {
            directory,
            done: true,
            log_text: lines.join("\n"),
        }
    }

    pub fn style_catalog_rows(&self, window: ShellWindowId) -> Vec<TieredName> {
        let project = self
            .project_root(window)
            .map(|r| list_sty_names(&r.join(PROJECT_FOLDER_NAME).join("catalogs")))
            .unwrap_or_default();
        let mine = list_sty_names(&self.user_folder.join("Catalog"));
        hide_by_name(&project, &mine)
    }

    pub fn choose_style_catalog(
        &mut self,
        window: ShellWindowId,
        name: &str,
        tier: Option<Tier>,
    ) -> bool {
        let rows = self.style_catalog_rows(window);
        let picked = match tier {
            Some(t) => rows.into_iter().find(|r| r.name == name && r.tier == t),
            None => rows.into_iter().find(|r| r.name == name && !r.hidden),
        };
        let Some(entry) = picked else {
            return false;
        };
        self.tiers.active_style_catalog = StyleCatalogChoice {
            name: entry.name.clone(),
            tier: entry.tier,
        };
        let _ = self.settings.set(ids::STYLES_LAST_CATALOG, entry.name);
        true
    }

    pub fn style_manager_snapshot(&self, window: ShellWindowId) -> StyleManagerSnapshot {
        let rows = self.style_catalog_rows(window);
        let has_project = self.project_root(window).is_some();
        let active = &self.tiers.active_style_catalog;
        let hidden = rows
            .iter()
            .find(|r| r.name == active.name && r.tier == active.tier)
            .is_some_and(|r| r.hidden);
        let path = self.style_catalog_path(window, &active.name, active.tier);
        let store_styles = path.map(|p| read_sty_style_names(&p)).unwrap_or_default();
        let tier_label = match active.tier {
            Tier::Project => self.i18n.get("main-window-project").into_owned(),
            Tier::Mine => self.i18n.get("main-window-yours").into_owned(),
        };
        let padding_px = 24.0_f32;
        let max_label_width_px = rows
            .iter()
            .map(|r| measure_label_width_px(&r.name))
            .fold(measure_label_width_px(&active.name), f32::max);
        let picker_width_px = (max_label_width_px + padding_px + 28.0).max(160.0);
        let any_row_truncated = rows
            .iter()
            .any(|r| measure_label_width_px(&r.name) + padding_px > picker_width_px);
        StyleManagerSnapshot {
            has_project,
            catalog: active.name.clone(),
            catalog_tier: tier_text(active.tier).to_owned(),
            catalog_tier_label: tier_label,
            catalog_read_only: hidden,
            catalog_hidden_banner: hidden,
            store_commands_enabled: !hidden,
            tier_menu_button_visible: has_project,
            store_styles,
            rows,
            picker_width_px,
            max_label_width_px,
            padding_px,
            any_row_truncated,
        }
    }

    pub fn remove_styles_from_active_catalog(
        &mut self,
        window: ShellWindowId,
        indices: &[usize],
    ) -> Vec<String> {
        let snap = self.style_manager_snapshot(window);
        if snap.catalog_read_only {
            return Vec::new();
        }
        let active = &self.tiers.active_style_catalog;
        let Some(path) = self.style_catalog_path(window, &active.name, active.tier) else {
            return Vec::new();
        };
        let lines = read_sty_raw_lines(&path);
        let mut removed = Vec::new();
        let mut kept = Vec::new();
        for (idx, line) in lines.into_iter().enumerate() {
            if indices.contains(&idx) {
                removed.push(line);
            } else {
                kept.push(line);
            }
        }
        let _ = fs::write(path, kept.join("\n"));
        removed
    }

    pub fn style_catalog_transfer_clashes(&self, window: ShellWindowId) -> Vec<TierClashRow> {
        let active = &self.tiers.active_style_catalog;
        let target_tier = other_tier(active.tier);
        let taken: Vec<String> = self
            .style_catalog_rows(window)
            .into_iter()
            .filter(|r| r.tier == target_tier)
            .map(|r| r.name)
            .collect();
        if !taken.iter().any(|n| n.eq_ignore_ascii_case(&active.name)) {
            return Vec::new();
        }
        let choice = ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        };
        let suggestion = landing_name_by(&taken, &active.name, &choice, |a, b| {
            a.eq_ignore_ascii_case(b)
        })
        .unwrap_or_else(|| active.name.clone());
        vec![TierClashRow {
            name: active.name.clone(),
            suggestion,
            action: ClashAction::Skip,
            new_name: String::new(),
        }]
    }

    pub fn transfer_active_style_catalog(
        &mut self,
        window: ShellWindowId,
        move_item: bool,
        choice: &ClashChoice,
    ) -> Option<String> {
        let active = self.tiers.active_style_catalog.clone();
        let target_tier = other_tier(active.tier);
        let src = self.style_catalog_path(window, &active.name, active.tier)?;
        let content = read_bounded_bytes(&src, MAX_PROJECT_FILE_BYTES)?;
        let taken: Vec<String> = self
            .style_catalog_rows(window)
            .into_iter()
            .filter(|r| r.tier == target_tier)
            .map(|r| r.name)
            .collect();
        let landed = landing_name_by(&taken, &active.name, choice, |a, b| {
            a.eq_ignore_ascii_case(b)
        })?;
        let dst = self.style_catalog_path(window, &landed, target_tier)?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).ok()?;
        }
        fs::write(&dst, content).ok()?;
        if move_item {
            let _ = fs::remove_file(&src);
            self.tiers.active_style_catalog = StyleCatalogChoice {
                name: landed.clone(),
                tier: target_tier,
            };
        }
        Some(landed)
    }

    pub fn new_style_catalog_button_text(&self) -> String {
        if self.save_tier("styleCatalogs") == "mine" {
            self.i18n.get("main-window-save-to-yours").into_owned()
        } else {
            self.i18n.get("main-window-save-to-project").into_owned()
        }
    }

    pub fn set_save_tier_choice(&mut self, bucket: &str, tier: Tier) {
        self.set_save_tier(bucket, tier_text(tier));
    }

    pub fn create_style_catalog(&mut self, window: ShellWindowId, name: &str) -> bool {
        let tier =
            if self.project_root(window).is_some() && self.save_tier("styleCatalogs") != "mine" {
                Tier::Project
            } else {
                Tier::Mine
            };
        let Some(path) = self.style_catalog_path(window, name, tier) else {
            return false;
        };
        if let Some(parent) = path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return false;
        }
        if fs::write(&path, "").is_err() {
            return false;
        }
        self.tiers.active_style_catalog = StyleCatalogChoice {
            name: name.to_owned(),
            tier,
        };
        true
    }

    fn style_catalog_path(&self, window: ShellWindowId, name: &str, tier: Tier) -> Option<PathBuf> {
        if !is_safe_single_name(name) {
            return None;
        }
        let dir = match tier {
            Tier::Project => self
                .project_root(window)?
                .join(PROJECT_FOLDER_NAME)
                .join("catalogs"),
            Tier::Mine => self.user_folder.join("Catalog"),
        };
        Some(dir.join(format!("{name}.sty")))
    }

    pub fn new_file_style_catalog_options(
        &self,
        window: ShellWindowId,
        project_tab: bool,
    ) -> (String, Vec<String>) {
        let wid = settings_window_id(window);
        let mut names: Vec<String> = list_sty_names(&self.user_folder.join("Catalog"));
        if !names.iter().any(|n| n == "Default") {
            names.insert(0, "Default".to_owned());
        }
        if let Some(root) = self.project_root(window) {
            for pname in list_sty_names(&root.join(PROJECT_FOLDER_NAME).join("catalogs")) {
                if !names.iter().any(|n| n == &pname) {
                    names.push(pname);
                }
            }
        }
        let current = if project_tab {
            self.settings.text(ids::NEW_STYLE_CATALOG, wid)
        } else {
            self.settings
                .text(ids::NEW_STYLE_CATALOG, WindowId(u32::MAX))
        };
        (current, names)
    }

    pub fn add_page(&mut self, window: ShellWindowId) -> DocumentId {
        let wid = settings_window_id(window);
        let requested = self.settings.text(ids::NEW_STYLE_CATALOG, wid);
        let mut doc = DocumentSession::new_empty_ass().document().clone();
        let chosen_styles = if requested.is_empty() {
            None
        } else {
            let project_path = self.style_catalog_path(window, &requested, Tier::Project);
            let mine_path = self.style_catalog_path(window, &requested, Tier::Mine);
            let path = project_path
                .filter(|p| p.is_file())
                .or_else(|| mine_path.filter(|p| p.is_file()));
            path.map(|p| read_sty_style_fields(&p))
                .filter(|styles| !styles.is_empty())
        };
        if let Some(styles) = chosen_styles {
            doc.set_script_info(b"Last Style Storage", requested.as_bytes().to_vec());
            doc.remove_style(b"Default");
            let mut has_default = false;
            let first_name = styles[0][0].clone();
            for fields in styles {
                if fields[0] == b"Default" {
                    has_default = true;
                }
                doc.append_style(fields);
            }
            let line_style = if has_default {
                b"Default".to_vec()
            } else {
                first_name
            };
            let first_id = doc.lines().next().map(|l| l.id);
            if let Some(first_id) = first_id {
                let mut tmp = DocumentSession::new(doc, false);
                let change = DraftChange {
                    style: Some(line_style),
                    ..DraftChange::default()
                };
                let _ = tmp.edit_draft(first_id, &change);
                let _ = tmp.commit_draft();
                doc = tmp.document().clone();
            }
        }
        let id = self.store.create_unsaved(doc);
        if let Some(session) = self.store.session_mut(id) {
            session.mark_new_document();
            let content = session.content_id();
            session.mark_saved(content);
        }
        if let Some(win) = self.windows.get_mut(&window) {
            win.tabs.push(id);
            win.current_tab = Some(win.tabs.len() - 1);
        }
        self.active_window = window;
        id
    }

    pub fn font_catalog_has_project(&self, window: ShellWindowId) -> bool {
        self.project_root(window).is_some()
    }

    pub fn font_catalog_add(&mut self, window: ShellWindowId, name: &str, tier: Tier) -> bool {
        if tier == Tier::Project && self.project_root(window).is_none() {
            return false;
        }
        let map = match tier {
            Tier::Project => &mut self.tiers.font_catalogs_project,
            Tier::Mine => &mut self.tiers.font_catalogs_mine,
        };
        if map.keys().any(|k| k.eq_ignore_ascii_case(name)) {
            return false;
        }
        map.insert(name.to_owned(), Vec::new());
        true
    }

    pub fn font_catalog_set_fonts(&mut self, name: &str, tier: Tier, fonts: Vec<String>) -> bool {
        let map = match tier {
            Tier::Project => &mut self.tiers.font_catalogs_project,
            Tier::Mine => &mut self.tiers.font_catalogs_mine,
        };
        let Some(key) = map.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned() else {
            return false;
        };
        map.insert(key, fonts);
        true
    }

    pub fn font_catalog_rows(&self, window: ShellWindowId) -> Vec<TieredName> {
        let project: Vec<String> = if self.project_root(window).is_some() {
            self.tiers.font_catalogs_project.keys().cloned().collect()
        } else {
            Vec::new()
        };
        let mine: Vec<String> = self.tiers.font_catalogs_mine.keys().cloned().collect();
        hide_by_name_ci(&project, &mine)
    }

    pub fn font_catalog_names(&self, window: ShellWindowId) -> Vec<String> {
        self.font_catalog_rows(window)
            .into_iter()
            .filter(|r| !r.hidden)
            .map(|r| r.name)
            .collect()
    }

    pub fn font_catalog_size(
        &self,
        window: ShellWindowId,
        name: &str,
        tier: Option<Tier>,
    ) -> usize {
        let chosen = match tier {
            Some(t) => Some(t),
            None => self
                .font_catalog_rows(window)
                .into_iter()
                .find(|r| r.name.eq_ignore_ascii_case(name) && !r.hidden)
                .map(|r| r.tier),
        };
        let Some(t) = chosen else {
            return 0;
        };
        let map = match t {
            Tier::Project => &self.tiers.font_catalogs_project,
            Tier::Mine => &self.tiers.font_catalogs_mine,
        };
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.len())
            .unwrap_or(0)
    }

    pub fn save_font_catalogs(&self, window: ShellWindowId) -> bool {
        let mine_path = self.user_folder.join("Catalog").join("fonts.toml");
        if !write_font_catalogs_toml(&mine_path, &self.tiers.font_catalogs_mine) {
            return false;
        }
        if let Some(root) = self.project_root(window)
            && !self.tiers.font_catalogs_project.is_empty()
        {
            let proj_path = root
                .join(PROJECT_FOLDER_NAME)
                .join("catalogs")
                .join("fonts.toml");
            return write_font_catalogs_toml(&proj_path, &self.tiers.font_catalogs_project);
        }
        true
    }

    pub fn font_catalog_clashes(&self, name: &str, from: Tier) -> Vec<TierClashRow> {
        let target = match other_tier(from) {
            Tier::Project => &self.tiers.font_catalogs_project,
            Tier::Mine => &self.tiers.font_catalogs_mine,
        };
        let taken: Vec<String> = target.keys().cloned().collect();
        let Some(clashed) = taken.iter().find(|k| k.eq_ignore_ascii_case(name)) else {
            return Vec::new();
        };
        let choice = ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        };
        let suggestion =
            landing_name_by(&taken, clashed, &choice, |a, b| a.eq_ignore_ascii_case(b))
                .unwrap_or_else(|| clashed.clone());
        vec![TierClashRow {
            name: name.to_owned(),
            suggestion,
            action: ClashAction::Skip,
            new_name: String::new(),
        }]
    }

    pub fn transfer_font_catalog(
        &mut self,
        window: ShellWindowId,
        name: &str,
        from: Tier,
        move_item: bool,
        choice: &ClashChoice,
    ) -> Option<String> {
        let (src_map, dst_map) = match from {
            Tier::Mine => (
                &mut self.tiers.font_catalogs_mine,
                &mut self.tiers.font_catalogs_project,
            ),
            Tier::Project => (
                &mut self.tiers.font_catalogs_project,
                &mut self.tiers.font_catalogs_mine,
            ),
        };
        let src_key = src_map
            .keys()
            .find(|k| k.eq_ignore_ascii_case(name))?
            .clone();
        let fonts = src_map.get(&src_key)?.clone();
        let taken: Vec<String> = dst_map.keys().cloned().collect();
        let landed = landing_name_by(&taken, &src_key, choice, |a, b| a.eq_ignore_ascii_case(b))?;
        if choice.action == ClashAction::Replace
            && let Some(existing) = dst_map
                .keys()
                .find(|k| k.eq_ignore_ascii_case(&landed))
                .cloned()
        {
            dst_map.remove(&existing);
        }
        dst_map.insert(landed.clone(), fonts);
        if move_item {
            src_map.remove(&src_key);
        }
        let _ = self.save_font_catalogs_all(window);
        Some(landed)
    }

    fn save_font_catalogs_all(&self, window: ShellWindowId) -> bool {
        let mine_path = self.user_folder.join("Catalog").join("fonts.toml");
        if !write_font_catalogs_toml(&mine_path, &self.tiers.font_catalogs_mine) {
            return false;
        }
        if let Some(root) = self.project_root(window) {
            let proj_path = root
                .join(PROJECT_FOLDER_NAME)
                .join("catalogs")
                .join("fonts.toml");
            if proj_path.exists() || !self.tiers.font_catalogs_project.is_empty() {
                return write_font_catalogs_toml(&proj_path, &self.tiers.font_catalogs_project);
            }
        }
        true
    }

    pub fn save_layout_as(&mut self, window: ShellWindowId, name: &str, tier: Tier) -> bool {
        if tier == Tier::Project && self.project_root(window).is_none() {
            return false;
        }
        let payload = serde_json::json!({ "name": name });
        match tier {
            Tier::Mine => {
                self.tiers.layouts_mine.insert(name.to_owned(), payload);
                let path = self.user_folder.join("layouts.json");
                write_layouts_json(&path, &self.tiers.layouts_mine)
            }
            Tier::Project => {
                self.tiers.layouts_project.insert(name.to_owned(), payload);
                let Some(root) = self.project_root(window) else {
                    return false;
                };
                let path = root.join(PROJECT_FOLDER_NAME).join("layouts.json");
                write_layouts_json(&path, &self.tiers.layouts_project)
            }
        }
    }

    pub fn saved_layout_rows(&self, window: ShellWindowId) -> Vec<TieredName> {
        let project: Vec<String> = if self.project_root(window).is_some() {
            self.tiers.layouts_project.keys().cloned().collect()
        } else {
            Vec::new()
        };
        let mine: Vec<String> = self.tiers.layouts_mine.keys().cloned().collect();
        hide_by_name_ci(&project, &mine)
    }

    pub fn apply_saved_layout(&mut self, window: ShellWindowId, name: &str) -> bool {
        let Some(row) = self
            .saved_layout_rows(window)
            .into_iter()
            .find(|r| r.name.eq_ignore_ascii_case(name) && !r.hidden)
        else {
            return false;
        };
        self.tiers.active_layout = row.name;
        true
    }

    pub fn active_layout(&self) -> &str {
        &self.tiers.active_layout
    }

    pub fn layout_clashes(&self, name: &str, from: Tier) -> Vec<TierClashRow> {
        let target = match other_tier(from) {
            Tier::Project => &self.tiers.layouts_project,
            Tier::Mine => &self.tiers.layouts_mine,
        };
        let taken: Vec<String> = target.keys().cloned().collect();
        let Some(clashed) = taken.iter().find(|k| k.eq_ignore_ascii_case(name)) else {
            return Vec::new();
        };
        let choice = ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        };
        let suggestion =
            landing_name_by(&taken, clashed, &choice, |a, b| a.eq_ignore_ascii_case(b))
                .unwrap_or_else(|| clashed.clone());
        vec![TierClashRow {
            name: name.to_owned(),
            suggestion,
            action: ClashAction::Skip,
            new_name: String::new(),
        }]
    }

    pub fn move_layout(
        &mut self,
        window: ShellWindowId,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
    ) -> Option<String> {
        let (src_map, dst_map) = match from {
            Tier::Mine => (
                &mut self.tiers.layouts_mine,
                &mut self.tiers.layouts_project,
            ),
            Tier::Project => (
                &mut self.tiers.layouts_project,
                &mut self.tiers.layouts_mine,
            ),
        };
        let src_key = src_map
            .keys()
            .find(|k| k.eq_ignore_ascii_case(name))?
            .clone();
        let payload = src_map.get(&src_key)?.clone();
        let taken: Vec<String> = dst_map.keys().cloned().collect();
        let landed = landing_name_by(&taken, &src_key, choice, |a, b| a.eq_ignore_ascii_case(b))?;
        if choice.action == ClashAction::Replace
            && let Some(existing) = dst_map
                .keys()
                .find(|k| k.eq_ignore_ascii_case(&landed))
                .cloned()
        {
            dst_map.remove(&existing);
        }
        dst_map.insert(landed.clone(), payload);
        src_map.remove(&src_key);
        let _ = write_layouts_json(
            &self.user_folder.join("layouts.json"),
            &self.tiers.layouts_mine,
        );
        if let Some(root) = self.project_root(window) {
            let _ = write_layouts_json(
                &root.join(PROJECT_FOLDER_NAME).join("layouts.json"),
                &self.tiers.layouts_project,
            );
        }
        Some(landed)
    }

    pub fn manage_layouts_tier_menu_state(&self) -> TierMenuDialogState {
        TierMenuDialogState {
            more_options_text: self.i18n.get("workspace-more-options").into_owned(),
            rename_text: self.i18n.get("workspace-rename").into_owned(),
            more_options_tab_focus: true,
            list_has_focus: false,
            menu_visible: false,
        }
    }

    pub fn font_catalog_tier_menu_state(&self) -> TierMenuDialogState {
        TierMenuDialogState {
            more_options_text: self.i18n.get("fonts-more-options").into_owned(),
            rename_text: self.i18n.get("fonts-rename-7b95d5f7").into_owned(),
            more_options_tab_focus: true,
            list_has_focus: false,
            menu_visible: false,
        }
    }

    pub fn shape_presets(&self, window: ShellWindowId) -> Vec<ProjectShapePreset> {
        let mut out = Vec::new();
        if let Some(root) = self.project_root(window) {
            out.extend(read_shapes_toml(
                &root.join(PROJECT_FOLDER_NAME).join("shapes.toml"),
            ));
        }
        let defaults = [
            ProjectShapePreset {
                name: "circle".to_owned(),
                path: "m 0 0 l 1 1".to_owned(),
                origin_x: 0,
                origin_y: 0,
            },
            ProjectShapePreset {
                name: "square".to_owned(),
                path: "m 0 0 l 10 0 l 10 10 l 0 10".to_owned(),
                origin_x: 0,
                origin_y: 0,
            },
        ];
        for def in defaults {
            if !out.iter().any(|p| p.name.eq_ignore_ascii_case(&def.name)) {
                out.push(def);
            }
        }
        out
    }

    pub fn all_tags_settings(&self, window: ShellWindowId) -> Vec<ProjectTagPreset> {
        let mut out = Vec::new();
        if let Some(root) = self.project_root(window) {
            out.extend(read_tags_toml(
                &root.join(PROJECT_FOLDER_NAME).join("tags.toml"),
            ));
        }
        let defaults = [
            ProjectTagPreset {
                name: "blur".to_owned(),
                tag: "blur".to_owned(),
            },
            ProjectTagPreset {
                name: "fade".to_owned(),
                tag: "fad".to_owned(),
            },
        ];
        for def in defaults {
            if !out.iter().any(|p| p.name.eq_ignore_ascii_case(&def.name)) {
                out.push(def);
            }
        }
        out
    }

    pub fn save_shift_preset(
        &mut self,
        window: ShellWindowId,
        name: &str,
        time_ms: i64,
        tier: Option<Tier>,
    ) -> bool {
        let chosen = tier.unwrap_or_else(|| {
            if self.project_root(window).is_some() && self.save_tier("shiftPresets") != "mine" {
                Tier::Project
            } else {
                Tier::Mine
            }
        });
        let mut values = JsonMap::new();
        values.insert("timeMs".to_owned(), JsonValue::from(time_ms));
        let preset = NamedPreset {
            name: name.to_owned(),
            values,
        };
        let mut tiered = self.load_shift_tiered_presets(window);
        tiered.save(chosen, preset);
        match chosen {
            Tier::Mine => {
                self.tiers.shift_mine_presets = tiered.of(Tier::Mine).to_vec();
            }
            Tier::Project => {
                let Some(root) = self.project_root(window) else {
                    return false;
                };
                let mut file = PresetsFile::open(root);
                if !file.set("shiftTimes.presets", &rows_of(tiered.of(Tier::Project))) {
                    return false;
                }
            }
        }
        self.tiers.shift_choice = ShiftPresetChoice {
            name: name.to_owned(),
            tier: chosen,
            time_ms,
        };
        true
    }

    pub fn shift_preset_rows(&self, window: ShellWindowId) -> Vec<TieredName> {
        self.load_shift_tiered_presets(window).rows()
    }

    pub fn apply_shift_preset(
        &mut self,
        window: ShellWindowId,
        name: &str,
        tier: Option<&str>,
    ) -> bool {
        let parsed_tier = tier.and_then(tier_from_text);
        let tiered = self.load_shift_tiered_presets(window);
        let Some(found_tier) = tiered.find(name, parsed_tier) else {
            return false;
        };
        let Some(preset) = tiered.preset(name, Some(found_tier)) else {
            return false;
        };
        let time_ms = preset
            .values
            .get("timeMs")
            .and_then(JsonValue::as_i64)
            .unwrap_or(0);
        self.tiers.shift_choice = ShiftPresetChoice {
            name: preset.name.clone(),
            tier: found_tier,
            time_ms,
        };
        true
    }

    pub fn shift_preset_ui_state(&self, window: ShellWindowId) -> ShiftPresetUiState {
        let tiered = self.load_shift_tiered_presets(window);
        let active = &self.tiers.shift_choice;
        let hidden = tiered.hidden(&active.name, active.tier);
        let tier_label = match active.tier {
            Tier::Project => self.i18n.get("main-window-project").into_owned(),
            Tier::Mine => self.i18n.get("time-shift-yours").into_owned(),
        };
        let save_button_text = if self.save_tier("shiftPresets") == "mine" {
            self.i18n.get("main-window-save-to-yours").into_owned()
        } else {
            self.i18n.get("main-window-save-to-project").into_owned()
        };
        ShiftPresetUiState {
            has_project: self.project_root(window).is_some(),
            time_ms: active.time_ms,
            tier_text: tier_text(active.tier).to_owned(),
            tier_label,
            rename_enabled: !hidden,
            delete_enabled: !hidden,
            copy_to_tier_text: self.i18n.get("time-shift-copy-to-project").into_owned(),
            more_options_text: self.i18n.get("workspace-more-options").into_owned(),
            menu_items: vec![
                "shiftSavePreset".to_owned(),
                "shiftRenamePreset".to_owned(),
                "|".to_owned(),
                "shiftCopyPresetToTier".to_owned(),
                "shiftMovePresetToTier".to_owned(),
                "|".to_owned(),
                "shiftDeletePreset".to_owned(),
            ],
            save_button_text,
        }
    }

    pub fn shift_preset_transfer_clashes(&self, window: ShellWindowId) -> Vec<TierClashRow> {
        let tiered = self.load_shift_tiered_presets(window);
        let active = &self.tiers.shift_choice;
        let Some(suggestion) = tiered.clash(&active.name, active.tier) else {
            return Vec::new();
        };
        vec![TierClashRow {
            name: active.name.clone(),
            suggestion,
            action: ClashAction::Skip,
            new_name: String::new(),
        }]
    }

    pub fn transfer_active_shift_preset(
        &mut self,
        window: ShellWindowId,
        move_item: bool,
        choice: &ClashChoice,
    ) -> Option<String> {
        let mut tiered = self.load_shift_tiered_presets(window);
        let active = self.tiers.shift_choice.clone();
        let landed = tiered.send(&active.name, active.tier, choice, move_item)?;
        self.tiers.shift_mine_presets = tiered.of(Tier::Mine).to_vec();
        if let Some(root) = self.project_root(window) {
            let mut file = PresetsFile::open(root);
            let _ = file.set("shiftTimes.presets", &rows_of(tiered.of(Tier::Project)));
        }
        Some(landed)
    }

    fn load_shift_tiered_presets(&self, window: ShellWindowId) -> TieredPresets {
        let mut tiered = TieredPresets::default();
        for p in &self.tiers.shift_mine_presets {
            tiered.save(Tier::Mine, p.clone());
        }
        if let Some(root) = self.project_root(window) {
            let file = PresetsFile::open(root);
            for p in presets_of_rows(&file.list("shiftTimes.presets")) {
                tiered.save(Tier::Project, p);
            }
        }
        tiered
    }

    pub fn home_recent_projects(&self) -> Vec<RecentProjectRow> {
        self.recent_projects
            .iter()
            .map(|p| RecentProjectRow {
                path: p.clone(),
                name: project_display_name(p),
                missing: !p.is_dir(),
            })
            .collect()
    }

    pub fn remove_missing_recent_projects(&mut self) {
        self.recent_projects.retain(|p| p.is_dir());
    }

    pub fn remove_recent_project(&mut self, path: &Path) {
        let canonical = canonical_if_exists(path).unwrap_or_else(|| path.to_path_buf());
        self.recent_projects
            .retain(|p| p != &canonical && p != path);
    }

    pub fn queue_idle_task(&mut self, window: ShellWindowId, task: impl FnOnce() + 'static) {
        let runner = self.tiers.idle_runners.entry(window).or_default();
        if runner.closed {
            return;
        }
        runner.tasks.push(Box::new(task));
    }

    pub fn hide_window(&mut self, window: ShellWindowId) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.visible = false;
        }
        if let Some(runner) = self.tiers.idle_runners.get_mut(&window) {
            runner.visible = false;
            runner.running = false;
        }
    }

    pub fn show_window(&mut self, window: ShellWindowId) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.visible = true;
        }
        if let Some(runner) = self.tiers.idle_runners.get_mut(&window)
            && !runner.closed
        {
            runner.visible = true;
            runner.running = true;
        }
        self.pump_idle_tasks(window);
    }

    pub fn pump_idle_tasks(&mut self, window: ShellWindowId) -> usize {
        let tasks = {
            let Some(runner) = self.tiers.idle_runners.get_mut(&window) else {
                return 0;
            };
            if runner.closed || !runner.visible || !runner.running {
                return 0;
            }
            std::mem::take(&mut runner.tasks)
        };
        let count = tasks.len();
        for task in tasks {
            task();
        }
        count
    }

    pub fn close_window(&mut self, window: ShellWindowId) -> bool {
        if window == ShellWindowId(0) {
            self.hide_window(window);
            return false;
        }
        if let Some(runner) = self.tiers.idle_runners.get_mut(&window) {
            runner.closed = true;
            runner.running = false;
            runner.visible = false;
            runner.tasks.clear();
        }
        self.settings.set_project(settings_window_id(window), None);
        self.project_overrides.remove(&window);
        self.windows.remove(&window);
        if self.active_window == window {
            self.active_window = ShellWindowId(0);
        }
        true
    }

    pub fn idle_runner_running(&self, window: ShellWindowId) -> bool {
        self.tiers
            .idle_runners
            .get(&window)
            .is_some_and(|r| r.running && !r.closed)
    }

    pub(crate) fn reload_window_project_files(&mut self, window: ShellWindowId) {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return;
        };
        let trusted =
            is_folder_trusted(&root, &self.settings.list(ids::TRUST_FOLDERS, WindowId(0)));
        let shared_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let local_path = root.join(PROJECT_FOLDER_NAME).join("project.local.toml");
        let mut overrides = HashSet::new();
        let mut merged = hikari_settings::MemoryStorage::default();
        let mut any_loaded = false;
        if shared_path.is_file()
            && let Ok(mem) = load_project_file(&shared_path)
        {
            copy_memory_storage(&mem, &mut merged);
            collect_override_keys_from_toml(&shared_path, trusted, &mut overrides);
            any_loaded = true;
        }
        if local_path.is_file()
            && let Ok(mem) = load_project_file(&local_path)
        {
            copy_memory_storage(&mem, &mut merged);
            collect_override_keys_from_toml(&local_path, trusted, &mut overrides);
            any_loaded = true;
        }
        let wid = settings_window_id(window);
        self.settings.set_project(wid, any_loaded.then_some(merged));
        self.settings.set_trusted(wid, trusted);
        self.project_overrides.insert(window, overrides);
        self.refresh_discord_presence();
    }

    pub(crate) fn on_project_closed(&mut self, window: ShellWindowId) {
        self.tiers.trust_dismissed.remove(&window);
        self.tiers.font_catalogs_project.clear();
        self.tiers.layouts_project.clear();
    }
}

impl TierMenuDialogState {
    pub fn focus_list(&mut self) {
        self.list_has_focus = true;
    }

    pub fn handle_key(&mut self, key: TierMenuKey) -> bool {
        match key {
            TierMenuKey::ShiftF10 | TierMenuKey::ContextMenu if self.list_has_focus => {
                self.menu_visible = true;
                true
            }
            TierMenuKey::Escape if self.menu_visible => {
                self.menu_visible = false;
                true
            }
            _ => false,
        }
    }

    pub fn close_menu(&mut self) {
        self.menu_visible = false;
    }
}

fn copy_memory_storage(
    src: &hikari_settings::MemoryStorage,
    dst: &mut hikari_settings::MemoryStorage,
) {
    use hikari_settings::{SETTING_DEFINITIONS, SettingsStorage};
    for def in SETTING_DEFINITIONS {
        if let Some(val) = src.read(def) {
            dst.write(def, val);
        }
    }
}

pub(crate) fn collect_override_keys_from_toml(
    toml_path: &Path,
    trusted: bool,
    out: &mut HashSet<String>,
) {
    let Some(text) = read_bounded_string(toml_path, MAX_PROJECT_FILE_BYTES) else {
        return;
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_owned();
            continue;
        }
        if let Some((key, _)) = line.split_once('=') {
            let k = key.trim();
            if section.is_empty() || k == "version" {
                continue;
            }
            let full = format!("{section}.{k}");
            if let Some(def) = find_setting(&full)
                && project_may_set(def, trusted)
            {
                out.insert(full);
            }
        }
    }
}

fn toml_file_has_setting(path: &Path, setting_id: &str) -> bool {
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return false;
    };
    let Some((want_section, want_key)) = setting_id.rsplit_once('.') else {
        return false;
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_owned();
            continue;
        }
        if section == want_section
            && let Some((k, _)) = line.split_once('=')
            && k.trim() == want_key
        {
            return true;
        }
    }
    false
}

fn edit_toml_file_preserving_comments(
    path: &Path,
    target_section: &str,
    target_key: &str,
    new_value: Option<&str>,
) -> bool {
    let existing = read_bounded_string(path, MAX_PROJECT_FILE_BYTES)
        .unwrap_or_else(|| "version = 1\n".to_owned());
    let mut lines: Vec<String> = existing.lines().map(str::to_owned).collect();
    let mut section = String::new();
    let mut section_header_idx: Option<usize> = None;
    let mut section_end_idx: usize = lines.len();
    let mut key_idx: Option<usize> = None;

    for (idx, raw) in lines.iter().enumerate() {
        let trimmed = raw.trim();
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if section == target_section {
                section_end_idx = idx;
                break;
            }
            section = inner.trim().to_owned();
            if section == target_section {
                section_header_idx = Some(idx);
            }
            continue;
        }
        if section == target_section
            && !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == target_key
        {
            key_idx = Some(idx);
        }
    }

    match new_value {
        Some(val) => {
            let entry = format!("{target_key} = {val}");
            if let Some(idx) = key_idx {
                lines[idx] = entry;
            } else if section_header_idx.is_some() {
                lines.insert(section_end_idx, entry);
            } else {
                if !lines.is_empty() && !lines.last().is_some_and(String::is_empty) {
                    lines.push(String::new());
                }
                lines.push(format!("[{target_section}]"));
                lines.push(entry);
            }
        }
        None => {
            if let Some(idx) = key_idx {
                lines.remove(idx);
            }
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    write_file_atomically(path, out.as_bytes(), None).is_ok()
}

fn format_toml_setting_value(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Int(i) => i.to_string(),
        SettingValue::Text(s) => format_toml_string(s),
        SettingValue::List(list) => {
            let items: Vec<String> = list.iter().map(|s| format_toml_string(s)).collect();
            format!("[{}]", items.join(", "))
        }
    }
}

fn format_toml_json_value(value: &JsonValue) -> String {
    match value {
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Number(n) => n.to_string(),
        JsonValue::String(s) => format_toml_string(s),
        JsonValue::Array(arr) => {
            let items: Vec<String> = arr.iter().map(format_toml_json_value).collect();
            format!("[{}]", items.join(", "))
        }
        _ => "\"\"".to_owned(),
    }
}

fn format_toml_string(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn read_project_plugin_values(path: &Path, plugin_id: &str) -> HashMap<String, JsonValue> {
    let mut out = HashMap::new();
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return out;
    };
    let target = format!("plugins.\"{plugin_id}\"");
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_owned();
            continue;
        }
        if section == target
            && let Some((k, v)) = line.split_once('=')
            && let Some(parsed) = parse_simple_toml_value(v.trim())
        {
            out.insert(k.trim().to_owned(), parsed);
        }
    }
    out
}

fn parse_simple_toml_value(raw: &str) -> Option<JsonValue> {
    if raw == "true" {
        return Some(JsonValue::Bool(true));
    }
    if raw == "false" {
        return Some(JsonValue::Bool(false));
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Some(JsonValue::from(n));
    }
    if raw.starts_with('"') || raw.starts_with('[') {
        return serde_json::from_str::<JsonValue>(raw).ok();
    }
    None
}

fn parse_project_plugins(path: &Path) -> (Vec<String>, Vec<String>) {
    let mut named = Vec::new();
    let mut enabled = Vec::new();
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return (named, enabled);
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_owned();
            if let Some(rest) = section.strip_prefix("plugins.") {
                let id = rest.trim_matches('"').to_owned();
                if !id.is_empty() && !named.contains(&id) {
                    named.push(id);
                }
            }
            continue;
        }
        if section == "plugins"
            && let Some((k, v)) = line.split_once('=')
        {
            let key = k.trim();
            let val = v.trim();
            if key == "enabled"
                && let Ok(JsonValue::Array(arr)) = serde_json::from_str::<JsonValue>(val)
            {
                for item in arr {
                    if let Some(id) = item.as_str() {
                        if !enabled.iter().any(|e| e == id) {
                            enabled.push(id.to_owned());
                        }
                        if !named.iter().any(|n| n == id) {
                            named.push(id.to_owned());
                        }
                    }
                }
            } else if val == "true" && !named.iter().any(|n| n == key) {
                named.push(key.to_owned());
            }
        }
    }
    (named, enabled)
}

fn parse_project_ai_keys(path: &Path) -> Vec<ProjectAiKeySpec> {
    let mut out = Vec::new();
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return out;
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_owned();
            continue;
        }
        if section == "ai.keys"
            && let Some((k, v)) = line.split_once('=')
        {
            let id = k.trim().to_owned();
            let val = v.trim();
            if let Some(inner) = val.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                let mut env = None;
                let mut entry = None;
                for part in inner.split(',') {
                    if let Some((pk, pv)) = part.split_once('=') {
                        let clean = pv.trim().trim_matches('"').to_owned();
                        match pk.trim() {
                            "env" if !clean.is_empty() => env = Some(clean),
                            "entry" if !clean.is_empty() => entry = Some(clean),
                            _ => {}
                        }
                    }
                }
                out.push(ProjectAiKeySpec {
                    id,
                    env,
                    entry,
                    raw_secret: None,
                });
            } else if let Ok(JsonValue::String(secret)) = serde_json::from_str::<JsonValue>(val) {
                out.push(ProjectAiKeySpec {
                    id,
                    env: None,
                    entry: None,
                    raw_secret: Some(secret),
                });
            }
        }
    }
    out
}

fn read_credentials_toml(path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return out;
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_owned();
            continue;
        }
        if section == "keys"
            && let Some((k, v)) = line.split_once('=')
            && let Ok(JsonValue::String(val)) = serde_json::from_str::<JsonValue>(v.trim())
        {
            out.insert(k.trim().to_owned(), val);
        }
    }
    out
}

fn is_safe_single_name(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\\', '\0']) {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    )
}

fn write_private_file_atomically(path: &Path, bytes: &[u8]) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if fs::create_dir_all(parent).is_err() {
        return false;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("credentials");
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{file_name}.{pid}.{seq}.tmp"));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let Ok(mut file) = opts.open(&tmp) else {
            continue;
        };
        if file.write_all(bytes).is_err() || file.sync_all().is_err() {
            let _ = fs::remove_file(&tmp);
            return false;
        }
        drop(file);
        if fs::rename(&tmp, path).is_ok() {
            return true;
        }
        #[cfg(windows)]
        {
            let _ = fs::remove_file(path);
            if fs::rename(&tmp, path).is_ok() {
                return true;
            }
        }
        let _ = fs::remove_file(&tmp);
        return false;
    }
    false
}

fn write_credentials_toml(path: &Path, keys: &HashMap<String, String>) -> bool {
    let mut sorted: Vec<(&String, &String)> = keys.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut out = String::from("version = 1\n[keys]\n");
    for (k, v) in sorted {
        out.push_str(&format!("{k} = {}\n", format_toml_string(v)));
    }
    write_private_file_atomically(path, out.as_bytes())
}

fn ensure_project_gitignore(root: &Path) -> bool {
    let path = root.join(PROJECT_FOLDER_NAME).join(".gitignore");
    let mut lines: Vec<String> = read_bounded_string(&path, MAX_PROJECT_FILE_BYTES)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .filter(|l| !l.is_empty())
        .collect();
    for entry in ["credentials.toml", "project.local.toml"] {
        if !lines.iter().any(|l| l == entry) {
            lines.push(entry.to_owned());
        }
    }
    let mut content = lines.join("\n");
    content.push('\n');
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    write_file_atomically(&path, content.as_bytes(), None).is_ok()
}

fn parse_project_font_folders(path: &Path) -> Vec<String> {
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let mut in_root = true;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_root = false;
            continue;
        }
        if in_root
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "fonts"
            && let Ok(JsonValue::Array(arr)) = serde_json::from_str::<JsonValue>(v.trim())
        {
            return arr
                .into_iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect();
        }
    }
    Vec::new()
}

fn scan_font_folder(folder: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !fs::symlink_metadata(&path)
            .ok()
            .is_some_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
        {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if !matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc")) {
            continue;
        }
        if let Some(bytes) = read_bounded_bytes(&path, 16 * 1024 * 1024)
            && let Some(family) = parse_sfnt_family_name(&bytes)
        {
            out.push((family, canonical_if_exists(&path).unwrap_or(path)));
        }
    }
    out
}

fn parse_sfnt_family_name(data: &[u8]) -> Option<String> {
    if data.len() < 12 {
        return None;
    }
    let num_tables = u16::from_be_bytes([data[4], data[5]]) as usize;
    let mut name_table: Option<(usize, usize)> = None;
    for i in 0..num_tables {
        let off = i.checked_mul(16)?.checked_add(12)?;
        let off_end = off.checked_add(16)?;
        if off_end > data.len() {
            break;
        }
        if &data[off..off + 4] == b"name" {
            let tbl_off =
                u32::from_be_bytes([data[off + 8], data[off + 9], data[off + 10], data[off + 11]])
                    as usize;
            let tbl_len = u32::from_be_bytes([
                data[off + 12],
                data[off + 13],
                data[off + 14],
                data[off + 15],
            ]) as usize;
            name_table = Some((tbl_off, tbl_len));
            break;
        }
    }
    let (tbl_off, tbl_len) = name_table?;
    let header_end = tbl_off.checked_add(6)?;
    let tbl_end = tbl_off.checked_add(tbl_len)?;
    if header_end > data.len() || tbl_end > data.len() {
        return None;
    }
    let count = u16::from_be_bytes([data[tbl_off + 2], data[tbl_off + 3]]) as usize;
    let string_offset = u16::from_be_bytes([data[tbl_off + 4], data[tbl_off + 5]]) as usize;
    let strings_base = tbl_off.checked_add(string_offset)?;
    let mut mac_fallback = None;
    for i in 0..count {
        let rec = header_end.checked_add(i.checked_mul(12)?)?;
        let rec_end = rec.checked_add(12)?;
        if rec_end > tbl_end {
            break;
        }
        let platform_id = u16::from_be_bytes([data[rec], data[rec + 1]]);
        let name_id = u16::from_be_bytes([data[rec + 6], data[rec + 7]]);
        if name_id != 1 {
            continue;
        }
        let len = u16::from_be_bytes([data[rec + 8], data[rec + 9]]) as usize;
        let str_off = u16::from_be_bytes([data[rec + 10], data[rec + 11]]) as usize;
        let Some(start) = strings_base.checked_add(str_off) else {
            continue;
        };
        let Some(end) = start.checked_add(len) else {
            continue;
        };
        if end > data.len() {
            continue;
        }
        let slice = &data[start..end];
        if platform_id == 3 && len.is_multiple_of(2) {
            let units: Vec<u16> = slice
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            if let Ok(name) = String::from_utf16(&units)
                && !name.is_empty()
            {
                return Some(name);
            }
        } else if platform_id == 1 && mac_fallback.is_none() {
            let name = String::from_utf8_lossy(slice).into_owned();
            if !name.is_empty() {
                mac_fallback = Some(name);
            }
        }
    }
    mac_fallback
}

fn extract_fn_tags(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find("\\fn") {
        let after = &rest[pos + 3..];
        let end = after.find(['\\', '}']).unwrap_or(after.len());
        let fam = after[..end].trim();
        if !fam.is_empty() {
            out.push(fam.to_owned());
        }
        rest = &after[end..];
    }
    out
}

fn list_sty_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("sty")
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            names.push(stem.to_owned());
        }
    }
    names.sort();
    names
}

fn read_sty_raw_lines(path: &Path) -> Vec<String> {
    let Some(raw) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    text.lines()
        .map(str::trim)
        .filter(|l| l.starts_with("Style:"))
        .map(str::to_owned)
        .collect()
}

fn read_sty_style_names(path: &Path) -> Vec<String> {
    read_sty_style_fields(path)
        .into_iter()
        .filter_map(|fields| {
            fields
                .first()
                .map(|b| String::from_utf8_lossy(b).into_owned())
        })
        .collect()
}

fn read_sty_style_fields(path: &Path) -> Vec<Vec<Vec<u8>>> {
    read_sty_raw_lines(path)
        .into_iter()
        .filter_map(|line| {
            let body = line.strip_prefix("Style:")?.trim();
            let fields: Vec<Vec<u8>> = body
                .split(',')
                .map(|f| f.trim().as_bytes().to_vec())
                .collect();
            if fields.first().is_some_and(|f| !f.is_empty()) {
                Some(fields)
            } else {
                None
            }
        })
        .collect()
}

fn hide_by_name_ci(project: &[String], mine: &[String]) -> Vec<TieredName> {
    let mut out = Vec::with_capacity(project.len() + mine.len());
    for name in project {
        out.push(TieredName {
            name: name.clone(),
            tier: Tier::Project,
            hidden: false,
        });
    }
    for name in mine {
        let hidden = project.iter().any(|p| p.eq_ignore_ascii_case(name));
        out.push(TieredName {
            name: name.clone(),
            tier: Tier::Mine,
            hidden,
        });
    }
    out
}

fn write_font_catalogs_toml(path: &Path, catalogs: &BTreeMap<String, Vec<String>>) -> bool {
    let mut out = String::from("version = 1\n");
    for (name, fonts) in catalogs {
        out.push_str(&format!("\n[catalogs.{}]\n", format_toml_string(name)));
        let list: Vec<String> = fonts.iter().map(|f| format_toml_string(f)).collect();
        out.push_str(&format!("fonts = [{}]\n", list.join(", ")));
    }
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    write_file_atomically(path, out.as_bytes(), None).is_ok()
}

fn write_layouts_json(path: &Path, layouts: &BTreeMap<String, JsonValue>) -> bool {
    let Ok(text) = serde_json::to_string_pretty(layouts) else {
        return false;
    };
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    write_file_atomically(path, text.as_bytes(), None).is_ok()
}

fn read_shapes_toml(path: &Path) -> Vec<ProjectShapePreset> {
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut current: Option<ProjectShapePreset> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[shapes]]" || line == "[[items]]" {
            if let Some(item) = current.take()
                && !item.name.is_empty()
            {
                out.push(item);
            }
            current = Some(ProjectShapePreset {
                name: String::new(),
                path: String::new(),
                origin_x: 0,
                origin_y: 0,
            });
            continue;
        }
        if let Some(item) = current.as_mut()
            && let Some((k, v)) = line.split_once('=')
        {
            let val = v.trim();
            match k.trim() {
                "name" => item.name = val.trim_matches('"').to_owned(),
                "path" | "drawing" => item.path = val.trim_matches('"').to_owned(),
                "originX" | "origin_x" => item.origin_x = val.parse().unwrap_or(0),
                "originY" | "origin_y" => item.origin_y = val.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    if let Some(item) = current
        && !item.name.is_empty()
    {
        out.push(item);
    }
    out
}

fn read_tags_toml(path: &Path) -> Vec<ProjectTagPreset> {
    let Some(text) = read_bounded_string(path, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut current: Option<ProjectTagPreset> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[tags]]" || line == "[[items]]" {
            if let Some(item) = current.take()
                && !item.name.is_empty()
            {
                out.push(item);
            }
            current = Some(ProjectTagPreset {
                name: String::new(),
                tag: String::new(),
            });
            continue;
        }
        if let Some(item) = current.as_mut()
            && let Some((k, v)) = line.split_once('=')
        {
            let val = v.trim().trim_matches('"').to_owned();
            match k.trim() {
                "name" => item.name = val,
                "tag" => item.tag = val,
                _ => {}
            }
        }
    }
    if let Some(item) = current
        && !item.name.is_empty()
    {
        out.push(item);
    }
    out
}

fn measure_label_width_px(text: &str) -> f32 {
    text.chars().count() as f32 * 8.0
}

pub fn document_style_names(doc: &hikari_document::SubtitleDocument) -> Vec<String> {
    let mut names = Vec::new();
    for section in doc.parts().sections.iter() {
        if matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles) {
            for record in section.records.iter() {
                if let Record::Style(style) = record {
                    names.push(String::from_utf8_lossy(&style.name).into_owned());
                }
            }
        }
    }
    names
}
