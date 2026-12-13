use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_ass::lyrics_import::LyricsProblemKind;
use hikari_document::document_files::{
    DocumentFiles, DocumentStagedOpen, FileReadPort, OpenError, ReadError, StageFailure,
};
use hikari_document::{
    Command, DestinationKey, DocumentId, DocumentSession, FilePort, PermitId, Selection,
    SubtitleDocument, WriteOutcome,
};
use hikari_export::srv3_import_hook;
use hikari_settings::{Defaults, FileStore, SettingValue, WindowId, ids};
use hikari_subtitle::{Line, LineId, LineVisibility, Record, SubtitleFormat};
use hikari_text_encoding::{
    detect_lyrics_encoding, encoding_label, lyrics_utf8, reopen_encodings, suggested_encoding,
    utf8_from,
};

use crate::associated_files::saved_view;
use crate::recent_files::{OpenKind, RecentFiles, is_missing_local_file, open_kind_of};
use crate::workspace::Workspace;

/// Maximum byte size accepted when reading a subtitle, lyrics, or session file.
pub const MAX_SUBTITLE_FILE_BYTES: usize = 64 * 1024 * 1024;

const MAX_TEMP_ATTEMPTS: u32 = 32;
const UNTITLED_TITLE: &str = "Untitled";
const MAIN_WINDOW: WindowId = WindowId(0);

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Bitmask constants matching legacy `grid.filterBy` preferences.
pub mod grid_filter_by {
    pub const STYLES: u32 = 1;
    pub const SELECTIONS: u32 = 2;
    pub const COMMENTS: u32 = 4;
    pub const UNCONFIRMED: u32 = 8;
    pub const UNTRANSLATED: u32 = 16;
}

/// Typed open or import refusal reported to callers without touching existing documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenProblem {
    CouldNotOpen {
        file_name: String,
        reason: OpenError,
    },
    Srv3Import {
        file_name: String,
        reason: String,
    },
    LyricsImport {
        file_name: String,
        line: usize,
        kind: LyricsProblemKind,
        excerpt: String,
    },
}

impl OpenProblem {
    /// Builds a structured open problem from a staged-open failure for `path`.
    pub fn from_stage_failure(path: &Path, failure: &StageFailure) -> Self {
        let file_name = file_name_string(path);
        if failure.reason == OpenError::MalformedSrv3 {
            let mut reason = failure.detail.clone().unwrap_or_default();
            if !reason.is_empty() && !reason.ends_with('.') {
                reason.push('.');
            }
            return Self::Srv3Import { file_name, reason };
        }
        if let Some(ref lyrics) = failure.lyrics {
            return Self::LyricsImport {
                file_name,
                line: lyrics.line,
                kind: lyrics.kind,
                excerpt: truncate_lyrics_excerpt(&lyrics.excerpt),
            };
        }
        Self::CouldNotOpen {
            file_name,
            reason: failure.reason,
        }
    }
}

/// Truncates a lyrics error excerpt to at most 60 UTF-16 code units without splitting surrogate pairs.
pub fn truncate_lyrics_excerpt(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.encode_utf16().count() <= 60 {
        return text.into_owned();
    }
    let mut out = String::new();
    let mut units = 0usize;
    for ch in text.chars() {
        let next = units + ch.len_utf16();
        if next > 59 {
            break;
        }
        out.push(ch);
        units = next;
    }
    out.push('\u{2026}');
    out
}

/// Action queued to run once an unsaved-work close review succeeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseThen {
    Close,
    New,
    Open,
    Files,
    Quit,
    Tab,
    All,
    Session,
}

/// One unsaved document presented during a close or replacement review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsavedRow {
    pub id: DocumentId,
    pub title: String,
    pub untitled: bool,
    pub folder: PathBuf,
}

/// User decision for one document during a close review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseChoice {
    pub id: DocumentId,
    pub save: bool,
    pub path: Option<PathBuf>,
}

impl CloseChoice {
    pub const fn discard(id: DocumentId) -> Self {
        Self {
            id,
            save: false,
            path: None,
        }
    }

    pub const fn save(id: DocumentId, path: Option<PathBuf>) -> Self {
        Self {
            id,
            save: true,
            path,
        }
    }
}

/// Outcome emitted when resolving or finishing a close review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseOutcome {
    pub finished: bool,
    pub kept_titles: Vec<String>,
}

/// Result of staging a file open and checking whether the current target needs unsaved-work review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewOpenResult {
    pub ok: bool,
    pub problem: Option<OpenProblem>,
    pub rows: Vec<UnsavedRow>,
    pub done: bool,
}

/// Suggested folder, file stem path, and default extension for the Save dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveDialogValues {
    pub folder: Option<PathBuf>,
    pub file: Option<PathBuf>,
    pub extension: String,
}

/// One visible entry in the Recent Subtitles menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentSubtitleRow {
    pub path: PathBuf,
    pub label: String,
}

/// One selectable encoding entry for Reopen with Encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodingRow {
    pub name: String,
    pub label: String,
}

/// External filesystem change detected for the active editing target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalChange {
    Modified,
    Removed,
}

/// One dropped item, distinguishing local filesystem paths from remote URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DroppedInput {
    LocalFile(PathBuf),
    RemoteUrl(String),
}

/// Classification outcome returned by [`OpenReloadController::open_dropped`] and [`OpenReloadController::open_forwarded`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropKind {
    None,
    Subtitles,
    Video,
    Session,
    Files,
}

/// Result of handling dropped or forwarded files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropResult {
    pub kind: DropKind,
    pub path: Option<PathBuf>,
    pub rows: Vec<UnsavedRow>,
}

impl DropResult {
    const fn none() -> Self {
        Self {
            kind: DropKind::None,
            path: None,
            rows: Vec::new(),
        }
    }
}

/// Persistent grid filtering preferences applied after loading ASS documents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GridFilterPreferences {
    pub filter_by: u32,
    pub styles: Vec<String>,
    pub inverted: bool,
    pub add_to_filter: bool,
    pub after_load: bool,
    pub ignore_in_actions: bool,
}

