use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription};
use hikari_document::document_files::{
    NewFileStyles, ProjectGarbageEdit, active_line_to_save, select_saved_active_line,
};
use hikari_document::{
    ACTIVE_LINE_KEY, BackgroundLoadOptions, Command, CommandRefusal, Companion, ContentId,
    DocumentId, DocumentParts, DocumentSession, DocumentTime, DraftChange, DraftProblem,
    HistoryStep, InvalidCommitPolicy, LAYOUT_KEY, Line, LineId, LoadCompletion, LoadError,
    LoadEvent, LoadHandle, LoadProgress, Loaded, NativeSource, PlaybackCursor, ReloadTarget,
    SaveCompletion, SaveOptions, SavePlan, SaveRefusal, SaveSnapshot, SaveStatus, Selection,
    SessionDiff, SessionEvent, SessionGenerations, SharedLine, SharedSessionState, StagedOpen,
    SubtitleDocument, SubtitleFormat, WakeFn, WriteOutcome, start_background_load_with_options,
};
use hikari_hss_session::new_hss;
use hikari_i18n::{FluentArgs, I18n, Pseudo, first_start_language, resolve};
use hikari_settings::{
    AutomationHotkey, Defaults, FileStore, HotkeyOverride, Hub, MemoryStorage, Reloaded,
    SETTING_DEFINITIONS, SetError, SettingValue, SettingsFile, WindowId, find_setting, ids,
};
use hikari_task_pool::TaskPool;

use crate::app_log::{LogSeverity, notice as log_notice};
use crate::i18n_layout::LayoutDirection;
use crate::{I18nHandle, SettingsHandle};

mod workspace_loading;
mod workspace_reference;
mod workspace_reload;
mod workspace_tabs;
mod workspace_windows;

