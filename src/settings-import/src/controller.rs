use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hikari_settings::SettingValue;

use crate::decode::Interpretation;
use crate::plan::{
    Disposition, Plan, PlanOptions, Receipt, RowKind, apply_plan, build_plan, disposition_name,
    proposed_rows,
};
use crate::store::{Root, SettingsBackend, SettingsImportStore, Snapshot, StoreResult};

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
    pub reason: String,
    pub selectable: bool,
    pub paths: Vec<String>,
}

/// Change counters emitted by [`SettingsImportController`] when observable state updates.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ControllerSignals {
    pub roots_changed: usize,
    pub plan_changed: usize,
    pub chosen_changed: usize,
    pub status_changed: usize,
    pub state_changed: usize,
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

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_folder_input(input: &str) -> PathBuf {
    if let Some(rest) = input.strip_prefix("file://") {
        let path_part = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = percent_decode(path_part);
        #[cfg(windows)]
        {
            let trimmed = if decoded.starts_with('/')
                && decoded
                    .as_bytes()
                    .get(1)
                    .is_some_and(u8::is_ascii_alphabetic)
                && decoded.as_bytes().get(2) == Some(&b':')
            {
                &decoded[1..]
            } else {
                decoded.as_str()
            };
            return PathBuf::from(trimmed);
        }
        #[cfg(not(windows))]
        {
            return PathBuf::from(decoded);
        }
    }
    PathBuf::from(input)
}

/// UI-agnostic controller driving root discovery, review selection, activation, and rollback.
pub struct SettingsImportController<B: SettingsBackend> {
    store: Option<SettingsImportStore<B>>,
    roots: Vec<Root>,
    default_folders: Vec<PathBuf>,
    snapshot: Option<Snapshot>,
    plan: Option<Plan>,
    previous: Option<Receipt>,
    revision: String,
    chosen: BTreeSet<String>,
    interpretation: i32,
    status: String,
    signals: ControllerSignals,
}

impl<B: SettingsBackend> SettingsImportController<B> {
    /// Creates a controller backed by `store` (`None` leaves the controller unavailable).
    pub fn new(store: Option<SettingsImportStore<B>>, default_folders: Vec<PathBuf>) -> Self {
        Self {
            store,
            roots: Vec::new(),
            default_folders,
            snapshot: None,
            plan: None,
            previous: None,
            revision: String::new(),
            chosen: BTreeSet::new(),
            interpretation: 0,
            status: String::new(),
            signals: ControllerSignals::default(),
        }
    }

    pub fn store(&self) -> Option<&SettingsImportStore<B>> {
        self.store.as_ref()
    }

    pub fn store_mut(&mut self) -> Option<&mut SettingsImportStore<B>> {
        self.store.as_mut()
    }

    pub fn signals(&self) -> ControllerSignals {
        self.signals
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
        self.snapshot.as_ref().map(|s| s.root.as_path())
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
                reason: r.reason.clone(),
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

    pub fn plan(&self) -> Option<&Plan> {
        self.plan.as_ref()
    }

    pub fn summary(&self) -> String {
        let Some(plan) = &self.plan else {
            return String::new();
        };
        let mut change = 0usize;
        let mut missing = 0usize;
        let mut unchanged = 0usize;
        let mut unresolved = 0usize;
        let mut excluded = 0usize;
        let mut retired = 0usize;
        for r in &plan.rows {
            match r.disposition {
                Disposition::Change => change += 1,
                Disposition::Missing => missing += 1,
                Disposition::Unchanged => unchanged += 1,
                Disposition::Unresolved => unresolved += 1,
                Disposition::Excluded => excluded += 1,
                Disposition::Retired => retired += 1,
                Disposition::Read | Disposition::Superseded => {}
            }
        }
        format!(
            "{} to import of {} changes, {} unchanged, {} unresolved, {} excluded, {} retired",
            self.chosen.len(),
            change + missing,
            unchanged,
            unresolved,
            excluded,
            retired
        )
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

    pub fn status(&self) -> &str {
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

    pub fn default_folders(&self) -> &[PathBuf] {
        &self.default_folders
    }

    /// Scans `candidates` (or `default_folders` when empty) for legacy/Aegisub roots.
    pub fn discover(&mut self, candidates: &[PathBuf]) {
        let list = if candidates.is_empty() {
            &self.default_folders
        } else {
            candidates
        };
        self.roots = SettingsImportStore::<B>::discover_roots(list);
        self.signals.roots_changed += 1;
        let msg = if self.roots.is_empty() {
            "Nothing to import was found. Choose a folder.".to_owned()
        } else {
            String::new()
        };
        self.set_status(msg);
    }

    /// Adds a filesystem path or `file://` URL to the discovered root list.
    pub fn add_root(&mut self, folder: &str) -> bool {
        let path = parse_folder_input(folder);
        let Some(root) = SettingsImportStore::<B>::inspect_root(&path) else {
            self.set_status(format!(
                "{} holds no legacy settings (no “Config” or “Dictionary” folder).",
                to_native_path_string(&path)
            ));
            return false;
        };
        if !self.roots.iter().any(|r| r.path == root.path) {
            self.roots.push(root);
            self.signals.roots_changed += 1;
        }
        self.set_status(String::new());
        true
    }

    /// Snapshots `root_path` and builds the proposed import plan.
    pub fn choose(&mut self, root_path: &str) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let path = parse_folder_input(root_path);
        let Some(root) = SettingsImportStore::<B>::inspect_root(&path) else {
            return false;
        };
        match store.snapshot(&root) {
            Ok(snap) => {
                self.snapshot = Some(snap);
                self.interpretation = 0;
                self.propose();
                self.set_status(String::new());
                true
            }
            Err(err) => {
                self.set_status(err);
                false
            }
        }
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
        let changed = if chosen {
            self.chosen.insert(row.id.clone())
        } else {
            self.chosen.remove(&row.id)
        };
        if changed {
            self.signals.chosen_changed += 1;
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
        self.signals.chosen_changed += 1;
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
                self.set_status(
                    "Imported. The settings take effect when HikariSub starts again; a setting you change before then keeps your change. The legacy files were not changed.".to_owned(),
                );
                self.signals.state_changed += 1;
                self.propose();
                true
            }
            StoreResult::NoChange => {
                self.set_status(
                    "Nothing to import: the chosen settings are already in effect.".to_owned(),
                );
                true
            }
            StoreResult::StaleSources => {
                self.set_status(
                    "The legacy files changed since they were read. Read them again to review the changes.".to_owned(),
                );
                false
            }
            StoreResult::StaleDestination => {
                self.set_status(
                    "The current settings changed since this review. Review the import again."
                        .to_owned(),
                );
                self.propose();
                false
            }
            StoreResult::StagingFailed => {
                self.set_status(
                    "The import could not be prepared; the current settings stay in effect."
                        .to_owned(),
                );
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
        self.signals.plan_changed += 1;
        self.signals.chosen_changed += 1;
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
        self.signals.chosen_changed += 1;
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
        if store.rollback() != StoreResult::Activated {
            self.set_status(
                "There is no earlier generation of the settings to go back to.".to_owned(),
            );
            return false;
        }
        self.set_status(
            "The settings before the import take effect when HikariSub starts again.".to_owned(),
        );
        self.signals.state_changed += 1;
        if self.snapshot.is_some() {
            self.propose();
        }
        true
    }

    fn set_status(&mut self, status: String) {
        if self.status == status {
            return;
        }
        self.status = status;
        self.signals.status_changed += 1;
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
        self.signals.plan_changed += 1;
        self.signals.chosen_changed += 1;
    }
}
