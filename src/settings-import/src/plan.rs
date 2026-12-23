use std::collections::{BTreeMap, BTreeSet};

use hikari_hotkeys::{
    AUDIO_COMMIT_ALT_ID, AUDIO_COMMIT_ID, AUDIO_NEXT_ID, FIRST_SCRIPT_HOTKEY_ID, Hotkey, HotkeyKey,
    HotkeyMap, HotkeyWindow, alias_of_legacy_name, default_hotkey, hotkey_alias_of, hotkey_id_of,
    hotkey_label_number, hotkey_lines, hotkey_symbol, hotkey_window_name, imported_action_id,
    invalid_hotkey_key, load_default_hotkeys, portable_keys, qt_keys_of_accel, read_hotkey_file,
    read_hotkey_lines_for_platform,
};
use hikari_settings::migrations::{
    AUDIO_HOTKEYS_SETTING, AUTOMATION_HOTKEYS_SETTING, HOTKEYS_SETTING, grid_tags_mode_of_hide_tags,
};
use hikari_settings::{
    Defaults, SETTING_DEFINITIONS, SettingDefinition, SettingDisposition, SettingType,
    SettingValue, convert, find_legacy_setting, find_setting,
};

use crate::aegisub::{
    AegisubHotkey, accel_of_aegisub_keys, aegisub_commands, aegisub_window,
    read_aegisub_hotkey_file,
};
use crate::config::{ConfigFile, ConfigRecord, TableMode, legacy_table, read_config_file};
use crate::decode::{
    CURRENT_READ_BY, Interpretation, MAX_SOURCE_FILE_BYTES, ReadBy, TextEvidence,
    decode_settings_text, is_safe_relative_path,
};
use crate::tables::{
    audio_default_keys, config_alias_of, is_colour_key, is_retired_option, main_default_keys,
    retired_action_reason, retired_option_reason,
};

/// Mapping schema version embedded in import plans and receipts.
pub const MAPPING_VERSION: i32 = 1;

/// Kind of legacy or Aegisub source file inspected during import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceKind {
    Config,
    AudioConfig,
    Hotkeys,
    AudioHotkeys,
    Rules,
    UserDictionary,
    Dictionary,
    AegisubHotkeys,
}

/// Known relative source file under a legacy HikariSub/Kainote or Aegisub root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownSource {
    pub kind: SourceKind,
    pub path: &'static str,
}

const KNOWN_SOURCES: &[KnownSource] = &[
    KnownSource {
        kind: SourceKind::Config,
        path: "Config/Config.txt",
    },
    KnownSource {
        kind: SourceKind::AudioConfig,
        path: "Config/AudioConfig.txt",
    },
    KnownSource {
        kind: SourceKind::Hotkeys,
        path: "Config/Hotkeys.txt",
    },
    KnownSource {
        kind: SourceKind::AudioHotkeys,
        path: "Config/AudioHotkeys.txt",
    },
    KnownSource {
        kind: SourceKind::Rules,
        path: "Config/Rules.txt",
    },
    KnownSource {
        kind: SourceKind::UserDictionary,
        path: "Dictionary/UserDic.udic",
    },
    KnownSource {
        kind: SourceKind::AegisubHotkeys,
        path: "hotkey.json",
    },
];

/// Returns all fixed relative source files looked for under a legacy or Aegisub root.
pub fn known_sources() -> &'static [KnownSource] {
    KNOWN_SOURCES
}

/// Raw snapshot bytes and hash for one discovered source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub kind: SourceKind,
    pub path: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

/// Category of one row in an import [`Plan`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RowKind {
    File,
    #[default]
    Setting,
    Shortcut,
    Macro,
    Collection,
}

/// Disposition classifying how a [`PlanRow`] is handled by the importer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Disposition {
    Read,
    #[default]
    Change,
    Unchanged,
    Missing,
    Superseded,
    Unresolved,
    Excluded,
    Retired,
}

/// Returns the lowercase wire name for a [`Disposition`].
pub const fn disposition_name(disposition: Disposition) -> &'static str {
    match disposition {
        Disposition::Read => "read",
        Disposition::Change => "change",
        Disposition::Unchanged => "unchanged",
        Disposition::Missing => "missing",
        Disposition::Superseded => "superseded",
        Disposition::Unresolved => "unresolved",
        Disposition::Excluded => "excluded",
        Disposition::Retired => "retired",
    }
}

/// One reviewable item in an import [`Plan`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanRow {
    pub id: String,
    pub kind: RowKind,
    pub source: String,
    pub source_key: String,
    pub raw: String,
    pub destination: String,
    pub value: Option<SettingValue>,
    pub current: Option<SettingValue>,
    pub disposition: Disposition,
    pub selectable: bool,
    pub proposed_import: bool,
    pub reason: String,
    pub unresolved_paths: Vec<String>,
    pub binding: Option<HotkeyKey>,
    pub files: Vec<String>,
}

/// Existing collection file present in the destination settings folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DestinationFile {
    pub bytes: Vec<u8>,
    pub sha256: String,
}

/// Host callback checking whether an imported path exists on this machine.
pub type PathExistsFn = Box<dyn Fn(&str) -> bool>;

/// Host callback reporting why a legacy macro alias cannot bind (empty if OK).
pub type MacroProblemFn = Box<dyn Fn(&str) -> String>;

/// Host callback checking whether a subtitle renderer is installed on this machine.
pub type RendererInstalledFn = Box<dyn Fn(&str) -> bool>;

/// Current destination profile state and host probes used when planning an import.
#[derive(Default)]
pub struct Destination {
    pub values: BTreeMap<String, SettingValue>,
    pub files: BTreeMap<String, DestinationFile>,
    pub bundled_dictionaries: BTreeSet<String>,
    pub windows_host: bool,
    pub defaults: Defaults,
    pub path_exists: Option<PathExistsFn>,
    pub macro_problem: Option<MacroProblemFn>,
    pub renderer_installed: Option<RendererInstalledFn>,
}

/// Recorded receipt of a completed import used to keep subsequent imports idempotent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub sources: Vec<(String, String)>,
    pub mapping_version: i32,
    pub destination_profile: String,
    pub imported: BTreeMap<String, SettingValue>,
    pub kept: BTreeSet<String>,
    pub root: String,
}

impl Default for Receipt {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            mapping_version: MAPPING_VERSION,
            destination_profile: String::new(),
            imported: BTreeMap::new(),
            kept: BTreeSet::new(),
            root: String::new(),
        }
    }
}

impl Receipt {
    /// Returns `true` when `self` and `other` share the same source hashes, mapping version, and profile name.
    pub fn same_identity(&self, other: &Self) -> bool {
        self.sources == other.sources
            && self.mapping_version == other.mapping_version
            && self.destination_profile == other.destination_profile
    }
}

/// Options controlling how [`build_plan`] decodes and evaluates source files.
pub struct PlanOptions<'a> {
    pub read_by: ReadBy,
    pub interpretation: Option<Interpretation>,
    pub theme_files: Vec<String>,
    pub previous: Option<&'a Receipt>,
}

impl Default for PlanOptions<'_> {
    fn default() -> Self {
        Self {
            read_by: CURRENT_READ_BY,
            interpretation: None,
            theme_files: Vec::new(),
            previous: None,
        }
    }
}

/// Planned diff between legacy/Aegisub sources and the current destination profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub rows: Vec<PlanRow>,
    pub sources: Vec<(String, String)>,
    pub files: BTreeMap<String, Vec<u8>>,
    pub ambiguous_encoding: bool,
    pub mapping_version: i32,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            sources: Vec::new(),
            files: BTreeMap::new(),
            ambiguous_encoding: false,
            mapping_version: MAPPING_VERSION,
        }
    }
}

impl Plan {
    /// Looks up the first row in the plan with stable identifier `id`.
    pub fn row(&self, id: &str) -> Option<&PlanRow> {
        self.rows.iter().find(|row| row.id == id)
    }
}

