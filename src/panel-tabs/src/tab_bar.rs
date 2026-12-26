use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::{
    Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, Keystroke,
    ParentElement, Render, SharedString, Styled, Subscription, Window, div,
};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{
    BackgroundLoadOptions, Command, DocumentId, DocumentSession, LoadCompletion, LoadError,
    ReloadTarget, SharedLine, WakeFn,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{MemoryStorage, Settings, ids};
use hikari_shell::{
    HotkeyWindow, I18nHandle, Keymap, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    ShowFocusedContextMenu, colour_to_rgba, parse_accel,
};
use hikari_subtitle::Document;
use hikari_task_pool::TaskPool;
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_workspace::{
    BackgroundOpenCoordinator, LegacyAutosaveFile, OpenEntryPoint, OpenJobId, OpenToastState,
    RecentFiles, Session, SessionBatchId, SessionBatchStatus, SessionTab, TIMECODES_FILE_KEY,
    TabMediaPaths, Workspace, find_same_named_file, is_video_extension, list_legacy_autosaves,
    parse_session, resolve_media_associations, write_legacy_session,
};
use serde::{Deserialize, Serialize};

use crate::association_offer::AssociationOfferBarController;
use crate::background_open_ui::BackgroundOpenOutcome;

const MAX_TAB_FILE_BYTES: u64 = 16 * 1024 * 1024;
const DEFAULT_VIDEO_FRAMES: usize = 240;

pub(crate) fn read_bounded_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() as u64 <= limit).then_some(buf)
}

fn read_bounded_string(path: &Path, limit: u64) -> Option<String> {
    let bytes = read_bounded_bytes(path, limit)?;
    String::from_utf8(bytes).ok()
}

/// Formats `path` with platform-native path separators.
pub fn to_native_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        raw.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        raw.replace('\\', "/")
    }
}

fn relative_slash_path(from_dir: &Path, target: &Path) -> String {
    let from_comps: Vec<_> = from_dir.components().collect();
    let target_comps: Vec<_> = target.components().collect();
    let mut common = 0usize;
    while common < from_comps.len()
        && common < target_comps.len()
        && from_comps[common] == target_comps[common]
    {
        common += 1;
    }
    if common == 0 {
        return target.to_string_lossy().replace('\\', "/");
    }
    let mut parts = Vec::new();
    for _ in common..from_comps.len() {
        parts.push("..".to_owned());
    }
    for comp in &target_comps[common..] {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    parts.join("/")
}

/// Filters legacy autosave files by whitespace-separated case-insensitive words against filename or path.
pub fn filter_legacy_autosaves(
    files: &[LegacyAutosaveFile],
    query: &str,
    match_all_words: bool,
) -> Vec<LegacyAutosaveFile> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| w.to_ascii_lowercase())
        .collect();
    if words.is_empty() {
        return files.to_vec();
    }
    files
        .iter()
        .filter(|entry| {
            let mut hay = entry.name.to_ascii_lowercase();
            for v in &entry.versions {
                hay.push(' ');
                hay.push_str(&v.file.to_string_lossy().to_ascii_lowercase());
            }
            if match_all_words {
                words.iter().all(|w| hay.contains(w))
            } else {
                words.iter().any(|w| hay.contains(w))
            }
        })
        .cloned()
        .collect()
}

/// One folder/path target associated with a document tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabFolderEntry {
    pub kind: String,
    pub path: String,
}

/// One visible entry inside a tab bar context menu or submenu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMenuEntry {
    pub id: String,
    pub label: String,
    pub separator: bool,
    pub enabled: bool,
    pub checked: bool,
    pub children: Vec<TabMenuEntry>,
}

impl TabMenuEntry {
    fn action(id: impl Into<String>, label: impl Into<String>, enabled: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            separator: false,
            enabled,
            checked: false,
            children: Vec::new(),
        }
    }

    fn submenu(
        id: impl Into<String>,
        label: impl Into<String>,
        children: Vec<TabMenuEntry>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            separator: false,
            enabled: !children.is_empty(),
            checked: false,
            children,
        }
    }

    fn separator() -> Self {
        Self {
            id: "|".to_owned(),
            label: String::new(),
            separator: true,
            enabled: false,
            checked: false,
            children: Vec::new(),
        }
    }
}

/// Open tab context menu snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMenuSnapshot {
    pub tab_index: Option<usize>,
    pub items: Vec<TabMenuEntry>,
    pub folders: Vec<TabFolderEntry>,
}

impl TabMenuSnapshot {
    pub fn top_ids(&self) -> Vec<&str> {
        self.items.iter().map(|i| i.id.as_str()).collect()
    }

    pub fn find(&self, id: &str) -> Option<&TabMenuEntry> {
        for item in &self.items {
            if item.id == id {
                return Some(item);
            }
            for child in &item.children {
                if child.id == id {
                    return Some(child);
                }
            }
        }
        None
    }
}

/// One dirty document row awaiting user decision in the unsaved-changes review dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloseReviewRow {
    pub id: DocumentId,
    pub title: String,
}

/// Active unsaved-changes review dialog state.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CloseReviewState {
    pub opened: bool,
    pub rows: Vec<CloseReviewRow>,
}

/// Confirmation prompt shown before closing all tabs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CloseAllPromptState {
    pub visible: bool,
    pub title: String,
}

/// Active Save As dialog state for dirty untitled tabs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SaveAsDialogState {
    pub visible: bool,
    pub document: Option<DocumentId>,
    pub queue: Vec<DocumentId>,
}

/// Prompt shown when opening a video that has a same-named subtitle file beside it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SubtitlesFromVideoPrompt {
    pub visible: bool,
    pub video_path: PathBuf,
    pub subtitles_path: PathBuf,
    pub text: String,
}

/// Video details metadata exposed for timecodes inspection.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VideoDetailsState {
    pub visible: bool,
    pub frame_rate_name: String,
    pub frame_times_visible: bool,
    pub frame_times_text: String,
}

/// Legacy autosaves recovery dialog state.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AutosaveDialogState {
    pub visible: bool,
    pub search: String,
    pub all_files: Vec<LegacyAutosaveFile>,
    pub filtered: Vec<LegacyAutosaveFile>,
    pub selected_version: BTreeMap<usize, usize>,
}

impl AutosaveDialogState {
    pub fn set_search(&mut self, query: impl Into<String>) {
        self.search = query.into();
        self.filtered = filter_legacy_autosaves(&self.all_files, &self.search, true);
    }

    pub fn can_delete(&self, _row: usize) -> bool {
        false
    }
}

/// Result returned when dropping files onto the tab workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DroppedOpenResult {
    pub kind: String,
    pub rows: Vec<CloseReviewRow>,
}

/// Keyboard input dispatched when focus is on the tab bar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabBarFocusKey {
    Left,
    Right,
    Menu,
}

#[derive(Clone, Debug)]
enum PendingCloseAction {
    None,
    CloseTargets(Vec<DocumentId>),
    CloseAll,
    ReplaceTarget {
        target: DocumentId,
        replacement: PathBuf,
        attached_video: Option<PathBuf>,
        extra_subtitles: Vec<PathBuf>,
    },
    LoadSession(Session),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct LastSessionJson {
    closed: bool,
    tabs: Vec<LastSessionTabJson>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct LastSessionTabJson {
    subtitles: String,
    video: String,
    audio: String,
    keyframes: String,
}

struct TabEntry {
    id: DocumentId,
    session: DocumentSession,
    path: Option<PathBuf>,
    title: String,
    untitled: bool,
    loading: Option<OpenJobId>,
    is_placeholder: bool,
    media: TabMediaPaths,
    timecodes_loaded: bool,
    timecodes_touched: bool,
    video_frame_count: usize,
    offer_dismissed: bool,
}

fn is_subtitle_ext(ext: &str) -> bool {
    matches!(ext, "hss" | "ass" | "ssa" | "srt" | "txt" | "sub" | "lrc")
}

fn parse_timecodes_v2_count(text: &str) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count()
}

fn lrc_to_ass_bytes(lrc: &str) -> Vec<u8> {
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for line in lrc.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{trimmed}\n"
        ));
    }
    out.into_bytes()
}

fn format_short_timecodes_log(i18n: &I18n, tc_frames: usize, video_frames: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", tc_frames as i64);
    args.set("arg2", video_frames as i64);
    i18n.format("video-the-timecodes-file-ends-before", &args)
}

/// Controller for the document tab bar, tab context menus, drag reordering, close review,
/// recent files, file drops, associated-media offers, tab shortcut registry, and legacy autosaves.
pub struct TabWorkspaceController {
    workspace: Workspace,
    tabs: BTreeMap<DocumentId, TabEntry>,
    settings: Settings<MemoryStorage>,
    keymap: Keymap,
    i18n: I18n,
    home_dir: PathBuf,
    legacy_subs_dirs: Vec<PathBuf>,
    recent_files: RecentFiles,
    association_bar: AssociationOfferBarController,
    focused_tab: Option<usize>,
    open_menu: Option<TabMenuSnapshot>,
    dragging_tab: Option<usize>,
    close_all_prompt: CloseAllPromptState,
    close_review: CloseReviewState,
    pending_close: PendingCloseAction,
    close_finished_count: usize,
    save_as_dialog: SaveAsDialogState,
    subtitles_prompt: SubtitlesFromVideoPrompt,
    video_details: VideoDetailsState,
    autosaves_dialog: AutosaveDialogState,
    revealed_paths: Vec<String>,
    clipboard_text: Option<String>,
    log_entries: Vec<String>,
    home_visible: bool,
    suppress_next_video_offer: bool,
    background_opens: BackgroundOpenCoordinator,
    loading_media: BTreeMap<OpenJobId, TabMediaPaths>,
    loading_replaces: BTreeMap<OpenJobId, ReloadTarget>,
}

