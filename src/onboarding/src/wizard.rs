use crate::{
    GETTING_STARTED_SETTINGS, getting_started_page_of, getting_started_page_settings,
    getting_started_state,
};
use hikari_settings::{
    OptionsLists, OptionsState, SettingValue, Settings, SettingsStorage, commit_options_dialog,
};
use hikari_settings_import::{SettingsBackend, SettingsImportController};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Base Getting Started wizard page order when no legacy configuration folder is found.
pub const BASE_WIZARD_PAGES: &[&str] = &[
    "language", "look", "layout", "media", "editing", "ai", "updates", "ready",
];

/// Summary of an installed plugin theme shown on the Look page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginThemeSummary {
    pub id: String,
    pub title: String,
}

/// Outcome returned when the Getting Started wizard closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GettingStartedClose {
    Finished {
        pages_changed: Vec<String>,
        layout_preset: Option<String>,
        full_screen_on_first_video: bool,
        open_settings_at: Option<String>,
    },
    Dismissed {
        show_default_notice: bool,
    },
}

/// Checks whether a regular, non-symlink settings file already exists at `path`.
pub fn has_existing_settings_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
}

/// Checks whether any HikariSub settings or state file already exists in `folder`.
pub fn has_existing_settings_in_folder(folder: &Path) -> bool {
    ["settings.toml", "hotkeys.toml", "state.json", "hikari.ini"]
        .iter()
        .any(|name| has_existing_settings_file(&folder.join(name)))
}

/// Marks Getting Started as due when starting for the first time without an existing settings file.
pub fn mark_first_start_due<S: SettingsStorage>(
    settings: &mut Settings<S>,
    settings_file_existed: bool,
    enabled: bool,
) -> bool {
    if !settings_file_existed && enabled {
        let _ = settings.set(
            "workspace.gettingStarted",
            SettingValue::Text("due".to_owned()),
        );
        true
    } else {
        false
    }
}

/// Returns whether the Getting Started wizard is currently due to open on startup.
pub fn getting_started_due<S: SettingsStorage>(settings: &Settings<S>) -> bool {
    settings.text("workspace.gettingStarted") == "due"
}

fn resolved_shown_theme<S: SettingsStorage>(settings: &Settings<S>, system_dark: bool) -> String {
    let follow = settings.boolean("appearance.followSystem");
    let configured = settings.text("appearance.theme");
    if follow && (configured == "light" || configured == "dark" || configured.is_empty()) {
        if system_dark {
            "dark".to_owned()
        } else {
            "light".to_owned()
        }
    } else if configured.is_empty() {
        "dark".to_owned()
    } else {
        configured
    }
}

fn upsert_theme_accent(existing: &[String], theme_id: &str, accent_key: &str) -> Vec<String> {
    let prefix = format!("{theme_id}=");
    let entry = format!("{theme_id}={accent_key}");
    let mut out = Vec::with_capacity(existing.len() + 1);
    let mut replaced = false;
    for item in existing {
        if item.starts_with(&prefix) {
            if !replaced {
                out.push(entry.clone());
                replaced = true;
            }
        } else {
            out.push(item.clone());
        }
    }
    if !replaced {
        out.push(entry);
    }
    out
}

/// Pure-L0 state machine driving the Getting Started setup wizard.
#[derive(Debug, Clone)]
pub struct GettingStartedWizard {
    visible: bool,
    first_start_open: bool,
    pages: Vec<&'static str>,
    page_index: usize,
    visited: BTreeSet<String>,
    values: OptionsState,
    user_edited: BTreeSet<String>,
    layout: String,
    shown_theme: String,
    preview_theme: Option<String>,
    plugin_themes: Vec<PluginThemeSummary>,
    import_problem: Option<String>,
    user_folder: PathBuf,
    prerelease_build: bool,
}

#[derive(Debug, Clone, Copy)]
enum OpenMode {
    FirstStart { due: bool },
    Manual,
}