/// Complete profile values and collection file bytes produced by [`profile_of`] or [`apply_plan`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub values: BTreeMap<String, SettingValue>,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Returns `true` when `id` is a single-path setting checked for foreign/missing paths.
pub fn is_path_setting(id: &str) -> bool {
    matches!(
        id,
        "fonts.externalDirectory"
            | "fontCollector.directory"
            | "automation.scriptEditor"
            | "mux.mkvToolNixFolder"
    )
}

/// Returns `true` when `id` is a path-list setting checked for foreign/missing entries.
pub fn is_path_list_setting(id: &str) -> bool {
    matches!(
        id,
        "recent.subtitles"
            | "recent.video"
            | "recent.audio"
            | "recent.keyframes"
            | "recent.timecodes"
            | "findInSubs.recentPaths"
    )
}

/// Returns `true` when `path` belongs to the other OS family (drive/UNC on Linux, single leading `/` on Windows).
pub fn is_foreign_path(path: &str, windows_host: bool) -> bool {
    if path.is_empty() {
        return false;
    }
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let unc = path.starts_with(r"\\");
    if !windows_host {
        drive || unc
    } else {
        path.starts_with('/') && !path.starts_with("//")
    }
}

fn table_mode_of(id: &str) -> TableMode {
    match id {
        "find.recentFinds"
        | "find.recentReplacements"
        | "findInSubs.recentFilters"
        | "findInSubs.recentPaths"
        | "selectLines.recentSelections" => TableMode::ReturnEmptyAll,
        _ => TableMode::Strtok,
    }
}

fn is_plain_integer(s: &str) -> bool {
    let digits = s
        .strip_prefix('+')
        .or_else(|| s.strip_prefix('-'))
        .unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_number_label(label: &str) -> bool {
    let digits = label
        .strip_prefix('-')
        .or_else(|| label.strip_prefix('+'))
        .unwrap_or(label);
    digits.bytes().all(|b| b.is_ascii_digit())
}

fn labelled_action(label: &str, windows: bool) -> i32 {
    if is_number_label(label) {
        hotkey_label_number(label, windows)
    } else {
        hotkey_id_of(label).unwrap_or(0)
    }
}

fn same_keys(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let qa = qt_keys_of_accel(a);
    !qa.is_empty() && qa == qt_keys_of_accel(b)
}

fn effective_value(def: &SettingDefinition, destination: &Destination) -> SettingValue {
    match destination.values.get(def.id) {
        Some(stored) => convert(stored, def.setting_type),
        None => destination.defaults.value(def),
    }
}

struct OptionReading {
    value: SettingValue,
    problem: String,
    note: String,
}

fn read_option(
    def: &SettingDefinition,
    raw: &str,
    windows: bool,
    swap_character: Option<&str>,
) -> OptionReading {
    let mut r = OptionReading {
        value: SettingValue::Bool(false),
        problem: String::new(),
        note: String::new(),
    };
    match def.setting_type {
        SettingType::Bool => {
            r.value = SettingValue::Bool(raw == "true");
            if !raw.is_empty() && raw != "true" && raw != "false" {
                r.problem =
                    format!("legacy reads \"{raw}\" as false (GetBool, config.cpp:165-168)");
            }
        }
        SettingType::Int => {
            let n = i64::from(hotkey_label_number(raw, windows));
            r.value = SettingValue::Int(n);
            if !raw.is_empty() && !is_plain_integer(raw) {
                r.problem =
                    format!("not a whole number; legacy's wxAtoi reads {n} (config.cpp:186-191)");
            }
        }
        SettingType::String => {
            r.value = SettingValue::Text(raw.to_owned());
        }
        SettingType::StringList => {
            let entries = legacy_table(raw, table_mode_of(def.id));
            let is_table = raw.len() >= 4 && raw.starts_with("{\n") && raw.ends_with("\n}");
            if !raw.is_empty() && !is_table && raw != "{\n}" && raw != "{}" {
                r.problem = format!(
                    "not a brace table; legacy's GetTable reads {} entries from it (config.cpp:753-765)",
                    entries.len()
                );
            }
            r.value = SettingValue::List(entries);
        }
    }
    if def.legacy_key == "AUDIO_SPECTRUM_NON_LINEAR_ON" {
        r.value = SettingValue::Int(i64::from(raw == "true"));
        r.problem = if raw.is_empty() || raw == "true" || raw == "false" {
            String::new()
        } else {
            format!("legacy reads \"{raw}\" as false (GetBool, config.cpp:165-168)")
        };
    }
    if def.legacy_key == "GRID_HIDE_TAGS" {
        r.value =
            SettingValue::Int(grid_tags_mode_of_hide_tags(raw == "true", swap_character) as i64);
        r.problem = if raw.is_empty() || raw == "true" || raw == "false" {
            String::new()
        } else {
            format!("legacy reads \"{raw}\" as false (GetBool, config.cpp:165-168)")
        };
    }
    if def.legacy_key == "PROGRAM_LANGUAGE" && (raw == "0" || raw == "1") {
        r.value = SettingValue::Text(String::new());
        r.note = format!(
            "legacy reads the language \"{raw}\" as none at startup (hikarisubApp.cpp:331-336)"
        );
    }
    r
}

fn source_at(path: &str, line: usize) -> String {
    if line > 0 {
        format!("{path}:{line}")
    } else {
        path.to_owned()
    }
}

fn evidence_text(e: &TextEvidence) -> String {
    if !e.decoded {
        return if e.utf8_bom {
            "a UTF-8 BOM before bytes that are not UTF-8".to_owned()
        } else {
            "not UTF-8: choose how to read it".to_owned()
        };
    }
    let mut out = e.interpretation.clone();
    if e.utf8_bom || e.utf16_bom {
        out.push_str(" with a BOM");
    }
    out
}

fn line_end_note(e: &TextEvidence, read_by: ReadBy) -> &'static str {
    if !e.crlf || read_by != ReadBy::Linux {
        return "";
    }
    "; CRLF read as LF on every platform (O3-linux-crlf-blocks): the Linux build kept each '\\r' and dropped the brace tables (config.cpp:129-145)"
}

fn append_reason(reason: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    if !reason.is_empty() {
        reason.push_str("; ");
    }
    reason.push_str(text);
}

fn propose(
    row: &mut PlanRow,
    current_is_users: bool,
    options: &PlanOptions<'_>,
    identity: &Receipt,
) {
    row.selectable = true;
    row.proposed_import = !current_is_users;
    if current_is_users {
        append_reason(
            &mut row.reason,
            "your current value is kept unless you choose to import",
        );
    }
    let Some(previous) = options.previous else {
        return;
    };
    if previous.mapping_version != MAPPING_VERSION {
        return;
    }
    if let Some(prev_val) = previous.imported.get(&row.id) {
        if row.current.as_ref() == Some(prev_val) {
            row.proposed_import = true;
        } else {
            row.proposed_import = false;
            append_reason(&mut row.reason, "changed since the last import; kept");
        }
    } else if previous.kept.contains(&row.id) && previous.same_identity(identity) {
        row.proposed_import = false;
    }
}

fn build_current_hotkey_map(destination: &Destination, windows: bool) -> HotkeyMap {
    let mut map = HotkeyMap::new();
    let read_lines = |id: &str| -> Option<Vec<String>> {
        destination
            .values
            .get(id)
            .map(|val| match convert(val, SettingType::StringList) {
                SettingValue::List(list) => list,
                _ => Vec::new(),
            })
    };
    if let Some(main) = read_lines(HOTKEYS_SETTING) {
        read_hotkey_lines_for_platform(&mut map, &main, windows);
    } else {
        load_default_hotkeys(&mut map, false);
    }
    if let Some(audio) = read_lines(AUDIO_HOTKEYS_SETTING) {
        read_hotkey_lines_for_platform(&mut map, &audio, windows);
    } else {
        load_default_hotkeys(&mut map, true);
    }
    map
}

fn make_file_row(s: &SourceFile, disposition: Disposition, raw: String, reason: String) -> PlanRow {
    PlanRow {
        id: format!("file:{}", s.path),
        kind: RowKind::File,
        source: s.path.clone(),
        source_key: s.path.clone(),
        raw,
        destination: String::new(),
        disposition,
        reason,
        ..PlanRow::default()
    }
}

