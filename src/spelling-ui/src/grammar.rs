use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{App, Context, Entity, EventEmitter, Global, Subscription, Task, WeakEntity};
use hikari_document::{CommandRefusal, DocumentId};
use hikari_grammar::{
    CheckedText, GrammarFinding, HarperClient, checked_text, group_ids, group_of_rule,
    linter_switches, raw_range, rules, utf16_to_byte,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CurrentMisspell, DocumentSessionEntity, GrammarMark, I18nHandle, LogNoticeRequest, LogSeverity,
    SettingsChanged, SettingsEntity, WorkspaceHandle, post_notice,
};
use hikari_spelling::WordTier;
use hikari_subtitle::SubtitleFormat;
use serde_json::{Map, Value, json};

use crate::controller::{SpellingServiceEntity, SpellingUiEvent};
use crate::grammar_walk::{GrammarWalk, GrammarWalkFinding};

pub const GRAMMAR_MAX_LINE_UTF16: usize = 4096;
const TYPING_PAUSE: Duration = Duration::from_millis(300);

const GROUP_SETTING_IDS: [&str; 15] = [
    ids::GRAMMAR_GROUP_PROPER_NOUNS,
    ids::GRAMMAR_GROUP_INITIALISMS,
    ids::GRAMMAR_GROUP_CLOSED_COMPOUNDS,
    ids::GRAMMAR_GROUP_PHRASE_CORRECTIONS,
    ids::GRAMMAR_GROUP_CAPITALIZATION_AND_CASE,
    ids::GRAMMAR_GROUP_PUNCTUATION_AND_SPACING,
    ids::GRAMMAR_GROUP_NUMBERS_AND_UNITS,
    ids::GRAMMAR_GROUP_PRONOUNS_AND_POSSESSION,
    ids::GRAMMAR_GROUP_COMPOUNDS_AND_HYPHENATION,
    ids::GRAMMAR_GROUP_SPELLING_AND_ORTHOGRAPHY,
    ids::GRAMMAR_GROUP_STYLE_AND_REDUNDANCY,
    ids::GRAMMAR_GROUP_GRAMMAR_AND_AGREEMENT,
    ids::GRAMMAR_GROUP_WORD_CHOICE_AND_USAGE,
    ids::GRAMMAR_GROUP_REGIONALISMS_AND_DIALECT,
    ids::GRAMMAR_GROUP_MISCELLANEOUS,
];

const GROUP_TITLE_FTL: [&str; 15] = [
    "spelling-proper-nouns",
    "spelling-initialisms",
    "spelling-closed-compounds",
    "spelling-phrase-corrections",
    "spelling-capitalisation-and-case",
    "spelling-punctuation-and-spacing",
    "spelling-numbers-and-units",
    "spelling-pronouns-and-possession",
    "spelling-compounds-and-hyphenation",
    "spelling-spelling-and-orthography",
    "spelling-style-and-redundancy",
    "spelling-grammar-and-agreement",
    "spelling-word-choice-and-usage",
    "spelling-regionalisms-and-dialect",
    "spelling-miscellaneous",
];

const GROUP_DESC_FTL: [&str; 15] = [
    "spelling-names-of-places-organisations-and",
    "spelling-abbreviations-and-initialisms-use-the",
    "spelling-compound-words-written-as-one",
    "spelling-common-phrase-level-mistakes-where",
    "spelling-personal-pronouns-titles-brands-and",
    "spelling-punctuation-marks-apostrophes-quotation",
    "spelling-numbers-dates-times-decades-and",
    "spelling-pronouns-contractions-possessives-and-th",
    "spelling-multi-word-compounds-that-should",
    "spelling-misspellings-and-word-forms-spelled",
    "spelling-wordy-repeated-or-weak-phrasing",
    "spelling-agreement-articles-prepositions-verb-for",
    "spelling-more-standard-or-idiomatic-wording",
    "spelling-wording-that-may-not-fit",
    "spelling-rules-that-fit-none-of",
];

/// Dialect setting values for `grammar.language` (`0` = Off, `1..=4` = US/UK/CA/AU).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GrammarDialect {
    #[default]
    Off = 0,
    American = 1,
    British = 2,
    Canadian = 3,
    Australian = 4,
}

impl GrammarDialect {
    pub fn from_setting(value: i64) -> Self {
        match value {
            1 => Self::American,
            2 => Self::British,
            3 => Self::Canadian,
            4 => Self::Australian,
            _ => Self::Off,
        }
    }

    pub const fn as_setting(self) -> i64 {
        self as i64
    }

    pub const fn is_on(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn harper_name(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::American => Some("American"),
            Self::British => Some("British"),
            Self::Canadian => Some("Canadian"),
            Self::Australian => Some("Australian"),
        }
    }

    pub const fn option_ftl_keys() -> [&'static str; 5] {
        [
            "options-off",
            "options-english-us",
            "options-english-uk",
            "options-english-canada",
            "options-english-australia",
        ]
    }
}