impl GettingStartedWizard {
    fn open_inner<S: SettingsStorage, B: SettingsBackend>(
        settings: &Settings<S>,
        lists: &OptionsLists,
        importer: Option<&mut SettingsImportController<B>>,
        user_folder: PathBuf,
        system_dark: bool,
        prerelease_build: bool,
        mode: OpenMode,
    ) -> Self {
        let mut pages: Vec<&'static str> = BASE_WIZARD_PAGES.to_vec();
        let mut imported = BTreeMap::new();
        if let Some(imp) = importer {
            imp.discover(&[]);
            if let Some(first_root) = imp.roots().first().map(|r| r.path.clone())
                && imp.choose(&first_root)
            {
                pages.insert(1, "import");
                imported = imp.chosen_values();
            }
        }
        let mut values = getting_started_state(settings, lists, &imported);
        if prerelease_build && !settings.is_set("updater.checkForStable") {
            values.insert(
                "updater.checkForStable".to_owned(),
                SettingValue::Bool(false),
            );
        }
        let mut visited = BTreeSet::new();
        if let Some(&first) = pages.first() {
            visited.insert(first.to_owned());
        }
        let (visible, first_start_open) = match mode {
            OpenMode::FirstStart { due } => (due, due),
            OpenMode::Manual => (true, false),
        };
        let shown_theme = resolved_shown_theme(settings, system_dark);
        Self {
            visible,
            first_start_open,
            pages,
            page_index: 0,
            visited,
            values,
            user_edited: BTreeSet::new(),
            layout: "Default".to_owned(),
            shown_theme,
            preview_theme: None,
            plugin_themes: Vec::new(),
            import_problem: None,
            user_folder,
            prerelease_build,
        }
    }

    /// Creates the startup wizard from a `SettingsImportController` that owns its `Settings<S>`.
    pub fn open_for_start_with_controller<S: SettingsStorage>(
        importer: &mut SettingsImportController<Settings<S>>,
        lists: &OptionsLists,
        user_folder: PathBuf,
        system_dark: bool,
        prerelease_build: bool,
    ) -> Self
    where
        Settings<S>: SettingsBackend,
    {
        let mut pages: Vec<&'static str> = BASE_WIZARD_PAGES.to_vec();
        importer.discover(&[]);
        let mut imported = BTreeMap::new();
        if let Some(first_root) = importer.roots().first().map(|r| r.path.clone())
            && importer.choose(&first_root)
        {
            pages.insert(1, "import");
            imported = importer.chosen_values();
        }
        let due = importer
            .store()
            .is_some_and(|s| getting_started_due(s.settings()));
        let (values, shown_theme) = if let Some(store) = importer.store() {
            let mut vals = getting_started_state(store.settings(), lists, &imported);
            if prerelease_build && !store.settings().is_set("updater.checkForStable") {
                vals.insert(
                    "updater.checkForStable".to_owned(),
                    SettingValue::Bool(false),
                );
            }
            (vals, resolved_shown_theme(store.settings(), system_dark))
        } else {
            (OptionsState::new(), "dark".to_owned())
        };
        let mut visited = BTreeSet::new();
        if let Some(&first) = pages.first() {
            visited.insert(first.to_owned());
        }
        Self {
            visible: due,
            first_start_open: due,
            pages,
            page_index: 0,
            visited,
            values,
            user_edited: BTreeSet::new(),
            layout: "Default".to_owned(),
            shown_theme,
            preview_theme: None,
            plugin_themes: Vec::new(),
            import_problem: None,
            user_folder,
            prerelease_build,
        }
    }

    /// Creates the startup wizard, opening automatically only when `workspace.gettingStarted` is `"due"`.
    pub fn open_for_start<S: SettingsStorage, B: SettingsBackend>(
        settings: &Settings<S>,
        lists: &OptionsLists,
        importer: Option<&mut SettingsImportController<B>>,
        user_folder: PathBuf,
        system_dark: bool,
        prerelease_build: bool,
    ) -> Self {
        let due = getting_started_due(settings);
        Self::open_inner(
            settings,
            lists,
            importer,
            user_folder,
            system_dark,
            prerelease_build,
            OpenMode::FirstStart { due },
        )
    }

