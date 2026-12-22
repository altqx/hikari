use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px, size,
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
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, ServiceRegistryGlobal,
    SettingsChanged, SettingsEntity, SettingsHandle, ToastHandle, ToastLevel, WorkspaceEntity,
    WorkspaceHandle, active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_tools::find_replace::{
    FindAnswer, FindCount, FindField, FindLines, FindLog, FindLogKind, FindQuestion,
    FindQuestionInfo, FindRecent, FindReplace, FindReplaceHost, FindReplaceSettings, FindResult,
    FindScope, find_replace_from_options, find_replace_options,
};
use serde_json::json;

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

    fn write_file(&mut self, _path: &[u8], _text: &[u16]) -> bool {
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
        let p = PathBuf::from(String::from_utf8_lossy(path).into_owned());
        let bytes = read_regular_file_bounded(&p)?;
        let text = String::from_utf8(bytes).ok()?;
        Some(text.encode_utf16().collect())
    }

    fn file_exists(&mut self, path: &[u8]) -> bool {
        let p = PathBuf::from(String::from_utf8_lossy(path).into_owned());
        fs::symlink_metadata(&p)
            .ok()
            .is_some_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
    }

    fn backup_file(&mut self, path: &[u8]) -> bool {
        let p = PathBuf::from(String::from_utf8_lossy(path).into_owned());
        let backup = p.with_extension("bak");
        if is_symlink_path(&backup) {
            return false;
        }
        let Some(bytes) = read_regular_file_bounded(&p) else {
            return false;
        };
        fs::write(&backup, bytes).is_ok()
    }

    fn write_file(&mut self, path: &[u8], text: &[u16]) -> bool {
        let p = PathBuf::from(String::from_utf8_lossy(path).into_owned());
        if let Ok(meta) = fs::symlink_metadata(&p)
            && (meta.file_type().is_symlink() || meta.is_dir())
        {
            return false;
        }
        let content = String::from_utf16_lossy(text);
        fs::write(&p, content).is_ok()
    }

    fn open_file(&mut self, _path: &[u8]) -> Option<Option<DocumentId>> {
        Some(None)
    }
}

const MAX_SEARCH_DEPTH: usize = 64;
const MAX_SEARCH_FILES: usize = 50_000;
const MAX_SEARCH_FILE_BYTES: u64 = 64 * 1024 * 1024;

fn is_symlink_path(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
}

fn read_regular_file_bounded(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_SEARCH_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_SEARCH_FILE_BYTES {
        return None;
    }
    Some(buf)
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

    pub fn focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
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
            match log.kind {
                FindLogKind::InvalidRegex | FindLogKind::MatchError | FindLogKind::CannotBackUp => {
                    self.error_log_count += 1
                }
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let (dir, heading, count_text) = {
            let r = self.i18n.read(cx);
            (
                r.direction(),
                r.get("search-find").into_owned(),
                self.count_text_with(r.runtime()),
            )
        };
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .p(panel_padding_px())
            .gap(px(6.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir)
            .child(div().child(format!("{heading}: {} ({count_text})", self.find_text(),)));
        if !self.pattern_error.is_empty() {
            root = root.child(
                div()
                    .text_color(colour_to_rgba(roles.danger()))
                    .child(self.pattern_error.clone()),
            );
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
