use std::fs;
use std::path::{Path, PathBuf};

use crate::controller::{RowView, SettingsImportController};
use crate::store::SettingsBackend;

/// Row visibility filter on step 2 of the legacy settings import wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportRowFilter {
    SelectableOnly,
    All,
}

/// Pure-L0 3-step wizard model wrapping [`SettingsImportController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportWizardModel {
    visible: bool,
    step: u8,
    filter: ImportRowFilter,
    root_problem: Option<String>,
    imported_count: usize,
    rolled_back: bool,
}

impl Default for ImportWizardModel {
    fn default() -> Self {
        Self::new()
    }
}

impl ImportWizardModel {
    pub fn new() -> Self {
        Self {
            visible: false,
            step: 1,
            filter: ImportRowFilter::SelectableOnly,
            root_problem: None,
            imported_count: 0,
            rolled_back: false,
        }
    }

    /// Opens the wizard on step 1.
    pub fn open(&mut self) {
        self.visible = true;
        self.step = 1;
        self.filter = ImportRowFilter::SelectableOnly;
        self.root_problem = None;
        self.imported_count = 0;
        self.rolled_back = false;
    }

    pub fn close(&mut self) {
        self.visible = false;
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn step(&self) -> u8 {
        self.step
    }

    pub fn filter(&self) -> ImportRowFilter {
        self.filter
    }

    pub fn set_filter(&mut self, filter: ImportRowFilter) {
        self.filter = filter;
    }

    pub fn root_problem(&self) -> Option<&str> {
        self.root_problem.as_deref()
    }

    pub fn imported_count(&self) -> usize {
        self.imported_count
    }

    pub fn rolled_back(&self) -> bool {
        self.rolled_back
    }

    pub fn can_advance<B: SettingsBackend>(
        &self,
        controller: &SettingsImportController<B>,
    ) -> bool {
        self.step == 1 && controller.root().is_some()
    }

    pub fn shows_next(&self) -> bool {
        self.step == 1
    }

    pub fn shows_back(&self) -> bool {
        self.step == 2
    }

    pub fn shows_import(&self) -> bool {
        self.step == 2
    }

    pub fn shows_close(&self) -> bool {
        self.step == 3
    }

    pub fn shows_cancel(&self) -> bool {
        self.step != 3
    }

    /// Adds a legacy folder; when valid, selects it and clears any root problem banner.
    pub fn add_folder<B: SettingsBackend>(
        &mut self,
        controller: &mut SettingsImportController<B>,
        folder: &str,
    ) -> bool {
        if !controller.add_root(folder) {
            self.root_problem = Some(controller.status().to_owned());
            return false;
        }
        if !controller.choose(folder) {
            self.root_problem = Some(controller.status().to_owned());
            return false;
        }
        self.root_problem = None;
        true
    }

    /// Selects a discovered root folder by path.
    pub fn select_root<B: SettingsBackend>(
        &mut self,
        controller: &mut SettingsImportController<B>,
        path: &str,
    ) -> bool {
        if controller.choose(path) {
            self.root_problem = None;
            true
        } else {
            self.root_problem = Some(controller.status().to_owned());
            false
        }
    }

    /// Advances from step 1 to step 2 when a root is selected.
    pub fn next<B: SettingsBackend>(&mut self, controller: &SettingsImportController<B>) -> bool {
        if !self.can_advance(controller) {
            return false;
        }
        self.step = 2;
        true
    }

    /// Returns from step 2 to step 1 without discarding the chosen rows.
    pub fn back(&mut self) -> bool {
        if self.step != 2 {
            return false;
        }
        self.step = 1;
        true
    }

    /// Returns the rows visible under the active [`ImportRowFilter`].
    pub fn visible_rows<B: SettingsBackend>(
        &self,
        controller: &SettingsImportController<B>,
    ) -> Vec<RowView> {
        let rows = controller.rows();
        match self.filter {
            ImportRowFilter::SelectableOnly => rows.into_iter().filter(|r| r.selectable).collect(),
            ImportRowFilter::All => rows,
        }
    }

    /// Stages the chosen rows and advances to step 3 on success.
    pub fn import<B: SettingsBackend>(
        &mut self,
        controller: &mut SettingsImportController<B>,
    ) -> bool {
        if self.step != 2 {
            return false;
        }
        let count = controller.chosen().len();
        if !controller.import_chosen() {
            return false;
        }
        self.imported_count = count;
        self.rolled_back = false;
        self.step = 3;
        true
    }

    /// Rolls back the last import generation after confirmation.
    pub fn confirm_rollback<B: SettingsBackend>(
        &mut self,
        controller: &mut SettingsImportController<B>,
    ) -> bool {
        if !controller.rollback() {
            return false;
        }
        self.rolled_back = true;
        true
    }

    /// Returns the step-3 headline after importing or rolling back.
    pub fn result_headline(&self) -> String {
        if self.rolled_back {
            "Rolled back to the settings before the last import.".to_owned()
        } else {
            format!("{} setting(s) imported.", self.imported_count)
        }
    }

    /// Returns the current import state banner shown on step 1.
    pub fn state_banner<B: SettingsBackend>(
        &self,
        controller: &SettingsImportController<B>,
    ) -> &'static str {
        if controller.pending() {
            "An import waits for the next start."
        } else if controller.can_roll_back() {
            "The last import is in effect."
        } else {
            ""
        }
    }
}

/// Read-only notice returned on startup when removed "Fix minor errors" rule files exist in the user folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedRulesNotice {
    pub path: PathBuf,
    pub message: String,
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
}

/// Checks `home` for `rules.toml` (or legacy `Rules.txt`) without modifying, moving, or deleting either file.
pub fn check_removed_features_rules(home: &Path) -> Option<RemovedRulesNotice> {
    let toml = home.join("rules.toml");
    let legacy = home.join("Rules.txt");
    let found = if is_regular_non_symlink_file(&toml) {
        toml
    } else if is_regular_non_symlink_file(&legacy) {
        legacy
    } else {
        return None;
    };
    let display = found.to_string_lossy();
    let message = format!("Fix minor errors was removed. Your rules stay in {display}, unused.");
    Some(RemovedRulesNotice {
        path: found,
        message,
    })
}