/// Builds a complete, reviewable import [`Plan`] comparing `sources` against `destination`.
pub fn build_plan(
    sources: &[SourceFile],
    destination: &Destination,
    options: &PlanOptions<'_>,
) -> Plan {
    let mut plan = Plan::default();
    let windows = options.read_by == ReadBy::Windows;
    for s in sources {
        plan.sources.push((s.path.clone(), s.sha256.clone()));
    }
    plan.sources.sort();

    let mut identity = Receipt {
        sources: plan.sources.clone(),
        ..Receipt::default()
    };
    if let Some(prev) = options.previous {
        identity.destination_profile = prev.destination_profile.clone();
    }

    let find_source = |kind: SourceKind| sources.iter().find(|s| s.kind == kind);

    struct Effective {
        file_idx: usize,
        rec_idx: usize,
        path: String,
    }
    let mut effective: BTreeMap<String, Effective> = BTreeMap::new();
    let mut superseded_rows: Vec<PlanRow> = Vec::new();
    let mut seen_labels: BTreeSet<String> = BTreeSet::new();
    let mut config_header = String::new();
    let mut config_read = false;
    let mut audio_read = false;
    let mut config_files: Vec<ConfigFile> = Vec::new();

    let supersede =
        |e: &Effective, files: &[ConfigFile], reason: String, out: &mut Vec<PlanRow>| {
            let rec = &files[e.file_idx].records[e.rec_idx];
            let src = source_at(&e.path, rec.line);
            let dest = find_legacy_setting(&rec.label)
                .map(|d| d.id.to_owned())
                .unwrap_or_default();
            out.push(PlanRow {
                id: format!("superseded:{src}"),
                kind: RowKind::Setting,
                source: src,
                source_key: rec.label.clone(),
                raw: rec.value.clone(),
                destination: dest,
                disposition: Disposition::Superseded,
                reason,
                ..PlanRow::default()
            });
        };

    let mut read_config_source = |s: &SourceFile, audio: bool| {
        if s.bytes.len() > MAX_SOURCE_FILE_BYTES {
            plan.rows.push(make_file_row(
                s,
                Disposition::Unresolved,
                String::new(),
                "source file exceeds size limit; nothing is read from it".to_owned(),
            ));
            return;
        }
        let decoded = decode_settings_text(&s.bytes, options.read_by, options.interpretation);
        let Some(text) = decoded.text else {
            plan.ambiguous_encoding = plan.ambiguous_encoding || !decoded.evidence.utf8_bom;
            plan.rows.push(make_file_row(
                s,
                Disposition::Unresolved,
                String::new(),
                format!(
                    "{}; nothing is read from it until an interpretation is chosen",
                    evidence_text(&decoded.evidence)
                ),
            ));
            return;
        };
        let parsed = read_config_file(&text);
        let mut reason = format!(
            "{}{}; {} records",
            evidence_text(&decoded.evidence),
            line_end_note(&decoded.evidence, options.read_by),
            parsed.count
        );
        if parsed.converted {
            reason.push_str("; an old header: ConfigConverter's renames applied, the file left unchanged (config.cpp:561-564)");
        }
        if parsed.crashed {
            reason.push_str("; ends with legacy's crash marker");
        }
        if !parsed.unterminated_block.is_empty() {
            reason.push_str("; a block without its closing \"}\" is dropped (SetRawOptions, config.cpp:129-145)");
        }
        let short_file = parsed.count <= 10;
        if !audio {
            config_read = true;
            config_header = parsed.header.clone();
            if short_file {
                reason.push_str(if windows {
                    "; legacy refused to start with 10 or fewer records (config.cpp:569-577, hikarisubApp.cpp:320): nothing from it was in effect"
                } else {
                    "; legacy loaded its defaults over a file of 10 or fewer records (config.cpp:569-574)"
                });
            }
        } else {
            audio_read = true;
            if short_file {
                reason.push_str("; legacy reported \"Cannot load audio configuration\" for 10 or fewer records but kept their values (config.cpp:883, HikariSubFrame.cpp:2172)");
            }
        }
        plan.rows.push(make_file_row(
            s,
            Disposition::Read,
            parsed.header.clone(),
            reason,
        ));

        let file_idx = config_files.len();
        let parsed_header = parsed.header.clone();
        let rec_count = parsed.records.len();
        config_files.push(parsed);

        if audio && config_read && parsed_header != config_header {
            let reset_keys: Vec<String> = effective
                .keys()
                .filter(|k| audio_default_keys().contains(&k.as_str()))
                .cloned()
                .collect();
            for key in reset_keys {
                if let Some(prev) = effective.remove(&key) {
                    supersede(
                        &prev,
                        &config_files,
                        "AudioConfig.txt's header differs, so legacy reset the audio options to their defaults (config.cpp:875)".to_owned(),
                        &mut superseded_rows,
                    );
                }
            }
        }

        for rec_idx in 0..rec_count {
            let label = config_files[file_idx].records[rec_idx].label.clone();
            let line = config_files[file_idx].records[rec_idx].line;
            let entry = Effective {
                file_idx,
                rec_idx,
                path: s.path.clone(),
            };
            if !audio && short_file {
                let defaulted = main_default_keys().contains(&label.as_str());
                if windows || defaulted {
                    seen_labels.insert(label);
                    supersede(
                        &entry,
                        &config_files,
                        if windows {
                            "legacy refused to start with this file (10 or fewer records)"
                                .to_owned()
                        } else {
                            "legacy loaded its default over it (10 or fewer records, config.cpp:569-574)".to_owned()
                        },
                        &mut superseded_rows,
                    );
                    continue;
                }
            }
            if let Some(prev) = effective.insert(label.clone(), entry) {
                supersede(
                    &prev,
                    &config_files,
                    format!(
                        "set again at {}; legacy keeps the last",
                        source_at(&s.path, line)
                    ),
                    &mut superseded_rows,
                );
            }
            seen_labels.insert(label);
        }
    };

    if let Some(config) = find_source(SourceKind::Config) {
        read_config_source(config, false);
    }
    if let Some(audio_cfg) = find_source(SourceKind::AudioConfig) {
        read_config_source(audio_cfg, true);
    } else if config_read {
        let reset_keys: Vec<String> = effective
            .keys()
            .filter(|k| audio_default_keys().contains(&k.as_str()))
            .cloned()
            .collect();
        for key in reset_keys {
            if let Some(prev) = effective.remove(&key) {
                supersede(
                    &prev,
                    &config_files,
                    "without AudioConfig.txt legacy loads the audio defaults (config.cpp:868-870)"
                        .to_owned(),
                    &mut superseded_rows,
                );
            }
        }
    }

    let swap_character: Option<String> = effective
        .get("GRID_TAGS_SWAP_CHARACTER")
        .map(|e| config_files[e.file_idx].records[e.rec_idx].value.clone());

    let mut ordered: Vec<(&ConfigRecord, &str)> = effective
        .values()
        .map(|e| {
            (
                &config_files[e.file_idx].records[e.rec_idx],
                e.path.as_str(),
            )
        })
        .collect();
    ordered.sort_by(|a, b| {
        if a.1 != b.1 {
            b.1.cmp(a.1)
        } else {
            a.0.line.cmp(&b.0.line)
        }
    });

    let mut row_settings: BTreeSet<String> = BTreeSet::new();
    for (record, path) in ordered {
        let mut row = PlanRow {
            kind: RowKind::Setting,
            source: source_at(path, record.line),
            source_key: record.label.clone(),
            raw: record.value.clone(),
            ..PlanRow::default()
        };
        if !record.renamed_from.is_empty() {
            row.reason = format!("renamed from {} (ConfigConverter)", record.renamed_from);
        }
        let def = find_legacy_setting(&record.label);
        if let Some(retired) = retired_option_reason(&record.label) {
            row.id = format!("setting:{}", record.label);
            row.destination = def.map(|d| d.id.to_owned()).unwrap_or_default();
            row.disposition = Disposition::Retired;
            append_reason(&mut row.reason, retired);
            plan.rows.push(row);
            continue;
        }
        if let Some(d) = def
            && d.disposition == SettingDisposition::Excluded
        {
            row.id = format!("setting:{}", record.label);
            row.destination = d.id.to_owned();
            row.disposition = Disposition::Excluded;
            append_reason(
                &mut row.reason,
                "legacy themes are not imported; the theme layer owns appearance",
            );
            plan.rows.push(row);
            continue;
        }
        let Some(def) = def else {
            row.id = format!("unknown:{}", row.source);
            if is_colour_key(&record.label) {
                row.disposition = Disposition::Excluded;
                append_reason(
                    &mut row.reason,
                    "a theme colour: per-colour theme settings are gone, the theme layer owns appearance",
                );
            } else {
                row.disposition = Disposition::Unresolved;
                if config_alias_of(&record.label).is_some() {
                    append_reason(
                        &mut row.reason,
                        "an old option name; legacy renames it only under an old header (ConfigConverter)",
                    );
                } else {
                    append_reason(
                        &mut row.reason,
                        "unknown option: legacy ignored it (GetCONFIGValue gives 0)",
                    );
                }
            }
            plan.rows.push(row);
            continue;
        };

        row.id = format!("setting:{}", def.id);
        row.destination = def.id.to_owned();
        row_settings.insert(def.id.to_owned());

        let reading = read_option(def, &record.value, windows, swap_character.as_deref());
        if !reading.note.is_empty() {
            append_reason(&mut row.reason, &reading.note);
        }
        let current = effective_value(def, destination);
        row.current = Some(current.clone());
        if !reading.problem.is_empty() {
            row.value = Some(reading.value);
            row.disposition = Disposition::Unresolved;
            append_reason(&mut row.reason, &reading.problem);
            plan.rows.push(row);
            continue;
        }

        let val = destination
            .defaults
            .stored_value(def, convert(&reading.value, def.setting_type));
        row.value = Some(val.clone());
        if def.disposition == SettingDisposition::Unresolved {
            append_reason(
                &mut row.reason,
                "kept for review: its use in HikariSub is not settled (the migration map's preserve-unresolved)",
            );
        }
        if is_path_setting(def.id) {
            if let SettingValue::Text(ref p) = val {
                if is_foreign_path(p, destination.windows_host) {
                    row.disposition = Disposition::Unresolved;
                    row.unresolved_paths.push(p.clone());
                    append_reason(
                        &mut row.reason,
                        "a path of the other platform; left unresolved",
                    );
                    plan.rows.push(row);
                    continue;
                }
                if !p.is_empty()
                    && let Some(exists) = destination.path_exists.as_deref()
                    && !exists(p)
                {
                    row.unresolved_paths.push(p.clone());
                    append_reason(
                        &mut row.reason,
                        "the path does not exist here; kept as it is",
                    );
                }
            }
        } else if is_path_list_setting(def.id)
            && let SettingValue::List(ref list) = val
        {
            let mut foreign = 0usize;
            let mut missing = 0usize;
            for p in list {
                if is_foreign_path(p, destination.windows_host) {
                    row.unresolved_paths.push(p.clone());
                    foreign += 1;
                } else if !p.is_empty()
                    && let Some(exists) = destination.path_exists.as_deref()
                    && !exists(p)
                {
                    row.unresolved_paths.push(p.clone());
                    missing += 1;
                }
            }
            if foreign > 0 {
                append_reason(
                    &mut row.reason,
                    &format!("{foreign} of the other platform, kept unresolved in the list"),
                );
            }
            if missing > 0 {
                append_reason(
                    &mut row.reason,
                    &format!("{missing} missing here, kept in the list"),
                );
            }
        }
        if def.id == "video.subtitleProvider"
            && let Some(installed) = destination.renderer_installed.as_deref()
            && let SettingValue::Text(ref name) = val
            && !name.is_empty()
            && !installed(name)
        {
            row.disposition = Disposition::Unresolved;
            append_reason(
                &mut row.reason,
                &format!(
                    "the subtitle renderer {name} is not installed here; left unresolved, libass draws"
                ),
            );
            plan.rows.push(row);
            continue;
        }
        let is_set = destination.values.contains_key(def.id);
        if val == current {
            row.disposition = Disposition::Unchanged;
        } else {
            row.disposition = Disposition::Change;
            propose(&mut row, is_set, options, &identity);
        }
        plan.rows.push(row);
    }

    plan.rows.extend(superseded_rows);

    if config_read || audio_read {
        for def in SETTING_DEFINITIONS {
            if def.legacy_key.is_empty()
                || def.disposition == SettingDisposition::Excluded
                || is_retired_option(def.legacy_key)
                || seen_labels.contains(def.legacy_key)
                || row_settings.contains(def.id)
            {
                continue;
            }
            plan.rows.push(PlanRow {
                id: format!("setting:{}", def.id),
                kind: RowKind::Setting,
                source: if def.legacy_audio_file {
                    "Config/AudioConfig.txt".to_owned()
                } else {
                    "Config/Config.txt".to_owned()
                },
                source_key: def.legacy_key.to_owned(),
                destination: def.id.to_owned(),
                current: Some(effective_value(def, destination)),
                disposition: Disposition::Missing,
                reason: "not in the legacy files; the current value stays".to_owned(),
                ..PlanRow::default()
            });
        }
    }

    let current_map = build_current_hotkey_map(destination, windows);
    let mut current_macros: BTreeMap<String, String> = BTreeMap::new();
    if let Some(val) = destination.values.get(AUTOMATION_HOTKEYS_SETTING)
        && let SettingValue::List(rows) = convert(val, SettingType::StringList)
    {
        for row_text in rows {
            let (name, rest) = match row_text.split_once('\t') {
                Some((n, r)) => (n, r),
                None => (row_text.as_str(), ""),
            };
            let keys = rest.split('\t').next().unwrap_or("");
            if !keys.is_empty() {
                current_macros.insert(name.to_owned(), keys.to_owned());
            }
        }
    }

    let mut legacy_bindings: BTreeMap<HotkeyKey, (usize, usize, String)> = BTreeMap::new();
    let mut legacy_macros: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();
    let mut hotkey_files: Vec<hikari_hotkeys::HotkeyFile> = Vec::new();
    let mut hotkey_rows: Vec<(usize, usize, String)> = Vec::new();
    let mut main_accepted = false;
    let mut audio_accepted = false;
    let mut main_short = false;
    let mut audio_short = false;

    let mut read_hotkey_source = |s: &SourceFile, audio: bool| {
        if s.bytes.len() > MAX_SOURCE_FILE_BYTES {
            plan.rows.push(make_file_row(
                s,
                Disposition::Unresolved,
                String::new(),
                "source file exceeds size limit; nothing is read from it".to_owned(),
            ));
            return;
        }
        let decoded = decode_settings_text(&s.bytes, options.read_by, options.interpretation);
        let Some(text) = decoded.text else {
            plan.ambiguous_encoding = plan.ambiguous_encoding || !decoded.evidence.utf8_bom;
            plan.rows.push(make_file_row(
                s,
                Disposition::Unresolved,
                String::new(),
                format!(
                    "{}; nothing is read from it until an interpretation is chosen",
                    evidence_text(&decoded.evidence)
                ),
            ));
            return;
        };
        let parsed = read_hotkey_file(&text, windows);
        let mut reason = format!(
            "{}{}; {} records",
            evidence_text(&decoded.evidence),
            line_end_note(&decoded.evidence, options.read_by),
            parsed.count
        );
        if !parsed.accepted {
            plan.rows.push(make_file_row(
                s,
                Disposition::Unresolved,
                parsed.header.clone(),
                format!(
                    "{reason}; legacy found the header outdated and replaced the file with its defaults (Hotkeys.cpp:250-277): its records stay unresolved"
                ),
            ));
        } else {
            if parsed.semantic_version {
                reason.push_str("; a semantic version header, read as current (O3-hotkeys-semver-header): legacy read its build number as 0 and replaced the file with its defaults (Hotkeys.cpp:257-276)");
            }
            if parsed.converted {
                reason.push_str("; an old header: ConvertHotkeys' renames applied, the file left unchanged (Hotkeys.cpp:263-268)");
            }
            if parsed.count <= 10 {
                reason.push_str("; 10 or fewer records: legacy loaded its defaults over them, the importer reads them (C04-short-file, approved 2026-09-27)");
            }
            plan.rows.push(make_file_row(
                s,
                Disposition::Read,
                parsed.header.clone(),
                reason,
            ));
            if audio {
                audio_accepted = true;
                audio_short = parsed.count <= 10;
            } else {
                main_accepted = true;
                main_short = parsed.count <= 10;
            }
        }
        let file_idx = hotkey_files.len();
        let accepted = parsed.accepted;
        let rec_count = parsed.records.len();
        hotkey_files.push(parsed);
        for rec_idx in 0..rec_count {
            hotkey_rows.push((file_idx, rec_idx, s.path.clone()));
        }
        if !accepted {
            return;
        }
        for (rec_idx, rec) in hotkey_files[file_idx].records.iter().enumerate() {
            if rec.accel.is_empty() {
                continue;
            }
            if rec.script {
                legacy_macros.insert(rec.label.clone(), (file_idx, rec_idx, s.path.clone()));
                continue;
            }
            if let Some(win) = rec.window {
                let key = HotkeyKey {
                    id: imported_action_id(rec, windows),
                    window: win,
                };
                legacy_bindings.insert(key, (file_idx, rec_idx, s.path.clone()));
            }
        }
    };

    if let Some(hotkeys) = find_source(SourceKind::Hotkeys) {
        read_hotkey_source(hotkeys, false);
    }
    if let Some(audio_hotkeys) = find_source(SourceKind::AudioHotkeys) {
        read_hotkey_source(audio_hotkeys, true);
    }

    let mut shortcut_rows: Vec<usize> = Vec::new();
    for &(file_idx, rec_idx, ref path) in &hotkey_rows {
        let record = &hotkey_files[file_idx].records[rec_idx];
        let src = source_at(path, record.line);
        let mut row = PlanRow {
            id: format!("record:{src}"),
            source: src,
            raw: record.text.clone(),
            source_key: record.label.clone(),
            ..PlanRow::default()
        };
        if !record.renamed_from.is_empty() {
            row.reason = format!("renamed from {} (ConvertHotkeys)", record.renamed_from);
        }
        let file_accepted = if path == "Config/AudioHotkeys.txt" {
            audio_accepted
        } else {
            main_accepted
        };
        if !file_accepted {
            row.kind = if record.script {
                RowKind::Macro
            } else {
                RowKind::Shortcut
            };
            row.disposition = Disposition::Unresolved;
            append_reason(
                &mut row.reason,
                "legacy replaced this file with its defaults (outdated header)",
            );
            plan.rows.push(row);
            continue;
        }
        if record.accel.is_empty() {
            row.kind = if record.script {
                RowKind::Macro
            } else {
                RowKind::Shortcut
            };
            row.disposition = Disposition::Unresolved;
            append_reason(
                &mut row.reason,
                "a blank binding: legacy skipped it, and it is no proof of unbinding (Hotkeys.cpp:282, 298)",
            );
            plan.rows.push(row);
            continue;
        }
        if record.script {
            row.kind = RowKind::Macro;
            if let Some(&(lf, lr, ref lp)) = legacy_macros.get(&record.label)
                && (lf != file_idx || lr != rec_idx)
            {
                let later_line = hotkey_files[lf].records[lr].line;
                row.disposition = Disposition::Superseded;
                append_reason(
                    &mut row.reason,
                    &format!(
                        "bound again at {}; legacy keeps the last",
                        source_at(lp, later_line)
                    ),
                );
                plan.rows.push(row);
                continue;
            }
            let Some(alias) = alias_of_legacy_name(&record.label) else {
                row.disposition = Disposition::Unresolved;
                append_reason(
                    &mut row.reason,
                    "not a \"Script <file>-<ordinal>\" name the automation hotkeys can resolve",
                );
                plan.rows.push(row);
                continue;
            };
            let portable = portable_keys(&record.accel);
            row.id = format!("macro:{}", record.label);
            row.destination = alias.clone();
            row.value = Some(SettingValue::Text(portable.clone()));
            let current = current_macros.get(&record.label).cloned();
            if let Some(ref cur) = current {
                row.current = Some(SettingValue::Text(cur.clone()));
            }
            append_reason(
                &mut row.reason,
                "resolved through the script file name and macro ordinal when scripts load (S44-macro-alias); the scripts are not run to import it",
            );
            if let Some(problem_fn) = destination.macro_problem.as_deref() {
                let problem = problem_fn(&alias);
                if !problem.is_empty() {
                    append_reason(
                        &mut row.reason,
                        &format!("{problem}: it stays visibly unresolved until that is fixed"),
                    );
                }
            }
            if current.as_deref() == Some(portable.as_str()) {
                row.disposition = Disposition::Unchanged;
            } else {
                row.disposition = Disposition::Change;
                let taken = current_macros
                    .iter()
                    .any(|(name, keys)| name != &record.label && keys == &portable);
                if taken {
                    append_reason(&mut row.reason, "another macro already has these keys");
                }
                propose(&mut row, current.is_some() || taken, options, &identity);
            }
            plan.rows.push(row);
            continue;
        }

        row.kind = RowKind::Shortcut;
        let is_num = is_number_label(&record.label);
        let id = imported_action_id(record, windows);
        if id != labelled_action(&record.label, windows) {
            append_reason(
                &mut row.reason,
                "legacy's Exit on Alt-F4 closes only its window here, as Close window (MW6)",
            );
        }
        let Some(win) = record.window else {
            row.disposition = Disposition::Unresolved;
            append_reason(
                &mut row.reason,
                "no window letter G, S, E, V, A or N: legacy could not keep it (O2-window-letter)",
            );
            plan.rows.push(row);
            continue;
        };
        let key = HotkeyKey { id, window: win };
        row.binding = Some(key);
        let symbol = hotkey_symbol(id).unwrap_or("");
        if id == 0 || symbol.is_empty() || !(100..FIRST_SCRIPT_HOTKEY_ID).contains(&id) {
            row.disposition = Disposition::Unresolved;
            if !record.renamed_from.is_empty() {
                append_reason(
                    &mut row.reason,
                    &format!(
                        "its converter target {} is no action (ConfigConverter.cpp:491-492)",
                        record.label
                    ),
                );
            } else if hotkey_alias_of(&record.label).is_some() {
                append_reason(
                    &mut row.reason,
                    "an old action name; legacy renames it only under an old header (ConvertHotkeys)",
                );
            } else {
                append_reason(
                    &mut row.reason,
                    if is_num {
                        "no action has this number"
                    } else {
                        "unknown action: legacy read it as id 0"
                    },
                );
            }
            plan.rows.push(row);
            continue;
        }
        if let Some(&(lf, lr, ref lp)) = legacy_bindings.get(&key) {
            if lf != file_idx || lr != rec_idx {
                let later_line = hotkey_files[lf].records[lr].line;
                row.disposition = Disposition::Superseded;
                append_reason(
                    &mut row.reason,
                    &format!(
                        "bound again at {}; legacy keeps the last",
                        source_at(lp, later_line)
                    ),
                );
                plan.rows.push(row);
                continue;
            }
        } else {
            row.disposition = Disposition::Superseded;
            plan.rows.push(row);
            continue;
        }

        row.id = format!("shortcut:{symbol}:{}", win.letter());
        row.destination = format!("{symbol} ({})", hotkey_window_name(win));
        if let Some(retired) = retired_action_reason(id) {
            row.disposition = Disposition::Retired;
            append_reason(&mut row.reason, retired);
            plan.rows.push(row);
            continue;
        }
        if let Some(invalid) = invalid_hotkey_key(&record.accel) {
            row.disposition = Disposition::Unresolved;
            append_reason(
                &mut row.reason,
                &format!("\"{invalid}\" is no key legacy could install (Hotkeys.cpp:372-374)"),
            );
            plan.rows.push(row);
            continue;
        }
        row.value = Some(SettingValue::Text(record.accel.clone()));
        let current_accel = current_map
            .get(&key)
            .map(|h| h.accel.clone())
            .unwrap_or_default();
        row.current = Some(SettingValue::Text(current_accel.clone()));
        if qt_keys_of_accel(&record.accel).is_empty() {
            append_reason(
                &mut row.reason,
                "legacy's key has no Qt sequence here; kept as legacy text",
            );
        }
        if current_accel == record.accel {
            row.disposition = Disposition::Unchanged;
        } else {
            row.disposition = Disposition::Change;
            propose(
                &mut row,
                current_accel != default_hotkey(key),
                options,
                &identity,
            );
        }
        shortcut_rows.push(plan.rows.len());
        plan.rows.push(row);
    }

    let mut missing_rows: Vec<usize> = Vec::new();
    let mut add_missing_defaults = |audio: bool, short_file: bool, path: &str| {
        let mut defaults = HotkeyMap::new();
        load_default_hotkeys(&mut defaults, audio);
        for (key, hotkey) in defaults {
            if legacy_bindings.contains_key(&key) {
                continue;
            }
            let symbol = hotkey_symbol(key.id).unwrap_or("");
            let current_accel = current_map
                .get(&key)
                .map(|h| h.accel.clone())
                .unwrap_or_default();
            let mut row = PlanRow {
                kind: RowKind::Shortcut,
                binding: Some(key),
                id: format!("shortcut:{symbol}:{}", key.window.letter()),
                source: path.to_owned(),
                source_key: symbol.to_owned(),
                destination: format!("{symbol} ({})", hotkey_window_name(key.window)),
                value: Some(SettingValue::Text(String::new())),
                current: Some(SettingValue::Text(current_accel.clone())),
                disposition: Disposition::Missing,
                ..PlanRow::default()
            };
            if let Some(retired) = retired_action_reason(key.id) {
                row.disposition = Disposition::Retired;
                row.reason = retired.to_owned();
                plan.rows.push(row);
                continue;
            }
            if current_accel.is_empty() {
                row.reason = "not in the legacy file and unbound here".to_owned();
                plan.rows.push(row);
                continue;
            }
            row.reason = if short_file {
                format!(
                    "not in the legacy file (legacy added its default {} to a short file); choose it to unbind",
                    hotkey.accel
                )
            } else {
                "not in the legacy file: legacy had it unbound (Hotkeys.cpp:298-309), which is no proof of a deliberate unbinding; choose it to unbind".to_owned()
            };
            row.selectable = true;
            row.proposed_import = false;
            missing_rows.push(plan.rows.len());
            plan.rows.push(row);
        }
    };
    if main_accepted {
        add_missing_defaults(false, main_short, "Config/Hotkeys.txt");
    }
    if audio_accepted {
        add_missing_defaults(true, audio_short, "Config/AudioHotkeys.txt");
    }

    let mut imported_keys: BTreeMap<HotkeyKey, String> = BTreeMap::new();
    for (&key, &(fi, ri, _)) in &legacy_bindings {
        imported_keys.insert(key, hotkey_files[fi].records[ri].accel.clone());
    }
    let mut aegisub_rows: BTreeSet<usize> = BTreeSet::new();
    let mut aegisub_command_of: BTreeMap<HotkeyKey, String> = BTreeMap::new();

    if let Some(aegisub) = find_source(SourceKind::AegisubHotkeys) {
        if aegisub.bytes.len() > MAX_SOURCE_FILE_BYTES {
            plan.rows.push(make_file_row(
                aegisub,
                Disposition::Unresolved,
                String::new(),
                "source file exceeds size limit; nothing is read from it".to_owned(),
            ));
        } else {
            let decoded =
                decode_settings_text(&aegisub.bytes, options.read_by, options.interpretation);
            match decoded.text {
                None => {
                    plan.rows.push(make_file_row(
                        aegisub,
                        Disposition::Unresolved,
                        String::new(),
                        format!(
                            "{}; nothing is read from it",
                            evidence_text(&decoded.evidence)
                        ),
                    ));
                }
                Some(text) => {
                    let file = read_aegisub_hotkey_file(&text);
                    if !file.error.is_empty() {
                        plan.rows.push(make_file_row(
                            aegisub,
                            Disposition::Unresolved,
                            String::new(),
                            format!("{}; nothing is read from it", file.error),
                        ));
                    } else {
                        plan.rows.push(make_file_row(
                            aegisub,
                            Disposition::Read,
                            String::new(),
                            format!(
                                "{} Aegisub hotkeys{}",
                                file.hotkeys.len(),
                                if file.old_form {
                                    "; Aegisub 3.1's form, read as Aegisub 3.2 reads it"
                                } else {
                                    ""
                                }
                            ),
                        ));
                        const ORDER: &[&str] = &[
                            "Audio",
                            "Video",
                            "Subtitle Grid",
                            "Subtitle Edit Box",
                            "Default",
                            "Always",
                        ];
                        let rank = |h: &AegisubHotkey| {
                            ORDER
                                .iter()
                                .position(|&ctx| ctx == h.context)
                                .unwrap_or(ORDER.len())
                        };
                        let mut hotkeys: Vec<&AegisubHotkey> = file.hotkeys.iter().collect();
                        hotkeys.sort_by_key(|h| rank(h));
                        let mut chords: BTreeMap<(HotkeyWindow, String), &AegisubHotkey> =
                            BTreeMap::new();

                        for h in hotkeys {
                            let mut row = PlanRow {
                                kind: RowKind::Shortcut,
                                source: format!("{} › {}", aegisub.path, h.context),
                                source_key: h.command.clone(),
                                raw: h.keys.clone(),
                                id: format!("aegisub:{}:{}:{}", h.context, h.command, h.keys),
                                ..PlanRow::default()
                            };
                            let Some(command) =
                                aegisub_commands().iter().find(|c| c.command == h.command)
                            else {
                                row.disposition = Disposition::Unresolved;
                                row.reason = "not an Aegisub command HikariSub knows".to_owned();
                                plan.rows.push(row);
                                continue;
                            };
                            if command.symbol.is_empty() {
                                row.disposition = Disposition::Unresolved;
                                row.reason = command.reason.to_owned();
                                plan.rows.push(row);
                                continue;
                            }
                            let id = hotkey_id_of(command.symbol).unwrap_or(0);
                            let Some(window) = aegisub_window(&h.context, id) else {
                                row.disposition = Disposition::Unresolved;
                                row.reason = format!("HikariSub has no {}", h.context);
                                plan.rows.push(row);
                                continue;
                            };
                            let accel = accel_of_aegisub_keys(&h.keys);
                            if accel.is_empty() {
                                row.disposition = Disposition::Unresolved;
                                row.reason = "HikariSub has no such key".to_owned();
                                plan.rows.push(row);
                                continue;
                            }
                            let mut key = HotkeyKey { id, window };
                            if let Some(first) = aegisub_command_of.get(&key) {
                                let alternative = HotkeyKey {
                                    id: id - (AUDIO_COMMIT_ID - AUDIO_COMMIT_ALT_ID),
                                    window: HotkeyWindow::Audio,
                                };
                                if window == HotkeyWindow::Audio
                                    && (AUDIO_COMMIT_ID..=AUDIO_NEXT_ID).contains(&id)
                                    && !aegisub_command_of.contains_key(&alternative)
                                {
                                    key = alternative;
                                } else {
                                    row.disposition = Disposition::Superseded;
                                    row.reason = format!(
                                        "HikariSub keeps one key per command in each panel: {first} is imported"
                                    );
                                    plan.rows.push(row);
                                    continue;
                                }
                            }
                            let chord = qt_keys_of_accel(&accel);
                            if let Some(taken) = chords.get(&(key.window, chord.clone())) {
                                row.disposition = Disposition::Superseded;
                                row.reason = format!(
                                    "these keys go to {} ({}), which comes first",
                                    taken.command, taken.context
                                );
                                plan.rows.push(row);
                                continue;
                            }
                            chords.insert((key.window, chord), h);
                            aegisub_command_of
                                .insert(key, format!("{} ({}, {})", h.command, h.context, h.keys));
                            imported_keys.insert(key, accel.clone());
                            let symbol = hotkey_symbol(key.id).unwrap_or("");
                            row.binding = Some(key);
                            row.id = format!("shortcut:{symbol}:{}", key.window.letter());
                            row.destination =
                                format!("{symbol} ({})", hotkey_window_name(key.window));
                            row.value = Some(SettingValue::Text(accel.clone()));
                            let current = current_map
                                .get(&key)
                                .map(|hk| hk.accel.clone())
                                .unwrap_or_default();
                            row.current = Some(SettingValue::Text(current.clone()));
                            if same_keys(&current, &accel) {
                                row.disposition = Disposition::Unchanged;
                            } else {
                                row.disposition = Disposition::Change;
                                propose(
                                    &mut row,
                                    current != default_hotkey(key),
                                    options,
                                    &identity,
                                );
                                shortcut_rows.push(plan.rows.len());
                                aegisub_rows.insert(plan.rows.len());
                            }
                            plan.rows.push(row);
                        }

                        let mut targets: BTreeSet<i32> = BTreeSet::new();
                        for c in aegisub_commands() {
                            if !c.symbol.is_empty()
                                && let Some(cid) = hotkey_id_of(c.symbol)
                            {
                                targets.insert(cid);
                            }
                        }
                        let mut defaults = HotkeyMap::new();
                        load_default_hotkeys(&mut defaults, false);
                        load_default_hotkeys(&mut defaults, true);
                        for (key, _) in defaults {
                            let command = if key.id < AUDIO_COMMIT_ID {
                                key.id + (AUDIO_COMMIT_ID - AUDIO_COMMIT_ALT_ID)
                            } else {
                                key.id
                            };
                            if !targets.contains(&command) || aegisub_command_of.contains_key(&key)
                            {
                                continue;
                            }
                            let current = current_map
                                .get(&key)
                                .map(|hk| hk.accel.clone())
                                .unwrap_or_default();
                            if current.is_empty() {
                                continue;
                            }
                            let symbol = hotkey_symbol(key.id).unwrap_or("");
                            let row = PlanRow {
                                kind: RowKind::Shortcut,
                                binding: Some(key),
                                id: format!("shortcut:{symbol}:{}", key.window.letter()),
                                source: aegisub.path.clone(),
                                source_key: symbol.to_owned(),
                                destination: format!(
                                    "{symbol} ({})",
                                    hotkey_window_name(key.window)
                                ),
                                value: Some(SettingValue::Text(String::new())),
                                current: Some(SettingValue::Text(current)),
                                disposition: Disposition::Missing,
                                reason:
                                    "Aegisub has no key for it in this panel; choose it to unbind"
                                        .to_owned(),
                                selectable: true,
                                proposed_import: false,
                                ..PlanRow::default()
                            };
                            missing_rows.push(plan.rows.len());
                            plan.rows.push(row);
                        }
                    }
                }
            }
        }
    }

    let mut unbound_holders: Vec<PlanRow> = Vec::new();
    for i in shortcut_rows {
        if plan.rows[i].disposition != Disposition::Change {
            continue;
        }
        let from_aegisub = aegisub_rows.contains(&i);
        let Some(row_binding) = plan.rows[i].binding else {
            continue;
        };
        let Some(SettingValue::Text(accel)) = plan.rows[i].value.clone() else {
            continue;
        };
        for (&key, hotkey) in &current_map {
            let same = if from_aegisub {
                same_keys(&hotkey.accel, &accel)
            } else {
                hotkey.accel == accel
            };
            if key == row_binding || key.window != row_binding.window || !same {
                continue;
            }
            if let Some(imp) = imported_keys.get(&key)
                && !same_keys(imp, &accel)
            {
                continue;
            }
            let holder = hotkey_symbol(key.id).unwrap_or("");
            let users = hotkey.accel != default_hotkey(key);
            if users {
                plan.rows[i].proposed_import = false;
                append_reason(
                    &mut plan.rows[i].reason,
                    &format!("your binding of {holder} has these keys: review before importing"),
                );
                continue;
            }
            append_reason(
                &mut plan.rows[i].reason,
                &format!("the default binding of {holder} has these keys"),
            );
            let gave = if from_aegisub {
                format!(
                    "; Aegisub gave its keys to {}",
                    aegisub_command_of
                        .get(&row_binding)
                        .map(String::as_str)
                        .unwrap_or("")
                )
            } else {
                format!(
                    "; legacy gave its keys to {}",
                    hotkey_symbol(row_binding.id).unwrap_or("")
                )
            };
            let mut found_missing = false;
            for &m in &missing_rows {
                if plan.rows[m].binding == Some(key) {
                    found_missing = true;
                    plan.rows[m].proposed_import = true;
                    plan.rows[m].reason.push_str(&gave);
                }
            }
            if from_aegisub && !found_missing {
                let row_proposed = plan.rows[i].proposed_import;
                let id = format!("shortcut:{holder}:{}", key.window.letter());
                if let Some(existing) = unbound_holders.iter_mut().find(|r| r.id == id) {
                    existing.proposed_import = existing.proposed_import || row_proposed;
                } else {
                    unbound_holders.push(PlanRow {
                        kind: RowKind::Shortcut,
                        binding: Some(key),
                        id,
                        source: "hotkey.json".to_owned(),
                        source_key: holder.to_owned(),
                        destination: format!("{holder} ({})", hotkey_window_name(key.window)),
                        value: Some(SettingValue::Text(String::new())),
                        current: Some(SettingValue::Text(hotkey.accel.clone())),
                        disposition: Disposition::Change,
                        selectable: true,
                        proposed_import: row_proposed,
                        reason: format!(
                            "not in Aegisub: its default keys are taken; {}; choose it to unbind",
                            &gave[2..]
                        ),
                        ..PlanRow::default()
                    });
                }
            }
        }
    }
    plan.rows.extend(unbound_holders);

    const BYTE_FOR_BYTE: &str =
        "carried over byte for byte (R6-dictionary-location; nothing in it is rewritten or run)";
    if let Some(rules) = find_source(SourceKind::Rules) {
        plan.rows.push(make_file_row(
            rules,
            Disposition::Retired,
            String::new(),
            "retired: Fix minor errors was removed, so its rules are not imported (owner decision, 2026-11-02)".to_owned(),
        ));
    }
    if let Some(dic) = find_source(SourceKind::UserDictionary) {
        if dic.bytes.len() > MAX_SOURCE_FILE_BYTES {
            plan.rows.push(make_file_row(
                dic,
                Disposition::Unresolved,
                String::new(),
                "source file exceeds size limit; nothing is read from it".to_owned(),
            ));
        } else {
            let dest_path = "Dictionary/UserDic.udic";
            plan.files.insert(dest_path.to_owned(), dic.bytes.clone());
            plan.rows.push(make_file_row(
                dic,
                Disposition::Read,
                String::new(),
                "the personal dictionary".to_owned(),
            ));
            let mut row = PlanRow {
                kind: RowKind::Collection,
                id: format!("collection:{dest_path}"),
                source: dic.path.clone(),
                source_key: dic.path.clone(),
                destination: dest_path.to_owned(),
                files: vec![dest_path.to_owned()],
                value: Some(SettingValue::Text(dic.sha256.clone())),
                ..PlanRow::default()
            };
            if let Some(cur) = destination.files.get(dest_path) {
                row.current = Some(SettingValue::Text(cur.sha256.clone()));
                if cur.bytes == dic.bytes {
                    row.disposition = Disposition::Unchanged;
                } else {
                    row.disposition = Disposition::Change;
                    row.reason = BYTE_FOR_BYTE.to_owned();
                    propose(&mut row, true, options, &identity);
                }
            } else {
                row.disposition = Disposition::Change;
                row.reason = BYTE_FOR_BYTE.to_owned();
                propose(&mut row, false, options, &identity);
            }
            plan.rows.push(row);
        }
    }

    let mut dict_pairs: BTreeMap<String, (Option<&SourceFile>, Option<&SourceFile>)> =
        BTreeMap::new();
    for s in sources {
        if s.kind != SourceKind::Dictionary {
            continue;
        }
        if !is_safe_relative_path(&s.path) || s.bytes.len() > MAX_SOURCE_FILE_BYTES {
            plan.rows.push(make_file_row(
                s,
                Disposition::Unresolved,
                String::new(),
                "dictionary path is invalid or exceeds size limit".to_owned(),
            ));
            continue;
        }
        let name = s.path.rsplit('/').next().unwrap_or(&s.path);
        let (stem, ext) = match name.rfind('.') {
            Some(dot) => (&name[..dot], &name[dot..]),
            None => (name, ""),
        };
        if stem.is_empty() || !is_safe_relative_path(stem) {
            continue;
        }
        let entry = dict_pairs.entry(stem.to_owned()).or_insert((None, None));
        if ext == ".dic" {
            entry.0 = Some(s);
        } else if ext == ".aff" {
            entry.1 = Some(s);
        }
    }
    for (stem, (dic_opt, aff_opt)) in dict_pairs {
        let (Some(dic), Some(aff)) = (dic_opt, aff_opt) else {
            if let Some(any) = dic_opt.or(aff_opt) {
                plan.rows.push(PlanRow {
                    kind: RowKind::Collection,
                    id: format!("collection:Dictionary/{stem}"),
                    source: any.path.clone(),
                    source_key: any.path.clone(),
                    disposition: Disposition::Unresolved,
                    reason: "a dictionary needs both its .dic and .aff file".to_owned(),
                    ..PlanRow::default()
                });
            }
            continue;
        };
        let dic_path = format!("Dictionary/{stem}.dic");
        let aff_path = format!("Dictionary/{stem}.aff");
        plan.files.insert(dic_path.clone(), dic.bytes.clone());
        plan.files.insert(aff_path.clone(), aff.bytes.clone());
        let combined = format!("{}+{}", dic.sha256, aff.sha256);
        let mut row = PlanRow {
            kind: RowKind::Collection,
            id: format!("collection:Dictionary/{stem}"),
            source: format!("{}, {}", dic.path, aff.path),
            source_key: format!("Dictionary/{stem}"),
            destination: format!("Dictionary/{stem}"),
            files: vec![dic_path.clone(), aff_path.clone()],
            value: Some(SettingValue::Text(combined.clone())),
            ..PlanRow::default()
        };
        let d_cur = destination.files.get(&dic_path);
        let a_cur = destination.files.get(&aff_path);
        let present = d_cur.is_some() || a_cur.is_some();
        if let (Some(dc), Some(ac)) = (d_cur, a_cur) {
            row.current = Some(SettingValue::Text(format!("{}+{}", dc.sha256, ac.sha256)));
        }
        let bundled = destination.bundled_dictionaries.contains(&stem);
        if row.current.as_ref() == row.value.as_ref() {
            row.disposition = Disposition::Unchanged;
        } else {
            row.disposition = Disposition::Change;
            row.reason = "a Hunspell dictionary from the legacy Dictionary folder, carried over byte for byte (R6-dictionary-location)".to_owned();
            if bundled {
                row.reason.push_str(
                    "; the program ships a dictionary of this name, which this copy would shadow",
                );
            }
            propose(&mut row, present || bundled, options, &identity);
        }
        plan.rows.push(row);
    }

    for theme in &options.theme_files {
        plan.rows.push(PlanRow {
            kind: RowKind::File,
            id: format!("file:{theme}"),
            source: theme.clone(),
            source_key: theme.clone(),
            disposition: Disposition::Excluded,
            reason: "legacy themes are not imported: the theme layer owns appearance and per-colour theme settings are gone".to_owned(),
            ..PlanRow::default()
        });
    }

    plan
}

