use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{
    ACTIVE_LINE_KEY, AutosaveRequest, AutosaveResult, Command, DocumentId, DocumentSession,
    DocumentStore, RecoveryContent, RecoveryEntry, RecoveryStore, Selection, SharedLine,
    SubtitleDocument, start_background_autosave,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{MemoryStorage, SettingValue, Settings, ids};
use hikari_shell::colour_to_rgba;
use hikari_subtitle::{Document, SubtitleFormat};
use hikari_task_pool::TaskPool;
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_workspace::Workspace;

use crate::tab_bar::read_bounded_bytes;

const MAX_RECOVERY_FILE_BYTES: u64 = 16 * 1024 * 1024;
const GENERATOR_VERSION: &[u8] = b"0.1.0-beta.7";
const MIN_AUTOSAVE_INTERVAL_MS: u64 = 5_000;
const MAX_AUTOSAVE_INTERVAL_MS: u64 = 3_600_000;
const AUTOSAVE_STATUS_DURATION_MS: u64 = 5_000;

static NEXT_SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn live_sessions() -> &'static Mutex<BTreeSet<String>> {
    static LIVE: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(BTreeSet::new()))
}

fn register_live_session(id: &str) {
    live_sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_owned());
}

fn unregister_live_session(id: &str) {
    live_sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
}

fn is_session_live(id: &str) -> bool {
    live_sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(id)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn key_hash(input: &str) -> String {
    let mut hash: u64 = 1_469_598_103_934_665_603;
    for b in input.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    format!("{hash:016x}")
}

/// Optional hook invoked on the worker thread right before each background recovery write.
pub type BeforeWriteHook = Arc<dyn Fn() + Send + Sync + 'static>;

/// Configuration for [`RecoveryCoordinator`].
#[derive(Clone, Debug)]
pub struct RecoveryOptions {
    pub recovery_dir: PathBuf,
    pub autosave_interval_override_ms: Option<u64>,
    pub started_with_paths: bool,
}

impl RecoveryOptions {
    pub fn new(recovery_dir: impl Into<PathBuf>) -> Self {
        Self {
            recovery_dir: recovery_dir.into(),
            autosave_interval_override_ms: None,
            started_with_paths: false,
        }
    }
}

/// Summary of one recovered or earlier-saved generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecoveryGenerationSummary {
    pub generation: u64,
    pub written_ms: u64,
}

/// Summary of one recovery or earlier-save bundle exposed to UI surfaces.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecoveryBundleSummary {
    pub key: String,
    pub title: String,
    pub original_path: String,
    pub written_ms: u64,
    pub generations: Vec<RecoveryGenerationSummary>,
}

/// Whether an Autosaves dialog entry is a crash recovery or an earlier saved copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutosaveEntryKind {
    Recovery,
    EarlierSave,
}

/// Date range filter active in the Autosaves dialog.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AutosaveDateRange {
    #[default]
    Any,
    Today,
    Last7Days,
    Last30Days,
    Before,
}

/// One visible row in the Autosaves dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutosaveDialogRow {
    pub kind: AutosaveEntryKind,
    pub key: String,
    pub title: String,
    pub original_path: String,
    pub written_ms: u64,
    pub latest_generation: u64,
    pub tag_visible: bool,
    pub tag_text: String,
    pub delete_enabled: bool,
}

/// Crash-recovery card displayed on the Home panel when an ended session left autosaves.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HomeContinueCardState {
    pub visible: bool,
    pub shows: String,
    pub title: String,
    pub line: String,
    pub restore_visible: bool,
    pub autosaves_visible: bool,
}

/// Startup warning bar shown when HikariSub opened with paths while crash autosaves exist.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StartupRecoveryBarState {
    pub visible: bool,
    pub severity: String,
    pub text: String,
    pub restore_visible: bool,
    pub autosaves_visible: bool,
}

/// Interactive state of the Autosaves recovery dialog.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RecoveryAutosavesDialog {
    pub visible: bool,
    pub search: String,
    pub range: AutosaveDateRange,
    pub before_ms: Option<u64>,
    pub rows: Vec<AutosaveDialogRow>,
    pub empty_visible: bool,
    pub delete_older_popover_visible: bool,
    pub delete_older_cutoff_ms: Option<u64>,
    pub delete_older_now_enabled: bool,
    pub delete_older_now_text: String,
}

