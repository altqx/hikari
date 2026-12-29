use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hikari_settings::SettingValue;

use crate::decode::Interpretation;
use crate::note::RowNote;
use crate::plan::{
    Plan, PlanOptions, Receipt, RowKind, apply_plan, build_plan, disposition_name, proposed_rows,
};
use crate::store::{
    Root, SettingsBackend, SettingsImportStore, Snapshot, SnapshotError, StoreResult,
};

/// Display view of one discovered legacy or Aegisub root folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootView {
    pub path: String,
    pub files: String,
    pub name: String,
}

/// Display view of one row in an active import plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowView {
    pub id: String,
    pub kind: String,
    pub source: String,
    pub key: String,
    pub raw: String,
    pub destination: String,
    pub value: String,
    pub current: String,
    pub disposition: String,
    pub notes: Vec<RowNote>,
    pub selectable: bool,
    pub paths: Vec<String>,
}

/// What the last step of [`SettingsImportController`] has to say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ImportStatus {
    #[default]
    Clear,
    NothingFound,
    NoSettingsIn(String),
    Unreadable(SnapshotError),
    Imported,
    AlreadyInEffect,
    SourcesChanged,
    SettingsChanged,
    StagingFailed,
    NothingToRollBack,
    RolledBack,
}

fn value_text(value: Option<&SettingValue>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    match value {
        SettingValue::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        SettingValue::Int(i) => i.to_string(),
        SettingValue::Text(s) => s.clone(),
        SettingValue::List(items) => items.join(" | "),
    }
}

fn kind_name(kind: RowKind) -> &'static str {
    match kind {
        RowKind::File => "file",
        RowKind::Setting => "setting",
        RowKind::Shortcut => "shortcut",
        RowKind::Macro => "macro",
        RowKind::Collection => "collection",
    }
}

fn program_of(root: &Root) -> &'static str {
    if root.files.iter().any(|f| f == "hotkey.json") {
        return "Aegisub";
    }
    if root
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Kainote"))
    {
        return "Kainote";
    }
    "HikariSub 0.0.x"
}

fn to_native_path_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        raw.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        raw.into_owned()
    }
}

/// UI-agnostic controller driving root discovery, review selection, activation, and rollback.
pub struct SettingsImportController<B: SettingsBackend> {
    store: Option<SettingsImportStore<B>>,
    roots: Vec<Root>,
    default_folders: Vec<PathBuf>,
    root: Option<PathBuf>,
    snapshot: Option<Snapshot>,
    plan: Option<Plan>,
    previous: Option<Receipt>,
    revision: String,
    chosen: BTreeSet<String>,
    interpretation: i32,
    status: ImportStatus,
}

impl<B: SettingsBackend> SettingsImportController<B> {
    /// Creates a controller backed by `store` (`None` leaves the controller unavailable).
    pub fn new(store: Option<SettingsImportStore<B>>, default_folders: Vec<PathBuf>) -> Self {
        Self {
            store,
            roots: Vec::new(),
            default_folders,
            root: None,
            snapshot: None,
            plan: None,
            previous: None,
            revision: String::new(),
            chosen: BTreeSet::new(),
            interpretation: 0,
            status: ImportStatus::Clear,
        }
    }

    pub fn roots(&self) -> Vec<RootView> {
        self.roots
            .iter()
            .map(|r| RootView {
                path: to_native_path_string(&r.path),
                files: r.files.join(", "),
                name: program_of(r).to_owned(),
            })
            .collect()
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn rows(&self) -> Vec<RowView> {
        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        plan.rows
            .iter()
            .map(|r| RowView {
                id: r.id.clone(),
                kind: kind_name(r.kind).to_owned(),
                source: r.source.clone(),
                key: r.source_key.clone(),
                raw: r.raw.clone(),
                destination: r.destination.clone(),
                value: value_text(r.value.as_ref()),
                current: value_text(r.current.as_ref()),
                disposition: disposition_name(r.disposition).to_owned(),
                notes: r.notes.clone(),
                selectable: r.selectable,
                paths: r.unresolved_paths.clone(),
            })
            .collect()
    }

    pub fn chosen_ids(&self) -> Vec<String> {
        self.chosen.iter().cloned().collect()
    }

    pub fn chosen(&self) -> &BTreeSet<String> {
        &self.chosen
    }

    pub fn ambiguous_encoding(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| p.ambiguous_encoding)
    }