pub(crate) use workspace_tabs::run_view_command;
use workspace_tabs::{ShownView, ViewTab};
pub use workspace_tabs::{
    TabId, TabView, ViewTabId, ViewTabState, ask_view_to_close, open_view_tab,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsChanged {
    pub changed_ids: Vec<&'static str>,
    pub full_reload: bool,
}

impl SettingsChanged {
    pub fn is_only_about(&self, prefix: &str) -> bool {
        !self.full_reload
            && !self.changed_ids.is_empty()
            && self.changed_ids.iter().all(|id| id.starts_with(prefix))
    }
}

enum SettingsBackend {
    File(Box<FileStore>),
    Memory {
        hub: Box<Hub>,
        hotkey_overrides: Vec<HotkeyOverride>,
        automation_hotkeys: Vec<AutomationHotkey>,
    },
}

/// Thin GPUI [`gpui::Entity`] adapter over `hikari-settings` (`FileStore` or in-memory `Hub`).
pub struct SettingsEntity {
    backend: SettingsBackend,
    file_problem_line: Option<usize>,
}

impl EventEmitter<SettingsChanged> for SettingsEntity {}

impl SettingsEntity {
    pub fn open_folder(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        Self {
            backend: SettingsBackend::File(Box::new(FileStore::open(folder, defaults))),
            file_problem_line: None,
        }
    }

    pub fn from_file_store(store: FileStore) -> Self {
        Self {
            backend: SettingsBackend::File(Box::new(store)),
            file_problem_line: None,
        }
    }

    pub fn in_memory(defaults: Defaults) -> Self {
        Self {
            backend: SettingsBackend::Memory {
                hub: Box::new(Hub::new(defaults)),
                hotkey_overrides: Vec::new(),
                automation_hotkeys: Vec::new(),
            },
            file_problem_line: None,
        }
    }

    /// Whether the settings folder had no settings file when it was opened.
    pub fn first_start(&self) -> bool {
        self.file_store().is_some_and(FileStore::first_start)
    }

    pub fn file_store(&self) -> Option<&FileStore> {
        match &self.backend {
            SettingsBackend::File(store) => Some(store),
            SettingsBackend::Memory { .. } => None,
        }
    }

    pub fn hub(&self) -> &Hub {
        match &self.backend {
            SettingsBackend::File(store) => store.hub(),
            SettingsBackend::Memory { hub, .. } => hub,
        }
    }

    pub fn value(&self, id: &str, window: WindowId) -> SettingValue {
        self.hub().value_by_id(id, window)
    }

    pub fn boolean(&self, id: &str, window: WindowId) -> bool {
        self.hub().boolean(id, window)
    }

    pub fn integer(&self, id: &str, window: WindowId) -> i64 {
        self.hub().integer(id, window)
    }

    pub fn text(&self, id: &str, window: WindowId) -> String {
        self.hub().text(id, window)
    }

    pub fn list(&self, id: &str, window: WindowId) -> Vec<String> {
        self.hub().list(id, window)
    }

    pub fn hotkey_overrides(&self) -> Vec<HotkeyOverride> {
        match &self.backend {
            SettingsBackend::File(store) => store.files().hotkey_overrides(),
            SettingsBackend::Memory {
                hotkey_overrides, ..
            } => hotkey_overrides.clone(),
        }
    }

    pub fn automation_hotkeys(&self) -> Vec<AutomationHotkey> {
        match &self.backend {
            SettingsBackend::File(store) => store.files().automation_hotkeys(),
            SettingsBackend::Memory {
                automation_hotkeys, ..
            } => automation_hotkeys.clone(),
        }
    }

    pub fn set(
        &mut self,
        id: &str,
        value: impl Into<SettingValue>,
        cx: &mut Context<Self>,
    ) -> Result<(), SetError> {
        match &mut self.backend {
            SettingsBackend::File(store) => store.set(id, value)?,
            SettingsBackend::Memory { hub, .. } => hub.set(id, value)?,
        }
        let changed_ids = find_setting(id).map(|def| vec![def.id]).unwrap_or_default();
        cx.emit(SettingsChanged {
            changed_ids,
            full_reload: false,
        });
        cx.notify();
        Ok(())
    }

    pub fn reset(&mut self, id: &str, cx: &mut Context<Self>) {
        match &mut self.backend {
            SettingsBackend::File(store) => store.reset(id),
            SettingsBackend::Memory { hub, .. } => hub.reset(id),
        }
        let changed_ids = find_setting(id).map(|def| vec![def.id]).unwrap_or_default();
        cx.emit(SettingsChanged {
            changed_ids,
            full_reload: false,
        });
        cx.notify();
    }

    pub fn reset_all(&mut self, cx: &mut Context<Self>) {
        match &mut self.backend {
            SettingsBackend::File(store) => store.reset_all(),
            SettingsBackend::Memory { hub, .. } => hub.reset_all(),
        }
        cx.emit(SettingsChanged {
            changed_ids: Vec::new(),
            full_reload: true,
        });
        cx.notify();
    }

    pub fn open_window(
        &mut self,
        window: WindowId,
        project: Option<MemoryStorage>,
        trusted: bool,
        cx: &mut Context<Self>,
    ) {
        match &mut self.backend {
            SettingsBackend::File(store) => store.open_window(window, project, trusted),
            SettingsBackend::Memory { hub, .. } => hub.open_window(window, project, trusted),
        }
        cx.notify();
    }

    pub fn close_window(&mut self, window: WindowId, cx: &mut Context<Self>) {
        match &mut self.backend {
            SettingsBackend::File(store) => store.close_window(window),
            SettingsBackend::Memory { hub, .. } => hub.close_window(window),
        }
        cx.notify();
    }

    pub fn set_project(
        &mut self,
        window: WindowId,
        project: Option<MemoryStorage>,
        cx: &mut Context<Self>,
    ) {
        match &mut self.backend {
            SettingsBackend::File(store) => store.set_project(window, project),
            SettingsBackend::Memory { hub, .. } => hub.set_project(window, project),
        }
        cx.emit(SettingsChanged {
            changed_ids: Vec::new(),
            full_reload: true,
        });
        cx.notify();
    }

    pub fn set_trusted(&mut self, window: WindowId, trusted: bool, cx: &mut Context<Self>) {
        match &mut self.backend {
            SettingsBackend::File(store) => store.set_trusted(window, trusted),
            SettingsBackend::Memory { hub, .. } => hub.set_trusted(window, trusted),
        }
        cx.emit(SettingsChanged {
            changed_ids: Vec::new(),
            full_reload: true,
        });
        cx.notify();
    }

    pub fn reload_settings(&mut self, cx: &mut Context<Self>) -> Reloaded {
        let reloaded = match &mut self.backend {
            SettingsBackend::File(store) => store.reload_settings(),
            SettingsBackend::Memory { .. } => Reloaded::default(),
        };
        let problem_line = reloaded.failure.as_ref().map(|failure| failure.line);
        if problem_line != self.file_problem_line {
            self.file_problem_line = problem_line;
            cx.notify();
        }
        if !reloaded.changed.is_empty() {
            cx.emit(SettingsChanged {
                changed_ids: reloaded.changed.clone(),
                full_reload: true,
            });
            cx.notify();
        }
        reloaded
    }

    /// Line of the parse error that stopped the last reload of `settings.toml`, if it failed.
    pub fn file_problem_line(&self) -> Option<usize> {
        self.file_problem_line
    }

    /// Path of `settings.toml`, or `None` for in-memory settings.
    pub fn settings_file_path(&self) -> Option<PathBuf> {
        self.file_store()
            .map(|store| store.files().path(SettingsFile::Settings))
    }

    pub fn flush(&mut self) -> bool {
        match &mut self.backend {
            SettingsBackend::File(store) => store.flush(),
            SettingsBackend::Memory { .. } => true,
        }
    }

    pub fn is_dirty(&self) -> bool {
        match &self.backend {
            SettingsBackend::File(store) => store.is_dirty(),
            SettingsBackend::Memory { .. } => false,
        }
    }

    /// Applies multiple setting updates and emits a single coalesced [`SettingsChanged`] event,
    /// including any already-committed updates if a later entry fails.
    pub fn apply_batch<I, K, V>(
        &mut self,
        updates: I,
        cx: &mut Context<Self>,
    ) -> Result<(), SetError>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: Into<SettingValue>,
    {
        let mut changed_ids = Vec::new();
        let mut first_err = None;
        for (id, value) in updates {
            let key = id.as_ref();
            let res = match &mut self.backend {
                SettingsBackend::File(store) => store.set(key, value),
                SettingsBackend::Memory { hub, .. } => hub.set(key, value),
            };
            match res {
                Ok(()) => {
                    if let Some(def) = find_setting(key)
                        && !changed_ids.contains(&def.id)
                    {
                        changed_ids.push(def.id);
                    }
                }
                Err(err) => {
                    first_err = Some(err);
                    break;
                }
            }
        }
        if !changed_ids.is_empty() {
            cx.emit(SettingsChanged {
                changed_ids,
                full_reload: false,
            });
            cx.notify();
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    pub fn set_hotkey_override(
        &mut self,
        window: &str,
        action: &str,
        shortcut: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        match &mut self.backend {
            SettingsBackend::File(store) => {
                store
                    .files_mut()
                    .set_hotkey_override(window, action, shortcut);
            }
            SettingsBackend::Memory {
                hotkey_overrides, ..
            } => {
                if let Some(existing) = hotkey_overrides
                    .iter_mut()
                    .find(|ov| ov.window == window && ov.action == action)
                {
                    existing.shortcut = shortcut.to_owned();
                } else {
                    hotkey_overrides.push(HotkeyOverride {
                        window: window.to_owned(),
                        action: action.to_owned(),
                        shortcut: shortcut.to_owned(),
                    });
                }
            }
        }
        cx.emit(SettingsChanged {
            changed_ids: Vec::new(),
            full_reload: false,
        });
        cx.notify();
        true
    }

    pub fn remove_hotkey_override(
        &mut self,
        window: &str,
        action: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        match &mut self.backend {
            SettingsBackend::File(store) => {
                store.files_mut().remove_hotkey_override(window, action);
            }
            SettingsBackend::Memory {
                hotkey_overrides, ..
            } => {
                hotkey_overrides.retain(|ov| !(ov.window == window && ov.action == action));
            }
        }
        cx.emit(SettingsChanged {
            changed_ids: Vec::new(),
            full_reload: false,
        });
        cx.notify();
        true
    }

    /// Applies multiple built-in hotkey override updates (`Some(shortcut)` sets, `None` removes) with one [`SettingsChanged`] event.
    pub fn apply_hotkey_overrides(
        &mut self,
        changes: &[(String, String, Option<String>)],
        cx: &mut Context<Self>,
    ) -> bool {
        if changes.is_empty() {
            return false;
        }
        match &mut self.backend {
            SettingsBackend::File(store) => {
                let files = store.files_mut();
                for (window, action, shortcut) in changes {
                    match shortcut {
                        Some(accel) => files.set_hotkey_override(window, action, accel),
                        None => files.remove_hotkey_override(window, action),
                    }
                }
            }
            SettingsBackend::Memory {
                hotkey_overrides, ..
            } => {
                for (window, action, shortcut) in changes {
                    match shortcut {
                        Some(accel) => {
                            if let Some(existing) = hotkey_overrides
                                .iter_mut()
                                .find(|ov| ov.window == *window && ov.action == *action)
                            {
                                existing.shortcut = accel.clone();
                            } else {
                                hotkey_overrides.push(HotkeyOverride {
                                    window: window.clone(),
                                    action: action.clone(),
                                    shortcut: accel.clone(),
                                });
                            }
                        }
                        None => {
                            hotkey_overrides
                                .retain(|ov| !(ov.window == *window && ov.action == *action));
                        }
                    }
                }
            }
        }
        cx.emit(SettingsChanged {
            changed_ids: Vec::new(),
            full_reload: false,
        });
        cx.notify();
        true
    }

    /// Replaces the persisted macro and plugin shortcut table (preserving empty-shortcut clear tombstones).
    pub fn set_automation_hotkeys(
        &mut self,
        macros: &[AutomationHotkey],
        cx: &mut Context<Self>,
    ) -> bool {
        match &mut self.backend {
            SettingsBackend::File(store) => {
                store.files_mut().set_automation_hotkeys(macros);
            }
            SettingsBackend::Memory {
                automation_hotkeys, ..
            } => {
                *automation_hotkeys = macros.to_vec();
            }
        }
        cx.emit(SettingsChanged {
            changed_ids: vec![ids::SHORTCUTS_AUTOMATION_MACROS],
            full_reload: false,
        });
        cx.notify();
        true
    }

    pub fn modified_setting_ids(&self, window: WindowId) -> Vec<&'static str> {
        let hub = self.hub();
        let defaults = hub.defaults();
        SETTING_DEFINITIONS
            .iter()
            .filter(|def| hub.value(def, window) != defaults.value(def))
            .map(|def| def.id)
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleChanged {
    pub language: String,
    pub locale: String,
    pub right_to_left: bool,
}

/// Thin GPUI [`gpui::Entity`] adapter over UI-thread [`hikari_i18n::I18n`].
pub struct I18nEntity {
    runtime: I18n,
    generation: u64,
    _settings_sub: Option<Subscription>,
}

impl EventEmitter<LocaleChanged> for I18nEntity {}

impl I18nEntity {
    pub fn bundled() -> Self {
        Self {
            runtime: I18n::bundled(),
            generation: 1,
            _settings_sub: None,
        }
    }

    /// Bundled catalogs plus the developer switches `HIKARI_PSEUDOLOCALE` (`accents` or `rtl`)
    /// and `HIKARI_I18N_MISSING_LOG` (file that collects unresolved Fluent ids).
    pub fn bundled_from_env() -> Self {
        let mut runtime = I18n::bundled();
        if let Some(name) = std::env::var_os("HIKARI_PSEUDOLOCALE") {
            runtime.set_pseudo(Pseudo::from_name(&name.to_string_lossy()));
        }
        if let Some(path) = std::env::var_os("HIKARI_I18N_MISSING_LOG") {
            let _ = runtime.log_missing_to(std::path::Path::new(&path));
        }
        Self::new(runtime)
    }

    pub fn new(runtime: I18n) -> Self {
        Self {
            runtime,
            generation: 1,
            _settings_sub: None,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn runtime(&self) -> &I18n {
        &self.runtime
    }

    pub fn language(&self) -> &str {
        self.runtime.language()
    }

    pub fn locale(&self) -> &str {
        self.runtime.locale()
    }

    pub fn right_to_left(&self) -> bool {
        self.runtime.right_to_left()
    }

    pub fn direction(&self) -> LayoutDirection {
        LayoutDirection::from_rtl(self.runtime.right_to_left())
    }

    pub fn get<'a>(&'a self, id: &'a str) -> Cow<'a, str> {
        self.runtime.get(id)
    }

    pub fn try_get<'a>(&'a self, id: &str) -> Option<Cow<'a, str>> {
        self.runtime.try_get(id)
    }

    pub fn format_into(&self, id: &str, args: &FluentArgs<'_>, out: &mut String) -> bool {
        self.runtime.format_into(id, args, out)
    }

    pub fn format(&self, id: &str, args: &FluentArgs<'_>) -> String {
        self.runtime.format(id, args)
    }

    pub fn gettext<'a>(&'a self, source: &'a str) -> Cow<'a, str> {
        self.runtime.gettext(source)
    }

    pub fn set_language(&mut self, tag: &str, cx: &mut Context<Self>) -> bool {
        let prev_language = self.runtime.language().to_owned();
        let prev_locale = self.runtime.locale().to_owned();
        let prev_rtl = self.runtime.right_to_left();
        let _ = self.runtime.set_language(tag);
        let changed = self.runtime.language() != prev_language
            || self.runtime.locale() != prev_locale
            || self.runtime.right_to_left() != prev_rtl;
        if changed {
            self.generation = self.generation.wrapping_add(1);
            cx.emit(LocaleChanged {
                language: self.runtime.language().to_owned(),
                locale: self.runtime.locale().to_owned(),
                right_to_left: self.runtime.right_to_left(),
            });
            cx.notify();
        }
        changed
    }

    pub fn set_pseudo(&mut self, pseudo: Pseudo, cx: &mut Context<Self>) {
        if self.runtime.pseudo() == pseudo {
            return;
        }
        self.runtime.set_pseudo(pseudo);
        self.generation = self.generation.wrapping_add(1);
        cx.emit(LocaleChanged {
            language: self.runtime.language().to_owned(),
            locale: self.runtime.locale().to_owned(),
            right_to_left: self.runtime.right_to_left(),
        });
        cx.notify();
    }

    pub fn sync_from_settings(
        &mut self,
        settings: &Entity<SettingsEntity>,
        window: WindowId,
        cx: &mut Context<Self>,
    ) -> bool {
        let tag = settings.read(cx).text(ids::PROGRAM_LANGUAGE, window);
        let changed = self.set_language(&tag, cx);
        if !resolve(&tag, self.runtime.available_languages()).1 {
            let title = self.get("options-language").into_owned();
            let text = self
                .get("options-cannot-find-translation-language-change")
                .into_owned();
            cx.defer(move |cx| log_notice(cx, LogSeverity::Warning, title, text));
        }
        changed
    }

    /// Syncs from `settings` immediately and keeps the active language updated on `program.language` changes.
    ///
    /// On a first start (no settings files yet) under a Polish OS UI language, stores `pl` as the
    /// program and dictionary language first; legacy English values `0` and `1` become `""`.
    pub fn bind_settings(
        &mut self,
        settings: &Entity<SettingsEntity>,
        window: WindowId,
        cx: &mut Context<Self>,
    ) {
        let system_languages: Vec<String> = sys_locale::get_locales().collect();
        self.bind_settings_with_system_languages(settings, window, &system_languages, cx);
    }

    /// [`Self::bind_settings`] with the OS UI languages given, most preferred first.
    pub fn bind_settings_with_system_languages(
        &mut self,
        settings: &Entity<SettingsEntity>,
        window: WindowId,
        system_languages: &[String],
        cx: &mut Context<Self>,
    ) {
        let first_start = settings.read(cx).first_start();
        settings.update(cx, |s, cx| {
            if matches!(s.text(ids::PROGRAM_LANGUAGE, window).as_str(), "0" | "1") {
                let _ = s.set(ids::PROGRAM_LANGUAGE, "", cx);
            }
            if first_start && first_start_language(system_languages) == "pl" {
                let _ = s.set(ids::PROGRAM_LANGUAGE, "pl", cx);
                let _ = s.set(ids::EDITOR_DICTIONARY_LANGUAGE, "pl", cx);
            }
        });
        let _ = self.sync_from_settings(settings, window, cx);
        let settings_clone = settings.clone();
        self._settings_sub = Some(cx.subscribe(
            settings,
            move |this, _, event: &SettingsChanged, cx| {
                if event.full_reload || event.changed_ids.contains(&ids::PROGRAM_LANGUAGE) {
                    let _ = this.sync_from_settings(&settings_clone, window, cx);
                }
            },
        ));
    }
}

/// Thin GPUI [`gpui::Entity`] adapter over [`SharedSessionState`] for panels observing selection and playback.
pub struct SharedSessionEntity {
    state: SharedSessionState,
    active_document: Option<DocumentId>,
    active_session: Option<Entity<DocumentSessionEntity>>,
    _workspace_sub: Option<Subscription>,
    _session_sub: Option<Subscription>,
}

impl EventEmitter<SessionDiff> for SharedSessionEntity {}

impl Default for SharedSessionEntity {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedSessionEntity {
    pub fn new() -> Self {
        Self {
            state: SharedSessionState::new(),
            active_document: None,
            active_session: None,
            _workspace_sub: None,
            _session_sub: None,
        }
    }

    pub fn from_state(state: SharedSessionState) -> Self {
        Self {
            state,
            active_document: None,
            active_session: None,
            _workspace_sub: None,
            _session_sub: None,
        }
    }

    pub fn state(&self) -> &SharedSessionState {
        &self.state
    }

    pub fn active_document(&self) -> Option<DocumentId> {
        self.active_document
    }

    pub fn active_session(&self) -> Option<Entity<DocumentSessionEntity>> {
        self.active_session.clone()
    }

    pub fn selection(&self) -> &Selection {
        self.state.selection()
    }

    pub fn active_line(&self) -> Option<LineId> {
        self.state.active_line()
    }

    pub fn playback(&self) -> PlaybackCursor {
        self.state.playback()
    }

    pub fn generations(&self) -> SessionGenerations {
        self.state.generations()
    }

    pub fn diff_since(&self, since: SessionGenerations) -> SessionDiff {
        self.state.diff_since(since)
    }

    /// Binds this shared session mirror to `workspace`, automatically tracking active-tab switches
    /// and forwarding selection/playback mutations from the active [`DocumentSessionEntity`].
    pub fn bind_workspace(&mut self, workspace: &Entity<WorkspaceEntity>, cx: &mut Context<Self>) {
        let (doc_id, session) = {
            let ws = workspace.read(cx);
            (ws.active_document(), ws.active_session_entity())
        };
        self.attach_active(doc_id, session, cx);
        self._workspace_sub = Some(cx.subscribe(
            workspace,
            |this, _ws, event: &ActiveDocumentChanged, cx| {
                this.attach_active(event.current, event.session.clone(), cx);
            },
        ));
    }

    /// Mirrors the document `window` shows, whichever window is active.
    pub fn bind_window(
        &mut self,
        workspace: &Entity<WorkspaceEntity>,
        window: WindowId,
        cx: &mut Context<Self>,
    ) {
        let (doc_id, session) = {
            let ws = workspace.read(cx);
            (ws.active_in(window), ws.active_session_in(window))
        };
        self.attach_active(doc_id, session, cx);
        self._workspace_sub = Some(cx.subscribe(
            workspace,
            move |this, _ws, event: &WindowDocumentChanged, cx| {
                if event.window == window {
                    this.attach_active(event.current, event.session.clone(), cx);
                }
            },
        ));
    }

    fn attach_active(
        &mut self,
        doc_id: Option<DocumentId>,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        let other_document = self.active_document != doc_id;
        self.active_document = doc_id;
        self.active_session = session.clone();
        self._session_sub = session.as_ref().map(|entity| {
            cx.subscribe(
                entity,
                |this, session, event: &DocumentSessionChanged, cx| {
                    if event.diff.selection || event.diff.playback || event.diff.document {
                        let (sel, pb) = {
                            let s = session.read(cx);
                            (s.selection().clone(), s.playback())
                        };
                        this.sync_fields(sel, pb, event.diff.document, cx);
                    }
                },
            )
        });
        let (selection, playback) = match &session {
            Some(entity) => {
                let s = entity.read(cx);
                (s.selection().clone(), s.playback())
            }
            None => (Selection::default(), PlaybackCursor::default()),
        };
        self.sync_fields(selection, playback, other_document, cx);
    }

    fn sync_fields(
        &mut self,
        selection: Selection,
        playback: PlaybackCursor,
        document_changed: bool,
        cx: &mut Context<Self>,
    ) {
        let before = self.state.generations();
        self.state.set_selection(selection);
        self.state.set_playback(playback);
        let diff = SessionDiff {
            document: document_changed,
            ..self.state.diff_since(before)
        };
        if diff.any() {
            cx.emit(diff);
            cx.notify();
        }
    }

    pub fn set_selection(&mut self, selection: Selection, cx: &mut Context<Self>) -> bool {
        let before = self.state.generations();
        if !self.state.set_selection(selection) {
            return false;
        }
        cx.emit(self.state.diff_since(before));
        cx.notify();
        true
    }

    pub fn set_active_line(&mut self, active: Option<LineId>, cx: &mut Context<Self>) -> bool {
        let before = self.state.generations();
        if !self.state.set_active_line(active) {
            return false;
        }
        cx.emit(self.state.diff_since(before));
        cx.notify();
        true
    }

    pub fn set_playback(&mut self, cursor: PlaybackCursor, cx: &mut Context<Self>) -> bool {
        let before = self.state.generations();
        if !self.state.set_playback(cursor) {
            return false;
        }
        cx.emit(self.state.diff_since(before));
        cx.notify();
        true
    }
}

#[derive(Debug)]
pub struct DocumentSessionChanged {
    pub diff: SessionDiff,
    pub events: Vec<SessionEvent>,
    pub load_progress: Option<LoadProgress>,
}

struct ActiveLoad {
    handle: LoadHandle,
    receiver: mpsc::Receiver<LoadCompletion>,
}

/// Writes the edits an editor still holds, before history moves, saves, script runs and exports with steps.
pub type DraftFlushHook = Arc<dyn Fn(&mut DocumentSession, &mut App) + Send + Sync>;

/// Thin GPUI [`gpui::Entity`] adapter over [`DocumentSession`] with lock-free background load bridging.
pub struct DocumentSessionEntity {
    session: DocumentSession,
    active_load: Option<ActiveLoad>,
    last_reported_progress: Option<LoadProgress>,
    before_history_move: Vec<(u64, DraftFlushHook)>,
    next_hook_id: u64,
}

impl EventEmitter<DocumentSessionChanged> for DocumentSessionEntity {}

impl DocumentSessionEntity {
    pub fn new(session: DocumentSession) -> Self {
        Self {
            session,
            active_load: None,
            last_reported_progress: None,
            before_history_move: Vec::new(),
            next_hook_id: 1,
        }
    }

    pub fn add_before_history_move_hook(&mut self, hook: DraftFlushHook) -> u64 {
        let id = self.next_hook_id;
        self.next_hook_id = self.next_hook_id.wrapping_add(1).max(1);
        self.before_history_move.push((id, hook));
        id
    }

    pub fn remove_before_history_move_hook(&mut self, id: u64) -> bool {
        let before = self.before_history_move.len();
        self.before_history_move
            .retain(|(hook_id, _)| *hook_id != id);
        self.before_history_move.len() != before
    }

    fn flush_before_history_move(&mut self, cx: &mut Context<Self>) {
        if self.before_history_move.is_empty() {
            return;
        }
        let hooks: Vec<DraftFlushHook> = self
            .before_history_move
            .iter()
            .map(|(_, hook)| Arc::clone(hook))
            .collect();
        for hook in hooks {
            hook(&mut self.session, &mut *cx);
        }
    }

    pub fn new_empty_ass() -> Self {
        Self::new(DocumentSession::new_empty_ass())
    }

    pub fn session(&self) -> &DocumentSession {
        &self.session
    }

    pub fn document(&self) -> &SubtitleDocument {
        self.session.document()
    }

    pub fn parts(&self) -> &DocumentParts<SharedLine> {
        self.session.parts()
    }

    pub fn shared_state(&self) -> &SharedSessionState {
        self.session.shared_state()
    }

    pub fn selection(&self) -> &Selection {
        self.session.selection()
    }

    pub fn playback(&self) -> PlaybackCursor {
        self.session.playback()
    }

    pub fn generations(&self) -> SessionGenerations {
        self.session.generations()
    }

    pub fn diff_since(&self, since: SessionGenerations) -> SessionDiff {
        self.session.diff_since(since)
    }

    pub fn is_dirty(&self) -> bool {
        self.session.is_dirty()
    }

    pub fn can_undo(&self) -> bool {
        self.session.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.session.can_redo()
    }

    pub fn draft_line(&self) -> Option<LineId> {
        self.session.draft_line()
    }

    pub fn draft_text(&self) -> Option<&[u8]> {
        self.session.draft_text()
    }

    pub fn draft_record(&self) -> Option<Line> {
        self.session.draft_record()
    }

    pub fn draft_change(&self) -> Option<(LineId, &DraftChange)> {
        self.session.draft_change()
    }

    pub fn draft_problem(&self) -> Option<DraftProblem> {
        self.session.draft_problem()
    }

    pub fn history_steps(&self) -> Vec<HistoryStep> {
        self.session.history_steps()
    }

    pub fn active_load_handle(&self) -> Option<LoadHandle> {
        self.active_load.as_ref().map(|l| l.handle.clone())
    }

    pub fn replace_session(&mut self, mut session: DocumentSession, cx: &mut Context<Self>) {
        session.set_protected(self.session.is_protected());
        self.session = session;
        let events = self.session.drain_events();
        cx.emit(DocumentSessionChanged {
            diff: SessionDiff {
                document: true,
                draft: true,
                selection: true,
                playback: true,
                save: true,
                history: true,
                load: false,
            },
            events,
            load_progress: None,
        });
        cx.notify();
    }

    /// See [`DocumentSession::move_selection`].
    pub fn set_selection(&mut self, selection: Selection, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, |s| s.move_selection(selection))
    }

    pub fn navigate_to(&mut self, line: LineId, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, |s| s.navigate_to(line))
    }

    pub fn set_playback(&mut self, cursor: PlaybackCursor, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, |s| s.set_playback(cursor))
    }

    pub fn set_playback_position(
        &mut self,
        position: DocumentTime,
        frame: Option<i64>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.mutate(cx, |s| s.set_playback_position(position, frame))
    }

    pub fn set_playing(&mut self, playing: bool, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, |s| s.set_playing(playing))
    }

    pub fn set_invalid_commit_policy(&mut self, policy: InvalidCommitPolicy) {
        self.session.set_invalid_commit_policy(policy);
    }

    pub fn edit_draft(
        &mut self,
        line: LineId,
        change: &DraftChange,
        cx: &mut Context<Self>,
    ) -> bool {
        self.mutate(cx, |s| s.edit_draft(line, change))
    }

    pub fn edit_draft_text(&mut self, line: LineId, text: Vec<u8>, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, |s| s.edit_draft_text(line, text))
    }

    pub fn commit_draft(&mut self, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, DocumentSession::commit_draft)
    }

    pub fn commit_draft_as(&mut self, name: impl Into<Vec<u8>>, cx: &mut Context<Self>) -> bool {
        let name = name.into();
        self.mutate(cx, |s| s.commit_draft_as(name))
    }

    pub fn commit_draft_to_selected(
        &mut self,
        name: impl Into<Vec<u8>>,
        leaving: bool,
        companion: Option<Companion<'_>>,
        amending: Option<ContentId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let name = name.into();
        self.mutate(cx, |s| {
            s.commit_draft_to_selected(name, leaving, companion, amending)
        })
    }

    pub fn discard_draft(&mut self, cx: &mut Context<Self>) {
        let before = self.session.generations();
        self.session.discard_draft();
        self.finish_mutation(before, cx);
    }

    pub fn begin_transaction(&mut self, name: impl Into<Vec<u8>>) -> bool {
        self.session.begin_transaction(name)
    }

    pub fn commit_transaction(&mut self, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, DocumentSession::commit_transaction)
    }

    pub fn rollback_transaction(&mut self, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, DocumentSession::rollback_transaction)
    }

    pub fn run<F>(
        &mut self,
        command: Command<F>,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandRefusal>
    where
        F: FnOnce(&mut SubtitleDocument) -> bool,
    {
        let before = self.session.generations();
        let res = self.session.run(command);
        self.finish_mutation(before, cx);
        res
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        let before = self.session.generations();
        self.flush_before_history_move(cx);
        let changed = self.session.undo();
        self.finish_mutation(before, cx);
        changed
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        let before = self.session.generations();
        self.flush_before_history_move(cx);
        let changed = self.session.redo();
        self.finish_mutation(before, cx);
        changed
    }

    pub fn go_to(&mut self, step: usize, cx: &mut Context<Self>) -> bool {
        let before = self.session.generations();
        self.flush_before_history_move(cx);
        let changed = self.session.go_to(step);
        self.finish_mutation(before, cx);
        changed
    }

    pub fn prepare_save(&mut self) -> Result<SaveSnapshot, DraftProblem> {
        self.session.prepare_save()
    }

    /// Commits the edits that the before-history-move hooks still hold.
    pub fn commit_pending_edits(&mut self, cx: &mut Context<Self>) {
        let before = self.session.generations();
        self.flush_before_history_move(cx);
        self.finish_mutation(before, cx);
    }

    pub fn prepare_save_with_flush(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<SaveSnapshot, DraftProblem> {
        let before = self.session.generations();
        self.flush_before_history_move(cx);
        let result = self.session.prepare_save();
        self.finish_mutation(before, cx);
        result
    }

    pub fn mark_saved(&mut self, content: ContentId, cx: &mut Context<Self>) {
        let before = self.session.generations();
        self.session.mark_saved(content);
        self.finish_mutation(before, cx);
    }

    /// Changes the file format behind the document, in every undo step too.
    pub fn set_native(&mut self, native: Option<&NativeSource>, cx: &mut Context<Self>) {
        let before = self.session.generations();
        self.session.set_native(native);
        self.finish_mutation(before, cx);
    }

    pub(crate) fn apply_save_metadata(
        &mut self,
        completion: &SaveCompletion,
        status: SaveStatus,
        cx: &mut Context<Self>,
    ) {
        let before = self.session.generations();
        if !completion.outcome.published() {
            self.session.record_save_status(status);
            self.finish_mutation(before, cx);
            return;
        }
        self.session.mark_saved(completion.content);
        self.session.record_save_status(status);
        if let Some(ref row) = completion.active_line {
            self.session.amend_script_info(ACTIVE_LINE_KEY, row.clone());
            self.session
                .amend_project_garbage(ACTIVE_LINE_KEY, row.clone());
        }
        if let Some(ref layout) = completion.layout {
            self.session
                .amend_hikari_property(LAYOUT_KEY, layout.clone());
        }
        self.finish_mutation(before, cx);
    }

    /// Starts a cancellable background load on `pool` with default options, waking the caller via `wake`.
    pub fn start_load(
        &mut self,
        pool: &TaskPool,
        path: PathBuf,
        replaces: Option<ReloadTarget>,
        wake: Option<WakeFn>,
        cx: &mut Context<Self>,
    ) -> LoadHandle {
        self.start_load_with_options(
            pool,
            path,
            replaces,
            BackgroundLoadOptions::default(),
            wake,
            cx,
        )
    }

    /// Starts a cancellable background load on `pool` with explicit load limits and format hooks.
    pub fn start_load_with_options(
        &mut self,
        pool: &TaskPool,
        path: PathBuf,
        replaces: Option<ReloadTarget>,
        options: BackgroundLoadOptions,
        wake: Option<WakeFn>,
        cx: &mut Context<Self>,
    ) -> LoadHandle {
        if let Some(prev) = self.active_load.take() {
            prev.handle.cancel();
        }
        let (handle, receiver) =
            start_background_load_with_options(pool, path, replaces, options, wake);
        let progress = handle.progress();
        self.last_reported_progress = Some(progress);
        self.active_load = Some(ActiveLoad {
            handle: handle.clone(),
            receiver,
        });
        cx.emit(DocumentSessionChanged {
            diff: SessionDiff::default(),
            events: Vec::new(),
            load_progress: Some(progress),
        });
        cx.notify();
        handle
    }

    pub fn cancel_load(&mut self) {
        if let Some(active) = &self.active_load {
            active.handle.cancel();
        }
    }

    /// Polls in-flight background load progress and terminal completion without blocking.
    pub fn poll_load(&mut self, cx: &mut Context<Self>) -> Option<LoadCompletion> {
        let active = self.active_load.as_ref()?;
        let progress = active.handle.progress();
        if let Ok(completion) = active.receiver.try_recv() {
            self.active_load = None;
            self.last_reported_progress = None;
            let event = match &completion {
                LoadCompletion::Loaded(staged) => LoadEvent::Loaded {
                    path: staged.path.clone(),
                    lines: staged.loaded.document.lines().count(),
                    diagnostics: staged.loaded.diagnostics.len(),
                },
                LoadCompletion::Cancelled { path } => LoadEvent::Cancelled { path: path.clone() },
                LoadCompletion::Failed { path, error } => LoadEvent::Failed {
                    path: path.clone(),
                    error: error.clone(),
                },
            };
            self.session.record_load_finished(event);
            let events = self.session.drain_events();
            cx.emit(DocumentSessionChanged {
                diff: SessionDiff::default(),
                events,
                load_progress: Some(progress),
            });
            cx.notify();
            return Some(completion);
        }
        if self.last_reported_progress != Some(progress) {
            self.last_reported_progress = Some(progress);
            self.session.record_load_progress(progress);
            let events = self.session.drain_events();
            cx.emit(DocumentSessionChanged {
                diff: SessionDiff::default(),
                events,
                load_progress: Some(progress),
            });
            cx.notify();
        }
        None
    }

    /// Runs `f` against the underlying [`DocumentSession`] and emits [`DocumentSessionChanged`]
    /// if any generation or event changed.
    pub fn update_session<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentSession) -> R,
    ) -> R {
        let before = self.session.generations();
        let out = f(&mut self.session);
        self.finish_mutation(before, cx);
        out
    }

    /// [`Self::update_session`] for an `f` that needs the app too.
    pub fn update_session_with<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentSession, &mut App) -> R,
    ) -> R {
        let before = self.session.generations();
        let out = f(&mut self.session, cx);
        self.finish_mutation(before, cx);
        out
    }

    /// Takes the underlying [`DocumentSession`] and its generations without emitting change events.
    pub fn take_session(&mut self) -> (DocumentSession, SessionGenerations) {
        let before = self.session.generations();
        let session = std::mem::replace(&mut self.session, DocumentSession::new_empty_ass());
        (session, before)
    }

    /// Restores a taken [`DocumentSession`] and emits [`DocumentSessionChanged`] if anything changed.
    pub fn return_session(
        &mut self,
        session: DocumentSession,
        before: SessionGenerations,
        cx: &mut Context<Self>,
    ) {
        self.session = session;
        self.finish_mutation(before, cx);
    }

    fn mutate<F>(&mut self, cx: &mut Context<Self>, f: F) -> bool
    where
        F: FnOnce(&mut DocumentSession) -> bool,
    {
        let before = self.session.generations();
        let changed = f(&mut self.session);
        self.finish_mutation(before, cx);
        changed
    }

    fn finish_mutation(&mut self, before: SessionGenerations, cx: &mut Context<Self>) {
        let diff = self.session.diff_since(before);
        let events = self.session.drain_events();
        if diff.any() || !events.is_empty() {
            cx.emit(DocumentSessionChanged {
                diff,
                events,
                load_progress: None,
            });
            cx.notify();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceChanged {
    Opened(DocumentId),
    Activated(Option<DocumentId>),
    Closed(DocumentId),
    /// `new` takes `old`'s place in the tabs; always sent before `old`'s `Closed`.
    Replaced {
        old: DocumentId,
        new: DocumentId,
        /// `new` also takes over the video that `old` shows.
        keeps_video: bool,
    },
    Saved(DocumentId),
    TabLabelsChanged,
    Reference(Option<DocumentId>),
}

/// Event emitted by [`WorkspaceEntity`] whenever the active document tab changes.
#[derive(Clone)]
pub struct ActiveDocumentChanged {
    pub previous: Option<DocumentId>,
    pub current: Option<DocumentId>,
    pub session: Option<Entity<DocumentSessionEntity>>,
}

/// Emitted by [`WorkspaceEntity`] when one shell window shows another document.
#[derive(Clone)]
pub struct WindowDocumentChanged {
    pub window: WindowId,
    pub previous: Option<DocumentId>,
    pub current: Option<DocumentId>,
    pub session: Option<Entity<DocumentSessionEntity>>,
}

/// A tab's name and, with unsaved changes, its place in the undo history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabText {
    pub name: String,
    pub unsaved_step: Option<usize>,
}

struct DocumentMeta {
    destination: Option<PathBuf>,
    imported_from: Option<PathBuf>,
    suggested_path: Option<PathBuf>,
    track_of: Option<PathBuf>,
    known_bytes: Option<Vec<u8>>,
    generation: u64,
    last_save: Option<SaveStatus>,
}

/// Thin GPUI [`gpui::Entity`] workspace managing open [`DocumentSessionEntity`] instances and the active tab.
pub struct WorkspaceEntity {
    sessions: HashMap<DocumentId, Entity<DocumentSessionEntity>>,
    meta: HashMap<DocumentId, DocumentMeta>,
    tab_order: Vec<TabId>,
    open_order: Vec<DocumentId>,
    views: HashMap<ViewTabId, ViewTab>,
    shown_views: HashMap<WindowId, ShownView>,
    next_view: u64,
    active: Option<DocumentId>,
    active_window: WindowId,
    other_active: HashMap<WindowId, DocumentId>,
    document_windows: HashMap<DocumentId, WindowId>,
    reference: Option<DocumentId>,
    next_document: u64,
    save_options: SaveOptions,
    generator_version: Option<Vec<u8>>,
    tab_text_max_chars: usize,
    project_garbage_source: Option<ProjectGarbageSource>,
    opened_file_hook: Option<OpenedFileHook>,
    titles: HashMap<DocumentId, String>,
    loading: HashSet<DocumentId>,
}

/// Builds a document's `[Aegisub Project Garbage]` edits for a save to the given destination. The
/// window is the one that shows the document. Runs while the workspace is being updated, so it
/// can't read the workspace.
pub type ProjectGarbageSource =
    Rc<dyn Fn(DocumentId, &Path, Option<WindowId>, &App) -> Vec<ProjectGarbageEdit>>;

/// Prepares a file opened as a new tab in the given window, before the tab shows it.
/// Reloads and references don't run it.
pub type OpenedFileHook = Rc<dyn Fn(WindowId, &mut DocumentSession, &App)>;

impl EventEmitter<WorkspaceChanged> for WorkspaceEntity {}
impl EventEmitter<ActiveDocumentChanged> for WorkspaceEntity {}
impl EventEmitter<WindowDocumentChanged> for WorkspaceEntity {}

impl Default for WorkspaceEntity {
    fn default() -> Self {
        Self::new()
    }
}

fn opened_session(loaded: Loaded) -> DocumentSession {
    let mut session = DocumentSession::from_loaded(loaded);
    select_saved_active_line(&mut session);
    session
}

/// The index of `.hss` in the choices of `documents.newFormat`.
pub const NEW_FORMAT_HSS: i64 = 0;

fn new_documents_are_hss(window: WindowId, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        let settings = settings.0.read(cx);
        settings.integer(ids::DOCUMENTS_NEW_FORMAT, window) == NEW_FORMAT_HSS
    })
}

