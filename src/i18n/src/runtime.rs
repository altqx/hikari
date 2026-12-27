use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::fs;
use std::hash::{BuildHasherDefault, Hasher};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use fluent_bundle::types::FluentNumberType;
use fluent_bundle::{FluentArgs, FluentBundle, FluentResource, FluentValue};
use fluent_syntax::ast::{
    Entry, Expression, InlineExpression, Pattern, PatternElement, VariantKey,
};
use unic_langid::LanguageIdentifier;

use crate::pseudo::{Pseudo, apply_pseudo, apply_pseudo_into};
use crate::verify::list_ftl_files;

include!(concat!(env!("OUT_DIR"), "/bundled_locales.rs"));

/// Fluent message ID that controls whether the UI mirrors right-to-left (`"RTL"` vs `"LTR"`).
pub const LAYOUT_DIRECTION_ID: &str = "main-window-layout-direction";

const GETTEXT_FILE: &str = "automation-gettext.ftl";

/// Failure while loading a directory-backed localisation catalog.
#[derive(Debug)]
pub enum LoadError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    InvalidLocale {
        locale: String,
        message: String,
    },
    Parse {
        locale: String,
        file: String,
        message: String,
    },
    MissingEnglish(PathBuf),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::InvalidLocale { locale, message } => {
                write!(f, "invalid locale `{locale}`: {message}")
            }
            Self::Parse {
                locale,
                file,
                message,
            } => write!(f, "{locale}/{file}: {message}"),
            Self::MissingEnglish(dir) => {
                write!(f, "missing `en` locale directory under {}", dir.display())
            }
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

enum CatalogSource {
    Bundled,
    Directory(PathBuf),
}

type DeterministicMap<K, V> = HashMap<K, V, BuildHasherDefault<Fnv1aHasher>>;

struct Fnv1aHasher(u64);

impl Default for Fnv1aHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv1aHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CardinalRule {
    OneOther,
    Portuguese,
    Polish,
    Russian,
    OtherOnly,
}

impl CardinalRule {
    fn for_locale(tag: &str) -> Option<Self> {
        let lang = language_part(tag);
        if lang.eq_ignore_ascii_case("en") || lang.eq_ignore_ascii_case("ta") {
            Some(Self::OneOther)
        } else if lang.eq_ignore_ascii_case("pt") {
            let is_european = tag
                .split(['_', '-'])
                .skip(1)
                .any(|sub| sub.eq_ignore_ascii_case("pt"));
            Some(if is_european {
                Self::OneOther
            } else {
                Self::Portuguese
            })
        } else if lang.eq_ignore_ascii_case("pl") {
            Some(Self::Polish)
        } else if lang.eq_ignore_ascii_case("ru") {
            Some(Self::Russian)
        } else if lang.eq_ignore_ascii_case("ko")
            || lang.eq_ignore_ascii_case("th")
            || lang.eq_ignore_ascii_case("zh")
            || lang.eq_ignore_ascii_case("id")
            || lang.eq_ignore_ascii_case("vi")
            || lang.eq_ignore_ascii_case("ja")
        {
            Some(Self::OtherOnly)
        } else {
            None
        }
    }

    fn select(self, abs: u64) -> &'static str {
        match self {
            Self::OneOther => {
                if abs == 1 {
                    "one"
                } else {
                    "other"
                }
            }
            Self::Portuguese => {
                if abs <= 1 {
                    "one"
                } else {
                    "other"
                }
            }
            Self::Polish => {
                let mod10 = abs % 10;
                let mod100 = abs % 100;
                if abs == 1 {
                    "one"
                } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                    "few"
                } else {
                    "many"
                }
            }
            Self::Russian => {
                let mod10 = abs % 10;
                let mod100 = abs % 100;
                if mod10 == 1 && mod100 != 11 {
                    "one"
                } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                    "few"
                } else {
                    "many"
                }
            }
            Self::OtherOnly => "other",
        }
    }
}

struct LocaleSlot {
    tag: String,
    cardinal: Option<CardinalRule>,
    bundle: OnceCell<FluentBundle<FluentResource>>,
    gettext: OnceCell<DeterministicMap<String, String>>,
}

