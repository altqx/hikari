use std::borrow::Cow;
use std::collections::HashMap;

use gpui::{Keystroke, Modifiers};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, HotkeyOverride};

use crate::keymap_data::{
    AUDIO_DEFAULTS, AUDIO_ORDER, EDITOR_ORDER, GLOBAL_ORDER, GRID_ORDER, HOTKEY_ACTIONS,
    HOTKEY_FTL_IDS, HOTKEY_NAMES, HOTKEY_SYMBOLS_BY_ID, HotkeyActionDef, HotkeyDefaultDef,
    MAIN_DEFAULTS, NODE_GRAPH_ORDER, VIDEO_ORDER,
};

pub const HOTKEY_WINDOWS: usize = 6;
pub const VIDEO_PLAY_PAUSE_ID: i32 = 2000;
pub const EDITOR_FIRST_ID: i32 = 3000;
pub const EDITOR_TAG_BUTTON_1_ID: i32 = 3100;
pub const EDITOR_TAG_BUTTON_20_ID: i32 = 3119;
pub const GRID_FIRST_ID: i32 = 4000;
pub const GLOBAL_FIRST_ID: i32 = 5000;
pub const GLOBAL_CLOSE_WINDOW_ID: i32 = 5263;
pub const NODE_GRAPH_FIRST_ID: i32 = 6000;
pub const NODE_GRAPH_LAST_ID: i32 = 6999;
pub const FIRST_SCRIPT_HOTKEY_ID: i32 = 30000;

/// Scope in which a keyboard shortcut is active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(usize)]
pub enum HotkeyWindow {
    #[default]
    Global = 0,
    Grid = 1,
    Editor = 2,
    Video = 3,
    Audio = 4,
    NodeGraph = 5,
}

impl HotkeyWindow {
    pub const ALL: [Self; HOTKEY_WINDOWS] = [
        Self::Global,
        Self::Grid,
        Self::Editor,
        Self::Video,
        Self::Audio,
        Self::NodeGraph,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn toml_table_name(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Grid => "grid",
            Self::Editor => "editor",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::NodeGraph => "nodeGraph",
        }
    }

    pub fn from_toml_table_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.toml_table_name() == name)
    }

    pub const fn letter(self) -> char {
        match self {
            Self::Global => 'G',
            Self::Grid => 'S',
            Self::Editor => 'E',
            Self::Video => 'V',
            Self::Audio => 'A',
            Self::NodeGraph => 'N',
        }
    }

    pub const fn from_letter(letter: char) -> Option<Self> {
        match letter {
            'G' => Some(Self::Global),
            'S' => Some(Self::Grid),
            'E' => Some(Self::Editor),
            'V' => Some(Self::Video),
            'A' => Some(Self::Audio),
            'N' => Some(Self::NodeGraph),
            _ => None,
        }
    }

    pub const fn fluent_id(self) -> &'static str {
        match self {
            Self::Global => "hotkeys-global-shortcut",
            Self::Grid => "hotkeys-grid-shortcut",
            Self::Editor => "hotkeys-line-editor-shortcut",
            Self::Video => "hotkeys-video-shortcut",
            Self::Audio => "hotkeys-audio-shortcut",
            Self::NodeGraph => "hotkeys-node-graph-shortcut",
        }
    }

    pub const fn order(self) -> &'static [i32] {
        match self {
            Self::Global => GLOBAL_ORDER,
            Self::Grid => GRID_ORDER,
            Self::Editor => EDITOR_ORDER,
            Self::Video => VIDEO_ORDER,
            Self::Audio => AUDIO_ORDER,
            Self::NodeGraph => NODE_GRAPH_ORDER,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HotkeyKey {
    pub id: i32,
    pub window: HotkeyWindow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub window: HotkeyWindow,
    pub action: String,
    pub legacy_id: Option<i32>,
    pub accel: String,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyMacroBinding {
    pub legacy_name: String,
    pub alias: String,
    pub keys: String,
}

pub const fn hotkey_actions() -> &'static [HotkeyActionDef] {
    HOTKEY_ACTIONS
}

pub const fn main_default_hotkeys() -> &'static [HotkeyDefaultDef] {
    MAIN_DEFAULTS
}

pub const fn audio_default_hotkeys() -> &'static [HotkeyDefaultDef] {
    AUDIO_DEFAULTS
}

pub fn hotkey_id_of(symbol: &str) -> Option<i32> {
    HOTKEY_ACTIONS
        .binary_search_by_key(&symbol, |a| a.symbol)
        .ok()
        .map(|idx| HOTKEY_ACTIONS[idx].id)
}

