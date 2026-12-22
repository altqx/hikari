use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, CheckBox, Segment, SegmentedButtons, TextField};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, Window, div, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::{DocumentId, DocumentSession, LineId, Selection};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_seams::{EditorField, NoopRegexEngine, RegexEngine, TextOffsetSpace};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    DocumentSessionEntity, EditorFocusEntity, EditorFocusHandle, I18nEntity, LocaleChanged,
    LogNoticeRequest, LogSeverity, PanelDescriptor, PanelRegistration, ServiceRegistryGlobal,
    SettingsChanged, SettingsEntity, SettingsHandle, ToastHandle, ToastLevel, TypeRole,
    UiFontStyled as _, WorkspaceEntity, WorkspaceHandle, active_theme, colour_to_rgba, post_notice,
};
use hikari_tools::find_replace::{
    FileWrite, FindAnswer, FindCount, FindField, FindLines, FindLog, FindLogKind, FindQuestion,
    FindQuestionInfo, FindRecent, FindReplace, FindReplaceHost, FindReplaceSettings, FindResult,
    FindScope, find_replace_from_options, find_replace_options,
};
use hikari_tools::find_replace::{FindInText, FindMatchAt};
use serde_json::json;

use crate::find_files::{FindFiles, is_regular_file};

pub const FIND_PANEL_NAME: &str = "search";
pub const SEARCH_COMMAND_ID: &str = "GLOBAL_SEARCH";
pub const FIND_REPLACE_COMMAND_ID: &str = "GLOBAL_FIND_REPLACE";
pub const FIND_NEXT_COMMAND_ID: &str = "GLOBAL_FIND_NEXT";
pub const FIND_PREVIOUS_COMMAND_ID: &str = "GLOBAL_FIND_PREVIOUS";

pub fn format_find_question(q: &FindQuestion) -> String {
    crate::with_bundled_i18n(|rt| format_find_question_with(q, rt))
}

pub fn format_find_question_with(q: &FindQuestion, i18n: &I18n) -> String {
    match q.info {
        FindQuestionInfo::NotFound => {
            let arg = String::from_utf8_lossy(&q.argument);
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(arg.as_ref()));
            i18n.format("search-could-not-find", &args)
        }
        FindQuestionInfo::Replaced => {
            let arg = String::from_utf8_lossy(&q.argument);
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(arg.as_ref()));
            i18n.format("search-replaced-times", &args)
        }
        FindQuestionInfo::InvalidPath => {
            let folder = String::from_utf8_lossy(&q.folder);
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(folder.as_ref()));
            i18n.format("search-the-search-folder-does-not", &args)
        }
        FindQuestionInfo::None => String::from_utf8_lossy(&q.text).into_owned(),
    }
}

fn editor_field_of_role(role: i32) -> EditorField {
    match role {
        0 => EditorField::Translation,
        1 => EditorField::Text,
        2 => EditorField::Actor,
        3 => EditorField::Effect,
        _ => EditorField::Style,
    }
}

struct PendingShowLine {
    document: DocumentId,
    line: LineId,
    keep_selection: bool,
    role: i32,
    start: usize,
    end: usize,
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
    order: Vec<DocumentId>,
    names: BTreeMap<DocumentId, Vec<u8>>,
    sessions: BTreeMap<DocumentId, DocumentSession>,
    dirty: BTreeSet<DocumentId>,
    questions: Vec<FindQuestion>,
    logs: Vec<FindLog>,
    shows: Vec<PendingShowLine>,
    recent_updated: bool,
    auto_answer: Option<FindAnswer>,
    files: FindFiles,
}

impl WorkspaceFindHost {
    fn take_from_workspace(
        workspace: &Entity<WorkspaceEntity>,
        auto_answer: Option<FindAnswer>,
        cx: &mut App,
    ) -> Self {
        let (current, order, names, entities) = {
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
            (current, order, names, entities)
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
            order,
            names,
            sessions,
            dirty: BTreeSet::new(),
            questions: Vec::new(),
            logs: Vec::new(),
            shows: Vec::new(),
            recent_updated: false,
            auto_answer,
            files: FindFiles::new(replace_backup_folder(cx)),
        }
    }

    fn flush_to_workspace(
        self,
        workspace: &Entity<WorkspaceEntity>,
        editor_focus: &Entity<EditorFocusEntity>,
        cx: &mut App,
    ) -> (Vec<FindQuestion>, Vec<FindLog>, bool) {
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
            editor_focus.update(cx, |focus, cx| {
                focus.request(
                    Some(show.line),
                    editor_field_of_role(show.role),
                    Some(show.start..show.end),
                    TextOffsetSpace::RawUtf16,
                    false,
                    true,
                    cx,
                );
            });
        }
        (self.questions, self.logs, self.recent_updated)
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

    fn ask(&mut self, question: FindQuestion, expects_answer: bool) -> Option<FindAnswer> {
        self.questions.push(question);
        if expects_answer {
            Some(self.auto_answer.unwrap_or(FindAnswer::Ok))
        } else {
            None
        }
    }

    fn log_line(&mut self, line: FindLog) {
        self.logs.push(line);
    }