    pub fn interpretation(&self) -> i32 {
        self.interpretation
    }

    pub fn set_interpretation(&mut self, interpretation: i32) {
        if interpretation == self.interpretation {
            return;
        }
        self.interpretation = interpretation;
        self.propose();
    }

    pub fn status(&self) -> &ImportStatus {
        &self.status
    }

    pub fn available(&self) -> bool {
        self.store.is_some()
    }

    pub fn pending(&self) -> bool {
        self.store
            .as_ref()
            .is_some_and(SettingsImportStore::pending)
    }

    pub fn can_roll_back(&self) -> bool {
        self.store
            .as_ref()
            .is_some_and(SettingsImportStore::can_roll_back)
    }

    /// Scans `candidates` (or `default_folders` when empty) for legacy/Aegisub roots.
    pub fn discover(&mut self, candidates: &[PathBuf]) {
        let list = if candidates.is_empty() {
            &self.default_folders
        } else {
            candidates
        };
        self.roots = SettingsImportStore::<B>::discover_roots(list);
        self.status = if self.roots.is_empty() {
            ImportStatus::NothingFound
        } else {
            ImportStatus::Clear
        };
    }

    /// Adds a filesystem path to the discovered root list.
    pub fn add_root(&mut self, folder: &str) -> bool {
        let path = PathBuf::from(folder);
        let Some(root) = SettingsImportStore::<B>::inspect_root(&path) else {
            self.status = ImportStatus::NoSettingsIn(to_native_path_string(&path));
            return false;
        };
        if !self.roots.iter().any(|r| r.path == root.path) {
            self.roots.push(root);
        }
        self.status = ImportStatus::Clear;
        true
    }

