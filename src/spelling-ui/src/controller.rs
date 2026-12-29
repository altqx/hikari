use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription, Task};
use hikari_document::{CommandRefusal, DocumentSession, LineId, SubtitleDocument};
use hikari_grammar::{byte_to_utf16, display_offset, project};
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::{
    ServiceError, SpellCheckStatus as SeamsSpellCheckStatus, SpellChecker as SeamsSpellChecker,
    SpellMark as SeamsSpellMark, SpellMarkKind as SeamsSpellMarkKind,
    SpellWordTier as SeamsSpellWordTier,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    I18nHandle, LogSeverity, PluginContent, SettingsChanged, SettingsEntity, log_line,
    plugin_content, project_overrides,
};
use hikari_spelling::{
    FoundMisspell, LoadedDictionaries, PluginDictionary, SharedSpellChecker, SpellCheckWalk,
    SpellChecker, SpellMarkKind, SpellMarks, SpellScratch, SpellStatus, SpellingBackendLoader,
    SpellingText, WalkOptions, WalkResult, WordTier, legacy_spelling_text, spells_translation,
};
use hikari_subtitle::{Line, SubtitleFormat};
use hikari_task_pool::TaskPool;

pub const SPELL_CHECK_COMMAND_ID: &str = "GLOBAL_OPEN_SPELLCHECKER";

/// Events emitted by [`SpellingServiceEntity`] for live editor, grid, and panel synchronization (`#1793`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpellingUiEvent {
    SpellingChanged,
    /// Words were added to or removed from a dictionary other windows may be using.
    WordsChanged(WordTier),
    /// A dictionary finished loading, so a check that waits for it can start.
    DictionaryReady,
}

/// Global handle to the active [`SpellingServiceEntity`].
#[derive(Clone)]
pub struct SpellingServiceHandle(pub Entity<SpellingServiceEntity>);

impl Global for SpellingServiceHandle {}

/// Snapshot of the interactive spellchecker walk shown in the Spellchecker dock panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpellingWalkViewState {
    pub has_document: bool,
    pub spelling_on: bool,
    pub has_dictionary: bool,
    pub dictionary_language: String,
    pub current: Option<FoundMisspell>,
    pub shown_selection_utf16: Option<Range<usize>>,
    pub line_number: usize,
    pub total_lines: usize,
    pub found_so_far: usize,
    pub lines_checked: usize,
    pub replaced: usize,
    pub ignored: usize,
    pub added: usize,
    pub restarted: bool,
    pub unchanged: bool,
    pub refused: bool,
    pub status_line: String,
    pub empty_heading: String,
    pub empty_detail: String,
    pub empty_action: String,
    pub show_no_dictionary_mark: bool,
}

/// What a walk step did, for [`SpellingServiceEntity::walk_view_state`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WalkStep {
    pub restarted: bool,
    pub unchanged: bool,
}