    /// Opens the wizard manually from Help › Getting started, starting at page 0.
    pub fn open_manual<S: SettingsStorage, B: SettingsBackend>(
        settings: &Settings<S>,
        lists: &OptionsLists,
        importer: Option<&mut SettingsImportController<B>>,
        user_folder: PathBuf,
        system_dark: bool,
        prerelease_build: bool,
    ) -> Self {
        Self::open_inner(
            settings,
            lists,
            importer,
            user_folder,
            system_dark,
            prerelease_build,
            OpenMode::Manual,
        )
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn pages(&self) -> &[&'static str] {
        &self.pages
    }

    pub fn page_index(&self) -> usize {
        self.page_index
    }

    pub fn page_id(&self) -> &'static str {
        self.pages.get(self.page_index).copied().unwrap_or("")
    }

    pub fn can_go_back(&self) -> bool {
        self.page_index > 0
    }

    pub fn visited(&self, page_id: &str) -> bool {
        self.visited.contains(page_id)
    }

    pub fn values(&self) -> &OptionsState {
        &self.values
    }

    pub fn layout(&self) -> &str {
        &self.layout
    }

    pub fn shown_theme(&self) -> &str {
        &self.shown_theme
    }

    pub fn preview_theme(&self) -> Option<&str> {
        self.preview_theme.as_deref()
    }

    pub fn import_problem(&self) -> Option<&str> {
        self.import_problem.as_deref()
    }

    pub fn user_folder(&self) -> &Path {
        &self.user_folder
    }

    pub fn plugin_themes(&self) -> &[PluginThemeSummary] {
        &self.plugin_themes
    }

    pub fn shows_plugin_themes(&self) -> bool {
        !self.plugin_themes.is_empty()
    }

    pub fn install_plugin_theme(&mut self, theme: PluginThemeSummary) {
        if let Some(existing) = self.plugin_themes.iter_mut().find(|t| t.id == theme.id) {
            *existing = theme;
        } else {
            self.plugin_themes.push(theme);
        }
    }

    pub fn uninstall_plugin_theme(&mut self, id: &str) {
        self.plugin_themes.retain(|t| t.id != id);
    }

    pub fn stable_recommended(&self) -> bool {
        !self.prerelease_build
    }

