use crate::convert::{convert, parse_integer};
use crate::definitions::SETTING_DEFINITIONS;
use crate::files::FileStorage;
use crate::migrations::{
    AUTOMATION_HOTKEYS_SETTING, FOLDED_SETTINGS, GRID_TAGS_MODE_SETTING,
    INTERIM_AUTOMATION_HOTKEYS_GROUP, INTERIM_KEYS, INTERIM_SHIFT_OPTION_BITS, RENAMED_SETTINGS,
    RETIRED_HIDE_TAGS_SETTING, RETIRED_SETTINGS, fold_into, grid_tags_mode_of_hide_tags,
};
use crate::schema::{SettingDisposition, find_setting};
use crate::settings::Defaults;
use crate::storage::SettingsStorage;
use crate::value::{SettingType, SettingValue};
use std::collections::BTreeMap;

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

pub(crate) fn apply_ini_into_storage(
    ini_text: &str,
    defaults: Defaults,
    storage: &mut FileStorage,
) {
    let mut ini = parse_qt_ini(ini_text);
    migrate_qt_ini(&mut ini);
    for setting in SETTING_DEFINITIONS {
        if setting.disposition == SettingDisposition::Excluded {
            continue;
        }
        let key = format!("{}/{}", setting.scope.name(), setting.id);
        if let Some(raw) = ini.get(&key) {
            let value = defaults.stored_value(setting, raw.to_setting_value(setting.setting_type));
            storage.write(setting, value);
        }
    }
}
