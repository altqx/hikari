use gpui_component::input::{InputEvent, InputState};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Global, IntoElement, Pixels, ScrollHandle, SharedString, Size, Subscription, Task,
    Window, px, size,
};
use hikari_a11y::AnnouncementHostHandle;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::{
    DocumentId, DocumentSession, LineId, Selection, SessionDiff, SessionGenerations,
};
use hikari_i18n::FluentArgs;
use hikari_seams::{EditorField, NoopRegexEngine, RegexEngine, TextOffsetSpace};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    ActiveDocumentChanged, ChooseStylesEvent, ChooseStylesPopover, DocumentSessionChanged,
    DocumentSessionEntity, EditorFocusEntity, EditorFocusHandle, FileDialogOutcome, FileDialogRole,
    FileDialogService, I18nEntity, LineSelection, LineText, LocaleChanged, LogNoticeRequest,
    LogSeverity, OpenFolderRequest, PanelDescriptor, PanelRegistration, SearchHits,
    ServiceRegistryGlobal, SettingsChanged, SettingsEntity, SettingsHandle, WorkspaceEntity,
    WorkspaceHandle, dialog_host_for, line_selection, post_notice, set_search_hits,
    shell_window_of, show_line_in_grid,
};
use hikari_subtitle::{LineVisibility, decode_styles};
use hikari_tools::find_replace::{
    FileWrite, FindAnswer, FindCount, FindField, FindLines, FindLog, FindLogKind, FindQuestion,
    FindQuestionKind, FindRecent, FindReplace, FindReplaceHost, FindReplaceSettings, FindResult,
    FindScope, find_replace_from_options, find_replace_options,
};
use hikari_tools::find_replace::{FindInText, FindMatchAt};
use hikari_workspace::{LegacyDirFlags, legacy_dir};
use serde_json::json;

use crate::find_files::{FindFiles, is_regular_file};
use crate::find_questions::{message_notice, question_dialog};

mod results;
mod view;

use results::ResultsList;

/// Runs with the opened document, or `None` when the file wasn't opened.
pub type OpenedFound = Box<dyn FnOnce(Option<DocumentId>, &mut App)>;

/// How the app opens a file from the results list for a window.
pub struct OpenFoundFile(pub fn(PathBuf, WindowId, OpenedFound, &mut App));

impl Global for OpenFoundFile {}

const FIND_PLACEHOLDER: &str = "search-find";
const REPLACE_PLACEHOLDER: &str = "search-replace-with";
const TYPING_PAUSE: Duration = Duration::from_millis(150);

pub const FIND_PANEL_NAME: &str = "search";
pub const SEARCH_COMMAND_ID: &str = "GLOBAL_SEARCH";
pub const FIND_REPLACE_COMMAND_ID: &str = "GLOBAL_FIND_REPLACE";
pub const FIND_NEXT_COMMAND_ID: &str = "GLOBAL_FIND_NEXT";
pub const FIND_PREVIOUS_COMMAND_ID: &str = "GLOBAL_FIND_PREVIOUS";

fn editor_field_of_role(role: i32, translating: bool) -> Option<EditorField> {
    match role {
        0 => Some(EditorField::Text),
        1 if translating => Some(EditorField::Translation),
        1 => Some(EditorField::Text),
        2 => Some(EditorField::Actor),
        3 => Some(EditorField::Effect),
        _ => None,
    }
}

struct PendingShowLine {
    document: DocumentId,
    line: LineId,
    keep_selection: bool,
    field: Option<EditorField>,
    utf16: Range<usize>,
}

struct ReadOnlyFindHost<'a> {
    current: Option<DocumentId>,
    order: Vec<DocumentId>,
    names: BTreeMap<DocumentId, Vec<u8>>,
    sessions: BTreeMap<DocumentId, &'a DocumentSession>,
}

impl<'a> ReadOnlyFindHost<'a> {
    fn from_workspace(workspace: &'a WorkspaceEntity, cx: &'a App) -> Self {
        let current = workspace.active_document();
        let order = workspace.open_documents().to_vec();
        let mut names = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        let untitled = crate::with_app_i18n(cx, |rt| rt.get("export-untitled").into_owned());
        for &id in &order {
            let name = workspace
                .destination(id)
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned().into_bytes())
                .unwrap_or_else(|| format!("{untitled} {}", id.0).into_bytes());
            names.insert(id, name);
            if let Some(session) = workspace.session(id, cx) {
                sessions.insert(id, session);
            }
        }
        Self {
            current,
            order,
            names,
            sessions,
        }
    }
}