/// Coordinates crash-recovery autosaves, earlier saved copies, status-bar notifications,
/// Home/startup crash banners, and the Autosaves dialog on top of `hikari-document::RecoveryStore`.
pub struct RecoveryCoordinator {
    i18n: I18n,
    pool: Arc<TaskPool>,
    settings: Settings<MemoryStorage>,
    workspace: Workspace,
    store: DocumentStore,
    recovery_dir: PathBuf,
    earlier_saves_dir: PathBuf,
    session_id: String,
    recovery_store: Arc<RecoveryStore>,
    autosave_interval_override_ms: Option<u64>,
    started_with_paths: bool,
    doc_keys: BTreeMap<DocumentId, String>,
    pending_autosave_ms: BTreeMap<DocumentId, u64>,
    last_autosave_version: BTreeMap<DocumentId, u64>,
    in_flight_autosaves: Vec<mpsc::Receiver<AutosaveResult>>,
    before_each_write: Arc<Mutex<Option<BeforeWriteHook>>>,
    status_text: String,
    status_remaining_ms: Option<u64>,
    home_card: HomeContinueCardState,
    startup_bar: StartupRecoveryBarState,
    autosaves_dialog: RecoveryAutosavesDialog,
}

impl Drop for RecoveryCoordinator {
    fn drop(&mut self) {
        unregister_live_session(&self.session_id);
    }
}

const MAX_AUTOSAVE_FILES: i64 = 1_000_000;

fn clamp_max_files(value: i64) -> usize {
    value.clamp(1, MAX_AUTOSAVE_FILES) as usize
}

impl RecoveryCoordinator {
    pub fn new(options: RecoveryOptions, i18n: I18n) -> Self {
        let seq = NEXT_SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("session-{}-{seq}", std::process::id());
        register_live_session(&session_id);

        let settings = Settings::new(MemoryStorage::default());
        let max_files = clamp_max_files(settings.integer(ids::AUTOSAVE_MAX_FILES));
        let earlier_saves_dir = options.recovery_dir.join("earlier-saves");
        let recovery_store = Arc::new(RecoveryStore::new(
            options.recovery_dir.clone(),
            session_id.clone(),
            max_files,
        ));
        let mut store = DocumentStore::new();
        store.set_generator_version(Some(GENERATOR_VERSION.to_vec()));

        let mut coord = Self {
            i18n,
            pool: Arc::new(TaskPool::new(2)),
            settings,
            workspace: Workspace::new(),
            store,
            recovery_dir: options.recovery_dir,
            earlier_saves_dir,
            session_id,
            recovery_store,
            autosave_interval_override_ms: options.autosave_interval_override_ms,
            started_with_paths: options.started_with_paths,
            doc_keys: BTreeMap::new(),
            pending_autosave_ms: BTreeMap::new(),
            last_autosave_version: BTreeMap::new(),
            in_flight_autosaves: Vec::new(),
            before_each_write: Arc::new(Mutex::new(None)),
            status_text: String::new(),
            status_remaining_ms: None,
            home_card: HomeContinueCardState::default(),
            startup_bar: StartupRecoveryBarState::default(),
            autosaves_dialog: RecoveryAutosavesDialog::default(),
        };
        coord.refresh_startup_surfaces();
        coord
    }

    /// Simulates an abrupt process termination: releases session liveness while leaving autosaves intact.
    pub fn simulate_crash(mut self) {
        self.wait_for_autosaves();
        unregister_live_session(&self.session_id);
    }

    pub fn recovery_dir(&self) -> &Path {
        &self.recovery_dir
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn settings(&self) -> &Settings<MemoryStorage> {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings<MemoryStorage> {
        &mut self.settings
    }

    pub fn set_started_with_paths(&mut self, value: bool) {
        self.started_with_paths = value;
        self.refresh_startup_surfaces();
    }

    pub fn set_before_each_write(&self, hook: Option<BeforeWriteHook>) {
        *self
            .before_each_write
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = hook;
    }

    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    pub fn set_status_text(&mut self, text: impl Into<String>) {
        self.status_text = text.into();
    }

    pub fn home_continue_card(&self) -> &HomeContinueCardState {
        &self.home_card
    }

    pub fn startup_bar(&self) -> &StartupRecoveryBarState {
        &self.startup_bar
    }

    pub fn autosaves_dialog(&self) -> &RecoveryAutosavesDialog {
        &self.autosaves_dialog
    }

    pub fn editing_target(&self) -> Option<DocumentId> {
        self.workspace.editing_target()
    }

    pub fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.store.session(id)
    }

    pub fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.store.session_mut(id)
    }

    pub fn target_session(&self) -> Option<&DocumentSession> {
        self.editing_target().and_then(|id| self.store.session(id))
    }

