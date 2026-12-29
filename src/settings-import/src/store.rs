use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use hikari_hotkeys::{
    HotkeyMap, MacroProblem, hotkey_lines, load_default_hotkeys, read_hotkey_lines,
};
use hikari_settings::migrations::{AUDIO_HOTKEYS_SETTING, HOTKEYS_SETTING};
use hikari_settings::{
    Defaults, FileStorage, FileStore, MemoryStorage, SETTING_DEFINITIONS, SettingValue, Settings,
    SettingsStorage, WindowId, convert, find_setting, write_file_atomically,
};
use serde_json::{Map as JsonMap, Value as JsonValue};
use sha2::{Digest, Sha256};

use crate::decode::{
    CURRENT_READ_BY, MAX_SOURCE_FILE_BYTES, decode_settings_text, is_safe_relative_path, sha256_hex,
};
use crate::plan::{
    Destination, DestinationFile, Plan, Profile, Receipt, SourceFile, SourceKind, apply_plan,
    known_sources, profile_of, receipt_of,
};

/// Host callback checking whether a legacy macro alias has a binding conflict.
pub type SharedMacroProblemFn = Arc<dyn Fn(&str) -> Option<MacroProblem> + Send + Sync>;

/// Host callback checking whether a subtitle renderer is installed on this host.
pub type SharedRendererInstalledFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Test fault-injection hook returning `true` to fail a specific staging step.
pub type FailAtFn = Box<dyn Fn(Step) -> bool>;

/// Settings storage abstraction used by [`SettingsImportStore`].
pub trait SettingsBackend {
    fn is_set(&self, id: &str) -> bool;
    fn value(&self, id: &str) -> SettingValue;
    fn set(&mut self, id: &str, value: SettingValue);
    fn reset(&mut self, id: &str);
    fn sync(&mut self);
    fn defaults(&self) -> Defaults {
        Defaults::default()
    }
}

impl SettingsBackend for Settings<FileStorage> {
    fn is_set(&self, id: &str) -> bool {
        Settings::is_set(self, id)
    }

    fn value(&self, id: &str) -> SettingValue {
        Settings::value(self, id)
    }

    fn set(&mut self, id: &str, value: SettingValue) {
        let _ = Settings::set(self, id, value);
    }

    fn reset(&mut self, id: &str) {
        Settings::reset(self, id);
    }

    fn sync(&mut self) {
        let _ = self.storage_mut().flush();
    }

    fn defaults(&self) -> Defaults {
        Settings::defaults(self)
    }
}

impl SettingsBackend for Settings<MemoryStorage> {
    fn is_set(&self, id: &str) -> bool {
        Settings::is_set(self, id)
    }

    fn value(&self, id: &str) -> SettingValue {
        Settings::value(self, id)
    }

    fn set(&mut self, id: &str, value: SettingValue) {
        let _ = Settings::set(self, id, value);
    }

    fn reset(&mut self, id: &str) {
        Settings::reset(self, id);
    }

    fn sync(&mut self) {}

    fn defaults(&self) -> Defaults {
        Settings::defaults(self)
    }
}

impl SettingsBackend for FileStore {
    fn is_set(&self, id: &str) -> bool {
        find_setting(id).is_some_and(|def| self.files().read(def).is_some())
    }

    fn value(&self, id: &str) -> SettingValue {
        FileStore::value(self, id, WindowId(0))
    }

    fn set(&mut self, id: &str, value: SettingValue) {
        let _ = FileStore::set(self, id, value);
    }

    fn reset(&mut self, id: &str) {
        FileStore::reset(self, id);
    }

    fn sync(&mut self) {
        let _ = self.flush();
    }

    fn defaults(&self) -> Defaults {
        self.hub().defaults()
    }
}

/// Discovered legacy or Aegisub root directory and its candidate source files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    pub files: Vec<String>,
    pub themes: Vec<String>,
}

/// Immutable snapshot of a discovered root's bytes and SHA-256 hashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub id: String,
    pub dir: PathBuf,
    pub root: PathBuf,
    pub sources: Vec<SourceFile>,
    pub theme_files: Vec<String>,
}

/// Why [`SettingsImportStore::snapshot`] failed; `Read` names the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    Read(String),
    Write,
}

/// Outcome of staging an import generation or rolling back to a previous one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreResult {
    Activated,
    NoChange,
    StaleSources,
    StaleDestination,
    StagingFailed,
    NothingToRollBack,
}

/// Staging steps exposed for fault-injection testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Backup,
    Profile,
    Files,
    Complete,
    Manifest,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Manifest {
    active: i32,
    previous: i32,
    rollback: bool,
}

struct Generation {
    profile: Profile,
    base: Profile,
    receipt: Option<Receipt>,
}

/// Folder of the running program, or an empty path when it is unknown.
pub fn program_folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn read_to_one_past(path: &Path, limit: usize) -> Option<Vec<u8>> {
    if !is_regular_file(path) {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut out = Vec::new();
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

fn read_bounded(path: &Path, limit: usize) -> Option<Vec<u8>> {
    read_to_one_past(path, limit).filter(|bytes| bytes.len() <= limit)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> bool {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return false;
    }
    write_file_atomically(path, bytes, None).is_ok()
}

fn clean_path(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn path_to_slash_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        raw.replace('\\', "/")
    }
    #[cfg(not(windows))]
    {
        raw.into_owned()
    }
}

fn sorted_matching_files(dir: &Path, predicate: impl Fn(&str) -> bool) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_regular_file(&path) {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if predicate(&name) {
            names.push(name);
        }
    }
    names.sort();
    names
}