/// Metadata for one of the 15 Harper grammar rule groups shown in Settings and context menus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarGroupInfo {
    pub index: usize,
    pub id: &'static str,
    pub setting_id: &'static str,
    pub title_ftl: &'static str,
    pub description_ftl: &'static str,
    pub title: String,
    pub description: String,
    pub rule_count: usize,
    pub enabled: bool,
}

/// Returns localized metadata for all 15 grammar rule groups (961 total rules).
pub fn grammar_groups_metadata(groups_on: &[bool; 15], i18n: &I18n) -> Vec<GrammarGroupInfo> {
    static COUNTS: LazyLock<[usize; 15]> = LazyLock::new(|| {
        let mut counts = [0; 15];
        for rule in rules() {
            if let Some(count) = group_of_rule(rule.name).and_then(|at| counts.get_mut(at)) {
                *count += 1;
            }
        }
        counts
    });
    let ids = group_ids();
    (0..15)
        .map(|index| GrammarGroupInfo {
            index,
            id: ids.get(index).copied().unwrap_or("miscellaneous"),
            setting_id: GROUP_SETTING_IDS[index],
            title_ftl: GROUP_TITLE_FTL[index],
            description_ftl: GROUP_DESC_FTL[index],
            title: i18n.get(GROUP_TITLE_FTL[index]).into_owned(),
            description: i18n.get(GROUP_DESC_FTL[index]).into_owned(),
            rule_count: COUNTS[index],
            enabled: groups_on[index],
        })
        .collect()
}

/// Runtime configuration passed to a [`GrammarBackend`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarConfig {
    pub dialect: GrammarDialect,
    pub groups_on: [bool; 15],
    pub hunspell_on: bool,
    pub user_dictionary: PathBuf,
    pub project_dictionary: Option<PathBuf>,
}

impl GrammarConfig {
    fn rules_on(&self) -> BTreeMap<&'static str, bool> {
        linter_switches(&self.groups_on, self.hunspell_on)
            .into_iter()
            .collect()
    }

    fn only_turns_rules_off(&self, before: &Self) -> bool {
        let was_on = before.rules_on();
        self.dialect == before.dialect
            && self.user_dictionary == before.user_dictionary
            && self.project_dictionary == before.project_dictionary
            && self.rules_on().iter().all(|(rule, on)| !on || was_on[rule])
    }
}

/// How a [`GrammarBackend`] answers a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrammarAnswer {
    Found(Vec<GrammarFinding>),
    /// The settings changed or grammar was turned off before the check finished.
    Dropped,
    /// The checker couldn't start or stopped, with the reason.
    Stopped(String),
}

/// A running check; dropping it cancels the check.
pub type GrammarCheck = Pin<Box<dyn Future<Output = GrammarAnswer> + Send>>;

/// Grammar checking backend implemented by [`HarperGrammarBackend`] (`harper-ls`) or deterministic test backends.
pub trait GrammarBackend: Send + Sync + 'static {
    fn configure(&self, config: &GrammarConfig);
    fn stop(&self);
    fn is_running(&self) -> bool;
    fn check(&self, text: &str) -> GrammarCheck;
}

#[derive(Default)]
struct HarperReplies {
    waiting: BTreeMap<u64, oneshot::Sender<GrammarAnswer>>,
    early: BTreeMap<u64, GrammarAnswer>,
    stopped: Option<String>,
}

type SharedReplies = Arc<Mutex<HarperReplies>>;

fn lock(replies: &SharedReplies) -> MutexGuard<'_, HarperReplies> {
    replies.lock().unwrap_or_else(PoisonError::into_inner)
}

struct OpenCheck {
    client: HarperClient,
    replies: SharedReplies,
    ticket: u64,
}

impl Drop for OpenCheck {
    fn drop(&mut self) {
        if lock(&self.replies).waiting.remove(&self.ticket).is_some() {
            self.client.cancel(self.ticket);
        }
    }
}

/// Production [`GrammarBackend`] backed by the L0 `hikari-grammar` [`HarperClient`] (`harper-ls`).
pub struct HarperGrammarBackend {
    client: HarperClient,
    working_dir: PathBuf,
    replies: SharedReplies,
}

impl HarperGrammarBackend {
    pub fn new(program: PathBuf, working_dir: PathBuf) -> Self {
        let client = HarperClient::new(program, working_dir.clone());
        let replies = SharedReplies::default();
        let checked = Arc::clone(&replies);
        client.set_checked_handler(move |ticket, findings| {
            let mut replies = lock(&checked);
            let answer = GrammarAnswer::Found(findings);
            match replies.waiting.remove(&ticket) {
                Some(waiting) => drop(waiting.send(answer)),
                None => drop(replies.early.insert(ticket, answer)),
            }
        });
        let failed = Arc::clone(&replies);
        client.set_failed_handler(move |reason| {
            let mut replies = lock(&failed);
            for (_, waiting) in std::mem::take(&mut replies.waiting) {
                let _ = waiting.send(GrammarAnswer::Stopped(reason.clone()));
            }
            replies.stopped = Some(reason);
        });
        Self {
            client,
            working_dir,
            replies,
        }
    }

