use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{Context, Entity, EventEmitter, Global, Subscription};
use hikari_document::{CommandRefusal, DocumentSession, LineId, Selection};
use hikari_grammar::{
    GrammarFinding, HarperClient, byte_to_utf16, checked_text, display_offset, group_ids,
    group_of_rule, linter_switches, plain_message, project, raw_range, replace_grammar, rules,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::{EditorField, ProblemMarker, ProblemSeverity};
use hikari_settings::{WindowId, ids};
use hikari_shell::{ProblemsEntity, SettingsChanged, SettingsEntity};
use hikari_spelling::{WordTier, append_to_word_list, read_word_list, spells_translation};
use hikari_subtitle::SubtitleFormat;
use serde_json::{Map, Value, json};

use crate::controller::{
    AddedWordAction, EditorCheckMenuSpec, EditorRole, EditorSpellContext, SpellingServiceEntity,
    SpellingUiEvent,
};

pub const GRAMMAR_MAX_LINE_UTF16: usize = 4096;
pub const GRAMMAR_PROBLEMS_SOURCE: &str = "grammar";
const WALK_CHUNK_LINES: usize = 256;
const MAX_CACHED_EDITOR_RESULTS: usize = 128;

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
    let ids = group_ids();
    let mut counts = [0usize; 15];
    for rule in rules() {
        if let Some(idx) = group_of_rule(rule.name)
            && idx < counts.len()
        {
            counts[idx] += 1;
        }
    }
    (0..15)
        .map(|index| GrammarGroupInfo {
            index,
            id: ids.get(index).copied().unwrap_or("miscellaneous"),
            setting_id: GROUP_SETTING_IDS[index],
            title_ftl: GROUP_TITLE_FTL[index],
            description_ftl: GROUP_DESC_FTL[index],
            title: i18n.get(GROUP_TITLE_FTL[index]).into_owned(),
            description: i18n.get(GROUP_DESC_FTL[index]).into_owned(),
            rule_count: counts[index],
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

/// Grammar checking backend implemented by [`HarperGrammarBackend`] (`harper-ls`) or deterministic test backends.
pub trait GrammarBackend: Send + Sync + 'static {
    fn configure(&self, config: &GrammarConfig);
    fn stop(&self);
    fn is_running(&self) -> bool;
    fn check_plain_text(
        &self,
        text: &str,
        config: &GrammarConfig,
    ) -> Result<Vec<GrammarFinding>, String>;
}

/// Production [`GrammarBackend`] backed by the L0 `hikari-grammar` [`HarperClient`] (`harper-ls`).
pub struct HarperGrammarBackend {
    client: HarperClient,
    working_dir: PathBuf,
    results: Arc<Mutex<BTreeMap<u64, Vec<GrammarFinding>>>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl HarperGrammarBackend {
    pub fn new(program: PathBuf, working_dir: PathBuf) -> Self {
        let client = HarperClient::new(program, working_dir.clone());
        let results: Arc<Mutex<BTreeMap<u64, Vec<GrammarFinding>>>> =
            Arc::new(Mutex::new(BTreeMap::new()));
        let last_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let results_cb = Arc::clone(&results);
        client.set_checked_handler(move |ticket, findings| {
            if let Ok(mut map) = results_cb.lock() {
                map.insert(ticket, findings);
            }
        });
        let err_cb = Arc::clone(&last_error);
        client.set_failed_handler(move |msg| {
            if let Ok(mut guard) = err_cb.lock() {
                *guard = Some(msg);
            }
        });
        Self {
            client,
            working_dir,
            results,
            last_error,
        }
    }

    pub fn client(&self) -> &HarperClient {
        &self.client
    }

    fn build_harper_settings(config: &GrammarConfig) -> Map<String, Value> {
        let mut linters = Map::new();
        for (rule, on) in linter_switches(&config.groups_on, config.hunspell_on) {
            linters.insert(rule.to_owned(), Value::Bool(on));
        }
        let mut harper = Map::new();
        if let Some(dialect) = config.dialect.harper_name() {
            harper.insert("dialect".to_owned(), json!(dialect));
        }
        harper.insert("linters".to_owned(), Value::Object(linters));
        harper.insert(
            "userDictPath".to_owned(),
            json!(config.user_dictionary.to_string_lossy()),
        );
        if let Some(project) = &config.project_dictionary {
            harper.insert(
                "workspaceDictPath".to_owned(),
                json!(project.to_string_lossy()),
            );
        }
        harper
    }
}

impl GrammarBackend for HarperGrammarBackend {
    fn configure(&self, config: &GrammarConfig) {
        if !config.dialect.is_on() {
            self.client.stop();
            return;
        }
        let _ = fs::create_dir_all(&self.working_dir);
        self.client
            .set_settings(Self::build_harper_settings(config));
    }

    fn stop(&self) {
        self.client.stop();
    }

    fn is_running(&self) -> bool {
        self.client.running()
    }

    fn check_plain_text(
        &self,
        text: &str,
        config: &GrammarConfig,
    ) -> Result<Vec<GrammarFinding>, String> {
        if !config.dialect.is_on() {
            return Ok(Vec::new());
        }
        if let Ok(mut guard) = self.last_error.lock() {
            *guard = None;
        }
        let ticket = self.client.check(text);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            if let Ok(mut map) = self.results.lock()
                && let Some(found) = map.remove(&ticket)
            {
                return Ok(found);
            }
            if let Ok(guard) = self.last_error.lock()
                && let Some(err) = guard.as_ref()
            {
                return Err(err.clone());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.client.cancel(ticket);
        Err(String::from("timeout"))
    }
}

/// Mapped grammar finding ready for editor underlines, context menus, and the Grammar panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarFindingView {
    pub line_id: Option<LineId>,
    pub line_number: usize,
    pub rule: String,
    pub group_index: usize,
    pub group_name: String,
    pub message: String,
    pub text: String,
    pub suggestions: Vec<String>,
    pub word: bool,
    pub checked_range_utf16: Range<usize>,
    pub raw_range_bytes: Range<usize>,
    pub shown_range_utf16: Range<usize>,
}

/// Undoable toast shown after disabling a grammar rule group from a menu or walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarRuleToast {
    pub group_index: usize,
    pub group_name: String,
    pub heading: String,
    pub body: String,
    pub undo_label: String,
}

/// Snapshot of the background Grammar walk state shown in the Spellchecker panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrammarWalkViewState {
    pub active: bool,
    pub on: bool,
    pub walking: bool,
    pub done: bool,
    pub cancelled: bool,
    pub found: bool,
    pub total: usize,
    pub checked: usize,
    pub count: usize,
    pub index: usize,
    pub line: usize,
    pub text: String,
    pub message: String,
    pub rule: String,
    pub group_index: Option<usize>,
    pub group_name: String,
    pub suggestions: Vec<String>,
    pub word: bool,
    pub problem: String,
    pub ignored_group: Option<usize>,
    pub ignored_group_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrammarUiEvent {
    MarksChanged,
    WalkChanged,
    ToastChanged,
    HelperStopped(String),
}

#[derive(Clone)]
pub struct GrammarServiceHandle(pub Entity<GrammarServiceEntity>);

impl Global for GrammarServiceHandle {}

#[derive(Clone, Debug)]
struct WalkFinding {
    line_id: LineId,
    line_number: usize,
    rule: String,
    group_index: usize,
    message: String,
    text: String,
    suggestions: Vec<String>,
    word: bool,
    checked_range_utf16: Range<usize>,
}

#[derive(Clone, Debug)]
struct ActiveGrammarWalk {
    doc_id: u64,
    format: SubtitleFormat,
    translation: bool,
    queue: Vec<(LineId, usize, bool, String)>,
    cursor: usize,
    checked: usize,
    total: usize,
    findings: Vec<WalkFinding>,
    current: usize,
    total_found: usize,
    done: bool,
    cancelled: bool,
    problem: String,
    ignored_group: Option<usize>,
    ignored_group_name: String,
}

/// Live GPUI grammar service managing `harper-ls` lifecycle, editor marks, undoable rule toasts, and background walks.
pub struct GrammarServiceEntity {
    settings: Entity<SettingsEntity>,
    spelling: Option<Entity<SpellingServiceEntity>>,
    problems: Option<Entity<ProblemsEntity>>,
    window: WindowId,
    backend: Arc<dyn GrammarBackend>,
    grammar_dir: PathBuf,
    project_root: Option<PathBuf>,
    dialect: GrammarDialect,
    groups_on: [bool; 15],
    config_generation: u64,
    editor_cache: HashMap<(u8, String, u64), Vec<GrammarFindingView>>,
    editor_marks: [Vec<GrammarFindingView>; 2],
    editor_check_seq: [u64; 2],
    toast: Option<GrammarRuleToast>,
    walk: Option<ActiveGrammarWalk>,
    _settings_sub: Subscription,
    _spelling_sub: Option<Subscription>,
}

impl EventEmitter<GrammarUiEvent> for GrammarServiceEntity {}

impl GrammarServiceEntity {
    pub fn new(
        settings: Entity<SettingsEntity>,
        spelling: Option<Entity<SpellingServiceEntity>>,
        problems: Option<Entity<ProblemsEntity>>,
        grammar_dir: PathBuf,
        backend: Arc<dyn GrammarBackend>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (dialect, groups_on) = read_grammar_settings(settings.read(cx), WindowId(0));
        let settings_sub = cx.subscribe(&settings, Self::on_settings_changed);
        let spelling_sub = spelling.as_ref().map(|s| Self::follow_spelling(s, cx));
        let entity = Self {
            settings,
            spelling,
            problems,
            window: WindowId(0),
            backend,
            grammar_dir,
            project_root: None,
            dialect,
            groups_on,
            config_generation: 1,
            editor_cache: HashMap::new(),
            editor_marks: [Vec::new(), Vec::new()],
            editor_check_seq: [0, 0],
            toast: None,
            walk: None,
            _settings_sub: settings_sub,
            _spelling_sub: spelling_sub,
        };
        if entity.dialect.is_on() {
            let cfg = entity.current_config(cx);
            entity.backend.configure(&cfg);
        }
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

    pub fn toast(&self) -> Option<&GrammarRuleToast> {
        self.toast.as_ref()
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
        self.window = window;
        (self.dialect, self.groups_on) = read_grammar_settings(self.settings.read(cx), window);
        self._spelling_sub = spelling.as_ref().map(|s| Self::follow_spelling(s, cx));
        self.spelling = spelling;
        self.project_root = root;
        self.bump_generation(cx);
    }

    fn follow_spelling(
        spelling: &Entity<SpellingServiceEntity>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(spelling, |this, _, _: &SpellingUiEvent, cx| {
            this.bump_generation(cx);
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

    /// Disables `group_index` and records an undoable toast (`Turns off <Group>`).
    pub fn ignore_rule_group(&mut self, group_index: usize, i18n: &I18n, cx: &mut Context<Self>) {
        if group_index >= 15 {
            return;
        }
        let info = grammar_groups_metadata(&self.groups_on, i18n)[group_index].clone();
        self.set_group(group_index, false, cx);
        let mut h_args = FluentArgs::new();
        h_args.set("arg1", info.title.clone());
        let mut b_args = FluentArgs::new();
        b_args.set("count", info.rule_count as i64);
        self.toast = Some(GrammarRuleToast {
            group_index,
            group_name: info.title,
            heading: i18n.format("spelling-turned-off", &h_args),
            body: i18n.format("spelling-grammar-check-no-longer-uses", &b_args),
            undo_label: i18n.get("spelling-undo").into_owned(),
        });
        cx.emit(GrammarUiEvent::ToastChanged);
        cx.notify();
    }

    pub fn undo_ignore_rule(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(toast) = self.toast.take() else {
            return false;
        };
        self.set_group(toast.group_index, true, cx);
        cx.emit(GrammarUiEvent::ToastChanged);
        cx.notify();
        true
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

    fn bump_generation(&mut self, cx: &mut Context<Self>) {
        self.config_generation = self.config_generation.wrapping_add(1);
        self.editor_cache.clear();
        let cfg = self.current_config(cx);
        if self.dialect.is_on() {
            self.backend.configure(&cfg);
        } else {
            self.backend.stop();
            self.editor_marks = [Vec::new(), Vec::new()];
            self.sync_problems(cx);
        }
        cx.emit(GrammarUiEvent::MarksChanged);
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
        if !touches_grammar {
            return;
        }
        let (new_dialect, new_groups) = read_grammar_settings(settings.read(cx), self.window);
        let dialect_changed = new_dialect != self.dialect;
        let groups_changed = new_groups != self.groups_on;
        if !dialect_changed && !groups_changed {
            return;
        }
        self.dialect = new_dialect;
        self.groups_on = new_groups;
        self.config_generation = self.config_generation.wrapping_add(1);
        self.editor_cache.clear();

        if !self.dialect.is_on() {
            self.backend.stop();
            self.editor_marks = [Vec::new(), Vec::new()];
            self.walk = None;
            self.sync_problems(cx);
            cx.emit(GrammarUiEvent::MarksChanged);
            cx.emit(GrammarUiEvent::WalkChanged);
            cx.notify();
            return;
        }

        let cfg = self.current_config(cx);
        self.backend.configure(&cfg);

        if let Some(walk) = self.walk.as_mut() {
            if dialect_changed {
                walk.cursor = 0;
                walk.checked = 0;
                walk.findings.clear();
                walk.current = 0;
                walk.total_found = 0;
                walk.done = false;
                walk.cancelled = false;
                walk.problem.clear();
            } else if groups_changed {
                walk.findings.retain(|f| self.groups_on[f.group_index]);
                if walk.current >= walk.findings.len() {
                    walk.current = 0;
                }
            }
            cx.emit(GrammarUiEvent::WalkChanged);
        }

        cx.emit(GrammarUiEvent::MarksChanged);
        cx.notify();
    }

    /// Adds `word` to either the project dictionary (`.hikari/dictionary.txt`) or user dictionary (`grammarDir/dictionary.txt`) and updates `SpellingServiceEntity`.
    pub fn add_word(&mut self, word: &str, project_scope: bool, cx: &mut Context<Self>) -> bool {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return false;
        }
        let target = if project_scope {
            let Some(path) = self.project_dictionary_path() else {
                return false;
            };
            path
        } else {
            self.user_dictionary_path()
        };
        if let Some(parent) = target.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return false;
        }
        if !append_to_word_list(&target, trimmed) {
            return false;
        }
        if let Some(spelling) = self.spelling.clone() {
            let tier = if project_scope {
                WordTier::Project
            } else {
                WordTier::Mine
            };
            spelling.update(cx, |s, cx| {
                let _ = s.add_word(trimmed, tier, cx);
            });
        }
        self.bump_generation(cx);
        if let Some(walk) = self.walk.as_mut() {
            let needle = trimmed.to_lowercase();
            walk.findings
                .retain(|f| !(f.word && f.text.to_lowercase() == needle));
            if walk.current >= walk.findings.len() {
                walk.current = walk.findings.len();
            }
            cx.emit(GrammarUiEvent::WalkChanged);
        }
        true
    }

    /// Checks one editor field (`role`), skipping outsized lines (> 4096 UTF-16) and deduplicating against spellchecker marks.
    pub fn check_editor(
        &mut self,
        role: EditorRole,
        ctx: &EditorSpellContext,
        translation_mode: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> u64 {
        let idx = role as usize;
        self.editor_check_seq[idx] = self.editor_check_seq[idx].wrapping_add(1);
        let seq = self.editor_check_seq[idx];

        let target_role = if translation_mode {
            EditorRole::Translation
        } else {
            EditorRole::Text
        };
        if !self.dialect.is_on() || role != target_role || ctx.is_comment {
            self.editor_marks[idx].clear();
            self.sync_problems(cx);
            cx.emit(GrammarUiEvent::MarksChanged);
            cx.notify();
            return seq;
        }
        if ctx.raw_text.encode_utf16().count() > GRAMMAR_MAX_LINE_UTF16 {
            self.editor_marks[idx].clear();
            self.sync_problems(cx);
            cx.emit(GrammarUiEvent::MarksChanged);
            cx.notify();
            return seq;
        }

        let cache_key = (
            ctx.format as u8,
            ctx.raw_text.clone(),
            self.config_generation,
        );
        if let Some(cached) = self.editor_cache.get(&cache_key).cloned() {
            self.editor_marks[idx] = remap_for_display(cached, ctx);
            self.sync_problems(cx);
            cx.emit(GrammarUiEvent::MarksChanged);
            cx.notify();
            return seq;
        }

        let checked = checked_text(&ctx.raw_text, ctx.format);
        if checked.text.trim().is_empty() {
            self.editor_marks[idx].clear();
            self.sync_problems(cx);
            cx.emit(GrammarUiEvent::MarksChanged);
            cx.notify();
            return seq;
        }

        let cfg = self.current_config(cx);
        let raw_findings = match self.backend.check_plain_text(&checked.text, &cfg) {
            Ok(list) => list,
            Err(err) => {
                cx.emit(GrammarUiEvent::HelperStopped(err));
                self.editor_marks[idx].clear();
                self.sync_problems(cx);
                cx.notify();
                return seq;
            }
        };

        let spell_ranges = self.active_spell_ranges(&ctx.raw_text, ctx.format, cx);
        let added_words = self.known_grammar_words(&cfg);
        let mapped = map_findings(
            &ctx.raw_text,
            &checked,
            raw_findings,
            &self.groups_on,
            &spell_ranges,
            &added_words,
            i18n,
            None,
            0,
        );
        if self.editor_cache.len() >= MAX_CACHED_EDITOR_RESULTS {
            self.editor_cache.clear();
        }
        self.editor_cache.insert(cache_key, mapped.clone());
        self.editor_marks[idx] = remap_for_display(mapped, ctx);
        self.sync_problems(cx);
        cx.emit(GrammarUiEvent::MarksChanged);
        cx.notify();
        seq
    }

    /// Applies a deferred completion only if its `seq` is still the latest check for `role`.
    pub fn apply_deferred_editor_result(
        &mut self,
        role: EditorRole,
        seq: u64,
        ctx: &EditorSpellContext,
        findings: Vec<GrammarFindingView>,
        cx: &mut Context<Self>,
    ) -> bool {
        let idx = role as usize;
        if seq != self.editor_check_seq[idx] {
            return false;
        }
        self.editor_marks[idx] = remap_for_display(findings, ctx);
        self.sync_problems(cx);
        cx.emit(GrammarUiEvent::MarksChanged);
        cx.notify();
        true
    }

    pub fn editor_marks(&self, role: EditorRole) -> &[GrammarFindingView] {
        &self.editor_marks[role as usize]
    }

    pub fn editor_mark_ranges_utf16(&self, role: EditorRole) -> Vec<Range<usize>> {
        self.editor_marks[role as usize]
            .iter()
            .map(|f| f.shown_range_utf16.clone())
            .collect()
    }

    pub fn editor_grammar_at(
        &self,
        role: EditorRole,
        shown_pos_utf16: usize,
    ) -> Option<&GrammarFindingView> {
        self.editor_marks[role as usize].iter().find(|f| {
            shown_pos_utf16 >= f.shown_range_utf16.start
                && shown_pos_utf16 <= f.shown_range_utf16.end
        })
    }

    /// Builds the right-click context menu model for a grammar finding at `shown_pos_utf16`.
    pub fn editor_menu_at(
        &self,
        role: EditorRole,
        shown_pos_utf16: usize,
        i18n: &I18n,
    ) -> Option<EditorCheckMenuSpec> {
        let finding = self.editor_grammar_at(role, shown_pos_utf16)?;
        let mut detail_args = FluentArgs::new();
        detail_args.set("arg1", finding.group_name.clone());
        let ignore_detail = i18n.format("spelling-turns-off", &detail_args);
        let add_actions = if finding.word {
            self.add_word_actions(&finding.text, i18n)
        } else {
            Vec::new()
        };
        Some(EditorCheckMenuSpec {
            word: finding.text.clone(),
            shown_range_utf16: finding.shown_range_utf16.clone(),
            raw_range_bytes: finding.raw_range_bytes.clone(),
            suggestions: finding.suggestions.clone(),
            add_actions,
            is_grammar: true,
            grammar_message: Some(finding.message.clone()),
            grammar_rule: Some(finding.rule.clone()),
            grammar_group_index: Some(finding.group_index),
            grammar_group_name: Some(finding.group_name.clone()),
            ignore_rule_detail: Some(ignore_detail),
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

    pub fn replace_editor_grammar(
        &mut self,
        session: &mut DocumentSession,
        role: EditorRole,
        shown_pos_utf16: usize,
        replacement: &str,
    ) -> Result<bool, CommandRefusal> {
        let Some(finding) = self.editor_grammar_at(role, shown_pos_utf16).cloned() else {
            return Ok(false);
        };
        let Some(line_id) = session.selection().active else {
            return Ok(false);
        };
        let translation = role == EditorRole::Translation;
        let raw = session
            .document()
            .line(line_id)
            .map(|l| {
                if translation {
                    String::from_utf8_lossy(&l.translation).into_owned()
                } else {
                    String::from_utf8_lossy(&l.text).into_owned()
                }
            })
            .unwrap_or_default();
        replace_grammar(
            session,
            line_id,
            translation,
            &raw,
            finding.checked_range_utf16.start,
            finding.checked_range_utf16.end,
            replacement,
        )
        .map(|_| true)
    }

    /// Starts a non-blocking chunked grammar walk over `session`.
    pub fn start_walk(
        &mut self,
        doc_id: u64,
        session: &mut DocumentSession,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> GrammarWalkViewState {
        if !self.dialect.is_on() {
            self.walk = None;
            return GrammarWalkViewState {
                active: false,
                on: false,
                ..GrammarWalkViewState::default()
            };
        }
        let doc = session.document();
        let format = doc.parts().format;
        let translation = spells_translation(doc);
        let mut queue = Vec::new();
        for (row, line) in doc.lines().enumerate() {
            let raw = if translation {
                String::from_utf8_lossy(&line.translation).into_owned()
            } else {
                String::from_utf8_lossy(&line.text).into_owned()
            };
            queue.push((line.id, row + 1, line.comment, raw));
        }
        let total = queue.len();
        self.walk = Some(ActiveGrammarWalk {
            doc_id,
            format,
            translation,
            queue,
            cursor: 0,
            checked: 0,
            total,
            findings: Vec::new(),
            current: 0,
            total_found: 0,
            done: total == 0,
            cancelled: false,
            problem: String::new(),
            ignored_group: None,
            ignored_group_name: String::new(),
        });
        cx.emit(GrammarUiEvent::WalkChanged);
        cx.notify();
        self.walk_state(doc_id, i18n)
    }

    /// Advances the background grammar walk by one bounded chunk (`WALK_CHUNK_LINES`).
    pub fn step_walk(
        &mut self,
        active_doc_id: u64,
        session: &mut DocumentSession,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> GrammarWalkViewState {
        let Some(doc_id) = self.walk.as_ref().map(|w| w.doc_id) else {
            return self.walk_state(active_doc_id, i18n);
        };
        if doc_id != active_doc_id {
            if let Some(walk) = self.walk.as_mut() {
                walk.cancelled = true;
                walk.done = false;
                walk.findings.clear();
                walk.problem = i18n.get("spelling-another-file-is-open-in").into_owned();
            }
            cx.emit(GrammarUiEvent::WalkChanged);
            cx.notify();
            return self.walk_state(doc_id, i18n);
        }
        let cfg = self.current_config(cx);
        let added_words = self.known_grammar_words(&cfg);
        let Some(mut walk) = self.walk.take() else {
            return self.walk_state(active_doc_id, i18n);
        };
        if walk.cancelled || walk.done {
            self.walk = Some(walk);
            return self.walk_state(doc_id, i18n);
        }

        let end = (walk.cursor + WALK_CHUNK_LINES).min(walk.queue.len());
        let had_finding_before = !walk.findings.is_empty();
        for idx in walk.cursor..end {
            let (line_id, line_number, is_comment, ref raw) = walk.queue[idx];
            walk.checked += 1;
            if is_comment || raw.encode_utf16().count() > GRAMMAR_MAX_LINE_UTF16 {
                continue;
            }
            let checked = checked_text(raw, walk.format);
            if checked.text.trim().is_empty() {
                continue;
            }
            let raw_findings = match self.backend.check_plain_text(&checked.text, &cfg) {
                Ok(list) => list,
                Err(err) => {
                    walk.cancelled = true;
                    walk.problem = err;
                    break;
                }
            };
            let spell_ranges = self.active_spell_ranges(raw, walk.format, cx);
            let mapped = map_findings(
                raw,
                &checked,
                raw_findings,
                &self.groups_on,
                &spell_ranges,
                &added_words,
                i18n,
                Some(line_id),
                line_number,
            );
            for item in mapped {
                walk.total_found += 1;
                walk.findings.push(WalkFinding {
                    line_id,
                    line_number,
                    rule: item.rule,
                    group_index: item.group_index,
                    message: item.message,
                    text: item.text,
                    suggestions: item.suggestions,
                    word: item.word,
                    checked_range_utf16: item.checked_range_utf16,
                });
            }
        }
        walk.cursor = end;
        if walk.cursor >= walk.queue.len() && !walk.cancelled {
            walk.done = true;
        }
        if !had_finding_before && !walk.findings.is_empty() {
            select_walk_line_if_safe(session, walk.findings[walk.current].line_id);
        }
        self.walk = Some(walk);
        cx.emit(GrammarUiEvent::WalkChanged);
        cx.notify();
        self.walk_state(doc_id, i18n)
    }

    pub fn notify_active_document_changed(
        &mut self,
        new_doc_id: u64,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) {
        if let Some(walk) = self.walk.as_mut()
            && walk.doc_id != new_doc_id
            && !walk.cancelled
            && !walk.done
        {
            walk.cancelled = true;
            walk.findings.clear();
            walk.problem = i18n.get("spelling-another-file-is-open-in").into_owned();
            cx.emit(GrammarUiEvent::WalkChanged);
            cx.notify();
        }
    }

    pub fn cancel_walk(&mut self, i18n: &I18n, cx: &mut Context<Self>) -> GrammarWalkViewState {
        let doc_id = if let Some(walk) = self.walk.as_mut() {
            walk.cancelled = true;
            walk.done = false;
            walk.doc_id
        } else {
            return GrammarWalkViewState::default();
        };
        cx.emit(GrammarUiEvent::WalkChanged);
        cx.notify();
        self.walk_state(doc_id, i18n)
    }

    pub fn clear_walk(&mut self, cx: &mut Context<Self>) {
        if self.walk.take().is_some() {
            cx.emit(GrammarUiEvent::WalkChanged);
            cx.notify();
        }
    }

    pub fn walk_ignore(
        &mut self,
        session: &mut DocumentSession,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> GrammarWalkViewState {
        let Some(doc_id) = self.walk.as_ref().map(|w| w.doc_id) else {
            return GrammarWalkViewState::default();
        };
        if let Some(walk) = self.walk.as_mut() {
            if walk.current < walk.findings.len() {
                walk.current += 1;
            }
            advance_past_deleted(walk, session);
            if let Some(next) = walk.findings.get(walk.current) {
                select_walk_line_if_safe(session, next.line_id);
            }
        }
        cx.emit(GrammarUiEvent::WalkChanged);
        cx.notify();
        self.walk_state(doc_id, i18n)
    }

    pub fn walk_replace(
        &mut self,
        session: &mut DocumentSession,
        replacement: &str,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> Result<GrammarWalkViewState, CommandRefusal> {
        let Some(doc_id) = self.walk.as_ref().map(|w| w.doc_id) else {
            return Ok(GrammarWalkViewState::default());
        };
        let target = self.walk.as_ref().and_then(|w| {
            w.findings
                .get(w.current)
                .cloned()
                .map(|f| (w.translation, f))
        });
        let Some((translation, finding)) = target else {
            return Ok(self.walk_state(doc_id, i18n));
        };
        let raw = session
            .document()
            .line(finding.line_id)
            .map(|l| {
                if translation {
                    String::from_utf8_lossy(&l.translation).into_owned()
                } else {
                    String::from_utf8_lossy(&l.text).into_owned()
                }
            })
            .unwrap_or_default();
        let _ = replace_grammar(
            session,
            finding.line_id,
            translation,
            &raw,
            finding.checked_range_utf16.start,
            finding.checked_range_utf16.end,
            replacement,
        )?;
        if let Some(walk) = self.walk.as_mut() {
            let line_id = finding.line_id;
            walk.findings.retain(|f| f.line_id != line_id);
            advance_past_deleted(walk, session);
            if let Some(next) = walk.findings.get(walk.current) {
                select_walk_line_if_safe(session, next.line_id);
            }
        }
        cx.emit(GrammarUiEvent::WalkChanged);
        cx.notify();
        Ok(self.walk_state(doc_id, i18n))
    }

    pub fn walk_ignore_rule(
        &mut self,
        session: &mut DocumentSession,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> GrammarWalkViewState {
        let Some((doc_id, group_index)) = self
            .walk
            .as_ref()
            .and_then(|w| w.findings.get(w.current).map(|f| (w.doc_id, f.group_index)))
        else {
            return GrammarWalkViewState::default();
        };
        let group_name = grammar_groups_metadata(&self.groups_on, i18n)[group_index]
            .title
            .clone();
        self.ignore_rule_group(group_index, i18n, cx);
        if let Some(walk) = self.walk.as_mut() {
            walk.ignored_group = Some(group_index);
            walk.ignored_group_name = group_name;
            walk.findings.retain(|f| f.group_index != group_index);
            advance_past_deleted(walk, session);
            if let Some(next) = walk.findings.get(walk.current) {
                select_walk_line_if_safe(session, next.line_id);
            }
        }
        cx.emit(GrammarUiEvent::WalkChanged);
        cx.notify();
        self.walk_state(doc_id, i18n)
    }

    pub fn walk_add_word(
        &mut self,
        session: &mut DocumentSession,
        project_scope: bool,
        i18n: &I18n,
        cx: &mut Context<Self>,
    ) -> GrammarWalkViewState {
        let Some((doc_id, word)) = self.walk.as_ref().and_then(|w| {
            w.findings
                .get(w.current)
                .map(|f| (w.doc_id, f.text.clone()))
        }) else {
            return GrammarWalkViewState::default();
        };
        let _ = self.add_word(&word, project_scope, cx);
        if let Some(walk) = self.walk.as_mut() {
            advance_past_deleted(walk, session);
            if let Some(next) = walk.findings.get(walk.current) {
                select_walk_line_if_safe(session, next.line_id);
            }
        }
        cx.emit(GrammarUiEvent::WalkChanged);
        cx.notify();
        self.walk_state(doc_id, i18n)
    }

    pub fn walk_state(&self, doc_id: u64, i18n: &I18n) -> GrammarWalkViewState {
        let Some(walk) = self.walk.as_ref().filter(|w| w.doc_id == doc_id) else {
            return GrammarWalkViewState {
                active: false,
                on: self.dialect.is_on(),
                ..GrammarWalkViewState::default()
            };
        };
        let walking = !walk.done && !walk.cancelled;
        let current = walk.findings.get(walk.current);
        let groups = grammar_groups_metadata(&self.groups_on, i18n);
        let (found, line, text, message, rule, group_index, group_name, suggestions, word) =
            if let Some(f) = current {
                let gname = groups
                    .get(f.group_index)
                    .map(|g| g.title.clone())
                    .unwrap_or_default();
                (
                    true,
                    f.line_number,
                    f.text.clone(),
                    f.message.clone(),
                    f.rule.clone(),
                    Some(f.group_index),
                    gname,
                    f.suggestions.clone(),
                    f.word,
                )
            } else {
                (
                    false,
                    0,
                    String::new(),
                    String::new(),
                    String::new(),
                    None,
                    String::new(),
                    Vec::new(),
                    false,
                )
            };
        GrammarWalkViewState {
            active: true,
            on: self.dialect.is_on(),
            walking,
            done: walk.done,
            cancelled: walk.cancelled,
            found,
            total: walk.total,
            checked: walk.checked,
            count: walk.total_found,
            index: if found { walk.current + 1 } else { 0 },
            line,
            text,
            message,
            rule,
            group_index,
            group_name,
            suggestions,
            word,
            problem: walk.problem.clone(),
            ignored_group: walk.ignored_group,
            ignored_group_name: walk.ignored_group_name.clone(),
        }
    }

    fn active_spell_ranges(
        &self,
        raw_text: &str,
        format: SubtitleFormat,
        cx: &gpui::App,
    ) -> Vec<Range<usize>> {
        let Some(spelling) = &self.spelling else {
            return Vec::new();
        };
        let s = spelling.read(cx);
        if !s.spelling_on() || !s.has_backend() || !s.ready() {
            return Vec::new();
        }
        s.raw_marks(raw_text, format)
            .into_iter()
            .map(|m| m.range)
            .collect()
    }

    fn known_grammar_words(&self, cfg: &GrammarConfig) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        for w in read_word_list(&cfg.user_dictionary) {
            set.insert(w.to_lowercase());
        }
        if let Some(proj) = &cfg.project_dictionary {
            for w in read_word_list(proj) {
                set.insert(w.to_lowercase());
            }
        }
        set
    }

    fn sync_problems(&self, cx: &mut Context<Self>) {
        let Some(problems) = self.problems.clone() else {
            return;
        };
        let mut markers = Vec::new();
        for (role_idx, list) in self.editor_marks.iter().enumerate() {
            let field = if role_idx == EditorRole::Translation as usize {
                EditorField::Translation
            } else {
                EditorField::Text
            };
            for f in list {
                let Some(line) = f.line_id else {
                    continue;
                };
                markers.push(ProblemMarker {
                    line,
                    field,
                    byte_range: Some(f.raw_range_bytes.clone()),
                    severity: ProblemSeverity::Info,
                    code: Cow::Owned(f.rule.clone()),
                    message_ftl: Cow::Borrowed("spelling-grammar-check"),
                    fallback_text: f.message.clone(),
                    fixes: Vec::new(),
                });
            }
        }
        problems.update(cx, |p, cx| {
            p.replace_source(GRAMMAR_PROBLEMS_SOURCE, markers, 0, cx);
        });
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

fn select_walk_line_if_safe(session: &mut DocumentSession, line_id: LineId) {
    if session.draft_problem().is_some() {
        return;
    }
    if session.document().line(line_id).is_none() {
        return;
    }
    if session.navigate_to(line_id) {
        session.set_selection(Selection::single(line_id));
    }
}

fn advance_past_deleted(walk: &mut ActiveGrammarWalk, session: &DocumentSession) {
    while let Some(finding) = walk.findings.get(walk.current) {
        if session.document().line(finding.line_id).is_some() {
            break;
        }
        walk.findings.remove(walk.current);
    }
}

fn is_spelling_rule(rule: &str) -> bool {
    rule.eq_ignore_ascii_case("SpellCheck") || rule.eq_ignore_ascii_case("Spelling")
}

#[allow(clippy::too_many_arguments)]
fn map_findings(
    raw_text: &str,
    checked: &hikari_grammar::CheckedText,
    raw_findings: Vec<GrammarFinding>,
    groups_on: &[bool; 15],
    spell_ranges: &[Range<usize>],
    added_words: &BTreeSet<String>,
    i18n: &I18n,
    line_id: Option<LineId>,
    line_number: usize,
) -> Vec<GrammarFindingView> {
    let groups = grammar_groups_metadata(groups_on, i18n);
    let mut out = Vec::new();
    for f in raw_findings {
        let group_index = group_of_rule(&f.rule).unwrap_or(14);
        if !groups_on[group_index] {
            continue;
        }
        let Some(raw_bytes) = raw_range(checked, f.start, f.end) else {
            continue;
        };
        let snippet = raw_text
            .get(raw_bytes.clone())
            .unwrap_or_default()
            .to_owned();
        let is_word = f.word || is_spelling_rule(&f.rule);
        if is_word {
            if added_words.contains(&snippet.to_lowercase()) {
                continue;
            }
            let covered_by_spell = spell_ranges
                .iter()
                .any(|sr| sr.start < raw_bytes.end && raw_bytes.start < sr.end);
            if covered_by_spell {
                continue;
            }
        }
        let raw_s = byte_to_utf16(raw_text, raw_bytes.start);
        let raw_e = byte_to_utf16(raw_text, raw_bytes.end);
        let group_name = groups
            .get(group_index)
            .map(|g| g.title.clone())
            .unwrap_or_default();
        out.push(GrammarFindingView {
            line_id,
            line_number,
            rule: f.rule,
            group_index,
            group_name,
            message: plain_message(&f.message),
            text: snippet,
            suggestions: f.suggestions,
            word: is_word,
            checked_range_utf16: f.start..f.end,
            raw_range_bytes: raw_bytes,
            shown_range_utf16: raw_s..raw_e,
        });
    }
    out
}

fn remap_for_display(
    mut findings: Vec<GrammarFindingView>,
    ctx: &EditorSpellContext,
) -> Vec<GrammarFindingView> {
    if ctx.show_tags || ctx.format != SubtitleFormat::Ass {
        return findings;
    }
    let proj = project(&ctx.raw_text);
    let shown_len = proj.text.encode_utf16().count();
    for f in &mut findings {
        let s = display_offset(&proj, f.raw_range_bytes.start).min(shown_len);
        let e = display_offset(&proj, f.raw_range_bytes.end).min(shown_len);
        f.shown_range_utf16 = s..e;
    }
    findings.retain(|f| f.shown_range_utf16.start < f.shown_range_utf16.end);
    findings
}