fn sorted_subdir_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            names.push(name.to_owned());
        }
    }
    names.sort();
    names
}

fn to_json(value: &SettingValue) -> JsonValue {
    let mut obj = JsonMap::new();
    match value {
        SettingValue::Bool(b) => {
            obj.insert("bool".to_owned(), JsonValue::Bool(*b));
        }
        SettingValue::Int(i) => {
            obj.insert("int".to_owned(), JsonValue::String(i.to_string()));
        }
        SettingValue::Text(s) => {
            obj.insert("string".to_owned(), JsonValue::String(s.clone()));
        }
        SettingValue::List(items) => {
            let arr = items.iter().cloned().map(JsonValue::String).collect();
            obj.insert("list".to_owned(), JsonValue::Array(arr));
        }
    }
    JsonValue::Object(obj)
}

fn from_json(value: &JsonValue) -> SettingValue {
    let Some(obj) = value.as_object() else {
        return SettingValue::List(Vec::new());
    };
    if let Some(b) = obj.get("bool") {
        return SettingValue::Bool(b.as_bool().unwrap_or(false));
    }
    if let Some(i) = obj.get("int") {
        let parsed = i
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .or_else(|| i.as_i64())
            .unwrap_or(0);
        return SettingValue::Int(parsed);
    }
    if let Some(s) = obj.get("string") {
        return SettingValue::Text(s.as_str().unwrap_or("").to_owned());
    }
    let list = obj
        .get("list")
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default();
    SettingValue::List(list)
}

fn receipt_to_json(receipt: &Receipt) -> JsonValue {
    let mut obj = JsonMap::new();
    let sources = receipt
        .sources
        .iter()
        .map(|(path, sha)| {
            JsonValue::Array(vec![
                JsonValue::String(path.clone()),
                JsonValue::String(sha.clone()),
            ])
        })
        .collect();
    obj.insert("sources".to_owned(), JsonValue::Array(sources));
    obj.insert(
        "mappingVersion".to_owned(),
        JsonValue::Number(receipt.mapping_version.into()),
    );
    obj.insert(
        "destinationProfile".to_owned(),
        JsonValue::String(receipt.destination_profile.clone()),
    );
    let mut imported = JsonMap::new();
    for (id, value) in &receipt.imported {
        imported.insert(id.clone(), to_json(value));
    }
    obj.insert("imported".to_owned(), JsonValue::Object(imported));
    let kept = receipt
        .kept
        .iter()
        .cloned()
        .map(JsonValue::String)
        .collect();
    obj.insert("kept".to_owned(), JsonValue::Array(kept));
    obj.insert("root".to_owned(), JsonValue::String(receipt.root.clone()));
    JsonValue::Object(obj)
}

fn receipt_from_json(obj: &JsonMap<String, JsonValue>) -> Receipt {
    let mut sources = Vec::new();
    if let Some(arr) = obj.get("sources").and_then(JsonValue::as_array) {
        for item in arr {
            if let Some(pair) = item.as_array()
                && pair.len() >= 2
            {
                sources.push((
                    pair[0].as_str().unwrap_or("").to_owned(),
                    pair[1].as_str().unwrap_or("").to_owned(),
                ));
            }
        }
    }
    let mapping_version = obj
        .get("mappingVersion")
        .and_then(JsonValue::as_i64)
        .unwrap_or(0) as i32;
    let destination_profile = obj
        .get("destinationProfile")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_owned();
    let mut imported = BTreeMap::new();
    if let Some(map) = obj.get("imported").and_then(JsonValue::as_object) {
        for (id, value) in map {
            imported.insert(id.clone(), from_json(value));
        }
    }
    let mut kept = BTreeSet::new();
    if let Some(arr) = obj.get("kept").and_then(JsonValue::as_array) {
        for item in arr {
            if let Some(id) = item.as_str() {
                kept.insert(id.to_owned());
            }
        }
    }
    let root = obj
        .get("root")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_owned();
    Receipt {
        sources,
        mapping_version,
        destination_profile,
        imported,
        kept,
        root,
    }
}

fn values_to_json(profile: &Profile) -> JsonValue {
    let mut values = JsonMap::new();
    for (id, value) in &profile.values {
        values.insert(id.clone(), to_json(value));
    }
    JsonValue::Object(values)
}

fn write_profile(
    dir: &Path,
    profile: &Profile,
    into: &mut JsonMap<String, JsonValue>,
    name: &str,
) -> bool {
    into.insert(format!("{name}Values"), values_to_json(profile));
    let mut files = Vec::with_capacity(profile.files.len());
    for (rel, bytes) in &profile.files {
        if !is_safe_relative_path(rel) {
            return false;
        }
        files.push(JsonValue::String(rel.clone()));
        if !write_atomic(&dir.join(name).join(rel), bytes) {
            return false;
        }
    }
    into.insert(format!("{name}Files"), JsonValue::Array(files));
    true
}