    /// Snapshots `root_path` and builds the proposed import plan; a root that can't be read
    /// leaves no plan.
    pub fn choose(&mut self, root_path: &str) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let path = PathBuf::from(root_path);
        let read = SettingsImportStore::<B>::inspect_root(&path)
            .ok_or_else(|| ImportStatus::NoSettingsIn(to_native_path_string(&path)))
            .and_then(|root| store.snapshot(&root).map_err(ImportStatus::Unreadable));
        self.root = Some(path);
        self.interpretation = 0;
        self.plan = None;
        self.chosen.clear();
        let (snapshot, status) = match read {
            Ok(snapshot) => (Some(snapshot), ImportStatus::Clear),
            Err(status) => (None, status),
        };
        self.snapshot = snapshot;
        self.propose();
        self.status = status;
        self.snapshot.is_some()
    }

    /// Toggles selection of a single selectable row ID.
    pub fn set_chosen(&mut self, id: &str, chosen: bool) {
        let Some(plan) = &self.plan else {
            return;
        };
        let Some(row) = plan.row(id) else {
            return;
        };
        if !row.selectable {
            return;
        }
        if chosen {
            self.chosen.insert(row.id.clone());
        } else {
            self.chosen.remove(&row.id);
        }
    }

    /// Selects or clears all selectable rows matching `"proposed"` or a disposition wire name.
    pub fn choose_all(&mut self, which: &str, chosen: bool) {
        let Some(plan) = &self.plan else {
            return;
        };
        if which == "proposed" {
            self.chosen = proposed_rows(plan);
        } else {
            for r in &plan.rows {
                if !r.selectable || disposition_name(r.disposition) != which {
                    continue;
                }
                if chosen {
                    self.chosen.insert(r.id.clone());
                } else {
                    self.chosen.remove(&r.id);
                }
            }
        }
    }

    /// Stages the currently chosen rows to take effect on the next start.
    pub fn import_chosen(&mut self) -> bool {
        let (Some(store), Some(plan), Some(snapshot)) = (&self.store, &self.plan, &self.snapshot)
        else {
            return false;
        };
        let result = store.activate(plan, &self.chosen, snapshot, &self.revision);
        match result {
            StoreResult::Activated => {
                self.status = ImportStatus::Imported;
                self.propose();
                true
            }
            StoreResult::NoChange => {
                self.status = ImportStatus::AlreadyInEffect;
                true
            }
            StoreResult::StaleSources => {
                self.status = ImportStatus::SourcesChanged;
                false
            }
            StoreResult::StaleDestination => {
                self.status = ImportStatus::SettingsChanged;
                self.propose();
                false
            }
            StoreResult::StagingFailed => {
                self.status = ImportStatus::StagingFailed;
                false
            }
            StoreResult::NothingToRollBack => false,
        }
    }

    /// Computes the setting values that importing the currently chosen rows would yield.
    pub fn chosen_values(&self) -> BTreeMap<String, SettingValue> {
        let (Some(store), Some(plan)) = (&self.store, &self.plan) else {
            return BTreeMap::new();
        };
        apply_plan(plan, &self.chosen, &store.destination()).values
    }

    /// Imports the chosen rows except those whose destination is in `skip`.
    pub fn import_chosen_but(&mut self, skip: &BTreeSet<String>) -> bool {
        if self.store.is_none() || self.plan.is_none() {
            return false;
        }
        let chosen = self.chosen.clone();
        self.rebuild();
        self.chosen.clear();
        if let Some(plan) = &self.plan {
            for id in &chosen {
                if let Some(row) = plan.row(id)
                    && row.selectable
                    && !skip.contains(&row.destination)
                {
                    self.chosen.insert(row.id.clone());
                }
            }
        }
        if self.chosen.is_empty() || self.import_chosen() {
            return true;
        }
        if let Some(plan) = &self.plan {
            for id in &chosen {
                if let Some(row) = plan.row(id)
                    && row.selectable
                {
                    self.chosen.insert(row.id.clone());
                }
            }
        }
        false
    }

    pub fn rollback_edits(&self) -> Vec<String> {
        self.store
            .as_ref()
            .map(SettingsImportStore::edits_since_activation)
            .unwrap_or_default()
    }

    pub fn kept_edits(&self) -> Vec<String> {
        self.store
            .as_ref()
            .map(SettingsImportStore::edits_kept_over_import)
            .unwrap_or_default()
    }

    /// Schedules rollback to the previous generation for the next start.
    pub fn rollback(&mut self) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let refusal = match store.rollback() {
            StoreResult::Activated => None,
            StoreResult::StagingFailed => Some(ImportStatus::StagingFailed),
            _ => Some(ImportStatus::NothingToRollBack),
        };
        if let Some(refusal) = refusal {
            self.status = refusal;
            return false;
        }
        self.status = ImportStatus::RolledBack;
        if self.snapshot.is_some() {
            self.propose();
        }
        true
    }

    fn rebuild(&mut self) {
        let (Some(store), Some(snapshot)) = (&self.store, &self.snapshot) else {
            return;
        };
        self.previous = store.active_receipt();
        let interpretation = match self.interpretation {
            1 => Some(Interpretation::Latin1),
            2 => Some(Interpretation::Windows1252),
            _ => None,
        };
        let opts = PlanOptions {
            interpretation,
            theme_files: snapshot.theme_files.clone(),
            previous: self.previous.as_ref(),
            ..PlanOptions::default()
        };
        self.revision = store.revision();
        let dest = store.destination();
        self.plan = Some(build_plan(&snapshot.sources, &dest, &opts));
    }

    fn propose(&mut self) {
        self.rebuild();
        if let Some(plan) = &self.plan {
            self.chosen = proposed_rows(plan);
        }
    }
}