    pub fn target_session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.editing_target()
            .and_then(|id| self.store.session_mut(id))
    }

    pub fn target_untitled(&self) -> bool {
        self.editing_target()
            .is_some_and(|id| self.store.destination(id).is_none())
    }

    pub fn autosave_interval_ms(&self) -> u64 {
        if let Some(override_ms) = self.autosave_interval_override_ms {
            return override_ms;
        }
        let secs = self.settings.integer(ids::AUTOSAVE_INTERVAL_SECONDS);
        let raw_ms = secs.max(0).saturating_mul(1_000) as u64;
        raw_ms.clamp(MIN_AUTOSAVE_INTERVAL_MS, MAX_AUTOSAVE_INTERVAL_MS)
    }

    pub fn saved_copies_limit(&self) -> i64 {
        self.settings.integer(ids::AUTOSAVE_SAVED_COPIES)
    }

    fn recovery_store_for_write(&mut self) -> Arc<RecoveryStore> {
        let max_files = clamp_max_files(self.settings.integer(ids::AUTOSAVE_MAX_FILES));
        let store = Arc::new(RecoveryStore::new(
            self.recovery_dir.clone(),
            self.session_id.clone(),
            max_files,
        ));
        self.recovery_store = Arc::clone(&store);
        store
    }

    pub fn set_setting_int(&mut self, id: &str, value: i64) -> bool {
        self.settings.set(id, SettingValue::Int(value)).is_ok()
    }

    pub fn autosave_pending(&self, id: DocumentId) -> bool {
        self.pending_autosave_ms.contains_key(&id)
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) -> Option<DocumentId> {
        let path = path.as_ref().to_path_buf();
        let bytes = read_bounded_bytes(&path, MAX_RECOVERY_FILE_BYTES)?;
        let loaded = load_ass(&bytes);
        let staged = hikari_document::StagedOpen {
            path: path.clone(),
            file_bytes: bytes,
            loaded,
            replaces: None,
        };
        let id = self.store.activate(staged).ok()?;
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        self.workspace.add_with_id(id, title, false);
        self.workspace.set_editing_target(id);
        let key = format!("{}-doc-{}", self.session_id, id.0);
        self.doc_keys.insert(id, key);
        self.refresh_startup_surfaces();
        Some(id)
    }

    pub fn edit_target_first_line(&mut self, text: &str) -> bool {
        let Some(id) = self.editing_target() else {
            return false;
        };
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let Some(line_id) = session.document().lines().next().map(|l| l.id) else {
            return false;
        };
        let new_bytes = text.as_bytes().to_vec();
        let mut touches = BTreeSet::new();
        touches.insert(line_id);
        let cmd = Command::new(
            b"Set text".to_vec(),
            session.revision(),
            touches,
            false,
            move |d| {
                let Some(line) = d.line(line_id) else {
                    return false;
                };
                let mut updated = (**line).clone();
                updated.text = new_bytes;
                updated.edited = true;
                d.replace_line(SharedLine::new(updated))
            },
        );
        let ok = session.run(cmd).is_ok();
        if ok {
            self.schedule_autosave_for(id);
        }
        ok
    }

    pub fn editor_text_edited_and_commit(&mut self, text: &str) -> bool {
        let Some(id) = self.editing_target() else {
            return false;
        };
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let Some(line_id) = session
            .selection()
            .active
            .or_else(|| session.document().lines().next().map(|l| l.id))
        else {
            return false;
        };
        if !session.edit_draft_text(line_id, text.as_bytes().to_vec()) {
            return false;
        }
        let ok = session.commit_draft();
        if ok {
            self.schedule_autosave_for(id);
        }
        ok
    }

    fn schedule_autosave_for(&mut self, id: DocumentId) {
        let delay = self.autosave_interval_ms();
        self.pending_autosave_ms.insert(id, delay);
    }

    pub fn discard_target_and_close(&mut self) -> bool {
        let Some(id) = self.editing_target() else {
            return false;
        };
        if let Some(key) = self.doc_keys.remove(&id) {
            self.recovery_store.discard(&key);
        }
        self.pending_autosave_ms.remove(&id);
        self.last_autosave_version.remove(&id);
        self.workspace.remove(id);
        self.store.close(id)
    }

    pub fn save_document(&mut self, tab_index: usize) -> bool {
        let tabs = self.workspace.tabs();
        let Some(&id) = tabs.get(tab_index) else {
            return false;
        };
        let Some(dest) = self.store.destination(id).map(Path::to_path_buf) else {
            return false;
        };
        self.save_id_to(id, dest, false)
    }

    pub fn save_as(&mut self, path: impl AsRef<Path>) -> bool {
        let Some(id) = self.editing_target() else {
            return false;
        };
        self.save_id_to(id, path.as_ref().to_path_buf(), true)
    }

    fn save_id_to(&mut self, id: DocumentId, dest: PathBuf, save_as: bool) -> bool {
        let dest_meta = fs::symlink_metadata(&dest).ok();
        if dest_meta
            .as_ref()
            .is_some_and(|meta| meta.file_type().is_symlink())
        {
            return false;
        }
        let was_dirty = self.store.session(id).is_some_and(|s| s.is_dirty());
        let previous_bytes = if was_dirty && dest_meta.as_ref().is_some_and(|meta| meta.is_file()) {
            read_bounded_bytes(&dest, MAX_RECOVERY_FILE_BYTES)
        } else {
            None
        };
        let save_as_arg = save_as.then(|| dest.clone());
        if self.store.save_sync(id, save_as_arg, None, true).is_err() {
            return false;
        }
        if save_as && let Some(name) = dest.file_name().and_then(|n| n.to_str()) {
            self.workspace.set_title(id, name);
        }
        if let Some(key) = self.doc_keys.get(&id) {
            self.recovery_store.discard(key);
        }
        self.pending_autosave_ms.remove(&id);
        if let Some(session) = self.store.session(id) {
            self.last_autosave_version.insert(id, session.version());
        }

        let copies = self.saved_copies_limit();
        if was_dirty
            && copies > 0
            && let Some(prev) = previous_bytes
        {
            let canon = fs::canonicalize(&dest).unwrap_or_else(|_| dest.clone());
            let canon_str = canon.to_string_lossy().into_owned();
            let title = dest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_owned();
            let key = key_hash(&canon_str);
            let earlier_store = RecoveryStore::new(
                self.earlier_saves_dir.clone(),
                "earlier-saves".to_owned(),
                copies as usize,
            );
            let content = RecoveryContent {
                extension: String::from("ass"),
                title,
                original_path: canon_str,
                written_ms: now_ms(),
                bytes: prev,
                draft_row: None,
                draft: None,
                frame_rate: None,
                files: Vec::new(),
            };
            let _ = earlier_store.write(&key, &content);
        }
        true
    }

    fn amend_active_line_for_autosave(&mut self, id: DocumentId) {
        let Some(session) = self.store.session_mut(id) else {
            return;
        };
        if session.parts().format != SubtitleFormat::Ass {
            return;
        }
        let row = session
            .selection()
            .active
            .and_then(|line_id| session.document().row(line_id))
            .unwrap_or(0);
        session.amend_script_info(ACTIVE_LINE_KEY, row.to_string().into_bytes());
    }

    /// Synchronously writes recovery autosaves for every dirty open document and displays the 5s status message.
    pub fn autosave_now(&mut self) -> bool {
        let docs: Vec<DocumentId> = self.workspace.documents();
        let mut wrote_any = false;
        for id in docs {
            let should_write = self
                .store
                .session(id)
                .is_some_and(|s| s.is_dirty() || s.draft_line().is_some());
            if !should_write {
                continue;
            }
            self.amend_active_line_for_autosave(id);
            let key = self
                .doc_keys
                .entry(id)
                .or_insert_with(|| format!("{}-doc-{}", self.session_id, id.0))
                .clone();
            let title = self.workspace.title(id).unwrap_or("").to_owned();
            let original_path = self
                .store
                .destination(id)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(session) = self.store.session(id) else {
                continue;
            };
            let Some(req) = AutosaveRequest::capture(
                session,
                key.clone(),
                title,
                original_path,
                SaveOptions::default(),
                None,
            ) else {
                continue;
            };
            let bytes = encode_ass(&req.parts, req.options);
            let frame_rate = req.parts.frame_rate.map(|r| (r.numerator, r.denominator));
            let content = RecoveryContent {
                extension: String::from("ass"),
                title: req.title,
                original_path: req.original_path,
                written_ms: now_ms(),
                bytes,
                draft_row: req.draft_row,
                draft: req.draft,
                frame_rate,
                files: Vec::new(),
            };
            if self
                .recovery_store_for_write()
                .write(&key, &content)
                .is_ok()
            {
                wrote_any = true;
                self.pending_autosave_ms.remove(&id);
                self.last_autosave_version.insert(id, req.version);
            }
        }
        if wrote_any {
            self.status_text = self.i18n.get("session-autosave").into_owned();
            self.status_remaining_ms = Some(AUTOSAVE_STATUS_DURATION_MS);
        }
        wrote_any
    }

    /// Starts background autosaves off the UI thread for any document whose debounce timer has elapsed.
    pub fn tick(&mut self, elapsed_ms: u64) {
        if let Some(remaining) = self.status_remaining_ms {
            if elapsed_ms >= remaining {
                self.status_remaining_ms = None;
                self.status_text.clear();
            } else {
                self.status_remaining_ms = Some(remaining - elapsed_ms);
            }
        }
        let mut due = Vec::new();
        for (&id, remaining) in &mut self.pending_autosave_ms {
            if elapsed_ms >= *remaining {
                due.push(id);
            } else {
                *remaining -= elapsed_ms;
            }
        }
        for id in due {
            self.pending_autosave_ms.remove(&id);
            self.start_background_autosave_for(id);
        }
    }

    fn start_background_autosave_for(&mut self, id: DocumentId) {
        self.amend_active_line_for_autosave(id);
        let key = self
            .doc_keys
            .entry(id)
            .or_insert_with(|| format!("{}-doc-{}", self.session_id, id.0))
            .clone();
        let title = self.workspace.title(id).unwrap_or("").to_owned();
        let original_path = self
            .store
            .destination(id)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(session) = self.store.session(id) else {
            return;
        };
        let Some(req) = AutosaveRequest::capture(
            session,
            key,
            title,
            original_path,
            SaveOptions::default(),
            self.last_autosave_version.get(&id).copied(),
        ) else {
            return;
        };
        self.last_autosave_version.insert(id, req.version);
        let hook = self
            .before_each_write
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let store = self.recovery_store_for_write();
        if let Some(before) = hook {
            let (tx, rx) = mpsc::channel();
            self.pool.submit(move || {
                before();
                let bytes = encode_ass(&req.parts, req.options);
                let frame_rate = req.parts.frame_rate.map(|r| (r.numerator, r.denominator));
                let content = RecoveryContent {
                    extension: String::from("ass"),
                    title: req.title,
                    original_path: req.original_path,
                    written_ms: now_ms(),
                    bytes,
                    draft_row: req.draft_row,
                    draft: req.draft,
                    frame_rate,
                    files: Vec::new(),
                };
                let status = match store.write(&req.key, &content) {
                    Ok(generation) => hikari_document::AutosaveStatus::Written { generation },
                    Err(err) => hikari_document::AutosaveStatus::Failed(format!("{err:?}")),
                };
                let _ = tx.send(AutosaveResult {
                    key: req.key,
                    status,
                });
            });
            self.in_flight_autosaves.push(rx);
        } else {
            let rx = start_background_autosave(&self.pool, store, req, None);
            self.in_flight_autosaves.push(rx);
        }
        self.status_text = self.i18n.get("session-autosave").into_owned();
        self.status_remaining_ms = Some(AUTOSAVE_STATUS_DURATION_MS);
    }

    pub fn wait_for_autosaves(&mut self) {
        let pending = std::mem::take(&mut self.in_flight_autosaves);
        for rx in pending {
            let _ = rx.recv();
        }
        self.pool.wait_idle();
    }

    fn ended_recovery_entries(&self) -> Vec<RecoveryEntry> {
        self.recovery_store
            .leftovers(|session| session != "earlier-saves" && !is_session_live(session))
    }

    fn earlier_save_entries(&self) -> Vec<RecoveryEntry> {
        let store = RecoveryStore::new(
            self.earlier_saves_dir.clone(),
            "earlier-saves".to_owned(),
            self.saved_copies_limit().max(1) as usize,
        );
        store.bundles()
    }

    fn summarize_entry(store: &RecoveryStore, entry: RecoveryEntry) -> RecoveryBundleSummary {
        let mut generations: Vec<RecoveryGenerationSummary> = entry
            .generations
            .into_iter()
            .rev()
            .map(|generation_id| {
                let written_ms = store
                    .read(&entry.key, generation_id)
                    .map_or(entry.latest.written_ms, |c| c.written_ms);
                RecoveryGenerationSummary {
                    generation: generation_id,
                    written_ms,
                }
            })
            .collect();
        if generations.is_empty() {
            generations.push(RecoveryGenerationSummary {
                generation: 1,
                written_ms: entry.latest.written_ms,
            });
        }
        RecoveryBundleSummary {
            key: entry.key,
            title: entry.latest.title,
            original_path: entry.latest.original_path,
            written_ms: entry.latest.written_ms,
            generations,
        }
    }

    pub fn recovery_bundles(&self) -> Vec<RecoveryBundleSummary> {
        self.ended_recovery_entries()
            .into_iter()
            .map(|entry| Self::summarize_entry(&self.recovery_store, entry))
            .collect()
    }

    pub fn earlier_saves(&self) -> Vec<RecoveryBundleSummary> {
        let store = RecoveryStore::new(
            self.earlier_saves_dir.clone(),
            "earlier-saves".to_owned(),
            self.saved_copies_limit().max(1) as usize,
        );
        self.earlier_save_entries()
            .into_iter()
            .map(|entry| Self::summarize_entry(&store, entry))
            .collect()
    }

    pub fn recover_bundle(&mut self, key: &str, generation: u64) -> bool {
        let Some(content) = self.recovery_store.read(key, generation) else {
            return false;
        };
        let loaded = load_ass(&content.bytes);
        let doc: SubtitleDocument = Document::new(loaded.document);
        let id = self.store.create_unsaved(doc);
        if let Some(session) = self.store.session_mut(id)
            && let (Some(row), Some(draft)) = (content.draft_row, content.draft)
        {
            let line_id = session.document().lines().nth(row).map(|l| l.id);
            if let Some(line_id) = line_id {
                session.set_selection(Selection::single(line_id));
                let _ = session.edit_draft(line_id, &draft);
            }
        }
        let mut args = FluentArgs::new();
        args.set("arg1", content.title);
        let title = self.i18n.format("session-recovered", &args);
        self.workspace.add_with_id(id, title, false);
        self.workspace.set_editing_target(id);
        self.refresh_startup_surfaces();
        true
    }

    pub fn dismiss_bundle(&mut self, key: &str) {
        self.recovery_store.discard(key);
        self.refresh_startup_surfaces();
        self.refresh_autosaves_dialog_rows();
    }

    pub fn open_earlier_save(&mut self, key: &str, generation: u64) -> bool {
        let store = RecoveryStore::new(
            self.earlier_saves_dir.clone(),
            "earlier-saves".to_owned(),
            self.saved_copies_limit().max(1) as usize,
        );
        let Some(content) = store.read(key, generation) else {
            return false;
        };
        let loaded = load_ass(&content.bytes);
        let doc: SubtitleDocument = Document::new(loaded.document);
        let id = self.store.create_unsaved(doc);
        let mut args = FluentArgs::new();
        args.set("arg1", content.title);
        let title = self.i18n.format("session-earlier-save-c180196f", &args);
        self.workspace.add_with_id(id, title, false);
        self.workspace.set_editing_target(id);
        self.refresh_startup_surfaces();
        true
    }

    pub fn delete_earlier_saves(&mut self, key: &str) {
        let store = RecoveryStore::new(
            self.earlier_saves_dir.clone(),
            "earlier-saves".to_owned(),
            self.saved_copies_limit().max(1) as usize,
        );
        store.discard(key);
        self.refresh_autosaves_dialog_rows();
    }

    /// Removes ended sessions' recovery bundles older than `cutoff_ms` (or all ended sessions if `None`).
    pub fn remove_autosaves_older_than(&mut self, cutoff_ms: Option<u64>) -> usize {
        let Some(cutoff) = cutoff_ms else {
            return 0;
        };
        let ended = self.ended_recovery_entries();
        let mut removed = 0;
        for entry in ended {
            if entry.latest.written_ms < cutoff {
                self.recovery_store.discard(&entry.key);
                removed += 1;
            }
        }
        self.refresh_startup_surfaces();
        self.refresh_autosaves_dialog_rows();
        removed
    }

    fn format_unsaved_work_line(&self, count: usize) -> String {
        if count == 1 {
            self.i18n
                .get("session-unsaved-work-in-1-document")
                .into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", count as i64);
            self.i18n
                .format("session-unsaved-work-in-documents-was", &args)
        }
    }

    fn refresh_startup_surfaces(&mut self) {
        let count = self.ended_recovery_entries().len();
        let has_tabs = !self.workspace.documents().is_empty();
        if count == 0 {
            self.home_card = HomeContinueCardState::default();
            self.startup_bar = StartupRecoveryBarState::default();
            return;
        }
        let line = self.format_unsaved_work_line(count);
        if self.started_with_paths || has_tabs {
            self.home_card = HomeContinueCardState::default();
            if self.started_with_paths {
                let prefix = self
                    .i18n
                    .get("session-hikarisub-did-not-close-properly-07ca92df");
                self.startup_bar = StartupRecoveryBarState {
                    visible: true,
                    severity: String::from("warning"),
                    text: format!("{prefix} {line}"),
                    restore_visible: false,
                    autosaves_visible: true,
                };
            } else {
                self.startup_bar = StartupRecoveryBarState::default();
            }
        } else {
            self.startup_bar = StartupRecoveryBarState::default();
            self.home_card = HomeContinueCardState {
                visible: true,
                shows: String::from("crash"),
                title: self
                    .i18n
                    .get("session-hikarisub-did-not-close-properly-fb8c89fd")
                    .into_owned(),
                line,
                restore_visible: false,
                autosaves_visible: true,
            };
        }
    }

    pub fn show_autosaves_dialog(&mut self) {
        self.autosaves_dialog.visible = true;
        self.autosaves_dialog.delete_older_popover_visible = false;
        self.refresh_autosaves_dialog_rows();
    }

    pub fn show_autosaves_deleting(&mut self) {
        self.autosaves_dialog.visible = true;
        self.autosaves_dialog.delete_older_popover_visible = true;
        self.autosaves_dialog.delete_older_cutoff_ms = None;
        self.autosaves_dialog.delete_older_now_enabled = false;
        self.autosaves_dialog.delete_older_now_text.clear();
        self.refresh_autosaves_dialog_rows();
    }

    pub fn set_autosaves_search(&mut self, query: impl Into<String>) {
        self.autosaves_dialog.search = query.into();
        self.refresh_autosaves_dialog_rows();
    }

    pub fn set_autosaves_range(&mut self, range: AutosaveDateRange, before_ms: Option<u64>) {
        self.autosaves_dialog.range = range;
        if before_ms.is_some() {
            self.autosaves_dialog.before_ms = before_ms;
        }
        self.refresh_autosaves_dialog_rows();
    }

    pub fn set_delete_older_cutoff(&mut self, cutoff_ms: u64) {
        self.autosaves_dialog.delete_older_cutoff_ms = Some(cutoff_ms);
        let matching = self
            .ended_recovery_entries()
            .into_iter()
            .filter(|e| e.latest.written_ms < cutoff_ms)
            .count();
        self.autosaves_dialog.delete_older_now_enabled = matching > 0;
        self.autosaves_dialog.delete_older_now_text = if matching == 1 {
            self.i18n.get("session-delete-1-autosave").into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", matching as i64);
            self.i18n.format("session-delete-autosaves", &args)
        };
    }

    pub fn click_delete_older_now(&mut self) -> usize {
        let removed =
            self.remove_autosaves_older_than(self.autosaves_dialog.delete_older_cutoff_ms);
        self.autosaves_dialog.delete_older_popover_visible = false;
        self.autosaves_dialog.delete_older_now_enabled = false;
        removed
    }

    pub fn open_autosave_row(&mut self, index: usize) -> bool {
        let Some(row) = self.autosaves_dialog.rows.get(index).cloned() else {
            return false;
        };
        let opened = match row.kind {
            AutosaveEntryKind::Recovery => self.recover_bundle(&row.key, row.latest_generation),
            AutosaveEntryKind::EarlierSave => {
                self.open_earlier_save(&row.key, row.latest_generation)
            }
        };
        if opened {
            self.autosaves_dialog.visible = false;
        }
        opened
    }

    fn refresh_autosaves_dialog_rows(&mut self) {
        let now = now_ms();
        let day_ms: u64 = 86_400_000;
        let words: Vec<String> = self
            .autosaves_dialog
            .search
            .split_whitespace()
            .map(|w| w.to_ascii_lowercase())
            .collect();
        let earlier_tag = self.i18n.get("session-earlier-save-ffc25c40").into_owned();

        let mut all = Vec::new();
        for bundle in self.recovery_bundles() {
            let latest_gen = bundle.generations.first().map_or(1, |g| g.generation);
            all.push(AutosaveDialogRow {
                kind: AutosaveEntryKind::Recovery,
                key: bundle.key,
                title: bundle.title,
                original_path: bundle.original_path,
                written_ms: bundle.written_ms,
                latest_generation: latest_gen,
                tag_visible: false,
                tag_text: String::new(),
                delete_enabled: true,
            });
        }
        for bundle in self.earlier_saves() {
            let latest_gen = bundle.generations.first().map_or(1, |g| g.generation);
            all.push(AutosaveDialogRow {
                kind: AutosaveEntryKind::EarlierSave,
                key: bundle.key,
                title: bundle.title,
                original_path: bundle.original_path,
                written_ms: bundle.written_ms,
                latest_generation: latest_gen,
                tag_visible: true,
                tag_text: earlier_tag.clone(),
                delete_enabled: true,
            });
        }

        let range = self.autosaves_dialog.range;
        let before_ms = self.autosaves_dialog.before_ms;
        all.retain(|row| {
            let hay = format!(
                "{} {}",
                row.title.to_ascii_lowercase(),
                row.original_path.to_ascii_lowercase()
            );
            if !words.iter().all(|w| hay.contains(w)) {
                return false;
            }
            match range {
                AutosaveDateRange::Any => true,
                AutosaveDateRange::Today => now.saturating_sub(row.written_ms) < day_ms,
                AutosaveDateRange::Last7Days => now.saturating_sub(row.written_ms) < 7 * day_ms,
                AutosaveDateRange::Last30Days => now.saturating_sub(row.written_ms) < 30 * day_ms,
                AutosaveDateRange::Before => before_ms.is_some_and(|cut| row.written_ms < cut),
            }
        });
        all.sort_by(|a, b| {
            b.written_ms
                .cmp(&a.written_ms)
                .then_with(|| a.title.cmp(&b.title))
        });
        self.autosaves_dialog.empty_visible = all.is_empty();
        self.autosaves_dialog.rows = all;
    }
}

