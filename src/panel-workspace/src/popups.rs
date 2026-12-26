use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::SystemTime;

use gpui::{Context, Render, SharedString, Window, div, prelude::*, px};
use hikari_ass::load_ass;
use hikari_document::{
    Command, ContentId, DocumentId, DocumentSession, DocumentStore, LoadError, PermitId,
    ReloadTarget, SaveCompletion, SaveError, StagedOpen, SubtitleDocument, load_ass_file_sync,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{FileStore, WindowId, ids};
use hikari_shell::{
    FileDialogRole, FileFilter, LastDirMemory, LocaleDirectionExt as _, OpenFileRequest,
    active_theme, all_files_filter, audio_filters, colour_to_rgba, keyframes_filters,
    program_direction, subtitles_filters, timecodes_filters, video_filters,
};
use hikari_subtitle::LineId;
use hikari_task_pool::TaskPool;
use hikari_text_encoding::{encoding_label, reopen_encodings, suggested_encoding, utf8_from};
use hikari_theme::ThemeMetrics;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineBarSeverity {
    Info,
    Warning,
}

impl InlineBarSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveRoute {
    Direct,
    Dialog,
    ReadOnly,
}

impl SaveRoute {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "",
            Self::Dialog => "dialog",
            Self::ReadOnly => "readonly",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskSaveAnswer {
    SaveOver,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseQuestionAnswer {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnlyAnswer {
    SaveAs,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RestoreFileKind {
    Subtitles,
    Video,
    Audio,
    Keyframes,
    Timecodes,
}

impl RestoreFileKind {
    pub const fn dialog_role(self) -> FileDialogRole {
        match self {
            Self::Subtitles => FileDialogRole::Subtitles,
            Self::Video => FileDialogRole::Video,
            Self::Audio => FileDialogRole::Audio,
            Self::Keyframes => FileDialogRole::Keyframes,
            Self::Timecodes => FileDialogRole::Timecodes,
        }
    }

    pub fn relink_filters(self) -> Vec<FileFilter> {
        match self {
            Self::Subtitles => {
                let mut filters = subtitles_filters();
                filters.truncate(1);
                filters.push(all_files_filter());
                filters
            }
            Self::Video => video_filters(),
            Self::Audio => audio_filters(),
            Self::Keyframes => keyframes_filters(),
            Self::Timecodes => timecodes_filters(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskChangeBarState {
    pub visible: bool,
    pub severity: InlineBarSeverity,
    pub closable: bool,
    pub text: String,
    pub reload_label: String,
    pub compare_label: String,
    pub keep_mine_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodingBarState {
    pub visible: bool,
    pub severity: InlineBarSeverity,
    pub text: String,
    pub reopen_label: String,
    pub other_encoding_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodingChooserRow {
    pub name: String,
    pub text: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncodingChooserState {
    pub opened: bool,
    pub rows: Vec<EncodingChooserRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedRestoreEntry {
    pub row: usize,
    pub tab_index: usize,
    pub document: DocumentId,
    pub kind: RestoreFileKind,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedBarState {
    pub row: usize,
    pub severity: InlineBarSeverity,
    pub closable: bool,
    pub text: String,
    pub retry_label: String,
    pub relink_label: String,
    pub remove_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSaveQuestionState {
    pub visible: bool,
    pub document_ids: Vec<DocumentId>,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub save_over_label: String,
    pub cancel_label: String,
    pub for_close: bool,
    pub for_save_all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseQuestionState {
    pub visible: bool,
    pub document_id: Option<DocumentId>,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub save_label: String,
    pub discard_label: String,
    pub cancel_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlyPromptState {
    pub visible: bool,
    pub document_id: Option<DocumentId>,
    pub title: String,
    pub text: String,
    pub detail: String,
    pub save_as_label: String,
    pub cancel_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupNotice {
    pub severity: InlineBarSeverity,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StartupOfferKind {
    #[default]
    None,
    Ask,
    Crash,
}

impl StartupOfferKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Ask => "ask",
            Self::Crash => "crash",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinueCardMode {
    Hidden,
    Crash,
    Ask,
    Project,
    Session,
}

impl ContinueCardMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hidden => "",
            Self::Crash => "crash",
            Self::Ask => "ask",
            Self::Project => "project",
            Self::Session => "session",
        }
    }
}

/// Startup restore offer shared between the Home continue card and the document startup bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupOfferState {
    pub kind: StartupOfferKind,
    pub names: Vec<String>,
    pub paths: Vec<PathBuf>,
    pub autosave_count: usize,
    pub restorable: bool,
    pub keep_with_documents: bool,
    pub restoring: bool,
}

impl StartupOfferState {
    pub fn active(&self) -> bool {
        self.kind != StartupOfferKind::None
    }

    pub fn begin(
        &mut self,
        kind: StartupOfferKind,
        names: Vec<String>,
        paths: Vec<PathBuf>,
        autosave_count: usize,
        loaded: bool,
        started_with_paths: bool,
    ) {
        self.names = names;
        self.paths = paths;
        self.autosave_count = autosave_count;
        self.restorable = !loaded && !self.names.is_empty();
        self.keep_with_documents = started_with_paths;
        self.restoring = false;
        self.kind = match kind {
            StartupOfferKind::Ask if !self.restorable => StartupOfferKind::None,
            StartupOfferKind::Crash if !self.restorable && self.autosave_count == 0 => {
                StartupOfferKind::None
            }
            other => other,
        };
    }

    pub fn end(&mut self) {
        self.kind = StartupOfferKind::None;
        self.restoring = false;
    }

    pub fn on_home_changed(&mut self, home: bool) {
        if !home && !self.keep_with_documents && !self.restoring {
            self.end();
        }
    }

    pub fn begin_restore(&mut self) {
        self.restoring = true;
    }

    pub fn session_restored(&mut self) {
        self.restoring = false;
        self.restorable = false;
        if self.kind == StartupOfferKind::Crash && self.autosave_count > 0 {
            self.keep_with_documents = true;
        } else {
            self.end();
        }
    }

    pub fn set_restore_always(&self, on: bool, settings: &mut FileStore) {
        let _ = settings.set(ids::SESSION_RESTORE, if on { 2_i64 } else { 1_i64 });
    }

    pub fn title(&self, i18n: &I18n) -> String {
        match self.kind {
            StartupOfferKind::Crash => i18n
                .get("session-hikarisub-did-not-close-properly-fb8c89fd")
                .into_owned(),
            StartupOfferKind::Ask => i18n.get("session-restore-the-last-session").into_owned(),
            StartupOfferKind::None => String::new(),
        }
    }

    pub fn detail(&self, i18n: &I18n) -> String {
        let joined = self.names.join(", ");
        match self.kind {
            StartupOfferKind::Crash => {
                let mut parts = Vec::new();
                if self.restorable && !self.names.is_empty() {
                    if self.names.len() == 1 {
                        let mut args = FluentArgs::new();
                        args.set("arg1", joined.as_str());
                        parts.push(i18n.format("session-the-last-session-had-1", &args));
                    } else {
                        let mut args = FluentArgs::new();
                        args.set("count", self.names.len() as i64);
                        args.set("arg1", joined.as_str());
                        parts.push(i18n.format("session-the-last-session-had-documents", &args));
                    }
                }
                if self.autosave_count > 0 {
                    if self.autosave_count == 1 {
                        parts.push(i18n.get("session-unsaved-work-in-1-document").into_owned());
                    } else {
                        let mut args = FluentArgs::new();
                        args.set("count", self.autosave_count as i64);
                        parts.push(i18n.format("session-unsaved-work-in-documents-was", &args));
                    }
                }
                parts.join(" ")
            }
            StartupOfferKind::Ask => {
                let count_text = format_session_doc_count(i18n, self.names.len());
                format!("{count_text} · {joined}")
            }
            StartupOfferKind::None => String::new(),
        }
    }

    pub fn bar_text(&self, i18n: &I18n) -> String {
        match self.kind {
            StartupOfferKind::Crash => {
                let head = i18n.get("session-hikarisub-did-not-close-properly-07ca92df");
                let detail = self.detail(i18n);
                if detail.is_empty() {
                    head.into_owned()
                } else {
                    format!("{head} {detail}")
                }
            }
            StartupOfferKind::Ask => {
                if self.names.len() == 1 {
                    i18n.get("session-restore-the-last-session-1").into_owned()
                } else {
                    let mut args = FluentArgs::new();
                    args.set("count", self.names.len() as i64);
                    i18n.format("session-restore-the-last-session-documents", &args)
                }
            }
            StartupOfferKind::None => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupBarState {
    pub visible: bool,
    pub severity: InlineBarSeverity,
    pub text: String,
    pub show_restore: bool,
    pub restore_label: String,
    pub show_autosaves: bool,
    pub autosaves_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeContinueCardState {
    pub visible: bool,
    pub shows: ContinueCardMode,
    pub title: String,
    pub line: String,
    pub show_restore: bool,
    pub restore_label: String,
    pub show_autosaves: bool,
    pub autosaves_label: String,
    pub show_dismiss: bool,
    pub dismiss_label: String,
    pub show_always_checkbox: bool,
    pub always_checkbox_label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MkvLoadState {
    Idle = 0,
    Reading = 1,
    Cancelled = 2,
}

/// Token binding a pending MKV load continuation to a specific tab, generation, and saved snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveContinuationToken {
    pub watched_documents: Vec<DocumentId>,
    pub target_tab: DocumentId,
    pub expected_generation: u64,
    pub expected_content: ContentId,
}

/// State machine coordinating MKV subtitle extraction after an explicit save-over write completes.
#[derive(Debug, Clone)]
pub struct MkvSaveContinuation {
    source_file: Option<PathBuf>,
    state: MkvLoadState,
    state_history: Vec<MkvLoadState>,
    waiting_for_save: bool,
    token: Option<SaveContinuationToken>,
}

impl Default for MkvSaveContinuation {
    fn default() -> Self {
        Self::new()
    }
}

impl MkvSaveContinuation {
    pub fn new() -> Self {
        Self {
            source_file: None,
            state: MkvLoadState::Idle,
            state_history: Vec::new(),
            waiting_for_save: false,
            token: None,
        }
    }

    pub fn begin_file(&mut self, path: impl Into<PathBuf>) -> bool {
        if self.state != MkvLoadState::Idle {
            return false;
        }
        self.source_file = Some(path.into());
        self.state_history.clear();
        true
    }

    pub fn set_waiting_for_save(&mut self, waiting: bool) {
        self.waiting_for_save = waiting;
        if !waiting {
            self.token = None;
        }
    }

    pub fn waiting_for_save(&self) -> bool {
        self.waiting_for_save
    }

    pub fn state(&self) -> MkvLoadState {
        self.state
    }

    pub fn state_history(&self) -> &[MkvLoadState] {
        &self.state_history
    }

    pub fn watched_documents(&self) -> &[DocumentId] {
        self.token
            .as_ref()
            .map_or(&[], |token| token.watched_documents.as_slice())
    }

    pub fn await_write(
        &mut self,
        watched_documents: Vec<DocumentId>,
        target_tab: DocumentId,
        expected_generation: u64,
        expected_content: ContentId,
    ) {
        if !self.waiting_for_save {
            return;
        }
        self.token = Some(SaveContinuationToken {
            watched_documents,
            target_tab,
            expected_generation,
            expected_content,
        });
    }

    pub fn on_written(
        &mut self,
        document: DocumentId,
        current_tab: Option<DocumentId>,
        current_generation: u64,
        current_content: Option<ContentId>,
        current_dirty: bool,
    ) {
        let Some(token) = self.token.as_mut() else {
            return;
        };
        let Some(pos) = token
            .watched_documents
            .iter()
            .position(|id| *id == document)
        else {
            return;
        };
        token.watched_documents.remove(pos);
        if !token.watched_documents.is_empty() {
            return;
        }
        let target_matches = current_tab == Some(token.target_tab)
            && current_generation == token.expected_generation
            && current_content == Some(token.expected_content)
            && !current_dirty;
        self.token = None;
        if target_matches {
            self.save_done();
        } else {
            self.save_cancelled();
        }
    }

    pub fn on_write_failed(&mut self, document: DocumentId) {
        let watched = self
            .token
            .as_ref()
            .is_some_and(|token| token.watched_documents.contains(&document));
        if watched {
            self.save_cancelled();
        }
    }

    pub fn save_done(&mut self) {
        if !self.waiting_for_save {
            return;
        }
        self.waiting_for_save = false;
        self.token = None;
        self.transition(MkvLoadState::Reading);
    }

    pub fn save_cancelled(&mut self) {
        self.token = None;
        if !self.waiting_for_save {
            return;
        }
        self.waiting_for_save = false;
        self.transition(MkvLoadState::Cancelled);
    }

    fn transition(&mut self, next: MkvLoadState) {
        self.state = next;
        self.state_history.push(next);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparisonLineEntry {
    pub line_id: LineId,
    pub matches: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DiskComparisonState {
    reference_document: Option<DocumentId>,
    tables: HashMap<DocumentId, Vec<ComparisonLineEntry>>,
}

impl DiskComparisonState {
    pub fn active(&self) -> bool {
        self.reference_document.is_some()
    }

    pub fn reference(&self) -> Option<DocumentId> {
        self.reference_document
    }

    pub fn table(&self, document: DocumentId) -> Option<&[ComparisonLineEntry]> {
        self.tables.get(&document).map(Vec::as_slice)
    }

    pub fn has_differences(&self, document: DocumentId) -> bool {
        self.table(document)
            .is_some_and(|rows| rows.iter().any(|row| !row.matches))
    }

    fn recompute(&mut self, document: DocumentId, store: &DocumentStore) {
        let Some(ref_id) = self.reference_document else {
            return;
        };
        let (Some(doc_session), Some(ref_session)) =
            (store.session(document), store.session(ref_id))
        else {
            self.tables.remove(&document);
            return;
        };
        let ref_lines: Vec<_> = ref_session.document().lines().collect();
        let rows = doc_session
            .document()
            .lines()
            .enumerate()
            .map(|(idx, line)| {
                let matches = ref_lines
                    .get(idx)
                    .is_some_and(|other| other.text == line.text);
                ComparisonLineEntry {
                    line_id: line.id,
                    matches,
                }
            })
            .collect();
        self.tables.insert(document, rows);
    }
}

#[derive(Debug, Clone)]
struct DiskBaseline {
    mtime: Option<SystemTime>,
    bytes: Vec<u8>,
}

struct PendingAsyncSave {
    permit: PermitId,
    document: DocumentId,
    save_as: bool,
    for_close: bool,
    rx: mpsc::Receiver<SaveCompletion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedSessionRecord {
    closed: bool,
    tabs: Vec<String>,
}

const LAST_SESSION_FILE: &str = "last-session.json";

/// Coordinates document disk-change bars, encoding reopen bars, missing session restore bars,
/// startup restore offers, and save-over / MKV continuations.
pub struct FileSessionPopupsController {
    store: DocumentStore,
    pool: TaskPool,
    tabs: Vec<DocumentId>,
    current_tab: Option<usize>,
    disk_baselines: HashMap<DocumentId, DiskBaseline>,
    changed_on_disk: HashSet<DocumentId>,
    saving_away: HashSet<DocumentId>,
    encoding_suggestions: HashMap<DocumentId, String>,
    unresolved_restores: Vec<UnresolvedRestoreEntry>,
    next_restore_row: usize,
    comparison: DiskComparisonState,
    disk_save_question: Option<DiskSaveQuestionState>,
    close_question: Option<CloseQuestionState>,
    read_only_prompt: Option<ReadOnlyPromptState>,
    encoding_chooser: EncodingChooserState,
    startup_offer: StartupOfferState,
    mkv: MkvSaveContinuation,
    pending_saves: Vec<PendingAsyncSave>,
    notices: Vec<PopupNotice>,
    recovery_dir: PathBuf,
    quit_approved: bool,
    window_visible: bool,
    started_with_paths: bool,
    session_restore_mode: i64,
    last_dirs: LastDirMemory,
}

impl FileSessionPopupsController {
    pub fn new(recovery_dir: impl Into<PathBuf>, session_restore_mode: i64) -> Self {
        Self {
            store: DocumentStore::new(),
            pool: TaskPool::new(2),
            tabs: Vec::new(),
            current_tab: None,
            disk_baselines: HashMap::new(),
            changed_on_disk: HashSet::new(),
            saving_away: HashSet::new(),
            encoding_suggestions: HashMap::new(),
            unresolved_restores: Vec::new(),
            next_restore_row: 0,
            comparison: DiskComparisonState::default(),
            disk_save_question: None,
            close_question: None,
            read_only_prompt: None,
            encoding_chooser: EncodingChooserState::default(),
            startup_offer: StartupOfferState::default(),
            mkv: MkvSaveContinuation::new(),
            pending_saves: Vec::new(),
            notices: Vec::new(),
            recovery_dir: recovery_dir.into(),
            quit_approved: false,
            window_visible: true,
            started_with_paths: false,
            session_restore_mode,
            last_dirs: LastDirMemory::new(),
        }
    }

    pub fn set_started_with_paths(&mut self, started: bool) {
        self.started_with_paths = started;
    }

    pub fn set_session_restore_mode(&mut self, mode: i64) {
        self.session_restore_mode = mode;
    }

    pub fn session_restore_mode(&self) -> i64 {
        self.session_restore_mode
    }

    pub fn home(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn quit_approved(&self) -> bool {
        self.quit_approved
    }

    pub fn window_visible(&self) -> bool {
        self.window_visible
    }

    pub fn store(&self) -> &DocumentStore {
        &self.store
    }

    pub fn tabs(&self) -> &[DocumentId] {
        &self.tabs
    }

    pub fn document_count(&self) -> usize {
        self.tabs.len() + usize::from(self.comparison.reference().is_some())
    }

    pub fn current_tab_index(&self) -> Option<usize> {
        self.current_tab
    }

    pub fn editing_target(&self) -> Option<DocumentId> {
        self.current_tab.and_then(|idx| self.tabs.get(idx).copied())
    }

    pub fn comparison(&self) -> &DiskComparisonState {
        &self.comparison
    }

    pub fn mkv(&self) -> &MkvSaveContinuation {
        &self.mkv
    }

    pub fn mkv_mut(&mut self) -> &mut MkvSaveContinuation {
        &mut self.mkv
    }

    pub fn startup_offer(&self) -> &StartupOfferState {
        &self.startup_offer
    }

    pub fn startup_offer_mut(&mut self) -> &mut StartupOfferState {
        &mut self.startup_offer
    }

    pub fn last_dirs(&self) -> &LastDirMemory {
        &self.last_dirs
    }

    pub fn last_dirs_mut(&mut self) -> &mut LastDirMemory {
        &mut self.last_dirs
    }

    pub fn unresolved_restores(&self) -> &[UnresolvedRestoreEntry] {
        &self.unresolved_restores
    }

    pub fn encoding_chooser(&self) -> &EncodingChooserState {
        &self.encoding_chooser
    }

    pub fn disk_save_question(&self) -> Option<&DiskSaveQuestionState> {
        self.disk_save_question.as_ref()
    }

    pub fn close_question(&self) -> Option<&CloseQuestionState> {
        self.close_question.as_ref()
    }

    pub fn read_only_prompt(&self) -> Option<&ReadOnlyPromptState> {
        self.read_only_prompt.as_ref()
    }

    pub fn notices(&self) -> &[PopupNotice] {
        &self.notices
    }

    pub fn tab_titles(&self, i18n: &I18n) -> Vec<String> {
        self.tabs
            .iter()
            .map(|&doc| self.document_title(doc, i18n))
            .collect()
    }

    pub fn document_title(&self, document: DocumentId, i18n: &I18n) -> String {
        if let Some(path) = self.store.destination(document)
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            return name.to_owned();
        }
        i18n.get("documents-untitled").into_owned()
    }

    pub fn first_line_text(&self) -> Option<String> {
        let doc = self.editing_target()?;
        let session = self.store.session(doc)?;
        let first = session.document().lines().next()?;
        Some(String::from_utf8_lossy(&first.text).into_owned())
    }

    pub fn start_session(&mut self, settings: Option<&FileStore>, window: WindowId) {
        if let Some(store) = settings {
            self.session_restore_mode = store.integer(ids::SESSION_RESTORE, window);
        }
        let saved = self.read_last_session();
        let (kind, names, paths) = match saved {
            Some(record) if !record.tabs.is_empty() => {
                let paths: Vec<PathBuf> = record.tabs.into_iter().map(PathBuf::from).collect();
                let names: Vec<String> = paths
                    .iter()
                    .map(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_owned()
                    })
                    .collect();
                let kind = if !record.closed {
                    StartupOfferKind::Crash
                } else if self.session_restore_mode == 1 {
                    StartupOfferKind::Ask
                } else {
                    StartupOfferKind::None
                };
                (kind, names, paths)
            }
            _ => (StartupOfferKind::None, Vec::new(), Vec::new()),
        };
        let loaded = self.session_restore_mode == 2 && kind == StartupOfferKind::None;
        self.startup_offer
            .begin(kind, names, paths, 0, loaded, self.started_with_paths);
    }

    pub fn save_last_session(&self, closed: bool) {
        let tabs: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|&id| self.store.destination(id))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if tabs.is_empty() {
            return;
        }
        let _ = fs::create_dir_all(&self.recovery_dir);
        let record = SavedSessionRecord { closed, tabs };
        if let Ok(json) = serde_json::to_vec_pretty(&record) {
            let _ = fs::write(self.recovery_dir.join(LAST_SESSION_FILE), json);
        }
    }

    fn read_last_session(&self) -> Option<SavedSessionRecord> {
        let data = fs::read(self.recovery_dir.join(LAST_SESSION_FILE)).ok()?;
        serde_json::from_slice(&data).ok()
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) -> Result<DocumentId, LoadError> {
        let path = path.as_ref();
        let staged = load_ass_file_sync(path, None)?;
        let raw_bytes = staged.file_bytes.clone();
        let mtime = file_mtime(path);
        let doc = self.store.activate(staged)?;
        self.disk_baselines.insert(
            doc,
            DiskBaseline {
                mtime,
                bytes: raw_bytes.clone(),
            },
        );
        if let Some(encoding) = suggested_encoding(&raw_bytes) {
            self.encoding_suggestions.insert(doc, encoding);
        }
        self.tabs.push(doc);
        self.current_tab = Some(self.tabs.len() - 1);
        self.startup_offer.on_home_changed(self.home());
        Ok(doc)
    }

    pub fn add_page(&mut self) -> DocumentId {
        let doc = self.store.create_new();
        self.tabs.push(doc);
        self.current_tab = Some(self.tabs.len() - 1);
        self.startup_offer.on_home_changed(self.home());
        doc
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        self.current_tab = Some(index);
        true
    }

    pub fn duplicate_lines(&mut self) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        let Some(session) = self.store.session_mut(doc) else {
            return false;
        };
        let target_row = session
            .selection()
            .active
            .and_then(|id| session.document().row(id))
            .unwrap_or(0);
        let Some(existing) = session.document().lines().nth(target_row).cloned() else {
            return false;
        };
        let after_id = existing.id;
        let expected_revision = session.revision();
        let mut touches = BTreeSet::new();
        touches.insert(after_id);
        let cmd = Command::new(
            b"duplicate".to_vec(),
            expected_revision,
            touches,
            false,
            move |document: &mut SubtitleDocument| {
                let added = document.insert_line_after(after_id, &existing);
                added
                    .inspect(|&added| document.mark_copy(added, after_id))
                    .is_some()
            },
        );
        session.run(cmd).is_ok()
    }

    pub fn check_external_change(&mut self) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        if self.saving_away.contains(&doc) {
            return false;
        }
        let Some(path) = self.store.destination(doc).map(Path::to_path_buf) else {
            return false;
        };
        let Some(baseline) = self.disk_baselines.get(&doc) else {
            return false;
        };
        let Ok(current_bytes) = fs::read(&path) else {
            return self.changed_on_disk.contains(&doc);
        };
        let current_mtime = file_mtime(&path);
        if current_bytes != baseline.bytes || current_mtime != baseline.mtime {
            self.changed_on_disk.insert(doc);
            return true;
        }
        self.changed_on_disk.contains(&doc)
    }

    pub fn end_disk_change(&mut self, document: DocumentId) {
        self.changed_on_disk.remove(&document);
        self.saving_away.remove(&document);
    }

    pub fn accept_file_on_disk(&mut self, document: DocumentId) -> bool {
        let Some(path) = self.store.destination(document).map(Path::to_path_buf) else {
            return false;
        };
        if self.store.accept_external_change(document).is_err() {
            return false;
        }
        let Ok(bytes) = fs::read(&path) else {
            return false;
        };
        let mtime = file_mtime(&path);
        self.disk_baselines
            .insert(document, DiskBaseline { mtime, bytes });
        true
    }

    pub fn keep_mine(&mut self, i18n: &I18n) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        if self.accept_file_on_disk(doc) {
            self.end_disk_change(doc);
            true
        } else {
            self.push_notice(
                InlineBarSeverity::Warning,
                i18n.get("documents-keep-mine").into_owned(),
                i18n.get("editor-the-file-changed-on-disk").into_owned(),
            );
            false
        }
    }

    pub fn compare_with_file_on_disk(&mut self) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        let Some(path) = self.store.destination(doc).map(Path::to_path_buf) else {
            return false;
        };
        let Ok(staged) = load_ass_file_sync(&path, None) else {
            return false;
        };
        if let Some(existing_ref) = self.comparison.reference_document.take() {
            self.store.close(existing_ref);
        }
        let ref_doc = DocumentSession::from_loaded(staged.loaded)
            .document()
            .clone();
        let ref_id = self.store.create_unsaved(ref_doc);
        if let Some(session) = self.store.session_mut(ref_id) {
            session.set_protected(true);
        }
        self.comparison.reference_document = Some(ref_id);
        self.comparison.recompute(doc, &self.store);
        true
    }

    pub fn reload_target(&mut self, i18n: &I18n) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        let Some(path) = self.store.destination(doc).map(Path::to_path_buf) else {
            return false;
        };
        let expected_generation = self.store.generation(doc);
        let Some(expected_revision) = self.store.session(doc).map(|s| s.revision()) else {
            return false;
        };
        let target = ReloadTarget {
            document: doc,
            expected_generation,
            expected_revision,
        };
        let staged = match load_ass_file_sync(&path, Some(target)) {
            Ok(staged) => staged,
            Err(_) => {
                self.push_notice(
                    InlineBarSeverity::Warning,
                    i18n.get("documents-reload-subtitles").into_owned(),
                    i18n.get("documents-could-not-reload-the-subtitles")
                        .into_owned(),
                );
                return false;
            }
        };
        let raw_bytes = staged.file_bytes.clone();
        let mtime = file_mtime(&path);
        if let Err(err) = self.store.activate(staged) {
            let text_id = if err == LoadError::StaleTarget {
                "documents-the-subtitles-changed-while-reloading"
            } else {
                "documents-could-not-reload-the-subtitles"
            };
            self.push_notice(
                InlineBarSeverity::Warning,
                i18n.get("documents-reload-subtitles").into_owned(),
                i18n.get(text_id).into_owned(),
            );
            return false;
        }
        self.disk_baselines.insert(
            doc,
            DiskBaseline {
                mtime,
                bytes: raw_bytes,
            },
        );
        self.encoding_suggestions.remove(&doc);
        self.end_disk_change(doc);
        if self.comparison.active() {
            self.comparison.recompute(doc, &self.store);
        }
        true
    }

    pub fn disk_change_bar(&self, i18n: &I18n) -> DiskChangeBarState {
        let Some(doc) = self.editing_target() else {
            return DiskChangeBarState {
                visible: false,
                severity: InlineBarSeverity::Info,
                closable: false,
                text: String::new(),
                reload_label: i18n.get("documents-reload").into_owned(),
                compare_label: i18n.get("documents-compare").into_owned(),
                keep_mine_label: i18n.get("documents-keep-mine").into_owned(),
            };
        };
        let visible = self.changed_on_disk.contains(&doc) && !self.saving_away.contains(&doc);
        let dirty = self.store.session(doc).is_some_and(|s| s.is_dirty());
        let title = self.document_title(doc, i18n);
        let mut args = FluentArgs::new();
        args.set("arg1", title.as_str());
        let text = if dirty {
            i18n.format("documents-was-changed-by-another-program-e08f708e", &args)
        } else {
            i18n.format("documents-was-changed-by-another-program-99e9c497", &args)
        };
        DiskChangeBarState {
            visible,
            severity: if dirty {
                InlineBarSeverity::Warning
            } else {
                InlineBarSeverity::Info
            },
            closable: false,
            text,
            reload_label: i18n.get("documents-reload").into_owned(),
            compare_label: i18n.get("documents-compare").into_owned(),
            keep_mine_label: i18n.get("documents-keep-mine").into_owned(),
        }
    }

    pub fn encoding_bar(&self, i18n: &I18n) -> EncodingBarState {
        let reopen_other = i18n.get("documents-other-encoding").into_owned();
        let Some(doc) = self.editing_target() else {
            return EncodingBarState {
                visible: false,
                severity: InlineBarSeverity::Info,
                text: String::new(),
                reopen_label: String::new(),
                other_encoding_label: reopen_other,
            };
        };
        let Some(encoding_name) = self.encoding_suggestions.get(&doc) else {
            return EncodingBarState {
                visible: false,
                severity: InlineBarSeverity::Info,
                text: String::new(),
                reopen_label: String::new(),
                other_encoding_label: reopen_other,
            };
        };
        let label = encoding_label(encoding_name);
        let title = self.document_title(doc, i18n);
        let dirty = self.store.session(doc).is_some_and(|s| s.is_dirty());
        let mut text_args = FluentArgs::new();
        text_args.set("arg1", title.as_str());
        text_args.set("arg2", label.as_str());
        let text = if dirty {
            i18n.format("documents-looks-like-not-utf-8-75dc42f0", &text_args)
        } else {
            i18n.format("documents-looks-like-not-utf-8-92d3c14c", &text_args)
        };
        let mut btn_args = FluentArgs::new();
        btn_args.set("arg1", label.as_str());
        let reopen_label = i18n.format("documents-reopen-as", &btn_args);
        EncodingBarState {
            visible: !self.home(),
            severity: if dirty {
                InlineBarSeverity::Warning
            } else {
                InlineBarSeverity::Info
            },
            text,
            reopen_label,
            other_encoding_label: reopen_other,
        }
    }

    pub fn reopen_with_encoding_enabled(&self) -> bool {
        self.editing_target()
            .and_then(|doc| self.store.destination(doc))
            .is_some()
    }

    pub fn open_encoding_chooser(&mut self, i18n: &I18n) {
        let suggested = self
            .editing_target()
            .and_then(|doc| self.encoding_suggestions.get(&doc).cloned());
        let detected_detail = i18n.get("documents-detected-8ec519ed").into_owned();
        let mut rows = Vec::with_capacity(reopen_encodings().len());
        if let Some(ref name) = suggested {
            rows.push(EncodingChooserRow {
                name: name.clone(),
                text: encoding_label(name),
                detail: detected_detail,
            });
        }
        for entry in reopen_encodings() {
            if suggested.as_deref() == Some(entry.name) {
                continue;
            }
            rows.push(EncodingChooserRow {
                name: entry.name.to_owned(),
                text: entry.label.to_owned(),
                detail: String::new(),
            });
        }
        self.encoding_chooser = EncodingChooserState { opened: true, rows };
    }

    pub fn dismiss_encoding_chooser(&mut self) {
        self.encoding_chooser.opened = false;
    }

    pub fn dismiss_encoding_suggestion(&mut self) {
        if let Some(doc) = self.editing_target() {
            self.encoding_suggestions.remove(&doc);
        }
    }

    pub fn reopen_with_suggested_encoding(&mut self, i18n: &I18n) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        let Some(encoding) = self.encoding_suggestions.get(&doc).cloned() else {
            return false;
        };
        self.reopen_with_encoding(&encoding, i18n)
    }

    pub fn reopen_with_encoding(&mut self, encoding_name: &str, i18n: &I18n) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        let Some(path) = self.store.destination(doc).map(Path::to_path_buf) else {
            return false;
        };
        let expected_generation = self.store.generation(doc);
        let Some(expected_revision) = self.store.session(doc).map(|s| s.revision()) else {
            return false;
        };
        let Ok(raw_bytes) = fs::read(&path) else {
            self.push_notice(
                InlineBarSeverity::Warning,
                i18n.get("documents-reopen-with-encoding").into_owned(),
                i18n.get("documents-could-not-reload-the-subtitles")
                    .into_owned(),
            );
            return false;
        };
        let Some(utf8_bytes) = utf8_from(&raw_bytes, encoding_name) else {
            self.push_notice(
                InlineBarSeverity::Warning,
                i18n.get("documents-reopen-with-encoding").into_owned(),
                i18n.get("documents-the-file-is-not-text-9da21eb4")
                    .into_owned(),
            );
            return false;
        };
        let loaded = load_ass(&utf8_bytes);
        let staged = StagedOpen {
            path: path.clone(),
            loaded,
            file_bytes: raw_bytes.clone(),
            replaces: Some(ReloadTarget {
                document: doc,
                expected_generation,
                expected_revision,
            }),
        };
        if self.store.activate(staged).is_err() {
            return false;
        }
        if let Some(session) = self.store.session_mut(doc) {
            session.mark_unsaved();
        }
        self.disk_baselines.insert(
            doc,
            DiskBaseline {
                mtime: file_mtime(&path),
                bytes: raw_bytes,
            },
        );
        self.encoding_suggestions.remove(&doc);
        self.encoding_chooser.opened = false;
        true
    }

    pub fn save_route_for(&self, document: DocumentId) -> SaveRoute {
        let Some(path) = self.store.destination(document) else {
            return SaveRoute::Dialog;
        };
        if path_is_read_only(path) {
            SaveRoute::ReadOnly
        } else {
            SaveRoute::Direct
        }
    }

    pub fn save_subtitles(
        &mut self,
        document: Option<DocumentId>,
        over_disk: bool,
        i18n: &I18n,
    ) -> bool {
        let Some(doc) = document.or_else(|| self.editing_target()) else {
            return false;
        };
        let route = self.save_route_for(doc);
        if !over_disk
            && route == SaveRoute::Direct
            && self.changed_on_disk.contains(&doc)
            && !self.saving_away.contains(&doc)
        {
            self.open_disk_save_question(vec![doc], false, false, i18n);
            return true;
        }
        match route {
            SaveRoute::ReadOnly => {
                self.open_read_only_prompt(doc, i18n);
                true
            }
            SaveRoute::Dialog => true,
            SaveRoute::Direct => self.start_async_save(doc, None, over_disk, false),
        }
    }

    pub fn save_all_tabs(&mut self, over_disk: bool, i18n: &I18n) -> bool {
        let marked: Vec<DocumentId> = self
            .tabs
            .iter()
            .copied()
            .filter(|&doc| {
                self.store.session(doc).is_some_and(|s| s.is_dirty())
                    && self.changed_on_disk.contains(&doc)
                    && self.save_route_for(doc) == SaveRoute::Direct
            })
            .collect();
        if !over_disk && !marked.is_empty() {
            self.open_disk_save_question(marked, false, true, i18n);
            return true;
        }
        let dirty_tabs: Vec<DocumentId> = self
            .tabs
            .iter()
            .copied()
            .filter(|&doc| self.store.session(doc).is_some_and(|s| s.is_dirty()))
            .collect();
        for doc in dirty_tabs {
            match self.save_route_for(doc) {
                SaveRoute::ReadOnly => {
                    self.open_read_only_prompt(doc, i18n);
                    return true;
                }
                SaveRoute::Dialog => return true,
                SaveRoute::Direct => {
                    let _ = self.start_async_save(doc, None, over_disk, false);
                }
            }
        }
        true
    }

    pub fn save_as(&mut self, document: Option<DocumentId>, destination: PathBuf) -> bool {
        let Some(doc) = document.or_else(|| self.editing_target()) else {
            return false;
        };
        if self.changed_on_disk.contains(&doc) {
            self.saving_away.insert(doc);
        }
        let started = self.start_async_save(doc, Some(destination), false, false);
        if !started {
            self.saving_away.remove(&doc);
        }
        started
    }

    pub fn begin_close_window(&mut self, i18n: &I18n) -> bool {
        let dirty: Vec<DocumentId> = self
            .tabs
            .iter()
            .copied()
            .filter(|&doc| self.store.session(doc).is_some_and(|s| s.is_dirty()))
            .collect();
        if dirty.is_empty() {
            self.quit_approved = true;
            self.window_visible = false;
            return true;
        }
        let doc = dirty[0];
        let title = self.document_title(doc, i18n);
        let mut args = FluentArgs::new();
        args.set("arg1", title.as_str());
        self.close_question = Some(CloseQuestionState {
            visible: true,
            document_id: Some(doc),
            title: i18n.get("documents-close-window").into_owned(),
            text: i18n.format("documents-save-the-changes-to-before-395937c7", &args),
            detail: i18n.get("documents-changes-you-don-t-save").into_owned(),
            save_label: i18n.get("documents-save-and-close").into_owned(),
            discard_label: i18n.get("documents-close-without-saving").into_owned(),
            cancel_label: i18n.get("documents-cancel").into_owned(),
        });
        true
    }

    pub fn answer_close_question(&mut self, answer: CloseQuestionAnswer, i18n: &I18n) -> bool {
        let Some(question) = self.close_question.take() else {
            return false;
        };
        let Some(doc) = question.document_id else {
            return false;
        };
        match answer {
            CloseQuestionAnswer::Cancel => true,
            CloseQuestionAnswer::Discard => {
                self.quit_approved = true;
                self.window_visible = false;
                true
            }
            CloseQuestionAnswer::Save => {
                if self.changed_on_disk.contains(&doc) {
                    self.open_disk_save_question(vec![doc], true, false, i18n);
                    true
                } else {
                    self.start_async_save(doc, None, false, true)
                }
            }
        }
    }

    pub fn answer_disk_save_question(&mut self, answer: DiskSaveAnswer, i18n: &I18n) -> bool {
        let Some(question) = self.disk_save_question.take() else {
            return false;
        };
        if answer == DiskSaveAnswer::Cancel {
            self.mkv.save_cancelled();
            return true;
        }
        let mut unread = false;
        for &doc in &question.document_ids {
            if !self.accept_file_on_disk(doc) {
                unread = true;
            }
        }
        if unread {
            self.push_notice(
                InlineBarSeverity::Warning,
                i18n.get("documents-save-b54d7141").into_owned(),
                i18n.get("editor-the-file-changed-on-disk").into_owned(),
            );
            self.mkv.save_cancelled();
            return false;
        }
        for &doc in &question.document_ids {
            self.end_disk_change(doc);
        }
        if let Some(target_tab) = self.editing_target()
            && let Some(session) = self.store.session(target_tab)
        {
            self.mkv.await_write(
                question.document_ids.clone(),
                target_tab,
                self.store.generation(target_tab),
                session.content_id(),
            );
        }
        if question.for_save_all {
            let ok = self.save_all_tabs(true, i18n);
            if !ok {
                self.mkv.save_cancelled();
            }
            return ok;
        }
        let mut any_started = false;
        for &doc in &question.document_ids {
            if self.start_async_save(doc, None, true, question.for_close) {
                any_started = true;
            }
        }
        if !any_started {
            self.mkv.save_cancelled();
        }
        any_started
    }

    pub fn answer_read_only_prompt(&mut self, answer: ReadOnlyAnswer) -> bool {
        let Some(_prompt) = self.read_only_prompt.take() else {
            return false;
        };
        if answer == ReadOnlyAnswer::Cancel {
            self.mkv.save_done();
        }
        true
    }

    pub fn wait_for_writes(&mut self) {
        let pending = std::mem::take(&mut self.pending_saves);
        for item in pending {
            let Ok(completion) = item.rx.recv() else {
                self.mkv.on_write_failed(item.document);
                continue;
            };
            debug_assert_eq!(completion.permit, item.permit);
            let outcome = completion.outcome;
            let destination = completion.destination.clone();
            let written_bytes = completion.written_bytes.clone();
            self.store.apply_save_completion(completion);
            if outcome.published() {
                if let Some(bytes) = written_bytes {
                    self.disk_baselines.insert(
                        item.document,
                        DiskBaseline {
                            mtime: file_mtime(&destination),
                            bytes,
                        },
                    );
                }
                if item.save_as {
                    self.end_disk_change(item.document);
                }
                let current_tab = self.editing_target();
                let current_gen = current_tab.map_or(0, |id| self.store.generation(id));
                let (current_content, current_dirty) = current_tab
                    .and_then(|id| self.store.session(id))
                    .map_or((None, true), |s| (Some(s.content_id()), s.is_dirty()));
                self.mkv.on_written(
                    item.document,
                    current_tab,
                    current_gen,
                    current_content,
                    current_dirty,
                );
                if item.for_close {
                    self.quit_approved = true;
                    self.window_visible = false;
                }
            } else {
                if item.save_as {
                    self.saving_away.remove(&item.document);
                }
                self.mkv.on_write_failed(item.document);
            }
        }
    }

    pub fn load_legacy_session(&mut self, path: &Path) -> Result<usize, SaveError> {
        let raw = fs::read_to_string(path).map_err(|err| SaveError::Io(err.to_string()))?;
        let text = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
        let parsed = parse_kls_tabs(text);
        self.tabs.clear();
        self.current_tab = None;
        self.unresolved_restores.clear();
        for tab in parsed {
            let tab_index = self.tabs.len();
            let doc = if let Some(sub_path) = tab.subtitles.as_ref() {
                if let Ok(doc) = self.open_file(sub_path) {
                    doc
                } else {
                    let placeholder = self.add_page();
                    self.push_unresolved(
                        tab_index,
                        placeholder,
                        RestoreFileKind::Subtitles,
                        sub_path.clone(),
                    );
                    placeholder
                }
            } else {
                self.add_page()
            };
            let companions = [
                (RestoreFileKind::Video, tab.video),
                (RestoreFileKind::Audio, tab.audio),
                (RestoreFileKind::Keyframes, tab.keyframes),
                (RestoreFileKind::Timecodes, tab.timecodes),
            ];
            for (kind, maybe_path) in companions {
                if let Some(p) = maybe_path
                    && !p.exists()
                {
                    self.push_unresolved(tab_index, doc, kind, p);
                }
            }
        }
        Ok(self.tabs.len())
    }

    pub fn unresolved_bars_for_current_tab(&self, i18n: &I18n) -> Vec<UnresolvedBarState> {
        let Some(current) = self.current_tab else {
            return Vec::new();
        };
        let retry_label = i18n.get("session-retry").into_owned();
        let relink_label = i18n.get("session-relink").into_owned();
        let remove_label = i18n.get("session-remove").into_owned();
        self.unresolved_restores
            .iter()
            .filter(|entry| entry.tab_index == current)
            .map(|entry| UnresolvedBarState {
                row: entry.row,
                severity: InlineBarSeverity::Warning,
                closable: false,
                text: format_unresolved_entry_text(entry, i18n),
                retry_label: retry_label.clone(),
                relink_label: relink_label.clone(),
                remove_label: remove_label.clone(),
            })
            .collect()
    }

    pub fn remove_restore(&mut self, row: usize) -> bool {
        let before = self.unresolved_restores.len();
        self.unresolved_restores.retain(|entry| entry.row != row);
        self.unresolved_restores.len() != before
    }

    pub fn retry_restore(&mut self, row: usize) -> bool {
        let Some(idx) = self
            .unresolved_restores
            .iter()
            .position(|entry| entry.row == row)
        else {
            return false;
        };
        let entry = self.unresolved_restores[idx].clone();
        if !entry.path.exists() {
            return false;
        }
        if entry.kind == RestoreFileKind::Subtitles {
            let Ok(staged) = load_ass_file_sync(&entry.path, None) else {
                return false;
            };
            let raw_bytes = staged.file_bytes.clone();
            let Ok(new_doc) = self.store.activate(staged) else {
                return false;
            };
            self.disk_baselines.insert(
                new_doc,
                DiskBaseline {
                    mtime: file_mtime(&entry.path),
                    bytes: raw_bytes,
                },
            );
            if let Some(slot) = self.tabs.get_mut(entry.tab_index) {
                let old = *slot;
                *slot = new_doc;
                self.store.close(old);
            }
        }
        self.unresolved_restores.remove(idx);
        true
    }

    pub fn relink_dialog_request(
        &self,
        entry: &UnresolvedRestoreEntry,
        settings: Option<&FileStore>,
        window: WindowId,
    ) -> OpenFileRequest {
        let role = entry.kind.dialog_role();
        let initial_dir = entry
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| {
                settings.and_then(|s| LastDirMemory::picker_folder_from_settings(s, window, role))
            })
            .or_else(|| self.last_dirs.directory_for(role).map(Path::to_path_buf));
        OpenFileRequest {
            role,
            prompt_ftl: "session-find".into(),
            filters: entry.kind.relink_filters(),
            multiple: false,
            initial_dir,
        }
    }

    pub fn startup_bar(&self, i18n: &I18n) -> StartupBarState {
        let offer = &self.startup_offer;
        let visible = offer.active() && !self.home();
        let severity = if offer.kind == StartupOfferKind::Crash {
            InlineBarSeverity::Warning
        } else {
            InlineBarSeverity::Info
        };
        let restore_label = if offer.kind == StartupOfferKind::Crash {
            i18n.get("session-restore-session").into_owned()
        } else {
            i18n.get("session-restore").into_owned()
        };
        StartupBarState {
            visible,
            severity,
            text: offer.bar_text(i18n),
            show_restore: visible && offer.restorable,
            restore_label,
            show_autosaves: visible
                && offer.kind == StartupOfferKind::Crash
                && offer.autosave_count > 0,
            autosaves_label: i18n.get("session-autosaves-924803ce").into_owned(),
        }
    }

    pub fn home_continue_card(&self, i18n: &I18n) -> HomeContinueCardState {
        let offer = &self.startup_offer;
        let offered = offer.active();
        let shows = if offered && offer.kind == StartupOfferKind::Crash {
            ContinueCardMode::Crash
        } else if offered && offer.kind == StartupOfferKind::Ask {
            ContinueCardMode::Ask
        } else {
            ContinueCardMode::Hidden
        };
        let visible = shows != ContinueCardMode::Hidden;
        let crash = shows == ContinueCardMode::Crash;
        let title = if offered {
            offer.title(i18n)
        } else {
            String::new()
        };
        let line = if crash {
            offer.detail(i18n)
        } else if shows == ContinueCardMode::Ask {
            let count = format_home_doc_count(i18n, offer.names.len());
            format!("{count} · {}", offer.names.join(", "))
        } else {
            String::new()
        };
        let restore_label = if crash {
            i18n.get("home-restore-session").into_owned()
        } else {
            i18n.get("home-restore").into_owned()
        };
        HomeContinueCardState {
            visible,
            shows,
            title,
            line,
            show_restore: visible && (shows == ContinueCardMode::Session || offer.restorable),
            restore_label,
            show_autosaves: crash && offer.autosave_count > 0,
            autosaves_label: i18n.get("home-autosaves").into_owned(),
            show_dismiss: crash,
            dismiss_label: i18n.get("home-dismiss").into_owned(),
            show_always_checkbox: shows == ContinueCardMode::Ask,
            always_checkbox_label: i18n.get("home-restore-it-at-every-start").into_owned(),
        }
    }

    pub fn restore_startup_offer(&mut self) -> bool {
        if !self.startup_offer.restorable {
            return false;
        }
        self.startup_offer.begin_restore();
        let paths = self.startup_offer.paths.clone();
        self.tabs.clear();
        self.current_tab = None;
        for path in paths {
            let _ = self.open_file(&path);
        }
        self.startup_offer.session_restored();
        true
    }

    fn start_async_save(
        &mut self,
        doc: DocumentId,
        save_as: Option<PathBuf>,
        overwrite_external_change: bool,
        for_close: bool,
    ) -> bool {
        let is_save_as = save_as.is_some();
        let Ok(plan) = self.store.prepare_save(doc, save_as, None) else {
            return false;
        };
        let Ok((permit, rx)) =
            self.store
                .start_save(&self.pool, plan, overwrite_external_change, None)
        else {
            return false;
        };
        self.pending_saves.push(PendingAsyncSave {
            permit,
            document: doc,
            save_as: is_save_as,
            for_close,
            rx,
        });
        true
    }

    fn open_disk_save_question(
        &mut self,
        document_ids: Vec<DocumentId>,
        for_close: bool,
        for_save_all: bool,
        i18n: &I18n,
    ) {
        let names = document_ids
            .iter()
            .map(|&id| format!("“{}”", self.document_title(id, i18n)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut args = FluentArgs::new();
        args.set("arg1", names.as_str());
        let text = if document_ids.len() == 1 {
            i18n.format("documents-was-changed-by-another-program-99e9c497", &args)
        } else {
            i18n.format("documents-were-changed-by-another-program", &args)
        };
        self.disk_save_question = Some(DiskSaveQuestionState {
            visible: true,
            document_ids,
            title: i18n.get("documents-save-b54d7141").into_owned(),
            text,
            detail: i18n
                .get("documents-saving-writes-over-those-changes")
                .into_owned(),
            save_over_label: i18n.get("documents-save-over-it").into_owned(),
            cancel_label: i18n.get("documents-cancel").into_owned(),
            for_close,
            for_save_all,
        });
    }

    fn open_read_only_prompt(&mut self, doc: DocumentId, i18n: &I18n) {
        let title = self.document_title(doc, i18n);
        let mut args = FluentArgs::new();
        args.set("arg1", title.as_str());
        self.read_only_prompt = Some(ReadOnlyPromptState {
            visible: true,
            document_id: Some(doc),
            title: i18n.get("documents-save-b54d7141").into_owned(),
            text: i18n.format("documents-is-read-only", &args),
            detail: i18n
                .get("documents-save-it-under-another-name")
                .into_owned(),
            save_as_label: i18n.get("documents-save-as-094d6161").into_owned(),
            cancel_label: i18n.get("documents-cancel").into_owned(),
        });
    }

    fn push_unresolved(
        &mut self,
        tab_index: usize,
        document: DocumentId,
        kind: RestoreFileKind,
        path: PathBuf,
    ) {
        let row = self.next_restore_row;
        self.next_restore_row += 1;
        self.unresolved_restores.push(UnresolvedRestoreEntry {
            row,
            tab_index,
            document,
            kind,
            path,
        });
    }

    fn push_notice(&mut self, severity: InlineBarSeverity, title: String, text: String) {
        self.notices.push(PopupNotice {
            severity,
            title,
            text,
        });
    }
}

/// Thin GPUI view rendering an inline document or startup banner bar.
pub struct InlineBannerBarView {
    severity: InlineBarSeverity,
    text: SharedString,
    actions: Vec<SharedString>,
}

impl InlineBannerBarView {
    pub fn from_disk_change(state: &DiskChangeBarState) -> Self {
        Self {
            severity: state.severity,
            text: SharedString::from(state.text.clone()),
            actions: vec![
                SharedString::from(state.reload_label.clone()),
                SharedString::from(state.compare_label.clone()),
                SharedString::from(state.keep_mine_label.clone()),
            ],
        }
    }

    pub fn from_startup(state: &StartupBarState) -> Self {
        let mut actions = Vec::new();
        if state.show_restore {
            actions.push(SharedString::from(state.restore_label.clone()));
        }
        if state.show_autosaves {
            actions.push(SharedString::from(state.autosaves_label.clone()));
        }
        Self {
            severity: state.severity,
            text: SharedString::from(state.text.clone()),
            actions,
        }
    }
}

impl Render for InlineBannerBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let border = match self.severity {
            InlineBarSeverity::Warning => colour_to_rgba(roles.warning()),
            InlineBarSeverity::Info => colour_to_rgba(roles.accent()),
        };
        let fg = colour_to_rgba(roles.text());
        let dir = program_direction(cx);
        let mut row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(ThemeMetrics::SPACING[2]))
            .px(px(ThemeMetrics::SPACING[2]))
            .py(px(ThemeMetrics::SPACING[1]))
            .bg(bg)
            .border_b_1()
            .border_color(border)
            .text_color(fg)
            .child(div().flex_1().min_w_0().child(self.text.clone()));
        for action in &self.actions {
            row = row.child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .child(action.clone()),
            );
        }
        row
    }
}

fn format_session_doc_count(i18n: &I18n, count: usize) -> String {
    if count == 1 {
        i18n.get("session-1-document").into_owned()
    } else {
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        i18n.format("session-documents", &args)
    }
}

fn format_home_doc_count(i18n: &I18n, count: usize) -> String {
    if count == 1 {
        i18n.get("home-1-document").into_owned()
    } else {
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        i18n.format("home-documents", &args)
    }
}

fn format_unresolved_entry_text(entry: &UnresolvedRestoreEntry, i18n: &I18n) -> String {
    let name = entry
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    let key = match entry.kind {
        RestoreFileKind::Subtitles => "session-this-tab-s-subtitles-was",
        RestoreFileKind::Video => "session-this-tab-s-video-was",
        RestoreFileKind::Audio => "session-this-tab-s-audio-was",
        RestoreFileKind::Keyframes => "session-this-tab-s-keyframes-was",
        RestoreFileKind::Timecodes => "session-this-tab-s-timecodes-file",
    };
    i18n.format(key, &args)
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn path_is_read_only(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.permissions().readonly() {
        return false;
    }
    // Root in Linux CI containers can still open read-only files for writing.
    OpenOptions::new().write(true).open(path).is_err()
}

#[derive(Default)]
struct KlsTab {
    subtitles: Option<PathBuf>,
    video: Option<PathBuf>,
    audio: Option<PathBuf>,
    keyframes: Option<PathBuf>,
    timecodes: Option<PathBuf>,
}

fn parse_kls_tabs(text: &str) -> Vec<KlsTab> {
    let mut tabs = Vec::new();
    let mut current: Option<KlsTab> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = value.trim();
        if key == "Tab" {
            if let Some(tab) = current.take() {
                tabs.push(tab);
            }
            current = Some(KlsTab::default());
            continue;
        }
        let Some(tab) = current.as_mut() else {
            continue;
        };
        if val.is_empty() {
            continue;
        }
        match key {
            "Subtitles" => tab.subtitles = Some(PathBuf::from(val)),
            "Video" => tab.video = Some(PathBuf::from(val)),
            "Audio" => tab.audio = Some(PathBuf::from(val)),
            "Keyframes" => tab.keyframes = Some(PathBuf::from(val)),
            "Timecodes" => tab.timecodes = Some(PathBuf::from(val)),
            _ => {}
        }
    }
    if let Some(tab) = current {
        tabs.push(tab);
    }
    tabs
}