/// One Spellchecker walk step, as the panel's buttons run them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkOp<'a> {
    Start,
    Activated,
    Replace(&'a str),
    ReplaceAll(&'a str),
    Ignore,
    IgnoreAll,
    AddWord(WordTier),
}

/// Thread-safe bridge exposing [`SharedSpellChecker`] via `hikari_seams::SpellChecker`.
pub struct SpellingServiceAdapter {
    shared: SharedSpellChecker,
    spelling_text: SpellingText,
    has_backend: bool,
    enabled_flag: Arc<Mutex<bool>>,
}

impl SpellingServiceAdapter {
    pub fn new(
        shared: SharedSpellChecker,
        spelling_text: SpellingText,
        has_backend: bool,
        enabled_flag: Arc<Mutex<bool>>,
    ) -> Self {
        Self {
            shared,
            spelling_text,
            has_backend,
            enabled_flag,
        }
    }
}

impl SeamsSpellChecker for SpellingServiceAdapter {
    fn is_noop(&self) -> bool {
        false
    }

    fn ready(&self) -> bool {
        self.shared.with_lock(|c| c.ready() || !self.has_backend)
    }

    fn generation(&self) -> u64 {
        self.shared.generation()
    }

    fn check_word(&self, word: &str) -> bool {
        if !self.has_backend {
            return true;
        }
        self.shared.with_lock(|c| c.check_word(word, true))
    }

    fn check_text_into(
        &self,
        text: &str,
        format: SubtitleFormat,
        check_spelling: bool,
        wait: bool,
        out: &mut Vec<SeamsSpellMark>,
    ) -> SeamsSpellCheckStatus {
        let enabled = self.enabled_flag.lock().map_or(true, |g| *g);
        if !enabled {
            return SeamsSpellCheckStatus::Ready;
        }
        let mut scratch = SpellScratch::new();
        let mut local = SpellMarks::default();
        let status = self.shared.with_lock(|c| {
            c.editor_marks_into(
                text,
                format,
                &self.spelling_text,
                wait,
                &mut scratch,
                &mut local,
            )
        });
        for mark in local.marks {
            if !check_spelling && matches!(mark.kind, SpellMarkKind::Misspell(_)) {
                continue;
            }
            out.push(SeamsSpellMark {
                range: mark.range,
                kind: match mark.kind {
                    SpellMarkKind::Misspell(_) => SeamsSpellMarkKind::Misspelled,
                    SpellMarkKind::Bracket => SeamsSpellMarkKind::BracketError,
                },
            });
        }
        match status {
            hikari_spelling::SpellCheckStatus::Ready => SeamsSpellCheckStatus::Ready,
            hikari_spelling::SpellCheckStatus::Pending => SeamsSpellCheckStatus::Pending,
        }
    }

    fn suggestions(&self, word: &str, neighbours: &[&str], max: usize) -> Vec<String> {
        if !self.has_backend {
            return Vec::new();
        }
        let mut list = self.shared.with_lock(|c| c.suggestions(word, neighbours));
        if max > 0 && list.len() > max {
            list.truncate(max);
        }
        list
    }

    fn add_word(&self, word: &str, tier: SeamsSpellWordTier) -> bool {
        let tier = match tier {
            SeamsSpellWordTier::User => WordTier::Mine,
            SeamsSpellWordTier::Project => WordTier::Project,
        };
        self.shared.with_lock(|c| c.add_word(word, tier))
    }

    fn remove_word(&self, word: &str, _tier: SeamsSpellWordTier) -> bool {
        self.shared.with_lock(|c| c.remove_words(&[word]))
    }

    fn available_languages(&self) -> Vec<String> {
        self.shared.with_lock(|c| c.available_languages())
    }

    fn active_language(&self) -> Option<String> {
        self.shared
            .with_lock(|c| c.active_language().map(ToOwned::to_owned))
    }

    fn set_language(&self, lang: &str) -> Result<(), ServiceError> {
        let status = self.shared.with_lock(|c| c.initialize(lang));
        match status {
            SpellStatus::Ready => Ok(()),
            SpellStatus::NoDictionary | SpellStatus::LoadFailed => {
                Err(ServiceError::new(format!("dictionary unavailable: {lang}")))
            }
        }
    }
}

/// What every window's [`SpellingServiceEntity`] is built from.
#[derive(Clone)]
pub(crate) struct SpellingParts {
    settings: Entity<SettingsEntity>,
    folders: Vec<PathBuf>,
    loader: Option<SpellingBackendLoader>,
    pool: Arc<TaskPool>,
    files_ready: Rc<Cell<bool>>,
}

/// Live GPUI spelling service coordinating `hikari-spelling`, `SettingsEntity` (`#1793`), and `SpellCheckWalk`.
pub struct SpellingServiceEntity {
    parts: SpellingParts,
    settings: Entity<SettingsEntity>,
    window: WindowId,
    shared: SharedSpellChecker,
    spelling_text: SpellingText,
    has_backend: bool,
    enabled_flag: Arc<Mutex<bool>>,
    last_enabled: bool,
    last_language: String,
    last_double_click: bool,
    opening: Option<Task<()>>,
    project_root: Option<PathBuf>,
    walk: SpellCheckWalk,
    walk_options: WalkOptions,
    walk_active_doc_id: Option<u64>,
    walk_started: bool,
    _settings_sub: Subscription,
    _plugins_sub: Subscription,
    _script_dictionaries: Task<()>,
}

impl EventEmitter<SpellingUiEvent> for SpellingServiceEntity {}

fn plugin_dictionaries(cx: &App) -> Vec<PluginDictionary> {
    let dictionaries = plugin_content(cx).dictionaries.into_iter();
    dictionaries
        .map(|dictionary| PluginDictionary {
            plugin_id: dictionary.plugin,
            plugin_name: dictionary.plugin_name,
            label: dictionary.title,
            language: dictionary.language,
            aff: dictionary.aff,
            dic: dictionary.dic,
            changed: dictionary.changed,
        })
        .collect()
}

impl SpellingServiceEntity {
    pub fn new(
        settings: Entity<SettingsEntity>,
        folders: Vec<PathBuf>,
        loader: Option<SpellingBackendLoader>,
        pool: Arc<TaskPool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let parts = SpellingParts {
            settings,
            folders,
            loader,
            pool,
            files_ready: Rc::default(),
        };
        let mut first = Self::for_window(parts, WindowId(0), cx);
        first.open_dictionary(cx);
        first
    }

    pub(crate) fn parts(&self) -> SpellingParts {
        self.parts.clone()
    }

    /// The service of one shell window, which reads that window's settings.
    pub(crate) fn for_window(
        parts: SpellingParts,
        window: WindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let SpellingParts {
            settings,
            folders,
            loader,
            pool,
            files_ready: _,
        } = parts.clone();
        let has_backend = loader.is_some();
        let spelling_text = legacy_spelling_text(true);
        let mut checker = SpellChecker::new(folders, loader).with_task_pool(Arc::clone(&pool));
        let (enabled, language, double_click) = {
            let s = settings.read(cx);
            (
                s.boolean(ids::EDITOR_SPELLCHECKER, window),
                s.text(ids::EDITOR_DICTIONARY_LANGUAGE, window),
                s.boolean(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK, window),
            )
        };
        checker.set_plugin_dictionaries(plugin_dictionaries(cx));
        checker.set_enabled(enabled);
        let (loaded, mut script_loaded) = unbounded();
        checker.set_loaded_handler(move || {
            let _ = loaded.unbounded_send(());
        });
        let script_dictionaries = cx.spawn(async move |this, cx| {
            while script_loaded.next().await.is_some() {
                let shown = this.update(cx, |_, cx| {
                    cx.emit(SpellingUiEvent::SpellingChanged);
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let shared = SharedSpellChecker::new(checker, pool);
        let enabled_flag = Arc::new(Mutex::new(enabled));
        let sub = cx.subscribe(&settings, Self::on_settings_changed);
        let plugins_sub = cx.observe_global::<PluginContent>(Self::follow_plugin_dictionaries);
        Self {
            parts,
            settings,
            window,
            shared,
            spelling_text: spelling_text.clone(),
            has_backend,
            enabled_flag,
            last_enabled: enabled,
            last_language: language,
            last_double_click: double_click,
            opening: None,
            project_root: None,
            walk: SpellCheckWalk::new(spelling_text),
            walk_options: WalkOptions::default(),
            walk_active_doc_id: None,
            walk_started: false,
            _settings_sub: sub,
            _plugins_sub: plugins_sub,
            _script_dictionaries: script_dictionaries,
        }
    }

    /// The shell window it checks for.
    pub fn window(&self) -> WindowId {
        self.window
    }

    pub fn service_adapter(&self) -> Arc<dyn SeamsSpellChecker> {
        Arc::new(SpellingServiceAdapter::new(
            self.shared.clone(),
            self.spelling_text.clone(),
            self.has_backend,
            Arc::clone(&self.enabled_flag),
        ))
    }

    pub fn shared(&self) -> &SharedSpellChecker {
        &self.shared
    }

    pub fn spelling_on(&self) -> bool {
        self.last_enabled
    }

    pub fn dictionary_language(&self) -> &str {
        &self.last_language
    }

    pub fn suggestions_on_double_click(&self) -> bool {
        self.last_double_click
    }

    pub fn has_backend(&self) -> bool {
        self.has_backend
    }

    pub fn ready(&self) -> bool {
        self.shared.with_lock(|c| c.ready())
    }

    /// True until the first dictionary of the chosen language is loaded.
    pub fn is_opening(&self) -> bool {
        self.has_backend && self.shared.with_lock(|c| c.is_opening())
    }

    pub fn available_languages(&self) -> Vec<String> {
        self.shared.with_lock(|c| c.available_languages())
    }

    /// Installed dictionaries as `(symbol, display name)`, in the order Settings lists them.
    /// Empty when none is installed; show `options-put-dic-and-aff-files` then.
    pub fn dictionary_choices(&self, i18n: &I18n) -> Vec<(String, String)> {
        self.available_languages()
            .into_iter()
            .map(|symbol| {
                let name = dictionary_display_name(&symbol, i18n);
                (symbol, name)
            })
            .collect()
    }

    pub fn added_words(&self) -> Vec<String> {
        self.shared.with_lock(|c| c.added_words())
    }

    pub fn user_dictionary_path(&self) -> PathBuf {
        self.shared.with_lock(|c| c.user_dictionary())
    }

    pub fn dictionary_folder(&self) -> PathBuf {
        self.shared.with_lock(|c| c.folder().to_path_buf())
    }

    pub fn walk_options(&self) -> WalkOptions {
        self.walk_options
    }

    pub fn set_walk_options(&mut self, options: WalkOptions, cx: &mut Context<Self>) {
        self.walk_options = options;
        cx.notify();
    }

    /// Checks with the words of the project at `root`; the dictionaries load again to take them in.
    pub fn set_project_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        let file = root
            .as_ref()
            .map(|r| r.join(".hikari").join("dictionary.txt"))
            .unwrap_or_default();
        self.project_root = root;
        self.shared.with_lock(|c| c.set_project_words(file));
        self.reload_words(cx);
    }

    fn follow_plugin_dictionaries(&mut self, cx: &mut Context<Self>) {
        let dictionaries = plugin_dictionaries(cx);
        let changed = self
            .shared
            .with_lock(|c| c.set_plugin_dictionaries(dictionaries));
        if changed {
            self.reload_words(cx);
        }
    }

    /// Loads the dictionaries again, with the words other windows have added or removed since.
    pub(crate) fn reload_words(&mut self, cx: &mut Context<Self>) {
        if self.last_enabled && self.has_backend {
            self.open_dictionary(cx);
        } else {
            self.shared.with_lock(|c| c.clear());
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    pub fn set_spelling_on(&mut self, on: bool, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::EDITOR_SPELLCHECKER, on, cx));
        if self.last_enabled != on {
            self.apply_enabled(on, cx);
        } else if on {
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
    }

    /// Sets `editor.dictionaryLanguage` and always restarts spelling even when the same language is chosen again.
    pub fn set_dictionary_language(&mut self, language: &str, cx: &mut Context<Self>) {
        let window = self.window;
        let chosen = self.settings.update(cx, |s, cx| {
            let _ = s.set(ids::EDITOR_DICTIONARY_LANGUAGE, language.to_owned(), cx);
            s.text(ids::EDITOR_DICTIONARY_LANGUAGE, window)
        });
        self.restart_dictionary(&chosen, cx);
    }

    /// Applies a validated batch of settings (`applySettings` path, including `reset_all`).
    pub fn apply_settings_batch(
        &mut self,
        values: &BTreeMap<String, SettingValue>,
        reset_all: bool,
        cx: &mut Context<Self>,
    ) {
        let settings = self.settings.clone();
        settings.update(cx, |entity, cx| {
            if reset_all {
                entity.reset_all(cx);
            }
            for (id, value) in values {
                let _ = entity.set(id, value.clone(), cx);
            }
        });
    }

    /// Loads the dictionary, once [`Self::files_ready`] allows it. Until it is there no word counts
    /// as misspelled.
    fn open_dictionary(&mut self, cx: &mut Context<Self>) {
        if !self.last_enabled || !self.has_backend {
            return;
        }
        let request = self
            .shared
            .with_lock(|c| c.start_opening(&self.last_language));
        if !self.parts.files_ready.get() {
            return;
        }
        self.opening = Some(cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async move { request.load() }).await;
            let _ = this.update(cx, |this, cx| this.dictionary_loaded(loaded, cx));
        }));
    }

    /// The dictionary folders are in place and may be read and written from now on.
    pub(crate) fn files_ready(&mut self, cx: &mut Context<Self>) {
        self.parts.files_ready.set(true);
        self.open_dictionary(cx);
    }

    fn dictionary_loaded(&mut self, mut loaded: LoadedDictionaries, cx: &mut Context<Self>) {
        let status = self.shared.with_lock(|c| c.finish_opening(&mut loaded));
        cx.background_spawn(async move { drop(loaded) }).detach();
        match status {
            None => self.open_dictionary(cx),
            Some(SpellStatus::Ready) => {
                cx.emit(SpellingUiEvent::DictionaryReady);
                cx.emit(SpellingUiEvent::SpellingChanged);
                cx.notify();
            }
            Some(status) => self.handle_missing_dictionary(status, cx),
        }
    }

    fn handle_missing_dictionary(&mut self, status: SpellStatus, cx: &mut Context<Self>) {
        self.log_missing_dictionary(status, cx);
        self.apply_enabled(false, cx);
        if !project_overrides(self.window, cx).contains(&ids::EDITOR_DICTIONARY_LANGUAGE) {
            self.settings.update(cx, |settings, cx| {
                let _ = settings.set(ids::EDITOR_SPELLCHECKER, false, cx);
            });
        }
    }

    fn log_missing_dictionary(&self, status: SpellStatus, cx: &mut Context<Self>) {
        let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let (title, severity, text) = {
            let i18n = i18n.read(cx).runtime();
            let (severity, text) = if status == SpellStatus::NoDictionary {
                let mut args = FluentArgs::new();
                args.set("arg1", self.dictionary_folder().display().to_string());
                (
                    LogSeverity::Warning,
                    i18n.format("spelling-no-dictionary-files-were-found", &args),
                )
            } else {
                (
                    LogSeverity::Error,
                    i18n.get("spelling-failed-to-initialise-the-spellchecker")
                        .into_owned(),
                )
            };
            (
                i18n.get("spelling-spellchecker").into_owned(),
                severity,
                text,
            )
        };
        log_line(cx, severity, title, text);
    }

    fn restart_dictionary(&mut self, language: &str, cx: &mut Context<Self>) {
        self.last_language = language.to_owned();
        if self.last_enabled {
            self.open_dictionary(cx);
        } else {
            self.shared.with_lock(|c| c.clear());
        }
        cx.emit(SpellingUiEvent::SpellingChanged);
        cx.notify();
    }

    fn apply_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.last_enabled = enabled;
        if let Ok(mut g) = self.enabled_flag.lock() {
            *g = enabled;
        }
        self.opening = None;
        self.shared.with_lock(|c| c.set_enabled(enabled));
        self.open_dictionary(cx);
        cx.emit(SpellingUiEvent::SpellingChanged);
        cx.notify();
    }

    fn on_settings_changed(
        &mut self,
        settings: Entity<SettingsEntity>,
        event: &SettingsChanged,
        cx: &mut Context<Self>,
    ) {
        let touches_enabled =
            event.full_reload || event.changed_ids.contains(&ids::EDITOR_SPELLCHECKER);
        let touches_lang =
            event.full_reload || event.changed_ids.contains(&ids::EDITOR_DICTIONARY_LANGUAGE);
        let touches_dbl = event.full_reload
            || event
                .changed_ids
                .contains(&ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK);

        let (enabled, language, double_click) = {
            let s = settings.read(cx);
            (
                s.boolean(ids::EDITOR_SPELLCHECKER, self.window),
                s.text(ids::EDITOR_DICTIONARY_LANGUAGE, self.window),
                s.boolean(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK, self.window),
            )
        };

        if touches_dbl && double_click != self.last_double_click {
            self.last_double_click = double_click;
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
        let new_language = touches_lang && language != self.last_language;
        if touches_enabled && enabled != self.last_enabled {
            if new_language {
                self.last_language = language;
            }
            self.apply_enabled(enabled, cx);
        } else if new_language {
            self.restart_dictionary(&language, cx);
        }
    }

    pub fn add_word(&mut self, word: &str, tier: WordTier, cx: &mut Context<Self>) -> bool {
        if !self.parts.files_ready.get() {
            return false;
        }
        let added = self.shared.with_lock(|c| match tier {
            WordTier::Project => c.add_project_word(word),
            WordTier::Mine => c.add_user_word(word),
        });
        if added {
            cx.emit(SpellingUiEvent::WordsChanged(tier));
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
        added
    }

    pub fn remove_words(&mut self, words: &[String], cx: &mut Context<Self>) -> bool {
        if !self.parts.files_ready.get() {
            return false;
        }
        let removed = self.shared.with_lock(|c| c.remove_words(words));
        if removed {
            cx.emit(SpellingUiEvent::WordsChanged(WordTier::Mine));
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
        removed
    }

    pub fn start_walk(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> SpellingWalkViewState {
        self.run_walk_op_notifying(doc_id, session, WalkOp::Start, show_tags, i18n, cx)
            .expect("starting a walk never refuses")
    }

    pub fn walk_activated(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> SpellingWalkViewState {
        self.run_walk_op_notifying(doc_id, session, WalkOp::Activated, show_tags, i18n, cx)
            .expect("activating a walk never refuses")
    }

    /// Commits a pending editor draft if the user typed in the editor, restarting the walk instead of replacing stale text.
    fn commit_editor_typing_if_needed(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
    ) -> bool {
        let other = self.walk_active_doc_id != Some(doc_id);
        self.walk_active_doc_id = Some(doc_id);
        let had_draft = session.draft_line().is_some();
        if had_draft && !session.commit_draft() {
            return true;
        }
        if had_draft || self.walk.stale(session, other) {
            let options = self.walk_options;
            self.shared.with_lock(|c| {
                self.walk.restart(c, session, options);
            });
            return true;
        }
        false
    }

    pub fn walk_replace(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        replacement: &str,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> Result<SpellingWalkViewState, CommandRefusal> {
        self.run_walk_op_notifying(
            doc_id,
            session,
            WalkOp::Replace(replacement),
            show_tags,
            i18n,
            cx,
        )
    }

    pub fn walk_replace_all(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        replacement: &str,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> Result<SpellingWalkViewState, CommandRefusal> {
        self.run_walk_op_notifying(
            doc_id,
            session,
            WalkOp::ReplaceAll(replacement),
            show_tags,
            i18n,
            cx,
        )
    }

    pub fn walk_ignore(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> SpellingWalkViewState {
        self.run_walk_op_notifying(doc_id, session, WalkOp::Ignore, show_tags, i18n, cx)
            .expect("ignoring never refuses")
    }

    pub fn walk_ignore_all(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> SpellingWalkViewState {
        self.run_walk_op_notifying(doc_id, session, WalkOp::IgnoreAll, show_tags, i18n, cx)
            .expect("ignoring never refuses")
    }

    pub fn walk_add_word(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        tier: WordTier,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> (bool, SpellingWalkViewState) {
        let (step, added) = self.run_walk_op(doc_id, session, WalkOp::AddWord(tier));
        if added {
            cx.emit(SpellingUiEvent::SpellingChanged);
        }
        cx.notify();
        let step = step.unwrap_or_default();
        (
            added,
            self.walk_view_state(
                Some(session),
                show_tags,
                step.restarted,
                step.unchanged,
                i18n,
            ),
        )
    }

    fn run_walk_op_notifying(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        op: WalkOp<'_>,
        show_tags: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> Result<SpellingWalkViewState, CommandRefusal> {
        let (step, changed) = self.run_walk_op(doc_id, session, op);
        if changed {
            cx.emit(SpellingUiEvent::SpellingChanged);
        }
        cx.notify();
        step.map(|step| {
            self.walk_view_state(
                Some(session),
                show_tags,
                step.restarted,
                step.unchanged,
                i18n,
            )
        })
    }

    /// Forgets the check, so the next state is that of a panel that has not checked yet.
    pub fn end_walk(&mut self) {
        self.walk = SpellCheckWalk::new(self.spelling_text.clone());
        self.walk_active_doc_id = None;
        self.walk_started = false;
    }

    /// Runs one Spellchecker walk step on `session`; the flag says whether the text or dictionary
    /// changed, so the caller emits [`SpellingUiEvent::SpellingChanged`] and notifies.
    pub fn run_walk_op(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        op: WalkOp<'_>,
    ) -> (Result<WalkStep, CommandRefusal>, bool) {
        let options = self.walk_options;
        let live = self.last_enabled && self.has_backend && self.ready();
        let plain = WalkStep::default();
        match op {
            _ if op != WalkOp::Start && self.is_opening() => (
                Ok(WalkStep {
                    restarted: false,
                    unchanged: true,
                }),
                false,
            ),
            WalkOp::Start => {
                self.walk = SpellCheckWalk::new(self.spelling_text.clone());
                self.walk_active_doc_id = Some(doc_id);
                self.walk_started = true;
                if live {
                    session.commit_draft();
                    self.shared.with_lock(|c| {
                        self.walk.next(c, session, options);
                    });
                }
                (Ok(plain), false)
            }
            WalkOp::Activated => {
                let other = self.walk_active_doc_id != Some(doc_id);
                self.walk_active_doc_id = Some(doc_id);
                session.commit_draft();
                let restarted = live
                    && self
                        .shared
                        .with_lock(|c| self.walk.activated(c, session, options, other));
                (
                    Ok(WalkStep {
                        restarted,
                        unchanged: !restarted,
                    }),
                    false,
                )
            }
            _ if self.commit_editor_typing_if_needed(doc_id, session) => (
                Ok(WalkStep {
                    restarted: true,
                    unchanged: false,
                }),
                false,
            ),
            WalkOp::Replace(replacement) => {
                let result = self
                    .shared
                    .with_lock(|c| self.walk.replace(c, session, replacement, options));
                match result {
                    Ok(result) => (
                        Ok(WalkStep {
                            restarted: false,
                            unchanged: result == WalkResult::Unchanged,
                        }),
                        result == WalkResult::Replaced,
                    ),
                    Err(refusal) => (Err(refusal), false),
                }
            }
            WalkOp::ReplaceAll(replacement) => {
                let word = self.current_walk_word();
                let result = self.shared.with_lock(|c| {
                    self.walk
                        .replace_all(c, session, &word, replacement, options)
                });
                match result {
                    Ok(result) => (
                        Ok(WalkStep {
                            restarted: false,
                            unchanged: result == WalkResult::Unchanged,
                        }),
                        result == WalkResult::Replaced,
                    ),
                    Err(refusal) => (Err(refusal), false),
                }
            }
            WalkOp::Ignore => {
                self.shared
                    .with_lock(|c| self.walk.ignore(c, session, options));
                (Ok(plain), false)
            }
            WalkOp::IgnoreAll => {
                let word = self.current_walk_word();
                if !word.is_empty() {
                    self.shared
                        .with_lock(|c| self.walk.ignore_all(c, session, &word, options));
                }
                (Ok(plain), false)
            }
            WalkOp::AddWord(tier) => {
                let word = self.current_walk_word();
                let added = !word.is_empty()
                    && self
                        .shared
                        .with_lock(|c| self.walk.add_word(c, session, &word, options, tier));
                (Ok(plain), added)
            }
        }
    }

    fn current_walk_word(&self) -> String {
        self.walk
            .current()
            .map(|m| m.word.clone())
            .unwrap_or_default()
    }

    pub fn current_walk_mark_for_line(
        &self,
        line_id: LineId,
        session: &DocumentSession,
    ) -> Option<(usize, usize)> {
        let current = self.walk.current()?;
        if current.line != line_id {
            return None;
        }
        let line = session.document().line(line_id)?;
        let raw = checked_text(session.document(), line);
        let s = byte_to_utf16(&raw, current.start);
        let e = byte_to_utf16(&raw, current.end);
        (e > s).then_some((s, e - 1))
    }

    pub fn walk_view_state(
        &self,
        session: Option<&DocumentSession>,
        show_tags: bool,
        restarted: bool,
        unchanged: bool,
        i18n: &I18n,
    ) -> SpellingWalkViewState {
        let opening = self.is_opening();
        let has_dictionary = opening || (self.has_backend && self.ready());
        let walk_started = self.walk_started && !opening;
        let refused = walk_started && self.walk.refused();
        let tally = self.walk.tally();
        let current = self.walk.current().cloned();
        let (total_lines, line_number, lines_checked, shown_selection_utf16) =
            if let Some(sess) = session {
                let doc = sess.document();
                let total = doc.lines().count();
                let checked = self.walk.lines_checked(doc);
                let (line_no, sel) = if let Some(cur) = &current {
                    let row = doc.row(cur.line).unwrap_or(0);
                    let sel = doc.line(cur.line).map(|line| {
                        let raw = checked_text(doc, line);
                        if show_tags || doc.parts().format != SubtitleFormat::Ass {
                            byte_to_utf16(&raw, cur.start)..byte_to_utf16(&raw, cur.end)
                        } else {
                            let proj = project(&raw);
                            display_offset(&proj, cur.start)..display_offset(&proj, cur.end)
                        }
                    });
                    (row + 1, sel)
                } else {
                    (0, None)
                };
                (total, line_no, checked, sel)
            } else {
                (0, 0, 0, None)
            };

        let status_line = if current.is_some() && total_lines > 0 {
            let mut args = FluentArgs::new();
            args.set("arg1", line_number as i64);
            args.set("arg2", total_lines as i64);
            args.set("count", tally.found as i64);
            i18n.format("spelling-line-of-found-so-far", &args)
        } else {
            String::new()
        };

        let (empty_heading, empty_detail, empty_action, show_no_dictionary_mark) =
            if !self.last_enabled {
                (
                    i18n.get("spelling-spell-checking-is-turned-off")
                        .into_owned(),
                    String::new(),
                    i18n.get("spelling-open-settings").into_owned(),
                    false,
                )
            } else if !has_dictionary {
                let heading = if self.last_language.is_empty() {
                    i18n.get("spelling-no-dictionary-was-found-so").into_owned()
                } else {
                    let mut args = FluentArgs::new();
                    args.set("arg1", self.last_language.clone());
                    i18n.format("spelling-no-dictionary-for-was-found", &args)
                };
                let mut detail_args = FluentArgs::new();
                detail_args.set("arg1", self.dictionary_folder().display().to_string());
                let detail = i18n.format("spelling-dictionaries-are-dic-and-aff", &detail_args);
                let action = if self.available_languages().is_empty() {
                    i18n.get("spelling-open-settings").into_owned()
                } else {
                    i18n.get("spelling-choose-a-language").into_owned()
                };
                (heading, detail, action, true)
            } else if current.is_none() {
                let heading = if refused {
                    i18n.get("documents-the-edited-line-cannot-be").into_owned()
                } else if walk_started {
                    i18n.get("spelling-no-more-spelling-mistakes").into_owned()
                } else {
                    i18n.get("spelling-checks-the-spelling-from-the")
                        .into_owned()
                };
                let detail = if walk_started && !refused {
                    format_walk_summary(
                        lines_checked,
                        tally.replaced,
                        tally.ignored,
                        tally.added,
                        i18n,
                    )
                } else {
                    String::new()
                };
                let action = if walk_started {
                    i18n.get("spelling-check-again").into_owned()
                } else {
                    i18n.get("spelling-check-spelling").into_owned()
                };
                (heading, detail, action, false)
            } else {
                (String::new(), String::new(), String::new(), false)
            };

        SpellingWalkViewState {
            has_document: session.is_some(),
            spelling_on: self.last_enabled,
            has_dictionary,
            dictionary_language: self.last_language.clone(),
            current,
            shown_selection_utf16,
            line_number,
            total_lines,
            found_so_far: tally.found,
            lines_checked,
            replaced: tally.replaced,
            ignored: tally.ignored,
            added: tally.added,
            restarted,
            unchanged,
            refused,
            status_line,
            empty_heading,
            empty_detail,
            empty_action,
            show_no_dictionary_mark,
        }
    }
}

pub(crate) fn checked_text(document: &SubtitleDocument, line: &Line) -> String {
    let bytes = if spells_translation(document) {
        line.translation()
    } else {
        &line.text
    };
    String::from_utf8_lossy(bytes).into_owned()
}

fn format_walk_summary(
    lines_checked: usize,
    replaced: usize,
    ignored: usize,
    added: usize,
    i18n: &I18n,
) -> String {
    let mut lines_args = FluentArgs::new();
    lines_args.set("count", lines_checked as i64);
    let left = i18n.format("spelling-lines-checked-a4605f2d", &lines_args);

    let mut parts = Vec::new();
    if replaced > 0 {
        let mut a = FluentArgs::new();
        a.set("count", replaced as i64);
        parts.push(i18n.format("spelling-word-s-replaced", &a));
    }
    if ignored > 0 {
        let mut a = FluentArgs::new();
        a.set("count", ignored as i64);
        parts.push(i18n.format("spelling-ignored", &a));
    }
    if added > 0 {
        let mut a = FluentArgs::new();
        a.set("count", added as i64);
        parts.push(i18n.format("spelling-added-to-the-dictionary", &a));
    }
    if parts.is_empty() {
        return left;
    }
    let mut right = parts.remove(0);
    for next in parts {
        let mut join_args = FluentArgs::new();
        join_args.set("arg1", right);
        join_args.set("arg2", next);
        right = i18n.format("spelling-text-820fecff", &join_args);
    }
    format!("{left} · {right}")
}

/// A dictionary's display name: the language's own name, then its region, as in "English (US)".
pub fn dictionary_display_name(symbol: &str, i18n: &I18n) -> String {
    let (lang, region) = symbol.split_once('_').unwrap_or((symbol, ""));
    let region = region.split('-').next().unwrap_or_default();
    let language = hikari_i18n::native_name(lang).map_or_else(|| lang.to_owned(), str::to_owned);
    if region.is_empty() {
        return language;
    }
    let mut args = FluentArgs::new();
    args.set("arg1", language);
    args.set("arg2", region.to_owned());
    i18n.format("spelling-text-57cffe9a", &args)
}