impl FindReplaceHost for ReadOnlyFindHost<'_> {
    fn current_id(&self) -> Option<DocumentId> {
        self.current
    }

    fn tab_ids(&self) -> Vec<DocumentId> {
        self.order.clone()
    }

    fn tab_name(&self, id: DocumentId) -> Option<Vec<u8>> {
        self.names.get(&id).cloned()
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&id).copied()
    }

    fn session_mut(&mut self, _id: DocumentId) -> Option<&mut DocumentSession> {
        None
    }

    fn ask(&mut self, _question: FindQuestion, _expects_answer: bool) -> Option<FindAnswer> {
        None
    }

    fn log_line(&mut self, _line: FindLog) {}

    fn recent_added(&mut self, _settings: &FindReplaceSettings) {}

    fn show_line(
        &mut self,
        _document: DocumentId,
        _line: LineId,
        _keep_selection: bool,
        _role: i32,
        _start: usize,
        _end: usize,
    ) {
    }

    fn changed(&mut self, _document: DocumentId) {}

    fn list_files(
        &mut self,
        _folder: &[u8],
        _filter: &[u8],
        _subfolders: bool,
        _hidden: bool,
    ) -> Option<Vec<Vec<u8>>> {
        None
    }

    fn read_file(&mut self, _path: &[u8]) -> Option<Vec<u16>> {
        None
    }

    fn file_exists(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn backup_file(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn write_file(&mut self, _path: &[u8], _text: &[u16]) -> FileWrite {
        FileWrite::Failed
    }

    fn rewriting_damages(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn open_file(&mut self, _path: &[u8]) -> Option<Option<DocumentId>> {
        None
    }
}

struct WorkspaceFindHost {
    current: Option<DocumentId>,
    reference: Option<DocumentId>,
    order: Vec<DocumentId>,
    names: BTreeMap<DocumentId, Vec<u8>>,
    destinations: Vec<(DocumentId, PathBuf)>,
    sessions: BTreeMap<DocumentId, DocumentSession>,
    taken_at: BTreeMap<DocumentId, SessionGenerations>,
    dirty: BTreeSet<DocumentId>,
    shown_in_current: Option<HashSet<LineId>>,
    hidden_lines_count: bool,
    files: FindFiles,
    shows: Vec<PendingShowLine>,
    outcome: FindOutcome,
}

#[derive(Default)]
struct FindOutcome {
    questions: Vec<FindQuestion>,
    logs: Vec<FindLog>,
    recent_updated: bool,
    finished: bool,
    open: Option<PathBuf>,
}

impl WorkspaceFindHost {
    fn take_from_workspace(workspace: &Entity<WorkspaceEntity>, cx: &mut App) -> Self {
        let destinations = {
            let ws = workspace.read(cx);
            ws.documents()
                .into_iter()
                .filter_map(|id| Some((id, ws.destination(id)?.to_path_buf())))
                .collect()
        };
        let hidden_lines_count = cx.try_global::<SettingsHandle>().is_some_and(|settings| {
            settings
                .0
                .read(cx)
                .boolean(ids::GRID_IGNORE_FILTERING, WindowId(0))
        });
        let shown_in_current = if hidden_lines_count {
            None
        } else {
            crate::shown_lines(cx)
        };
        let (current, reference, order, names, entities) = {
            let ws = workspace.read(cx);
            let current = ws.active_document();
            let order = ws.open_documents().to_vec();
            let mut names = BTreeMap::new();
            let mut entities = Vec::new();
            let untitled = crate::with_app_i18n(cx, |rt| rt.get("export-untitled").into_owned());
            for &id in &order {
                let name = ws
                    .destination(id)
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned().into_bytes())
                    .unwrap_or_else(|| format!("{untitled} {}", id.0).into_bytes());
                names.insert(id, name);
                if let Some(ent) = ws.session_entity(id) {
                    entities.push((id, ent));
                }
            }
            (current, ws.reference(), order, names, entities)
        };
        let mut sessions = BTreeMap::new();
        let mut taken_at = BTreeMap::new();
        for (id, ent) in entities {
            let (session, generations) = ent.update(cx, |doc, _| doc.take_session());
            sessions.insert(id, session);
            taken_at.insert(id, generations);
        }
        Self {
            current,
            reference,
            order,
            names,
            destinations,
            sessions,
            taken_at,
            dirty: BTreeSet::new(),
            shown_in_current,
            hidden_lines_count,
            files: FindFiles::new(replace_backup_folder(cx)),
            shows: Vec::new(),
            outcome: FindOutcome::default(),
        }
    }

    fn flush_to_workspace(
        self,
        workspace: &Entity<WorkspaceEntity>,
        editor_focus: &Entity<EditorFocusEntity>,
        cx: &mut App,
    ) -> FindOutcome {
        for (id, session) in self.sessions {
            if let Some(entity) = workspace.read(cx).session_entity(id) {
                let before = self.taken_at[&id];
                entity.update(cx, |doc, cx| doc.return_session(session, before, cx));
            }
        }
        for show in self.shows {
            let _ = workspace.update(cx, |ws, cx| ws.set_active(show.document, cx));
            if let Some(entity) = workspace.read(cx).session_entity(show.document) {
                entity.update(cx, |doc, cx| {
                    let mut selected = if show.keep_selection {
                        doc.selection().selected.clone()
                    } else {
                        BTreeSet::new()
                    };
                    selected.insert(show.line);
                    doc.set_selection(
                        Selection {
                            active: Some(show.line),
                            selected,
                            anchor: Some(show.line),
                            extent: Some(show.line),
                        },
                        cx,
                    );
                });
            }
            show_line_in_grid(show.document, show.line, cx);
            if let Some(field) = show.field {
                editor_focus.update(cx, |focus, cx| {
                    focus.select_only(None, field, Some(show.utf16), TextOffsetSpace::RawUtf16, cx);
                });
            }
        }
        self.outcome
    }
}

impl FindReplaceHost for WorkspaceFindHost {
    fn current_id(&self) -> Option<DocumentId> {
        self.current
    }

    fn tab_ids(&self) -> Vec<DocumentId> {
        self.order.clone()
    }

    fn tab_name(&self, id: DocumentId) -> Option<Vec<u8>> {
        self.names.get(&id).cloned()
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&id)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.dirty.insert(id);
        self.sessions.get_mut(&id)
    }

    fn is_protected(&self, id: DocumentId) -> bool {
        self.reference == Some(id) || self.session(id).is_some_and(DocumentSession::is_protected)
    }

    fn ask(&mut self, question: FindQuestion, _expects_answer: bool) -> Option<FindAnswer> {
        self.outcome.questions.push(question);
        None
    }

    fn action_line_visible(&self, id: DocumentId, line: LineId) -> bool {
        if self.hidden_lines_count {
            return true;
        }
        match &self.shown_in_current {
            Some(shown) if self.current == Some(id) => shown.contains(&line),
            _ => self
                .sessions
                .get(&id)
                .and_then(|session| session.document().line(line))
                .is_none_or(|line| line.visibility != LineVisibility::Hidden),
        }
    }

    fn finished(&mut self) {
        self.outcome.finished = true;
    }

    fn log_line(&mut self, line: FindLog) {
        self.outcome.logs.push(line);
    }

    fn recent_added(&mut self, _settings: &FindReplaceSettings) {
        self.outcome.recent_updated = true;
    }

    fn show_line(
        &mut self,
        document: DocumentId,
        line: LineId,
        keep_selection: bool,
        role: i32,
        start: usize,
        end: usize,
    ) {
        let translating = self
            .sessions
            .get(&document)
            .is_some_and(|session| session.document().script_info(b"TLMode") == Some(b"Yes"));
        self.shows.push(PendingShowLine {
            document,
            line,
            keep_selection,
            field: editor_field_of_role(role, translating),
            utf16: start..end,
        });
    }

    fn changed(&mut self, document: DocumentId) {
        self.dirty.insert(document);
    }

    fn list_files(
        &mut self,
        folder: &[u8],
        filter: &[u8],
        subfolders: bool,
        hidden: bool,
    ) -> Option<Vec<Vec<u8>>> {
        let shown = if hidden {
            LegacyDirFlags::HIDDEN
        } else {
            LegacyDirFlags::default()
        };
        let listing = FolderListing {
            pattern: String::from_utf8_lossy(filter).trim_start().to_owned(),
            shown,
            subfolders,
        };
        let root = path_of(folder);
        root.is_dir().then(|| {
            let mut files = Vec::new();
            listing.collect(&root, 0, &mut files);
            files
        })
    }

    fn read_file(&mut self, path: &[u8]) -> Option<Vec<u16>> {
        Some(self.files.read(&path_of(path))?.encode_utf16().collect())
    }

    fn file_exists(&mut self, path: &[u8]) -> bool {
        is_regular_file(&path_of(path))
    }

    fn backup_file(&mut self, path: &[u8]) -> bool {
        self.files.back_up(&path_of(path))
    }

    fn write_file(&mut self, path: &[u8], text: &[u16]) -> FileWrite {
        self.files
            .write(&path_of(path), &String::from_utf16_lossy(text))
    }

    fn rewriting_damages(&mut self, path: &[u8]) -> bool {
        self.files.rewriting_damages(&path_of(path))
    }

    fn read_native(&mut self, path: &[u8]) -> Option<DocumentSession> {
        self.files.read_native(&path_of(path))
    }

    fn write_native(&mut self, path: &[u8], document: &DocumentSession) -> bool {
        self.files.write_native(&path_of(path), document.document())
    }

    fn open_file(&mut self, path: &[u8]) -> Option<Option<DocumentId>> {
        let path = path_of(path);
        let wanted = path.canonicalize().ok();
        let shown_in = wanted.and_then(|wanted| {
            self.destinations
                .iter()
                .find(|(_, open)| open.canonicalize().is_ok_and(|open| open == wanted))
        });
        if let Some(&(document, _)) = shown_in {
            return Some(Some(document));
        }
        self.outcome.open = Some(path);
        None
    }
}