fn read_profile(dir: &Path, from: &JsonMap<String, JsonValue>, name: &str) -> Option<Profile> {
    let mut profile = Profile::default();
    if let Some(values) = from
        .get(&format!("{name}Values"))
        .and_then(JsonValue::as_object)
    {
        for (id, value) in values {
            profile.values.insert(id.clone(), from_json(value));
        }
    }
    if let Some(files) = from
        .get(&format!("{name}Files"))
        .and_then(JsonValue::as_array)
    {
        for item in files {
            let rel = item.as_str()?;
            if !is_safe_relative_path(rel) {
                return None;
            }
            let bytes = read_bounded(&dir.join(name).join(rel), MAX_SOURCE_FILE_BYTES)?;
            profile.files.insert(rel.to_owned(), bytes);
        }
    }
    Some(profile)
}

fn merge_into<V: PartialEq + Clone>(
    out: &mut BTreeMap<String, V>,
    base: &BTreeMap<String, V>,
    target: &BTreeMap<String, V>,
) {
    let mut keys = BTreeSet::new();
    for key in base.keys().chain(target.keys()) {
        keys.insert(key.clone());
    }
    for key in keys {
        let b = base.get(&key);
        let t = target.get(&key);
        let l = out.get(&key);
        if b == t {
            continue;
        }
        if b != l {
            continue;
        }
        match t {
            Some(val) => {
                out.insert(key, val.clone());
            }
            None => {
                out.remove(&key);
            }
        }
    }
}

fn default_shortcuts(value: &SettingValue, audio: bool) -> bool {
    let SettingValue::List(lines) = value else {
        return false;
    };
    let mut stored = HotkeyMap::new();
    let mut defaults = HotkeyMap::new();
    read_hotkey_lines(&mut stored, lines);
    load_default_hotkeys(&mut defaults, audio);
    hotkey_lines(&stored, audio) == hotkey_lines(&defaults, audio)
}

fn without_defaults(mut profile: Profile, defaults: Defaults) -> Profile {
    profile.values.retain(|id, value| {
        if id == HOTKEYS_SETTING || id == AUDIO_HOTKEYS_SETTING {
            return !default_shortcuts(value, id == AUDIO_HOTKEYS_SETTING);
        }
        let Some(def) = find_setting(id) else {
            return true;
        };
        convert(value, def.setting_type) != defaults.value(def)
    });
    profile
}

fn merged(base: &Profile, target: &Profile, live: &Profile, defaults: Defaults) -> Profile {
    let b = without_defaults(base.clone(), defaults);
    let t = without_defaults(target.clone(), defaults);
    let mut out = without_defaults(live.clone(), defaults);
    merge_into(&mut out.values, &b.values, &t.values);
    merge_into(&mut out.files, &b.files, &t.files);
    out
}

fn kept_against(
    base: &Profile,
    target: &Profile,
    live: &Profile,
    defaults: Defaults,
) -> Vec<String> {
    let mut out = Vec::new();
    let collect = |b: &BTreeMap<String, SettingValue>,
                   t: &BTreeMap<String, SettingValue>,
                   l: &BTreeMap<String, SettingValue>,
                   out: &mut Vec<String>| {
        let mut keys = BTreeSet::new();
        for key in b.keys().chain(t.keys()) {
            keys.insert(key.clone());
        }
        for key in keys {
            let bv = b.get(&key);
            let tv = t.get(&key);
            let lv = l.get(&key);
            if bv != tv && bv != lv && tv != lv {
                out.push(key);
            }
        }
    };
    let bv = without_defaults(base.clone(), defaults).values;
    let tv = without_defaults(target.clone(), defaults).values;
    let lv = without_defaults(live.clone(), defaults).values;
    collect(&bv, &tv, &lv, &mut out);

    let mut file_keys = BTreeSet::new();
    for key in base.files.keys().chain(target.files.keys()) {
        file_keys.insert(key.clone());
    }
    for key in file_keys {
        let bf = base.files.get(&key);
        let tf = target.files.get(&key);
        let lf = live.files.get(&key);
        if bf != tf && bf != lf && tf != lf {
            out.push(key);
        }
    }
    out
}

fn tracked_collection(path: &str) -> bool {
    let Some(name) = path.strip_prefix("Dictionary/") else {
        return false;
    };
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && name != "."
        && name != ".."
        && (name == "UserDic.udic" || name.ends_with(".dic") || name.ends_with(".aff"))
}

fn collection_paths(dictionary_folder: &Path, bundled_seeded: &BTreeSet<String>) -> Vec<String> {
    let names = sorted_matching_files(dictionary_folder, |name| {
        name == "UserDic.udic" || name.ends_with(".dic") || name.ends_with(".aff")
    });
    names
        .into_iter()
        .filter(|name| !bundled_seeded.contains(name))
        .map(|name| format!("Dictionary/{name}"))
        .collect()
}

fn seeded_copies_in(folder: &Path, bundled_folder: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for name in sorted_matching_files(bundled_folder, |name| {
        name.ends_with(".dic") || name.ends_with(".aff")
    }) {
        let source = bundled_folder.join(&name);
        let copy = folder.join(&name);
        let (Ok(src_meta), Ok(copy_meta)) =
            (fs::symlink_metadata(&source), fs::symlink_metadata(&copy))
        else {
            continue;
        };
        if !src_meta.file_type().is_file()
            || !copy_meta.file_type().is_file()
            || src_meta.len() != copy_meta.len()
        {
            continue;
        }
        if let (Some(a), Some(b)) = (
            read_bounded(&source, MAX_SOURCE_FILE_BYTES),
            read_bounded(&copy, MAX_SOURCE_FILE_BYTES),
        ) && a == b
        {
            out.insert(name);
        }
    }
    out
}