struct Catalogs {
    available: Vec<String>,
    en: FluentBundle<FluentResource>,
    locales: Vec<LocaleSlot>,
    en_gettext: OnceCell<DeterministicMap<String, String>>,
}

impl Catalogs {
    fn new(en: FluentBundle<FluentResource>, available: Vec<String>) -> Self {
        let locales = available
            .iter()
            .map(|tag| LocaleSlot {
                cardinal: CardinalRule::for_locale(tag),
                tag: tag.clone(),
                bundle: OnceCell::new(),
                gettext: OnceCell::new(),
            })
            .collect();
        Self {
            available,
            en,
            locales,
            en_gettext: OnceCell::new(),
        }
    }

    /// The compiled-in catalogs, parsed once for all the runtimes a thread has at a time.
    fn bundled() -> Rc<Self> {
        thread_local! {
            static SHARED: RefCell<Weak<Catalogs>> = const { RefCell::new(Weak::new()) };
        }
        SHARED.with_borrow_mut(|shared| {
            shared.upgrade().unwrap_or_else(|| {
                let en = load_bundled_bundle("en").expect("bundled `en` Fluent catalog is valid");
                let available = BUNDLED_UI
                    .iter()
                    .filter(|&&(tag, _)| tag != "en")
                    .map(|&(tag, _)| tag.to_string())
                    .collect();
                let catalogs = Rc::new(Self::new(en, available));
                *shared = Rc::downgrade(&catalogs);
                catalogs
            })
        })
    }
}

/// UI-thread Fluent localisation runtime with one cached [`FluentBundle`] per locale.
///
/// Simple lookups borrow directly from the active bundle (`Cow::Borrowed`) with zero heap
/// allocation. Formatted lookups write into a caller-owned `&mut String` scratch via
/// [`FluentBundle::write_pattern`]. Lookups check the active locale first and fall back to `en`.
pub struct I18n {
    source: CatalogSource,
    catalogs: Rc<Catalogs>,
    active: Option<usize>,
    pseudo: Pseudo,
    right_to_left: bool,
    missing_log: Option<RefCell<MissingLog>>,
}

struct MissingLog {
    file: fs::File,
    seen: DeterministicMap<String, ()>,
}

impl I18n {
    /// Creates a runtime backed by the compiled-in `i18n/locales/` catalogs.
    ///
    /// Runtimes of the same thread share the catalogs. Parses `en` immediately and lazily parses
    /// and caches other locales on first switch.
    pub fn bundled() -> Self {
        let mut this = Self {
            source: CatalogSource::Bundled,
            catalogs: Catalogs::bundled(),
            active: None,
            pseudo: Pseudo::None,
            right_to_left: false,
            missing_log: None,
        };
        this.refresh_direction();
        this
    }

    /// Creates a runtime backed by a directory structured as `<dir>/<bcp47>/*.ftl`.
    pub fn from_dir(dir: impl AsRef<Path>) -> Result<Self, LoadError> {
        let root = dir.as_ref().to_path_buf();
        let en_dir = root.join("en");
        if !en_dir.is_dir() {
            return Err(LoadError::MissingEnglish(root));
        }
        let en = load_dir_bundle("en", &en_dir)?;

        let mut available = Vec::new();
        let entries = fs::read_dir(&root).map_err(|source| LoadError::Io {
            path: root.clone(),
            source,
        })?;
        for entry in entries {
            let entry = entry.map_err(|source| LoadError::Io {
                path: root.clone(),
                source,
            })?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name == "en" {
                continue;
            }
            let has_ftl = list_ftl_files(&path).is_ok_and(|files| !files.is_empty());
            if has_ftl {
                available.push(name.to_string());
            }
        }
        available.sort();

        let mut this = Self {
            source: CatalogSource::Directory(root),
            catalogs: Rc::new(Catalogs::new(en, available)),
            active: None,
            pseudo: Pseudo::None,
            right_to_left: false,
            missing_log: None,
        };
        this.refresh_direction();
        Ok(this)
    }

