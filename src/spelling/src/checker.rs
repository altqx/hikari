use crate::scan::{SpellMarks, SpellScratch, check_text_and_brackets_into, legacy_is_number};
use crate::scripts::{Script, Scripts, scripts_of_dictionary, word_scripts};
use crate::segment::SpellingText;
use crate::user_dict::{
    append_to_project_words, append_user_word, available_dictionaries_in_folders,
    read_user_dictionary, read_word_list, remove_user_words, user_dictionary_entries,
    user_dictionary_words, write_user_dictionary,
};
use hashbrown::HashMap;
use hikari_subtitle::SubtitleFormat;
use hikari_task_pool::TaskPool;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Low-level spell-checking engine implemented by L1 `hikari-hunspell` or test fakes.
pub trait SpellingBackend: Send {
    /// Returns `true` when `word` is accepted; words unrepresentable in the dictionary encoding return `false`.
    fn spell(&mut self, word: &str) -> bool;
    /// Returns ranked spelling suggestions for `word`.
    fn suggest(&mut self, word: &str) -> Vec<String>;
    /// Adds `word` to the runtime dictionary.
    fn add(&mut self, word: &str);
    /// Removes `word` from the runtime dictionary; returns `true` if removed.
    fn remove(&mut self, word: &str) -> bool;
}

/// Loader constructing a [`SpellingBackend`] for an `.aff`/`.dic` pair, returning `None` on failure.
pub type SpellingBackendLoader =
    Arc<dyn Fn(&Path, &Path) -> Option<Box<dyn SpellingBackend>> + Send + Sync>;

/// Callback invoked whenever spell-checking state changes (dictionary loaded, toggled, or word list edited).
pub type InvalidationHandler = Arc<dyn Fn(u64) + Send + Sync>;

/// A dictionary contributed by a plugin, searched after configured folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDictionary {
    pub plugin_id: String,
    pub plugin_name: String,
    pub label: String,
    pub language: String,
    pub aff: PathBuf,
    pub dic: PathBuf,
}

/// Storage tier for added spelling words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WordTier {
    #[default]
    Mine,
    Project,
}

/// Result of initializing a primary dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellStatus {
    Ready,
    NoDictionary,
    LoadFailed,
}

/// Whether a non-blocking spell check completed with all needed script dictionaries loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellCheckStatus {
    Ready,
    Pending,
}

type PendingSlot = Arc<(Mutex<Option<Option<Box<dyn SpellingBackend>>>>, Condvar)>;

struct PendingLoad {
    slot: PendingSlot,
    generation: u64,
}

struct DictionaryEntry {
    symbol: String,
    aff: PathBuf,
    dic: PathBuf,
    scripts: Scripts,
    backend: Option<Box<dyn SpellingBackend>>,
    loaded: bool,
    pending: Option<PendingLoad>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoadState {
    Ready,
    Loading,
    Missing,
}

fn load_with_user_words(
    loader: Option<&SpellingBackendLoader>,
    aff: &Path,
    dic: &Path,
    user_dictionary: &Path,
    project_words: &Path,
) -> Option<Box<dyn SpellingBackend>> {
    let mut backend = loader?(aff, dic)?;
    if let Some(content) = read_user_dictionary(user_dictionary) {
        for word in user_dictionary_words(&content) {
            backend.add(&word);
        }
    }
    if !project_words.as_os_str().is_empty() {
        for word in read_word_list(project_words) {
            backend.add(&word);
        }
    }
    Some(backend)
}

/// Multi-script spell checker with lazy background dictionary loading, bounded word caching,
/// user/project word lists, and immediate toggle invalidation (#1793).
pub struct SpellChecker {
    folders: Vec<PathBuf>,
    loader: Option<SpellingBackendLoader>,
    plugin_dictionaries: Vec<PluginDictionary>,
    project_words: PathBuf,
    dictionaries: Vec<DictionaryEntry>,
    results: HashMap<String, bool>,
    user_generation: u64,
    enabled: bool,
    configured_language: String,
    generation: Arc<AtomicU64>,
    on_invalidated: Option<InvalidationHandler>,
    on_loaded: Option<Arc<dyn Fn() + Send + Sync>>,
    task_pool: Option<Arc<TaskPool>>,
}

impl SpellChecker {
    /// Creates a checker searching `folders` in order; the first folder holds `UserDic.udic`.
    pub fn new(folders: Vec<PathBuf>, loader: Option<SpellingBackendLoader>) -> Self {
        let folders = if folders.is_empty() {
            vec![PathBuf::new()]
        } else {
            folders
        };
        Self {
            folders,
            loader,
            plugin_dictionaries: Vec::new(),
            project_words: PathBuf::new(),
            dictionaries: Vec::new(),
            results: HashMap::new(),
            user_generation: 0,
            enabled: true,
            configured_language: String::new(),
            generation: Arc::new(AtomicU64::new(1)),
            on_invalidated: None,
            on_loaded: None,
            task_pool: None,
        }
    }