pub(crate) fn read_regular_file_bounded(
    path: &Path,
    max_bytes: usize,
) -> Result<Vec<u8>, ReadError> {
    let meta = fs::symlink_metadata(path).map_err(map_io_read_error)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(ReadError::AccessDenied);
    }
    let file = File::open(path).map_err(map_io_read_error)?;
    let opened_meta = file.metadata().map_err(map_io_read_error)?;
    if !opened_meta.is_file() {
        return Err(ReadError::AccessDenied);
    }
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut buf = Vec::new();
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(map_io_read_error)?;
    if buf.len() > max_bytes {
        return Err(ReadError::Failed);
    }
    Ok(buf)
}

fn map_io_read_error(err: std::io::Error) -> ReadError {
    match err.kind() {
        ErrorKind::NotFound => ReadError::NotFound,
        ErrorKind::PermissionDenied => ReadError::AccessDenied,
        _ => ReadError::Failed,
    }
}

fn temp_path_for(path: &Path, tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut name = OsString::from(".");
    if let Some(file_name) = path.file_name() {
        name.push(file_name);
    } else {
        name.push("hikari");
    }
    name.push(format!(".{tag}-{pid}-{seq}"));
    path.with_file_name(name)
}

fn create_temp_file(path: &Path) -> Result<(PathBuf, File), std::io::Error> {
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let candidate = temp_path_for(path, "hikari-tmp");
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file",
    ))
}

#[cfg(windows)]
fn replace_file_safely(temp_path: &Path, target: &Path) -> Result<(), std::io::Error> {
    match fs::rename(temp_path, target) {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::AlreadyExists | ErrorKind::PermissionDenied
            ) =>
        {
            let existing = fs::symlink_metadata(target)?;
            if existing.file_type().is_symlink() || !existing.is_file() {
                return Err(std::io::Error::new(
                    ErrorKind::PermissionDenied,
                    "refused to overwrite non-regular target",
                ));
            }
            let backup = temp_path_for(target, "hikari-bak");
            fs::rename(target, &backup)?;
            match fs::rename(temp_path, target) {
                Ok(()) => {
                    let _ = fs::remove_file(&backup);
                    Ok(())
                }
                Err(rename_err) => {
                    let _ = fs::rename(&backup, target);
                    Err(rename_err)
                }
            }
        }
        Err(err) => Err(err),
    }
}

#[cfg(not(windows))]
fn replace_file_safely(temp_path: &Path, target: &Path) -> Result<(), std::io::Error> {
    fs::rename(temp_path, target)
}

pub(crate) fn atomic_write_regular_file(
    path: &Path,
    bytes: &[u8],
) -> Result<WriteOutcome, std::io::Error> {
    let existing_permissions = match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(std::io::Error::new(
                    ErrorKind::PermissionDenied,
                    "refused to write through symlink or non-regular file",
                ));
            }
            Some(meta.permissions())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let (temp_path, mut file) = create_temp_file(path)?;
    let write_result = (|| -> Result<bool, std::io::Error> {
        if let Some(permissions) = existing_permissions {
            let _ = fs::set_permissions(&temp_path, permissions);
        }
        file.write_all(bytes)?;
        let synced = file.sync_all().is_ok();
        Ok(synced)
    })();
    drop(file);

    let synced = match write_result {
        Ok(synced) => synced,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }
    };

    if let Err(err) = replace_file_safely(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }

    Ok(if synced {
        WriteOutcome::Written
    } else {
        WriteOutcome::DurabilityUncertain
    })
}

/// Bounded regular-file reader used by [`OpenReloadController`].
#[derive(Debug, Default, Clone, Copy)]
pub struct BoundedFileReader {
    max_bytes: usize,
}

impl BoundedFileReader {
    pub const fn new(max_bytes: usize) -> Self {
        Self { max_bytes }
    }
}

impl FileReadPort for BoundedFileReader {
    fn read(&self, destination: &DestinationKey) -> Result<Vec<u8>, ReadError> {
        read_regular_file_bounded(Path::new(&destination.0), self.max_bytes)
    }
}

/// Synchronous atomic regular-file writer used by [`OpenReloadController`].
#[derive(Debug, Default)]
pub struct AtomicFilePort {
    completions: Vec<(PermitId, WriteOutcome)>,
}

impl AtomicFilePort {
    fn take_completions(&mut self) -> Vec<(PermitId, WriteOutcome)> {
        std::mem::take(&mut self.completions)
    }
}

impl FilePort for AtomicFilePort {
    fn start_write(&mut self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>) {
        let outcome = match atomic_write_regular_file(Path::new(&destination.0), &bytes) {
            Ok(outcome) => outcome,
            Err(_) => WriteOutcome::Failed,
        };
        self.completions.push((permit, outcome));
    }

    fn request_cancel(&mut self, _permit: PermitId) {}
}

type Utf8Decoder<'a> = &'a dyn Fn(&[u8]) -> Option<Vec<u8>>;

struct PendingFiles {
    subtitle_paths: Vec<PathBuf>,
    subtitles: Vec<DocumentStagedOpen>,
    videos: Vec<PathBuf>,
    count: usize,
    reuse_first: bool,
}

struct ClosingItem {
    document: DocumentId,
    save: bool,
    revision: u64,
}

/// L0 workspace coordinator for document open, lyrics/SRV3 import, close review, reload,
/// external-change detection, legacy encoding reopening, recent files, dropped/forwarded inputs,
/// hidden columns, and filter-after-load persistence.
pub struct OpenReloadController {
    workspace: Workspace,
    files: DocumentFiles<BoundedFileReader, AtomicFilePort>,
    recent: RecentFiles,
    settings: Option<FileStore>,
    hidden_columns: i64,
    grid_filter: GridFilterPreferences,
    open_in_new_tab: bool,
    import_paths: BTreeMap<DocumentId, PathBuf>,
    tab_videos: BTreeMap<DocumentId, PathBuf>,
    file_times: BTreeMap<DocumentId, SystemTime>,
    removed_noticed: BTreeSet<DocumentId>,
    encoding_suggestions: BTreeMap<DocumentId, Option<String>>,
    encoding_suggestion_changes: usize,
    recent_changes: usize,
    close_then: Option<CloseThen>,
    close_target: Option<DocumentId>,
    closing: Vec<ClosingItem>,
    pending_open: Option<(DocumentStagedOpen, PathBuf)>,
    pending_files: Option<PendingFiles>,
    last_close_outcome: Option<CloseOutcome>,
}