fn new_session(window: WindowId, cx: &App) -> DocumentSession {
    let styles = cx
        .try_global::<NewFileStylesSource>()
        .map(|source| source.0)
        .and_then(|source| source(window, cx));
    let mut session = DocumentSession::new_ass(styles.as_ref());
    if new_documents_are_hss(window, cx)
        && let Ok(native) = new_hss()
    {
        session.set_native(native.as_ref());
    }
    session
}

/// The styles a file made in a window starts with; the built-in one without it.
pub struct NewFileStylesSource(pub fn(WindowId, &App) -> Option<NewFileStyles>);

impl Global for NewFileStylesSource {}

impl WorkspaceEntity {
    pub fn new() -> Self {
        Self {
            sessions: HashMap::new(),
            meta: HashMap::new(),
            tab_order: Vec::new(),
            open_order: Vec::new(),
            views: HashMap::new(),
            shown_views: HashMap::new(),
            next_view: 0,
            active: None,
            active_window: WindowId(0),
            other_active: HashMap::new(),
            document_windows: HashMap::new(),
            reference: None,
            next_document: 1,
            save_options: SaveOptions::default(),
            generator_version: None,
            tab_text_max_chars: crate::preferences::DEFAULT_TAB_TEXT_MAX_CHARS,
            project_garbage_source: None,
            opened_file_hook: None,
            titles: HashMap::new(),
            loading: HashSet::new(),
        }
    }

