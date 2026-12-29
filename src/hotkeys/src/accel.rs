use std::collections::BTreeMap;

use crate::ids::{GLOBAL_CLOSE_WINDOW_ID, HotkeyWindow};

/// wxWidgets key codes matching `qt-final`'s legacy key capture and accelerator tables.
pub mod wxk {
    pub const BACK: i32 = 8;
    pub const TAB: i32 = 9;
    pub const RETURN: i32 = 13;
    pub const ESCAPE: i32 = 27;
    pub const SPACE: i32 = 32;
    pub const DELETE: i32 = 127;
    pub const SHIFT: i32 = 306;
    pub const ALT: i32 = 307;
    pub const CONTROL: i32 = 308;
    pub const PAUSE: i32 = 310;
    pub const END: i32 = 312;
    pub const HOME: i32 = 313;
    pub const LEFT: i32 = 314;
    pub const UP: i32 = 315;
    pub const RIGHT: i32 = 316;
    pub const DOWN: i32 = 317;
    pub const INSERT: i32 = 322;
    pub const NUMPAD0: i32 = 324;
    pub const F1: i32 = 340;
    pub const F4: i32 = 343;
    pub const F24: i32 = 363;
    pub const PAGE_UP: i32 = 366;
    pub const PAGE_DOWN: i32 = 367;
    pub const NUMPAD_ENTER: i32 = 370;
    pub const NUMPAD_HOME: i32 = 375;
    pub const NUMPAD_DELETE: i32 = 385;
    pub const NUMPAD_MULTIPLY: i32 = 387;
    pub const NUMPAD_ADD: i32 = 388;
    pub const NUMPAD_SEPARATOR: i32 = 389;
    pub const NUMPAD_SUBTRACT: i32 = 390;
    pub const NUMPAD_DECIMAL: i32 = 391;
    pub const NUMPAD_DIVIDE: i32 = 392;
    pub const WINDOWS_LEFT: i32 = 393;
}

const MOD_ALT: u8 = 1;
const MOD_CTRL: u8 = 2;
const MOD_SHIFT: u8 = 4;

/// Key names indexed by wxWidgets key code.
pub fn hotkey_key_names() -> BTreeMap<i32, String> {
    let mut k = BTreeMap::new();
    k.insert(wxk::BACK, "Backspace".to_owned());
    k.insert(wxk::SPACE, "Space".to_owned());
    k.insert(wxk::RETURN, "Enter".to_owned());
    k.insert(wxk::TAB, "Tab".to_owned());
    k.insert(wxk::PAUSE, "Pause".to_owned());
    k.insert(wxk::LEFT, "Left".to_owned());
    k.insert(wxk::RIGHT, "Right".to_owned());
    k.insert(wxk::UP, "Up".to_owned());
    k.insert(wxk::DOWN, "Down".to_owned());
    k.insert(wxk::INSERT, "Insert".to_owned());
    k.insert(wxk::DELETE, "Delete".to_owned());
    k.insert(wxk::HOME, "Home".to_owned());
    k.insert(wxk::END, "End".to_owned());
    k.insert(wxk::PAGE_UP, "PgUp".to_owned());
    k.insert(wxk::PAGE_DOWN, "PgDn".to_owned());
    for i in 0..10 {
        k.insert(wxk::NUMPAD0 + i, format!("Num {i}"));
    }
    k.insert(wxk::NUMPAD_ADD, "Num +".to_owned());
    k.insert(wxk::NUMPAD_SUBTRACT, "Num -".to_owned());
    k.insert(wxk::NUMPAD_SEPARATOR, "Num |".to_owned());
    k.insert(wxk::NUMPAD_MULTIPLY, "Num *".to_owned());
    k.insert(wxk::NUMPAD_DIVIDE, "Num /".to_owned());
    k.insert(wxk::NUMPAD_DECIMAL, "Num .".to_owned());
    k.insert(wxk::NUMPAD_ENTER, "Num Enter".to_owned());
    for i in 0..12 {
        k.insert(wxk::F1 + i, format!("F{}", i + 1));
    }
    k
}