    /// Sorted non-English catalog locale tags (for example `["ko-KR", "pl", "ta", "th-TH"]`).
    pub fn available_languages(&self) -> &[String] {
        &self.catalogs.available
    }

    /// Active non-English locale tag, or `""` when English is active (matching `program.language`).
    pub fn language(&self) -> &str {
        match self.active {
            Some(idx) => &self.catalogs.locales[idx].tag,
            None => "",
        }
    }

    /// Active BCP-47 locale tag (`"en"` when English is active).
    pub fn locale(&self) -> &str {
        match self.active {
            Some(idx) => &self.catalogs.locales[idx].tag,
            None => "en",
        }
    }

    /// Switches the active language using [`resolve`], caching the loaded bundle per locale.
    ///
    /// Returns `true` when `tag` resolved to English or a known catalog, `false` when unknown
    /// (falling back to English) or when a directory-backed catalog failed to load.
    pub fn set_language(&mut self, tag: &str) -> bool {
        match self.try_set_language(tag) {
            Ok(found) => found,
            Err(_) => {
                self.active = None;
                self.refresh_direction();
                false
            }
        }
    }

    /// Fallible version of [`Self::set_language`] that surfaces parse or I/O errors for
    /// directory-backed catalogs.
    pub fn try_set_language(&mut self, tag: &str) -> Result<bool, LoadError> {
        let (resolved, found) = resolve(tag, &self.catalogs.available);
        if resolved.is_empty() {
            if self.active.is_some() {
                self.active = None;
                self.refresh_direction();
            }
            return Ok(found);
        }

        let idx = self
            .catalogs
            .locales
            .iter()
            .position(|slot| slot.tag == resolved)
            .expect("resolved tag is in available");
        self.ensure_bundle_loaded(idx)?;
        if self.active != Some(idx) {
            self.active = Some(idx);
            self.refresh_direction();
        }
        Ok(found)
    }

    /// Current pseudo-localisation mode.
    pub fn pseudo(&self) -> Pseudo {
        self.pseudo
    }

    /// Sets the pseudo-localisation mode and updates [`Self::right_to_left`].
    pub fn set_pseudo(&mut self, pseudo: Pseudo) {
        if self.pseudo == pseudo {
            return;
        }
        self.pseudo = pseudo;
        self.refresh_direction();
    }

    /// Appends each distinct id that [`Self::get`] or [`Self::format_into`] cannot resolve to `path`.
    pub fn log_missing_to(&mut self, path: &Path) -> std::io::Result<()> {
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        self.missing_log = Some(RefCell::new(MissingLog {
            file,
            seen: DeterministicMap::default(),
        }));
        Ok(())
    }

    fn note_missing(&self, id: &str) {
        let Some(log) = &self.missing_log else {
            return;
        };
        let mut log = log.borrow_mut();
        if log.seen.insert(id.to_owned(), ()).is_none() {
            let _ = writeln!(log.file, "{id}");
        }
    }

    /// Whether the active locale or pseudo mode requests right-to-left layout mirroring.
    pub fn right_to_left(&self) -> bool {
        self.right_to_left
    }

    /// Number of non-English locale bundles currently parsed and cached in memory.
    pub fn cached_locale_count(&self) -> usize {
        self.catalogs
            .locales
            .iter()
            .filter(|slot| slot.bundle.get().is_some())
            .count()
    }