pub fn hotkey_symbol(id: i32) -> Option<&'static str> {
    HOTKEY_SYMBOLS_BY_ID
        .binary_search_by_key(&id, |&(row_id, _)| row_id)
        .ok()
        .map(|idx| HOTKEY_SYMBOLS_BY_ID[idx].1)
}

pub fn hotkey_name(id: i32) -> Option<&'static str> {
    HOTKEY_NAMES
        .binary_search_by_key(&id, |&(row_id, _)| row_id)
        .ok()
        .map(|idx| HOTKEY_NAMES[idx].1)
}

pub fn hotkey_ftl_id(id: i32) -> Option<&'static str> {
    HOTKEY_FTL_IDS
        .binary_search_by_key(&id, |&(row_id, _)| row_id)
        .ok()
        .map(|idx| HOTKEY_FTL_IDS[idx].1)
}

/// Returns the localized display label for a built-in hotkey action ID.
pub fn hotkey_label(id: i32, i18n: &I18n) -> Option<Cow<'_, str>> {
    hotkey_ftl_id(id).map(|ftl_id| i18n.get(ftl_id))
}

pub fn is_ai_command(symbol: &str) -> bool {
    symbol.ends_with("_AI") || symbol.contains("_AI_")
}

pub fn is_ai_command_id(id: i32) -> bool {
    hotkey_symbol(id).is_some_and(is_ai_command)
}

pub const fn is_retired_hotkey(id: i32) -> bool {
    matches!(
        id,
        5012 | 5015 | 5020..=5024 | 5031..=5035 | 5039 | 5104 | 5109
    )
}