    pub fn set_project_garbage_source(&mut self, source: ProjectGarbageSource) {
        self.project_garbage_source = Some(source);
    }

    /// The `[Aegisub Project Garbage]` edits a copy of `id` written for `destination` takes.
    pub fn project_garbage_to_save(
        &self,
        id: DocumentId,
        destination: &Path,
        cx: &App,
    ) -> Vec<ProjectGarbageEdit> {
        let ass = self
            .session(id, cx)
            .is_some_and(|s| s.parts().format == SubtitleFormat::Ass);
        let source = self.project_garbage_source.as_ref().filter(|_| ass);
        source
            .map(|source| {
                let shown_in = self
                    .window_of(id)
                    .filter(|&window| self.active_in(window) == Some(id));
                source(id, destination, shown_in, cx)
            })
            .unwrap_or_default()
    }

    pub fn set_opened_file_hook(&mut self, hook: OpenedFileHook) {
        self.opened_file_hook = Some(hook);
    }

    pub fn tab_text_max_chars(&self) -> usize {
        self.tab_text_max_chars
    }

    /// Updates `program.tabTextMaxChars` live and emits [`WorkspaceChanged::TabLabelsChanged`] when changed.
    pub fn set_tab_text_max_chars(&mut self, raw_chars: i64, cx: &mut Context<Self>) -> bool {
        let next = crate::preferences::effective_tab_text_max_chars(raw_chars);
        if self.tab_text_max_chars == next {
            return false;
        }
        self.tab_text_max_chars = next;
        cx.emit(WorkspaceChanged::TabLabelsChanged);
        cx.notify();
        true
    }