impl Default for OpenReloadController {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenReloadController {
    /// Creates an in-memory controller initialized with one untouched untitled ASS tab.
    pub fn new() -> Self {
        Self::build(None)
    }

    /// Creates a controller backed by a persistent [`FileStore`] in `settings_folder`.
    pub fn with_settings_folder(settings_folder: impl AsRef<Path>) -> Self {
        let store = FileStore::open(settings_folder, Defaults::default());
        Self::build(Some(store))
    }

    fn build(settings: Option<FileStore>) -> Self {
        let mut files = DocumentFiles::new(
            BoundedFileReader::new(MAX_SUBTITLE_FILE_BYTES),
            AtomicFilePort::default(),
        );
        files.set_lyrics_decoder(|bytes| lyrics_utf8(bytes, detect_lyrics_encoding(bytes)));
        files.set_import_hook(srv3_import_hook());

        let mut workspace = Workspace::new();
        let initial = files.create_new();
        workspace.add_with_id(initial, UNTITLED_TITLE, false);

        let mut recent = RecentFiles::new();
        let mut hidden_columns = 0;
        let mut grid_filter = GridFilterPreferences::default();
        let mut open_in_new_tab = false;

        if let Some(ref store) = settings {
            recent.set(store.list(ids::RECENT_SUBTITLES, MAIN_WINDOW));
            let opened = store.list(ids::RECENT_SUBTITLES_OPENED, MAIN_WINDOW);
            recent.set_opened_records(&opened);
            hidden_columns = store.integer(ids::GRID_HIDE_COLUMNS, MAIN_WINDOW);
            grid_filter = GridFilterPreferences {
                filter_by: u32::try_from(store.integer(ids::GRID_FILTER_BY, MAIN_WINDOW).max(0))
                    .unwrap_or(0),
                styles: store.list(ids::GRID_FILTER_STYLES, MAIN_WINDOW),
                inverted: store.boolean(ids::GRID_FILTER_INVERTED, MAIN_WINDOW),
                add_to_filter: store.boolean(ids::GRID_ADD_TO_FILTER, MAIN_WINDOW),
                after_load: store.boolean(ids::GRID_FILTER_AFTER_LOAD, MAIN_WINDOW),
                ignore_in_actions: store.boolean(ids::GRID_IGNORE_FILTERING, MAIN_WINDOW),
            };
            open_in_new_tab = store.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB, MAIN_WINDOW);
        }

        Self {
            workspace,
            files,
            recent,
            settings,
            hidden_columns,
            grid_filter,
            open_in_new_tab,
            import_paths: BTreeMap::new(),
            tab_videos: BTreeMap::new(),
            file_times: BTreeMap::new(),
            removed_noticed: BTreeSet::new(),
            encoding_suggestions: BTreeMap::new(),
            encoding_suggestion_changes: 0,
            recent_changes: 0,
            close_then: None,
            close_target: None,
            closing: Vec::new(),
            pending_open: None,
            pending_files: None,
            last_close_outcome: None,
        }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn files(&self) -> &DocumentFiles<BoundedFileReader, AtomicFilePort> {
        &self.files
    }

    pub fn target_id(&self) -> Option<DocumentId> {
        self.workspace.editing_target()
    }

    pub fn target_session(&self) -> Option<&DocumentSession> {
        let id = self.workspace.editing_target()?;
        self.files.session(id)
    }

    pub fn target_session_mut(&mut self) -> Option<&mut DocumentSession> {
        let id = self.workspace.editing_target()?;
        self.files.session_mut(id)
    }

    pub fn target_title(&self) -> Option<&str> {
        let id = self.workspace.editing_target()?;
        self.workspace.title(id)
    }

    pub fn target_untitled(&self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return true;
        };
        self.files
            .destination(id)
            .is_none_or(|dest| dest.0.is_empty())
    }

    pub fn tab_titles(&self) -> Vec<String> {
        self.workspace
            .tabs()
            .into_iter()
            .map(|id| self.workspace.title(id).unwrap_or_default().to_owned())
            .collect()
    }

    pub fn current_tab_index(&self) -> Option<usize> {
        let target = self.workspace.editing_target()?;
        self.workspace.tabs().iter().position(|&id| id == target)
    }

    pub fn recent_entries(&self) -> &[String] {
        self.recent.entries()
    }

    pub fn recent_change_count(&self) -> usize {
        self.recent_changes
    }

    pub fn encoding_suggestion_change_count(&self) -> usize {
        self.encoding_suggestion_changes
    }

    pub fn last_close_outcome(&self) -> Option<&CloseOutcome> {
        self.last_close_outcome.as_ref()
    }

    pub fn hidden_columns(&self) -> i64 {
        self.hidden_columns
    }

    /// Toggles column visibility bit `mask` and persists `grid.hideColumns` when backed by a store.
    pub fn toggle_column(&mut self, mask: i64) {
        self.hidden_columns ^= mask;
        self.persist_setting(
            ids::GRID_HIDE_COLUMNS,
            SettingValue::Int(self.hidden_columns),
        );
    }

    pub fn grid_filter(&self) -> &GridFilterPreferences {
        &self.grid_filter
    }

    /// Sets or clears bit `bit` in `grid.filterBy` and persists the preference.
    pub fn set_filter_by(&mut self, bit: u32, on: bool) {
        if on {
            self.grid_filter.filter_by |= bit;
        } else {
            self.grid_filter.filter_by &= !bit;
        }
        self.persist_setting(
            ids::GRID_FILTER_BY,
            SettingValue::Int(i64::from(self.grid_filter.filter_by)),
        );
    }

    /// Sets and persists `grid.filterAfterLoad`.
    pub fn set_filter_after_load(&mut self, on: bool) {
        self.grid_filter.after_load = on;
        self.persist_setting(ids::GRID_FILTER_AFTER_LOAD, SettingValue::Bool(on));
    }

    /// Sets and persists `grid.filterInverted`.
    pub fn set_filter_inverted(&mut self, on: bool) {
        self.grid_filter.inverted = on;
        self.persist_setting(ids::GRID_FILTER_INVERTED, SettingValue::Bool(on));
    }