pub const fn hotkey_window_of(id: i32) -> HotkeyWindow {
    if id < VIDEO_PLAY_PAUSE_ID {
        HotkeyWindow::Audio
    } else if id < EDITOR_FIRST_ID {
        HotkeyWindow::Video
    } else if id < GRID_FIRST_ID || (id >= EDITOR_TAG_BUTTON_1_ID && id <= EDITOR_TAG_BUTTON_20_ID)
    {
        HotkeyWindow::Editor
    } else if id < GLOBAL_FIRST_ID {
        HotkeyWindow::Grid
    } else if id >= NODE_GRAPH_FIRST_ID && id <= NODE_GRAPH_LAST_ID {
        HotkeyWindow::NodeGraph
    } else {
        HotkeyWindow::Global
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct NormalizedKey {
    control: bool,
    alt: bool,
    shift: bool,
    platform: bool,
    len: u8,
    bytes: [u8; 16],
}

impl NormalizedKey {
    fn from_keystroke(ks: &Keystroke) -> Option<Self> {
        let raw = ks.key.as_bytes();
        if raw.is_empty() || raw.len() > 16 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for (dst, &src) in bytes.iter_mut().zip(raw.iter()) {
            *dst = src.to_ascii_lowercase();
        }
        Some(Self {
            control: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
            len: raw.len() as u8,
            bytes,
        })
    }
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

fn accel_key_to_gpui(key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let mapped = match key {
        "Backspace" => "backspace",
        "Space" => "space",
        "Enter" | "Return" => "enter",
        "Tab" => "tab",
        "Pause" => "pause",
        "Escape" | "Esc" => "escape",
        "Left" => "left",
        "Right" => "right",
        "Up" => "up",
        "Down" => "down",
        "Insert" | "Ins" => "insert",
        "Delete" | "Del" => "delete",
        "Home" => "home",
        "End" => "end",
        "PgUp" | "PageUp" => "pageup",
        "PgDn" | "PageDown" => "pagedown",
        "Num Enter" => "numpadenter",
        "Num +" => "numpad+",
        "Num -" => "numpad-",
        "Num *" => "numpad*",
        "Num /" => "numpad/",
        "Num ." => "numpad.",
        "Num |" => "numpad|",
        _ => {
            if let Some(digit) = key.strip_prefix("Num ")
                && digit.len() == 1
                && digit.as_bytes()[0].is_ascii_digit()
            {
                return Some(format!("numpad{digit}"));
            }
            if let Some(num) = key.strip_prefix('F')
                && let Ok(n) = num.parse::<u8>()
                && (1..=12).contains(&n)
            {
                return Some(format!("f{n}"));
            }
            let mut chars = key.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            return Some(ch.to_ascii_lowercase().to_string());
        }
    };
    Some(mapped.to_owned())
}

fn gpui_key_to_accel(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "backspace" => "Backspace",
        "space" | " " => "Space",
        "enter" | "return" => "Enter",
        "tab" => "Tab",
        "pause" => "Pause",
        "escape" => "Escape",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "insert" => "Insert",
        "delete" => "Delete",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PgUp",
        "pagedown" => "PgDn",
        "numpadenter" => "Num Enter",
        "numpad+" => "Num +",
        "numpad-" => "Num -",
        "numpad*" => "Num *",
        "numpad/" => "Num /",
        "numpad." => "Num .",
        "numpad|" => "Num |",
        _ => {
            if let Some(digit) = lower.strip_prefix("numpad")
                && digit.len() == 1
                && digit.as_bytes()[0].is_ascii_digit()
            {
                return Some(format!("Num {digit}"));
            }
            if let Some(num) = lower.strip_prefix('f')
                && let Ok(n) = num.parse::<u8>()
                && (1..=12).contains(&n)
            {
                return Some(format!("F{n}"));
            }
            let mut chars = key.chars();
            let ch = chars.next()?;
            if chars.next().is_some() || ch.is_control() {
                return None;
            }
            return Some(ch.to_ascii_uppercase().to_string());
        }
    };
    Some(mapped.to_owned())
}

/// Parses a HikariSub accelerator string (for example `"Ctrl-Shift-O"`, `"PgDn"`, `"Num +"`) into a GPUI [`Keystroke`].
pub fn parse_accel(accel: &str) -> Option<Keystroke> {
    let (alt, control, shift, platform, key_part) = split_accel_parts(accel);
    let key = accel_key_to_gpui(key_part)?;
    Some(Keystroke {
        modifiers: Modifiers {
            control,
            alt,
            shift,
            platform,
            function: false,
        },
        key,
        key_char: None,
    })
}

/// Formats a GPUI [`Keystroke`] in HikariSub's stored accelerator syntax (`Alt-Ctrl-Shift-Key`).
pub fn format_accel(ks: &Keystroke) -> Option<String> {
    let key = gpui_key_to_accel(&ks.key)?;
    let mut out = String::new();
    if ks.modifiers.platform {
        out.push_str("Meta-");
    }
    if ks.modifiers.alt {
        out.push_str("Alt-");
    }
    if ks.modifiers.control {
        out.push_str("Ctrl-");
    }
    if ks.modifiers.shift {
        out.push_str("Shift-");
    }
    out.push_str(&key);
    Some(out)
}

/// Formats a stored accelerator for human-readable menu/tooltip display (`Ctrl+Shift+O`).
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

/// Converts a portable shortcut (`Ctrl+Shift+O`, `Num++`) back to stored accelerator form (`Ctrl-Shift-O`, `Num +`).
pub fn accel_of_portable(keys: &str) -> String {
    if keys.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    let mut start = 0;
    while start < keys.len() {
        let rest = &keys[start..];
        match rest.find('+') {
            Some(0) => {
                parts.push("+");
                break;
            }
            Some(rel) => {
                parts.push(&rest[..rel]);
                start += rel + 1;
            }
            None => {
                parts.push(rest);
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
    for (idx, part) in parts.iter().enumerate() {
        if idx + 1 < parts.len() {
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
            key.push_str(part);
        }
    }
    if num {
        if key == "Enter" {
            key = "Num Enter".to_owned();
        } else {
            key = format!("Num {key}");
        }
    } else {
        match key.as_str() {
            "Return" | "Enter" => key = "Enter".to_owned(),
            "Del" => key = "Delete".to_owned(),
            "Ins" => key = "Insert".to_owned(),
            "PgDown" => key = "PgDn".to_owned(),
            _ => {}
        }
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

/// Returns true when a focused text input should keep this keystroke rather than letting a hotkey steal it.
pub fn text_field_owns_key(ks: &Keystroke, allow_numpad_hotkeys: bool) -> bool {
    let m = ks.modifiers;
    if m.platform || m.alt {
        return false;
    }
    let key = ks.key.as_str();
    let no_mod = !m.control && !m.shift;
    let ctrl_only = m.control && !m.shift;
    let shift_only = !m.control && m.shift;
    let ctrl_shift = m.control && m.shift;

    if no_mod
        && matches!(
            key,
            "delete" | "backspace" | "left" | "right" | "up" | "down" | "enter"
        )
    {
        return true;
    }
    if ctrl_only
        && matches!(
            key,
            "backspace" | "delete" | "left" | "right" | "a" | "v" | "c" | "x"
        )
    {
        return true;
    }
    if shift_only && matches!(key, "left" | "right" | "up" | "down") {
        return true;
    }
    if ctrl_shift && matches!(key, "left" | "right") {
        return true;
    }
    if !allow_numpad_hotkeys
        && no_mod
        && let Some(digit) = key.strip_prefix("numpad")
        && digit.len() == 1
        && digit.as_bytes()[0].is_ascii_digit()
    {
        return true;
    }
    false
}

/// Validates a captured keystroke in the shortcut editor, matching `qt-final` refusal rules.
pub fn capture_hotkey(
    ks: &Keystroke,
    window: HotkeyWindow,
    command_id: Option<i32>,
) -> HotkeyCapture {
    let key_lower = ks.key.to_ascii_lowercase();
    if matches!(
        key_lower.as_str(),
        "shift" | "alt" | "control" | "platform" | "meta" | "super"
    ) {
        return HotkeyCapture::Ignored;
    }
    let has_mod = ks.modifiers.alt || ks.modifiers.control || ks.modifiers.shift;
    let is_ascii_printable = key_lower.len() == 1 && (31..127).contains(&key_lower.as_bytes()[0]);
    if !has_mod
        && matches!(window, HotkeyWindow::Global | HotkeyWindow::Editor)
        && is_ascii_printable
    {
        return HotkeyCapture::Refused(CaptureRefusal::NeedsModifier);
    }
    let only_ctrl = ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.shift;
    if only_ctrl && matches!(key_lower.as_str(), "v" | "c" | "x" | "z") {
        return HotkeyCapture::Refused(CaptureRefusal::ReservedClipboard);
    }
    if ks.modifiers.alt
        && !ks.modifiers.control
        && key_lower == "f4"
        && command_id != Some(GLOBAL_CLOSE_WINDOW_ID)
    {
        return HotkeyCapture::Refused(CaptureRefusal::ReservedAltF4);
    }
    match format_accel(ks) {
        Some(accel) => HotkeyCapture::Accepted(accel),
        None => HotkeyCapture::Ignored,
    }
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

/// Active keymap built from `qt-final` defaults overlaid with `hotkeys.toml` overrides.
#[derive(Debug, Clone, Default)]
pub struct Keymap {
    bindings: HashMap<String, [Option<String>; HOTKEY_WINDOWS]>,
    dispatch: HashMap<(HotkeyWindow, NormalizedKey), String>,
    generation: u64,
}

impl Keymap {
    pub fn with_defaults() -> Self {
        let mut map = Self::default();
        map.reset_to_defaults();
        map
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn binding_count(&self) -> usize {
        self.bindings
            .values()
            .map(|slots| slots.iter().filter(|s| s.is_some()).count())
            .sum()
    }

    pub fn reset_to_defaults(&mut self) {
        self.bindings.clear();
        for def in MAIN_DEFAULTS.iter().chain(AUDIO_DEFAULTS.iter()) {
            if is_retired_hotkey(def.id) || def.accel.is_empty() {
                continue;
            }
            let Some(symbol) = hotkey_symbol(def.id) else {
                continue;
            };
            self.insert_raw(def.window, symbol, def.accel);
        }
        self.rebuild_dispatch();
    }

    pub fn apply_overrides(&mut self, overrides: &[HotkeyOverride]) {
        for ov in overrides {
            let Some(window) = HotkeyWindow::from_toml_table_name(&ov.window) else {
                continue;
            };
            let action = if let Ok(id) = ov.action.parse::<i32>() {
                if is_retired_hotkey(id) {
                    continue;
                }
                hotkey_symbol(id).unwrap_or(ov.action.as_str()).to_owned()
            } else {
                if let Some(id) = hotkey_id_of(&ov.action)
                    && is_retired_hotkey(id)
                {
                    continue;
                }
                ov.action.clone()
            };
            let normalized = if ov.shortcut.contains('+') && !ov.shortcut.starts_with("Num ") {
                accel_of_portable(&ov.shortcut)
            } else {
                ov.shortcut.clone()
            };
            if normalized.is_empty() {
                self.remove_raw(window, &action);
            } else {
                self.insert_raw(window, &action, &normalized);
            }
        }
        self.rebuild_dispatch();
    }

    pub fn apply_automation_hotkeys(&mut self, macros: &[AutomationHotkey]) {
        for m in macros {
            let window =
                HotkeyWindow::from_toml_table_name(&m.window).unwrap_or(HotkeyWindow::Global);
            let action = format!("automation:{}", m.id);
            let normalized = if m.shortcut.contains('+') && !m.shortcut.starts_with("Num ") {
                accel_of_portable(&m.shortcut)
            } else {
                m.shortcut.clone()
            };
            if normalized.is_empty() {
                self.remove_raw(window, &action);
            } else {
                self.insert_raw(window, &action, &normalized);
            }
        }
        self.rebuild_dispatch();
    }

    pub fn set_binding(&mut self, window: HotkeyWindow, action: impl Into<String>, accel: &str) {
        let action = action.into();
        if accel.is_empty() {
            self.remove_raw(window, &action);
        } else {
            self.insert_raw(window, &action, accel);
        }
        self.rebuild_dispatch();
    }

    pub fn clear_binding(&mut self, window: HotkeyWindow, action: &str) {
        self.remove_raw(window, action);
        self.rebuild_dispatch();
    }

    /// Resolves a live keystroke against `scope`, falling back to [`HotkeyWindow::Global`].
    pub fn resolve_keystroke(
        &self,
        scope: HotkeyWindow,
        ks: &Keystroke,
        in_text_field: bool,
        allow_numpad_hotkeys: bool,
    ) -> Option<&str> {
        if in_text_field && text_field_owns_key(ks, allow_numpad_hotkeys) {
            return None;
        }
        let key = NormalizedKey::from_keystroke(ks)?;
        if let Some(action) = self.dispatch.get(&(scope, key)) {
            return Some(action.as_str());
        }
        if scope != HotkeyWindow::Global
            && let Some(action) = self.dispatch.get(&(HotkeyWindow::Global, key))
        {
            return Some(action.as_str());
        }
        None
    }

    pub fn shortcut_for(&self, action: &str, preferred: Option<HotkeyWindow>) -> Option<&str> {
        let slots = self.bindings.get(action)?;
        if let Some(window) = preferred
            && let Some(accel) = slots[window.index()].as_deref()
        {
            return Some(accel);
        }
        if let Some(accel) = slots[HotkeyWindow::Global.index()].as_deref() {
            return Some(accel);
        }
        slots.iter().find_map(|s| s.as_deref())
    }

    pub fn display_shortcut_for(
        &self,
        action: &str,
        preferred: Option<HotkeyWindow>,
    ) -> Option<String> {
        self.shortcut_for(action, preferred).map(display_shortcut)
    }

    pub fn conflicts_for(&self, accel: &str) -> Vec<(HotkeyWindow, String)> {
        let Some(target) = parse_accel(accel).and_then(|ks| NormalizedKey::from_keystroke(&ks))
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (action, slots) in &self.bindings {
            for (idx, slot) in slots.iter().enumerate() {
                if let Some(bound) = slot.as_deref()
                    && parse_accel(bound)
                        .and_then(|ks| NormalizedKey::from_keystroke(&ks))
                        .is_some_and(|k| k == target)
                {
                    out.push((HotkeyWindow::ALL[idx], action.clone()));
                }
            }
        }
        out.sort();
        out
    }

    pub fn all_bindings(&self) -> Vec<HotkeyBinding> {
        let mut out = Vec::new();
        for (action, slots) in &self.bindings {
            let legacy_id = hotkey_id_of(action);
            for (idx, slot) in slots.iter().enumerate() {
                if let Some(accel) = slot {
                    out.push(HotkeyBinding {
                        window: HotkeyWindow::ALL[idx],
                        action: action.clone(),
                        legacy_id,
                        accel: accel.clone(),
                    });
                }
            }
        }
        out.sort_by(|a, b| {
            a.window
                .cmp(&b.window)
                .then_with(|| a.action.cmp(&b.action))
        });
        out
    }

    fn insert_raw(&mut self, window: HotkeyWindow, action: &str, accel: &str) {
        if let Some(slots) = self.bindings.get_mut(action) {
            slots[window.index()] = Some(accel.to_owned());
        } else {
            let mut slots: [Option<String>; HOTKEY_WINDOWS] = Default::default();
            slots[window.index()] = Some(accel.to_owned());
            self.bindings.insert(action.to_owned(), slots);
        }
    }

    fn remove_raw(&mut self, window: HotkeyWindow, action: &str) {
        if let Some(slots) = self.bindings.get_mut(action) {
            slots[window.index()] = None;
            if slots.iter().all(Option::is_none) {
                self.bindings.remove(action);
            }
        }
    }

    fn rebuild_dispatch(&mut self) {
        self.dispatch.clear();
        for (action, slots) in &self.bindings {
            for (idx, slot) in slots.iter().enumerate() {
                if let Some(accel) = slot.as_deref()
                    && let Some(ks) = parse_accel(accel)
                    && let Some(key) = NormalizedKey::from_keystroke(&ks)
                {
                    self.dispatch
                        .insert((HotkeyWindow::ALL[idx], key), action.clone());
                }
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }
}