    /// The file name, else the title, else the translated "Untitled".
    pub fn tab_name(&self, id: DocumentId, cx: &App) -> Option<String> {
        self.meta.get(&id)?;
        Some(self.name(id).unwrap_or_else(|| {
            cx.try_global::<I18nHandle>()
                .map(|i18n| i18n.0.read(cx).get("documents-untitled").into_owned())
                .unwrap_or_default()
        }))
    }

    /// The tab's text, cut to `program.tabTextMaxChars` with the undo step and its star counted in.
    /// A line that is being edited marks its tab only while another tab is shown.
    pub fn tab_text(&self, id: DocumentId, cx: &App) -> Option<TabText> {
        let name = self.tab_name(id, cx)?;
        let shown = self
            .window_of(id)
            .is_some_and(|window| self.current_tab(window) == Some(TabId::Document(id)));
        let unsaved_step = self
            .session(id, cx)
            .filter(|session| session.has_unsaved_steps() || (!shown && session.is_dirty()))
            .map(|session| session.history_cursor());
        let mark = unsaved_step.map_or(0, |step| step.to_string().len() + 1);
        let room = self.tab_text_max_chars.saturating_sub(mark);
        Some(TabText {
            name: name.chars().take(room).collect(),
            unsaved_step,
        })
    }