    fn recent_added(&mut self, _settings: &FindReplaceSettings) {
        self.recent_updated = true;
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
        self.shows.push(PendingShowLine {
            document,
            line,
            keep_selection,
            role,
            start,
            end,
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
    open: bool,
    options_shown: bool,
    results_pane_visible: bool,
    find_focused: bool,
    folder_focused: bool,
    filters_focused: bool,
    pattern_error: String,
    count: FindCount,
    questions: Vec<String>,
    info_log_count: usize,
    error_log_count: usize,
    auto_answer: Option<FindAnswer>,
    pending_self_writes: usize,
    fields: Option<(Entity<InputState>, Entity<InputState>)>,
    field_subs: Vec<Subscription>,
    _i18n_sub: Subscription,
    _settings_sub: Subscription,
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
        let mut engine = FindReplace::new(regex_engine, None);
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
        Self {
            focus_handle: cx.focus_handle(),
            find_focus_handle: cx.focus_handle(),
            workspace,
            settings,
            i18n,
            editor_focus,
            engine,
            opts,
            open: false,
            options_shown: false,
            results_pane_visible: false,
            find_focused: false,
            folder_focused: false,
            filters_focused: false,
            pattern_error: String::new(),
            count: FindCount {
                total: 0,
                current: 0,
            },
            questions: Vec::new(),
            info_log_count: 0,
            error_log_count: 0,
            auto_answer: Some(FindAnswer::Ok),
            pending_self_writes: 0,
            fields: None,
            field_subs: Vec::new(),
            _i18n_sub,
            _settings_sub,
        }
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

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn find_focus_handle(&self) -> &FocusHandle {
        &self.find_focus_handle
    }

    pub fn find_focused(&self) -> bool {
        self.find_focused
    }

    pub fn replace_shown(&self) -> bool {
        self.opts.replace_shown
    }

    pub fn options_shown(&self) -> bool {
        self.options_shown
    }

    pub fn results_pane_visible(&self) -> bool {
        self.results_pane_visible && self.engine.results_shown()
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
        !self.opts.find.is_empty() && self.pattern_error.is_empty()
    }

    pub fn count_text(&self) -> String {
        crate::with_bundled_i18n(|rt| self.count_text_with(rt))
    }

    pub fn count_text_with(&self, i18n: &I18n) -> String {
        if self.count.total == 0 {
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

    pub fn questions(&self) -> &[String] {
        &self.questions
    }

    pub fn info_log_count(&self) -> usize {
        self.info_log_count
    }

    pub fn error_log_count(&self) -> usize {
        self.error_log_count
    }

    pub fn set_auto_answer(&mut self, answer: Option<FindAnswer>) {
        self.auto_answer = answer;
    }

    pub fn open_find(
        &mut self,
        with_replace: bool,
        selected_text: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.open && self.find_focused && self.opts.replace_shown == with_replace {
            self.open = false;
            self.find_focused = false;
            cx.notify();
            return;
        }
        self.open = true;
        if with_replace {
            self.opts.replace_shown = true;
        }
        if let Some(sel) = selected_text
            && !sel.is_empty()
        {
            self.opts.find = sel.as_bytes().to_vec();
            self.engine.selection_adopted();
        }
        self.find_focused = true;
        self.refresh_probe(cx);
        cx.notify();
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
        let text = self.find_text();
        if let Some((find, _)) = self.fields.clone() {
            find.update(cx, |field, cx| {
                if field.value() != text.as_str() {
                    field.set_value(text, window, cx);
                }
                field.focus(window, cx);
                field.select_all(window, cx);
            });
        }
    }

    pub fn escape_focus(&mut self, cx: &mut Context<Self>) {
        self.find_focused = false;
        cx.notify();
    }

    pub fn set_find_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.opts.find = text.as_bytes().to_vec();
        self.refresh_probe(cx);
        cx.notify();
    }

    pub fn set_replace_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.opts.replace = text.as_bytes().to_vec();
        cx.notify();
    }

    pub fn set_regex(&mut self, regex: bool, cx: &mut Context<Self>) {
        self.opts.regex = regex;
        self.refresh_probe(cx);
        cx.notify();
    }

    pub fn toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.set_regex(!self.opts.regex, cx);
    }

    pub fn set_match_case(&mut self, match_case: bool, cx: &mut Context<Self>) {
        self.opts.match_case = match_case;
        self.refresh_probe(cx);
        cx.notify();
    }

    pub fn toggle_match_case(&mut self, cx: &mut Context<Self>) {
        self.set_match_case(!self.opts.match_case, cx);
    }

    pub fn set_field(&mut self, field: FindField, cx: &mut Context<Self>) {
        self.opts.field = field;
        self.refresh_probe(cx);
        cx.notify();
    }

    pub fn set_lines(&mut self, lines: FindLines, cx: &mut Context<Self>) {
        self.opts.lines = lines;
        self.refresh_probe(cx);
        cx.notify();
    }

    pub fn set_include_comments(&mut self, include: bool, cx: &mut Context<Self>) {
        self.opts.include_comments = include;
        self.refresh_probe(cx);
        cx.notify();
    }

    pub fn set_scope(&mut self, scope: FindScope, cx: &mut Context<Self>) {
        self.opts.scope = scope;
        cx.notify();
    }

    pub fn set_styles_filter(&mut self, styles: &str, cx: &mut Context<Self>) {
        self.opts.styles = styles.as_bytes().to_vec();
        self.refresh_probe(cx);
        cx.notify();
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
        self.results_pane_visible = false;
        cx.notify();
    }

    pub fn refresh_probe(&mut self, cx: &mut Context<Self>) {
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
        let mut host =
            WorkspaceFindHost::take_from_workspace(&self.workspace, self.auto_answer, cx);
        let opts = self.opts.clone();
        op(&mut self.engine, &mut host, &opts);
        let (questions, logs, recent_updated) =
            host.flush_to_workspace(&self.workspace, &self.editor_focus, cx);
        for q in questions {
            let formatted = format_find_question_with(&q, self.i18n.read(cx).runtime());
            if q.info == FindQuestionInfo::NotFound {
                self.info_log_count += 1;
                if let Some(toast) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
                    toast.update(cx, |t, cx| {
                        t.push(ToastLevel::Info, formatted.clone(), None, cx);
                    });
                }
            }
            self.questions.push(formatted);
        }
        for log in logs {
            if let Some(notice) = log_notice(&log, cx) {
                post_notice(cx, notice);
            }
            match log.kind {
                FindLogKind::InvalidRegex
                | FindLogKind::MatchError
                | FindLogKind::CannotBackUp
                | FindLogKind::CannotKeepBytes
                | FindLogKind::SavedAsUtf8
                | FindLogKind::CannotWrite => self.error_log_count += 1,
                FindLogKind::LineEdited | FindLogKind::ReplaceHidden => self.info_log_count += 1,
            }
        }
        if recent_updated {
            self.persist_recent(cx);
        }
        self.refresh_probe(cx);
        cx.notify();
    }

    fn persist_recent(&mut self, cx: &mut Context<Self>) {
        let recent = self.engine.recent();
        let finds: Vec<String> = recent
            .finds
            .iter()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect();
        let replaces: Vec<String> = recent
            .replacements
            .iter()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect();
        let filters: Vec<String> = recent
            .filters
            .iter()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect();
        let paths: Vec<String> = recent
            .paths
            .iter()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect();
        let bits = i64::from(find_replace_options(&self.opts));
        let styles = String::from_utf8_lossy(&self.opts.styles).into_owned();
        let prev = self.pending_self_writes;
        self.pending_self_writes = prev.saturating_add(1);
        let ok = self
            .settings
            .update(cx, |s, cx| {
                s.apply_batch(
                    [
                        (ids::FIND_OPTIONS, SettingValue::Int(bits)),
                        (ids::FIND_STYLES, SettingValue::Text(styles)),
                        (ids::FIND_RECENT_FINDS, SettingValue::List(finds)),
                        (ids::FIND_RECENT_REPLACEMENTS, SettingValue::List(replaces)),
                        (
                            ids::FIND_IN_SUBS_RECENT_FILTERS,
                            SettingValue::List(filters),
                        ),
                        (ids::FIND_IN_SUBS_RECENT_PATHS, SettingValue::List(paths)),
                    ],
                    cx,
                )
            })
            .is_ok();
        if !ok && self.pending_self_writes > prev {
            self.pending_self_writes = self.pending_self_writes.saturating_sub(1);
        }
    }

    pub fn find(&mut self, cx: &mut Context<Self>) {
        if !self.find_enabled() {
            return;
        }
        self.run_with_host(cx, |engine, host, opts| engine.find(host, opts));
    }

    pub fn find_next(&mut self, cx: &mut Context<Self>) {
        if !self.find_enabled() {
            return;
        }
        self.run_with_host(cx, |engine, host, _| engine.find_next(host));
    }

    pub fn find_previous(&mut self, cx: &mut Context<Self>) {
        if !self.find_enabled() {
            return;
        }
        self.run_with_host(cx, |engine, host, opts| engine.find_previous(host, opts));
    }

    pub fn find_all(&mut self, cx: &mut Context<Self>) {
        if !self.find_enabled() {
            return;
        }
        self.run_with_host(cx, |engine, host, opts| match opts.scope {
            FindScope::Document => engine.find_all_in_current(host, opts),
            FindScope::OpenDocuments => engine.find_in_all_opened(host, opts),
            FindScope::Folder => engine.find_in_files(host, opts),
        });
        if self.engine.results_shown() {
            self.results_pane_visible = true;
            cx.notify();
        }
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
        if !self.find_enabled() {
            return;
        }
        self.run_with_host(cx, |engine, host, opts| engine.replace(host, opts));
    }

    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        if !self.find_enabled() {
            return;
        }
        self.run_with_host(cx, |engine, host, opts| match opts.scope {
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
        if self.results_pane_visible {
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
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let editor_focus = cx
            .try_global::<EditorFocusHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| EditorFocusEntity::new()));
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| {
            FindReplacePanelView::new(workspace, settings, i18n.clone(), editor_focus, cx)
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
