use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{Context, Entity, EventEmitter, Global, Subscription};
use hikari_document::{CommandRefusal, DocumentSession, LineId};
use hikari_grammar::{byte_to_utf16, display_offset, project, raw_offset};
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::{
    ServiceError, SpellCheckStatus as SeamsSpellCheckStatus, SpellChecker as SeamsSpellChecker,
    SpellMark as SeamsSpellMark, SpellMarkKind as SeamsSpellMarkKind,
    SpellWordTier as SeamsSpellWordTier,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{SettingsChanged, SettingsEntity};
use hikari_spelling::{
    FoundMisspell, Misspell, SharedSpellChecker, SpellCheckWalk, SpellChecker, SpellMark,
    SpellMarkKind, SpellMarks, SpellScratch, SpellStatus, SpellingBackendLoader, SpellingText,
    WalkOptions, WalkResult, WordTier, editor_marks, legacy_spelling_text, line_words,
    replace_in_editor, spells_translation,
};
use hikari_subtitle::SubtitleFormat;
use hikari_task_pool::TaskPool;

pub const SPELL_CHECK_COMMAND_ID: &str = "GLOBAL_OPEN_SPELLCHECKER";

/// Events emitted by [`SpellingServiceEntity`] for live editor, grid, and panel synchronization (`#1793`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpellingUiEvent {
    SpellingChanged,
    SpellCheckerRestarted,
    DictionaryMissingLogged(String),
}

/// Global handle to the active [`SpellingServiceEntity`].
#[derive(Clone)]
pub struct SpellingServiceHandle(pub Entity<SpellingServiceEntity>);

impl Global for SpellingServiceHandle {}

/// Editor text role checked by spelling and grammar controllers (`0` = text, `1` = translation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditorRole {
    Text = 0,
    Translation = 1,
}

/// Snapshot of an editor text field for spelling mark and context-menu evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorSpellContext {
    pub raw_text: String,
    pub format: SubtitleFormat,
    pub show_tags: bool,
    pub is_comment: bool,
    pub effect: String,
}

impl EditorSpellContext {
    pub fn is_template_or_code(&self) -> bool {
        if !self.is_comment {
            return false;
        }
        let eff = self.effect.trim();
        eff.eq_ignore_ascii_case("code")
            || eff.starts_with("code ")
            || eff.eq_ignore_ascii_case("template")
            || eff.starts_with("template ")
    }

    pub fn text_state(&self) -> u8 {
        if !self.is_comment {
            0
        } else if self.is_template_or_code() {
            3
        } else {
            1
        }
    }

    pub fn shown_text(&self) -> String {
        if self.show_tags || self.format != SubtitleFormat::Ass {
            self.raw_text.clone()
        } else {
            project(&self.raw_text).text
        }
    }
}

/// Action entry shown when adding an unknown word from the editor context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddedWordAction {
    pub label: String,
    pub tier: WordTier,
    pub icon_role: &'static str,
}

/// Context-menu model built for a right-click or double-click at a UTF-16 offset in the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorCheckMenuSpec {
    pub word: String,
    pub shown_range_utf16: Range<usize>,
    pub raw_range_bytes: Range<usize>,
    pub suggestions: Vec<String>,
    pub add_actions: Vec<AddedWordAction>,
    pub is_grammar: bool,
    pub grammar_message: Option<String>,
    pub grammar_rule: Option<String>,
    pub grammar_group_index: Option<usize>,
    pub grammar_group_name: Option<String>,
    pub ignore_rule_detail: Option<String>,
}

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

/// Live GPUI spelling service coordinating `hikari-spelling`, `SettingsEntity` (`#1793`), and `SpellCheckWalk`.
pub struct SpellingServiceEntity {
    settings: Entity<SettingsEntity>,
    window: WindowId,
    shared: SharedSpellChecker,
    spelling_text: SpellingText,
    has_backend: bool,
    enabled_flag: Arc<Mutex<bool>>,
    last_enabled: bool,
    last_language: String,
    last_double_click: bool,
    start_token: u64,
    started_once: bool,
    missing_logged: Vec<String>,
    project_root: Option<PathBuf>,
    walk: SpellCheckWalk,
    walk_options: WalkOptions,
    walk_active_doc_id: Option<u64>,
    walk_started: bool,
    _settings_sub: Subscription,
}

impl EventEmitter<SpellingUiEvent> for SpellingServiceEntity {}