    pub fn client(&self) -> &HarperClient {
        &self.client
    }

    fn build_harper_settings(&self, config: &GrammarConfig) -> Map<String, Value> {
        let file = |name: &str| json!(self.working_dir.join(name).to_string_lossy());
        let mut harper = Map::new();
        if let Some(dialect) = config.dialect.harper_name() {
            harper.insert("dialect".to_owned(), json!(dialect));
        }
        harper.insert("linters".to_owned(), json!(config.rules_on()));
        harper.insert(
            "userDictPath".to_owned(),
            json!(config.user_dictionary.to_string_lossy()),
        );
        harper.insert(
            "workspaceDictPath".to_owned(),
            match &config.project_dictionary {
                Some(project) => json!(project.to_string_lossy()),
                None => file("workspace-dictionary.txt"),
            },
        );
        harper.insert("fileDictPath".to_owned(), file("file-dictionaries"));
        harper.insert("ignoredLintsPath".to_owned(), file("ignored-lints"));
        harper.insert("statsPath".to_owned(), file("stats.txt"));
        harper
    }
}

impl GrammarBackend for HarperGrammarBackend {
    fn configure(&self, config: &GrammarConfig) {
        if !config.dialect.is_on() {
            self.stop();
            return;
        }
        let settings = self.build_harper_settings(config);
        if settings == self.client.settings() {
            return;
        }
        let _ = fs::create_dir_all(&self.working_dir);
        self.client.set_settings(settings);
        *lock(&self.replies) = HarperReplies::default();
    }

    fn stop(&self) {
        self.client.stop();
        *lock(&self.replies) = HarperReplies::default();
    }

    fn is_running(&self) -> bool {
        self.client.running()
    }

    fn check(&self, text: &str) -> GrammarCheck {
        lock(&self.replies).stopped = None;
        let ticket = self.client.check(text);
        let (reply, answer) = oneshot::channel();
        {
            let mut replies = lock(&self.replies);
            if let Some(reason) = replies.stopped.clone() {
                return Box::pin(std::future::ready(GrammarAnswer::Stopped(reason)));
            }
            if let Some(answer) = replies.early.remove(&ticket) {
                return Box::pin(std::future::ready(answer));
            }
            replies.waiting.insert(ticket, reply);
        }
        let open = OpenCheck {
            client: self.client.clone(),
            replies: Arc::clone(&self.replies),
            ticket,
        };
        Box::pin(async move {
            let answer = answer.await.unwrap_or(GrammarAnswer::Dropped);
            drop(open);
            answer
        })
    }
}

/// The grammar check of a window's document, as the Spellchecker panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrammarWalkViewState {
    pub on: bool,
    pub walking: bool,
    pub done: bool,
    pub cancelled: bool,
    pub checked: usize,
    pub total: usize,
    pub count: usize,
    pub finding: Option<GrammarWalkFinding>,
    pub group_name: String,
}

