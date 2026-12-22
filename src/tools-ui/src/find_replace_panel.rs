use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, CheckBox, Segment, SegmentedButtons, TextField};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    Render, SharedString, Subscription, Task, Window, div, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::{DocumentId, DocumentSession, LineId, Selection};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_seams::{EditorField, NoopRegexEngine, RegexEngine, TextOffsetSpace};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    ActiveDocumentChanged, DocumentSessionChanged, DocumentSessionEntity, EditorFocusEntity,
    EditorFocusHandle, I18nEntity, LineSelection, LineText, LocaleChanged, LogNoticeRequest,
    LogSeverity, PanelDescriptor, PanelRegistration, ServiceRegistryGlobal, SettingsChanged,
    SettingsEntity, SettingsHandle, TypeRole, UiFontStyled as _, WorkspaceEntity, WorkspaceHandle,
    active_theme, colour_to_rgba, dialog_host_for, line_selection, post_notice, shell_window_of,
};
use hikari_subtitle::LineVisibility;
use hikari_tools::find_replace::{
    FileWrite, FindAnswer, FindCount, FindField, FindLines, FindLog, FindLogKind, FindQuestion,
    FindQuestionKind, FindRecent, FindReplace, FindReplaceHost, FindReplaceSettings, FindResult,
    FindScope, find_replace_from_options, find_replace_options,
};
use hikari_tools::find_replace::{FindInText, FindMatchAt};
use serde_json::json;

use crate::find_files::{FindFiles, is_regular_file};
use crate::find_questions::{message_notice, question_dialog};

const COUNT_DELAY: Duration = Duration::from_millis(150);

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
    sessions: BTreeMap<DocumentId, DocumentSession>,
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
}

impl WorkspaceFindHost {
    fn take_from_workspace(workspace: &Entity<WorkspaceEntity>, cx: &mut App) -> Self {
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
        for (id, ent) in entities {
            let session = ent.update(cx, |doc, cx| {
                doc.update_session(cx, |s| {
                    std::mem::replace(s, DocumentSession::new_empty_ass())
                })
            });
            sessions.insert(id, session);
        }
        Self {
            current,
            reference,
            order,
            names,
            sessions,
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
                entity.update(cx, |doc, cx| {
                    doc.replace_session(session, cx);
                });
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
        let root = PathBuf::from(String::from_utf8_lossy(folder).into_owned());
        let meta = fs::symlink_metadata(&root).ok()?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return None;
        }
        let exts: Vec<String> = String::from_utf8_lossy(filter)
            .split([';', ',', ' '])
            .filter_map(|part| {
                let t = part.trim().trim_start_matches('*').trim_start_matches('.');
                (!t.is_empty()).then(|| t.to_ascii_lowercase())
            })
            .collect();
        let mut out = Vec::new();
        collect_folder_files(&root, &exts, subfolders, hidden, 0, &mut out);
        out.sort();
        Some(out)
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

    fn open_file(&mut self, _path: &[u8]) -> Option<Option<DocumentId>> {
        Some(None)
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
        FindLogKind::ReplaceHidden => return None,
    };
    let mut args = FluentArgs::new();
    args.set("arg1", String::from_utf8_lossy(&log.first).into_owned());
    args.set("arg2", String::from_utf8_lossy(&log.second).into_owned());
    Some(crate::with_app_i18n(cx, |i18n| {
        LogNoticeRequest::new(severity, i18n.get(title), i18n.format(text, &args))
    }))
}

fn collect_folder_files(
    dir: &Path,
    exts: &[String],
    subfolders: bool,
    hidden: bool,
    depth: usize,
    out: &mut Vec<Vec<u8>>,
) {
    if depth > MAX_SEARCH_DEPTH || out.len() >= MAX_SEARCH_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_SEARCH_FILES {
            return;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !hidden && name.starts_with('.') {
            continue;
        }
        if ft.is_dir() {
            if subfolders {
                collect_folder_files(&path, exts, subfolders, hidden, depth + 1, out);
            }
        } else if ft.is_file() {
            let matches = exts.is_empty()
                || path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| exts.iter().any(|want| want.eq_ignore_ascii_case(e)));
            if matches {
                out.push(path.to_string_lossy().into_owned().into_bytes());
            }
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

/// Interactive L3 GPUI Find & Replace sidebar panel backed by `hikari_tools::find_replace::FindReplace`
/// and `ServiceRegistryGlobal::regex_engine()`.
pub struct FindReplacePanelView {
    focus_handle: FocusHandle,
    find_focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    editor_focus: Entity<EditorFocusEntity>,

    engine: FindReplace,
    opts: FindReplaceSettings,
    options_shown: bool,
    opened: bool,
    results_closed: bool,
    folder_focused: bool,
    filters_focused: bool,
    pattern_error: String,
    count: FindCount,
    count_is_old: bool,
    count_wait: Option<Task<()>>,
    host_window: Option<AnyWindowHandle>,
    focus_in: Option<(AnyWindowHandle, Subscription)>,
    found_selection: Option<LineSelection>,
    // MUST KILL: set by a question, makes the next activation keep the Find text
    skip_activation: bool,
    pending_self_writes: usize,
    fields: Option<(Entity<InputState>, Entity<InputState>)>,
    field_subs: Vec<Subscription>,
    _i18n_sub: Subscription,
    _settings_sub: Subscription,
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
            find_focus_handle: cx.focus_handle(),
            workspace,
            settings,
            i18n,
            editor_focus,
            engine,
            opts,
            options_shown: false,
            opened: false,
            results_closed: false,
            folder_focused: false,
            filters_focused: false,
            pattern_error: String::new(),
            count: FindCount {
                total: 0,
                current: 0,
            },
            count_is_old: false,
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
                cx.subscribe(&session, |this, _, _: &DocumentSessionChanged, cx| {
                    this.recount_soon(cx);
                })
            });
        self.recount_soon(cx);
    }