    /// [`tab_text`](Self::tab_text) as one string, such as `3*episode.ass`.
    pub fn tab_label(&self, id: DocumentId, cx: &App) -> Option<String> {
        self.tab_text(id, cx).map(|text| match text.unsaved_step {
            Some(step) => format!("{step}*{}", text.name),
            None => text.name,
        })
    }

    pub fn set_save_options(&mut self, options: SaveOptions) {
        self.save_options = options;
    }

    pub fn save_options(&self) -> SaveOptions {
        self.save_options
    }

    pub fn set_generator_version(&mut self, version: Option<Vec<u8>>) {
        self.generator_version = version;
    }

    pub fn open_documents(&self) -> &[DocumentId] {
        &self.open_order
    }

    pub fn active_document(&self) -> Option<DocumentId> {
        self.active
    }

    pub fn active_session_entity(&self) -> Option<Entity<DocumentSessionEntity>> {
        self.active.and_then(|id| self.sessions.get(&id).cloned())
    }

    pub fn session_entity(&self, id: DocumentId) -> Option<Entity<DocumentSessionEntity>> {
        self.sessions.get(&id).cloned()
    }

    pub fn document_of(&self, session: &Entity<DocumentSessionEntity>) -> Option<DocumentId> {
        self.sessions
            .iter()
            .find(|(_, entity)| *entity == session)
            .map(|(id, _)| *id)
    }