    /// Sets and persists `grid.addToFilter`.
    pub fn set_add_to_filter(&mut self, on: bool) {
        self.grid_filter.add_to_filter = on;
        self.persist_setting(ids::GRID_ADD_TO_FILTER, SettingValue::Bool(on));
    }

    /// Returns whether the active editing target currently has any hidden lines.
    pub fn target_is_filtered(&self) -> bool {
        self.target_session().is_some_and(|session| {
            session
                .document()
                .lines()
                .any(|line| line.visibility == LineVisibility::Hidden)
        })
    }

    /// Opens a start-up path; returns `true` when `path` is a video for the caller to open, or opens it as subtitles and returns `false`.
    pub fn open_start_file(&mut self, path: &Path) -> bool {
        let path_str = path.to_string_lossy();
        if open_kind_of(&path_str, true, &[]) == OpenKind::Video {
            return true;
        }
        let _ = self.open_file(path);
        false
    }

    /// Opens `path`, replacing the current tab when it is an untouched untitled document, otherwise opening a new tab.
    pub fn open_file(&mut self, path: &Path) -> Result<DocumentId, OpenProblem> {
        let empty_tab = self.target_untouched_untitled();
        let abs = absolute_path(path);
        let staged = self
            .files
            .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
            .map_err(|failure| OpenProblem::from_stage_failure(path, &failure))?;
        let id = self
            .publish(staged, &abs, false)
            .ok_or_else(|| OpenProblem::CouldNotOpen {
                file_name: file_name_string(path),
                reason: OpenError::ReadFailed,
            })?;
        if empty_tab {
            self.replace_target(id);
        } else {
            self.workspace.set_editing_target(id);
        }
        Ok(id)
    }

    /// Stages opening `path` and returns any unsaved-work review rows without modifying open documents on failure.
    pub fn review_open(&mut self, path: &Path) -> ReviewOpenResult {
        self.review_open_here(path, false)
    }

    /// Like [`Self::review_open`], forcing replacement in the current tab when `here` is `true`.
    pub fn review_open_here(&mut self, path: &Path, here: bool) -> ReviewOpenResult {
        let abs = absolute_path(path);
        let staged = match self
            .files
            .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
        {
            Ok(staged) => staged,
            Err(failure) => {
                return ReviewOpenResult {
                    ok: false,
                    problem: Some(OpenProblem::from_stage_failure(path, &failure)),
                    rows: Vec::new(),
                    done: false,
                };
            }
        };
        if !here && self.open_in_new_tab && !self.target_untitled() {
            let opened = self.open_in_new_tab(staged, &abs).is_some();
            return ReviewOpenResult {
                ok: opened,
                problem: None,
                rows: Vec::new(),
                done: true,
            };
        }
        let rows = self.review_close(CloseThen::Open);
        self.pending_open = Some((staged, abs));
        ReviewOpenResult {
            ok: true,
            problem: None,
            rows,
            done: false,
        }
    }

    /// Reviews unsaved documents in scope for `then` and prepares a pending close transition.
    pub fn review_close(&mut self, then: CloseThen) -> Vec<UnsavedRow> {
        self.close_then = Some(then);
        self.closing.clear();
        if then != CloseThen::Open {
            self.pending_open = None;
        }
        if then != CloseThen::Files {
            self.pending_files = None;
        }
        self.close_target = self.workspace.editing_target();

        let scope: Vec<DocumentId> = match then {
            CloseThen::Quit | CloseThen::Session => self.workspace.documents(),
            CloseThen::All => self.workspace.all_tabs(),
            CloseThen::Close
            | CloseThen::New
            | CloseThen::Open
            | CloseThen::Files
            | CloseThen::Tab => self.workspace.editing_target().into_iter().collect(),
        };

        let mut rows = Vec::new();
        for id in scope {
            let Some(session) = self.files.session(id) else {
                continue;
            };
            if !session.is_dirty() {
                continue;
            }
            let title = self.workspace.title(id).unwrap_or_default().to_owned();
            let destination = self.files.destination(id);
            let untitled = destination.is_none_or(|d| d.0.is_empty());
            let folder = if untitled {
                PathBuf::new()
            } else {
                destination
                    .and_then(|d| Path::new(&d.0).parent().map(Path::to_path_buf))
                    .unwrap_or_default()
            };
            rows.push(UnsavedRow {
                id,
                title,
                untitled,
                folder,
            });
        }
        rows
    }

    /// Resolves a pending close review with per-document save/discard decisions.
    pub fn resolve_close(&mut self, choices: &[CloseChoice]) -> CloseOutcome {
        self.closing.clear();
        for choice in choices {
            let Some(session) = self.files.session(choice.id) else {
                continue;
            };
            let revision = session.revision();
            if choice.save {
                let save_as = choice
                    .path
                    .as_deref()
                    .map(|p| DestinationKey::new(absolute_path(p).to_string_lossy().into_owned()));
                let Ok(plan) = self.files.prepare_save(choice.id, save_as) else {
                    let outcome = CloseOutcome {
                        finished: false,
                        kept_titles: vec![
                            self.workspace
                                .title(choice.id)
                                .unwrap_or_default()
                                .to_owned(),
                        ],
                    };
                    self.closing.clear();
                    self.last_close_outcome = Some(outcome.clone());
                    return outcome;
                };
                if self.files.start_save(plan, false).is_err() {
                    let outcome = CloseOutcome {
                        finished: false,
                        kept_titles: vec![
                            self.workspace
                                .title(choice.id)
                                .unwrap_or_default()
                                .to_owned(),
                        ],
                    };
                    self.closing.clear();
                    self.last_close_outcome = Some(outcome.clone());
                    return outcome;
                }
                self.drain_writes();
            }
            self.closing.push(ClosingItem {
                document: choice.id,
                save: choice.save,
                revision,
            });
        }
        self.finish_close()
    }