/// Why a grammar check stopped or refused an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrammarProblem {
    AnotherFileOpen,
    CheckerStopped,
    LineChanged,
    TextProtected,
    WordNotAdded(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrammarUiEvent {
    MarksChanged,
    WalkChanged(WindowId),
    WalkProblem(WindowId, GrammarProblem),
}

#[derive(Clone)]
pub struct GrammarServiceHandle(pub Entity<GrammarServiceEntity>);

impl Global for GrammarServiceHandle {}

/// The text of the line edited in a window, as it was sent to the checker.
#[derive(PartialEq, Eq)]
struct EditedLine {
    window: WindowId,
    raw: String,
    format: SubtitleFormat,
}

struct RunningWalk {
    walk: GrammarWalk,
    document: DocumentId,
    session: WeakEntity<DocumentSessionEntity>,
    checks: HashMap<usize, Task<()>>,
    next_turn: Option<Task<()>>,
}

impl RunningWalk {
    fn stop(&mut self) {
        self.walk.stop();
        self.checks.clear();
        self.next_turn = None;
    }
}

/// Live GPUI grammar service managing the `harper-ls` lifecycle, editor marks, and each window's grammar check.
pub struct GrammarServiceEntity {
    settings: Entity<SettingsEntity>,
    spelling: Option<Entity<SpellingServiceEntity>>,
    window: WindowId,
    backend: Arc<dyn GrammarBackend>,
    grammar_dir: PathBuf,
    project_root: Option<PathBuf>,
    dialect: GrammarDialect,
    groups_on: [bool; 15],
    config: Option<GrammarConfig>,
    checker_stopped: bool,
    line_check: Option<(EditedLine, Task<()>)>,
    line_marks: Option<(EditedLine, Vec<GrammarMark>)>,
    walks: HashMap<WindowId, RunningWalk>,
    _settings_sub: Subscription,
    _spelling_sub: Option<Subscription>,
}

impl EventEmitter<GrammarUiEvent> for GrammarServiceEntity {}

impl GrammarServiceEntity {
    pub fn new(
        settings: Entity<SettingsEntity>,
        spelling: Option<Entity<SpellingServiceEntity>>,
        grammar_dir: PathBuf,
        backend: Arc<dyn GrammarBackend>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (dialect, groups_on) = read_grammar_settings(settings.read(cx), WindowId(0));
        let settings_sub = cx.subscribe(&settings, Self::on_settings_changed);
        let spelling_sub = spelling.as_ref().map(|s| Self::follow_spelling(s, cx));
        let mut entity = Self {
            settings,
            spelling,
            window: WindowId(0),
            backend,
            grammar_dir,
            project_root: None,
            dialect,
            groups_on,
            config: None,
            checker_stopped: false,
            line_check: None,
            line_marks: None,
            walks: HashMap::new(),
            _settings_sub: settings_sub,
            _spelling_sub: spelling_sub,
        };
        entity.apply_config(cx);
        entity
    }

    /// The shell window it checks for.
    pub(crate) fn window(&self) -> WindowId {
        self.window
    }

    pub fn grammar_on(&self) -> bool {
        self.dialect.is_on()
    }

    pub fn dialect(&self) -> GrammarDialect {
        self.dialect
    }

    pub fn groups_on(&self) -> &[bool; 15] {
        &self.groups_on
    }

    pub fn groups(&self, i18n: &I18n) -> Vec<GrammarGroupInfo> {
        grammar_groups_metadata(&self.groups_on, i18n)
    }

    pub fn grammar_dir(&self) -> &Path {
        &self.grammar_dir
    }

    pub fn user_dictionary_path(&self) -> PathBuf {
        self.grammar_dir.join("dictionary.txt")
    }

    pub fn project_dictionary_path(&self) -> Option<PathBuf> {
        self.project_root
            .as_ref()
            .map(|root| root.join(".hikari").join("dictionary.txt"))
    }

    pub fn is_helper_running(&self) -> bool {
        self.backend.is_running()
    }

    pub fn backend(&self) -> Arc<dyn GrammarBackend> {
        Arc::clone(&self.backend)
    }

    /// Checks for the active shell `window`: with its settings, its project's dictionary and
    /// `spelling`, its spelling service.
    pub fn follow_window(
        &mut self,
        window: WindowId,
        spelling: Option<Entity<SpellingServiceEntity>>,
        root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.window, window) != window {
            self.forget_line();
            cx.emit(GrammarUiEvent::MarksChanged);
        }
        (self.dialect, self.groups_on) = read_grammar_settings(self.settings.read(cx), window);
        self._spelling_sub = spelling.as_ref().map(|s| Self::follow_spelling(s, cx));
        self.spelling = spelling;
        self.project_root = root;
        self.apply_config(cx);
        if self.sync_user_words(cx) {
            self.check_again(cx);
        }
    }

    fn follow_spelling(
        spelling: &Entity<SpellingServiceEntity>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(spelling, |this, _, event: &SpellingUiEvent, cx| {
            this.apply_config(cx);
            let words_changed = this.sync_user_words(cx);
            if words_changed || matches!(event, SpellingUiEvent::WordsChanged(_)) {
                this.check_again(cx);
            }
        })
    }

    pub fn set_dialect(&mut self, dialect: GrammarDialect, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let _ = settings.update(cx, |s, cx| {
            s.set(ids::GRAMMAR_LANGUAGE, dialect.as_setting(), cx)
        });
    }

    pub fn set_group(&mut self, group_index: usize, enabled: bool, cx: &mut Context<Self>) {
        let Some(&setting_id) = GROUP_SETTING_IDS.get(group_index) else {
            return;
        };
        let settings = self.settings.clone();
        let _ = settings.update(cx, |s, cx| s.set(setting_id, enabled, cx));
    }

    fn current_config(&self, cx: &gpui::App) -> GrammarConfig {
        let hunspell_on = self.spelling.as_ref().is_some_and(|s| {
            let st = s.read(cx);
            st.spelling_on() && st.has_backend() && (st.ready() || st.is_opening())
        });
        GrammarConfig {
            dialect: self.dialect,
            groups_on: self.groups_on,
            hunspell_on,
            user_dictionary: self.user_dictionary_path(),
            project_dictionary: self.project_dictionary_path(),
        }
    }

    fn apply_config(&mut self, cx: &mut Context<Self>) {
        let config = self.current_config(cx);
        if self.config.as_ref() == Some(&config) {
            return;
        }
        let before = self.config.replace(config.clone());
        self.forget_line();
        self.backend.configure(&config);
        if self.dialect.is_on() {
            self.sync_user_words(cx);
            let narrowed = before.is_some_and(|before| config.only_turns_rules_off(&before));
            let rules_on = config.rules_on();
            for running in self.walks.values_mut() {
                running.checks.clear();
                if narrowed {
                    let is_on = |rule: &str| rules_on.get(rule).copied().unwrap_or(true);
                    running.walk.keep_rules(is_on);
                } else {
                    running.walk.start_over();
                }
            }
            self.pump_walks(cx);
        } else {
            for running in self.walks.values_mut() {
                if running.walk.waits_for_answers() {
                    running.stop();
                }
            }
        }
        cx.emit(GrammarUiEvent::MarksChanged);
        self.emit_walks_changed(cx);
        cx.notify();
    }

    fn on_settings_changed(
        &mut self,
        settings: Entity<SettingsEntity>,
        event: &SettingsChanged,
        cx: &mut Context<Self>,
    ) {
        let touches_grammar = event.full_reload
            || event
                .changed_ids
                .iter()
                .any(|id| *id == ids::GRAMMAR_LANGUAGE || id.starts_with("grammar.group."));
        if touches_grammar {
            (self.dialect, self.groups_on) = read_grammar_settings(settings.read(cx), self.window);
            self.apply_config(cx);
        }
    }

    /// Writes the user's own dictionary words where the checker reads them; `true` if they changed.
    fn sync_user_words(&self, cx: &App) -> bool {
        let Some(spelling) = self.spelling.as_ref().filter(|_| self.dialect.is_on()) else {
            return false;
        };
        let words: String = spelling
            .read(cx)
            .added_words()
            .iter()
            .map(|word| word.trim())
            .filter(|word| !word.is_empty())
            .flat_map(|word| [word, "\n"])
            .collect();
        let file = self.user_dictionary_path();
        if fs::read_to_string(&file).is_ok_and(|known| known == words) {
            return false;
        }
        fs::create_dir_all(&self.grammar_dir).is_ok() && fs::write(&file, words).is_ok()
    }

    /// `harper-ls` reads its dictionaries for each check, so checks in flight are asked again.
    fn check_again(&mut self, cx: &mut Context<Self>) {
        self.forget_line();
        for running in self.walks.values_mut() {
            running.checks.clear();
            running.walk.ask_again();
        }
        self.pump_walks(cx);
        cx.emit(GrammarUiEvent::MarksChanged);
        cx.notify();
    }

    /// Adds `word` to the project's dictionary or the user's own; `false` if it wasn't added.
    pub fn add_word(&mut self, word: &str, tier: WordTier, cx: &mut Context<Self>) -> bool {
        let word = word.trim();
        let Some(spelling) = self.spelling.clone().filter(|_| !word.is_empty()) else {
            return false;
        };
        spelling.update(cx, |spelling, cx| spelling.add_word(word, tier, cx))
    }

    fn checker_stopped(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.line_check = None;
        for (&window, running) in &mut self.walks {
            if running.walk.waits_for_answers() {
                running.stop();
                cx.emit(GrammarUiEvent::WalkProblem(
                    window,
                    GrammarProblem::CheckerStopped,
                ));
                cx.emit(GrammarUiEvent::WalkChanged(window));
            }
        }
        if std::mem::replace(&mut self.checker_stopped, true) {
            return;
        }
        let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let i18n = i18n.read(cx).runtime();
        let mut args = FluentArgs::new();
        args.set("arg1", reason.to_owned());
        let request = LogNoticeRequest::new(
            LogSeverity::Error,
            i18n.get("spelling-grammar-check"),
            i18n.format("spelling-the-grammar-checker-harper-ls", &args),
        );
        post_notice(cx, request);
    }

    /// The findings in `raw`, the text of the line edited in `window`. A new text is checked once
    /// typing pauses, and [`GrammarUiEvent::MarksChanged`] tells when its findings are here.
    pub fn line_marks(
        &mut self,
        window: WindowId,
        raw: &str,
        format: SubtitleFormat,
        cx: &mut Context<Self>,
    ) -> Vec<GrammarMark> {
        if window != self.window {
            return Vec::new();
        }
        let same =
            |line: &EditedLine| line.window == window && line.raw == raw && line.format == format;
        if let Some((_, marks)) = self.line_marks.as_ref().filter(|(line, _)| same(line)) {
            self.line_check = None;
            return marks.clone();
        }
        if self.line_check.as_ref().is_some_and(|(line, _)| same(line)) {
            return Vec::new();
        }
        self.line_check = None;
        let checkable =
            self.dialect.is_on() && raw.encode_utf16().count() <= GRAMMAR_MAX_LINE_UTF16;
        let checked = checkable
            .then(|| checked_text(raw, format))
            .filter(|checked| !checked.text.trim().is_empty());
        if let Some(checked) = checked {
            let backend = Arc::clone(&self.backend);
            let check = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TYPING_PAUSE).await;
                let answer = backend.check(&checked.text).await;
                let _ = this.update(cx, |this, cx| this.line_answered(&checked, answer, cx));
            });
            let line = EditedLine {
                window,
                raw: raw.to_owned(),
                format,
            };
            self.line_check = Some((line, check));
        }
        Vec::new()
    }

    fn line_answered(
        &mut self,
        checked: &CheckedText,
        answer: GrammarAnswer,
        cx: &mut Context<Self>,
    ) {
        let Some((line, _)) = self.line_check.take() else {
            return;
        };
        match answer {
            GrammarAnswer::Found(findings) => {
                self.checker_stopped = false;
                let marks = line_marks(&line.raw, checked, findings, cx);
                self.line_marks = Some((line, marks));
                cx.emit(GrammarUiEvent::MarksChanged);
            }
            GrammarAnswer::Dropped => {}
            GrammarAnswer::Stopped(reason) => self.checker_stopped(&reason, cx),
        }
    }

    fn forget_line(&mut self) {
        self.line_check = None;
        self.line_marks = None;
    }

    /// Starts checking the whole of `document` from its active line, for `window`.
    pub fn start_walk(
        &mut self,
        window: WindowId,
        document: DocumentId,
        session: &Entity<DocumentSessionEntity>,
        cx: &mut Context<Self>,
    ) {
        self.walks.remove(&window);
        if self.dialect.is_on() {
            session.update(cx, |session, cx| session.commit_draft(cx));
            let running = RunningWalk {
                walk: GrammarWalk::new(session.read(cx).session()),
                document,
                session: session.downgrade(),
                checks: HashMap::new(),
                next_turn: None,
            };
            self.walks.insert(window, running);
            self.pump_walk(window, cx);
        }
        cx.emit(GrammarUiEvent::WalkChanged(window));
        cx.notify();
    }

    pub fn cancel_walk(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if let Some(running) = self.walks.get_mut(&window) {
            running.stop();
            cx.emit(GrammarUiEvent::WalkChanged(window));
            cx.notify();
        }
    }

    pub fn close_walk(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if self.walks.remove(&window).is_some() {
            cx.emit(GrammarUiEvent::WalkChanged(window));
            cx.notify();
        }
    }

    pub fn walk_ignore(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if let Some(running) = self.live_walk(window, cx) {
            running.walk.ignore();
            self.move_on(window, cx);
        }
    }

    /// Turns off the rule group of the current finding, and returns it.
    pub fn walk_ignore_rule(&mut self, window: WindowId, cx: &mut Context<Self>) -> Option<usize> {
        let group = self.live_walk(window, cx)?.walk.ignore_group();
        self.move_on(window, cx);
        self.set_group(group?, false, cx);
        group
    }

    pub fn walk_replace(&mut self, window: WindowId, replacement: &str, cx: &mut Context<Self>) {
        let Some(running) = self.live_walk(window, cx) else {
            return;
        };
        let Some(session) = running.session.upgrade() else {
            return;
        };
        let replaced = session.update(cx, |session, cx| {
            session.update_session(cx, |session| running.walk.replace(session, replacement))
        });
        if let Err(refusal) = replaced {
            let problem = match refusal {
                CommandRefusal::StaleRevision => GrammarProblem::LineChanged,
                _ => GrammarProblem::TextProtected,
            };
            cx.emit(GrammarUiEvent::WalkProblem(window, problem));
        }
        self.move_on(window, cx);
    }

    pub fn walk_add_word(&mut self, window: WindowId, tier: WordTier, cx: &mut Context<Self>) {
        let word = self
            .live_walk(window, cx)
            .and_then(|running| running.walk.current_word());
        let Some(word) = word else {
            return;
        };
        if !self.add_word(&word, tier, cx) {
            let problem = GrammarProblem::WordNotAdded(word);
            cx.emit(GrammarUiEvent::WalkProblem(window, problem));
            return;
        }
        if let Some(running) = self.walks.get_mut(&window) {
            running.walk.word_added(&word);
        }
        self.move_on(window, cx);
    }

    pub fn walk_state(&self, window: WindowId, i18n: &I18n, cx: &App) -> GrammarWalkViewState {
        let on = self.dialect.is_on();
        let Some(running) = self.walks.get(&window) else {
            return GrammarWalkViewState {
                on,
                ..GrammarWalkViewState::default()
            };
        };
        let walk = &running.walk;
        let session = running.session.upgrade();
        let finding = session.and_then(|session| walk.finding(session.read(cx).session()));
        let group_name = finding
            .as_ref()
            .and_then(|finding| group_of_rule(&finding.rule))
            .map(|group| group_name(group, i18n))
            .unwrap_or_default();
        GrammarWalkViewState {
            on,
            walking: walk.walking(),
            done: !walk.walking() && !walk.cancelled(),
            cancelled: walk.cancelled(),
            checked: walk.checked(),
            total: walk.total(),
            count: walk.count(),
            finding,
            group_name,
        }
    }

    /// The current finding's place in its line, for the editor to select.
    pub fn walk_mark(&self, window: WindowId, cx: &App) -> Option<CurrentMisspell> {
        let running = self.walks.get(&window)?;
        let session = running.session.upgrade()?;
        running.walk.current_mark(session.read(cx).session())
    }

    /// The walk of `window`, unless another file is open there now, which ends it.
    fn live_walk(&mut self, window: WindowId, cx: &mut Context<Self>) -> Option<&mut RunningWalk> {
        let running = self.walks.get_mut(&window)?;
        let open = cx
            .try_global::<WorkspaceHandle>()
            .map_or(Some(running.document), |workspace| {
                workspace.0.read(cx).active_in(window)
            });
        if open == Some(running.document) && running.session.upgrade().is_some() {
            return Some(running);
        }
        running.stop();
        running.walk.forget_finding();
        cx.emit(GrammarUiEvent::WalkProblem(
            window,
            GrammarProblem::AnotherFileOpen,
        ));
        cx.emit(GrammarUiEvent::WalkChanged(window));
        cx.notify();
        None
    }

    fn move_on(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.show_finding(window, cx);
        self.pump_walk(window, cx);
        cx.emit(GrammarUiEvent::WalkChanged(window));
        cx.notify();
    }

    fn show_finding(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let Some(running) = self.walks.get_mut(&window) else {
            return;
        };
        if let Some(session) = running.session.upgrade() {
            session.update(cx, |session, cx| {
                session.update_session(cx, |session| running.walk.show_current(session));
            });
        }
    }

    fn pump_walks(&mut self, cx: &mut Context<Self>) {
        for window in self.walks.keys().copied().collect::<Vec<_>>() {
            self.pump_walk(window, cx);
        }
    }

    fn pump_walk(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let unfinished = |running: &RunningWalk| running.walk.walking();
        if !self.walks.get(&window).is_some_and(unfinished) {
            return;
        }
        let backend = Arc::clone(&self.backend);
        let Some(running) = self.live_walk(window, cx) else {
            return;
        };
        let Some(session) = running.session.upgrade() else {
            return;
        };
        let turn = running.walk.pump(session.read(cx).session());
        for (index, text) in turn.texts {
            let answer = backend.check(&text);
            let check = cx.spawn(async move |this, cx| {
                let answer = answer.await;
                let _ = this.update(cx, |this, cx| this.line_checked(window, index, answer, cx));
            });
            running.checks.insert(index, check);
        }
        running.next_turn = turn.again.then(|| {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.pump_walk(window, cx));
            })
        });
        if turn.shown {
            self.show_finding(window, cx);
        }
        cx.emit(GrammarUiEvent::WalkChanged(window));
        cx.notify();
    }

    fn line_checked(
        &mut self,
        window: WindowId,
        index: usize,
        answer: GrammarAnswer,
        cx: &mut Context<Self>,
    ) {
        match answer {
            GrammarAnswer::Found(findings) => {
                self.checker_stopped = false;
                let Some(running) = self.walks.get_mut(&window) else {
                    return;
                };
                running.checks.remove(&index);
                if running.walk.arrive(index, findings) {
                    self.pump_walk(window, cx);
                }
            }
            GrammarAnswer::Dropped => {}
            GrammarAnswer::Stopped(reason) => self.checker_stopped(&reason, cx),
        }
    }

    fn emit_walks_changed(&self, cx: &mut Context<Self>) {
        for &window in self.walks.keys() {
            cx.emit(GrammarUiEvent::WalkChanged(window));
        }
    }
}