const MAX_SEARCH_DEPTH: usize = 64;
const MAX_SEARCH_FILES: usize = 50_000;

fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

fn replace_backup_folder(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    Some(
        settings
            .settings_file_path()?
            .with_file_name("ReplaceBackup"),
    )
}

fn log_notice(log: &FindLog, cx: &App) -> Option<LogNoticeRequest> {
    let (severity, title, text) = match log.kind {
        FindLogKind::InvalidRegex => (
            LogSeverity::Error,
            "search-find",
            "search-invalid-regular-expression",
        ),
        FindLogKind::MatchError => (
            LogSeverity::Warning,
            "search-find",
            "search-failed-to-find-match-for",
        ),
        FindLogKind::LineEdited => (
            LogSeverity::Warning,
            "search-find",
            "search-line-cannot-be-replaced-because",
        ),
        FindLogKind::CannotBackUp => (LogSeverity::Warning, "search-find", "search-cannot-back-up"),
        FindLogKind::CannotKeepBytes => (
            LogSeverity::Error,
            "search-replace-in-files-0680b145",
            "search-file-has-bytes-it-would-lose",
        ),
        FindLogKind::SavedAsUtf8 => (
            LogSeverity::Warning,
            "search-replace-in-files-0680b145",
            "search-file-saved-as-utf-8",
        ),
        FindLogKind::CannotWrite => (
            LogSeverity::Error,
            "search-replace-in-files-0680b145",
            "search-cannot-write-file-it-was",
        ),
        FindLogKind::LinesLocked => (
            LogSeverity::Warning,
            "search-replace-in-files-0680b145",
            "search-lines-locked",
        ),
        FindLogKind::ReplaceHidden => return None,
    };
    let mut args = FluentArgs::new();
    args.set("arg1", String::from_utf8_lossy(&log.first).into_owned());
    args.set("arg2", String::from_utf8_lossy(&log.second).into_owned());
    Some(crate::with_app_i18n(cx, |i18n| {
        LogNoticeRequest::new(severity, i18n.get(title), i18n.format(text, &args))
    }))
}

struct FolderListing {
    pattern: String,
    shown: LegacyDirFlags,
    subfolders: bool,
}

impl FolderListing {
    fn entries(&self, folder: &Path, pattern: &str, kind: LegacyDirFlags) -> Vec<PathBuf> {
        let mut entries =
            legacy_dir::entries(folder, pattern, kind | self.shown).unwrap_or_default();
        entries.retain(|path| !path.is_symlink());
        entries.sort_by_cached_key(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
        });
        entries
    }

    fn collect(&self, folder: &Path, depth: usize, files: &mut Vec<Vec<u8>>) {
        if depth > MAX_SEARCH_DEPTH {
            return;
        }
        if self.subfolders {
            for subfolder in self.entries(folder, "", LegacyDirFlags::DIRS) {
                self.collect(&subfolder, depth + 1, files);
            }
        }
        for file in self.entries(folder, &self.pattern, LegacyDirFlags::FILES) {
            if files.len() >= MAX_SEARCH_FILES {
                return;
            }
            files.push(file.to_string_lossy().into_owned().into_bytes());
        }
    }
}

fn find_recent_from_settings(settings: &SettingsEntity) -> FindRecent {
    FindRecent {
        finds: settings
            .list(ids::FIND_RECENT_FINDS, WindowId(0))
            .into_iter()
            .map(String::into_bytes)
            .collect(),
        replacements: settings
            .list(ids::FIND_RECENT_REPLACEMENTS, WindowId(0))
            .into_iter()
            .map(String::into_bytes)
            .collect(),
        filters: settings
            .list(ids::FIND_IN_SUBS_RECENT_FILTERS, WindowId(0))
            .into_iter()
            .map(String::into_bytes)
            .collect(),
        paths: settings
            .list(ids::FIND_IN_SUBS_RECENT_PATHS, WindowId(0))
            .into_iter()
            .map(String::into_bytes)
            .collect(),
    }
}

fn affects_find_replace(event: &SettingsChanged) -> bool {
    event.full_reload
        || event.changed_ids.iter().any(|id| {
            matches!(
                *id,
                ids::FIND_OPTIONS
                    | ids::FIND_STYLES
                    | ids::FIND_RECENT_FINDS
                    | ids::FIND_RECENT_REPLACEMENTS
                    | ids::FIND_IN_SUBS_RECENT_FILTERS
                    | ids::FIND_IN_SUBS_RECENT_PATHS
            )
        })
}

#[derive(Clone)]
struct Fields {
    find: Entity<InputState>,
    replace: Entity<InputState>,
    folder: Entity<InputState>,
    filters: Entity<InputState>,
}