    /// Completes the pending close or replacement action once all reviewed documents are clean or discarded.
    pub fn finish_close(&mut self) -> CloseOutcome {
        let mut kept_titles = Vec::new();
        for item in &self.closing {
            let Some(session) = self.files.session(item.document) else {
                continue;
            };
            let ok = if item.save {
                let status = self.files.last_save(item.document);
                status.is_some_and(|s| s.outcome == Some(WriteOutcome::Written))
                    && !session.is_dirty()
            } else {
                session.revision() == item.revision && session.draft_line().is_none()
            };
            if !ok {
                kept_titles.push(
                    self.workspace
                        .title(item.document)
                        .unwrap_or_default()
                        .to_owned(),
                );
            }
        }

        let then = self.close_then.take();
        let reviewed = self.close_target.take();
        self.closing.clear();

        if !kept_titles.is_empty() {
            self.close_then = then;
            self.close_target = reviewed;
            let outcome = CloseOutcome {
                finished: false,
                kept_titles,
            };
            self.last_close_outcome = Some(outcome.clone());
            return outcome;
        }

        let on_target = !matches!(
            then,
            Some(CloseThen::Quit | CloseThen::Session | CloseThen::Tab | CloseThen::All)
        );
        if on_target
            && let Some(reviewed_id) = reviewed
            && self.workspace.editing_target() != Some(reviewed_id)
            && !self.workspace.set_editing_target(reviewed_id)
        {
            self.close_then = then;
            self.cancel_close();
            let outcome = CloseOutcome {
                finished: true,
                kept_titles: Vec::new(),
            };
            self.last_close_outcome = Some(outcome.clone());
            return outcome;
        }

        match then {
            Some(CloseThen::New) => {
                let id = self.files.create_new();
                self.workspace.add_with_id(id, UNTITLED_TITLE, false);
                self.replace_target(id);
            }
            Some(CloseThen::Open) => {
                if let Some((staged, path)) = self.pending_open.take() {
                    if let Some(id) = self.publish(staged, &path, false) {
                        self.replace_target(id);
                    } else {
                        self.close_editing_target();
                    }
                } else {
                    self.close_editing_target();
                }
            }
            Some(CloseThen::Files) => {
                if let Some(files) = self.pending_files.take() {
                    self.apply_files(files);
                }
            }
            Some(CloseThen::Close) => {
                self.close_editing_target();
            }
            _ => {}
        }

        let outcome = CloseOutcome {
            finished: true,
            kept_titles: Vec::new(),
        };
        self.last_close_outcome = Some(outcome.clone());
        outcome
    }

    /// Cancels any pending close, replacement, or multi-file drop review.
    pub fn cancel_close(&mut self) {
        self.closing.clear();
        self.close_then = None;
        self.close_target = None;
        self.pending_open = None;
        self.pending_files = None;
    }

    /// Saves the active editing target to `path`, updating recent files and recorded mtime.
    pub fn save_as(&mut self, path: &Path) -> bool {
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        let abs = absolute_path(path);
        let dest = DestinationKey::new(abs.to_string_lossy().into_owned());
        let Ok(plan) = self.files.prepare_save(target, Some(dest)) else {
            return false;
        };
        let overwrite = self
            .files
            .destination(target)
            .is_some_and(|d| d.0 == abs.to_string_lossy());
        if self.files.start_save(plan, overwrite).is_err() {
            return false;
        }
        self.drain_writes();
        let saved = self
            .files
            .last_save(target)
            .and_then(|s| s.outcome)
            .is_some_and(WriteOutcome::published);
        if saved {
            self.import_paths.remove(&target);
            self.workspace.set_title(target, file_name_string(&abs));
            self.record_file_time(target);
            self.remember_recent(&abs, false);
        }
        saved
    }

    /// Returns default Save dialog values (folder, stem path without extension, extension) for the active target.
    pub fn save_dialog_values(&self) -> Option<SaveDialogValues> {
        let target = self.workspace.editing_target()?;
        let session = self.files.session(target)?;
        let path = self
            .files
            .destination(target)
            .filter(|d| !d.0.is_empty())
            .map(|d| PathBuf::from(&d.0))
            .or_else(|| self.import_paths.get(&target).cloned());
        let extension = extension_for_format(session.document().parts().format).to_owned();
        let (folder, file) = match path {
            Some(p) => {
                let parent = p.parent().map(Path::to_path_buf);
                let stem = complete_base_name(&p);
                let stem_path = parent.as_ref().map(|dir| dir.join(&stem));
                (parent, stem_path)
            }
            None => (None, None),
        };
        Some(SaveDialogValues {
            folder,
            file,
            extension,
        })
    }

    /// Returns existing recent subtitle entries numbered `1 <name>`, `2 <name>`, ...
    pub fn recent_subtitles(&self) -> Vec<RecentSubtitleRow> {
        let mut rows = Vec::new();
        let mut n = 0usize;
        for entry in self.recent.entries() {
            if recent_path_missing(entry) {
                continue;
            }
            n += 1;
            let path = PathBuf::from(entry);
            let label = format!("{n} {}", file_name_string(&path));
            rows.push(RecentSubtitleRow { path, label });
        }
        rows
    }

    /// Prunes missing local entries from the persisted recent list.
    pub fn remove_missing_recent(&mut self) -> bool {
        if self.recent.prune(recent_path_missing) {
            self.store_recent();
            true
        } else {
            false
        }
    }