impl TabWorkspaceController {
    pub fn new(
        home_dir: impl Into<PathBuf>,
        settings: Settings<MemoryStorage>,
        i18n: I18n,
    ) -> Self {
        let home_dir = home_dir.into();
        let default_subs = home_dir.join("Subs");
        Self {
            workspace: Workspace::new(),
            tabs: BTreeMap::new(),
            settings,
            keymap: Keymap::with_defaults(),
            i18n,
            home_dir,
            legacy_subs_dirs: vec![default_subs],
            recent_files: RecentFiles::new(),
            association_bar: AssociationOfferBarController::new(I18n::bundled()),
            focused_tab: None,
            open_menu: None,
            dragging_tab: None,
            close_all_prompt: CloseAllPromptState::default(),
            close_review: CloseReviewState::default(),
            pending_close: PendingCloseAction::None,
            close_finished_count: 0,
            save_as_dialog: SaveAsDialogState::default(),
            subtitles_prompt: SubtitlesFromVideoPrompt::default(),
            video_details: VideoDetailsState::default(),
            autosaves_dialog: AutosaveDialogState::default(),
            revealed_paths: Vec::new(),
            clipboard_text: None,
            log_entries: Vec::new(),
            home_visible: true,
            suppress_next_video_offer: false,
            background_opens: BackgroundOpenCoordinator::new(),
            loading_media: BTreeMap::new(),
            loading_replaces: BTreeMap::new(),
        }
    }