fn key_name_of_code(code: i32) -> Option<String> {
    match code {
        wxk::BACK => Some("Backspace".to_owned()),
        wxk::SPACE => Some("Space".to_owned()),
        wxk::RETURN => Some("Enter".to_owned()),
        wxk::TAB => Some("Tab".to_owned()),
        wxk::PAUSE => Some("Pause".to_owned()),
        wxk::LEFT => Some("Left".to_owned()),
        wxk::RIGHT => Some("Right".to_owned()),
        wxk::UP => Some("Up".to_owned()),
        wxk::DOWN => Some("Down".to_owned()),
        wxk::INSERT => Some("Insert".to_owned()),
        wxk::DELETE => Some("Delete".to_owned()),
        wxk::HOME => Some("Home".to_owned()),
        wxk::END => Some("End".to_owned()),
        wxk::PAGE_UP => Some("PgUp".to_owned()),
        wxk::PAGE_DOWN => Some("PgDn".to_owned()),
        c if (wxk::NUMPAD0..wxk::NUMPAD0 + 10).contains(&c) => {
            Some(format!("Num {}", c - wxk::NUMPAD0))
        }
        wxk::NUMPAD_ADD => Some("Num +".to_owned()),
        wxk::NUMPAD_SUBTRACT => Some("Num -".to_owned()),
        wxk::NUMPAD_SEPARATOR => Some("Num |".to_owned()),
        wxk::NUMPAD_MULTIPLY => Some("Num *".to_owned()),
        wxk::NUMPAD_DIVIDE => Some("Num /".to_owned()),
        wxk::NUMPAD_DECIMAL => Some("Num .".to_owned()),
        wxk::NUMPAD_ENTER => Some("Num Enter".to_owned()),
        c if (wxk::F1..wxk::F1 + 12).contains(&c) => Some(format!("F{}", c - wxk::F1 + 1)),
        _ => None,
    }
}

fn code_of_key_name(key: &str) -> Option<i32> {
    match key {
        "Backspace" => Some(wxk::BACK),
        "Space" => Some(wxk::SPACE),
        "Enter" => Some(wxk::RETURN),
        "Tab" => Some(wxk::TAB),
        "Pause" => Some(wxk::PAUSE),
        "Left" => Some(wxk::LEFT),
        "Right" => Some(wxk::RIGHT),
        "Up" => Some(wxk::UP),
        "Down" => Some(wxk::DOWN),
        "Insert" => Some(wxk::INSERT),
        "Delete" => Some(wxk::DELETE),
        "Home" => Some(wxk::HOME),
        "End" => Some(wxk::END),
        "PgUp" => Some(wxk::PAGE_UP),
        "PgDn" => Some(wxk::PAGE_DOWN),
        "Num +" => Some(wxk::NUMPAD_ADD),
        "Num -" => Some(wxk::NUMPAD_SUBTRACT),
        "Num |" => Some(wxk::NUMPAD_SEPARATOR),
        "Num *" => Some(wxk::NUMPAD_MULTIPLY),
        "Num /" => Some(wxk::NUMPAD_DIVIDE),
        "Num ." => Some(wxk::NUMPAD_DECIMAL),
        "Num Enter" => Some(wxk::NUMPAD_ENTER),
        _ => {
            if let Some(rest) = key.strip_prefix("Num ")
                && rest.len() == 1
                && let Some(d) = rest.as_bytes()[0].checked_sub(b'0')
                && d < 10
            {
                return Some(wxk::NUMPAD0 + i32::from(d));
            }
            if let Some(rest) = key.strip_prefix('F')
                && let Ok(n) = rest.parse::<i32>()
                && (1..=12).contains(&n)
            {
                return Some(wxk::F1 + n - 1);
            }
            None
        }
    }
}