    /// Looks up a simple message by ID, borrowing directly from the cached bundle when possible.
    ///
    /// Checks the active locale first, then falls back to `en`. Returns `None` if neither defines
    /// `id`.
    pub fn try_get<'bundle>(&'bundle self, id: &str) -> Option<Cow<'bundle, str>> {
        if self.pseudo != Pseudo::None {
            if id == LAYOUT_DIRECTION_ID {
                return Some(Cow::Borrowed(if self.pseudo == Pseudo::RightToLeft {
                    "RTL"
                } else {
                    "LTR"
                }));
            }
            let pat = self.catalogs.en.get_message(id).and_then(|m| m.value())?;
            let raw = format_simple(&self.catalogs.en, pat);
            return Some(Cow::Owned(apply_pseudo(&raw, self.pseudo)));
        }

        let (bundle, pat) = self.resolve_message(id)?;
        Some(format_simple(bundle, pat))
    }

    /// Looks up a simple message by ID, falling back to `id` itself when missing.
    pub fn get<'a>(&'a self, id: &'a str) -> Cow<'a, str> {
        self.try_get(id).unwrap_or_else(|| {
            self.note_missing(id);
            Cow::Borrowed(id)
        })
    }

    /// Translates `source` through whichever of `ids` reads exactly so in English; `source` when none does.
    pub fn translate_source<'a>(&'a self, source: &'a str, ids: &[&'a str]) -> Cow<'a, str> {
        ids.iter()
            .find(|id| {
                self.catalogs
                    .en
                    .get_message(id)
                    .and_then(|message| message.value())
                    .is_some_and(|pattern| format_simple(&self.catalogs.en, pattern) == source)
            })
            .map_or(Cow::Borrowed(source), |id| self.get(id))
    }

    /// Formats a message with arguments into a caller-supplied reusable `out` buffer via
    /// [`FluentBundle::write_pattern`].
    ///
    /// Clears `out` before writing. Returns `true` if `id` was found in the active locale or `en`;
    /// otherwise writes `id` into `out` and returns `false`.
    pub fn format_into(&self, id: &str, args: &FluentArgs<'_>, out: &mut String) -> bool {
        out.clear();
        if self.pseudo != Pseudo::None {
            if id == LAYOUT_DIRECTION_ID {
                out.push_str(if self.pseudo == Pseudo::RightToLeft {
                    "RTL"
                } else {
                    "LTR"
                });
                return true;
            }
            let mut raw = String::new();
            let found = match self.catalogs.en.get_message(id).and_then(|m| m.value()) {
                Some(pat) => {
                    write_pattern_into(
                        &self.catalogs.en,
                        Some(CardinalRule::OneOther),
                        pat,
                        Some(args),
                        &mut raw,
                    );
                    true
                }
                None => {
                    self.note_missing(id);
                    raw.push_str(id);
                    false
                }
            };
            apply_pseudo_into(&raw, self.pseudo, out);
            return found;
        }
        self.format_raw_into(id, Some(args), out)
    }

    /// Formats a message with arguments into a newly allocated `String`.
    pub fn format(&self, id: &str, args: &FluentArgs<'_>) -> String {
        let mut out = String::new();
        self.format_into(id, args, &mut out);
        out
    }

    /// Translates an automation `gettext` source string using the active locale's
    /// `automation-gettext.ftl` catalog.
    ///
    /// Returns `source` unchanged for English, empty input, strings containing NUL, or missing
    /// translations.
    pub fn gettext<'a>(&'a self, source: &'a str) -> Cow<'a, str> {
        if source.is_empty() {
            return Cow::Borrowed(source);
        }
        let Some(idx) = self.active else {
            return Cow::Borrowed(source);
        };
        let map = self.gettext_map(idx);
        match map.get(source) {
            Some(translated) => Cow::Borrowed(translated.as_str()),
            None => Cow::Borrowed(source),
        }
    }

    /// Byte-slice variant of [`Self::gettext`] for FFI callers; invalid UTF-8 returns `""`.
    pub fn gettext_bytes<'a>(&'a self, source: &'a [u8]) -> Cow<'a, str> {
        match std::str::from_utf8(source) {
            Ok(text) => self.gettext(text),
            Err(_) => Cow::Borrowed(""),
        }
    }

    /// Collects distinct non-English translations of `ids` across every available catalog.
    pub fn translations_of(&self, ids: &[&str]) -> Vec<String> {
        let mut out = Vec::new();
        for idx in 0..self.catalogs.locales.len() {
            let Ok(bundle) = self.ensure_bundle_loaded_ref(idx) else {
                continue;
            };
            for &id in ids {
                let Some(pat) = bundle.get_message(id).and_then(|m| m.value()) else {
                    continue;
                };
                let text = format_simple(bundle, pat);
                if text.is_empty() {
                    continue;
                }
                let en_text = self
                    .catalogs
                    .en
                    .get_message(id)
                    .and_then(|m| m.value())
                    .map(|p| format_simple(&self.catalogs.en, p));
                if en_text.as_deref() == Some(text.as_ref()) {
                    continue;
                }
                if !out
                    .iter()
                    .any(|existing: &String| existing == text.as_ref())
                {
                    out.push(text.into_owned());
                }
            }
        }
        out
    }

    fn resolve_message<'a>(
        &'a self,
        id: &str,
    ) -> Option<(&'a FluentBundle<FluentResource>, &'a Pattern<&'a str>)> {
        if let Some(idx) = self.active
            && let Some(bundle) = self.catalogs.locales[idx].bundle.get()
            && let Some(pat) = bundle.get_message(id).and_then(|m| m.value())
        {
            return Some((bundle, pat));
        }
        let pat = self.catalogs.en.get_message(id).and_then(|m| m.value())?;
        Some((&self.catalogs.en, pat))
    }

    fn format_raw_into(&self, id: &str, args: Option<&FluentArgs<'_>>, out: &mut String) -> bool {
        if let Some(idx) = self.active
            && let Some(bundle) = self.catalogs.locales[idx].bundle.get()
            && let Some(pat) = bundle.get_message(id).and_then(|m| m.value())
        {
            write_pattern_into(bundle, self.catalogs.locales[idx].cardinal, pat, args, out);
            return true;
        }
        let Some(pat) = self.catalogs.en.get_message(id).and_then(|m| m.value()) else {
            self.note_missing(id);
            out.push_str(id);
            return false;
        };
        write_pattern_into(
            &self.catalogs.en,
            Some(CardinalRule::OneOther),
            pat,
            args,
            out,
        );
        true
    }

    fn ensure_bundle_loaded(&self, idx: usize) -> Result<(), LoadError> {
        self.ensure_bundle_loaded_ref(idx).map(|_| ())
    }

    fn ensure_bundle_loaded_ref(
        &self,
        idx: usize,
    ) -> Result<&FluentBundle<FluentResource>, LoadError> {
        let slot = &self.catalogs.locales[idx];
        if let Some(bundle) = slot.bundle.get() {
            return Ok(bundle);
        }
        let bundle = match &self.source {
            CatalogSource::Bundled => load_bundled_bundle(&slot.tag)?,
            CatalogSource::Directory(root) => load_dir_bundle(&slot.tag, &root.join(&slot.tag))?,
        };
        Ok(slot.bundle.get_or_init(|| bundle))
    }

    fn gettext_map(&self, idx: usize) -> &DeterministicMap<String, String> {
        let slot = &self.catalogs.locales[idx];
        slot.gettext.get_or_init(|| {
            let en_by_id = self
                .catalogs
                .en_gettext
                .get_or_init(|| self.load_gettext_by_id("en").unwrap_or_default());
            let locale_by_id = self.load_gettext_by_id(&slot.tag).unwrap_or_default();
            let mut map = DeterministicMap::with_capacity_and_hasher(
                locale_by_id.len(),
                BuildHasherDefault::default(),
            );
            for (id, translated) in locale_by_id {
                if let Some(source) = en_by_id.get(&id)
                    && !translated.is_empty()
                    && !source.contains('\0')
                {
                    map.insert(source.clone(), translated);
                }
            }
            map
        })
    }

    fn load_gettext_by_id(&self, locale: &str) -> Option<DeterministicMap<String, String>> {
        let source = match &self.source {
            CatalogSource::Bundled => BUNDLED_GETTEXT
                .iter()
                .find_map(|&(tag, text)| (tag == locale).then(|| text.to_string()))?,
            CatalogSource::Directory(root) => {
                fs::read_to_string(root.join(locale).join(GETTEXT_FILE)).ok()?
            }
        };
        texts_by_id(locale, source)
    }

    fn refresh_direction(&mut self) {
        self.right_to_left = match self.pseudo {
            Pseudo::RightToLeft => true,
            Pseudo::Accents => false,
            Pseudo::None => self
                .try_get(LAYOUT_DIRECTION_ID)
                .is_some_and(|dir| dir == "RTL"),
        };
    }
}