fn profile_hash(profile: &Profile) -> String {
    let mut hasher = Sha256::new();
    let json = serde_json::to_vec(&values_to_json(profile)).unwrap_or_default();
    hasher.update(&json);
    for (path, bytes) in &profile.files {
        hasher.update(path.as_bytes());
        hasher.update([0u8]);
        let digest = Sha256::digest(bytes);
        hasher.update(digest);
    }
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Manages legacy/Aegisub snapshots, staged import generations, recovery, and rollback.
///
/// An activated import takes effect at the next start (`recover`); values edited since staging
/// are preserved over the waiting import.
pub struct SettingsImportStore<B: SettingsBackend> {
    settings: B,
    folder: PathBuf,
    dictionary_folder: Option<PathBuf>,
    bundled_dictionary_folder: Option<PathBuf>,
    app_dir: Option<PathBuf>,
    profile_name: String,
    pub macro_problem: Option<SharedMacroProblemFn>,
    pub renderer_installed: Option<SharedRendererInstalledFn>,
    pub fail_at: Option<FailAtFn>,
}

impl<B: SettingsBackend> SettingsImportStore<B> {
    /// Creates an import store backed by `settings` with state stored under `<folder>/Import`.
    pub fn new(settings: B, folder: impl Into<PathBuf>, profile_name: impl Into<String>) -> Self {
        Self {
            settings,
            folder: folder.into(),
            dictionary_folder: None,
            bundled_dictionary_folder: None,
            app_dir: None,
            profile_name: profile_name.into(),
            macro_problem: None,
            renderer_installed: None,
            fail_at: None,
        }
    }

    /// Creates the store of HikariSub's own user folder.
    pub fn for_user_folder(settings: B, user_folder: &Path) -> Self {
        let mut store = Self::new(settings, user_folder, "default");
        store.set_dictionary_folder(user_folder.join("dictionaries"), None);
        store.set_app_dir(program_folder());
        store
    }

    pub fn into_settings(self) -> B {
        self.settings
    }

    pub fn settings(&self) -> &B {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut B {
        &mut self.settings
    }

    /// Sets custom user and bundled dictionary directories (empty falls back to defaults).
    pub fn set_dictionary_folder(&mut self, folder: impl Into<PathBuf>, bundled: Option<PathBuf>) {
        let folder = folder.into();
        self.dictionary_folder = (!folder.as_os_str().is_empty()).then_some(folder);
        self.bundled_dictionary_folder = bundled.filter(|p| !p.as_os_str().is_empty());
    }

    /// Sets the application directory used to locate bundled dictionaries when not overridden.
    pub fn set_app_dir(&mut self, app_dir: impl Into<PathBuf>) {
        let dir = app_dir.into();
        self.app_dir = (!dir.as_os_str().is_empty()).then_some(dir);
    }

    /// Directory holding snapshots, staged generations, and manifest metadata.
    pub fn import_dir(&self) -> PathBuf {
        self.folder.join("Import")
    }

    /// Inspects `path`, returning `None` unless it contains at least one known legacy/Aegisub file.
    pub fn inspect_root(path: &Path) -> Option<Root> {
        if path.as_os_str().is_empty() || !path.is_dir() {
            return None;
        }
        let cleaned = clean_path(path);
        let mut files = Vec::new();
        for known in known_sources() {
            if is_regular_file(&cleaned.join(known.path)) {
                files.push(known.path.to_owned());
            }
        }
        let known_files = files.len();
        for name in sorted_matching_files(&cleaned.join("Dictionary"), |name| {
            name.ends_with(".dic") || name.ends_with(".aff")
        }) {
            files.push(format!("Dictionary/{name}"));
        }
        let themes = sorted_matching_files(&cleaned.join("Themes"), |name| name.ends_with(".txt"))
            .into_iter()
            .map(|name| format!("Themes/{name}"))
            .collect();
        if known_files == 0 {
            return None;
        }
        Some(Root {
            path: cleaned,
            files,
            themes,
        })
    }

    /// Discovers unique valid roots from `candidates`, preserving candidate order.
    pub fn discover_roots(candidates: &[PathBuf]) -> Vec<Root> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for candidate in candidates {
            let Some(root) = Self::inspect_root(candidate) else {
                continue;
            };
            if seen.insert(root.path.clone()) {
                out.push(root);
            }
        }
        out
    }

    /// Returns platform-default candidate folders searched for legacy or Aegisub settings.
    pub fn default_candidates(app_dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if !app_dir.as_os_str().is_empty() {
            out.push(app_dir.to_path_buf());
        }
        #[cfg(windows)]
        {
            for env_name in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
                if let Ok(base) = std::env::var(env_name)
                    && !base.is_empty()
                {
                    let base = PathBuf::from(base);
                    out.push(base.join("HikariSub"));
                    out.push(base.join("Programs").join("HikariSub"));
                    out.push(base.join("Kainote"));
                }
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA")
                && !local.is_empty()
            {
                out.push(PathBuf::from(local).join("HikariSub").join("Legacy"));
            }
            if let Ok(roaming) = std::env::var("APPDATA")
                && !roaming.is_empty()
            {
                out.push(PathBuf::from(roaming).join("Aegisub"));
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(home) = std::env::var("HOME")
                && !home.is_empty()
            {
                out.push(
                    PathBuf::from(home)
                        .join("Library")
                        .join("Application Support")
                        .join("Aegisub"),
                );
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
            let data = std::env::var("XDG_DATA_HOME")
                .ok()
                .filter(|d| !d.is_empty() && Path::new(d).is_absolute())
                .map(PathBuf::from)
                .or_else(|| {
                    home.as_deref()
                        .map(|h| PathBuf::from(h).join(".local/share"))
                });
            if let Some(data) = data {
                out.push(data.join("HikariSub").join("Legacy"));
            }
            if let Some(home) = home {
                out.push(PathBuf::from(home).join(".aegisub"));
            }
        }
        out
    }

    /// Reads and persists an immutable snapshot of `root`, reusing an existing identical snapshot.
    /// A dictionary over [`MAX_SOURCE_FILE_BYTES`] is cut one byte past it and not persisted; any
    /// other file that large can't be read.
    pub fn snapshot(&self, root: &Root) -> Result<Snapshot, SnapshotError> {
        let mut sources = Vec::with_capacity(root.files.len());
        let mut ids = Vec::with_capacity(root.files.len());
        for rel in &root.files {
            if !is_safe_relative_path(rel) {
                return Err(SnapshotError::Read(rel.clone()));
            }
            let bytes = read_to_one_past(&root.path.join(rel), MAX_SOURCE_FILE_BYTES)
                .filter(|bytes| bytes.len() <= MAX_SOURCE_FILE_BYTES || tracked_collection(rel))
                .ok_or_else(|| SnapshotError::Read(rel.clone()))?;
            let kind = known_sources()
                .iter()
                .find(|k| k.path == rel)
                .map(|k| k.kind)
                .unwrap_or(SourceKind::Dictionary);
            let sha256 = sha256_hex(&bytes);
            ids.push(format!("{rel}={sha256}"));
            sources.push(SourceFile {
                kind,
                path: rel.clone(),
                bytes,
                sha256,
            });
        }
        let id = sha256_hex(ids.join("\n").as_bytes())[..16].to_owned();
        let dir = self.import_dir().join("snapshots").join(&id);
        let snap = Snapshot {
            id,
            dir: dir.clone(),
            root: root.path.clone(),
            sources,
            theme_files: root.themes.clone(),
        };
        if is_regular_file(&dir.join("snapshot.json")) {
            return Ok(snap);
        }
        let mut files = Vec::with_capacity(snap.sources.len());
        for src in &snap.sources {
            if src.bytes.len() > MAX_SOURCE_FILE_BYTES {
                continue;
            }
            if !write_atomic(&dir.join(&src.path), &src.bytes) {
                return Err(SnapshotError::Write);
            }
            let decoded = decode_settings_text(&src.bytes, CURRENT_READ_BY, None);
            let mut f = JsonMap::new();
            f.insert("path".to_owned(), JsonValue::String(src.path.clone()));
            f.insert("sha256".to_owned(), JsonValue::String(src.sha256.clone()));
            f.insert(
                "size".to_owned(),
                JsonValue::Number((src.bytes.len() as u64).into()),
            );
            f.insert(
                "encoding".to_owned(),
                JsonValue::String(if decoded.evidence.decoded {
                    decoded.evidence.interpretation
                } else {
                    "undecided".to_owned()
                }),
            );
            f.insert(
                "bom".to_owned(),
                JsonValue::Bool(decoded.evidence.utf8_bom || decoded.evidence.utf16_bom),
            );
            if let Some(text) = decoded.text {
                let first_line = text.split('\n').next().unwrap_or("");
                f.insert(
                    "header".to_owned(),
                    JsonValue::String(first_line.to_owned()),
                );
            }
            files.push(JsonValue::Object(f));
        }
        let mut meta = JsonMap::new();
        meta.insert(
            "root".to_owned(),
            JsonValue::String(path_to_slash_string(&snap.root)),
        );
        meta.insert("files".to_owned(), JsonValue::Array(files));
        meta.insert(
            "themes".to_owned(),
            JsonValue::Array(
                snap.theme_files
                    .iter()
                    .cloned()
                    .map(JsonValue::String)
                    .collect(),
            ),
        );
        let json_bytes = serde_json::to_vec_pretty(&JsonValue::Object(meta))
            .map_err(|_| SnapshotError::Write)?;
        if !write_atomic(&dir.join("snapshot.json"), &json_bytes) {
            return Err(SnapshotError::Write);
        }
        Ok(snap)
    }

    /// Returns `true` when every file in `snapshot` still has the same hash and no file was added.
    pub fn sources_unchanged(snapshot: &Snapshot) -> bool {
        for src in &snapshot.sources {
            if !is_safe_relative_path(&src.path) {
                return false;
            }
            let path = snapshot.root.join(&src.path);
            let Some(bytes) = read_to_one_past(&path, MAX_SOURCE_FILE_BYTES) else {
                return false;
            };
            if sha256_hex(&bytes) != src.sha256 {
                return false;
            }
        }
        Self::inspect_root(&snapshot.root)
            .is_some_and(|now| now.files.len() == snapshot.sources.len())
    }

    /// Returns the currently materialized settings and tracked collection files on disk.
    pub fn live_profile(&self) -> Profile {
        let mut profile = Profile::default();
        for def in SETTING_DEFINITIONS {
            if self.settings.is_set(def.id) {
                profile
                    .values
                    .insert(def.id.to_owned(), self.settings.value(def.id));
            }
        }
        let seeded = self.seeded_dictionaries();
        for rel in collection_paths(&self.disk_path("Dictionary"), &seeded) {
            if let Some(bytes) = read_bounded(&self.disk_path(&rel), MAX_SOURCE_FILE_BYTES) {
                profile.files.insert(rel, bytes);
            }
        }
        profile
    }

    /// Returns the effective destination: the waiting generation, or its waiting files, when
    /// pending, else the live one.
    pub fn destination(&self) -> Destination {
        let m = self.read_manifest();
        let live = self.live_profile();
        if m.active == 0 {
            return self.destination_of(&live);
        }
        let is_live = self.live_generation() == m.active;
        let unwritten = self.unwritten_files(m.active);
        if is_live && unwritten.is_empty() {
            return self.destination_of(&live);
        }
        let Some(target) = self.target_of(m, &live) else {
            return self.destination_of(&live);
        };
        if !is_live {
            return self.destination_of(&target);
        }
        let mut effective = live;
        let waiting = target.files.into_iter();
        effective
            .files
            .extend(waiting.filter(|(rel, _)| unwritten.contains(rel)));
        self.destination_of(&effective)
    }

    fn target_of(&self, m: Manifest, live: &Profile) -> Option<Profile> {
        let g = self.read_generation(m.active)?;
        Some(if m.rollback {
            g.profile
        } else {
            merged(&g.base, &g.profile, live, self.settings.defaults())
        })
    }

    /// Content hash of the effective destination profile used to detect stale reviews.
    pub fn revision(&self) -> String {
        profile_hash(&profile_of(&self.destination()))
    }

    /// Receipt recorded for the active generation, if any.
    pub fn active_receipt(&self) -> Option<Receipt> {
        let m = self.read_manifest();
        if m.active == 0 {
            return None;
        }
        self.read_generation(m.active).and_then(|g| g.receipt)
    }

    /// Currently active generation number, or `0` if none has been activated.
    pub fn active_generation(&self) -> i32 {
        self.read_manifest().active
    }

    /// Previous generation number available for rollback, or `0` if none exists.
    pub fn previous_generation(&self) -> i32 {
        self.read_manifest().previous
    }

    /// Whether an activated generation, or a file of it that couldn't be written, waits for the
    /// next start.
    pub fn pending(&self) -> bool {
        let m = self.read_manifest();
        m.active > 0
            && (self.live_generation() != m.active || !self.unwritten_files(m.active).is_empty())
    }

    /// Whether a previous generation is available to roll back to.
    pub fn can_roll_back(&self) -> bool {
        self.previous_generation() > 0
    }

    /// Paths of incomplete generation directories lacking a `complete` marker.
    pub fn incomplete_staging(&self) -> Vec<PathBuf> {
        let dir = self.import_dir().join("generations");
        let mut out = Vec::new();
        for name in sorted_subdir_names(&dir) {
            let gen_dir = dir.join(&name);
            if !is_regular_file(&gen_dir.join("complete")) {
                out.push(gen_dir);
            }
        }
        out
    }

    /// Stages `chosen` rows from `plan` into a new generation and updates the manifest.
    pub fn activate(
        &self,
        plan: &Plan,
        chosen: &BTreeSet<String>,
        snapshot: &Snapshot,
        plan_revision: &str,
    ) -> StoreResult {
        if !Self::sources_unchanged(snapshot) {
            return StoreResult::StaleSources;
        }
        if self.revision() != plan_revision {
            return StoreResult::StaleDestination;
        }
        let dest = self.destination();
        let current = profile_of(&dest);
        let imported = apply_plan(plan, chosen, &dest);
        if imported == current {
            return StoreResult::NoChange;
        }

        let before = self.read_manifest();
        let mut number = self.next_generation_number();
        let mut previous = before.active;
        let active = if before.active > 0 {
            self.read_generation(before.active)
        } else {
            None
        };
        let active_is_current = active.as_ref().is_some_and(|g| g.profile == current);
        if !active_is_current {
            if self.should_fail(Step::Backup) {
                return StoreResult::StagingFailed;
            }
            let backup = Generation {
                profile: current.clone(),
                base: current,
                receipt: active.and_then(|g| g.receipt),
            };
            if !self.stage(number, &backup) {
                return StoreResult::StagingFailed;
            }
            previous = number;
            number += 1;
        }
        let mut receipt = receipt_of(plan, chosen, &self.profile_name);
        receipt.root = path_to_slash_string(&snapshot.root);
        let generation = Generation {
            profile: imported,
            // MUST KILL: base is the live profile, not destination(), so a pending import merges in
            base: self.live_profile(),
            receipt: Some(receipt),
        };
        if !self.stage(number, &generation) {
            return StoreResult::StagingFailed;
        }
        let manifest = Manifest {
            active: number,
            previous,
            rollback: false,
        };
        if !self.write_manifest(manifest) {
            return StoreResult::StagingFailed;
        }
        StoreResult::Activated
    }

    /// Setting IDs and tracked file paths changed since the active generation.
    pub fn edits_since_activation(&self) -> Vec<String> {
        let m = self.read_manifest();
        if m.active == 0 {
            return Vec::new();
        }
        let Some(g) = self.read_generation(m.active) else {
            return Vec::new();
        };
        let now = profile_of(&self.destination());
        let mut out = Vec::new();
        let mut keys = BTreeSet::new();
        for key in g.profile.values.keys().chain(now.values.keys()) {
            keys.insert(key.clone());
        }
        for key in keys {
            if g.profile.values.get(&key) != now.values.get(&key) {
                out.push(key);
            }
        }
        let mut files = BTreeSet::new();
        for key in g.profile.files.keys().chain(now.files.keys()) {
            files.insert(key.clone());
        }
        for key in files {
            if g.profile.files.get(&key) != now.files.get(&key) {
                out.push(key);
            }
        }
        out
    }

    /// Setting IDs and tracked file paths modified since staging that will override the waiting import.
    pub fn edits_kept_over_import(&self) -> Vec<String> {
        let m = self.read_manifest();
        if m.active == 0 || m.rollback || self.live_generation() == m.active {
            return Vec::new();
        }
        let Some(g) = self.read_generation(m.active) else {
            return Vec::new();
        };
        kept_against(
            &g.base,
            &g.profile,
            &self.live_profile(),
            self.settings.defaults(),
        )
    }

    /// Schedules a rollback to the previous complete generation for the next start.
    pub fn rollback(&self) -> StoreResult {
        let m = self.read_manifest();
        if m.previous == 0 || self.read_generation(m.previous).is_none() {
            return StoreResult::NothingToRollBack;
        }
        let mut back = Manifest {
            active: m.previous,
            previous: 0,
            rollback: true,
        };
        let dir = self.import_dir().join("generations");
        for name in sorted_subdir_names(&dir) {
            if let Ok(n) = name.parse::<i32>()
                && n > 0
                && n < m.previous
                && self.read_generation(n).is_some()
            {
                back.previous = back.previous.max(n);
            }
        }
        if !self.write_manifest(back) {
            return StoreResult::StagingFailed;
        }
        StoreResult::Activated
    }

    /// Materializes a pending generation at startup; returns `true` when anything was applied.
    /// Files that can't be written are tried again at the next start.
    pub fn recover(&mut self) -> bool {
        let m = self.read_manifest();
        if m.active == 0 {
            return false;
        }
        let is_live = self.live_generation() == m.active;
        let unwritten = self.unwritten_files(m.active);
        if is_live && unwritten.is_empty() {
            return false;
        }
        let Some(mut target) = self.target_of(m, &self.live_profile()) else {
            return false;
        };
        if is_live {
            target.files.retain(|rel, _| unwritten.contains(rel));
        } else {
            self.materialize_settings(&target);
        }
        let left = self.write_files(&target);
        if self.set_unwritten_files(m.active, &left) {
            self.set_live_generation(m.active);
        }
        !is_live || left.len() < unwritten.len()
    }

    fn should_fail(&self, step: Step) -> bool {
        self.fail_at.as_ref().is_some_and(|f| f(step))
    }

    fn destination_of(&self, profile: &Profile) -> Destination {
        let mut dest = Destination {
            values: profile.values.clone(),
            files: BTreeMap::new(),
            bundled_dictionaries: BTreeSet::new(),
            windows_host: cfg!(windows),
            defaults: self.settings.defaults(),
            path_exists: Some(Box::new(|path: &str| Path::new(path).exists())),
            macro_problem: self.macro_problem.as_ref().map(|cb| {
                let cb = Arc::clone(cb);
                Box::new(move |alias: &str| cb(alias)) as crate::plan::MacroProblemFn
            }),
            renderer_installed: self.renderer_installed.as_ref().map(|cb| {
                let cb = Arc::clone(cb);
                Box::new(move |name: &str| cb(name)) as crate::plan::RendererInstalledFn
            }),
        };
        for (path, bytes) in &profile.files {
            dest.files.insert(
                path.clone(),
                DestinationFile {
                    sha256: sha256_hex(bytes),
                    bytes: bytes.clone(),
                },
            );
        }
        if let Some(bundled) = self.bundled_dictionary_dir() {
            for name in sorted_matching_files(&bundled, |name| name.ends_with(".dic")) {
                if let Some(stem) = name.strip_suffix(".dic") {
                    dest.bundled_dictionaries.insert(stem.to_owned());
                }
            }
        }
        dest
    }

    fn bundled_dictionary_dir(&self) -> Option<PathBuf> {
        if let Some(dir) = &self.bundled_dictionary_folder {
            return Some(dir.clone());
        }
        self.app_dir.as_ref().map(|dir| dir.join("Dictionary"))
    }

    fn seeded_dictionaries(&self) -> BTreeSet<String> {
        let Some(dict_dir) = &self.dictionary_folder else {
            return BTreeSet::new();
        };
        let Some(bundled_dir) = self.bundled_dictionary_dir() else {
            return BTreeSet::new();
        };
        seeded_copies_in(dict_dir, &bundled_dir)
    }

    fn disk_path(&self, path: &str) -> PathBuf {
        if let Some(dict_dir) = &self.dictionary_folder {
            if path == "Dictionary" {
                return dict_dir.clone();
            }
            if let Some(rest) = path.strip_prefix("Dictionary/") {
                return dict_dir.join(rest);
            }
        }
        self.folder.join(path)
    }

    fn read_manifest(&self) -> Manifest {
        let Some(bytes) = read_bounded(
            &self.import_dir().join("manifest.json"),
            MAX_SOURCE_FILE_BYTES,
        ) else {
            return Manifest::default();
        };
        let Ok(JsonValue::Object(obj)) = serde_json::from_slice::<JsonValue>(&bytes) else {
            return Manifest::default();
        };
        Manifest {
            active: obj.get("active").and_then(JsonValue::as_i64).unwrap_or(0) as i32,
            previous: obj.get("previous").and_then(JsonValue::as_i64).unwrap_or(0) as i32,
            rollback: obj
                .get("rollback")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
        }
    }

    fn write_manifest(&self, manifest: Manifest) -> bool {
        if self.should_fail(Step::Manifest) {
            return false;
        }
        let mut obj = JsonMap::new();
        obj.insert(
            "active".to_owned(),
            JsonValue::Number(manifest.active.into()),
        );
        obj.insert(
            "previous".to_owned(),
            JsonValue::Number(manifest.previous.into()),
        );
        obj.insert("rollback".to_owned(), JsonValue::Bool(manifest.rollback));
        obj.insert(
            "profile".to_owned(),
            JsonValue::String(self.profile_name.clone()),
        );
        let Ok(bytes) = serde_json::to_vec_pretty(&JsonValue::Object(obj)) else {
            return false;
        };
        write_atomic(&self.import_dir().join("manifest.json"), &bytes)
    }

    fn live_generation(&self) -> i32 {
        let Some(bytes) = read_bounded(&self.import_dir().join("live"), 64) else {
            return 0;
        };
        std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0)
    }

    fn set_live_generation(&self, number: i32) {
        let _ = write_atomic(
            &self.import_dir().join("live"),
            number.to_string().as_bytes(),
        );
    }

    fn unwritten_files(&self, generation: i32) -> BTreeSet<String> {
        let path = self.import_dir().join("unwritten");
        let text = read_bounded(&path, MAX_SOURCE_FILE_BYTES)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default();
        let mut lines = text.lines();
        if lines.next() != Some(generation.to_string().as_str()) {
            return BTreeSet::new();
        }
        lines.map(str::to_owned).collect()
    }

    fn set_unwritten_files(&self, generation: i32, files: &BTreeSet<String>) -> bool {
        let path = self.import_dir().join("unwritten");
        if files.is_empty() {
            return !path.exists() || fs::remove_file(&path).is_ok();
        }
        let mut text = generation.to_string();
        for rel in files {
            text.push('\n');
            text.push_str(rel);
        }
        write_atomic(&path, text.as_bytes())
    }

    fn read_generation(&self, number: i32) -> Option<Generation> {
        if number <= 0 {
            return None;
        }
        let dir = self
            .import_dir()
            .join("generations")
            .join(number.to_string());
        if !is_regular_file(&dir.join("complete")) {
            return None;
        }
        let bytes = read_bounded(&dir.join("profile.json"), MAX_SOURCE_FILE_BYTES)?;
        let JsonValue::Object(obj) = serde_json::from_slice::<JsonValue>(&bytes).ok()? else {
            return None;
        };
        let mut profile = read_profile(&dir, &obj, "profile")?;
        let mut base = read_profile(&dir, &obj, "base")?;
        for removed in ["Rules.txt", "rules.toml"] {
            profile.files.remove(removed);
            base.files.remove(removed);
        }
        let receipt = obj
            .get("receipt")
            .and_then(JsonValue::as_object)
            .map(receipt_from_json);
        Some(Generation {
            profile,
            base,
            receipt,
        })
    }

    fn next_generation_number(&self) -> i32 {
        let mut next = 1i32;
        let dir = self.import_dir().join("generations");
        for name in sorted_subdir_names(&dir) {
            if let Ok(n) = name.parse::<i32>() {
                next = next.max(n.saturating_add(1));
            }
        }
        next
    }

    fn stage(&self, number: i32, generation: &Generation) -> bool {
        let dir = self
            .import_dir()
            .join("generations")
            .join(number.to_string());
        let mut obj = JsonMap::new();
        if fs::create_dir_all(&dir).is_err()
            || !write_profile(&dir, &generation.profile, &mut obj, "profile")
        {
            return false;
        }
        if self.should_fail(Step::Files) {
            return false;
        }
        if !write_profile(&dir, &generation.base, &mut obj, "base") {
            return false;
        }
        if let Some(receipt) = &generation.receipt {
            obj.insert("receipt".to_owned(), receipt_to_json(receipt));
        }
        if self.should_fail(Step::Profile) {
            return false;
        }
        let Ok(bytes) = serde_json::to_vec_pretty(&JsonValue::Object(obj)) else {
            return false;
        };
        if !write_atomic(&dir.join("profile.json"), &bytes) {
            return false;
        }
        if self.should_fail(Step::Complete) {
            return false;
        }
        write_atomic(&dir.join("complete"), b"")
    }

    fn materialize_settings(&mut self, profile: &Profile) {
        for def in SETTING_DEFINITIONS {
            if let Some(value) = profile.values.get(def.id) {
                self.settings.set(def.id, value.clone());
            } else if self.settings.is_set(def.id) {
                self.settings.reset(def.id);
            }
        }
        self.settings.sync();

        let seeded = self.seeded_dictionaries();
        for rel in collection_paths(&self.disk_path("Dictionary"), &seeded) {
            if !profile.files.contains_key(&rel) && tracked_collection(&rel) {
                let target = self.disk_path(&rel);
                if is_regular_file(&target) {
                    let _ = fs::remove_file(&target);
                }
            }
        }
    }

    fn write_files(&self, profile: &Profile) -> BTreeSet<String> {
        profile
            .files
            .iter()
            .filter(|(rel, _)| tracked_collection(rel) && is_safe_relative_path(rel))
            .filter(|(rel, bytes)| !write_atomic(&self.disk_path(rel), bytes))
            .map(|(rel, _)| rel.clone())
            .collect()
    }
}
