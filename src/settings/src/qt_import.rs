use crate::convert::{convert, parse_integer};
use crate::definitions::SETTING_DEFINITIONS;
use crate::files::{FORMAT_VERSION, FileStorage, SettingsFile};
use crate::migrations::{
    AUTOMATION_HOTKEYS_SETTING, FOLDED_SETTINGS, GRID_TAGS_MODE_SETTING,
    INTERIM_AUTOMATION_HOTKEYS_GROUP, INTERIM_KEYS, INTERIM_SHIFT_OPTION_BITS, RENAMED_SETTINGS,
    RETIRED_HIDE_TAGS_SETTING, RETIRED_SETTINGS, fold_into, grid_tags_mode_of_hide_tags,
};
use crate::owned_file::{
    Conversion, FileProblem, ParseFailure, convert_once, read_owned_file, write_file_atomically,
};
use crate::schema::{SettingDisposition, find_setting};
use crate::settings::Defaults;
use crate::storage::SettingsStorage;
use crate::user_folder::UserFolder;
use crate::value::{SettingType, SettingValue};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// One entry parsed from a Qt `QSettings::IniFormat` file (`hikari.ini`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IniValue {
    Scalar(String),
    List(Vec<String>),
}

impl IniValue {
    pub fn as_scalar(&self) -> String {
        match self {
            Self::Scalar(s) => s.clone(),
            Self::List(list) => list.join(", "),
        }
    }

    pub fn as_list(&self) -> Vec<String> {
        match self {
            Self::Scalar(s) if s.is_empty() => Vec::new(),
            Self::Scalar(s) => vec![s.clone()],
            Self::List(list) => list.clone(),
        }
    }

    pub fn as_bool(&self) -> bool {
        match convert(&SettingValue::Text(self.as_scalar()), SettingType::Bool) {
            SettingValue::Bool(b) => b,
            _ => false,
        }
    }

    pub fn as_i64(&self) -> i64 {
        parse_integer(&self.as_scalar()).unwrap_or(0)
    }