#[derive(Clone, Copy)]
enum RecentField {
    Find,
    Replace,
}

/// Interactive L3 GPUI Find & Replace sidebar panel backed by `hikari_tools::find_replace::FindReplace`
/// and `ServiceRegistryGlobal::regex_engine()`.
pub struct FindReplacePanelView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    editor_focus: Entity<EditorFocusEntity>,

    engine: FindReplace,
    opts: FindReplaceSettings,
    options_shown: bool,
    options_scroll: ScrollHandle,
    opened: bool,
    results_closed: bool,
    results_list: ResultsList,
    size: Size<Pixels>,
    texts_are_old: bool,
    recent_at: [Option<usize>; 2],
    styles_chooser: Option<Entity<ChooseStylesPopover>>,
    styles_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    _styles_sub: Option<Subscription>,
    pattern_error: String,
    count: FindCount,
    count_is_old: bool,
    count_after: Duration,
    count_wait: Option<Task<()>>,
    host_window: Option<AnyWindowHandle>,
    focus_in: Option<(AnyWindowHandle, Subscription)>,
    found_selection: Option<LineSelection>,
    // MUST KILL: set by a question, makes the next activation keep the Find text
    skip_activation: bool,
    pending_self_writes: usize,
    fields: Option<Fields>,
    field_subs: Vec<Subscription>,
    _i18n_sub: Subscription,
    _settings_sub: Subscription,
    _hits_sub: Subscription,
    _document_sub: Subscription,
    _session_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for FindReplacePanelView {}