    pub fn set_legacy_subs_dirs(&mut self, dirs: Vec<PathBuf>) {
        self.legacy_subs_dirs = dirs;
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

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    pub fn i18n(&self) -> &I18n {
        &self.i18n
    }

    pub fn association_bar(&self) -> &AssociationOfferBarController {
        &self.association_bar
    }

    pub fn association_bar_mut(&mut self) -> &mut AssociationOfferBarController {
        &mut self.association_bar
    }

    pub fn home_visible(&self) -> bool {
        self.home_visible
    }

    pub fn last_session_path(&self) -> PathBuf {
        self.home_dir.join("last-session.json")
    }

    pub fn revealed_paths(&self) -> &[String] {
        &self.revealed_paths
    }

    pub fn clipboard_text(&self) -> Option<&str> {
        self.clipboard_text.as_deref()
    }

    pub fn log_history(&self) -> String {
        self.log_entries.join("\n")
    }

    pub fn last_log_message(&self) -> Option<&str> {
        self.log_entries.last().map(String::as_str)
    }

    pub fn open_menu(&self) -> Option<&TabMenuSnapshot> {
        self.open_menu.as_ref()
    }

    pub fn close_tab_menu(&mut self) {
        self.open_menu = None;
    }

    pub fn close_all_prompt(&self) -> &CloseAllPromptState {
        &self.close_all_prompt
    }

    pub fn close_review(&self) -> &CloseReviewState {
        &self.close_review
    }

    pub fn close_finished_count(&self) -> usize {
        self.close_finished_count
    }

    pub fn save_as_dialog(&self) -> &SaveAsDialogState {
        &self.save_as_dialog
    }

    pub fn subtitles_prompt(&self) -> &SubtitlesFromVideoPrompt {
        &self.subtitles_prompt
    }

    pub fn video_details(&self) -> &VideoDetailsState {
        &self.video_details
    }

    pub fn autosaves_dialog(&self) -> &AutosaveDialogState {
        &self.autosaves_dialog
    }

    pub fn autosaves_dialog_mut(&mut self) -> &mut AutosaveDialogState {
        &mut self.autosaves_dialog
    }

    pub fn recent_files(&self) -> &RecentFiles {
        &self.recent_files
    }

    pub fn tab_ids(&self) -> Vec<DocumentId> {
        self.workspace.tabs_in(0)
    }

    pub fn titles(&self) -> Vec<String> {
        self.tab_ids()
            .into_iter()
            .filter_map(|id| self.tabs.get(&id).map(|t| t.title.clone()))
            .collect()
    }

    pub fn current_tab(&self) -> Option<usize> {
        let target = self.workspace.editing_target()?;
        self.tab_ids().iter().position(|&id| id == target)
    }

    pub fn tab_document(&self, index: usize) -> Option<DocumentId> {
        self.tab_ids().get(index).copied()
    }

    pub fn target_untitled(&self) -> bool {
        self.workspace
            .editing_target()
            .and_then(|id| self.tabs.get(&id))
            .is_some_and(|t| t.untitled)
    }

    pub fn is_tab_dirty(&self, index: usize) -> bool {
        self.tab_document(index)
            .and_then(|id| self.tabs.get(&id))
            .is_some_and(|t| t.loading.is_none() && t.session.is_dirty())
    }

    /// Returns whether tab `index` currently has a background load or reload in flight.
    pub fn is_tab_loading(&self, index: usize) -> bool {
        self.tab_document(index)
            .is_some_and(|id| self.is_document_loading(id))
    }

    /// Returns whether document `id` currently has a background load or reload in flight.
    pub fn is_document_loading(&self, id: DocumentId) -> bool {
        self.tabs.get(&id).is_some_and(|t| t.loading.is_some())
    }

    /// Returns whether Save is allowed for tab `index` (false while loading).
    pub fn can_save_tab(&self, index: usize) -> bool {
        self.tab_document(index)
            .and_then(|id| self.tabs.get(&id))
            .is_some_and(|t| t.loading.is_none())
    }

    /// Returns whether autosave and recovery snapshots are allowed for `id` (false while loading).
    pub fn can_autosave_document(&self, id: DocumentId) -> bool {
        self.tabs.get(&id).is_some_and(|t| t.loading.is_none())
    }

    /// Configures size limits, symlink policy, and format hooks for subsequent background opens.
    pub fn set_background_load_options(&mut self, options: BackgroundLoadOptions) {
        self.background_opens.set_load_options(options);
    }

    /// Starts opening `path` on `pool`, showing a loading placeholder tab immediately and deduplicating in-flight opens for the same path.
    pub fn start_open_file(
        &mut self,
        pool: &TaskPool,
        path: impl Into<PathBuf>,
        entry_point: OpenEntryPoint,
        wake: Option<WakeFn>,
        now: Instant,
    ) -> (OpenJobId, DocumentId) {
        let path = path.into();
        if let Some(existing_job) = self.background_opens.job_for_path(&path, None)
            && let Some(existing_tab) = self.background_opens.tab_for_job(existing_job)
            && self.tabs.contains_key(&existing_tab)
        {
            let _ = self.workspace.set_editing_target(existing_tab);
            self.focused_tab = self.current_tab();
            self.home_visible = false;
            return (existing_job, existing_tab);
        }

        let job = self
            .background_opens
            .start(pool, path.clone(), entry_point, None, wake, now);
        let tab_id = self.create_placeholder_tab(&path, job);
        self.background_opens.bind_tab(job, tab_id);
        (job, tab_id)
    }

    /// Starts an in-place background reload for an existing loaded document without spawning a duplicate placeholder tab.
    pub fn start_reload_file(
        &mut self,
        pool: &TaskPool,
        id: DocumentId,
        wake: Option<WakeFn>,
        now: Instant,
    ) -> Option<OpenJobId> {
        let (path, target) = {
            let entry = self.tabs.get(&id)?;
            if entry.is_placeholder {
                return None;
            }
            let path = entry.path.clone()?;
            let target = ReloadTarget {
                document: id,
                expected_generation: entry.session.generations().document,
                expected_revision: entry.session.revision(),
            };
            (path, target)
        };
        let job = self.background_opens.start(
            pool,
            path,
            OpenEntryPoint::ChangedOnDiskReload,
            Some(target),
            wake,
            now,
        );
        self.background_opens.bind_tab(job, id);
        if let Some(entry) = self.tabs.get_mut(&id) {
            entry.loading = Some(job);
        }
        self.loading_replaces.insert(job, target);
        Some(job)
    }

    /// Starts a coordinated multi-file session restore batch, creating loading placeholder tabs and staging media associations.
    pub fn start_session_batch(
        &mut self,
        pool: &TaskPool,
        tabs: &[SessionTab],
        wake: Option<WakeFn>,
        now: Instant,
    ) -> (SessionBatchId, Vec<(OpenJobId, DocumentId)>) {
        let mut entries: Vec<(PathBuf, TabMediaPaths)> = Vec::new();
        for stab in tabs {
            if stab.subtitles.is_empty() {
                continue;
            }
            entries.push((
                PathBuf::from(&stab.subtitles),
                TabMediaPaths {
                    video: stab.video.clone(),
                    audio: stab.audio.clone(),
                    keyframes: stab.keyframes.clone(),
                    timecodes: String::new(),
                },
            ));
        }
        let paths: Vec<PathBuf> = entries.iter().map(|(p, _)| p.clone()).collect();
        let (batch, jobs) = self
            .background_opens
            .start_session_batch(pool, paths, wake, now);

        let mut pairs = Vec::with_capacity(jobs.len());
        for ((path, media), job) in entries.into_iter().zip(jobs) {
            if let Some(existing_tab) = self.background_opens.tab_for_job(job)
                && self.tabs.contains_key(&existing_tab)
            {
                pairs.push((job, existing_tab));
                continue;
            }
            let tab_id = self.create_placeholder_tab(&path, job);
            self.background_opens.bind_tab(job, tab_id);
            if !media.video.is_empty() || !media.audio.is_empty() || !media.keyframes.is_empty() {
                self.loading_media.insert(job, media);
            }
            pairs.push((job, tab_id));
        }
        (batch, pairs)
    }

    fn create_placeholder_tab(&mut self, path: &Path, job: OpenJobId) -> DocumentId {
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.i18n.get("documents-untitled").into_owned());
        let mut session = DocumentSession::new_empty_ass();
        let cid = session.content_id();
        session.mark_saved(cid);

        let open_new = self.settings.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB);
        let id = if !open_new
            && let Some(cur_id) = self.workspace.editing_target()
            && self
                .tabs
                .get(&cur_id)
                .is_some_and(|t| t.untitled && t.loading.is_none() && !t.session.is_dirty())
        {
            self.workspace.set_title(cur_id, title.clone());
            cur_id
        } else {
            let id = self.workspace.add(title.clone());
            let _ = self.workspace.set_editing_target(id);
            id
        };
        self.tabs.insert(
            id,
            TabEntry {
                id,
                session,
                path: Some(path.to_path_buf()),
                title,
                untitled: false,
                loading: Some(job),
                is_placeholder: true,
                media: TabMediaPaths::default(),
                timecodes_loaded: false,
                timecodes_touched: false,
                video_frame_count: DEFAULT_VIDEO_FRAMES,
                offer_dismissed: false,
            },
        );
        self.home_visible = false;
        self.focused_tab = self.current_tab();
        id
    }

    /// Polls finished background loads and atomically publishes documents, clears reloads, or tears down cancelled/failed placeholders.
    pub fn poll_background_opens(&mut self) -> Vec<BackgroundOpenOutcome> {
        let completions = self.background_opens.poll_completions();
        let mut outcomes = Vec::with_capacity(completions.len());
        for (job, _entry_point, completion) in completions {
            let staged_media = self.loading_media.remove(&job);
            let replaces = self.loading_replaces.remove(&job);
            let bound_tab = self
                .tabs
                .values()
                .find(|t| t.loading == Some(job))
                .map(|t| t.id);

            match completion {
                LoadCompletion::Loaded(staged) => {
                    let Some(tab_id) = bound_tab else {
                        continue;
                    };
                    if let Some(target) = replaces {
                        let stale = self.tabs.get(&tab_id).is_none_or(|entry| {
                            entry.session.generations().document != target.expected_generation
                                || entry.session.revision() != target.expected_revision
                        });
                        if stale {
                            if let Some(entry) = self.tabs.get_mut(&tab_id) {
                                entry.loading = None;
                            }
                            self.log_entries.push(
                                self.i18n
                                    .get("documents-the-subtitles-changed-while-reloading")
                                    .into_owned(),
                            );
                            outcomes.push(BackgroundOpenOutcome::Failed {
                                job,
                                tab: Some(tab_id),
                                path: staged.path,
                                error: LoadError::StaleTarget,
                            });
                            continue;
                        }
                        let mut session = DocumentSession::from_loaded(staged.loaded);
                        let cid = session.content_id();
                        session.mark_saved(cid);
                        if let Some(entry) = self.tabs.get_mut(&tab_id) {
                            entry.session = session;
                            entry.loading = None;
                            entry.is_placeholder = false;
                        }
                        outcomes.push(BackgroundOpenOutcome::Loaded {
                            job,
                            tab: tab_id,
                            path: staged.path,
                            reloaded: true,
                        });
                        continue;
                    }

                    let mut session = DocumentSession::from_loaded(staged.loaded);
                    let cid = session.content_id();
                    session.mark_saved(cid);
                    let has_session_media = staged_media.is_some();
                    if let Some(entry) = self.tabs.get_mut(&tab_id) {
                        entry.session = session;
                        entry.path = Some(staged.path.clone());
                        entry.loading = None;
                        entry.is_placeholder = false;
                        if let Some(media) = staged_media {
                            entry.media = media;
                        }
                    }
                    self.recent_files
                        .add(staged.path.to_string_lossy().into_owned(), None);
                    self.write_last_session();
                    if !self.suppress_next_video_offer && !has_session_media {
                        self.present_offer_for(tab_id);
                    }
                    outcomes.push(BackgroundOpenOutcome::Loaded {
                        job,
                        tab: tab_id,
                        path: staged.path,
                        reloaded: false,
                    });
                }
                LoadCompletion::Cancelled { path } => {
                    self.finish_aborted_load(bound_tab, job);
                    outcomes.push(BackgroundOpenOutcome::Cancelled {
                        job,
                        tab: bound_tab,
                        path,
                    });
                }
                LoadCompletion::Failed { path, error } => {
                    self.finish_aborted_load(bound_tab, job);
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    let mut args = FluentArgs::new();
                    args.set("arg1", name);
                    self.log_entries.push(
                        self.i18n
                            .format("documents-could-not-open-nothing-was", &args),
                    );
                    outcomes.push(BackgroundOpenOutcome::Failed {
                        job,
                        tab: bound_tab,
                        path,
                        error,
                    });
                }
            }
        }
        outcomes
    }

    fn finish_aborted_load(&mut self, tab: Option<DocumentId>, job: OpenJobId) {
        let Some(tab_id) = tab else {
            return;
        };
        let is_placeholder = self
            .tabs
            .get(&tab_id)
            .is_some_and(|e| e.loading == Some(job) && e.is_placeholder);
        if is_placeholder {
            self.workspace.remove(tab_id);
            self.tabs.remove(&tab_id);
            if self.tab_ids().is_empty() {
                self.home_visible = true;
            }
            self.focused_tab = self.current_tab();
        } else if let Some(entry) = self.tabs.get_mut(&tab_id)
            && entry.loading == Some(job)
        {
            entry.loading = None;
        }
    }

    /// Requests cancellation of an in-flight background load or reload.
    pub fn cancel_background_open(&mut self, job: OpenJobId) -> bool {
        self.background_opens.cancel(job)
    }

    /// Cancels all in-flight background loads (e.g. on quit), tearing down loading placeholder tabs cleanly.
    pub fn cancel_all_background_opens(&mut self) {
        self.background_opens.cancel_all();
        self.loading_media.clear();
        self.loading_replaces.clear();
        let placeholders: Vec<DocumentId> = self
            .tabs
            .values()
            .filter(|t| t.is_placeholder)
            .map(|t| t.id)
            .collect();
        for id in placeholders {
            self.workspace.remove(id);
            self.tabs.remove(&id);
        }
        for entry in self.tabs.values_mut() {
            entry.loading = None;
        }
        if self.tab_ids().is_empty() {
            self.home_visible = true;
        }
        self.focused_tab = self.current_tab();
    }

    /// Closes tab `id`, immediately cancelling any in-flight background load or prompting review if dirty.
    pub fn close_tab(&mut self, id: DocumentId) -> bool {
        if !self.tabs.contains_key(&id) {
            return false;
        }
        self.request_close_targets(vec![id]);
        true
    }

    /// Returns toast snapshots for active background opens, with `visible` gated on `PROGRESS_TOAST_DELAY`.
    pub fn visible_open_toasts(&self, now: Instant) -> Vec<OpenToastState> {
        self.background_opens.toast_states(now)
    }

    /// Returns progress summary for a multi-file session restore batch.
    pub fn background_batch_status(&self, batch: SessionBatchId) -> Option<SessionBatchStatus> {
        self.background_opens.batch_status(batch)
    }

    pub fn session_of(&self, index: usize) -> Option<&DocumentSession> {
        let id = self.tab_document(index)?;
        self.tabs.get(&id).map(|t| &t.session)
    }

    pub fn window_title(&self) -> String {
        match self
            .workspace
            .editing_target()
            .and_then(|id| self.tabs.get(&id))
        {
            Some(tab) => {
                let mut args = FluentArgs::new();
                args.set("arg1", tab.title.as_str());
                self.i18n.format("main-window-hikarisub-d02b6ff8", &args)
            }
            None => self.i18n.get("main-window-about-hikarisub").into_owned(),
        }
    }

    pub fn active_first_line_text(&self) -> Option<String> {
        let id = self.workspace.editing_target()?;
        let line = self.tabs.get(&id)?.session.document().lines().next()?;
        Some(String::from_utf8_lossy(&line.text).into_owned())
    }

    pub fn has_video(&self) -> bool {
        self.current_entry()
            .is_some_and(|t| !t.media.video.is_empty())
    }

    pub fn video_path(&self) -> String {
        self.current_entry()
            .map(|t| t.media.video.clone())
            .unwrap_or_default()
    }

    pub fn audio_path(&self) -> String {
        self.current_entry()
            .map(|t| t.media.audio.clone())
            .unwrap_or_default()
    }

    pub fn timecodes_file(&self) -> String {
        self.current_entry()
            .filter(|t| t.timecodes_loaded)
            .map(|t| to_native_path(Path::new(&t.media.timecodes)))
            .unwrap_or_default()
    }

    pub fn video_frame_count(&self) -> usize {
        self.current_entry()
            .map(|t| t.video_frame_count)
            .unwrap_or(DEFAULT_VIDEO_FRAMES)
    }

    fn current_entry(&self) -> Option<&TabEntry> {
        let id = self.workspace.editing_target()?;
        self.tabs.get(&id)
    }

    fn write_last_session(&self) {
        let tabs: Vec<LastSessionTabJson> = self
            .tab_ids()
            .into_iter()
            .filter_map(|id| self.tabs.get(&id))
            .filter(|t| !t.is_placeholder)
            .map(|t| LastSessionTabJson {
                subtitles: t
                    .path
                    .as_deref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                video: t.media.video.clone(),
                audio: t.media.audio.clone(),
                keyframes: t.media.keyframes.clone(),
            })
            .collect();
        let payload = LastSessionJson {
            closed: false,
            tabs,
        };
        if let Ok(json) = serde_json::to_vec_pretty(&payload) {
            if let Some(parent) = self.last_session_path().parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(self.last_session_path(), json);
        }
    }

    /// Reads subtitles filenames from `last-session.json` in tab order.
    pub fn last_session_subtitles(&self) -> Vec<String> {
        let Some(bytes) = read_bounded_bytes(&self.last_session_path(), MAX_TAB_FILE_BYTES) else {
            return Vec::new();
        };
        let Ok(parsed) = serde_json::from_slice::<LastSessionJson>(&bytes) else {
            return Vec::new();
        };
        parsed
            .tabs
            .into_iter()
            .filter_map(|t| {
                Path::new(&t.subtitles)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .collect()
    }

    /// Reads the full [`Session`] snapshot stored in `last-session.json`.
    pub fn last_session(&self) -> Session {
        let Some(bytes) = read_bounded_bytes(&self.last_session_path(), MAX_TAB_FILE_BYTES) else {
            return Session::default();
        };
        let Ok(parsed) = serde_json::from_slice::<LastSessionJson>(&bytes) else {
            return Session::default();
        };
        Session {
            header: String::new(),
            closed: parsed.closed,
            tabs: parsed
                .tabs
                .into_iter()
                .map(|t| SessionTab {
                    subtitles: t.subtitles,
                    video: t.video,
                    audio: t.audio,
                    keyframes: t.keyframes,
                    ..SessionTab::default()
                })
                .collect(),
        }
    }

    /// Creates a new untitled tab and makes it current.
    pub fn add_page(&mut self) -> DocumentId {
        let title = self.i18n.get("documents-untitled").into_owned();
        let id = self.workspace.add(title.clone());
        let _ = self.workspace.set_editing_target(id);
        let mut session = DocumentSession::new_empty_ass();
        session.mark_new_document();
        let cid = session.content_id();
        session.mark_saved(cid);
        self.tabs.insert(
            id,
            TabEntry {
                id,
                session,
                path: None,
                title,
                untitled: true,
                loading: None,
                is_placeholder: false,
                media: TabMediaPaths::default(),
                timecodes_loaded: false,
                timecodes_touched: false,
                video_frame_count: DEFAULT_VIDEO_FRAMES,
                offer_dismissed: false,
            },
        );
        self.home_visible = false;
        self.focused_tab = self.current_tab();
        self.association_bar.dismiss();
        id
    }

    /// Selects tab at `index` as the active editing tab.
    pub fn select_tab(&mut self, index: usize) -> bool {
        let Some(id) = self.tab_document(index) else {
            return false;
        };
        let _ = self.workspace.set_editing_target(id);
        self.focused_tab = Some(index);
        self.home_visible = false;
        self.refresh_offer_for_current();
        true
    }

    /// Edits the first line text of tab `index`, marking it dirty.
    pub fn edit_tab_first_line(&mut self, index: usize, text: &str) -> bool {
        let Some(id) = self.tab_document(index) else {
            return false;
        };
        let Some(entry) = self.tabs.get_mut(&id) else {
            return false;
        };
        let Some(first) = entry.session.document().lines().next().cloned() else {
            return false;
        };
        let line_id = first.id;
        let new_text = text.as_bytes().to_vec();
        let mut touched = BTreeSet::new();
        touched.insert(line_id);
        let cmd = Command::new(
            b"edit".to_vec(),
            entry.session.revision(),
            touched,
            false,
            move |doc| {
                let Some(line) = doc.line(line_id) else {
                    return false;
                };
                let mut updated = (**line).clone();
                updated.text = new_text;
                updated.edited = true;
                doc.replace_line(SharedLine::new(updated))
            },
        );
        entry.session.run(cmd).is_ok()
    }

    /// Opens `path` as a tab, honoring `subtitles.openInNewTab`, lyrics conversion, and association offers.
    pub fn open_file(&mut self, path: &Path) -> bool {
        let Some(raw) = read_bounded_bytes(path, MAX_TAB_FILE_BYTES) else {
            return false;
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let (bytes, effective_path, title) = if ext == "lrc" {
            let text = String::from_utf8_lossy(&raw);
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let ass_name = format!("{stem}.ass");
            (lrc_to_ass_bytes(&text), path.to_path_buf(), ass_name)
        } else {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (raw, path.to_path_buf(), name)
        };

        let mut session = DocumentSession::from_loaded(load_ass(&bytes));
        let cid = session.content_id();
        session.mark_saved(cid);

        let open_new = self.settings.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB);
        let id = if !open_new
            && let Some(cur_id) = self.workspace.editing_target()
            && self
                .tabs
                .get(&cur_id)
                .is_some_and(|t| t.untitled && !t.session.is_dirty())
        {
            self.workspace.set_title(cur_id, title.clone());
            self.tabs.insert(
                cur_id,
                TabEntry {
                    id: cur_id,
                    session,
                    path: Some(effective_path.clone()),
                    title,
                    untitled: false,
                    loading: None,
                    is_placeholder: false,
                    media: TabMediaPaths::default(),
                    timecodes_loaded: false,
                    timecodes_touched: false,
                    video_frame_count: DEFAULT_VIDEO_FRAMES,
                    offer_dismissed: false,
                },
            );
            cur_id
        } else {
            let id = self.workspace.add(title.clone());
            let _ = self.workspace.set_editing_target(id);
            self.tabs.insert(
                id,
                TabEntry {
                    id,
                    session,
                    path: Some(effective_path.clone()),
                    title,
                    untitled: false,
                    loading: None,
                    is_placeholder: false,
                    media: TabMediaPaths::default(),
                    timecodes_loaded: false,
                    timecodes_touched: false,
                    video_frame_count: DEFAULT_VIDEO_FRAMES,
                    offer_dismissed: false,
                },
            );
            id
        };

        self.recent_files
            .add(effective_path.to_string_lossy().into_owned(), None);
        self.home_visible = false;
        self.focused_tab = self.current_tab();
        self.write_last_session();
        if !self.suppress_next_video_offer {
            self.present_offer_for(id);
        }
        true
    }

    /// Reviews replacing the current tab with `path` (returns dirty rows if current tab is dirty).
    pub fn review_open(&mut self, path: &Path) -> Vec<CloseReviewRow> {
        let Some(cur_id) = self.workspace.editing_target() else {
            self.open_file(path);
            return Vec::new();
        };
        let dirty = self.tabs.get(&cur_id).is_some_and(|t| t.session.is_dirty());
        self.pending_close = PendingCloseAction::ReplaceTarget {
            target: cur_id,
            replacement: path.to_path_buf(),
            attached_video: None,
            extra_subtitles: Vec::new(),
        };
        if dirty {
            let title = self.tabs[&cur_id].title.clone();
            let rows = vec![CloseReviewRow { id: cur_id, title }];
            self.close_review = CloseReviewState {
                opened: true,
                rows: rows.clone(),
            };
            rows
        } else {
            Vec::new()
        }
    }

    /// Opens a legacy `.kls` or `last-session.json` session after reviewing any dirty tabs.
    pub fn review_session(&mut self, path: Option<&Path>) -> Option<Vec<CloseReviewRow>> {
        let session = if let Some(p) = path {
            let text = read_bounded_string(p, MAX_TAB_FILE_BYTES)?.replace("\r\n", "\n");
            parse_session(&text)?
        } else {
            self.last_session()
        };
        let rows = self.dirty_rows_for(&self.tab_ids());
        self.pending_close = PendingCloseAction::LoadSession(session);
        if !rows.is_empty() {
            self.close_review = CloseReviewState {
                opened: true,
                rows: rows.clone(),
            };
        }
        Some(rows)
    }

    /// Completes a review that had no dirty rows (or after resolving dirty rows).
    pub fn finish_close(&mut self) {
        let action = std::mem::replace(&mut self.pending_close, PendingCloseAction::None);
        match action {
            PendingCloseAction::None => {}
            PendingCloseAction::CloseTargets(ids) => {
                for id in ids {
                    if let Some(job) = self.background_opens.close_tab(id) {
                        self.loading_media.remove(&job);
                        self.loading_replaces.remove(&job);
                    }
                    self.workspace.remove(id);
                    self.tabs.remove(&id);
                }
                if self.tab_ids().is_empty() {
                    self.home_visible = true;
                }
                self.focused_tab = self.current_tab();
                self.close_review.opened = false;
                self.close_review.rows.clear();
                self.close_finished_count += 1;
            }
            PendingCloseAction::CloseAll => {
                for id in self.tab_ids() {
                    if let Some(job) = self.background_opens.close_tab(id) {
                        self.loading_media.remove(&job);
                        self.loading_replaces.remove(&job);
                    }
                    self.workspace.remove(id);
                    self.tabs.remove(&id);
                }
                self.home_visible = true;
                self.focused_tab = None;
                self.close_review.opened = false;
                self.close_review.rows.clear();
                self.close_finished_count += 1;
            }
            PendingCloseAction::ReplaceTarget {
                target,
                replacement,
                attached_video,
                extra_subtitles,
            } => {
                self.replace_tab_with_file(target, &replacement, attached_video.as_deref());
                for extra in extra_subtitles {
                    let prev_new = self.settings.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB);
                    let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, true);
                    self.open_file(&extra);
                    let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, prev_new);
                }
                self.close_review.opened = false;
                self.close_review.rows.clear();
                self.close_finished_count += 1;
            }
            PendingCloseAction::LoadSession(session) => {
                for id in self.tab_ids() {
                    if let Some(job) = self.background_opens.close_tab(id) {
                        self.loading_media.remove(&job);
                        self.loading_replaces.remove(&job);
                    }
                    self.workspace.remove(id);
                    self.tabs.remove(&id);
                }
                for stab in &session.tabs {
                    if stab.subtitles.is_empty() {
                        continue;
                    }
                    let path = Path::new(&stab.subtitles);
                    let prev_new = self.settings.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB);
                    let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, true);
                    self.suppress_next_video_offer = true;
                    let opened = self.open_file(path);
                    self.suppress_next_video_offer = false;
                    let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, prev_new);
                    if opened
                        && let Some(id) = self.workspace.editing_target()
                        && let Some(entry) = self.tabs.get_mut(&id)
                    {
                        entry.media.video = stab.video.clone();
                        entry.media.audio = stab.audio.clone();
                        entry.media.keyframes = stab.keyframes.clone();
                    }
                }
                self.write_last_session();
                self.close_review.opened = false;
                self.close_review.rows.clear();
                self.close_finished_count += 1;
            }
        }
    }

    /// Cancels an active close/open review; for multi-file drops, extra files still open as new tabs.
    pub fn cancel_close(&mut self) {
        let action = std::mem::replace(&mut self.pending_close, PendingCloseAction::None);
        self.close_review.opened = false;
        self.close_review.rows.clear();
        if let PendingCloseAction::ReplaceTarget {
            extra_subtitles, ..
        } = action
        {
            let prev_new = self.settings.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB);
            let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, true);
            for extra in extra_subtitles {
                self.open_file(&extra);
            }
            let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, prev_new);
        }
    }

    /// Resolves dirty rows in the active close review (`(id, save)` pairs) and completes the action.
    pub fn resolve_close(&mut self, decisions: &[(DocumentId, bool)]) {
        for &(id, save) in decisions {
            if save {
                let _ = self.save_document_in_place(id);
            }
        }
        self.finish_close();
    }

    fn replace_tab_with_file(
        &mut self,
        target: DocumentId,
        path: &Path,
        attached_video: Option<&Path>,
    ) {
        let Some(raw) = read_bounded_bytes(path, MAX_TAB_FILE_BYTES) else {
            return;
        };
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut session = DocumentSession::from_loaded(load_ass(&raw));
        let cid = session.content_id();
        session.mark_saved(cid);
        self.workspace.set_title(target, title.clone());
        let mut media = TabMediaPaths::default();
        if let Some(v) = attached_video {
            media.video = v.to_string_lossy().into_owned();
        }
        self.tabs.insert(
            target,
            TabEntry {
                id: target,
                session,
                path: Some(path.to_path_buf()),
                title,
                untitled: false,
                loading: None,
                is_placeholder: false,
                media,
                timecodes_loaded: false,
                timecodes_touched: false,
                video_frame_count: DEFAULT_VIDEO_FRAMES,
                offer_dismissed: false,
            },
        );
        let _ = self.workspace.set_editing_target(target);
        self.recent_files
            .add(path.to_string_lossy().into_owned(), None);
        self.write_last_session();
        if attached_video.is_none() {
            self.present_offer_for(target);
        }
    }

    /// Opens dropped files: sorts subtitles alphabetically, attaches dropped video to the first subtitle,
    /// and reviews a dirty current untitled tab before replacing it.
    pub fn open_dropped(&mut self, paths: &[PathBuf]) -> DroppedOpenResult {
        let mut subs = Vec::new();
        let mut video = None;
        for path in paths {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if is_video_extension(&ext) {
                if video.is_none() {
                    video = Some(path.clone());
                }
            } else if is_subtitle_ext(&ext) {
                subs.push(path.clone());
            }
        }
        subs.sort_by(|a, b| {
            a.file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .cmp(
                    &b.file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase()),
                )
        });

        self.association_bar.clear_batch_answer();

        if let Some(first) = subs.first().cloned()
            && let Some(cur_id) = self.workspace.editing_target()
            && self
                .tabs
                .get(&cur_id)
                .is_some_and(|t| t.untitled && t.session.is_dirty())
        {
            let rest = subs[1..].to_vec();
            let title = self.tabs[&cur_id].title.clone();
            let rows = vec![CloseReviewRow { id: cur_id, title }];
            self.pending_close = PendingCloseAction::ReplaceTarget {
                target: cur_id,
                replacement: first,
                attached_video: video,
                extra_subtitles: rest,
            };
            self.close_review = CloseReviewState {
                opened: true,
                rows: rows.clone(),
            };
            return DroppedOpenResult {
                kind: "files".to_owned(),
                rows,
            };
        }

        let prev_new = self.settings.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB);
        let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, true);
        let mut first_opened: Option<DocumentId> = None;
        for (i, sub) in subs.iter().enumerate() {
            let suppress = i == 0 && video.is_some();
            self.suppress_next_video_offer = suppress;
            if self.open_file(sub) && i == 0 {
                first_opened = self.workspace.editing_target();
            }
            self.suppress_next_video_offer = false;
        }
        let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, prev_new);

        if let (Some(first_id), Some(vid)) = (first_opened, video)
            && let Some(entry) = self.tabs.get_mut(&first_id)
        {
            entry.media.video = vid.to_string_lossy().into_owned();
            self.write_last_session();
        }
        DroppedOpenResult {
            kind: "files".to_owned(),
            rows: Vec::new(),
        }
    }

    fn dirty_rows_for(&self, ids: &[DocumentId]) -> Vec<CloseReviewRow> {
        ids.iter()
            .filter_map(|id| self.tabs.get(id))
            .filter(|t| t.loading.is_none() && t.session.is_dirty())
            .map(|t| CloseReviewRow {
                id: t.id,
                title: t.title.clone(),
            })
            .collect()
    }

    /// Returns folder/path entries associated with tab `index`.
    pub fn tab_folders(&self, index: usize) -> Vec<TabFolderEntry> {
        let Some(id) = self.tab_document(index) else {
            return Vec::new();
        };
        let Some(entry) = self.tabs.get(&id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(sub) = &entry.path {
            out.push(TabFolderEntry {
                kind: "subtitles".to_owned(),
                path: to_native_path(sub),
            });
        }
        if !entry.media.video.is_empty() {
            out.push(TabFolderEntry {
                kind: "video".to_owned(),
                path: to_native_path(Path::new(&entry.media.video)),
            });
        }
        if !entry.media.audio.is_empty() {
            out.push(TabFolderEntry {
                kind: "audio".to_owned(),
                path: to_native_path(Path::new(&entry.media.audio)),
            });
        }
        if !entry.media.keyframes.is_empty() {
            out.push(TabFolderEntry {
                kind: "keyframes".to_owned(),
                path: to_native_path(Path::new(&entry.media.keyframes)),
            });
        }
        out
    }

    /// Opens the tab context menu for `tab_index` (`None` = empty tab bar area).
    pub fn open_tab_menu(&mut self, tab_index: Option<usize>) -> TabMenuSnapshot {
        let tab_ids = self.tab_ids();
        let current = self.current_tab();
        let any_dirty = tab_ids.iter().any(|id| {
            self.tabs
                .get(id)
                .is_some_and(|t| t.loading.is_none() && t.session.is_dirty())
        });
        let switch_children: Vec<TabMenuEntry> = tab_ids
            .iter()
            .enumerate()
            .filter_map(|(idx, id)| {
                let title = self.tabs.get(id)?.title.clone();
                let mut e = TabMenuEntry::action(format!("tabMenuTab{idx}"), title, true);
                e.checked = current == Some(idx);
                Some(e)
            })
            .collect();

        let (items, folders) = if let Some(idx) = tab_index {
            let dirty = self.is_tab_dirty(idx);
            let folders = self.tab_folders(idx);
            let mut items = vec![
                TabMenuEntry::action("tabMenuSave", self.i18n.get("tabs-save"), dirty),
                TabMenuEntry::action("tabMenuSaveAll", self.i18n.get("tabs-save-all"), any_dirty),
                TabMenuEntry::separator(),
            ];
            if folders.len() > 1 {
                let folder_children = folders
                    .iter()
                    .map(|f| {
                        let label = self.folder_kind_label(&f.kind);
                        TabMenuEntry::action(format!("tabMenuFolder_{}", f.kind), label, true)
                    })
                    .collect();
                let copy_children = folders
                    .iter()
                    .map(|f| {
                        let label = self.folder_kind_label(&f.kind);
                        TabMenuEntry::action(format!("tabMenuCopyPath_{}", f.kind), label, true)
                    })
                    .collect();
                items.push(TabMenuEntry::submenu(
                    "tabMenuFolders",
                    self.i18n.get("tabs-show-in-folder"),
                    folder_children,
                ));
                items.push(TabMenuEntry::submenu(
                    "tabMenuCopyPaths",
                    self.i18n.get("tabs-copy-path"),
                    copy_children,
                ));
            } else if let Some(only) = folders.first() {
                items.push(TabMenuEntry::action(
                    format!("tabMenuFolder_{}", only.kind),
                    self.i18n.get("tabs-show-in-folder"),
                    true,
                ));
                items.push(TabMenuEntry::action(
                    format!("tabMenuCopyPath_{}", only.kind),
                    self.i18n.get("tabs-copy-path"),
                    true,
                ));
            }
            items.push(TabMenuEntry::action(
                "subtitleComparisonMenu",
                self.i18n.get("tabs-subtitle-comparison"),
                tab_ids.len() > 1,
            ));
            items.push(TabMenuEntry::submenu(
                "tabMenuSwitchTo",
                self.i18n.get("tabs-switch-to"),
                switch_children,
            ));
            items.push(TabMenuEntry::separator());
            items.push(TabMenuEntry::action(
                "tabMenuMoveToNewWindow",
                self.i18n.get("tabs-move-tab-to-new-window"),
                tab_ids.len() > 1,
            ));
            items.push(TabMenuEntry::action(
                "moveTabToWindowMenu",
                self.i18n.get("tabs-move-tab-to-window"),
                false,
            ));
            items.push(TabMenuEntry::separator());
            items.push(TabMenuEntry::action(
                "tabMenuClose",
                self.i18n.get("tabs-close-6ebab523"),
                true,
            ));
            items.push(TabMenuEntry::action(
                "tabMenuCloseOthers",
                self.i18n.get("tabs-close-other-tabs"),
                tab_ids.len() > 1,
            ));
            items.push(TabMenuEntry::action(
                "tabMenuCloseRight",
                self.i18n.get("tabs-close-tabs-to-the-right"),
                idx + 1 < tab_ids.len(),
            ));
            items.push(TabMenuEntry::action(
                "tabMenuCloseAll",
                self.i18n.get("tabs-close-all-tabs-78c4326d"),
                !tab_ids.is_empty(),
            ));
            (items, folders)
        } else {
            let items = vec![
                TabMenuEntry::action("tabMenuNewTab", self.i18n.get("tabs-new-tab"), true),
                TabMenuEntry::action("tabMenuSaveAll", self.i18n.get("tabs-save-all"), any_dirty),
                TabMenuEntry::submenu(
                    "tabMenuSwitchTo",
                    self.i18n.get("tabs-switch-to"),
                    switch_children,
                ),
                TabMenuEntry::separator(),
                TabMenuEntry::action(
                    "tabMenuCloseAll",
                    self.i18n.get("tabs-close-all-tabs-78c4326d"),
                    !tab_ids.is_empty(),
                ),
            ];
            (items, Vec::new())
        };

        let snap = TabMenuSnapshot {
            tab_index,
            items,
            folders,
        };
        self.open_menu = Some(snap.clone());
        snap
    }

    fn folder_kind_label(&self, kind: &str) -> String {
        match kind {
            "subtitles" => self.i18n.get("tabs-subtitles").into_owned(),
            "video" => self.i18n.get("tabs-video").into_owned(),
            "audio" => self.i18n.get("tabs-audio").into_owned(),
            "keyframes" => self.i18n.get("tabs-keyframes").into_owned(),
            other => other.to_owned(),
        }
    }

    /// Triggers an item inside the currently open tab context menu.
    pub fn trigger_tab_menu(&mut self, action_id: &str) -> bool {
        let Some(menu) = self.open_menu.clone() else {
            return false;
        };
        if let Some(kind) = action_id.strip_prefix("tabMenuFolder_") {
            if let Some(entry) = menu.folders.iter().find(|f| f.kind == kind) {
                self.revealed_paths.push(entry.path.clone());
                return true;
            }
            return false;
        }
        if let Some(kind) = action_id.strip_prefix("tabMenuCopyPath_") {
            if let Some(entry) = menu.folders.iter().find(|f| f.kind == kind) {
                self.clipboard_text = Some(entry.path.clone());
                return true;
            }
            return false;
        }
        if let Some(idx_str) = action_id.strip_prefix("tabMenuTab")
            && let Ok(idx) = idx_str.parse::<usize>()
        {
            return self.choose_tab(idx, 0);
        }
        match action_id {
            "tabMenuNewTab" => {
                self.add_page();
                true
            }
            "tabMenuSave" => {
                let Some(idx) = menu.tab_index else {
                    return false;
                };
                let Some(id) = self.tab_document(idx) else {
                    return false;
                };
                if self.save_route_for(id) == "dialog" {
                    self.save_as_dialog = SaveAsDialogState {
                        visible: true,
                        document: Some(id),
                        queue: Vec::new(),
                    };
                } else {
                    let _ = self.save_document_in_place(id);
                }
                true
            }
            "tabMenuSaveAll" => {
                let queue = self.save_all();
                if let Some((&first, rest)) = queue.split_first() {
                    self.save_as_dialog = SaveAsDialogState {
                        visible: true,
                        document: Some(first),
                        queue: rest.to_vec(),
                    };
                }
                true
            }
            "tabMenuClose" => {
                let Some(idx) = menu.tab_index else {
                    return false;
                };
                let Some(id) = self.tab_document(idx) else {
                    return false;
                };
                self.request_close_targets(vec![id]);
                true
            }
            "tabMenuCloseOthers" => {
                let Some(idx) = menu.tab_index else {
                    return false;
                };
                let Some(keep) = self.tab_document(idx) else {
                    return false;
                };
                let targets: Vec<DocumentId> = self
                    .tab_ids()
                    .into_iter()
                    .filter(|&id| id != keep)
                    .collect();
                self.request_close_targets(targets);
                true
            }
            "tabMenuCloseRight" => {
                let Some(idx) = menu.tab_index else {
                    return false;
                };
                let ids = self.tab_ids();
                if idx + 1 >= ids.len() {
                    return false;
                }
                self.request_close_targets(ids[idx + 1..].to_vec());
                true
            }
            "tabMenuCloseAll" => {
                self.close_all_prompt = CloseAllPromptState {
                    visible: true,
                    title: self.i18n.get("documents-close-all-tabs").into_owned(),
                };
                true
            }
            _ => false,
        }
    }

    fn request_close_targets(&mut self, targets: Vec<DocumentId>) {
        let rows = self.dirty_rows_for(&targets);
        self.pending_close = PendingCloseAction::CloseTargets(targets);
        if rows.is_empty() {
            self.finish_close();
        } else {
            self.close_review = CloseReviewState { opened: true, rows };
        }
    }

    /// Answers the "Close all tabs" confirmation prompt (`"cancel"` or `"close"`).
    pub fn answer_close_all_prompt(&mut self, choice: &str) {
        self.close_all_prompt.visible = false;
        if choice != "close" {
            return;
        }
        let ids = self.tab_ids();
        let rows = self.dirty_rows_for(&ids);
        self.pending_close = PendingCloseAction::CloseAll;
        if rows.is_empty() {
            self.finish_close();
        } else {
            self.close_review = CloseReviewState { opened: true, rows };
        }
    }

    /// Clicks "Close without saving" inside the unsaved-changes review dialog.
    pub fn close_without_saving(&mut self) {
        let decisions: Vec<(DocumentId, bool)> = self
            .close_review
            .rows
            .iter()
            .map(|r| (r.id, false))
            .collect();
        self.resolve_close(&decisions);
    }

    /// Moves tab `index` into `visible_slot` (swapping/moving in tab order) and activates it without rewriting session.
    pub fn choose_tab(&mut self, index: usize, visible_slot: usize) -> bool {
        let Some(id) = self.tab_document(index) else {
            return false;
        };
        if index != visible_slot {
            let _ = self.workspace.swap_tabs(index, visible_slot);
        }
        let _ = self.workspace.set_editing_target(id);
        self.focused_tab = self.current_tab();
        true
    }

    /// Begins dragging tab `index` along the tab bar.
    pub fn begin_tab_drag(&mut self, index: usize) -> bool {
        if index >= self.tab_ids().len() {
            return false;
        }
        self.dragging_tab = Some(index);
        self.select_tab(index);
        true
    }

    /// Moves the currently dragged tab over `target_index`, reordering immediately without persisting yet.
    pub fn move_tab_drag(&mut self, target_index: usize) -> bool {
        let Some(from) = self.dragging_tab else {
            return false;
        };
        if target_index >= self.tab_ids().len() || from == target_index {
            return false;
        }
        let mut pos = from;
        while pos < target_index {
            let _ = self.workspace.swap_tabs(pos, pos + 1);
            pos += 1;
        }
        while pos > target_index {
            let _ = self.workspace.swap_tabs(pos, pos - 1);
            pos -= 1;
        }
        self.dragging_tab = Some(target_index);
        self.focused_tab = Some(target_index);
        true
    }

    /// Finishes an active tab drag, persisting the new tab order to `last-session.json`.
    pub fn finish_tab_drag(&mut self) {
        if self.dragging_tab.take().is_some() {
            self.write_last_session();
        }
    }

    /// Handles keyboard focus/context-menu navigation on the tab bar.
    pub fn handle_tab_bar_key(&mut self, key: TabBarFocusKey) {
        let count = self.tab_ids().len();
        if count == 0 {
            return;
        }
        let cur = self
            .focused_tab
            .or_else(|| self.current_tab())
            .unwrap_or(0)
            .min(count - 1);
        match key {
            TabBarFocusKey::Left => {
                self.focused_tab = Some(cur.saturating_sub(1));
            }
            TabBarFocusKey::Right => {
                self.focused_tab = Some((cur + 1).min(count - 1));
            }
            TabBarFocusKey::Menu => {
                let _ = self.open_tab_menu(Some(cur));
            }
        }
    }

    pub fn focused_tab(&self) -> Option<usize> {
        self.focused_tab
    }

    /// Returns whether tab `index` is the single roving-tabindex focus stop in the tab bar.
    pub fn tab_active_focus_on_tab(&self, index: usize) -> bool {
        self.current_tab() == Some(index)
    }

    /// Rebinds a global shortcut in the live [`Keymap`] and persists the override to `shortcuts.hotkeys`.
    pub fn rebind_global_hotkey(&mut self, symbol: &str, accel: &str) {
        self.keymap.set_binding(HotkeyWindow::Global, symbol, accel);
        let mut entries = self.settings.list(ids::SHORTCUTS_HOTKEYS);
        let prefix = format!("{symbol} ");
        entries.retain(|e| !e.starts_with(&prefix));
        entries.push(format!("{symbol} G={accel}"));
        let _ = self.settings.set(ids::SHORTCUTS_HOTKEYS, entries);
    }

    /// Resolves `accel` (e.g. `"Ctrl-T"`, `"Ctrl-PgDn"`, `"Alt-PgDn"`, `"Ctrl-PgUp"`) through [`Keymap`]
    /// and executes the mapped tab command.
    pub fn dispatch_shortcut(&mut self, accel: &str) -> Option<String> {
        let ks = parse_accel(accel)?;
        let action = self
            .keymap
            .resolve_keystroke(HotkeyWindow::Global, &ks, false, true)?
            .to_owned();
        match action.as_str() {
            "GLOBAL_ADD_PAGE" => {
                self.add_page();
            }
            "GLOBAL_NEXT_TAB" => {
                let count = self.tab_ids().len();
                if count > 0 {
                    let cur = self.current_tab().unwrap_or(0);
                    self.select_tab((cur + 1) % count);
                }
            }
            "GLOBAL_PREVIOUS_TAB" => {
                let count = self.tab_ids().len();
                if count > 0 {
                    let cur = self.current_tab().unwrap_or(0);
                    self.select_tab((cur + count - 1) % count);
                }
            }
            _ => {}
        }
        Some(action)
    }

    /// Returns `"dialog"` for untitled tabs and `"write"` for file-backed tabs.
    pub fn save_route_for(&self, id: DocumentId) -> &'static str {
        if self.tabs.get(&id).is_some_and(|t| t.path.is_none()) {
            "dialog"
        } else {
            "write"
        }
    }

    /// Saves all file-backed dirty tabs in-place and returns the ordered queue of dirty untitled tabs needing Save As.
    pub fn save_all(&mut self) -> Vec<DocumentId> {
        let mut untitled_queue = Vec::new();
        for id in self.tab_ids() {
            let Some(entry) = self.tabs.get(&id) else {
                continue;
            };
            if entry.loading.is_some() || !entry.session.is_dirty() {
                continue;
            }
            if entry.path.is_none() {
                untitled_queue.push(id);
            } else {
                let _ = self.save_document_in_place(id);
            }
        }
        untitled_queue
    }

    /// Rejects the active Save As dialog, advancing to the next queued untitled document if any.
    pub fn reject_save_as_dialog(&mut self) {
        if let Some(next) = self.save_as_dialog.queue.first().copied() {
            self.save_as_dialog.queue.remove(0);
            self.save_as_dialog.document = Some(next);
            self.save_as_dialog.visible = true;
        } else {
            self.save_as_dialog.visible = false;
            self.save_as_dialog.document = None;
        }
    }

    /// Saves `id` to `chosen` (appending `.ass` when missing), updating title and clearing dirty state.
    pub fn save_chosen_for(&mut self, id: DocumentId, chosen: &Path) -> Result<PathBuf, String> {
        let dest = if chosen.extension().is_none() {
            chosen.with_extension("ass")
        } else {
            chosen.to_path_buf()
        };
        self.write_document_to(id, &dest)?;
        let title = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.workspace.set_title(id, title.clone());
        if let Some(entry) = self.tabs.get_mut(&id) {
            entry.path = Some(dest.clone());
            entry.title = title;
            entry.untitled = false;
        }
        Ok(dest)
    }

    /// Saves the active tab to `dest`, updating relative media/timecodes paths in `[Aegisub Project Garbage]` / `[Script Info]`.
    pub fn save_as(&mut self, dest: &Path) -> Result<(), String> {
        let Some(id) = self.workspace.editing_target() else {
            return Err("no active document".to_owned());
        };
        self.save_chosen_for(id, dest).map(|_| ())
    }

    fn save_document_in_place(&mut self, id: DocumentId) -> Result<(), String> {
        let Some(path) = self.tabs.get(&id).and_then(|t| t.path.clone()) else {
            return Err("untitled".to_owned());
        };
        self.write_document_to(id, &path)
    }

    fn write_document_to(&mut self, id: DocumentId, dest: &Path) -> Result<(), String> {
        let Some(entry) = self.tabs.get_mut(&id) else {
            return Err("missing document".to_owned());
        };
        if entry.loading.is_some() {
            return Err("document is still loading".to_owned());
        }
        let mut doc = entry.session.document().clone();
        if let Some(dest_dir) = dest.parent() {
            if !entry.media.video.is_empty() {
                let rel = relative_slash_path(dest_dir, Path::new(&entry.media.video));
                doc.set_script_info(b"Video File", rel.into_bytes());
            }
            if entry.timecodes_loaded && !entry.media.timecodes.is_empty() {
                let rel = relative_slash_path(dest_dir, Path::new(&entry.media.timecodes));
                doc.set_project_garbage(TIMECODES_FILE_KEY, rel.into_bytes());
            } else if entry.timecodes_touched {
                doc.remove_project_garbage(TIMECODES_FILE_KEY);
            }
        }
        let mut encoded = encode_ass(doc.parts(), SaveOptions::default());
        let header = b"[Script Info]\n; Script generated by HikariSub v0.1.0\n";
        if let Some(rest) = encoded.strip_prefix(b"[Script Info]\n")
            && !rest.starts_with(b"; Script generated by HikariSub v")
        {
            let mut with_header = Vec::with_capacity(header.len() + rest.len());
            with_header.extend_from_slice(header);
            with_header.extend_from_slice(rest);
            encoded = with_header;
        }
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(dest, &encoded).map_err(|e| e.to_string())?;
        let mut saved_session = DocumentSession::from_loaded(load_ass(&encoded));
        let cid = saved_session.content_id();
        saved_session.mark_saved(cid);
        entry.session = saved_session;
        Ok(())
    }

    /// Handles clicking a recent subtitle entry (`ctrl_only` reveals it in its folder without opening).
    pub fn click_recent_file(&mut self, index: usize, ctrl: bool, shift: bool) -> bool {
        let Some(path_str) = self.recent_files.entries().get(index).cloned() else {
            return false;
        };
        if ctrl && !shift {
            self.revealed_paths
                .push(to_native_path(Path::new(&path_str)));
            return true;
        }
        if ctrl && shift {
            return false;
        }
        let prev_new = self.settings.boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB);
        let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, true);
        let ok = self.open_file(Path::new(&path_str));
        let _ = self.settings.set(ids::SUBTITLES_OPEN_IN_NEW_TAB, prev_new);
        ok
    }

    /// Evaluates L0 media associations and same-named directory video for `id`.
    fn present_offer_for(&mut self, id: DocumentId) {
        let Some(entry) = self.tabs.get(&id) else {
            return;
        };
        if entry.offer_dismissed {
            self.association_bar.dismiss();
            return;
        }
        let Some(sub_path) = entry.path.as_deref() else {
            self.association_bar.dismiss();
            return;
        };
        let sub_str = sub_path.to_string_lossy();
        let associations = resolve_media_associations(
            entry.session.document(),
            &sub_str,
            |p| Path::new(p).is_file(),
            cfg!(windows),
        );
        let dir_video = find_same_named_file(sub_path, true)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let media = entry.media.clone();
        if let Some(load) = self
            .association_bar
            .present(&associations, &dir_video, &media)
        {
            self.apply_association_load(id, load);
        }
    }

    fn refresh_offer_for_current(&mut self) {
        if let Some(id) = self.workspace.editing_target() {
            self.present_offer_for(id);
        } else {
            self.association_bar.dismiss();
        }
    }

    /// Accepts "Load associated" in the association offer bar for the active tab.
    pub fn load_associated_offer(&mut self) {
        let load = self.association_bar.load_associated();
        if let Some(id) = self.workspace.editing_target() {
            if let Some(entry) = self.tabs.get_mut(&id) {
                entry.offer_dismissed = true;
            }
            self.apply_association_load(id, load);
        }
    }

    /// Accepts "Load from directory" in the association offer bar for the active tab.
    pub fn load_directory_offer(&mut self) {
        let load = self.association_bar.load_from_directory();
        if let Some(id) = self.workspace.editing_target() {
            if let Some(entry) = self.tabs.get_mut(&id) {
                entry.offer_dismissed = true;
            }
            self.apply_association_load(id, load);
        }
    }

    /// Dismisses the association offer bar for the active tab (marking it dismissed).
    pub fn dismiss_association_offer(&mut self) {
        self.association_bar.dismiss();
        if let Some(id) = self.workspace.editing_target()
            && let Some(entry) = self.tabs.get_mut(&id)
        {
            entry.offer_dismissed = true;
        }
    }

    fn apply_association_load(&mut self, id: DocumentId, load: hikari_workspace::AssociationLoad) {
        let mut short_tc_log = None;
        if let Some(entry) = self.tabs.get_mut(&id) {
            if !load.video.is_empty() {
                entry.media.video = load.video;
            }
            if !load.audio.is_empty() {
                entry.media.audio = load.audio;
            }
            if !load.keyframes.is_empty() {
                entry.media.keyframes = load.keyframes;
            }
            if !load.timecodes.is_empty() {
                let tc_text = read_bounded_string(Path::new(&load.timecodes), MAX_TAB_FILE_BYTES)
                    .unwrap_or_default();
                let tc_frames = parse_timecodes_v2_count(&tc_text);
                entry.media.timecodes = load.timecodes;
                entry.timecodes_loaded = true;
                entry.timecodes_touched = true;
                if tc_frames > 0 && tc_frames < entry.video_frame_count {
                    short_tc_log = Some(format_short_timecodes_log(
                        &self.i18n,
                        tc_frames,
                        entry.video_frame_count,
                    ));
                }
            }
        }
        if let Some(msg) = short_tc_log {
            self.log_entries.push(msg);
        }
        self.write_last_session();
        if self.video_details.visible {
            self.refresh_video_details();
        }
    }

    /// Opens the Video Details dialog, reflecting loaded timecodes vs plain frame rate.
    pub fn open_video_details(&mut self) {
        self.video_details.visible = true;
        self.refresh_video_details();
    }

    pub fn close_video_details(&mut self) {
        self.video_details.visible = false;
    }

    /// Unloads the current tab's timecodes file and marks it for removal on save.
    pub fn close_timecodes(&mut self) {
        if let Some(id) = self.workspace.editing_target()
            && let Some(entry) = self.tabs.get_mut(&id)
        {
            entry.media.timecodes.clear();
            entry.timecodes_loaded = false;
            entry.timecodes_touched = true;
        }
        if self.video_details.visible {
            self.refresh_video_details();
        }
    }

    fn refresh_video_details(&mut self) {
        let tc = self.timecodes_file();
        if !tc.is_empty() {
            self.video_details.frame_rate_name =
                self.i18n.get("video-video-stream-frame-rate").into_owned();
            self.video_details.frame_times_visible = true;
            self.video_details.frame_times_text = tc;
        } else {
            self.video_details.frame_rate_name = self.i18n.get("video-frame-rate").into_owned();
            self.video_details.frame_times_visible = false;
            self.video_details.frame_times_text.clear();
        }
    }

    /// Opens a video file; if a same-named subtitle file sits beside it and isn't already open,
    /// prompts `"Open “<name>” with the video?"`.
    pub fn open_video_file(&mut self, video_path: &Path) -> Option<PathBuf> {
        let already_open = self
            .tabs
            .values()
            .any(|t| t.media.video == video_path.to_string_lossy());
        if !already_open && let Some(subs) = find_same_named_file(video_path, false) {
            let name = subs
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut args = FluentArgs::new();
            args.set("arg1", name.as_str());
            self.subtitles_prompt = SubtitlesFromVideoPrompt {
                visible: true,
                video_path: video_path.to_path_buf(),
                subtitles_path: subs.clone(),
                text: self.i18n.format("tabs-open-with-the-video", &args),
            };
            return Some(subs);
        }
        if let Some(id) = self.workspace.editing_target()
            && let Some(entry) = self.tabs.get_mut(&id)
        {
            entry.media.video = video_path.to_string_lossy().into_owned();
        }
        None
    }

    /// Answers the video-with-subtitles prompt (`"both"` or `"video"`).
    pub fn answer_subtitles_from_video_prompt(&mut self, choice: &str) {
        let prompt = std::mem::take(&mut self.subtitles_prompt);
        if choice == "both" {
            self.suppress_next_video_offer = true;
            let opened = self.open_file(&prompt.subtitles_path);
            self.suppress_next_video_offer = false;
            if opened
                && let Some(id) = self.workspace.editing_target()
                && let Some(entry) = self.tabs.get_mut(&id)
            {
                entry.media.video = prompt.video_path.to_string_lossy().into_owned();
                entry.offer_dismissed = true;
            }
            self.association_bar.dismiss();
            self.write_last_session();
        } else if choice == "video"
            && let Some(id) = self.workspace.editing_target()
            && let Some(entry) = self.tabs.get_mut(&id)
        {
            entry.media.video = prompt.video_path.to_string_lossy().into_owned();
        }
    }

    /// Lists legacy autosave files from the configured `Subs` folder(s) without mutating disk.
    pub fn legacy_autosaves(&mut self) -> Vec<LegacyAutosaveFile> {
        let untitled = self.i18n.get("documents-untitled").into_owned();
        let mut any_dir_exists = false;
        let mut results = Vec::new();
        for dir in &self.legacy_subs_dirs {
            if !dir.exists() {
                continue;
            }
            any_dir_exists = true;
            let mut found = list_legacy_autosaves(dir, &untitled);
            if !found.is_empty() {
                results.append(&mut found);
                break;
            }
        }
        if results.is_empty() && any_dir_exists {
            #[cfg(windows)]
            let msg = self
                .i18n
                .get("session-the-autosave-folder-is-empty")
                .into_owned();
            #[cfg(not(windows))]
            let msg = self
                .i18n
                .get("session-the-autosave-folder-cannot-be")
                .into_owned();
            self.log_entries.push(msg);
        }
        results
    }

    /// Opens the Autosaves dialog, populating its filtered list without logging when no `Subs` folder exists.
    pub fn show_autosaves_dialog(&mut self) {
        let files = self.legacy_autosaves();
        self.autosaves_dialog = AutosaveDialogState {
            visible: true,
            search: String::new(),
            filtered: files.clone(),
            all_files: files,
            selected_version: BTreeMap::new(),
        };
    }

    /// Opens version `version_idx` of filtered autosave row `row_idx` as a dirty recovered untitled copy.
    pub fn open_legacy_autosave_copy(&mut self, row_idx: usize, version_idx: usize) -> bool {
        let Some(file_entry) = self.autosaves_dialog.filtered.get(row_idx) else {
            return false;
        };
        let Some(ver) = file_entry.versions.get(version_idx) else {
            return false;
        };
        let path = ver.file.clone();
        let Some(bytes) = read_bounded_bytes(&path, MAX_TAB_FILE_BYTES) else {
            return false;
        };
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut args = FluentArgs::new();
        args.set("arg1", file_name.as_str());
        let title = self.i18n.format("session-recovered", &args);

        let mut session = DocumentSession::from_loaded(load_ass(&bytes));
        session.mark_new_document();
        session.mark_unsaved();
        let id = self.workspace.add(title.clone());
        let _ = self.workspace.set_editing_target(id);
        self.tabs.insert(
            id,
            TabEntry {
                id,
                session,
                path: None,
                title,
                untitled: true,
                loading: None,
                is_placeholder: false,
                media: TabMediaPaths::default(),
                timecodes_loaded: false,
                timecodes_touched: false,
                video_frame_count: DEFAULT_VIDEO_FRAMES,
                offer_dismissed: true,
            },
        );
        self.autosaves_dialog.visible = false;
        self.home_visible = false;
        self.focused_tab = self.current_tab();
        true
    }

    /// Encodes the current tabs into legacy `.kls` format via L0 [`write_legacy_session`].
    pub fn encode_legacy_session_text(&self) -> String {
        let tabs: Vec<SessionTab> = self
            .tab_ids()
            .into_iter()
            .filter_map(|id| self.tabs.get(&id))
            .map(|t| SessionTab {
                subtitles: t
                    .path
                    .as_deref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                video: t.media.video.clone(),
                audio: t.media.audio.clone(),
                keyframes: t.media.keyframes.clone(),
                ..SessionTab::default()
            })
            .collect();
        write_legacy_session("HikariSub 0.1.0-beta.7", true, &tabs)
    }

    /// Helper for creating an in-memory subtitle document for shortcut tests.
    pub fn make_simple_ass(text: &str) -> Document<SharedLine> {
        let raw = format!(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
        );
        Document::new(load_ass(raw.as_bytes()).document)
    }
}