    /// Checks whether the active target's backing file was modified or removed on disk since last observed.
    pub fn external_change(&mut self) -> Option<ExternalChange> {
        let target = self.workspace.editing_target()?;
        let path_str = self
            .files
            .destination(target)
            .filter(|d| !d.0.is_empty())?
            .0
            .clone();
        let path = Path::new(&path_str);
        match fs::symlink_metadata(path) {
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if !self.removed_noticed.insert(target) {
                    return None;
                }
                if let Some(session) = self.files.session_mut(target) {
                    session.mark_unsaved();
                }
                Some(ExternalChange::Removed)
            }
            Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {
                self.removed_noticed.remove(&target);
                let now = meta.modified().ok()?;
                if let Some(&known) = self.file_times.get(&target)
                    && now <= known
                {
                    return None;
                }
                let was_known = self.file_times.insert(target, now).is_some();
                was_known.then_some(ExternalChange::Modified)
            }
            _ => None,
        }
    }

    /// Reloads the active target from its backing file, keeping the existing document untouched on failure.
    pub fn reload_target(&mut self) -> bool {
        self.reload_target_with(None)
    }

    /// Returns whether the active target has a backing file that can be reopened with another encoding.
    pub fn can_reopen_with_encoding(&self) -> bool {
        self.workspace
            .editing_target()
            .and_then(|id| self.files.destination(id))
            .is_some_and(|dest| !dest.0.is_empty())
    }

    /// Returns the display label of a suggested legacy encoding for the active target, if any.
    pub fn encoding_suggestion(&mut self) -> Option<String> {
        let target = self.workspace.editing_target()?;
        if !self.encoding_suggestions.contains_key(&target) {
            let suggestion = self
                .files
                .destination(target)
                .filter(|d| !d.0.is_empty())
                .and_then(|_| self.files.session(target))
                .and_then(|session| suggested_encoding(&session.document().parts().source));
            self.encoding_suggestions.insert(target, suggestion);
        }
        self.encoding_suggestions
            .get(&target)
            .and_then(|opt| opt.as_deref())
            .map(encoding_label)
    }

    /// Dismisses the encoding suggestion banner for the active target.
    pub fn dismiss_encoding_suggestion(&mut self) {
        if let Some(target) = self.workspace.editing_target() {
            self.encoding_suggestions.insert(target, None);
            self.encoding_suggestion_changes += 1;
        }
    }

    /// Lists all 17 reopen encodings, placing any suggested encoding first.
    pub fn reopen_encodings(&mut self) -> Vec<EncodingRow> {
        let _ = self.encoding_suggestion();
        let suggested = self
            .workspace
            .editing_target()
            .and_then(|id| self.encoding_suggestions.get(&id))
            .and_then(|opt| opt.as_deref())
            .map(str::to_owned);

        let mut rows = Vec::with_capacity(reopen_encodings().len());
        if let Some(ref name) = suggested {
            rows.push(EncodingRow {
                name: name.clone(),
                label: encoding_label(name),
            });
        }
        for enc in reopen_encodings() {
            if suggested.as_deref() != Some(enc.name) {
                rows.push(EncodingRow {
                    name: enc.name.to_owned(),
                    label: encoding_label(enc.name),
                });
            }
        }
        rows
    }

    /// Reopens the active target by decoding its file bytes using `encoding_name` into UTF-8.
    pub fn reopen_with_encoding(&mut self, encoding_name: &str) -> bool {
        let decoder = |bytes: &[u8]| utf8_from(bytes, encoding_name);
        self.reload_target_with(Some(&decoder))
    }

    /// Handles files or URLs dropped onto the workspace following legacy single/multi-file rules.
    pub fn open_dropped(&mut self, inputs: &[DroppedInput]) -> DropResult {
        let local: Vec<PathBuf> = inputs
            .iter()
            .filter_map(|input| match input {
                DroppedInput::LocalFile(path) => Some(path.clone()),
                DroppedInput::RemoteUrl(_) => None,
            })
            .collect();
        let files = sort_paths(local);
        if files.is_empty() {
            return DropResult::none();
        }
        if files.len() == 1 {
            let file = &files[0];
            let path_str = file.to_string_lossy();
            return match open_kind_of(&path_str, true, &[]) {
                OpenKind::Subtitles => DropResult {
                    kind: DropKind::Subtitles,
                    path: Some(file.clone()),
                    rows: Vec::new(),
                },
                OpenKind::Video => DropResult {
                    kind: DropKind::Video,
                    path: Some(file.clone()),
                    rows: Vec::new(),
                },
                OpenKind::Session => DropResult {
                    kind: DropKind::Session,
                    path: Some(file.clone()),
                    rows: Vec::new(),
                },
                OpenKind::Script | OpenKind::Keyframes | OpenKind::Folder | OpenKind::Refused => {
                    DropResult::none()
                }
            };
        }

        let mut pending = self.stage_files(&files);
        let target = self.workspace.editing_target();
        pending.reuse_first = target.is_some()
            && self.target_untitled()
            && target.is_none_or(|id| !self.tab_videos.contains_key(&id));
        let target_dirty = target
            .and_then(|id| self.files.session(id))
            .is_some_and(DocumentSession::is_dirty);
        if pending.count > 0 && pending.reuse_first && target_dirty {
            let rows = self.review_close(CloseThen::Files);
            self.pending_files = Some(pending);
            return DropResult {
                kind: DropKind::Files,
                path: None,
                rows,
            };
        }
        self.apply_files(pending);
        DropResult {
            kind: DropKind::Files,
            path: None,
            rows: Vec::new(),
        }
    }

    /// Handles forwarded command-line or secondary-instance paths.
    pub fn open_forwarded(&mut self, paths: &[PathBuf]) -> DropResult {
        let files: Vec<PathBuf> = sort_paths(paths.to_vec())
            .into_iter()
            .filter(|p| open_kind_of(&p.to_string_lossy(), false, &[]) != OpenKind::Folder)
            .collect();
        if files.is_empty() {
            return DropResult::none();
        }
        let untouched = self.target_untouched();
        if files.len() == 1 {
            let file = &files[0];
            let path_str = file.to_string_lossy();
            return match open_kind_of(&path_str, true, &[]) {
                OpenKind::Subtitles => {
                    if untouched {
                        let _ = self.open_file(file);
                    } else {
                        let abs = absolute_path(file);
                        if let Ok(staged) = self
                            .files
                            .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
                        {
                            let _ = self.open_in_new_tab(staged, &abs);
                        }
                    }
                    DropResult::none()
                }
                OpenKind::Session => DropResult {
                    kind: DropKind::Session,
                    path: Some(file.clone()),
                    rows: Vec::new(),
                },
                OpenKind::Video => {
                    if !untouched {
                        let id = self.files.create_new();
                        self.workspace.add_with_id(id, UNTITLED_TITLE, false);
                        self.workspace.set_editing_target(id);
                    }
                    DropResult {
                        kind: DropKind::Video,
                        path: Some(file.clone()),
                        rows: Vec::new(),
                    }
                }
                _ => self.open_dropped(&[DroppedInput::LocalFile(file.clone())]),
            };
        }

        let mut pending = self.stage_files(&files);
        pending.reuse_first = untouched;
        self.apply_files(pending);
        DropResult {
            kind: DropKind::Files,
            path: None,
            rows: Vec::new(),
        }
    }

    fn reload_target_with(&mut self, to_utf8: Option<Utf8Decoder<'_>>) -> bool {
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        let Ok(staged) = self.files.stage_reload(target, to_utf8) else {
            return false;
        };
        if self.files.activate(staged).is_err() {
            return false;
        }
        self.encoding_suggestions.remove(&target);
        if let Some(session) = self.files.session_mut(target) {
            select_legacy_active_line(session);
        }
        self.record_file_time(target);
        true
    }

    fn publish(
        &mut self,
        staged: DocumentStagedOpen,
        path: &Path,
        as_reference: bool,
    ) -> Option<DocumentId> {
        let imported = staged.imported;
        let id = self.files.activate(staged).ok()?;
        if let Some(session) = self.files.session_mut(id) {
            if session.selection().active.is_none() {
                select_legacy_active_line(session);
            }
            if !as_reference
                && session.document().parts().format == SubtitleFormat::Ass
                && self.grid_filter.after_load
                && self.grid_filter.filter_by != 0
                && self.grid_filter.filter_by != grid_filter_by::SELECTIONS
            {
                apply_after_load_filter(session, &self.grid_filter);
            }
        }
        let title = if imported {
            let save_as = path.with_file_name(format!("{}.ass", complete_base_name(path)));
            let title = file_name_string(&save_as);
            self.import_paths.insert(id, save_as);
            title
        } else {
            file_name_string(path)
        };
        self.workspace.add_with_id(id, title, as_reference);
        self.record_file_time(id);
        if !as_reference {
            self.remember_recent(path, true);
        }
        Some(id)
    }

    fn open_in_new_tab(&mut self, staged: DocumentStagedOpen, path: &Path) -> Option<DocumentId> {
        let id = self.publish(staged, path, false)?;
        self.workspace.set_editing_target(id);
        Some(id)
    }

    fn replace_target(&mut self, replacement: DocumentId) {
        if let Some(old) = self.workspace.editing_target()
            && old != replacement
        {
            self.files.close(old);
            self.workspace.replace(old, replacement);
            self.forget_tab_metadata(old);
        }
        self.workspace.set_editing_target(replacement);
    }

    fn close_editing_target(&mut self) {
        if let Some(target) = self.workspace.editing_target() {
            self.files.close(target);
            self.workspace.remove(target);
            self.forget_tab_metadata(target);
        }
    }

    fn forget_tab_metadata(&mut self, id: DocumentId) {
        self.import_paths.remove(&id);
        self.tab_videos.remove(&id);
        self.file_times.remove(&id);
        self.removed_noticed.remove(&id);
        self.encoding_suggestions.remove(&id);
    }

    fn target_untouched_untitled(&self) -> bool {
        let Some(session) = self.target_session() else {
            return false;
        };
        self.target_untitled() && !session.is_dirty() && session.history_size() == 1
    }

    fn target_untouched(&self) -> bool {
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        self.target_untouched_untitled() && !self.tab_videos.contains_key(&target)
    }

    fn stage_files(&self, files: &[PathBuf]) -> PendingFiles {
        let mut subtitle_paths = Vec::new();
        let mut videos = Vec::new();
        for file in files {
            match open_kind_of(&file.to_string_lossy(), false, &[]) {
                OpenKind::Subtitles => subtitle_paths.push(file.clone()),
                OpenKind::Video | OpenKind::Keyframes => videos.push(file.clone()),
                OpenKind::Script | OpenKind::Session | OpenKind::Folder | OpenKind::Refused => {}
            }
        }
        let mut subtitles = Vec::new();
        let mut failed_at = None;
        for (i, path) in subtitle_paths.iter().enumerate() {
            let abs = absolute_path(path);
            match self
                .files
                .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
            {
                Ok(staged) => subtitles.push(staged),
                Err(_) => {
                    failed_at = Some(i);
                    break;
                }
            }
        }
        let count = failed_at.unwrap_or_else(|| subtitle_paths.len().max(videos.len()));
        PendingFiles {
            subtitle_paths,
            subtitles,
            videos,
            count,
            reuse_first: false,
        }
    }

    fn apply_files(&mut self, mut files: PendingFiles) {
        let original = self.workspace.editing_target();
        let mut last = None;
        let subtitles_len = files.subtitles.len();
        let mut staged_iter = files.subtitles.drain(..);
        for i in 0..files.count {
            let id = if i < subtitles_len {
                let Some(staged) = staged_iter.next() else {
                    break;
                };
                let abs = absolute_path(&files.subtitle_paths[i]);
                let Some(id) = self.publish(staged, &abs, false) else {
                    break;
                };
                id
            } else {
                let id = self.files.create_new();
                self.workspace.add_with_id(id, UNTITLED_TITLE, false);
                id
            };
            if i == 0
                && files.reuse_first
                && let Some(orig) = original
                && orig != id
            {
                self.files.close(orig);
                self.workspace.replace(orig, id);
                self.forget_tab_metadata(orig);
            }
            if let Some(video) = files.videos.get(i) {
                self.tab_videos.insert(id, video.clone());
            }
            last = Some(id);
        }
        if let Some(id) = last {
            self.workspace.set_editing_target(id);
        }
    }

    fn drain_writes(&mut self) {
        let completions = self.files.port_mut().take_completions();
        for (permit, outcome) in completions {
            self.files.complete_write(permit, outcome);
        }
    }

    fn record_file_time(&mut self, id: DocumentId) {
        let Some(dest) = self.files.destination(id).filter(|d| !d.0.is_empty()) else {
            return;
        };
        if let Ok(meta) = fs::symlink_metadata(&dest.0)
            && !meta.file_type().is_symlink()
            && meta.is_file()
            && let Ok(modified) = meta.modified()
        {
            self.file_times.insert(id, modified);
        }
        self.removed_noticed.remove(&id);
    }

    fn remember_recent(&mut self, path: &Path, opened: bool) {
        let entry = path.to_string_lossy().into_owned();
        let kept = (!opened).then(|| self.recent.opened(&entry)).flatten();
        let ms = kept.unwrap_or_else(now_epoch_ms);
        self.recent.add(entry, Some(ms));
        self.store_recent();
    }

    fn store_recent(&mut self) {
        let entries = self.recent.entries().to_vec();
        let records = self.recent.opened_records();
        if let Some(ref mut store) = self.settings {
            let _ = store.set(ids::RECENT_SUBTITLES, SettingValue::List(entries));
            let _ = store.set(ids::RECENT_SUBTITLES_OPENED, SettingValue::List(records));
            let _ = store.flush();
        }
        self.recent_changes += 1;
    }

    fn persist_setting(&mut self, id: &str, value: SettingValue) {
        if let Some(ref mut store) = self.settings {
            let _ = store.set(id, value);
            let _ = store.flush();
        }
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn recent_path_missing(path: &str) -> bool {
    is_missing_local_file(path, |p| Path::new(p).exists(), |_| false)
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn file_name_string(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn complete_base_name(path: &Path) -> String {
    let name = file_name_string(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[..dot].to_owned(),
        _ => name,
    }
}

fn extension_for_format(format: SubtitleFormat) -> &'static str {
    match format {
        SubtitleFormat::Ass => "ass",
        SubtitleFormat::Srt => "srt",
        SubtitleFormat::PlainText
        | SubtitleFormat::TmPlayer
        | SubtitleFormat::MicroDvd
        | SubtitleFormat::Mpl2 => "txt",
    }
}

fn sort_paths(mut files: Vec<PathBuf>) -> Vec<PathBuf> {
    files.sort_by(|a, b| {
        let sa = a.to_string_lossy();
        let sb = b.to_string_lossy();
        sa.to_lowercase()
            .cmp(&sb.to_lowercase())
            .then_with(|| sa.cmp(&sb))
    });
    files
}

fn select_legacy_active_line(session: &mut DocumentSession) {
    let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    if lines.is_empty() {
        return;
    }
    let mut active = 0usize;
    if session.document().parts().format == SubtitleFormat::Ass
        && let Some(row) = saved_view(session.document()).active_line
        && row > 0
        && let Ok(idx) = usize::try_from(row)
        && idx < lines.len()
    {
        active = idx;
    }
    session.set_selection(Selection::single(lines[active]));
}

fn doc_style_names(doc: &SubtitleDocument) -> Vec<Vec<u8>> {
    let mut names = Vec::new();
    for section in doc.parts().sections.iter() {
        for record in section.records.iter() {
            if let Record::Style(style) = record {
                names.push(style.name.clone());
            }
        }
    }
    names
}

fn apply_after_load_filter(session: &mut DocumentSession, prefs: &GridFilterPreferences) {
    let mut filter_by = prefs.filter_by & !grid_filter_by::SELECTIONS;
    let mut styles: Vec<Vec<u8>> = Vec::new();
    if filter_by & grid_filter_by::STYLES != 0 {
        let existing = doc_style_names(session.document());
        for style in &prefs.styles {
            let bytes = style.as_bytes();
            if existing.iter().any(|s| s.as_slice() == bytes) {
                styles.push(bytes.to_vec());
            }
        }
        if styles.is_empty() {
            if filter_by == grid_filter_by::STYLES {
                return;
            }
            filter_by ^= grid_filter_by::STYLES;
        }
    }

    let hides = |line: &Line| -> bool {
        let mut result = filter_by;
        if filter_by & grid_filter_by::STYLES != 0 {
            if styles.iter().any(|s| s == &line.style) {
                return true;
            }
            result ^= grid_filter_by::STYLES;
        }
        if filter_by & grid_filter_by::COMMENTS != 0 && !line.comment {
            result ^= grid_filter_by::COMMENTS;
        }
        if filter_by & grid_filter_by::UNCONFIRMED != 0 && line.unconfirmed {
            result ^= grid_filter_by::UNCONFIRMED;
            if filter_by & grid_filter_by::UNTRANSLATED != 0 {
                result ^= grid_filter_by::UNTRANSLATED;
            }
        }
        if filter_by & grid_filter_by::UNTRANSLATED != 0 && line.translation.is_empty() {
            result ^= grid_filter_by::UNTRANSLATED;
            if filter_by & grid_filter_by::UNCONFIRMED != 0 {
                result ^= grid_filter_by::UNCONFIRMED;
            }
        }
        result != 0
    };

    let mut changes: Vec<(LineId, LineVisibility)> = Vec::new();
    for line in session.document().lines() {
        let hide = hides(line);
        let target_vis = if hide != prefs.inverted {
            LineVisibility::Hidden
        } else if !prefs.add_to_filter {
            LineVisibility::Visible
        } else {
            line.visibility
        };
        if target_vis != line.visibility {
            changes.push((line.id, target_vis));
        }
    }
    if changes.is_empty() {
        return;
    }

    let touches: BTreeSet<LineId> = changes.iter().map(|&(id, _)| id).collect();
    let _ = session.run(Command::new(
        b"Filtering",
        session.revision(),
        touches,
        true,
        |doc| {
            for &(id, vis) in &changes {
                let Some(mut line) = doc.line(id).cloned() else {
                    return false;
                };
                let inner = line.make_mut();
                inner.visibility = vis;
                inner.edited = true;
                line.refresh_meta();
                if !doc.replace_line(line) {
                    return false;
                }
            }
            true
        },
    ));

    let mut selection = session.selection().clone();
    if let Some(active) = selection.active {
        let lines: Vec<(LineId, LineVisibility)> = session
            .document()
            .lines()
            .map(|l| (l.id, l.visibility))
            .collect();
        if let Some(row) = lines.iter().position(|&(id, _)| id == active)
            && lines[row].1 == LineVisibility::Hidden
        {
            let n = lines.len();
            'search: for dist in 1..n {
                if let Some(&(id, vis)) = row.checked_add(dist).and_then(|i| lines.get(i))
                    && vis != LineVisibility::Hidden
                {
                    selection.active = Some(id);
                    break 'search;
                }
                if let Some(&(id, vis)) = row.checked_sub(dist).and_then(|i| lines.get(i))
                    && vis != LineVisibility::Hidden
                {
                    selection.active = Some(id);
                    break 'search;
                }
            }
            session.set_selection(selection);
        }
    }
}