    pub fn to_setting_value(&self, setting_type: SettingType) -> SettingValue {
        match setting_type {
            SettingType::Bool => SettingValue::Bool(self.as_bool()),
            SettingType::Int => SettingValue::Int(self.as_i64()),
            SettingType::String => SettingValue::Text(self.as_scalar()),
            SettingType::StringList => SettingValue::List(self.as_list()),
        }
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn unescape_ini_key(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn unescape_ini_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('0') => out.push('\0'),
            Some('x') => {
                let mut hex = String::new();
                while hex.len() < 4 && chars.peek().is_some_and(|ch| ch.is_ascii_hexdigit()) {
                    if let Some(d) = chars.next() {
                        hex.push(d);
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16)
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

fn parse_ini_value(raw: &str) -> Option<IniValue> {
    let trimmed = raw.trim();
    if trimmed == "@Invalid()" || trimmed.starts_with("@Variant(") {
        return None;
    }
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        let mut inside_only_one = true;
        let mut escaped = false;
        for ch in trimmed[1..trimmed.len() - 1].chars() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                inside_only_one = false;
                break;
            }
        }
        if inside_only_one {
            return Some(IniValue::Scalar(unescape_ini_string(
                &trimmed[1..trimmed.len() - 1],
            )));
        }
    }
    let mut items = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut saw_comma = false;
    for ch in trimmed.chars() {
        if escaped {
            current.push('\\');
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if ch == ',' && !in_quotes {
            saw_comma = true;
            items.push(unescape_ini_string(current.trim()));
            current.clear();
            continue;
        }
        current.push(ch);
    }
    if escaped {
        current.push('\\');
    }
    if saw_comma {
        items.push(unescape_ini_string(current.trim()));
        Some(IniValue::List(items))
    } else {
        Some(IniValue::Scalar(unescape_ini_string(trimmed)))
    }
}

/// Parses a Qt `QSettings::IniFormat` file into `<section>/<key>` entries.
pub fn parse_qt_ini(text: &str) -> BTreeMap<String, IniValue> {
    let mut out = BTreeMap::new();
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            let raw_section = unescape_ini_key(trimmed[1..trimmed.len() - 1].trim());
            section = if raw_section == "General" {
                String::new()
            } else {
                raw_section
            };
            continue;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = unescape_ini_key(raw_key.trim());
        if key.is_empty() {
            continue;
        }
        let full_key = if section.is_empty() {
            key
        } else {
            format!("{section}/{key}")
        };
        if let Some(value) = parse_ini_value(raw_val) {
            out.insert(full_key, value);
        }
    }
    out
}

fn target_ini_key(id: &str) -> Option<String> {
    let setting = find_setting(id)?;
    Some(format!("{}/{}", setting.scope.name(), setting.id))
}

/// Applies all pre-rewrite `hikari.ini` migrations (retired, renamed, folded, hideTags, interim).
pub fn migrate_qt_ini(ini: &mut BTreeMap<String, IniValue>) {
    for &id in RETIRED_SETTINGS {
        for scope in ["profile", "workspace"] {
            ini.remove(&format!("{scope}/{id}"));
        }
    }
    for renamed in RENAMED_SETTINGS {
        let Some(to) = target_ini_key(renamed.to) else {
            continue;
        };
        let scope = to.split('/').next().unwrap_or("profile");
        let from = format!("{scope}/{}", renamed.from);
        if let Some(val) = ini.remove(&from)
            && !ini.contains_key(&to)
        {
            ini.insert(to, val);
        }
    }
    for folded in FOLDED_SETTINGS {
        let from = format!("profile/{}", folded.from);
        let Some(val) = ini.remove(&from) else {
            continue;
        };
        let Some(to) = target_ini_key(folded.to) else {
            continue;
        };
        let current = ini.get(&to).map(IniValue::as_list).unwrap_or_default();
        let updated = fold_into(current, folded, &val.as_scalar());
        ini.insert(to, IniValue::List(updated));
    }
    let hide_tags_key = format!("profile/{RETIRED_HIDE_TAGS_SETTING}");
    if let Some(hide_val) = ini.remove(&hide_tags_key)
        && let Some(mode_key) = target_ini_key(GRID_TAGS_MODE_SETTING)
        && !ini.contains_key(&mode_key)
    {
        let swap = target_ini_key("grid.tagsSwapCharacter")
            .and_then(|k| ini.get(&k))
            .map(IniValue::as_scalar);
        let mode = grid_tags_mode_of_hide_tags(hide_val.as_bool(), swap.as_deref());
        ini.insert(mode_key, IniValue::Scalar((mode as i64).to_string()));
    }
    let schema = ini
        .get("registry/schema")
        .map(IniValue::as_i64)
        .unwrap_or(0);
    if schema >= 1 {
        return;
    }
    for interim in INTERIM_KEYS {
        if let Some(val) = ini.remove(interim.key)
            && let Some(to) = target_ini_key(interim.setting)
            && !ini.contains_key(&to)
        {
            ini.insert(to, val);
        }
    }
    let mut shift_options = 0i64;
    let mut any_bit = false;
    for bit in INTERIM_SHIFT_OPTION_BITS {
        if let Some(val) = ini.remove(bit.key) {
            any_bit = true;
            if val.as_bool() {
                shift_options |= bit.bit;
            }
        }
    }
    if any_bit
        && let Some(to) = target_ini_key("shiftTimes.options")
        && !ini.contains_key(&to)
    {
        ini.insert(to, IniValue::Scalar(shift_options.to_string()));
    }
    let group_prefix = format!("{INTERIM_AUTOMATION_HOTKEYS_GROUP}/");
    let matching: Vec<String> = ini
        .keys()
        .filter(|k| k.starts_with(&group_prefix) && !k[group_prefix.len()..].contains('/'))
        .cloned()
        .collect();
    let mut macro_rows = Vec::new();
    for key in matching {
        if let Some(val) = ini.remove(&key) {
            let parts = val.as_list();
            let p0 = parts.first().map(String::as_str).unwrap_or("");
            let p1 = parts.get(1).map(String::as_str).unwrap_or("");
            let p2 = parts.get(2).map(String::as_str).unwrap_or("");
            let id = &key[group_prefix.len()..];
            macro_rows.push(format!("{id}\t{p0}\t{p1}\t{p2}"));
        }
    }
    if !macro_rows.is_empty()
        && let Some(to) = target_ini_key(AUTOMATION_HOTKEYS_SETTING)
        && !ini.contains_key(&to)
    {
        ini.insert(to, IniValue::List(macro_rows));
    }
}

/// Options for one-way Qt-era profile import.
#[derive(Debug, Clone)]
pub struct QtImportOptions {
    pub source_config: PathBuf,
    pub source_data: Option<PathBuf>,
    pub target: UserFolder,
    pub defaults: Defaults,
    pub copy_subfolders: bool,
}

impl QtImportOptions {
    pub fn new(source_config: PathBuf, target: UserFolder) -> Self {
        Self {
            source_config,
            source_data: None,
            target,
            defaults: Defaults::default(),
            copy_subfolders: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QtImportOutcome {
    AlreadyImported,
    NothingToImport,
    Imported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QtImportReport {
    pub outcome: QtImportOutcome,
    pub imported_settings: usize,
    pub converted_ini: bool,
    pub copied_paths: Vec<PathBuf>,
    pub skipped_existing: Vec<PathBuf>,
    pub kept_back: Vec<PathBuf>,
    pub problems: Vec<FileProblem>,
}

impl QtImportReport {
    fn empty(outcome: QtImportOutcome) -> Self {
        Self {
            outcome,
            imported_settings: 0,
            converted_ini: false,
            copied_paths: Vec::new(),
            skipped_existing: Vec::new(),
            kept_back: Vec::new(),
            problems: Vec::new(),
        }
    }
}

fn apply_ini_into_storage(ini_text: &str, defaults: Defaults, storage: &mut FileStorage) -> usize {
    let mut ini = parse_qt_ini(ini_text);
    migrate_qt_ini(&mut ini);
    let mut count = 0usize;
    for setting in SETTING_DEFINITIONS {
        if setting.disposition == SettingDisposition::Excluded {
            continue;
        }
        let key = format!("{}/{}", setting.scope.name(), setting.id);
        if let Some(raw) = ini.get(&key) {
            let value = defaults.stored_value(setting, raw.to_setting_value(setting.setting_type));
            storage.write(setting, value);
            count += 1;
        }
    }
    count
}

fn copy_entry_non_destructive(
    source: &Path,
    target: &Path,
    stay: &[PathBuf],
    report: &mut QtImportReport,
) {
    if stay.iter().any(|s| s == source) {
        report.kept_back.push(source.to_path_buf());
        return;
    }
    let Ok(meta) = fs::symlink_metadata(source) else {
        return;
    };
    if meta.is_dir() {
        let Ok(entries) = fs::read_dir(source) else {
            return;
        };
        let mut names: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        names.sort();
        for child in names {
            if let Some(name) = child.file_name() {
                copy_entry_non_destructive(&child, &target.join(name), stay, report);
            }
        }
        return;
    }
    if !meta.is_file() {
        return;
    }
    if target.exists() {
        report.skipped_existing.push(target.to_path_buf());
        return;
    }
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::copy(source, target).is_ok() {
        report.copied_paths.push(target.to_path_buf());
    }
}

fn is_settings_control_file(name: &str) -> bool {
    matches!(
        name,
        "settings.toml"
            | "hotkeys.toml"
            | "state.json"
            | "hikari.ini"
            | "hikari.ini.old"
            | ".settings.lock"
            | ".qt-imported"
            | ".old-folders"
            | ".bundled-files"
    )
}

fn copy_config_subfolders(source: &Path, target: &UserFolder, report: &mut QtImportReport) {
    let Ok(entries) = fs::read_dir(source) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_settings_control_file(name) {
            continue;
        }
        let dest = if name == "Dictionary" {
            target.dictionaries()
        } else if name == "Catalog" {
            target.catalogs()
        } else if name.starts_with("FontCatalogs") && name.ends_with(".txt") {
            target.catalogs().join(name)
        } else if name == "layouts.json" {
            target.presets().join(name)
        } else if name == "AudioCache" || name == "Indices" {
            target.cache().join(name)
        } else {
            target.root().join(name)
        };
        copy_entry_non_destructive(&path, &dest, &[], report);
    }
}

fn copy_data_subfolders(source: &Path, target: &UserFolder, report: &mut QtImportReport) {
    let Ok(entries) = fs::read_dir(source) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_settings_control_file(name) {
            continue;
        }
        if name == "Recovery" {
            copy_entry_non_destructive(&path, &target.recovery(), &[], report);
        } else if name.starts_with("HandedOn-") {
            copy_entry_non_destructive(&path, &target.cache().join(name), &[], report);
        } else if name == "Automation" && path.is_dir() {
            let Ok(auto_entries) = fs::read_dir(&path) else {
                continue;
            };
            let mut subs: Vec<PathBuf> = auto_entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .collect();
            subs.sort();
            for sub in subs {
                let Some(sub_name) = sub.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if sub_name != "automation" {
                    copy_entry_non_destructive(&sub, &target.root().join(sub_name), &[], report);
                    continue;
                }
                let Ok(script_entries) = fs::read_dir(&sub) else {
                    continue;
                };
                let mut parts: Vec<PathBuf> = script_entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .collect();
                parts.sort_by_key(
                    |p| match p.file_name().and_then(|n| n.to_str()).unwrap_or("") {
                        "autoload" => 0,
                        "Autoload" => 1,
                        "Include" => 2,
                        "include" => 3,
                        _ => 4,
                    },
                );
                for part in parts {
                    let Some(part_name) = part.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let lower = match part_name {
                        "Autoload" => "autoload",
                        "Include" => "include",
                        other => other,
                    };
                    let stay = match lower {
                        "include" => vec![
                            part.join("l0/DependencyControl.moon"),
                            part.join("l0/DependencyControl"),
                        ],
                        "autoload" => vec![part.join("l0.DependencyControl.Toolbox.moon")],
                        _ => Vec::new(),
                    };
                    copy_entry_non_destructive(
                        &part,
                        &target.automation().join(lower),
                        &stay,
                        report,
                    );
                }
            }
        } else {
            copy_entry_non_destructive(&path, &target.root().join(name), &[], report);
        }
    }
}

fn has_any_entries(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .and_then(|mut it| it.next())
        .is_some()
}

/// Performs a one-way, idempotent import from a Qt-era HikariSub profile (`settings.toml` /
/// `hotkeys.toml` / `state.json` or legacy `hikari.ini`, plus user subfolders) into
/// `options.target`.
pub fn import_qt_profile(options: &QtImportOptions) -> QtImportReport {
    let marker = options.target.qt_import_marker();
    if marker.exists() {
        return QtImportReport::empty(QtImportOutcome::AlreadyImported);
    }

    let source_has_config =
        options.source_config.is_dir() && has_any_entries(&options.source_config);
    let source_data = options
        .source_data
        .as_deref()
        .filter(|d| *d != options.source_config.as_path() && d.is_dir() && has_any_entries(d));

    if !source_has_config && source_data.is_none() {
        return QtImportReport::empty(QtImportOutcome::NothingToImport);
    }

    let mut report = QtImportReport::empty(QtImportOutcome::Imported);
    let in_place = options.source_config == options.target.root();

    let src_settings = options
        .source_config
        .join(SettingsFile::Settings.file_name());
    let src_hotkeys = options
        .source_config
        .join(SettingsFile::Hotkeys.file_name());
    let src_state = options.source_config.join(SettingsFile::State.file_name());
    let src_ini = options.source_config.join("hikari.ini");
    let has_modern_files = src_settings.exists() || src_hotkeys.exists() || src_state.exists();

    if in_place {
        if !src_settings.exists() && src_ini.exists() {
            let Some(ini_text) = read_owned_file(&src_ini) else {
                report.problems.push(FileProblem {
                    file: src_ini,
                    kept_as: None,
                    failure: ParseFailure {
                        line: 0,
                        column: 0,
                        message: String::from("It could not be read."),
                    },
                });
                return report;
            };
            let mut storage = FileStorage::open(options.target.root());
            report.imported_settings =
                apply_ini_into_storage(&ini_text, options.defaults, &mut storage);
            storage.mark_all_dirty();
            let conv = convert_once(&src_settings, &src_ini, || {
                storage.flush_with_permissions(Some(&src_ini))
            });
            report.converted_ini = conv == Conversion::Converted;
            report.problems.extend(storage.problems().iter().cloned());
        } else if has_modern_files {
            let mut storage = FileStorage::open(options.target.root());
            report.imported_settings = SETTING_DEFINITIONS
                .iter()
                .filter(|s| {
                    s.disposition != SettingDisposition::Excluded && storage.read(s).is_some()
                })
                .count();
            if storage.is_dirty() {
                storage.flush();
            }
            report.problems.extend(storage.problems().iter().cloned());
        }
    } else {
        if has_modern_files {
            let source_storage = FileStorage::open(&options.source_config);
            report
                .problems
                .extend(source_storage.problems().iter().cloned());
            let mut target_storage = FileStorage::open(options.target.root());
            for setting in SETTING_DEFINITIONS {
                if setting.disposition == SettingDisposition::Excluded {
                    continue;
                }
                if let Some(value) = source_storage.read(setting) {
                    let stored = options.defaults.stored_value(setting, value);
                    target_storage.write(setting, stored);
                    report.imported_settings += 1;
                }
            }
            for ov in source_storage.hotkey_overrides() {
                target_storage.set_hotkey_override(&ov.window, &ov.action, &ov.shortcut);
            }
            target_storage.mark_all_dirty();
            target_storage.flush();
            report
                .problems
                .extend(target_storage.problems().iter().cloned());
        } else if src_ini.exists() {
            match read_owned_file(&src_ini) {
                Some(ini_text) => {
                    let mut target_storage = FileStorage::open(options.target.root());
                    report.imported_settings =
                        apply_ini_into_storage(&ini_text, options.defaults, &mut target_storage);
                    target_storage.mark_all_dirty();
                    report.converted_ini = target_storage.flush_with_permissions(Some(&src_ini));
                    report
                        .problems
                        .extend(target_storage.problems().iter().cloned());
                }
                None => {
                    report.problems.push(FileProblem {
                        file: src_ini,
                        kept_as: None,
                        failure: ParseFailure {
                            line: 0,
                            column: 0,
                            message: String::from("It could not be read."),
                        },
                    });
                    return report;
                }
            }
        }
        if options.copy_subfolders && source_has_config {
            copy_config_subfolders(&options.source_config, &options.target, &mut report);
        }
    }

    if options.copy_subfolders
        && let Some(data_dir) = source_data
    {
        copy_data_subfolders(data_dir, &options.target, &mut report);
    }

    let marker_text = format!("version = {FORMAT_VERSION}\n");
    let _ = write_file_atomically(&marker, marker_text.as_bytes(), None);
    report
}