/// The message ids in a bundled UI catalog such as `visual-tools.ftl`, keyed by their English text,
/// for texts that logic crates name by their English source.
pub fn ids_by_english(file: &str) -> HashMap<String, String> {
    BUNDLED_UI
        .iter()
        .find(|(locale, _)| *locale == "en")
        .and_then(|(_, files)| files.iter().find(|(name, _)| *name == file))
        .and_then(|(_, source)| texts_by_id("en", (*source).to_owned()))
        .into_iter()
        .flatten()
        .map(|(id, english)| (english, id))
        .collect()
}

fn texts_by_id(locale: &str, source: String) -> Option<DeterministicMap<String, String>> {
    let lang: LanguageIdentifier = locale.parse().ok()?;
    let res = FluentResource::try_new(source).ok()?;
    let mut bundle = FluentBundle::new(vec![lang]);
    bundle.set_use_isolating(false);
    let ids: Vec<String> = res
        .entries()
        .filter_map(|entry| match entry {
            Entry::Message(msg) => Some(msg.id.name.to_string()),
            _ => None,
        })
        .collect();
    bundle.add_resource(res).ok()?;

    let mut map =
        DeterministicMap::with_capacity_and_hasher(ids.len(), BuildHasherDefault::default());
    for id in ids {
        if let Some(pat) = bundle.get_message(&id).and_then(|m| m.value()) {
            let text = format_simple(&bundle, pat).into_owned();
            map.insert(id, text);
        }
    }
    Some(map)
}