fn read_grammar_settings(
    settings: &SettingsEntity,
    window: WindowId,
) -> (GrammarDialect, [bool; 15]) {
    let dialect = GrammarDialect::from_setting(settings.integer(ids::GRAMMAR_LANGUAGE, window));
    let mut groups = [true; 15];
    for (idx, id) in GROUP_SETTING_IDS.iter().enumerate() {
        groups[idx] = settings.boolean(id, window);
    }
    (dialect, groups)
}

fn group_name(group: usize, i18n: &I18n) -> String {
    GROUP_TITLE_FTL
        .get(group)
        .map(|title| i18n.get(title).into_owned())
        .unwrap_or_default()
}

fn line_marks(
    raw: &str,
    checked: &CheckedText,
    findings: Vec<GrammarFinding>,
    cx: &App,
) -> Vec<GrammarMark> {
    let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
    let mut marks: Vec<GrammarMark> = findings
        .into_iter()
        .filter_map(|found| {
            let range = raw_range(checked, found.start, found.end)?;
            raw.get(range.clone())?;
            let start = utf16_to_byte(&checked.text, found.start)?;
            let end = utf16_to_byte(&checked.text, found.end)?;
            let group = group_of_rule(&found.rule);
            let name = group
                .zip(i18n.as_ref())
                .map(|(group, i18n)| group_name(group, i18n.read(cx).runtime()));
            Some(GrammarMark {
                range,
                checked: found.start..found.end,
                text: checked.text[start..end].to_owned(),
                message: found.message,
                suggestions: found.suggestions,
                word: found.word,
                group,
                group_name: name.unwrap_or_default(),
            })
        })
        .collect();
    marks.sort_by_key(|mark| (mark.range.start, mark.range.end));
    marks
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::Document;
    use hikari_settings::Defaults;
    use hikari_shell::WorkspaceEntity;

    use super::*;

    const WINDOW: WindowId = WindowId(0);

    #[derive(Default)]
    struct FakeBackend(Mutex<Vec<(String, oneshot::Sender<GrammarAnswer>)>>);

    impl FakeBackend {
        fn answer(&self, answer: impl Fn(&str) -> GrammarAnswer) {
            for (text, reply) in std::mem::take(&mut *self.0.lock().unwrap()) {
                let _ = reply.send(answer(&text));
            }
        }
    }

    impl GrammarBackend for FakeBackend {
        fn configure(&self, _: &GrammarConfig) {}
        fn stop(&self) {}
        fn is_running(&self) -> bool {
            true
        }
        fn check(&self, text: &str) -> GrammarCheck {
            let (reply, answer) = oneshot::channel();
            self.0.lock().unwrap().push((text.to_owned(), reply));
            Box::pin(async move { answer.await.unwrap_or(GrammarAnswer::Dropped) })
        }
    }

    fn two_findings(_: &str) -> GrammarAnswer {
        let found = |rule: &str, start, end| GrammarFinding {
            start,
            end,
            rule: rule.to_owned(),
            message: String::new(),
            suggestions: Vec::new(),
            word: false,
        };
        GrammarAnswer::Found(vec![found("AnA", 0, 2), found("Spaces", 2, 4)])
    }

    #[gpui::test]
    fn a_check_survives_an_ignored_rule_and_ends_with_its_file_or_the_checker(
        cx: &mut TestAppContext,
    ) {
        let backend = Arc::new(FakeBackend::default());
        let i18n = I18n::bundled();
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let text = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
            .to_owned()
            + &"Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,an  cat\n".repeat(6);
        let document = workspace.update(cx, |w, cx| {
            w.create_unsaved(Document::new(load_ass(text.as_bytes()).document), cx)
        });
        let grammar = cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            settings
                .update(cx, |s, cx| s.set(ids::GRAMMAR_LANGUAGE, 1i64, cx))
                .unwrap();
            let folder = std::env::temp_dir();
            let backend = backend.clone();
            cx.new(|cx| GrammarServiceEntity::new(settings.clone(), None, folder, backend, cx))
        });
        let problems = Rc::new(RefCell::new(Vec::new()));
        let seen = problems.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&grammar, move |_, event: &GrammarUiEvent, _| {
                if let GrammarUiEvent::WalkProblem(_, problem) = event {
                    seen.borrow_mut().push(problem.clone());
                }
            })
        });
        let start = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let session = workspace.read(cx).session_entity(document).unwrap();
                grammar.update(cx, |g, cx| g.start_walk(WINDOW, document, &session, cx));
            });
        };
        let state = |cx: &mut TestAppContext| {
            cx.update(|cx| grammar.read(cx).walk_state(WINDOW, &i18n, cx))
        };
        let rule = |state: &GrammarWalkViewState| state.finding.as_ref().map(|f| f.rule.clone());

        let line = |raw: &str, cx: &mut TestAppContext| {
            grammar.update(cx, |g, cx| {
                g.line_marks(WINDOW, raw, SubtitleFormat::Ass, cx)
            })
        };
        assert_eq!(line("an  c", cx), []);
        assert_eq!(line("{\\i1}an  cat", cx), []);
        cx.executor().advance_clock(TYPING_PAUSE);
        cx.run_until_parked();
        assert_eq!(backend.0.lock().unwrap().len(), 1);
        backend.answer(two_findings);
        cx.run_until_parked();
        let marks = line("{\\i1}an  cat", cx);
        assert_eq!(
            (marks[0].range.clone(), marks[1].range.clone()),
            (5..7, 7..9)
        );

        start(cx);
        backend.answer(two_findings);
        cx.run_until_parked();
        assert_eq!(state(cx).checked, 4);
        assert_eq!(rule(&state(cx)).as_deref(), Some("AnA"));

        let group = grammar.update(cx, |g, cx| g.walk_ignore_rule(WINDOW, cx));
        cx.run_until_parked();
        assert_eq!(group, group_of_rule("AnA"));
        assert!(!cx.update(|cx| grammar.read(cx).groups_on()[group.unwrap()]));
        assert_eq!(rule(&state(cx)).as_deref(), Some("Spaces"));
        backend.answer(two_findings);
        cx.run_until_parked();
        let done = state(cx);
        assert!(done.done && done.checked == 6);
        assert_eq!(rule(&done).as_deref(), Some("Spaces"));

        workspace.update(cx, |w, cx| w.create_new(cx));
        grammar.update(cx, |g, cx| g.walk_ignore(WINDOW, cx));
        cx.run_until_parked();
        assert_eq!(rule(&state(cx)), None);
        assert_eq!(*problems.borrow(), [GrammarProblem::AnotherFileOpen]);

        workspace.update(cx, |w, cx| w.set_active(document, cx));
        start(cx);
        backend.answer(|_| GrammarAnswer::Stopped("gone".to_owned()));
        cx.run_until_parked();
        assert!(state(cx).cancelled);
        assert_eq!(
            problems.borrow().last(),
            Some(&GrammarProblem::CheckerStopped)
        );
    }
}