/// GPUI view rendering the Autosaves recovery dialog.
pub struct AutosavesDialogView {
    controller: RecoveryCoordinator,
    theme: BuiltinTheme,
    focus_handle: FocusHandle,
}

impl AutosavesDialogView {
    pub fn new(
        controller: RecoveryCoordinator,
        theme: BuiltinTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            controller,
            theme,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn controller(&self) -> &RecoveryCoordinator {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut RecoveryCoordinator {
        &mut self.controller
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.controller.autosaves_dialog.visible = false;
            cx.notify();
        }
    }
}

impl Focusable for AutosavesDialogView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AutosavesDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resolved = builtin_resolved(self.theme, &ThemePicks::default());
        let bg = colour_to_rgba(resolved.roles.panel());
        let raised = colour_to_rgba(resolved.roles.raised());
        let fg = colour_to_rgba(resolved.roles.text());
        let muted = colour_to_rgba(resolved.roles.muted());
        let accent = colour_to_rgba(resolved.roles.accent());
        let on_accent = colour_to_rgba(resolved.roles.on_accent());
        let line = colour_to_rgba(resolved.roles.line());

        let heading = self
            .controller
            .i18n
            .get("session-autosaves-44870b76")
            .into_owned();
        let open_label = self.controller.i18n.get("session-open").into_owned();
        let empty_label = self
            .controller
            .i18n
            .get("session-no-matching-autosaves")
            .into_owned();
        let dialog = self.controller.autosaves_dialog().clone();

