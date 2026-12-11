use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use gpui::{Context, Entity, EventEmitter};
use hikari_document::{
    Command, CommandRefusal, ContentId, DocumentId, DocumentParts, DocumentSession, DocumentStore,
    DocumentTime, DraftChange, DraftProblem, HistoryStep, InvalidCommitPolicy, LineId,
    LoadCompletion, LoadError, LoadEvent, LoadHandle, LoadProgress, PlaybackCursor, ReloadTarget,
    SaveCompletion, SavePlan, SaveSnapshot, Selection, SessionDiff, SessionEvent,
    SessionGenerations, SharedLine, SharedSessionState, StagedOpen, SubtitleDocument, WakeFn,
    start_background_load,
};
use hikari_i18n::{FluentArgs, I18n, Pseudo};
use hikari_settings::{
    AutomationHotkey, Defaults, FileStore, HotkeyOverride, Hub, MemoryStorage, Reloaded, SetError,
    SettingValue, WindowId, find_setting, ids,
};
use hikari_task_pool::TaskPool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsChanged {
    pub changed_ids: Vec<&'static str>,
    pub full_reload: bool,
}

enum SettingsBackend {
    File(Box<FileStore>),
    Memory(Box<Hub>),
}

/// Thin GPUI [`gpui::Entity`] adapter over `hikari-settings` (`FileStore` or in-memory `Hub`).
pub struct SettingsEntity {
    backend: SettingsBackend,
}

impl EventEmitter<SettingsChanged> for SettingsEntity {}

impl SettingsEntity {
    pub fn open_folder(folder: impl AsRef<Path>, defaults: Defaults) -> Self {
        Self {
            backend: SettingsBackend::File(Box::new(FileStore::open(folder, defaults))),
        }
    }

    pub fn from_file_store(store: FileStore) -> Self {
        Self {
            backend: SettingsBackend::File(Box::new(store)),
        }
    }

    pub fn in_memory(defaults: Defaults) -> Self {
        Self {
            backend: SettingsBackend::Memory(Box::new(Hub::new(defaults))),
        }
    }

    pub fn file_store(&self) -> Option<&FileStore> {
        match &self.backend {
            SettingsBackend::File(store) => Some(store),
            SettingsBackend::Memory(_) => None,
        }
    }

    pub fn hub(&self) -> &Hub {
        match &self.backend {
            SettingsBackend::File(store) => store.hub(),
            SettingsBackend::Memory(hub) => hub,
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
            SettingsBackend::Memory(_) => Vec::new(),
        }
    }

    pub fn automation_hotkeys(&self) -> Vec<AutomationHotkey> {
        match &self.backend {
            SettingsBackend::File(store) => store.files().automation_hotkeys(),
            SettingsBackend::Memory(_) => Vec::new(),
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
            SettingsBackend::Memory(hub) => hub.set(id, value)?,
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
            SettingsBackend::Memory(hub) => hub.reset(id),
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
            SettingsBackend::Memory(hub) => hub.reset_all(),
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
            SettingsBackend::Memory(hub) => hub.open_window(window, project, trusted),
        }
        cx.notify();
    }

    pub fn close_window(&mut self, window: WindowId, cx: &mut Context<Self>) {
        match &mut self.backend {
            SettingsBackend::File(store) => store.close_window(window),
            SettingsBackend::Memory(hub) => hub.close_window(window),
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
            SettingsBackend::Memory(hub) => hub.set_project(window, project),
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
            SettingsBackend::Memory(hub) => hub.set_trusted(window, trusted),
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
            SettingsBackend::Memory(_) => Reloaded::default(),
        };
        if !reloaded.changed.is_empty() {
            cx.emit(SettingsChanged {
                changed_ids: reloaded.changed.clone(),
                full_reload: true,
            });
            cx.notify();
        }
        reloaded
    }

    pub fn flush(&mut self) -> bool {
        match &mut self.backend {
            SettingsBackend::File(store) => store.flush(),
            SettingsBackend::Memory(_) => true,
        }
    }

    pub fn is_dirty(&self) -> bool {
        match &self.backend {
            SettingsBackend::File(store) => store.is_dirty(),
            SettingsBackend::Memory(_) => false,
        }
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
}

impl EventEmitter<LocaleChanged> for I18nEntity {}

impl I18nEntity {
    pub fn bundled() -> Self {
        Self {
            runtime: I18n::bundled(),
            generation: 1,
        }
    }

    pub fn new(runtime: I18n) -> Self {
        Self {
            runtime,
            generation: 1,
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
        let changed = self.runtime.set_language(tag);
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
        if tag.is_empty() {
            return false;
        }
        self.set_language(&tag, cx)
    }
}

/// Thin GPUI [`gpui::Entity`] adapter over [`SharedSessionState`] for panels observing selection and playback.
pub struct SharedSessionEntity {
    state: SharedSessionState,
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
        }
    }

    pub fn from_state(state: SharedSessionState) -> Self {
        Self { state }
    }