pub fn modifiers_of(accel: &str) -> u8 {
    let mut m = 0;
    if accel.contains("Alt-") {
        m |= MOD_ALT;
    }
    if accel.contains("Shift-") {
        m |= MOD_SHIFT;
    }
    if accel.contains("Ctrl-") {
        m |= MOD_CTRL;
    }
    m
}

pub fn key_text_of(accel: &str) -> &str {
    if accel.ends_with('-') {
        return "-";
    }
    match accel.rfind('-') {
        Some(dash) => &accel[dash + 1..],
        None => accel,
    }
}

fn utf16_len_and_first(text: &str) -> (usize, Option<char>) {
    let mut units = 0usize;
    let mut first = None;
    for ch in text.chars() {
        if first.is_none() {
            first = Some(ch);
        }
        units += ch.len_utf16();
    }
    (units, first)
}

pub fn key_code_of(key_text: &str) -> i32 {
    if let Some(code) = code_of_key_name(key_text) {
        return code;
    }
    let (units, first) = utf16_len_and_first(key_text);
    if units < 2 {
        first.map_or(0, |ch| ch as i32)
    } else {
        0
    }
}

fn qt_key_name(code: i32) -> Option<String> {
    match code {
        wxk::BACK => Some("Backspace".to_owned()),
        wxk::SPACE => Some("Space".to_owned()),
        wxk::RETURN => Some("Return".to_owned()),
        wxk::TAB => Some("Tab".to_owned()),
        wxk::PAUSE => Some("Pause".to_owned()),
        wxk::LEFT => Some("Left".to_owned()),
        wxk::RIGHT => Some("Right".to_owned()),
        wxk::UP => Some("Up".to_owned()),
        wxk::DOWN => Some("Down".to_owned()),
        wxk::INSERT => Some("Ins".to_owned()),
        wxk::DELETE => Some("Del".to_owned()),
        wxk::HOME => Some("Home".to_owned()),
        wxk::END => Some("End".to_owned()),
        wxk::PAGE_UP => Some("PgUp".to_owned()),
        wxk::PAGE_DOWN => Some("PgDown".to_owned()),
        wxk::NUMPAD_ADD => Some("Num++".to_owned()),
        wxk::NUMPAD_SUBTRACT => Some("Num+-".to_owned()),
        wxk::NUMPAD_MULTIPLY => Some("Num+*".to_owned()),
        wxk::NUMPAD_DIVIDE => Some("Num+/".to_owned()),
        wxk::NUMPAD_DECIMAL => Some("Num+.".to_owned()),
        wxk::NUMPAD_ENTER => Some("Num+Enter".to_owned()),
        wxk::NUMPAD_SEPARATOR => None,
        c if (wxk::NUMPAD0..wxk::NUMPAD0 + 10).contains(&c) => {
            Some(format!("Num+{}", c - wxk::NUMPAD0))
        }
        c if (wxk::F1..wxk::F1 + 12).contains(&c) => Some(format!("F{}", c - wxk::F1 + 1)),
        c if (33..127).contains(&c) => Some((c as u8 as char).to_string()),
        _ => None,
    }
}

/// Returns the offending key text when `accel` names neither a known key nor a single UTF-16 unit.
pub fn invalid_hotkey_key(accel: &str) -> Option<String> {
    if accel.is_empty() {
        return None;
    }
    let key = key_text_of(accel);
    if code_of_key_name(key).is_some() {
        return None;
    }
    let (units, _) = utf16_len_and_first(key);
    if units >= 2 {
        Some(key.to_owned())
    } else {
        None
    }
}