        let mut list = div()
            .id("autosaves-rows")
            .flex()
            .flex_col()
            .overflow_y_scroll();
        if dialog.rows.is_empty() {
            list = list.child(
                div()
                    .px_4()
                    .py_3()
                    .text_color(muted)
                    .child(SharedString::from(empty_label)),
            );
        } else {
            for (idx, row) in dialog.rows.iter().enumerate() {
                let mut item = div()
                    .id(("autosave-row", idx))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(line)
                    .bg(raised)
                    .child(
                        div()
                            .text_color(fg)
                            .child(SharedString::from(row.title.clone())),
                    );
                if row.tag_visible {
                    item = item.child(
                        div()
                            .px_2()
                            .text_color(muted)
                            .child(SharedString::from(row.tag_text.clone())),
                    );
                }
                item = item.child(
                    div()
                        .px_2()
                        .bg(accent)
                        .text_color(on_accent)
                        .child(SharedString::from(open_label.clone())),
                );
                list = list.child(item);
            }
        }

        div()
            .id("autosaves-dialog")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(div().px_4().py_3().child(SharedString::from(heading)))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autosave_max_files_updates_live_and_clamps_bounds() {
        assert_eq!(clamp_max_files(-5), 1);
        assert_eq!(clamp_max_files(0), 1);
        assert_eq!(clamp_max_files(i64::MAX), MAX_AUTOSAVE_FILES as usize);

        let dir =
            std::env::temp_dir().join(format!("hikari-recovery-max-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let recovery_dir = dir.join("recovery");
        fs::create_dir_all(&recovery_dir).expect("create recovery dir");
        let sub_path = dir.join("episode.ass");
        fs::write(
            &sub_path,
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,initial\n",
        )
        .expect("write ass");

        let mut coord =
            RecoveryCoordinator::new(RecoveryOptions::new(&recovery_dir), I18n::bundled());
        assert!(coord.open_file(&sub_path).is_some());
        assert!(coord.set_setting_int(ids::AUTOSAVE_MAX_FILES, 4));

        for step in 1..=4 {
            assert!(coord.edit_target_first_line(&format!("rev-{step}")));
            assert!(coord.autosave_now());
        }
        let bundles = coord.recovery_store.bundles();
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].generations.len(), 4);

        assert!(coord.set_setting_int(ids::AUTOSAVE_MAX_FILES, 2));
        assert!(coord.edit_target_first_line("rev-5"));
        assert!(coord.autosave_now());

        let pruned = coord.recovery_store.bundles();
        assert_eq!(pruned.len(), 1);
        assert_eq!(pruned[0].generations, vec![4, 5]);

        let _ = fs::remove_dir_all(&dir);
    }
}