    /// Returns the heading title key for the current wizard page.
    pub fn title(&self) -> &'static str {
        match self.page_id() {
            "language" => "Welcome to HikariSub",
            "import" => "Bring your settings",
            "look" => "Look",
            "layout" => "Layout",
            "media" => "Video and audio",
            "editing" => "Editing",
            "ai" => "AI",
            "updates" => "Updates and privacy",
            "ready" => "You’re set",
            _ => "",
        }
    }

    /// Returns `"Finish"` on the Ready page and `"Next"` on earlier steps.
    pub fn next_label(&self) -> &'static str {
        if self.page_id() == "ready" {
            "Finish"
        } else {
            "Next"
        }
    }

    /// Returns the settings key opened by the "Later" link on the current page, if any.
    pub fn later_setting(&self) -> Option<&'static str> {
        match self.page_id() {
            "language" => Some("program.language"),
            "look" => Some("appearance.theme"),
            "media" => Some("audio.outputDevice"),
            "editing" => Some("autosave.maxFiles"),
            "ai" => Some("ai.off"),
            "updates" => Some("updater.autoCheck"),
            _ => None,
        }
    }

    /// Returns the Settings dialog section targeted by the "Later" link on the current page.
    pub fn later_settings_page(&self) -> Option<&'static str> {
        match self.page_id() {
            "language" => Some("general"),
            "look" => Some("appearance"),
            "media" => Some("audio"),
            "editing" => Some("editing"),
            "ai" => Some("ai"),
            "updates" => Some("updates"),
            _ => None,
        }
    }

    /// Returns the formatted summary value shown on the Ready page for `step`.
    pub fn summary_value(&self, step: &str) -> String {
        match step {
            "layout" => {
                if self.layout == "fullScreen" {
                    "Full screen, once a video is open".to_owned()
                } else {
                    self.layout.clone()
                }
            }
            "ai" => {
                let off = !matches!(self.values.get("ai.off"), Some(SettingValue::Bool(false)));
                if off {
                    "Off".to_owned()
                } else {
                    "On".to_owned()
                }
            }
            "updates" => {
                let stable = !matches!(
                    self.values.get("updater.checkForStable"),
                    Some(SettingValue::Bool(false))
                );
                let auto = matches!(
                    self.values.get("updater.autoCheck"),
                    Some(SettingValue::Bool(true))
                );
                match (stable, auto) {
                    (true, true) => "Stable only, automatically".to_owned(),
                    (true, false) => "Stable only, not automatically".to_owned(),
                    (false, true) => "Pre-releases, automatically".to_owned(),
                    (false, false) => "Pre-releases, not automatically".to_owned(),
                }
            }
            _ => String::new(),
        }
    }

    /// Stages a setting change in the wizard without mutating live settings.
    pub fn put(&mut self, setting: &str, value: SettingValue) {
        self.values.insert(setting.to_owned(), value);
        self.user_edited.insert(setting.to_owned());
    }

    /// Selects a theme card on the Look page, turning off system-scheme following and updating preview.
    pub fn select_theme(&mut self, theme_id: &str) {
        self.put("appearance.theme", SettingValue::Text(theme_id.to_owned()));
        self.put("appearance.followSystem", SettingValue::Bool(false));
        self.shown_theme = theme_id.to_owned();
        self.preview_theme = Some(theme_id.to_owned());
    }

    /// Selects an accent preset for the currently displayed theme without altering other themes or `followSystem`.
    pub fn select_accent(&mut self, accent_key: &str) {
        let existing = match self.values.get("appearance.accents") {
            Some(SettingValue::List(list)) => list.clone(),
            _ => Vec::new(),
        };
        let updated = upsert_theme_accent(&existing, &self.shown_theme, accent_key);
        self.put("appearance.accents", SettingValue::List(updated));
    }

    /// Selects a layout choice on the Layout page (`"Default"`, `"Timing"`, `"Typesetting"`, or `"fullScreen"`).
    pub fn select_layout(&mut self, layout_id: &str) {
        self.layout = layout_id.to_owned();
    }

    /// Navigates directly to `index` (clamped to valid pages), marking it visited.
    pub fn go_to(&mut self, index: usize) -> bool {
        if index >= self.pages.len() {
            return false;
        }
        self.page_index = index;
        if let Some(&id) = self.pages.get(index) {
            self.visited.insert(id.to_owned());
        }
        true
    }

    /// Navigates directly to the page with ID `page_id`.
    pub fn go_to_page(&mut self, page_id: &str) -> bool {
        let Some(idx) = self.pages.iter().position(|&p| p == page_id) else {
            return false;
        };
        self.go_to(idx)
    }

    /// Moves one step back when possible.
    pub fn back(&mut self) -> bool {
        if self.page_index == 0 {
            return false;
        }
        self.go_to(self.page_index - 1)
    }

    /// Advances one step forward, refreshing non-user-edited values from `importer` when leaving the Import page.
    pub fn next<S: SettingsStorage, B: SettingsBackend>(
        &mut self,
        settings: &Settings<S>,
        lists: &OptionsLists,
        importer: Option<&SettingsImportController<B>>,
    ) -> bool {
        let leaving_import = self.page_id() == "import";
        if leaving_import && let Some(imp) = importer {
            self.merge_imported_values(settings, lists, imp);
        }
        if self.page_index + 1 >= self.pages.len() {
            return false;
        }
        self.go_to(self.page_index + 1)
    }

    fn merge_imported_values<S: SettingsStorage, B: SettingsBackend>(
        &mut self,
        settings: &Settings<S>,
        lists: &OptionsLists,
        importer: &SettingsImportController<B>,
    ) {
        if importer.plan().is_none() {
            return;
        }
        let refreshed = getting_started_state(settings, lists, &importer.chosen_values());
        for (id, value) in refreshed {
            if !self.user_edited.contains(&id) {
                self.values.insert(id, value);
            }
        }
    }

    /// Updates the legacy encoding interpretation on the Import page and refreshes non-edited page values.
    pub fn set_import_interpretation<S: SettingsStorage, B: SettingsBackend>(
        &mut self,
        settings: &Settings<S>,
        lists: &OptionsLists,
        importer: &mut SettingsImportController<B>,
        interpretation: i32,
    ) {
        importer.set_interpretation(interpretation);
        self.merge_imported_values(settings, lists, importer);
    }

    /// Re-reads the selected legacy folder after a stale-source error and clears the import problem banner.
    pub fn read_import_again<S: SettingsStorage, B: SettingsBackend>(
        &mut self,
        settings: &Settings<S>,
        lists: &OptionsLists,
        importer: &mut SettingsImportController<B>,
    ) -> bool {
        let Some(root_str) = importer
            .root()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| importer.roots().first().map(|r| r.path.clone()))
        else {
            return false;
        };
        if !importer.choose(&root_str) {
            self.import_problem = Some(importer.status().to_owned());
            return false;
        }
        self.import_problem = None;
        self.merge_imported_values(settings, lists, importer);
        true
    }

    /// Invokes `open` with the user's configuration folder shown on the Ready page.
    pub fn open_user_folder(&self, open: impl FnOnce(&Path)) {
        open(&self.user_folder);
    }

    /// Dismisses or skips the wizard without writing staged settings, marking Getting Started `"done"`.
    pub fn dismiss<S: SettingsStorage>(
        &mut self,
        settings: &mut Settings<S>,
    ) -> GettingStartedClose {
        self.visible = false;
        self.preview_theme = None;
        let _ = settings.set(
            "workspace.gettingStarted",
            SettingValue::Text("done".to_owned()),
        );
        GettingStartedClose::Dismissed {
            show_default_notice: self.first_start_open,
        }
    }

    /// Advances one step forward using the `Settings<S>` owned by `importer`.
    pub fn next_with_controller<S: SettingsStorage>(
        &mut self,
        importer: &SettingsImportController<Settings<S>>,
        lists: &OptionsLists,
    ) -> bool
    where
        Settings<S>: SettingsBackend,
    {
        if self.page_id() == "import"
            && let Some(store) = importer.store()
        {
            self.merge_imported_values(store.settings(), lists, importer);
        }
        if self.page_index + 1 >= self.pages.len() {
            return false;
        }
        self.go_to(self.page_index + 1)
    }

    /// Updates the legacy encoding interpretation using the `Settings<S>` owned by `importer`.
    pub fn set_import_interpretation_with_controller<S: SettingsStorage>(
        &mut self,
        importer: &mut SettingsImportController<Settings<S>>,
        lists: &OptionsLists,
        interpretation: i32,
    ) where
        Settings<S>: SettingsBackend,
    {
        importer.set_interpretation(interpretation);
        if importer.plan().is_none() {
            return;
        }
        let imported = importer.chosen_values();
        if let Some(store) = importer.store() {
            let refreshed = getting_started_state(store.settings(), lists, &imported);
            for (id, value) in refreshed {
                if !self.user_edited.contains(&id) {
                    self.values.insert(id, value);
                }
            }
        }
    }

    /// Re-reads the selected legacy folder using the `Settings<S>` owned by `importer`.
    pub fn read_import_again_with_controller<S: SettingsStorage>(
        &mut self,
        importer: &mut SettingsImportController<Settings<S>>,
        lists: &OptionsLists,
    ) -> bool
    where
        Settings<S>: SettingsBackend,
    {
        let Some(root_str) = importer
            .root()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| importer.roots().first().map(|r| r.path.clone()))
        else {
            return false;
        };
        if !importer.choose(&root_str) {
            self.import_problem = Some(importer.status().to_owned());
            return false;
        }
        self.import_problem = None;
        let imported = importer.chosen_values();
        if let Some(store) = importer.store() {
            let refreshed = getting_started_state(store.settings(), lists, &imported);
            for (id, value) in refreshed {
                if !self.user_edited.contains(&id) {
                    self.values.insert(id, value);
                }
            }
        }
        true
    }

    /// Commits staged settings and legacy import using the `Settings<S>` owned by `importer`.
    pub fn finish_with_controller<S: SettingsStorage>(
        &mut self,
        importer: &mut SettingsImportController<Settings<S>>,
        lists: &OptionsLists,
        open_settings_at: Option<String>,
    ) -> Result<GettingStartedClose, String>
    where
        Settings<S>: SettingsBackend,
    {
        let page_settings = getting_started_page_settings(&self.values);
        let has_import = self.pages.contains(&"import");
        if has_import && !importer.import_chosen_but(&page_settings) {
            let reason = importer.status().to_owned();
            self.import_problem = Some(reason.clone());
            let _ = self.go_to_page("import");
            return Err(reason);
        }
        let Some(store) = importer.store_mut() else {
            return Err("settings store unavailable".to_owned());
        };
        Ok(self.commit_pages(
            store.settings_mut(),
            lists,
            &page_settings,
            has_import,
            open_settings_at,
        ))
    }

    /// Commits staged settings and optional legacy import, or stays open on `"import"` if import staging fails.
    pub fn finish<S: SettingsStorage, B: SettingsBackend>(
        &mut self,
        settings: &mut Settings<S>,
        lists: &OptionsLists,
        importer: Option<&mut SettingsImportController<B>>,
        open_settings_at: Option<String>,
    ) -> Result<GettingStartedClose, String> {
        let page_settings = getting_started_page_settings(&self.values);
        let has_import = self.pages.contains(&"import");
        if has_import
            && let Some(imp) = importer
            && !imp.import_chosen_but(&page_settings)
        {
            let reason = imp.status().to_owned();
            self.import_problem = Some(reason.clone());
            let _ = self.go_to_page("import");
            return Err(reason);
        }
        Ok(self.commit_pages(
            settings,
            lists,
            &page_settings,
            has_import,
            open_settings_at,
        ))
    }

    fn commit_pages<S: SettingsStorage>(
        &mut self,
        settings: &mut Settings<S>,
        lists: &OptionsLists,
        page_settings: &BTreeSet<String>,
        has_import: bool,
        open_settings_at: Option<String>,
    ) -> GettingStartedClose {
        let live_before = getting_started_state(settings, lists, &BTreeMap::new());
        let mut filtered = OptionsState::new();
        for id in page_settings {
            if let Some(value) = self.values.get(id) {
                filtered.insert(id.clone(), value.clone());
            }
        }

        let mut pages_changed = Vec::new();
        if has_import {
            pages_changed.push("import".to_owned());
        }
        for (id, value) in &filtered {
            if live_before.get(id) != Some(value) {
                let page = getting_started_page_of(id).to_owned();
                if !pages_changed.contains(&page) {
                    pages_changed.push(page);
                }
            }
        }

        let _ = commit_options_dialog(settings, lists, &filtered);
        for &id in GETTING_STARTED_SETTINGS {
            if id.starts_with("appearance.")
                && page_settings.contains(id)
                && let Some(value) = filtered.get(id)
                && settings.value(id) != *value
            {
                let _ = settings.set(id, value.clone());
            }
        }

        let (layout_preset, full_screen_on_first_video) = match self.layout.as_str() {
            "fullScreen" => (Some("Typesetting".to_owned()), true),
            "" | "Default" => (None, false),
            preset => (Some(preset.to_owned()), false),
        };

        let _ = settings.set(
            "workspace.gettingStarted",
            SettingValue::Text("done".to_owned()),
        );
        self.visible = false;
        self.preview_theme = None;
        self.import_problem = None;

        GettingStartedClose::Finished {
            pages_changed,
            layout_preset,
            full_screen_on_first_video,
            open_settings_at,
        }
    }

    /// Finishes the wizard and requests opening Settings at the current page's linked setting.
    pub fn later<S: SettingsStorage, B: SettingsBackend>(
        &mut self,
        settings: &mut Settings<S>,
        lists: &OptionsLists,
        importer: Option<&mut SettingsImportController<B>>,
    ) -> Result<GettingStartedClose, String> {
        let target = self.later_setting().map(str::to_owned);
        self.finish(settings, lists, importer, target)
    }
}