/// Converts a stored accelerator (`Ctrl-Shift-O`, `Num +`) to Qt sequence form (`Ctrl+Shift+O`, `Num++`).
pub fn qt_keys_of_accel(accel: &str) -> String {
    if accel.is_empty() {
        return String::new();
    }
    let code = key_code_of(key_text_of(accel));
    if code == 0 {
        return String::new();
    }
    let Some(key) = qt_key_name(code) else {
        return String::new();
    };
    let m = modifiers_of(accel);
    let mut out = String::new();
    if m & MOD_CTRL != 0 {
        out.push_str("Ctrl+");
    }
    if m & MOD_ALT != 0 {
        out.push_str("Alt+");
    }
    if m & MOD_SHIFT != 0 {
        out.push_str("Shift+");
    }
    out.push_str(&key);
    out
}

/// Converts a legacy dash-joined accelerator (`Ctrl-Shift--`) to portable `+`-joined form (`Ctrl+Shift+-`).
pub fn portable_keys(accel: &str) -> String {
    let mut out = String::with_capacity(accel.len());
    let mut start = 0;
    while start < accel.len() {
        let rest = &accel[start..];
        match rest.find('-') {
            Some(0) => {
                out.push('-');
                break;
            }
            None => {
                out.push_str(rest);
                break;
            }
            Some(rel) if rel + 1 == rest.len() => {
                out.push_str(&rest[..rel]);
                out.push('-');
                break;
            }
            Some(rel) => {
                out.push_str(&rest[..rel]);
                out.push('+');
                start += rel + 1;
            }
        }
    }
    out
}

fn split_accel_parts(accel: &str) -> (bool, bool, bool, bool, &str) {
    let mut alt = false;
    let mut ctrl = false;
    let mut shift = false;
    let mut meta = false;
    let mut rest = accel.trim();

    loop {
        if let Some(after) = rest.strip_prefix("Alt-") {
            alt = true;
            rest = after;
        } else if let Some(after) = rest.strip_prefix("Ctrl-") {
            ctrl = true;
            rest = after;
        } else if let Some(after) = rest.strip_prefix("Shift-") {
            shift = true;
            rest = after;
        } else if let Some(after) = rest.strip_prefix("Meta-") {
            meta = true;
            rest = after;
        } else {
            break;
        }
    }

    (alt, ctrl, shift, meta, rest)
}