impl Focusable for FindReplacePanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FindReplacePanelView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        editor_focus: Entity<EditorFocusEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let regex_engine: Arc<dyn RegexEngine> = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|s| s.regex_engine().clone())
            .unwrap_or_else(|| Arc::new(NoopRegexEngine));
        let (opts, recent) = {
            let store = settings.read(cx);
            let mut opts =
                find_replace_from_options(store.integer(ids::FIND_OPTIONS, WindowId(0)) as i32);
            opts.styles = store.text(ids::FIND_STYLES, WindowId(0)).into_bytes();
            let recent = find_recent_from_settings(store);
            (opts, recent)
        };
        let mut engine = FindReplace::new(regex_engine);
        engine.set_recent(recent);
        let _i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify());
        let _settings_sub = cx.subscribe(&settings, |this, entity, event: &SettingsChanged, cx| {
            if !affects_find_replace(event) {
                return;
            }
            if this.pending_self_writes > 0 {
                this.pending_self_writes = this.pending_self_writes.saturating_sub(1);
                return;
            }
            this.sync_from_settings(entity.read(cx), event);
            this.refresh_probe(cx);
            cx.notify();
        });
        let _document_sub = cx.subscribe(&workspace, |this, _, _: &ActiveDocumentChanged, cx| {
            this.engine.reset();
            this.follow_document(cx);
        });
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            workspace,
            settings,
            i18n,
            editor_focus,
            engine,
            opts,
            options_shown: false,
            options_scroll: ScrollHandle::new(),
            opened: false,
            results_closed: false,
            results_list: ResultsList::new(cx),
            size: Size::default(),
            texts_are_old: false,
            recent_at: [None; 2],
            styles_chooser: None,
            styles_anchor: Rc::default(),
            _styles_sub: None,
            pattern_error: String::new(),
            count: FindCount::default(),
            count_is_old: false,
            count_after: TYPING_PAUSE,
            count_wait: None,
            host_window: None,
            focus_in: None,
            found_selection: None,
            skip_activation: false,
            pending_self_writes: 0,
            fields: None,
            field_subs: Vec::new(),
            _i18n_sub,
            _settings_sub,
            _hits_sub: cx.on_release(|_, cx| set_search_hits(None, cx)),
            _document_sub,
            _session_sub: None,
        };
        this.follow_document(cx);
        this
    }

    /// Asks its questions over `window`, the shell window that holds the panel.
    pub fn in_window(mut self, window: AnyWindowHandle) -> Self {
        self.host_window = Some(window);
        self
    }

    fn follow_document(&mut self, cx: &mut Context<Self>) {
        self._session_sub = self
            .workspace
            .read(cx)
            .active_session_entity()
            .map(|session| {
                cx.subscribe(&session, |this, _, event: &DocumentSessionChanged, cx| {
                    if this.count_depends_on(&event.diff) {
                        this.recount_soon(cx);
                    }
                })
            });
        self.recount_soon(cx);
    }

    fn count_depends_on(&self, change: &SessionDiff) -> bool {
        let only_some_lines =
            self.opts.scope == FindScope::Document && self.opts.lines != FindLines::All;
        !self.opts.find.is_empty() && (change.document || (change.selection && only_some_lines))
    }

    fn recount_soon(&mut self, cx: &mut Context<Self>) {
        self.recount_after(TYPING_PAUSE, cx);
    }

    fn recount_now(&mut self, cx: &mut Context<Self>) {
        self.recount_after(Duration::ZERO, cx);
    }

    fn recount_after(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.count_after = wait;
        self.count_is_old = true;
        self.count_wait = None;
        cx.notify();
    }

    fn recount_while_shown(&mut self, cx: &mut Context<Self>) {
        if !self.count_is_old || self.count_wait.is_some() {
            return;
        }
        let wait = self.count_after;
        self.count_wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_probe(cx);
                cx.notify();
            });
        }));
    }

    fn sync_from_settings(&mut self, settings: &SettingsEntity, event: &SettingsChanged) {
        let decoded =
            find_replace_from_options(settings.integer(ids::FIND_OPTIONS, WindowId(0)) as i32);
        self.opts.field = decoded.field;
        self.opts.lines = decoded.lines;
        self.opts.match_case = decoded.match_case;
        self.opts.regex = decoded.regex;
        self.opts.match_at = decoded.match_at;
        self.opts.in_text = decoded.in_text;
        self.opts.include_comments = decoded.include_comments;
        self.opts.subfolders = decoded.subfolders;
        self.opts.hidden_folders = decoded.hidden_folders;
        if event.full_reload || event.changed_ids.contains(&ids::FIND_STYLES) {
            self.opts.styles = settings.text(ids::FIND_STYLES, WindowId(0)).into_bytes();
        }
        self.engine.set_recent(find_recent_from_settings(settings));
    }

    pub fn recent(&self) -> &FindRecent {
        self.engine.recent()
    }

    pub fn replace_shown(&self) -> bool {
        self.opts.replace_shown
    }

    pub fn options_shown(&self) -> bool {
        self.options_shown
    }

    pub fn results_pane_visible(&self) -> bool {
        self.engine.results_shown() && !self.results_closed
    }

    pub fn settings(&self) -> &FindReplaceSettings {
        &self.opts
    }

    pub fn find_text(&self) -> String {
        String::from_utf8_lossy(&self.opts.find).into_owned()
    }

    pub fn replace_text(&self) -> String {
        String::from_utf8_lossy(&self.opts.replace).into_owned()
    }

    pub fn find_enabled(&self) -> bool {
        !self.opts.find.is_empty() && self.pattern_error.is_empty() && !self.engine.busy()
    }

    /// Whether a question is waiting for its answer.
    pub fn busy(&self) -> bool {
        self.engine.busy()
    }

    fn count_text(&self, cx: &App) -> SharedString {
        let i18n = self.i18n.read(cx).runtime();
        if self.opts.find.is_empty() || self.opts.scope == FindScope::Folder {
            SharedString::default()
        } else if !self.pattern_error.is_empty() || self.count.total == 0 {
            i18n.get("search-no-matches").into_owned().into()
        } else if self.count.current > 0 {
            let mut args = FluentArgs::new();
            args.set("arg1", self.count.current as i64);
            args.set("arg2", self.count.total as i64);
            i18n.format("search-of", &args).into()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", self.count.total as i64);
            i18n.format("search-match-es", &args).into()
        }
    }

    fn spoken_count(&self, cx: &App) -> SharedString {
        if self.count.current == 0 || !self.pattern_error.is_empty() {
            return self.count_text(cx);
        }
        let mut args = FluentArgs::new();
        args.set("arg1", self.count.current as i64);
        args.set("count", self.count.total as i64);
        self.i18n
            .read(cx)
            .format("search-of-match-es", &args)
            .into()
    }

    fn style_names(&self) -> Vec<String> {
        String::from_utf8_lossy(&self.opts.styles)
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn results(&self) -> &[FindResult] {
        self.engine.results()
    }

    pub fn open_find(&mut self, with_replace: bool, cx: &mut Context<Self>) {
        if with_replace {
            self.opts.replace_shown = true;
        }
        if !std::mem::replace(&mut self.opened, true) {
            self.fill_in_last_search();
        }
        self.results_closed = false;
        self.adopt_selection(cx);
        self.recount_soon(cx);
    }

    fn fill_in_last_search(&mut self) {
        let recent = self.engine.recent();
        let last = |list: &[Vec<u8>]| list.first().cloned().unwrap_or_default();
        self.opts.find = last(&recent.finds);
        self.opts.replace = last(&recent.replacements);
        self.opts.filters = last(&recent.filters);
        self.opts.folder = last(&recent.paths);
    }

    fn shell_window(&self, cx: &App) -> WindowId {
        self.host_window
            .and_then(|window| shell_window_of(window.window_id(), cx))
            .unwrap_or(WindowId(0))
    }

    fn editor_selection(&self, cx: &App) -> Option<LineSelection> {
        let window = self.shell_window(cx);
        [LineText::Edited, LineText::Original]
            .into_iter()
            .filter_map(|text| line_selection(window, text, cx))
            .find(|selection| !selection.shown_utf16.is_empty())
    }

    fn adopt_selection(&mut self, cx: &App) {
        let Some(selection) = self.editor_selection(cx) else {
            return;
        };
        if self.found_selection.as_ref() == Some(&selection) {
            return;
        }
        self.engine.selection_adopted();
        if selection.shown_text.to_lowercase() != self.find_text().to_lowercase() {
            self.opts.find = selection.shown_text.into_bytes();
        }
    }

    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown_in = window.window_handle();
        if matches!(&self.focus_in, Some((followed, _)) if *followed == shown_in) {
            return;
        }
        let focus_in = cx.on_focus_in(&self.focus_handle, window, Self::activated);
        self.focus_in = Some((shown_in, focus_in));
    }

    fn activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.skip_activation) {
            return;
        }
        self.adopt_selection(cx);
        self.show_texts(window, cx);
        self.recount_soon(cx);
    }

    fn show_texts(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else {
            return;
        };
        for (field, text) in [
            (&fields.find, &self.opts.find),
            (&fields.replace, &self.opts.replace),
            (&fields.folder, &self.opts.folder),
            (&fields.filters, &self.opts.filters),
        ] {
            let text = String::from_utf8_lossy(text).into_owned();
            if field.read(cx).value() != text.as_str() {
                field.update(cx, |field, cx| field.set_value(text, window, cx));
            }
        }
    }

    fn fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Fields {
        if let Some(fields) = self.fields.clone() {
            self.translate_placeholders(&fields, window, cx);
            return fields;
        }
        let mut field = |placeholder: Option<&str>,
                         typed: fn(&mut Self, &str, &mut Context<Self>)| {
            let placeholder = placeholder
                .map(|key| self.i18n.read(cx).get(key).into_owned())
                .unwrap_or_default();
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            self.field_subs.push(cx.subscribe(
                &state,
                move |this, field, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = field.read(cx).value().to_string();
                        typed(this, &text, cx);
                    }
                },
            ));
            state
        };
        let fields = Fields {
            find: field(Some(FIND_PLACEHOLDER), |this, text, cx| {
                this.recent_at = [None; 2];
                this.set_find_text(text, cx);
            }),
            replace: field(Some(REPLACE_PLACEHOLDER), |this, text, cx| {
                this.recent_at = [None; 2];
                this.set_replace_text(text, cx);
            }),
            folder: field(None, Self::set_folder),
            filters: field(None, Self::set_filters),
        };
        self.fields = Some(fields.clone());
        self.show_texts(window, cx);
        fields
    }

    fn translate_placeholders(&self, fields: &Fields, window: &mut Window, cx: &mut Context<Self>) {
        for (field, key) in [
            (&fields.find, FIND_PLACEHOLDER),
            (&fields.replace, REPLACE_PLACEHOLDER),
        ] {
            let text = self.i18n.read(cx).get(key).into_owned();
            if field.read(cx).presentation().placeholder().as_ref() != text {
                field.update(cx, |field, cx| field.set_placeholder(text, window, cx));
            }
        }
    }

    fn has_focus(&self, field: RecentField, window: &Window, cx: &App) -> bool {
        self.fields.as_ref().is_some_and(|fields| {
            let state = match field {
                RecentField::Find => &fields.find,
                RecentField::Replace => &fields.replace,
            };
            state.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    fn step_recent(
        &mut self,
        field: RecentField,
        older: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recent = self.engine.recent();
        let (list, text) = match field {
            RecentField::Find => (&recent.finds, &mut self.opts.find),
            RecentField::Replace => (&recent.replacements, &mut self.opts.replace),
        };
        let at = &mut self.recent_at[field as usize];
        *at = match (*at, older) {
            (None, false) | (Some(0), false) => None,
            (None, true) => Some(0),
            (Some(at), true) => Some(at + 1),
            (Some(at), false) => Some(at - 1),
        };
        if let Some(last) = list.len().checked_sub(1) {
            *at = at.map(|at| at.min(last));
        } else {
            *at = None;
        }
        if let Some(entry) = at.and_then(|at| list.get(at)) {
            text.clone_from(entry);
            self.show_texts(window, cx);
            self.recount_soon(cx);
        }
    }

    fn choose_styles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.workspace.read(cx).active_session_entity() else {
            return;
        };
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let (names, counts) = {
            let document = session.read(cx).document();
            let names: Vec<String> = decode_styles(document)
                .iter()
                .map(|style| text(&style.name))
                .collect();
            let mut counts: BTreeMap<String, usize> =
                names.iter().map(|name| (name.clone(), 0)).collect();
            for line in document.lines() {
                *counts.entry(text(&line.style)).or_default() += 1;
            }
            (names, counts)
        };
        let checked = self.style_names();
        let chooser = match self.styles_chooser.clone() {
            Some(chooser) => chooser,
            None => {
                let i18n = self.i18n.clone();
                let chooser = cx.new(|cx| ChooseStylesPopover::new(i18n, window, cx));
                self._styles_sub = Some(cx.subscribe(
                    &chooser,
                    |this, _, event: &ChooseStylesEvent, cx| {
                        let (ChooseStylesEvent::Changed(names)
                        | ChooseStylesEvent::Reverted(names)
                        | ChooseStylesEvent::Acted(names)) = event;
                        this.set_styles_filter(&names.join(","), cx);
                    },
                ));
                self.styles_chooser = Some(chooser.clone());
                chooser
            }
        };
        let anchor = self.styles_anchor.get();
        chooser.update(cx, |chooser, cx| {
            chooser.open_for(anchor, names, checked, counts, None, window, cx);
        });
        cx.notify();
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let Some(service) = cx.try_global::<FileDialogService>() else {
            return;
        };
        let backend = Arc::clone(service.backend());
        self.skip_activation = true;
        let typed = path_of(&self.opts.folder);
        let initial = if typed.is_dir() {
            typed
        } else {
            std::env::current_dir().unwrap_or_default()
        };
        let title = "search-choose-folder-59b82299";
        let prompt = self.i18n.read(cx).get(title).into_owned();
        let panel = cx.weak_entity();
        backend.open_folders(
            OpenFolderRequest {
                role: FileDialogRole::Custom("findFolder"),
                prompt_ftl: title.into(),
                multiple: false,
                initial_dir: Some(initial.clone()),
            },
            initial,
            prompt.into(),
            cx,
            Box::new(move |outcome, cx| {
                if let FileDialogOutcome::Selected(paths) = outcome
                    && let Some(folder) = paths.first()
                {
                    let _ = panel.update(cx, |this, cx| {
                        this.set_folder(&folder.to_string_lossy(), cx);
                        this.texts_are_old = true;
                    });
                }
            }),
        );
    }

    pub fn focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let find = self.fields(window, cx).find;
        self.show_texts(window, cx);
        find.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
    }

    pub fn set_find_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.opts.find = text.as_bytes().to_vec();
        self.recount_soon(cx);
    }

    pub fn set_replace_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.opts.replace = text.as_bytes().to_vec();
        cx.notify();
    }

    pub fn set_regex(&mut self, regex: bool, cx: &mut Context<Self>) {
        self.opts.regex = regex;
        self.save_options(cx);
        self.recount_now(cx);
    }

    pub fn toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.set_regex(!self.opts.regex, cx);
    }

    pub fn set_match_case(&mut self, match_case: bool, cx: &mut Context<Self>) {
        self.opts.match_case = match_case;
        self.save_options(cx);
        self.recount_now(cx);
    }

    pub fn toggle_match_case(&mut self, cx: &mut Context<Self>) {
        self.set_match_case(!self.opts.match_case, cx);
    }

    pub fn set_field(&mut self, field: FindField, cx: &mut Context<Self>) {
        self.opts.field = field;
        self.save_options(cx);
        self.recount_now(cx);
    }

    pub fn set_lines(&mut self, lines: FindLines, cx: &mut Context<Self>) {
        self.opts.lines = lines;
        self.engine.reset();
        self.save_options(cx);
        self.recount_now(cx);
    }

    pub fn set_include_comments(&mut self, include: bool, cx: &mut Context<Self>) {
        self.opts.include_comments = include;
        self.save_options(cx);
        self.recount_now(cx);
    }

    pub fn set_scope(&mut self, scope: FindScope, cx: &mut Context<Self>) {
        self.opts.scope = scope;
        self.recount_now(cx);
    }

    pub fn set_styles_filter(&mut self, styles: &str, cx: &mut Context<Self>) {
        self.opts.styles = styles.as_bytes().to_vec();
        self.save_options(cx);
        self.recount_soon(cx);
    }

    pub fn toggle_options(&mut self, cx: &mut Context<Self>) {
        self.options_shown = !self.options_shown;
        cx.notify();
    }

    fn set_in_text(&mut self, in_text: FindInText, cx: &mut Context<Self>) {
        self.opts.in_text = in_text;
        self.save_options(cx);
        self.recount_now(cx);
    }

    fn set_match_at(&mut self, match_at: FindMatchAt, cx: &mut Context<Self>) {
        self.opts.match_at = match_at;
        self.save_options(cx);
        self.recount_now(cx);
    }

    pub fn set_subfolders(&mut self, on: bool, cx: &mut Context<Self>) {
        self.opts.subfolders = on;
        self.save_options(cx);
        cx.notify();
    }

    fn set_hidden_folders(&mut self, on: bool, cx: &mut Context<Self>) {
        self.opts.hidden_folders = on;
        self.save_options(cx);
        cx.notify();
    }

    pub fn set_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.opts.folder = folder.as_bytes().to_vec();
        cx.notify();
    }

    pub fn set_filters(&mut self, filters: &str, cx: &mut Context<Self>) {
        self.opts.filters = filters.as_bytes().to_vec();
        cx.notify();
    }

    pub fn close_results(&mut self, cx: &mut Context<Self>) {
        self.results_closed = true;
        cx.notify();
    }

    fn publish_hits(&mut self, cx: &mut Context<Self>) {
        let lines = std::mem::take(&mut self.count.lines);
        let document = self.workspace.read(cx).active_document();
        let hits = document
            .filter(|_| !lines.is_empty())
            .map(|document| SearchHits { document, lines });
        set_search_hits(hits, cx);
    }

    pub fn refresh_probe(&mut self, cx: &mut Context<Self>) {
        self.count_is_old = false;
        self.count_wait = None;
        let before = self.spoken_count(cx);
        let mut host = ReadOnlyFindHost::from_workspace(self.workspace.read(cx), cx);
        self.pattern_error = self.engine.pattern_error(&mut host, &self.opts);
        self.count = if self.pattern_error.is_empty() && !self.opts.find.is_empty() {
            self.engine.count(&mut host, &self.opts)
        } else {
            FindCount::default()
        };
        self.publish_hits(cx);
        let now = self.spoken_count(cx);
        if now != before
            && let Some(announcements) = cx.try_global::<AnnouncementHostHandle>()
        {
            let announcements = announcements.0.clone();
            announcements.update(cx, |host, cx| host.announce_polite(now, cx));
        }
    }

    fn run_with_host(
        &mut self,
        cx: &mut Context<Self>,
        op: impl FnOnce(&mut FindReplace, &mut WorkspaceFindHost, &FindReplaceSettings),
    ) {
        let mut host = WorkspaceFindHost::take_from_workspace(&self.workspace, cx);
        let opts = self.opts.clone();
        op(&mut self.engine, &mut host, &opts);
        let showed_a_match = !host.shows.is_empty();
        let outcome = host.flush_to_workspace(&self.workspace, &self.editor_focus, cx);
        if showed_a_match {
            self.remember_found_selection(cx);
        }
        if outcome.finished {
            self.opts.styles = self.engine.window().styles.clone();
        }
        let window = self.shell_window(cx);
        for log in &outcome.logs {
            if let Some(notice) = log_notice(log, cx) {
                post_notice(cx, notice.window(window));
            }
        }
        for question in outcome.questions {
            if question.kind == FindQuestionKind::Message {
                let notice = message_notice(&question, self.i18n.read(cx).runtime());
                post_notice(cx, notice.window(window));
            } else {
                self.ask(&question, cx);
            }
        }
        if outcome.recent_updated {
            self.persist_recent(cx);
        }
        if let Some(path) = outcome.open {
            self.open_found_file(path, window, cx);
        }
        self.refresh_probe(cx);
        cx.notify();
    }

    fn open_found_file(&self, path: PathBuf, window: WindowId, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let then: OpenedFound = Box::new(move |document, cx| {
            let _ = this.update(cx, |this, cx| {
                this.run_with_host(cx, |engine, host, _| {
                    engine.complete_open_file(host, document);
                });
            });
        });
        let open = cx.try_global::<OpenFoundFile>().map(|open| open.0);
        cx.defer(move |cx| match open {
            Some(open) => open(path, window, then, cx),
            None => then(None, cx),
        });
    }

    fn remember_found_selection(&self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| {
                this.found_selection = this.editor_selection(cx);
            });
        });
    }

    fn ask(&mut self, question: &FindQuestion, cx: &mut Context<Self>) {
        let Some(window) = self.host_window else {
            return;
        };
        self.skip_activation = true;
        let this = cx.weak_entity();
        let Some(dialogs) = dialog_host_for(window.window_id(), cx) else {
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| this.answer(FindAnswer::Cancel, cx));
            });
            return;
        };
        let question =
            question_dialog(question, self.i18n.read(cx).runtime(), move |answer, cx| {
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| this.answer(answer, cx));
                });
            });
        dialogs.update(cx, |dialogs, cx| dialogs.open(question, cx));
    }

    /// Answers the question that keeps the panel [`Self::busy`].
    pub fn answer(&mut self, answer: FindAnswer, cx: &mut Context<Self>) {
        self.run_with_host(cx, |engine, host, _| engine.answer(host, answer));
    }

    fn save_options(&mut self, cx: &mut Context<Self>) {
        let bits = i64::from(find_replace_options(&self.opts));
        let styles = String::from_utf8_lossy(&self.opts.styles).into_owned();
        self.write_settings(
            vec![
                (ids::FIND_OPTIONS, SettingValue::Int(bits)),
                (ids::FIND_STYLES, SettingValue::Text(styles)),
            ],
            cx,
        );
    }

    fn write_settings(
        &mut self,
        values: Vec<(&'static str, SettingValue)>,
        cx: &mut Context<Self>,
    ) {
        self.pending_self_writes += 1;
        let written = self
            .settings
            .update(cx, |settings, cx| settings.apply_batch(values, cx));
        if written.is_err() {
            self.pending_self_writes -= 1;
        }
    }

    /// Runs a search as the panel's buttons do, unless a question waits or the pattern is wrong.
    fn run(
        &mut self,
        cx: &mut Context<Self>,
        op: impl FnOnce(&mut FindReplace, &mut WorkspaceFindHost, &FindReplaceSettings),
    ) {
        if self.engine.busy() || !self.pattern_error.is_empty() {
            return;
        }
        self.save_options(cx);
        self.run_with_host(cx, op);
    }

    fn persist_recent(&mut self, cx: &mut Context<Self>) {
        let texts = |list: &[Vec<u8>]| {
            SettingValue::List(
                list.iter()
                    .map(|entry| String::from_utf8_lossy(entry).into_owned())
                    .collect(),
            )
        };
        let recent = self.engine.recent();
        let values = vec![
            (ids::FIND_RECENT_FINDS, texts(&recent.finds)),
            (ids::FIND_RECENT_REPLACEMENTS, texts(&recent.replacements)),
            (ids::FIND_IN_SUBS_RECENT_FILTERS, texts(&recent.filters)),
            (ids::FIND_IN_SUBS_RECENT_PATHS, texts(&recent.paths)),
        ];
        self.write_settings(values, cx);
    }

    /// Finds the next match of the last search, from Edit > Find next.
    pub fn find_next_again(&mut self, cx: &mut Context<Self>) {
        self.run_with_host(cx, |engine, host, _| engine.find_next(host));
    }

    /// Finds the previous match of the last search, from Edit > Find previous.
    pub fn find_previous_again(&mut self, cx: &mut Context<Self>) {
        self.run_with_host(cx, |engine, host, _| engine.find_previous_again(host));
    }

    pub fn find_next(&mut self, cx: &mut Context<Self>) {
        if self.opts.scope == FindScope::Folder {
            self.find_all(cx);
        } else {
            self.run(cx, |engine, host, opts| engine.find(host, opts));
        }
    }

    pub fn find_previous(&mut self, cx: &mut Context<Self>) {
        if self.opts.scope != FindScope::Folder {
            self.run(cx, |engine, host, opts| engine.find_previous(host, opts));
        }
    }

    pub fn find_all(&mut self, cx: &mut Context<Self>) {
        self.results_closed = false;
        self.run(cx, |engine, host, opts| match opts.scope {
            FindScope::Document => engine.find_all_in_current(host, opts),
            FindScope::OpenDocuments => engine.find_in_all_opened(host, opts),
            FindScope::Folder => engine.find_in_files(host, opts),
        });
    }

    pub fn replace(&mut self, cx: &mut Context<Self>) {
        if self.opts.scope == FindScope::Folder {
            self.replace_all(cx);
        } else {
            self.run(cx, |engine, host, opts| engine.replace(host, opts));
        }
    }

    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        self.run(cx, |engine, host, opts| match opts.scope {
            FindScope::Document => engine.replace_all(host, opts),
            FindScope::OpenDocuments => engine.replace_in_all_opened(host, opts),
            FindScope::Folder => engine.replace_in_files(host, opts),
        });
    }
}