    fn recount_soon(&mut self, cx: &mut Context<Self>) {
        self.count_is_old = true;
        self.count_wait = None;
        cx.notify();
    }

    fn recount_while_shown(&mut self, cx: &mut Context<Self>) {
        if !self.count_is_old || self.count_wait.is_some() {
            return;
        }
        self.count_wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COUNT_DELAY).await;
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

    pub fn find_focus_handle(&self) -> &FocusHandle {
        &self.find_focus_handle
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

    pub fn folder_text(&self) -> String {
        String::from_utf8_lossy(&self.opts.folder).into_owned()
    }

    pub fn filters_text(&self) -> String {
        String::from_utf8_lossy(&self.opts.filters).into_owned()
    }

    pub fn pattern_error(&self) -> &str {
        &self.pattern_error
    }

    pub fn pattern_error_visible(&self) -> bool {
        !self.pattern_error.is_empty()
    }

    pub fn find_enabled(&self) -> bool {
        !self.opts.find.is_empty() && self.pattern_error.is_empty() && !self.engine.busy()
    }

    /// Whether a question is waiting for its answer.
    pub fn busy(&self) -> bool {
        self.engine.busy()
    }

    pub fn count_text(&self) -> String {
        crate::with_bundled_i18n(|rt| self.count_text_with(rt))
    }

    pub fn count_text_with(&self, i18n: &I18n) -> String {
        if self.opts.find.is_empty() || self.opts.scope == FindScope::Folder {
            String::new()
        } else if self.count.total == 0 {
            i18n.get("search-no-matches").into_owned()
        } else if self.count.current > 0 {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(self.count.current as i64));
            args.set("arg2", FluentValue::from(self.count.total as i64));
            i18n.format("search-of", &args)
        } else {
            let mut args = FluentArgs::new();
            args.set("count", FluentValue::from(self.count.total as i64));
            i18n.format("search-match-es", &args)
        }
    }

    pub fn count_a11y_name(&self) -> String {
        crate::with_bundled_i18n(|rt| self.count_a11y_name_with(rt))
    }