    /// Creates a checker backed by a single dictionary folder.
    pub fn from_folder(folder: PathBuf, loader: Option<SpellingBackendLoader>) -> Self {
        Self::new(vec![folder], loader)
    }

    /// Supplies a shared [`TaskPool`] for background dictionary loads.
    pub fn with_task_pool(mut self, pool: Arc<TaskPool>) -> Self {
        self.task_pool = Some(pool);
        self
    }

    /// Registers a callback invoked on the worker thread after each background dictionary loads.
    pub fn set_loaded_handler(&mut self, handler: impl Fn() + Send + Sync + 'static) {
        self.on_loaded = Some(Arc::new(handler));
    }

    /// Registers a callback invoked with the new monotonic generation whenever marks are invalidated.
    pub fn set_invalidated_handler(&mut self, handler: impl Fn(u64) + Send + Sync + 'static) {
        self.on_invalidated = Some(Arc::new(handler));
    }

    /// Sets plugin-provided dictionaries searched after configured folders; read by [`Self::initialize`].
    pub fn set_plugin_dictionaries(&mut self, dictionaries: Vec<PluginDictionary>) {
        self.plugin_dictionaries = dictionaries;
    }

    /// Sets the project word list path (`.hikari/dictionary.txt`); empty path disables it.
    pub fn set_project_words(&mut self, file: PathBuf) {
        self.project_words = file;
    }

    pub fn project_words(&self) -> &Path {
        &self.project_words
    }