impl BasePanel for FindReplacePanelView {
    fn panel_name(&self) -> &'static str {
        FIND_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(FIND_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "replace_shown": self.opts.replace_shown,
            "options_shown": self.options_shown,
        }));
        state
    }
}

impl Panel for FindReplacePanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("search-find").into_owned())
    }
}

pub struct FindReplacePanelRegistration;

impl PanelRegistration for FindReplacePanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("search".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(300.0), px(120.0)),
            toggle_command: Some(SEARCH_COMMAND_ID.into()),
            ..PanelDescriptor::new(FIND_PANEL_NAME, "search-find")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let host_window = window.window_handle();
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let editor_focus = cx
            .try_global::<EditorFocusHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| EditorFocusEntity::new()));
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| {
            FindReplacePanelView::new(workspace, settings, i18n.clone(), editor_focus, cx)
                .in_window(host_window)
        });
        DockPanelEntry::new(meta, entity)
    }
}

pub fn active_document_entity(
    workspace: &Entity<WorkspaceEntity>,
    cx: &App,
) -> Option<Entity<DocumentSessionEntity>> {
    workspace.read(cx).active_session_entity()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const EPISODE: &str = "HikariSub Source 1
include: op.hss

[style One]
font: 72 Gandhi Sans

@k3m5x2qa 1 2
style: One
speaker: One
> One by One

[karaoke r6m2q4za] 5 8
style: One
~ 0 One
";
    const OPENING: &str = "HikariSub Source 1

@b2b3c4d5 0 1
style: One
> One
";

    #[test]
    fn a_search_in_files_changes_only_the_line_text_of_a_hss() {
        let root = std::env::temp_dir().join(format!("hikari-hss-find-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = root.join("project");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("ep.hss"), EPISODE).unwrap();
        fs::write(folder.join("op.hss"), OPENING).unwrap();
        let read = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
        let backups = root.join("ReplaceBackup");
        let mut host = WorkspaceFindHost {
            current: None,
            reference: None,
            order: Vec::new(),
            names: BTreeMap::new(),
            destinations: Vec::new(),
            sessions: BTreeMap::new(),
            taken_at: BTreeMap::new(),
            dirty: BTreeSet::new(),
            shown_in_current: None,
            hidden_lines_count: false,
            files: FindFiles::new(Some(backups.clone())),
            shows: Vec::new(),
            outcome: FindOutcome::default(),
        };
        let mut engine = FindReplace::new(Arc::new(NoopRegexEngine));
        let window = |replace: &str| FindReplaceSettings {
            find: b"One".to_vec(),
            replace: replace.as_bytes().to_vec(),
            replace_shown: true,
            folder: folder.to_string_lossy().into_owned().into_bytes(),
            ..FindReplaceSettings::default()
        };

        engine.find_in_files(&mut host, &window(""));
        let found: Vec<(bool, usize)> = engine
            .results()
            .iter()
            .map(|r| (r.header, r.key_line))
            .collect();
        let in_episode = [(true, 0), (false, 1), (false, 1), (false, 2)];
        assert_eq!(found[..4], in_episode);
        assert_eq!(found[4..], [(true, 0), (false, 0)]);

        engine.replace_checked(&mut host, b"Two");
        let changed = EPISODE
            .replace("One by One", "Two by Two")
            .replace("~ 0 One", "~ 0 Two");
        assert_eq!(read("ep.hss"), changed);
        assert_eq!(read("op.hss"), OPENING.replace("> One", "> Two"));
        assert_eq!(
            fs::read(backups.join("ep.hss")).unwrap(),
            EPISODE.as_bytes()
        );

        fs::write(folder.join("ep.hss"), EPISODE).unwrap();
        engine.replace_in_files(&mut host, &window("Three"));
        engine.answer(&mut host, FindAnswer::Yes);
        let changed = EPISODE
            .replace("One by One", "Three by Three")
            .replace("~ 0 One", "~ 0 Three");
        assert_eq!(read("ep.hss"), changed);

        let not_a_folder = root.join("file");
        fs::write(&not_a_folder, "").unwrap();
        host.files = FindFiles::new(Some(not_a_folder));
        fs::write(folder.join("ep.hss"), EPISODE).unwrap();
        engine.replace_in_files(&mut host, &window("Four"));
        engine.answer(&mut host, FindAnswer::Yes);
        assert_eq!(read("ep.hss"), EPISODE);
        let kept = |log: &FindLog| log.kind == FindLogKind::CannotBackUp;
        assert!(host.outcome.logs.iter().any(kept));
        fs::remove_dir_all(&root).unwrap();
    }
}