/// Returns the set of selectable row IDs that `plan` proposes importing by default.
pub fn proposed_rows(plan: &Plan) -> BTreeSet<String> {
    plan.rows
        .iter()
        .filter(|row| row.selectable && row.proposed_import)
        .map(|row| row.id.clone())
        .collect()
}

/// Copies `destination`'s values and collection file bytes into a [`Profile`].
pub fn profile_of(destination: &Destination) -> Profile {
    Profile {
        values: destination.values.clone(),
        files: destination
            .files
            .iter()
            .map(|(path, file)| (path.clone(), file.bytes.clone()))
            .collect(),
    }
}

/// Applies the `chosen` selectable rows from `plan` on top of `destination` without mutating it.
pub fn apply_plan(plan: &Plan, chosen: &BTreeSet<String>, destination: &Destination) -> Profile {
    let mut profile = profile_of(destination);
    let windows = destination.windows_host;
    let mut map = HotkeyMap::new();
    let mut map_read = false;
    let mut main_touched = false;
    let mut audio_touched = false;
    let mut macro_rows: BTreeMap<String, String> = BTreeMap::new();
    let mut macros_read = false;
    let mut macros_touched = false;

    for row in &plan.rows {
        if !row.selectable || !chosen.contains(&row.id) {
            continue;
        }
        let Some(ref val) = row.value else {
            continue;
        };
        match row.kind {
            RowKind::Setting => {
                if let Some(def) = find_setting(&row.destination) {
                    profile
                        .values
                        .insert(def.id.to_owned(), convert(val, def.setting_type));
                }
            }
            RowKind::Shortcut => {
                let Some(binding) = row.binding else {
                    continue;
                };
                if !map_read {
                    map = build_current_hotkey_map(destination, windows);
                    map_read = true;
                }
                let accel = match val {
                    SettingValue::Text(s) => s.as_str(),
                    _ => "",
                };
                if accel.is_empty() {
                    map.remove(&binding);
                } else {
                    map.insert(
                        binding,
                        Hotkey {
                            name: String::new(),
                            accel: accel.to_owned(),
                        },
                    );
                }
                if binding.window == HotkeyWindow::Audio {
                    audio_touched = true;
                } else {
                    main_touched = true;
                }
            }
            RowKind::Macro => {
                if !macros_read {
                    if let Some(existing) = destination.values.get(AUTOMATION_HOTKEYS_SETTING)
                        && let SettingValue::List(list) = convert(existing, SettingType::StringList)
                    {
                        for text in list {
                            let name = text.split('\t').next().unwrap_or("");
                            macro_rows.insert(name.to_owned(), text);
                        }
                    }
                    macros_read = true;
                }
                let keys = match val {
                    SettingValue::Text(s) => s.as_str(),
                    _ => "",
                };
                macro_rows.insert(
                    row.source_key.clone(),
                    format!("{}\t{keys}\t\t", row.source_key),
                );
                macros_touched = true;
            }
            RowKind::Collection => {
                for f in &row.files {
                    if let Some(bytes) = plan.files.get(f) {
                        profile.files.insert(f.clone(), bytes.clone());
                    }
                }
            }
            RowKind::File => {}
        }
    }

    if main_touched {
        profile.values.insert(
            HOTKEYS_SETTING.to_owned(),
            SettingValue::List(hotkey_lines(&map, false)),
        );
    }
    if audio_touched {
        profile.values.insert(
            AUDIO_HOTKEYS_SETTING.to_owned(),
            SettingValue::List(hotkey_lines(&map, true)),
        );
    }
    if macros_touched {
        profile.values.insert(
            AUTOMATION_HOTKEYS_SETTING.to_owned(),
            SettingValue::List(macro_rows.into_values().collect()),
        );
    }
    profile
}

/// Builds a [`Receipt`] recording which selectable rows were imported and which were kept.
pub fn receipt_of(
    plan: &Plan,
    chosen: &BTreeSet<String>,
    destination_profile: impl Into<String>,
) -> Receipt {
    let mut receipt = Receipt {
        sources: plan.sources.clone(),
        mapping_version: plan.mapping_version,
        destination_profile: destination_profile.into(),
        ..Receipt::default()
    };
    for row in &plan.rows {
        if !row.selectable {
            continue;
        }
        let Some(ref val) = row.value else {
            continue;
        };
        if chosen.contains(&row.id) {
            receipt.imported.insert(row.id.clone(), val.clone());
        } else {
            receipt.kept.insert(row.id.clone());
        }
    }
    receipt
}