/// Shows a stored accelerator the way qt-final's menus, Quick Open and tooltips did: modifiers joined with `+`,
/// key names as stored (`Alt+Delete`, `Ctrl+PgDn`, `Ctrl+Num +`).
pub fn shown_keys(accel: &str) -> String {
    const MODIFIERS: [&str; 6] = ["Ctrl-", "Shift-", "Alt-", "Meta-", "Win-", "Cmd-"];
    let mut out = String::with_capacity(accel.len());
    let mut rest = accel;
    while !rest.is_empty() {
        if let Some(m) = MODIFIERS.iter().find(|m| rest.starts_with(**m)) {
            out.push_str(&m[..m.len() - 1]);
            out.push('+');
            rest = &rest[m.len()..];
        } else {
            let ch = rest.chars().next().unwrap_or_default();
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

/// Formats a stored accelerator as Qt portable key text (`Ctrl+Shift+O`, `Num++`).
pub fn display_shortcut(accel: &str) -> String {
    if accel.is_empty() {
        return String::new();
    }
    let (alt, ctrl, shift, meta, key_part) = split_accel_parts(accel);
    let key_display = match key_part {
        "PgDn" => "PgDn",
        "PgUp" => "PgUp",
        "Delete" => "Del",
        "Insert" => "Ins",
        "Num Enter" => "Num+Enter",
        "Num +" => "Num++",
        "Num -" => "Num+-",
        "Num *" => "Num+*",
        "Num /" => "Num+/",
        "Num ." => "Num+.",
        other => {
            if let Some(digit) = other.strip_prefix("Num ") {
                let mut out = String::new();
                if meta {
                    out.push_str("Meta+");
                }
                if ctrl {
                    out.push_str("Ctrl+");
                }
                if alt {
                    out.push_str("Alt+");
                }
                if shift {
                    out.push_str("Shift+");
                }
                out.push_str("Num+");
                out.push_str(digit);
                return out;
            }
            other
        }
    };
    let mut out = String::new();
    if meta {
        out.push_str("Meta+");
    }
    if ctrl {
        out.push_str("Ctrl+");
    }
    if alt {
        out.push_str("Alt+");
    }
    if shift {
        out.push_str("Shift+");
    }
    out.push_str(key_display);
    out
}

/// Converts a Qt/portable shortcut (`Ctrl+Shift+O`, `Num++`) back to stored accelerator form (`Alt-Ctrl-Shift-O`, `Num +`).
pub fn accel_of_qt_keys(keys: &str) -> String {
    accel_of_portable(keys)
}

/// Converts a portable shortcut (`Ctrl+Shift+O`, `Num++`) back to stored accelerator form (`Alt-Ctrl-Shift-O`, `Num +`).
pub fn accel_of_portable(keys: &str) -> String {
    if keys.is_empty() {
        return String::new();
    }
    let is_stored_plus = matches!(split_accel_parts(keys).4, "+" | "Num +");
    if is_stored_plus {
        return keys.to_owned();
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0usize;
    while start < keys.len() {
        match keys[start..].find('+') {
            Some(0) => {
                parts.push("+");
                break;
            }
            Some(rel) => {
                parts.push(&keys[start..start + rel]);
                start += rel + 1;
            }
            None => {
                parts.push(&keys[start..]);
                break;
            }
        }
    }
    let mut alt = false;
    let mut ctrl = false;
    let mut shift = false;
    let mut num = false;
    let mut meta = String::new();
    let mut key = String::new();
    let last = parts.len().saturating_sub(1);
    for (idx, part) in parts.iter().enumerate() {
        if idx < last {
            match *part {
                "Alt" => alt = true,
                "Ctrl" => ctrl = true,
                "Shift" => shift = true,
                "Num" => num = true,
                other => {
                    meta.push_str(other);
                    meta.push('-');
                }
            }
        } else {
            key = (*part).to_owned();
        }
    }
    if num {
        if key == "Enter" {
            key = "Num Enter".to_owned();
        } else {
            key = format!("Num {key}");
        }
    } else {
        key = match key.as_str() {
            "Return" | "Enter" => "Enter".to_owned(),
            "Del" => "Delete".to_owned(),
            "Ins" => "Insert".to_owned(),
            "PgDown" => "PgDn".to_owned(),
            _ => key,
        };
    }
    let mut out = meta;
    if alt {
        out.push_str("Alt-");
    }
    if ctrl {
        out.push_str("Ctrl-");
    }
    if shift {
        out.push_str("Shift-");
    }
    out.push_str(&key);
    out
}

pub fn same_chord(a: &str, b: &str) -> bool {
    split_accel_parts(a) == split_accel_parts(b)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyPress {
    pub key: i32,
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub only_ctrl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureRefusal {
    NeedsModifier,
    ReservedClipboard,
    ReservedAltF4,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyCapture {
    Ignored,
    Refused(CaptureRefusal),
    Accepted(String),
}

/// Validates a wx-keystroke press in the shortcut capture window, matching `qt-final` refusal rules.
pub fn capture_press(press: &HotkeyPress, window: HotkeyWindow, command_id: i32) -> HotkeyCapture {
    let key = press.key;
    if matches!(key, wxk::SHIFT | wxk::ALT | wxk::CONTROL) {
        return HotkeyCapture::Ignored;
    }
    let mut prefix = String::new();
    if press.alt {
        prefix.push_str("Alt-");
    }
    if press.ctrl {
        prefix.push_str("Ctrl-");
    }
    if press.shift {
        prefix.push_str("Shift-");
    }
    if prefix.is_empty()
        && matches!(window, HotkeyWindow::Global | HotkeyWindow::Editor)
        && (31..127).contains(&key)
    {
        return HotkeyCapture::Refused(CaptureRefusal::NeedsModifier);
    }
    if press.only_ctrl
        && matches!(
            key,
            x if x == b'V' as i32 || x == b'C' as i32 || x == b'X' as i32 || x == b'Z' as i32
        )
    {
        return HotkeyCapture::Refused(CaptureRefusal::ReservedClipboard);
    }
    if press.alt && !press.ctrl && key == wxk::F4 && command_id != GLOBAL_CLOSE_WINDOW_ID {
        return HotkeyCapture::Refused(CaptureRefusal::ReservedAltF4);
    }
    let key_text = match key_name_of_code(key) {
        Some(name) => name,
        None if (36..=96).contains(&key) => (key as u8 as char).to_string(),
        None => return HotkeyCapture::Ignored,
    };
    prefix.push_str(&key_text);
    HotkeyCapture::Accepted(prefix)
}

/// Returns true when a focused Line editor text field keeps `accel` regardless of bindings.
pub fn text_field_owns_accel(accel: &str, allow_numpad_hotkeys: bool) -> bool {
    const OWNED: &[(u8, i32)] = &[
        (0, wxk::DELETE),
        (0, wxk::BACK),
        (MOD_CTRL, wxk::BACK),
        (MOD_CTRL, wxk::DELETE),
        (0, wxk::LEFT),
        (0, wxk::RIGHT),
        (0, wxk::UP),
        (0, wxk::DOWN),
        (MOD_CTRL, wxk::LEFT),
        (MOD_CTRL, wxk::RIGHT),
        (MOD_SHIFT, wxk::LEFT),
        (MOD_SHIFT, wxk::RIGHT),
        (MOD_SHIFT, wxk::UP),
        (MOD_SHIFT, wxk::DOWN),
        (MOD_SHIFT | MOD_CTRL, wxk::LEFT),
        (MOD_SHIFT | MOD_CTRL, wxk::RIGHT),
        (MOD_CTRL, b'A' as i32),
        (MOD_CTRL, b'V' as i32),
        (MOD_CTRL, b'C' as i32),
        (MOD_CTRL, b'X' as i32),
        (0, wxk::RETURN),
    ];
    if accel.is_empty() {
        return false;
    }
    let m = modifiers_of(accel);
    let code = key_code_of(key_text_of(accel));
    if OWNED.contains(&(m, code)) {
        return true;
    }
    !allow_numpad_hotkeys && m == 0 && (wxk::NUMPAD0..wxk::NUMPAD0 + 10).contains(&code)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyMacroBinding {
    pub legacy_name: String,
    pub alias: String,
    pub keys: String,
}

/// Converts legacy `"Script foo.lua-0"` names to `"foo.lua:0"`.
pub fn alias_of_legacy_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("Script ")?;
    let (file, digits) = rest.rsplit_once('-')?;
    if file.is_empty() || digits.is_empty() {
        return None;
    }
    let ordinal: i32 = digits.parse().ok()?;
    if ordinal < 0 {
        return None;
    }
    Some(format!("{file}:{ordinal}"))
}

pub fn legacy_name_of(file_name: &str, ordinal: i32) -> String {
    format!("Script {file_name}-{ordinal}")
}

/// Extracts legacy `Script <file>-<n>=<accel>` macro bindings from legacy `Hotkeys.txt` text.
pub fn parse_legacy_script_hotkeys(text: &str) -> Vec<LegacyMacroBinding> {
    let mut out = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if !line.starts_with("Script ") {
            continue;
        }
        let Some((legacy_name, rhs)) = line.rsplit_once('=') else {
            continue;
        };
        if rhs.is_empty() {
            continue;
        }
        let Some(alias) = alias_of_legacy_name(legacy_name) else {
            continue;
        };
        out.push(LegacyMacroBinding {
            legacy_name: legacy_name.to_owned(),
            alias,
            keys: portable_keys(rhs),
        });
    }
    out
}