/// Resolves a saved or user-supplied language tag against `available` non-English BCP-47 catalogs.
///
/// Accepts legacy Qt tags (`""`, `"en"`, `"0"`, `"1"`, `"ko_KR"`, `"th_TH"`, `"pl_PL"`), language
/// subtags (`"ko"`, `"th"`, `"ta_IN"`), and BCP-47 tags. Returns `("", true)` for English,
/// `(matched, true)` for a shipped catalog, and `("", false)` for an unknown tag.
pub fn resolve<'a, S: AsRef<str>>(tag: &str, available: &'a [S]) -> (&'a str, bool) {
    if tag.is_empty() || tag == "en" || tag == "0" || tag == "1" {
        return ("", true);
    }
    for candidate in available {
        let c = candidate.as_ref();
        if c == tag || eq_normalized_tag(c, tag) {
            return (c, true);
        }
    }
    let lang = language_part(tag);
    if lang.eq_ignore_ascii_case("zh") {
        let preferred = if is_traditional_chinese(tag) {
            "zh-Hant"
        } else {
            "zh-Hans"
        };
        for candidate in available {
            let c = candidate.as_ref();
            if eq_normalized_tag(c, preferred) {
                return (c, true);
            }
        }
    }
    for candidate in available {
        let c = candidate.as_ref();
        if language_part(c).eq_ignore_ascii_case(lang) {
            return (c, true);
        }
    }
    ("", lang.eq_ignore_ascii_case("en"))
}

/// Picks the initial language from the OS UI language list (`"pl"` when Polish is first, else `""`).
pub fn first_start_language<S: AsRef<str>>(ui_languages: &[S]) -> &'static str {
    match ui_languages.first() {
        Some(first) if language_part(first.as_ref()).eq_ignore_ascii_case("pl") => "pl",
        _ => "",
    }
}