    pub fn count_a11y_name_with(&self, i18n: &I18n) -> String {
        if self.count.total > 0 && self.count.current > 0 {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(self.count.current as i64));
            args.set("count", FluentValue::from(self.count.total as i64));
            i18n.format("search-of-match-es", &args)
        } else {
            self.count_text_with(i18n)
        }
    }

    pub fn non_default_option_chips(&self) -> Vec<&'static str> {
        let mut chips = Vec::new();
        match self.opts.field {
            FindField::Text => {}
            FindField::Style => chips.push("Style"),
            FindField::Actor => chips.push("Actor"),
            FindField::Effect => chips.push("Effect"),
        }
        if self.opts.lines == FindLines::Selected {
            chips.push("Selected lines");
        }
        if self.opts.include_comments {
            chips.push("Comments too");
        }
        if !self.opts.styles.is_empty() {
            chips.push("Styles");
        }
        chips
    }

    pub fn non_default_option_chips_with(&self, i18n: &I18n) -> Vec<String> {
        let mut chips = Vec::new();
        match self.opts.field {
            FindField::Text => {}
            FindField::Style => chips.push(i18n.get("search-style").into_owned()),
            FindField::Actor => chips.push(i18n.get("search-actor").into_owned()),
            FindField::Effect => chips.push(i18n.get("search-effect").into_owned()),
        }
        if self.opts.lines == FindLines::Selected {
            chips.push(i18n.get("search-selected-lines").into_owned());
        }
        if self.opts.include_comments {
            chips.push(i18n.get("search-comments-too").into_owned());
        }
        if !self.opts.styles.is_empty() {
            chips.push(i18n.get("search-styles").into_owned());
        }
        chips
    }

    pub fn option_chips_visible(&self) -> bool {
        !self.options_shown && !self.non_default_option_chips().is_empty()
    }

    pub fn folder_controls_visible(&self) -> bool {
        self.options_shown && self.opts.scope == FindScope::Folder
    }

    pub fn lines_controls_visible(&self) -> bool {
        self.options_shown && self.opts.scope != FindScope::Folder
    }

    pub fn results(&self) -> &[FindResult] {
        self.engine.results()
    }

    pub fn results_summary(&self) -> String {
        crate::with_bundled_i18n(|rt| self.results_summary_with(rt))
    }

    pub fn results_summary_with(&self, i18n: &I18n) -> String {
        let matches = self.engine.results().iter().filter(|r| !r.header).count();
        let unique_lines: BTreeSet<(Option<DocumentId>, usize)> = self
            .engine
            .results()
            .iter()
            .filter(|r| !r.header)
            .map(|r| (r.document, r.id_line))
            .collect();
        let mut match_args = FluentArgs::new();
        match_args.set("count", FluentValue::from(matches as i64));
        let matches_text = i18n.format("search-match-es", &match_args);
        let mut line_args = FluentArgs::new();
        line_args.set("arg1", FluentValue::from(matches_text));
        line_args.set("count", FluentValue::from(unique_lines.len() as i64));
        i18n.format("search-in-line-s", &line_args)
    }

    pub fn checked_results_count(&self) -> usize {
        self.engine
            .results()
            .iter()
            .filter(|r| !r.header && r.checked)
            .count()
    }

    pub fn replace_checked_label(&self) -> String {
        crate::with_bundled_i18n(|rt| self.replace_checked_label_with(rt))
    }

    pub fn replace_checked_label_with(&self, i18n: &I18n) -> String {
        let mut args = FluentArgs::new();
        args.set(
            "count",
            FluentValue::from(self.checked_results_count() as i64),
        );
        i18n.format("search-replace-checked", &args)
    }

    pub fn can_replace_checked(&self) -> bool {
        self.engine.can_replace_checked() && self.checked_results_count() > 0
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
        let Some((find, replace)) = &self.fields else {
            return;
        };
        for (field, text) in [(find, self.find_text()), (replace, self.replace_text())] {
            if field.read(cx).value() != text.as_str() {
                field.update(cx, |field, cx| field.set_value(text, window, cx));
            }
        }
    }

    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.is_some() {
            return;
        }
        let (find_label, replace_label) = {
            let r = self.i18n.read(cx);
            (
                r.get("search-find").into_owned(),
                r.get("search-replace-with").into_owned(),
            )
        };
        let find_text = self.find_text();
        let replace_text = self.replace_text();
        let find = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(find_text)
                .placeholder(find_label)
        });
        let replace = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(replace_text)
                .placeholder(replace_label)
        });
        self.field_subs = vec![
            cx.subscribe_in(
                &find,
                window,
                |this, field, event: &InputEvent, _window, cx| match event {
                    InputEvent::Change => {
                        let text = field.read(cx).value().to_string();
                        this.set_find_text(&text, cx);
                    }
                    InputEvent::PressEnter { .. } => this.find_next(cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
            cx.subscribe_in(
                &replace,
                window,
                |this, field, event: &InputEvent, _window, cx| match event {
                    InputEvent::Change => {
                        let text = field.read(cx).value().to_string();
                        this.set_replace_text(&text, cx);
                    }
                    InputEvent::PressEnter { .. } => this.replace(cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
        ];
        self.fields = Some((find, replace));
    }

    pub fn focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_fields(window, cx);
        self.show_texts(window, cx);
        if let Some((find, _)) = self.fields.clone() {
            find.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_all(window, cx);
            });
        }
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
        self.recount_soon(cx);
    }

    pub fn toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.set_regex(!self.opts.regex, cx);
    }

    pub fn set_match_case(&mut self, match_case: bool, cx: &mut Context<Self>) {
        self.opts.match_case = match_case;
        self.recount_soon(cx);
    }

    pub fn toggle_match_case(&mut self, cx: &mut Context<Self>) {
        self.set_match_case(!self.opts.match_case, cx);
    }

    pub fn set_field(&mut self, field: FindField, cx: &mut Context<Self>) {
        self.opts.field = field;
        self.recount_soon(cx);
    }

    pub fn set_lines(&mut self, lines: FindLines, cx: &mut Context<Self>) {
        self.opts.lines = lines;
        self.engine.reset();
        self.recount_soon(cx);
    }

    pub fn set_include_comments(&mut self, include: bool, cx: &mut Context<Self>) {
        self.opts.include_comments = include;
        self.recount_soon(cx);
    }

    pub fn set_scope(&mut self, scope: FindScope, cx: &mut Context<Self>) {
        self.opts.scope = scope;
        self.recount_soon(cx);
    }

    pub fn set_styles_filter(&mut self, styles: &str, cx: &mut Context<Self>) {
        self.opts.styles = styles.as_bytes().to_vec();
        self.recount_soon(cx);
    }

    pub fn toggle_options(&mut self, cx: &mut Context<Self>) {
        self.options_shown = !self.options_shown;
        cx.notify();
    }

    pub fn click_folder_arrow_and_type(&mut self, typed: &str, cx: &mut Context<Self>) {
        self.folder_focused = true;
        self.opts.folder.extend_from_slice(typed.as_bytes());
        cx.notify();
    }

    pub fn click_filters_arrow_and_type(&mut self, typed: &str, cx: &mut Context<Self>) {
        self.filters_focused = true;
        self.opts.filters.extend_from_slice(typed.as_bytes());
        cx.notify();
    }

    pub fn close_results(&mut self, cx: &mut Context<Self>) {
        self.results_closed = true;
        cx.notify();
    }

    pub fn refresh_probe(&mut self, cx: &mut Context<Self>) {
        self.count_is_old = false;
        self.count_wait = None;
        let mut host = ReadOnlyFindHost::from_workspace(self.workspace.read(cx), cx);
        self.pattern_error = self.engine.pattern_error(&mut host, &self.opts);
        self.count = if self.pattern_error.is_empty() {
            self.engine.count(&mut host, &self.opts)
        } else {
            FindCount {
                total: 0,
                current: 0,
            }
        };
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
        self.refresh_probe(cx);
        cx.notify();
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

    pub fn focus_chain_order(&self, wide: bool) -> Vec<&'static str> {
        let mut order = vec![
            "findReplaceToggle",
            "findText",
            "findMatchCase",
            "findRegex",
            "findPreviousButton",
            "findButton",
            "findAllButton",
            "findOptionsButton",
        ];
        if self.opts.replace_shown {
            order.push("findReplaceText");
            order.push("replaceNextButton");
            order.push("replaceAllButton");
        }
        if self.options_shown {
            order.push(if wide {
                "findScopeDocument"
            } else {
                "findScopeList"
            });
        }
        order
    }

    pub fn replace_toggle_a11y_name(&self, cx: &App) -> String {
        self.i18n.read(cx).get("search-show-replace").into_owned()
    }

    pub fn match_case_a11y_name(&self, cx: &App) -> String {
        self.i18n.read(cx).get("search-match-case").into_owned()
    }

    pub fn regex_a11y_name(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("search-regular-expression")
            .into_owned()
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

    pub fn show_result(&mut self, row: usize, cx: &mut Context<Self>) {
        self.run_with_host(cx, |engine, host, _| engine.show_result(host, row));
    }

    pub fn toggle_result(&mut self, row: usize, cx: &mut Context<Self>) {
        self.engine.toggle_checked(row);
        cx.notify();
    }

    pub fn replace_checked(&mut self, cx: &mut Context<Self>) {
        let replacement = self.opts.replace.clone();
        self.run_with_host(cx, |engine, host, _| {
            engine.replace_checked(host, &replacement);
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

impl Render for FindReplacePanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_fields(window, cx);
        self.follow_focus(window, cx);
        self.recount_while_shown(cx);
        let (find_field, replace_field) = self.fields.clone().expect("fields built above");
        let roles = active_theme(cx).roles;
        let (t, count_text) = {
            let r = self.i18n.read(cx);
            let keys = [
                "search-find",
                "search-replace-with",
                "search-show-replace",
                "search-hide-replace",
                "search-match-case",
                "search-regular-expression",
                "search-find-previous",
                "search-find-next",
                "search-find-all",
                "search-options",
                "search-replace",
                "search-replace-all",
                "search-no-matches",
                "search-field",
                "search-lines",
                "search-in-text",
                "search-match-at",
                "search-include-comments",
                "search-text-a0c30920",
                "search-style",
                "search-actor",
                "search-effect",
                "search-all",
                "search-selected",
                "search-from-selected",
                "search-all-text",
                "search-outside-tags",
                "search-inside-tags",
                "search-anywhere",
                "search-start",
                "search-end",
                "search-close-results",
            ];
            let map: BTreeMap<&'static str, SharedString> = keys
                .into_iter()
                .map(|k| (k, SharedString::from(r.get(k).into_owned())))
                .collect();
            (map, self.count_text_with(r.runtime()))
        };
        let get = |k: &str| t.get(k).cloned().unwrap_or_default();
        let muted = colour_to_rgba(roles.muted());
        let danger = colour_to_rgba(roles.danger());
        let hover = colour_to_rgba(roles.hover());
        let pressed = colour_to_rgba(roles.pressed());
        let select = colour_to_rgba(roles.select());
        let text_colour = colour_to_rgba(roles.text());
        let tool =
            |id: &'static str, icon_role: &'static str, label: SharedString, checked: bool| {
                div()
                    .id(id)
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(label)
                    .size(px(24.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .when(checked, |d| d.bg(pressed))
                    .hover(move |s| s.bg(hover))
                    .cursor_pointer()
                    .child(crate::qt_controls::icon(icon_role, 16.0, roles.text()))
            };
        let toggle = |id: &'static str, text: &'static str, label: SharedString, on: bool| {
            div()
                .id(id)
                .role(gpui::accesskit::Role::CheckBox)
                .aria_label(label)
                .h(px(18.0))
                .px(px(3.0))
                .flex()
                .items_center()
                .rounded(px(3.0))
                .text_size(crate::qt_controls::role_px(TypeRole::CAPTION, cx))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if on { text_colour } else { muted })
                .when(on, |d| d.bg(select))
                .hover(move |s| s.bg(hover))
                .cursor_pointer()
                .child(text)
        };
        let replace_shown = self.opts.replace_shown;
        let fold = div()
            .id("findReplaceToggle")
            .role(gpui::accesskit::Role::Button)
            .aria_label(if replace_shown {
                get("search-hide-replace")
            } else {
                get("search-show-replace")
            })
            .w(px(22.0))
            .h(px(24.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.opts.replace_shown = !this.opts.replace_shown;
                cx.notify();
            }))
            .child(crate::qt_controls::icon(
                if replace_shown {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                16.0,
                roles.text(),
            ));
        let find_toggles = div()
            .flex()
            .flex_row()
            .gap(px(2.0))
            .child(
                toggle(
                    "findMatchCase",
                    "Aa",
                    get("search-match-case"),
                    self.opts.match_case,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_match_case(cx))),
            )
            .child(
                toggle(
                    "findRegex",
                    ".*",
                    get("search-regular-expression"),
                    self.opts.regex,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_regex(cx))),
            );
        let mut find_tf = TextField::new("findInput", &find_field)
            .aria_label(get("search-find"))
            .error(!self.pattern_error.is_empty())
            .trailing(find_toggles, 48.0);
        if self.opts.regex {
            find_tf = find_tf.font(
                crate::qt_controls::mono_font_family(cx),
                hikari_shell::UiFont::current(cx).size.into(),
            );
        }
        let find_box = div().flex_1().min_w(px(120.0)).child(find_tf);
        let no_matches = count_text == get("search-no-matches").as_ref();
        let buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(2.0))
            .child(
                div()
                    .min_w(px(64.0))
                    .flex()
                    .justify_center()
                    .text_color(if no_matches { danger } else { muted })
                    .child(count_text),
            )
            .child(
                tool(
                    "findPreviousButton",
                    "match-previous",
                    get("search-find-previous"),
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| this.find_previous(cx))),
            )
            .child(
                tool("findButton", "match-next", get("search-find-next"), false)
                    .on_click(cx.listener(|this, _, _, cx| this.find_next(cx))),
            )
            .child(
                tool(
                    "findAllButton",
                    "find-in-files",
                    get("search-find-all"),
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| this.find_all(cx))),
            )
            .child(
                tool(
                    "findOptionsButton",
                    "filter",
                    get("search-options"),
                    self.options_shown,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_options(cx))),
            );
        let row = |left: Option<gpui::AnyElement>, right: gpui::AnyElement| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(div().w(px(22.0)).flex_none().children(left))
                .child(right)
        };
        let mut controls = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .child(row(
                Some(fold.into_any_element()),
                find_box.into_any_element(),
            ))
            .child(row(None, div().flex_1().child(buttons).into_any_element()));
        if !self.pattern_error.is_empty() {
            controls = controls.child(row(
                None,
                div()
                    .flex_1()
                    .text_color(danger)
                    .child(self.pattern_error.clone())
                    .into_any_element(),
            ));
        }
        if replace_shown {
            let mut replace_tf = TextField::new("replaceInput", &replace_field)
                .aria_label(get("search-replace-with"));
            if self.opts.regex {
                replace_tf = replace_tf.font(
                    crate::qt_controls::mono_font_family(cx),
                    hikari_shell::UiFont::current(cx).size.into(),
                );
            }
            controls = controls
                .child(row(
                    None,
                    div().flex_1().child(replace_tf).into_any_element(),
                ))
                .child(row(
                    None,
                    div()
                        .flex_1()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(4.0))
                        .child(
                            Button::new("replaceNextButton", get("search-replace"))
                                .disabled(!self.find_enabled())
                                .on_click(cx.listener(|this, _, _, cx| this.replace(cx))),
                        )
                        .child(
                            Button::new("replaceAllButton", get("search-replace-all"))
                                .disabled(!self.find_enabled())
                                .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                        )
                        .into_any_element(),
                ));
        }
        if self.options_shown {
            let weak = cx.entity().downgrade();
            let seg = |id: &'static str,
                       labels: Vec<SharedString>,
                       current: usize,
                       set: fn(&mut Self, usize, &mut Context<Self>)| {
                let weak = weak.clone();
                let segments = labels.into_iter().map(Segment::new).collect();
                div().flex().flex_col().child(
                    SegmentedButtons::new(id, segments, current).on_activate(move |i, _, cx| {
                        let _ = weak.update(cx, |this, cx| set(this, i, cx));
                    }),
                )
            };
            let option = |label: SharedString, control: gpui::AnyElement| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_color(muted)
                            .text_size(crate::qt_controls::role_px(TypeRole::SMALL, cx))
                            .child(label),
                    )
                    .child(control)
            };
            const FIELDS: [FindField; 4] = [
                FindField::Text,
                FindField::Style,
                FindField::Actor,
                FindField::Effect,
            ];
            const LINES: [FindLines; 3] = [
                FindLines::All,
                FindLines::Selected,
                FindLines::FromSelection,
            ];
            const IN_TEXT: [FindInText; 3] = [
                FindInText::All,
                FindInText::OutsideTags,
                FindInText::InsideTags,
            ];
            const MATCH_AT: [FindMatchAt; 3] =
                [FindMatchAt::Anywhere, FindMatchAt::Start, FindMatchAt::End];
            let pos = |v: usize| v;
            let options = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .pl(px(26.0))
                .child(option(
                    get("search-field"),
                    seg(
                        "findField",
                        vec![
                            get("search-text-a0c30920"),
                            get("search-style"),
                            get("search-actor"),
                            get("search-effect"),
                        ],
                        pos(FIELDS
                            .iter()
                            .position(|f| *f == self.opts.field)
                            .unwrap_or(0)),
                        |this, i, cx| this.set_field(FIELDS[i], cx),
                    )
                    .into_any_element(),
                ))
                .child(option(
                    get("search-lines"),
                    seg(
                        "findLines",
                        vec![
                            get("search-all"),
                            get("search-selected"),
                            get("search-from-selected"),
                        ],
                        LINES
                            .iter()
                            .position(|l| *l == self.opts.lines)
                            .unwrap_or(0),
                        |this, i, cx| this.set_lines(LINES[i], cx),
                    )
                    .into_any_element(),
                ))
                .child(option(
                    get("search-in-text"),
                    seg(
                        "findInText",
                        vec![
                            get("search-all-text"),
                            get("search-outside-tags"),
                            get("search-inside-tags"),
                        ],
                        IN_TEXT
                            .iter()
                            .position(|v| *v == self.opts.in_text)
                            .unwrap_or(0),
                        |this, i, cx| {
                            this.opts.in_text = IN_TEXT[i];
                            this.refresh_probe(cx);
                            cx.notify();
                        },
                    )
                    .into_any_element(),
                ))
                .child(option(
                    get("search-match-at"),
                    seg(
                        "findMatchAt",
                        vec![
                            get("search-anywhere"),
                            get("search-start"),
                            get("search-end"),
                        ],
                        MATCH_AT
                            .iter()
                            .position(|v| *v == self.opts.match_at)
                            .unwrap_or(0),
                        |this, i, cx| {
                            this.opts.match_at = MATCH_AT[i];
                            this.refresh_probe(cx);
                            cx.notify();
                        },
                    )
                    .into_any_element(),
                ))
                .child(
                    CheckBox::new("findIncludeComments", get("search-include-comments"))
                        .checked(self.opts.include_comments)
                        .on_toggle(move |on, _, cx| {
                            let _ = weak.update(cx, |this, cx| this.set_include_comments(on, cx));
                        }),
                );
            controls = controls.child(options);
        }
        let mut root = div()
            .id("search-tool")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "enter"
                    && !key.modifiers.modified()
                    && this.focus_handle.is_focused(window)
                {
                    cx.stop_propagation();
                    this.find_next(cx);
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .ui_font(cx)
            .bg(colour_to_rgba(roles.field()))
            .text_color(text_colour)
            .child(controls);
        if self.results_pane_visible() {
            let summary = self.results_summary_with(self.i18n.read(cx).runtime());
            let results: Vec<(usize, FindResult)> =
                self.results().iter().cloned().enumerate().collect();
            let mut list = div()
                .id("findResultsList")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .flex()
                .flex_col();
            for (i, r) in results {
                if !r.header && !r.visible {
                    continue;
                }
                let text = String::from_utf16_lossy(&r.text);
                if r.header {
                    list = list.child(
                        div()
                            .h(px(22.0))
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(text),
                    );
                } else {
                    let weak = cx.entity().downgrade();
                    list = list.child(
                        div()
                            .id(("findResult", i))
                            .h(px(22.0))
                            .px(px(8.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .hover(move |s| s.bg(hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.show_result(i, cx)))
                            .child(
                                CheckBox::new(("findResultCheck", i), "")
                                    .checked(r.checked)
                                    .on_toggle(move |_, _, cx| {
                                        let _ =
                                            weak.update(cx, |this, cx| this.toggle_result(i, cx));
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(40.0))
                                    .text_color(muted)
                                    .child(format!("{}", r.key_line + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(text),
                            ),
                    );
                }
            }
            root = root
                .child(div().h(px(1.0)).w_full().bg(colour_to_rgba(roles.line())))
                .child(
                    div()
                        .h(px(28.0))
                        .px(px(8.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .child(div().flex_1().text_color(muted).child(summary))
                        .child(
                            tool(
                                "findResultsClose",
                                "window-close",
                                get("search-close-results"),
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.close_results(cx))),
                        ),
                )
                .child(list);
        }
        root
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