    pub fn state(&self) -> &SharedSessionState {
        &self.state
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

/// Thin GPUI [`gpui::Entity`] adapter over [`DocumentSession`] with lock-free background load bridging.
pub struct DocumentSessionEntity {
    session: DocumentSession,
    active_load: Option<ActiveLoad>,
    last_reported_progress: Option<LoadProgress>,
}

impl EventEmitter<DocumentSessionChanged> for DocumentSessionEntity {}

impl DocumentSessionEntity {
    pub fn new(session: DocumentSession) -> Self {
        Self {
            session,
            active_load: None,
            last_reported_progress: None,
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

    pub fn history_steps(&self) -> Vec<HistoryStep> {
        self.session.history_steps()
    }

    pub fn active_load_handle(&self) -> Option<LoadHandle> {
        self.active_load.as_ref().map(|l| l.handle.clone())
    }

    pub fn replace_session(&mut self, session: DocumentSession, cx: &mut Context<Self>) {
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

    pub fn set_selection(&mut self, selection: Selection, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, |s| s.set_selection(selection))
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

    pub fn discard_draft(&mut self, cx: &mut Context<Self>) {
        let before = self.session.generations();
        self.session.discard_draft();
        self.finish_mutation(before, cx);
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
        self.mutate(cx, DocumentSession::undo)
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        self.mutate(cx, DocumentSession::redo)
    }

    pub fn prepare_save(&mut self) -> Result<SaveSnapshot, DraftProblem> {
        self.session.prepare_save()
    }

    pub fn mark_saved(&mut self, content: ContentId, cx: &mut Context<Self>) {
        let before = self.session.generations();
        self.session.mark_saved(content);
        self.finish_mutation(before, cx);
    }

    /// Starts a cancellable background load on `pool`, waking the caller via `wake`.
    pub fn start_load(
        &mut self,
        pool: &TaskPool,
        path: PathBuf,
        replaces: Option<ReloadTarget>,
        wake: Option<WakeFn>,
        cx: &mut Context<Self>,
    ) -> LoadHandle {
        if let Some(prev) = self.active_load.take() {
            prev.handle.cancel();
        }
        let (handle, receiver) = start_background_load(pool, path, replaces, wake);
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
    Saved(DocumentId),
}

/// Thin GPUI [`gpui::Entity`] adapter over [`DocumentStore`] managing open documents and the active tab.
pub struct WorkspaceEntity {
    store: DocumentStore,
    open_order: Vec<DocumentId>,
    active: Option<DocumentId>,
}

impl EventEmitter<WorkspaceChanged> for WorkspaceEntity {}

impl Default for WorkspaceEntity {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceEntity {
    pub fn new() -> Self {
        Self {
            store: DocumentStore::new(),
            open_order: Vec::new(),
            active: None,
        }
    }

    pub fn store(&self) -> &DocumentStore {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut DocumentStore {
        &mut self.store
    }

    pub fn open_documents(&self) -> &[DocumentId] {
        &self.open_order
    }

    pub fn active_document(&self) -> Option<DocumentId> {
        self.active
    }

    pub fn active_session(&self) -> Option<&DocumentSession> {
        self.active.and_then(|id| self.store.session(id))
    }

    pub fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.store.session(id)
    }

    pub fn destination(&self, id: DocumentId) -> Option<&Path> {
        self.store.destination(id)
    }

    pub fn create_new(&mut self, cx: &mut Context<Self>) -> DocumentId {
        let id = self.store.create_new();
        self.open_order.push(id);
        self.active = Some(id);
        cx.emit(WorkspaceChanged::Opened(id));
        cx.emit(WorkspaceChanged::Activated(Some(id)));
        cx.notify();
        id
    }

    pub fn activate_staged(
        &mut self,
        staged: StagedOpen,
        cx: &mut Context<Self>,
    ) -> Result<DocumentId, LoadError> {
        let id = self.store.activate(staged)?;
        if !self.open_order.contains(&id) {
            self.open_order.push(id);
            cx.emit(WorkspaceChanged::Opened(id));
        }
        self.active = Some(id);
        cx.emit(WorkspaceChanged::Activated(Some(id)));
        cx.notify();
        Ok(id)
    }

    pub fn set_active(&mut self, id: DocumentId, cx: &mut Context<Self>) -> bool {
        if self.store.session(id).is_none() || self.active == Some(id) {
            return false;
        }
        self.active = Some(id);
        cx.emit(WorkspaceChanged::Activated(Some(id)));
        cx.notify();
        true
    }

    pub fn close(&mut self, id: DocumentId, cx: &mut Context<Self>) -> bool {
        if !self.store.close(id) {
            return false;
        }
        let prev_idx = self.open_order.iter().position(|&d| d == id);
        self.open_order.retain(|&d| d != id);
        if self.active == Some(id) {
            self.active = prev_idx.and_then(|i| {
                self.open_order
                    .get(i)
                    .or_else(|| i.checked_sub(1).and_then(|p| self.open_order.get(p)))
                    .copied()
            });
            cx.emit(WorkspaceChanged::Activated(self.active));
        }
        cx.emit(WorkspaceChanged::Closed(id));
        cx.notify();
        true
    }

    pub fn prepare_save(
        &mut self,
        id: DocumentId,
        save_as: Option<PathBuf>,
        layout: Option<Vec<u8>>,
    ) -> Result<SavePlan, hikari_document::SaveRefusal> {
        self.store.prepare_save(id, save_as, layout)
    }

    pub fn apply_save_completion(&mut self, completion: SaveCompletion, cx: &mut Context<Self>) {
        let doc_id = completion.document;
        self.store.apply_save_completion(completion);
        cx.emit(WorkspaceChanged::Saved(doc_id));
        cx.notify();
    }
}