    pub fn active_session<'a>(&self, cx: &'a App) -> Option<&'a DocumentSession> {
        self.active
            .and_then(|id| self.sessions.get(&id))
            .map(|entity| entity.read(cx).session())
    }

    pub fn session<'a>(&self, id: DocumentId, cx: &'a App) -> Option<&'a DocumentSession> {
        self.sessions
            .get(&id)
            .map(|entity| entity.read(cx).session())
    }

    pub fn destination(&self, id: DocumentId) -> Option<&Path> {
        self.meta
            .get(&id)
            .and_then(|entry| entry.destination.as_deref())
    }

    /// The file `id` was opened from: its own, or the one a format that can't be saved was read from.
    pub fn source_file(&self, id: DocumentId) -> Option<&Path> {
        let meta = self.meta.get(&id)?;
        meta.destination
            .as_deref()
            .or(meta.imported_from.as_deref())
    }

    pub fn set_destination(
        &mut self,
        id: DocumentId,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(meta) = self.meta.get_mut(&id) else {
            return false;
        };
        if meta.destination == path {
            return false;
        }
        meta.destination = path;
        cx.emit(WorkspaceChanged::TabLabelsChanged);
        cx.notify();
        true
    }

    /// Where a save of `id` starts: its source file, or the path [`Self::suggest_path`] gave it.
    pub fn suggested_path(&self, id: DocumentId) -> Option<&Path> {
        self.source_file(id)
            .or_else(|| self.meta.get(&id)?.suggested_path.as_deref())
    }

    /// Names a document that has no file after `path`, which need not exist.
    pub fn suggest_path(&mut self, id: DocumentId, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(name) = path.file_name() {
            self.set_title(id, name.to_string_lossy(), cx);
        }
        if let Some(meta) = self.meta.get_mut(&id) {
            meta.suggested_path = Some(path);
        }
    }

    /// The video that `id` was a subtitle track of when it was opened.
    pub fn track_of(&self, id: DocumentId) -> Option<&Path> {
        self.meta.get(&id)?.track_of.as_deref()
    }

    pub fn set_track_of(&mut self, id: DocumentId, video: PathBuf, cx: &mut Context<Self>) {
        if let Some(meta) = self.meta.get_mut(&id) {
            meta.track_of = Some(video);
            cx.notify();
        }
    }

    /// The tab title of a document that has no file yet, such as "name (recovered)".
    pub fn set_title(&mut self, id: DocumentId, title: impl Into<String>, cx: &mut Context<Self>) {
        if self.meta.contains_key(&id) {
            self.titles.insert(id, title.into());
            cx.emit(WorkspaceChanged::TabLabelsChanged);
            cx.notify();
        }
    }

    pub fn title(&self, id: DocumentId) -> Option<&str> {
        self.titles.get(&id).map(String::as_str)
    }

    /// The name of the document's file, or its title while it has none.
    pub fn name(&self, id: DocumentId) -> Option<String> {
        self.destination(id)
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| self.title(id).map(str::to_owned))
    }

    pub fn known_bytes(&self, id: DocumentId) -> Option<&[u8]> {
        self.meta
            .get(&id)
            .and_then(|entry| entry.known_bytes.as_deref())
    }

    pub fn set_known_bytes(&mut self, id: DocumentId, bytes: Vec<u8>) {
        if let Some(entry) = self.meta.get_mut(&id) {
            entry.known_bytes = Some(bytes);
        }
    }

    pub fn generation(&self, id: DocumentId) -> u64 {
        self.meta.get(&id).map_or(0, |entry| entry.generation)
    }

    pub fn last_save(&self, id: DocumentId) -> Option<SaveStatus> {
        self.meta.get(&id).and_then(|entry| entry.last_save)
    }

    /// The status bar text for a document's last save, or `None` when there is nothing to say.
    pub fn save_status_ftl(&self, id: DocumentId, cx: &App) -> Option<&'static str> {
        Some(match self.last_save(id)?.outcome {
            None => "editor-saving",
            Some(WriteOutcome::Written) if self.session(id, cx)?.is_dirty() => return None,
            Some(WriteOutcome::Written) => "editor-saved",
            Some(WriteOutcome::DurabilityUncertain) => "editor-saved-the-disk-could-not",
            Some(WriteOutcome::Cancelled) => "editor-save-cancelled-nothing-was-written",
            Some(WriteOutcome::Failed) => "editor-save-failed-the-file-on",
        })
    }

    pub fn create_new(&mut self, cx: &mut Context<Self>) -> DocumentId {
        self.create_new_in(self.active_window, cx)
    }

    pub fn create_new_in(&mut self, window: WindowId, cx: &mut Context<Self>) -> DocumentId {
        let session = new_session(window, cx);
        let entity = cx.new(|_| DocumentSessionEntity::new(session));
        self.open_tab(window, entity, None, None, cx)
    }

    pub fn create_unsaved(
        &mut self,
        document: SubtitleDocument,
        cx: &mut Context<Self>,
    ) -> DocumentId {
        self.create_unsaved_in(self.active_window, document, cx)
    }

    pub fn create_unsaved_in(
        &mut self,
        window: WindowId,
        document: SubtitleDocument,
        cx: &mut Context<Self>,
    ) -> DocumentId {
        let id = self.take_document_id();
        self.open_unsaved_as(id, window, document, cx);
        id
    }

    fn open_unsaved_as(
        &mut self,
        id: DocumentId,
        window: WindowId,
        document: SubtitleDocument,
        cx: &mut Context<Self>,
    ) {
        let mut session = DocumentSession::new(document, false);
        session.mark_unsaved();
        select_saved_active_line(&mut session);
        let entity = cx.new(|_| DocumentSessionEntity::new(session));
        self.open_tab_as(id, window, entity, None, None, cx);
    }

    fn open_tab(
        &mut self,
        window: WindowId,
        entity: Entity<DocumentSessionEntity>,
        destination: Option<PathBuf>,
        known_bytes: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) -> DocumentId {
        let id = self.take_document_id();
        self.open_tab_as(id, window, entity, destination, known_bytes, cx);
        id
    }

    fn open_tab_as(
        &mut self,
        id: DocumentId,
        window: WindowId,
        entity: Entity<DocumentSessionEntity>,
        destination: Option<PathBuf>,
        known_bytes: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        self.sessions.insert(id, entity);
        self.meta.insert(
            id,
            DocumentMeta {
                destination,
                imported_from: None,
                suggested_path: None,
                track_of: None,
                known_bytes,
                generation: 1,
                last_save: None,
            },
        );
        self.edit_tabs(|tabs| tabs.push(id.into()));
        self.document_windows.insert(id, window);
        cx.emit(WorkspaceChanged::Opened(id));
        self.show_in(window, Some(id), cx);
        cx.notify();
    }

    pub fn activate_staged(
        &mut self,
        staged: StagedOpen,
        cx: &mut Context<Self>,
    ) -> Result<DocumentId, LoadError> {
        self.activate_staged_in(self.active_window, staged, cx)
    }

    /// Opens a loaded file in `window`, the one it was asked for in, whichever is active by now.
    /// A reload stays in its document's window, and a reference outside the tabs isn't shown.
    pub fn activate_staged_in(
        &mut self,
        window: WindowId,
        staged: StagedOpen,
        cx: &mut Context<Self>,
    ) -> Result<DocumentId, LoadError> {
        if let Some(target) = staged.replaces {
            self.replace_loaded(target, staged, cx)?;
            if self.open_order.contains(&target.document) {
                let window = self.window_of(target.document).unwrap_or(window);
                self.show_in(window, Some(target.document), cx);
            }
            return Ok(target.document);
        }

        let imported = staged.is_import();
        let session = self.session_of_opened_file(window, imported, staged.loaded, cx);
        let entity = cx.new(|_| DocumentSessionEntity::new(session));
        if imported {
            let id = self.open_tab(window, entity, None, None, cx);
            self.note_import(id, staged.path, cx);
            return Ok(id);
        }

        Ok(self.open_tab(
            window,
            entity,
            Some(staged.path),
            Some(staged.file_bytes),
            cx,
        ))
    }

    fn session_of_opened_file(
        &self,
        window: WindowId,
        imported: bool,
        loaded: Loaded,
        cx: &App,
    ) -> DocumentSession {
        let mut session = opened_session(loaded);
        if let Some(hook) = self.opened_file_hook.clone() {
            hook(window, &mut session, cx);
        }
        if imported {
            session.mark_unsaved();
        }
        session
    }

    fn note_import(&mut self, id: DocumentId, from: PathBuf, cx: &mut Context<Self>) {
        if let Some(name) = from.with_extension("ass").file_name() {
            self.set_title(id, name.to_string_lossy(), cx);
        }
        if let Some(meta) = self.meta.get_mut(&id) {
            meta.imported_from = Some(from);
        }
    }

    fn replace_loaded(
        &mut self,
        target: ReloadTarget,
        staged: StagedOpen,
        cx: &mut Context<Self>,
    ) -> Result<(), LoadError> {
        let meta = self
            .meta
            .get_mut(&target.document)
            .ok_or(LoadError::UnknownDocument)?;
        let entity = self
            .sessions
            .get(&target.document)
            .cloned()
            .ok_or(LoadError::UnknownDocument)?;
        if meta.generation != target.expected_generation
            || entity.read(cx).session().revision() != target.expected_revision
        {
            return Err(LoadError::StaleTarget);
        }
        entity.update(cx, |doc, cx| {
            let mut next = opened_session(staged.loaded);
            next.advance_revision_past(doc.session().revision());
            doc.replace_session(next, cx);
        });
        meta.known_bytes = Some(staged.file_bytes);
        meta.generation += 1;
        meta.last_save = None;
        cx.notify();
        Ok(())
    }

    /// Shows `id` in its window and activates that window.
    pub fn set_active(&mut self, id: DocumentId, cx: &mut Context<Self>) -> bool {
        let Some(window) = self.window_of(id) else {
            return false;
        };
        if self.active == Some(id) || !self.reference_lets_activate(id, cx) {
            return false;
        }
        if self.active_in(window) != Some(id) {
            self.show_in(window, Some(id), cx);
        }
        self.activate_window(window, cx);
        cx.notify();
        true
    }

    pub fn close(&mut self, id: DocumentId, cx: &mut Context<Self>) -> bool {
        if self.sessions.remove(&id).is_none() {
            return false;
        }
        self.meta.remove(&id);
        self.titles.remove(&id);
        self.loading.remove(&id);
        self.drop_tab(id.into(), cx);
        self.reference_after_close(id, cx);
        cx.emit(WorkspaceChanged::Closed(id));
        cx.notify();
        true
    }

    pub fn prepare_save(
        &mut self,
        id: DocumentId,
        save_as: Option<PathBuf>,
        layout: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) -> Result<SavePlan, SaveRefusal> {
        let meta = self.meta.get(&id).ok_or(SaveRefusal::UnknownDocument)?;
        if self.is_loading(id) {
            return Err(SaveRefusal::NoDestination);
        }
        let entity = self
            .sessions
            .get(&id)
            .cloned()
            .ok_or(SaveRefusal::UnknownDocument)?;
        let (destination, is_save_as) = match save_as {
            Some(path) => (path, true),
            None => match meta.destination.clone() {
                Some(path) => (path, false),
                None => return Err(SaveRefusal::NoDestination),
            },
        };
        let generation = meta.generation;
        let snapshot = entity
            .update(cx, |doc, cx| doc.prepare_save_with_flush(cx))
            .map_err(|_| SaveRefusal::InvalidDraft)?;
        let active_line = active_line_to_save(entity.read(cx).session());
        let layout = layout.filter(|_| snapshot.parts.format == SubtitleFormat::Ass);
        let project_garbage = self.project_garbage_to_save(id, &destination, cx);
        Ok(SavePlan {
            document: id,
            generation,
            snapshot,
            destination,
            save_as: is_save_as,
            options: self.save_options,
            generator_version: self.generator_version.clone(),
            active_line,
            layout,
            project_garbage,
        })
    }

    /// Whether the document took it. One that was closed or read again since the save started doesn't.
    pub fn apply_save_completion(
        &mut self,
        completion: SaveCompletion,
        cx: &mut Context<Self>,
    ) -> bool {
        let doc_id = completion.document;
        let Some(meta) = self.meta.get_mut(&doc_id) else {
            return false;
        };
        if meta.generation != completion.generation {
            return false;
        }
        let status = SaveStatus {
            permit: completion.permit,
            outcome: Some(completion.outcome),
        };
        meta.last_save = Some(status);
        if completion.outcome.published() {
            if let Some(ref bytes) = completion.written_bytes {
                meta.known_bytes = Some(bytes.clone());
            }
            if completion.save_as {
                meta.destination = Some(completion.destination.clone());
            }
        }
        if let Some(entity) = self.sessions.get(&doc_id).cloned() {
            entity.update(cx, |doc, cx| {
                doc.apply_save_metadata(&completion, status, cx);
            });
        }
        if completion.outcome.published() {
            cx.emit(WorkspaceChanged::Saved(doc_id));
        }
        cx.notify();
        true
    }

    fn take_document_id(&mut self) -> DocumentId {
        let id = DocumentId(self.next_document);
        self.next_document += 1;
        id
    }
}