impl SpellingServiceEntity {
    pub fn new(
        settings: Entity<SettingsEntity>,
        folders: Vec<PathBuf>,
        loader: Option<SpellingBackendLoader>,
        pool: Arc<TaskPool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let has_backend = loader.is_some();
        let spelling_text = legacy_spelling_text(true);
        let mut checker = SpellChecker::new(folders, loader).with_task_pool(Arc::clone(&pool));
        let (enabled, language, double_click) = {
            let s = settings.read(cx);
            (
                s.boolean(ids::EDITOR_SPELLCHECKER, WindowId(0)),
                s.text(ids::EDITOR_DICTIONARY_LANGUAGE, WindowId(0)),
                s.boolean(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK, WindowId(0)),
            )
        };
        let _ = checker.set_enabled(enabled);
        let shared = SharedSpellChecker::new(checker, pool);
        let enabled_flag = Arc::new(Mutex::new(enabled));
        let sub = cx.subscribe(&settings, Self::on_settings_changed);
        let mut entity = Self {
            settings,
            window: WindowId(0),
            shared,
            spelling_text: spelling_text.clone(),
            has_backend,
            enabled_flag,
            last_enabled: enabled,
            last_language: language.clone(),
            last_double_click: double_click,
            start_token: 0,
            started_once: false,
            missing_logged: Vec::new(),
            project_root: None,
            walk: SpellCheckWalk::new(spelling_text),
            walk_options: WalkOptions::default(),
            walk_active_doc_id: None,
            walk_started: false,
            _settings_sub: sub,
        };
        if enabled && has_backend {
            entity.start_initial_dictionary(&language, cx);
        }
        entity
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

    pub fn missing_dictionary_logs(&self) -> &[String] {
        &self.missing_logged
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
        if self.project_root == root {
            return;
        }
        let file = root
            .as_ref()
            .map(|r| r.join(".hikari").join("dictionary.txt"))
            .unwrap_or_default();
        self.project_root = root;
        self.shared.with_lock(|c| c.set_project_words(file));
        if self.last_enabled && self.has_backend {
            let language = self.last_language.clone();
            self.restart_dictionary(&language, cx);
        } else {
            self.shared.with_lock(|c| c.clear());
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    pub fn set_active_window(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if self.window == window {
            return;
        }
        self.window = window;
        let (enabled, language, double_click) = {
            let s = self.settings.read(cx);
            (
                s.boolean(ids::EDITOR_SPELLCHECKER, window),
                s.text(ids::EDITOR_DICTIONARY_LANGUAGE, window),
                s.boolean(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK, window),
            )
        };
        let mut changed = false;
        if enabled != self.last_enabled {
            self.last_enabled = enabled;
            if let Ok(mut g) = self.enabled_flag.lock() {
                *g = enabled;
            }
            self.shared.with_lock(|c| {
                let _ = c.set_enabled(enabled);
            });
            changed = true;
        }
        if language != self.last_language {
            self.last_language = language.clone();
            if self.has_backend && self.last_enabled {
                let _ = self.shared.with_lock(|c| c.initialize(&language));
            } else {
                self.shared.with_lock(|c| {
                    let _ = c.set_language(&language);
                });
            }
            changed = true;
        }
        if double_click != self.last_double_click {
            self.last_double_click = double_click;
            changed = true;
        }
        if changed {
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
    }

    pub fn set_spelling_on(&mut self, on: bool, cx: &mut Context<Self>) {
        self.start_token = self.start_token.wrapping_add(1);
        let settings = self.settings.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::EDITOR_SPELLCHECKER, on, cx));
        if self.last_enabled != on {
            self.apply_enabled(on, cx);
        } else if on {
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
    }

    /// Applies the outcome of a deferred dictionary start; stale tokens never overwrite a later `set_spelling_on(true)`.
    pub fn finish_deferred_start(
        &mut self,
        token: u64,
        status: SpellStatus,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) {
        if token != self.start_token {
            return;
        }
        if matches!(status, SpellStatus::NoDictionary | SpellStatus::LoadFailed) {
            self.handle_missing_dictionary(status, i18n, cx);
        } else {
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
    }

    pub fn start_token(&self) -> u64 {
        self.start_token
    }

    /// Sets `editor.dictionaryLanguage` and always restarts spelling even when the same language is chosen again.
    pub fn set_dictionary_language(&mut self, language: &str, cx: &mut Context<Self>) {
        let same = self
            .settings
            .read(cx)
            .text(ids::EDITOR_DICTIONARY_LANGUAGE, self.window)
            == language;
        if same {
            self.restart_dictionary(language, cx);
        } else {
            let settings = self.settings.clone();
            let _ = settings.update(cx, |s, cx| {
                s.set(ids::EDITOR_DICTIONARY_LANGUAGE, language.to_owned(), cx)
            });
        }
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

    fn start_initial_dictionary(&mut self, language: &str, cx: &mut Context<Self>) {
        if self.started_once {
            return;
        }
        self.started_once = true;
        self.start_token = self.start_token.wrapping_add(1);
        let status = self.shared.with_lock(|c| c.initialize(language));
        if matches!(status, SpellStatus::NoDictionary | SpellStatus::LoadFailed) {
            let i18n = I18n::bundled();
            self.handle_missing_dictionary(status, &i18n, cx);
        }
    }

    fn handle_missing_dictionary(
        &mut self,
        status: SpellStatus,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) {
        let folder = self.dictionary_folder().display().to_string();
        let message = match status {
            SpellStatus::NoDictionary => {
                let mut args = FluentArgs::new();
                args.set("arg1", folder);
                i18n.format("spelling-no-dictionary-files-were-found", &args)
            }
            _ => i18n
                .get("spelling-failed-to-initialise-the-spellchecker")
                .into_owned(),
        };
        let log_line = format!("{}: {message}", i18n.get("spelling-spellchecker"));
        self.missing_logged.push(log_line.clone());
        self.last_enabled = false;
        if let Ok(mut g) = self.enabled_flag.lock() {
            *g = false;
        }
        self.shared.with_lock(|c| {
            let _ = c.set_enabled(false);
        });
        cx.emit(SpellingUiEvent::DictionaryMissingLogged(log_line));
        cx.emit(SpellingUiEvent::SpellingChanged);
        cx.notify();
    }

    fn restart_dictionary(&mut self, language: &str, cx: &mut Context<Self>) {
        self.start_token = self.start_token.wrapping_add(1);
        self.last_language = language.to_owned();
        if self.has_backend && self.last_enabled {
            let _ = self.shared.with_lock(|c| c.initialize(language));
        } else {
            self.shared.with_lock(|c| {
                let _ = c.set_language(language);
            });
        }
        cx.emit(SpellingUiEvent::SpellCheckerRestarted);
        cx.emit(SpellingUiEvent::SpellingChanged);
        cx.notify();
    }

    fn apply_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.start_token = self.start_token.wrapping_add(1);
        self.last_enabled = enabled;
        if let Ok(mut g) = self.enabled_flag.lock() {
            *g = enabled;
        }
        self.shared.with_lock(|c| {
            let _ = c.set_enabled(enabled);
        });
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

        let mut emit_changed = false;
        let mut emit_restarted = false;

        if touches_enabled && enabled != self.last_enabled {
            self.start_token = self.start_token.wrapping_add(1);
            self.last_enabled = enabled;
            if let Ok(mut g) = self.enabled_flag.lock() {
                *g = enabled;
            }
            self.shared.with_lock(|c| {
                let _ = c.set_enabled(enabled);
            });
            emit_changed = true;
        }

        if touches_lang && language != self.last_language {
            self.start_token = self.start_token.wrapping_add(1);
            self.last_language = language.clone();
            if self.has_backend && self.last_enabled {
                let _ = self.shared.with_lock(|c| c.initialize(&language));
            } else {
                self.shared.with_lock(|c| {
                    let _ = c.set_language(&language);
                });
            }
            emit_restarted = true;
            emit_changed = true;
        }

        if touches_dbl && double_click != self.last_double_click {
            self.last_double_click = double_click;
            emit_changed = true;
        }

        if emit_restarted {
            cx.emit(SpellingUiEvent::SpellCheckerRestarted);
        }
        if emit_changed {
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
    }

    /// Computes UTF-16 underline spans for the editor field, respecting `show_tags` and comment/template suppression.
    pub fn editor_marks_utf16(&self, ctx: &EditorSpellContext) -> Vec<Range<usize>> {
        if !self.last_enabled || ctx.is_comment {
            return Vec::new();
        }
        let marks = self.raw_marks(&ctx.raw_text, ctx.format);
        if marks.is_empty() {
            return Vec::new();
        }
        if ctx.show_tags || ctx.format != SubtitleFormat::Ass {
            marks
                .into_iter()
                .map(|m| {
                    byte_to_utf16(&ctx.raw_text, m.range.start)
                        ..byte_to_utf16(&ctx.raw_text, m.range.end)
                })
                .collect()
        } else {
            let proj = project(&ctx.raw_text);
            marks
                .into_iter()
                .filter_map(|m| {
                    let s = display_offset(&proj, m.range.start);
                    let e = display_offset(&proj, m.range.end);
                    (s < e).then_some(s..e)
                })
                .collect()
        }
    }

    /// Computes raw byte marks (misspellings + unmatched brackets) for grid rows and editor highlighters.
    pub fn raw_marks(&self, raw_text: &str, format: SubtitleFormat) -> Vec<SpellMark> {
        if !self.last_enabled {
            return Vec::new();
        }
        self.shared
            .with_lock(|c| editor_marks(raw_text, format, c, &self.spelling_text, true).marks)
    }

    /// Returns inclusive `[start_u16, end_u16 - 1]` grid mark pairs matching legacy `SpellMarksRole`.
    pub fn grid_mark_pairs(&self, raw_text: &str, format: SubtitleFormat) -> Vec<(usize, usize)> {
        self.raw_marks(raw_text, format)
            .into_iter()
            .filter_map(|m| {
                let s = byte_to_utf16(raw_text, m.range.start);
                let e = byte_to_utf16(raw_text, m.range.end);
                (e > s).then_some((s, e - 1))
            })
            .collect()
    }

    /// Looks up a misspelled word at UTF-16 `shown_pos` in the editor and returns its menu specification.
    pub fn editor_misspell_at(
        &self,
        ctx: &EditorSpellContext,
        shown_pos_utf16: usize,
        i18n: &I18n,
    ) -> Option<EditorCheckMenuSpec> {
        if !self.last_enabled || !self.has_backend || ctx.is_comment {
            return None;
        }
        let (raw_pos_utf16, proj) = if ctx.show_tags || ctx.format != SubtitleFormat::Ass {
            (shown_pos_utf16, None)
        } else {
            let p = project(&ctx.raw_text);
            let raw_byte = raw_offset(&p, shown_pos_utf16, false);
            (byte_to_utf16(&ctx.raw_text, raw_byte), Some(p))
        };
        let found = self
            .raw_marks(&ctx.raw_text, ctx.format)
            .into_iter()
            .find_map(|mark| match mark.kind {
                SpellMarkKind::Misspell(misspell) => {
                    let s = byte_to_utf16(&ctx.raw_text, misspell.range.start);
                    let e = byte_to_utf16(&ctx.raw_text, misspell.range.end);
                    (raw_pos_utf16 >= s && raw_pos_utf16 <= e).then_some(misspell)
                }
                SpellMarkKind::Bracket => None,
            })?;
        let neighbours = line_words(&ctx.raw_text, ctx.format, &self.spelling_text);
        let suggestions = self
            .shared
            .with_lock(|c| c.suggestions(&found.word, &neighbours));
        let shown_range_utf16 = if let Some(p) = &proj {
            display_offset(p, found.range.start)..display_offset(p, found.range.end)
        } else {
            byte_to_utf16(&ctx.raw_text, found.range.start)
                ..byte_to_utf16(&ctx.raw_text, found.range.end)
        };
        let add_actions = self.add_word_actions(&found.word, i18n);
        Some(EditorCheckMenuSpec {
            word: found.word,
            shown_range_utf16,
            raw_range_bytes: found.range,
            suggestions,
            add_actions,
            is_grammar: false,
            grammar_message: None,
            grammar_rule: None,
            grammar_group_index: None,
            grammar_group_name: None,
            ignore_rule_detail: None,
        })
    }

    pub fn add_word_actions(&self, word: &str, i18n: &I18n) -> Vec<AddedWordAction> {
        let mut args = FluentArgs::new();
        args.set("arg1", word.to_owned());
        if self.project_root.is_some() {
            vec![
                AddedWordAction {
                    label: i18n.format("spelling-add-to-project-dictionary-e8d39f52", &args),
                    tier: WordTier::Project,
                    icon_role: "dictionary-add",
                },
                AddedWordAction {
                    label: i18n.format("spelling-add-to-my-dictionary-47a1594c", &args),
                    tier: WordTier::Mine,
                    icon_role: "dictionary-add",
                },
            ]
        } else {
            vec![AddedWordAction {
                label: i18n.format("spelling-add-to-dictionary-9899acc9", &args),
                tier: WordTier::Mine,
                icon_role: "dictionary-add",
            }]
        }
    }

    pub fn add_word(&mut self, word: &str, tier: WordTier, cx: &mut Context<Self>) -> bool {
        let added = self.shared.with_lock(|c| c.add_word(word, tier));
        if added {
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
        added
    }

    pub fn remove_words(&mut self, words: &[String], cx: &mut Context<Self>) -> bool {
        let removed = self.shared.with_lock(|c| c.remove_words(words));
        if removed {
            cx.emit(SpellingUiEvent::SpellingChanged);
            cx.notify();
        }
        removed
    }

    pub fn replace_in_editor_session(
        &self,
        session: &mut DocumentSession,
        range_bytes: Range<usize>,
        replacement: &str,
    ) -> Result<bool, CommandRefusal> {
        let Some(line_id) = session.selection().active else {
            return Ok(false);
        };
        let translation = spells_translation(session.document());
        let Some(line) = session.document().line(line_id) else {
            return Ok(false);
        };
        let raw = if translation {
            String::from_utf8_lossy(&line.translation)
        } else {
            String::from_utf8_lossy(&line.text)
        };
        let word = raw.get(range_bytes.clone()).unwrap_or_default().to_owned();
        let misspell = Misspell {
            word,
            range: range_bytes,
        };
        replace_in_editor(session, line_id, translation, &misspell, replacement).map(|_| true)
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
            WalkOp::Start => {
                self.walk = SpellCheckWalk::new(self.spelling_text.clone());
                self.walk_active_doc_id = Some(doc_id);
                self.walk_started = true;
                if live {
                    self.shared.with_lock(|c| {
                        self.walk.next(c, session, options);
                    });
                }
                (Ok(plain), false)
            }
            WalkOp::Activated => {
                let other = self.walk_active_doc_id != Some(doc_id);
                self.walk_active_doc_id = Some(doc_id);
                let restarted = live
                    && self
                        .shared
                        .with_lock(|c| self.walk.activated(c, session, options, other));
                (
                    Ok(WalkStep {
                        restarted,
                        unchanged: false,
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
        let raw = if spells_translation(session.document()) {
            String::from_utf8_lossy(&line.translation)
        } else {
            String::from_utf8_lossy(&line.text)
        };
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
        let has_dictionary = self.has_backend && self.ready();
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
                        let raw = if spells_translation(doc) {
                            String::from_utf8_lossy(&line.translation)
                        } else {
                            String::from_utf8_lossy(&line.text)
                        };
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
                let heading = if self.walk_started {
                    i18n.get("spelling-no-more-spelling-mistakes").into_owned()
                } else {
                    i18n.get("spelling-checks-the-spelling-from-the")
                        .into_owned()
                };
                let detail = if self.walk_started {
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
                let action = if self.walk_started {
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
            refused: self.walk.refused(),
            status_line,
            empty_heading,
            empty_detail,
            empty_action,
            show_no_dictionary_mark,
        }
    }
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

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_spelling::fake::FakeSpelling;

    use super::*;

    #[gpui::test]
    fn words_of_a_project_are_accepted_only_while_it_is_the_active_one(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hk-spell-project-{}", std::process::id()));
        let dictionaries = folder.join("dictionaries");
        let project = folder.join("project");
        std::fs::create_dir_all(&dictionaries).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(dictionaries.join("en_US.aff"), "SET UTF-8\n").unwrap();
        std::fs::write(dictionaries.join("en_US.dic"), "1\nfine\n").unwrap();

        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings
            .update(cx, |s, cx| s.set(ids::EDITOR_SPELLCHECKER, true, cx))
            .unwrap();
        let service = cx.new(|cx| {
            SpellingServiceEntity::new(
                settings,
                vec![dictionaries],
                Some(FakeSpelling::loader(None)),
                Arc::new(TaskPool::new(1)),
                cx,
            )
        });
        let accepts = |cx: &mut TestAppContext, word: &str| {
            service.read_with(cx, |s, _| {
                s.shared().with_lock(|c| c.check_word(word, true))
            })
        };

        service.update(cx, |s, cx| s.set_project_root(Some(project.clone()), cx));
        assert!(!accepts(cx, "Hikaru"));
        assert!(service.update(cx, |s, cx| s.add_word("Hikaru", WordTier::Project, cx)));
        assert!(accepts(cx, "Hikaru"));

        service.update(cx, |s, cx| s.set_project_root(None, cx));
        assert!(!accepts(cx, "Hikaru"));
        assert!(!service.read_with(cx, |s, _| s.added_words().contains(&"Hikaru".to_owned())));

        service.update(cx, |s, cx| s.set_project_root(Some(project), cx));
        assert!(accepts(cx, "Hikaru"));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