    pub fn folder(&self) -> &Path {
        &self.folders[0]
    }

    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    pub fn user_dictionary(&self) -> PathBuf {
        self.folders[0].join("UserDic.udic")
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn configured_language(&self) -> &str {
        &self.configured_language
    }

    /// Symbol of the currently loaded primary dictionary, if any.
    pub fn active_language(&self) -> Option<&str> {
        self.dictionaries.first().map(|d| d.symbol.as_str())
    }

    /// True when the primary dictionary is loaded.
    pub fn ready(&self) -> bool {
        self.dictionaries
            .first()
            .is_some_and(|d| d.backend.is_some())
    }

    /// True when spell checking is enabled and the primary dictionary is loaded.
    pub fn is_active(&self) -> bool {
        self.enabled && self.ready()
    }

    /// Toggles spell checking on or off. Turning it on when no dictionary has been loaded yet
    /// immediately initializes the configured language and invalidates marks (#1793).
    pub fn set_enabled(&mut self, enabled: bool) -> Option<SpellStatus> {
        if self.enabled == enabled {
            return None;
        }
        self.enabled = enabled;
        if enabled {
            if !self.ready() {
                let lang = self.configured_language.clone();
                return Some(self.initialize(&lang));
            }
            self.bump_generation();
            Some(SpellStatus::Ready)
        } else {
            self.bump_generation();
            None
        }
    }

    /// Updates the configured dictionary language, re-initializing immediately when enabled.
    pub fn set_language(&mut self, language: impl Into<String>) -> Option<SpellStatus> {
        self.configured_language = language.into();
        if self.enabled {
            let lang = self.configured_language.clone();
            Some(self.initialize(&lang))
        } else {
            self.clear();
            None
        }
    }

    /// Lists all available dictionary symbols across configured folders and plugin dictionaries.
    pub fn available_languages(&self) -> Vec<String> {
        self.symbols()
    }

    /// Loads `language` (or `en_US` when empty) synchronously as the primary dictionary and
    /// registers other installed dictionaries for lazy per-script background loading.
    pub fn initialize(&mut self, language: &str) -> SpellStatus {
        self.configured_language = language.to_owned();
        self.clear_internal();
        let name = if language.is_empty() {
            "en_US"
        } else {
            language
        };
        let mut pairs = self.available_pairs();
        let Some(pos) = pairs.iter().position(|(sym, _, _)| sym == name) else {
            self.bump_generation();
            return SpellStatus::NoDictionary;
        };
        let (symbol, aff, dic) = pairs.remove(pos);
        let user = self.user_dictionary();
        let Some(backend) =
            load_with_user_words(self.loader.as_ref(), &aff, &dic, &user, &self.project_words)
        else {
            self.bump_generation();
            return SpellStatus::LoadFailed;
        };
        let scripts = scripts_of_dictionary(&symbol, &aff);
        self.dictionaries.reserve(1 + pairs.len());
        self.dictionaries.push(DictionaryEntry {
            symbol,
            aff,
            dic,
            scripts,
            backend: Some(backend),
            loaded: true,
            pending: None,
        });
        for (other_symbol, other_aff, other_dic) in pairs {
            let other_scripts = scripts_of_dictionary(&other_symbol, &other_aff);
            self.dictionaries.push(DictionaryEntry {
                symbol: other_symbol,
                aff: other_aff,
                dic: other_dic,
                scripts: other_scripts,
                backend: None,
                loaded: false,
                pending: None,
            });
        }
        self.bump_generation();
        SpellStatus::Ready
    }

    /// Unloads all dictionaries and clears the word cache.
    pub fn clear(&mut self) {
        self.clear_internal();
        self.bump_generation();
    }

    /// Checks a single word. Returns `true` when inactive, when a dictionary of the word's script
    /// accepts it, when one of its scripts has no installed dictionary, or while a matching
    /// dictionary is still loading with `wait == false`.
    pub fn check_word(&mut self, word: &str, wait: bool) -> bool {
        self.check_word_with_status(word, wait).0
    }

    /// Checks a single word and also reports whether a script dictionary is still loading.
    pub fn check_word_with_status(&mut self, word: &str, wait: bool) -> (bool, bool) {
        if !self.is_active() {
            return (true, false);
        }
        if let Some(&cached) = self.results.get(word) {
            return (cached, false);
        }
        let mut correct = false;
        let mut loading = false;
        if !word.is_empty() {
            let scripts = word_scripts(word);
            correct = scripts.is_empty();
            if !correct {
                for script in Script::ALL {
                    if !scripts.has(script) {
                        continue;
                    }
                    let mut script_loading = false;
                    let has_any = self.has_ready_dictionary_for(
                        Scripts::from_script(script),
                        wait,
                        &mut script_loading,
                    );
                    if !has_any && !script_loading {
                        correct = true;
                        break;
                    }
                }
            }
            if !correct {
                let mut idx = 0;
                while idx < self.dictionaries.len() {
                    if self.dictionaries[idx].scripts.intersects(scripts) {
                        match self.poll_index(idx, wait) {
                            LoadState::Ready => {
                                if self.dictionaries[idx]
                                    .backend
                                    .as_mut()
                                    .is_some_and(|b| b.spell(word))
                                {
                                    correct = true;
                                    break;
                                }
                            }
                            LoadState::Loading => loading = true,
                            LoadState::Missing => {}
                        }
                    }
                    idx += 1;
                }
            }
        }
        if !correct && loading {
            return (true, true);
        }
        if self.results.len() > 100_000 {
            self.results.clear();
        }
        self.results.insert(word.to_owned(), correct);
        (correct, loading)
    }

    /// Checks `text` for misspelled words and bracket errors, writing marks into `out` while
    /// reusing `scratch`.
    pub fn editor_marks_into(
        &mut self,
        text: &str,
        format: SubtitleFormat,
        spelling: &SpellingText,
        wait: bool,
        scratch: &mut SpellScratch,
        out: &mut SpellMarks,
    ) -> SpellCheckStatus {
        out.clear();
        if text.is_empty() {
            return SpellCheckStatus::Ready;
        }
        if !self.is_active() {
            check_text_and_brackets_into::<fn(&str) -> bool>(
                text,
                format,
                &spelling.segment,
                None,
                None,
                scratch,
                out,
            );
            return SpellCheckStatus::Ready;
        }
        let mut any_pending = false;
        check_text_and_brackets_into(
            text,
            format,
            &spelling.segment,
            Some(|word: &str| {
                let (ok, pending) = self.check_word_with_status(word, wait);
                any_pending |= pending;
                ok
            }),
            None,
            scratch,
            out,
        );
        if any_pending {
            SpellCheckStatus::Pending
        } else {
            SpellCheckStatus::Ready
        }
    }

    /// Computes deduplicated suggestions for `word`: primary dictionary first, then other matching
    /// script dictionaries ranked by how many `neighbours` they accept. Waits for matching loads.
    pub fn suggestions<S: AsRef<str>>(&mut self, word: &str, neighbours: &[S]) -> Vec<String> {
        if !self.is_active() {
            return Vec::new();
        }
        let scripts = word_scripts(word);
        let mut indices: Vec<usize> = if scripts.is_empty() {
            vec![0]
        } else {
            let mut found = Vec::new();
            for idx in 0..self.dictionaries.len() {
                if self.dictionaries[idx].scripts.intersects(scripts)
                    && self.poll_index(idx, true) == LoadState::Ready
                {
                    found.push(idx);
                }
            }
            found
        };

        let primary_first = indices.first() == Some(&0);
        let others_start = usize::from(primary_first);
        if indices.len().saturating_sub(others_start) > 1 {
            let mut scored: Vec<(usize, usize)> = indices[others_start..]
                .iter()
                .map(|&idx| {
                    let count = if let Some(backend) = self.dictionaries[idx].backend.as_mut() {
                        neighbours
                            .iter()
                            .filter(|n| n.as_ref() != word && backend.spell(n.as_ref()))
                            .count()
                    } else {
                        0
                    };
                    (count, idx)
                })
                .collect();
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
            for (slot, (_, idx)) in indices[others_start..].iter_mut().zip(scored) {
                *slot = idx;
            }
        }

        let mut out = Vec::new();
        for idx in indices {
            if let Some(backend) = self.dictionaries[idx].backend.as_mut() {
                for suggestion in backend.suggest(word) {
                    if !out.iter().any(|existing| existing == &suggestion) {
                        out.push(suggestion);
                    }
                }
            }
        }
        out
    }

    /// Adds `word` to `UserDic.udic` (`Mine`) or `.hikari/dictionary.txt` (`Project`).
    /// Requires a loaded dictionary and rejects empty or numeric words.
    pub fn add_word(&mut self, word: &str, tier: WordTier) -> bool {
        if !self.ready() {
            return false;
        }
        match tier {
            WordTier::Project => self.add_project_word(word),
            WordTier::Mine => self.add_user_word(word),
        }
    }

    /// Adds `word` to `UserDic.udic` and all loaded dictionaries; works even before initialization.
    pub fn add_user_word(&mut self, word: &str) -> bool {
        if word.is_empty() || legacy_is_number(word) {
            return false;
        }
        for dict in &mut self.dictionaries {
            if let Some(backend) = dict.backend.as_mut() {
                backend.add(word);
            }
        }
        self.user_generation += 1;
        self.results.clear();
        let user_path = self.user_dictionary();
        let existing = read_user_dictionary(&user_path);
        let text = append_user_word(existing.as_deref(), word);
        write_user_dictionary(&user_path, &text);
        self.bump_generation();
        true
    }

    /// Adds `word` to `.hikari/dictionary.txt` and all loaded dictionaries; works without a loaded dictionary.
    pub fn add_project_word(&mut self, word: &str) -> bool {
        if self.project_words.as_os_str().is_empty()
            || word.is_empty()
            || legacy_is_number(word)
            || !append_to_project_words(&self.project_words, word)
        {
            return false;
        }
        for dict in &mut self.dictionaries {
            if let Some(backend) = dict.backend.as_mut() {
                backend.add(word);
            }
        }
        self.user_generation += 1;
        self.results.clear();
        self.bump_generation();
        true
    }

    /// Removes `words` from `UserDic.udic` and all loaded dictionaries; returns `false` if none matched.
    pub fn remove_words<S: AsRef<str>>(&mut self, words: &[S]) -> bool {
        let user_path = self.user_dictionary();
        if words.is_empty() || !user_path.exists() {
            return false;
        }
        let Some(content) = read_user_dictionary(&user_path) else {
            return false;
        };
        let removed = remove_user_words(&content, words);
        if removed.removed.is_empty() {
            return false;
        }
        for dict in &mut self.dictionaries {
            if let Some(backend) = dict.backend.as_mut() {
                for word in &removed.removed {
                    backend.remove(word);
                }
            }
        }
        self.user_generation += 1;
        self.results.clear();
        write_user_dictionary(&user_path, &removed.content);
        self.bump_generation();
        true
    }

    /// Returns all entries currently listed in `UserDic.udic`.
    pub fn added_words(&self) -> Vec<String> {
        let user_path = self.user_dictionary();
        if !user_path.exists() {
            return Vec::new();
        }
        read_user_dictionary(&user_path)
            .map(|content| user_dictionary_entries(&content))
            .unwrap_or_default()
    }

    fn clear_internal(&mut self) {
        self.results.clear();
        self.dictionaries.clear();
    }

    fn bump_generation(&self) {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(handler) = &self.on_invalidated {
            handler(generation);
        }
    }

    fn symbols(&self) -> Vec<String> {
        let mut out = available_dictionaries_in_folders(&self.folders);
        for plugin in &self.plugin_dictionaries {
            if !out.iter().any(|s| s == &plugin.language) {
                out.push(plugin.language.clone());
            }
        }
        out
    }

    fn available_pairs(&self) -> Vec<(String, PathBuf, PathBuf)> {
        let mut out = Vec::new();
        let mut seen = hashbrown::HashSet::new();
        for folder in &self.folders {
            for symbol in crate::user_dict::available_dictionaries(folder) {
                if seen.insert(symbol.clone()) {
                    let aff = folder.join(format!("{symbol}.aff"));
                    let dic = folder.join(format!("{symbol}.dic"));
                    out.push((symbol, aff, dic));
                }
            }
        }
        for plugin in &self.plugin_dictionaries {
            if !seen.contains(&plugin.language) && plugin.aff.exists() && plugin.dic.exists() {
                seen.insert(plugin.language.clone());
                out.push((
                    plugin.language.clone(),
                    plugin.aff.clone(),
                    plugin.dic.clone(),
                ));
            }
        }
        out
    }

    fn ensure_pool(&mut self) -> Arc<TaskPool> {
        Arc::clone(
            self.task_pool
                .get_or_insert_with(|| Arc::new(TaskPool::new(1))),
        )
    }

    fn start_load(&mut self, index: usize) {
        let pool = self.ensure_pool();
        let slot: PendingSlot = Arc::new((Mutex::new(None), Condvar::new()));
        let slot_worker = Arc::clone(&slot);
        let loader = self.loader.clone();
        let aff = self.dictionaries[index].aff.clone();
        let dic = self.dictionaries[index].dic.clone();
        let user = self.user_dictionary();
        let project = self.project_words.clone();
        let generation = Arc::clone(&self.generation);
        let on_loaded = self.on_loaded.clone();
        let on_invalidated = self.on_invalidated.clone();

        self.dictionaries[index].pending = Some(PendingLoad {
            slot,
            generation: self.user_generation,
        });

        pool.submit(move || {
            let backend = load_with_user_words(loader.as_ref(), &aff, &dic, &user, &project);
            {
                let (lock, cv) = &*slot_worker;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                *guard = Some(backend);
                cv.notify_all();
            }
            let next_generation = generation.fetch_add(1, Ordering::AcqRel) + 1;
            if let Some(loaded) = on_loaded {
                loaded();
            }
            if let Some(invalidated) = on_invalidated {
                invalidated(next_generation);
            }
        });
    }

    fn poll_index(&mut self, index: usize, wait: bool) -> LoadState {
        while !self.dictionaries[index].loaded {
            if self.dictionaries[index].pending.is_none() {
                self.start_load(index);
            }
            let pending = self.dictionaries[index].pending.as_ref().unwrap();
            let slot = Arc::clone(&pending.slot);
            let pending_gen = pending.generation;

            let (lock, cv) = &*slot;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if guard.is_none() {
                if !wait {
                    return LoadState::Loading;
                }
                while guard.is_none() {
                    guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
            }
            let backend = guard.take().unwrap();
            drop(guard);
            self.dictionaries[index].pending = None;
            if pending_gen != self.user_generation {
                continue;
            }
            self.dictionaries[index].backend = backend;
            self.dictionaries[index].loaded = true;
        }
        if self.dictionaries[index].backend.is_some() {
            LoadState::Ready
        } else {
            LoadState::Missing
        }
    }

    fn has_ready_dictionary_for(
        &mut self,
        scripts: Scripts,
        wait: bool,
        loading: &mut bool,
    ) -> bool {
        let mut any_ready = false;
        for idx in 0..self.dictionaries.len() {
            if !self.dictionaries[idx].scripts.intersects(scripts) {
                continue;
            }
            match self.poll_index(idx, wait) {
                LoadState::Ready => any_ready = true,
                LoadState::Loading => *loading = true,
                LoadState::Missing => {}
            }
        }
        any_ready
    }
}

/// Convenience wrapper producing [`SpellMarks`] for an editor line.
pub fn editor_marks(
    text: &str,
    format: SubtitleFormat,
    checker: &mut SpellChecker,
    spelling: &SpellingText,
    wait: bool,
) -> SpellMarks {
    let mut scratch = SpellScratch::new();
    let mut marks = SpellMarks::default();
    checker.editor_marks_into(text, format, spelling, wait, &mut scratch, &mut marks);
    marks
}

/// Thread-safe shared wrapper around [`SpellChecker`] for UI services and off-UI-thread suggestions.
#[derive(Clone)]
pub struct SharedSpellChecker {
    inner: Arc<Mutex<SpellChecker>>,
    pool: Arc<TaskPool>,
    generation: Arc<AtomicU64>,
}

impl SharedSpellChecker {
    pub fn new(checker: SpellChecker, pool: Arc<TaskPool>) -> Self {
        let checker = checker.with_task_pool(Arc::clone(&pool));
        let generation = Arc::clone(&checker.generation);
        Self {
            inner: Arc::new(Mutex::new(checker)),
            pool,
            generation,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn with_lock<R>(&self, f: impl FnOnce(&mut SpellChecker) -> R) -> R {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }

    /// Computes spelling suggestions off the UI thread on the shared [`TaskPool`].
    pub fn suggest_async(
        &self,
        word: String,
        neighbours: Vec<String>,
        on_done: impl FnOnce(Vec<String>) + Send + 'static,
    ) {
        let inner = Arc::clone(&self.inner);
        self.pool.submit(move || {
            let suggestions = {
                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.suggestions(&word, &neighbours)
            };
            on_done(suggestions);
        });
    }
}