/// Native display name for a shipped locale tag (`""`/`"en"` → `"English"`, `"ko-KR"`/`"ko_KR"`/`"ko"` → `"한국어"`, etc.).
pub fn native_name(tag: &str) -> Option<&'static str> {
    if tag.is_empty() {
        return Some("English");
    }
    let lang = language_part(tag);
    if lang.eq_ignore_ascii_case("en") {
        Some("English")
    } else if lang.eq_ignore_ascii_case("id") {
        Some("Bahasa Indonesia")
    } else if lang.eq_ignore_ascii_case("ja") {
        Some("日本語")
    } else if lang.eq_ignore_ascii_case("ko") {
        Some("한국어")
    } else if lang.eq_ignore_ascii_case("pl") {
        Some("Polski")
    } else if lang.eq_ignore_ascii_case("pt") {
        Some("Português")
    } else if lang.eq_ignore_ascii_case("ru") {
        Some("Русский")
    } else if lang.eq_ignore_ascii_case("ta") {
        Some("தமிழ்")
    } else if lang.eq_ignore_ascii_case("th") {
        Some("ไทย")
    } else if lang.eq_ignore_ascii_case("vi") {
        Some("Tiếng Việt")
    } else if lang.eq_ignore_ascii_case("zh") {
        if is_traditional_chinese(tag) {
            Some("繁體中文")
        } else {
            Some("简体中文")
        }
    } else {
        None
    }
}

fn write_pattern_into(
    bundle: &FluentBundle<FluentResource>,
    cardinal: Option<CardinalRule>,
    pat: &Pattern<&str>,
    args: Option<&FluentArgs<'_>>,
    out: &mut String,
) {
    if pat.elements.len() == 1
        && let PatternElement::TextElement { value } = pat.elements[0]
    {
        out.push_str(value);
        return;
    }
    let start = out.len();
    if try_write_fast(pat, cardinal, args, out) {
        return;
    }
    out.truncate(start);
    let mut errors = Vec::new();
    let _ = bundle.write_pattern(out, pat, args, &mut errors);
}

fn exact_i64(value: f64) -> Option<i64> {
    if !value.is_finite() || value.fract() != 0.0 {
        return None;
    }
    if value == 0.0 && value.is_sign_negative() {
        return None;
    }
    const MAX_EXACT: f64 = 9_007_199_254_740_992.0;
    if value.abs() > MAX_EXACT {
        return None;
    }
    Some(value as i64)
}

fn try_write_fast(
    pat: &Pattern<&str>,
    cardinal: Option<CardinalRule>,
    args: Option<&FluentArgs<'_>>,
    out: &mut String,
) -> bool {
    for elem in &pat.elements {
        match elem {
            PatternElement::TextElement { value } => out.push_str(value),
            PatternElement::Placeable { expression } => match expression {
                Expression::Inline(InlineExpression::VariableReference { id }) => {
                    let Some(val) = args.and_then(|a| a.get(id.name)) else {
                        return false;
                    };
                    match val {
                        FluentValue::String(s) => out.push_str(s),
                        FluentValue::Number(n)
                            if n.options.minimum_fraction_digits.is_none()
                                && n.options.r#type == FluentNumberType::Cardinal =>
                        {
                            let Some(k) = exact_i64(n.value) else {
                                return false;
                            };
                            let _ = write!(out, "{k}");
                        }
                        _ => return false,
                    }
                }
                Expression::Select {
                    selector: InlineExpression::VariableReference { id },
                    variants,
                } => {
                    let Some(rule) = cardinal else {
                        return false;
                    };
                    let Some(FluentValue::Number(n)) = args.and_then(|a| a.get(id.name)) else {
                        return false;
                    };
                    if n.options.minimum_fraction_digits.is_some()
                        || n.options.r#type != FluentNumberType::Cardinal
                    {
                        return false;
                    }
                    let Some(k) = exact_i64(n.value) else {
                        return false;
                    };
                    let cat = rule.select(k.unsigned_abs());
                    let mut chosen = None;
                    let mut default = None;
                    for variant in variants {
                        if variant.default {
                            default = Some(variant);
                        }
                        let matched = match variant.key {
                            VariantKey::Identifier { name } => name == cat,
                            VariantKey::NumberLiteral { value } => {
                                if value.contains('.') {
                                    return false;
                                }
                                value.parse::<i64>().ok() == Some(k)
                            }
                        };
                        if matched {
                            chosen = Some(variant);
                            break;
                        }
                    }
                    let Some(variant) = chosen.or(default) else {
                        return false;
                    };
                    if !try_write_fast(&variant.value, cardinal, args, out) {
                        return false;
                    }
                }
                _ => return false,
            },
        }
    }
    true
}