/// GPUI L3 view rendering the document tab bar with roving focus and keyboard context menu trigger.
pub struct TabBarView {
    controller: TabWorkspaceController,
    focus_handle: FocusHandle,
    theme: BuiltinTheme,
    _i18n_sub: Option<Subscription>,
}

impl TabBarView {
    pub fn new(
        controller: TabWorkspaceController,
        theme: BuiltinTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        Self {
            controller,
            focus_handle: cx.focus_handle(),
            theme,
            _i18n_sub,
        }
    }

    pub fn controller(&self) -> &TabWorkspaceController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut TabWorkspaceController {
        &mut self.controller
    }

    fn keystroke_to_bar_key(ks: &Keystroke) -> Option<TabBarFocusKey> {
        match ks.key.as_str() {
            "left" => Some(TabBarFocusKey::Left),
            "right" => Some(TabBarFocusKey::Right),
            _ => None,
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = Self::keystroke_to_bar_key(&event.keystroke) {
            self.controller.handle_tab_bar_key(key);
            cx.notify();
        }
    }
}

impl Focusable for TabBarView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TabBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let roles = builtin_resolved(self.theme, &ThemePicks::default()).roles;
        let bg = colour_to_rgba(roles.panel());
        let fg = colour_to_rgba(roles.text());
        let border = colour_to_rgba(roles.line());
        let active_bg = colour_to_rgba(roles.accent());
        let active_fg = colour_to_rgba(roles.on_accent());
        let current = self.controller.current_tab();

        let mut bar = div()
            .id("document-tab-bar")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(
                cx.listener(|this, _: &ShowFocusedContextMenu, _window, cx| {
                    this.controller.handle_tab_bar_key(TabBarFocusKey::Menu);
                    cx.notify();
                }),
            )
            .flex()
            .flex_row_for(dir)
            .w_full()
            .bg(bg)
            .text_color(fg)
            .border_b_1()
            .border_color(border);

        let loading_label = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).get("documents-loading").into_owned())
            .unwrap_or_else(|| self.controller.i18n().get("documents-loading").into_owned());

        for (idx, title) in self.controller.titles().into_iter().enumerate() {
            let label = if self.controller.is_tab_loading(idx) {
                format!("{title} \u{00B7} {loading_label}")
            } else {
                title
            };
            let mut tab = div()
                .flex_none()
                .whitespace_nowrap()
                .cursor_pointer()
                .px_3()
                .py_1()
                .border_color(border)
                .child(SharedString::from(label));
            tab = if dir.is_rtl() {
                tab.border_l_1()
            } else {
                tab.border_r_1()
            };
            if current == Some(idx) {
                tab = tab.bg(active_bg).text_color(active_fg);
            }
            bar = bar.child(tab);
        }

        bar
    }
}