fn format_simple<'bundle>(
    bundle: &'bundle FluentBundle<FluentResource>,
    pat: &'bundle Pattern<&'bundle str>,
) -> Cow<'bundle, str> {
    if pat.elements.len() == 1
        && let PatternElement::TextElement { value } = pat.elements[0]
    {
        return Cow::Borrowed(value);
    }
    let mut errors = Vec::new();
    bundle.format_pattern(pat, None, &mut errors)
}

fn language_part(tag: &str) -> &str {
    tag.split(['_', '-']).next().unwrap_or("")
}

fn is_traditional_chinese(tag: &str) -> bool {
    let mut traditional_region = false;
    for subtag in tag.split(['_', '-']).skip(1) {
        if subtag.eq_ignore_ascii_case("hant") {
            return true;
        }
        if subtag.eq_ignore_ascii_case("hans") {
            return false;
        }
        if subtag.eq_ignore_ascii_case("tw")
            || subtag.eq_ignore_ascii_case("hk")
            || subtag.eq_ignore_ascii_case("mo")
        {
            traditional_region = true;
        }
    }
    traditional_region
}

fn eq_normalized_tag(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes().zip(b.bytes()).all(|(x, y)| {
            let nx = if x == b'_' {
                b'-'
            } else {
                x.to_ascii_lowercase()
            };
            let ny = if y == b'_' {
                b'-'
            } else {
                y.to_ascii_lowercase()
            };
            nx == ny
        })
}

fn load_bundled_bundle(locale: &str) -> Result<FluentBundle<FluentResource>, LoadError> {
    let files = BUNDLED_UI
        .iter()
        .find_map(|&(tag, files)| (tag == locale).then_some(files))
        .ok_or_else(|| LoadError::InvalidLocale {
            locale: locale.to_string(),
            message: "locale not bundled".to_string(),
        })?;
    let lang: LanguageIdentifier = locale.parse().map_err(|e| LoadError::InvalidLocale {
        locale: locale.to_string(),
        message: format!("{e}"),
    })?;
    let total_len: usize = files.iter().map(|&(_, s)| s.len() + 2).sum();
    let mut combined = String::with_capacity(total_len);
    for &(_, source) in files {
        combined.push_str(source);
        combined.push_str("\n\n");
    }
    let res = FluentResource::try_new(combined).map_err(|(_, errs)| LoadError::Parse {
        locale: locale.to_string(),
        file: "<bundled>".to_string(),
        message: format!("{errs:?}"),
    })?;
    let mut bundle = FluentBundle::new(vec![lang]);
    bundle.set_use_isolating(false);
    bundle.add_resource(res).map_err(|errs| LoadError::Parse {
        locale: locale.to_string(),
        file: "<bundled>".to_string(),
        message: format!("{errs:?}"),
    })?;
    Ok(bundle)
}

fn load_dir_bundle(locale: &str, dir: &Path) -> Result<FluentBundle<FluentResource>, LoadError> {
    let lang: LanguageIdentifier = locale.parse().map_err(|e| LoadError::InvalidLocale {
        locale: locale.to_string(),
        message: format!("{e}"),
    })?;
    let mut bundle = FluentBundle::new(vec![lang]);
    bundle.set_use_isolating(false);
    let paths = list_ftl_files(dir).map_err(|errs| LoadError::Parse {
        locale: locale.to_string(),
        file: dir.display().to_string(),
        message: errs.join("; "),
    })?;
    for path in paths {
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if file == GETTEXT_FILE {
            continue;
        }
        let source = fs::read_to_string(&path).map_err(|source| LoadError::Io {
            path: path.clone(),
            source,
        })?;
        let res = FluentResource::try_new(source).map_err(|(_, errs)| LoadError::Parse {
            locale: locale.to_string(),
            file: file.clone(),
            message: format!("{errs:?}"),
        })?;
        bundle.add_resource(res).map_err(|errs| LoadError::Parse {
            locale: locale.to_string(),
            file,
            message: format!("{errs:?}"),
        })?;
    }
    Ok(bundle)
}
