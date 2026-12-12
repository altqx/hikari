use std::borrow::Cow;
use std::collections::HashMap;

use gpui::{Keystroke, Modifiers};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, HotkeyOverride};

pub use hikari_hotkeys::{
    AUDIO_DEFAULTS, AUDIO_ORDER, CaptureRefusal, EDITOR_FIRST_ID, EDITOR_ORDER,
    EDITOR_TAG_BUTTON_1_ID, EDITOR_TAG_BUTTON_20_ID, FIRST_SCRIPT_HOTKEY_ID,
    GLOBAL_CLOSE_WINDOW_ID, GLOBAL_FIRST_ID, GLOBAL_ORDER, GRID_FIRST_ID, GRID_ORDER,
    HOTKEY_ACTIONS, HOTKEY_FTL_IDS, HOTKEY_NAMES, HOTKEY_SYMBOLS_BY_ID, HOTKEY_WINDOWS,
    HotkeyActionDef, HotkeyBinding, HotkeyCapture, HotkeyDefaultDef, HotkeyKey, HotkeyWindow,
    LegacyMacroBinding, MAIN_DEFAULTS, NODE_GRAPH_FIRST_ID, NODE_GRAPH_LAST_ID, NODE_GRAPH_ORDER,
    VIDEO_ORDER, VIDEO_PLAY_PAUSE_ID, accel_of_portable, alias_of_legacy_name,
    audio_default_hotkeys, display_shortcut, hotkey_actions, hotkey_ftl_id, hotkey_id_of,
    hotkey_name, hotkey_symbol, hotkey_window_of, is_ai_command, is_ai_command_id,
    is_retired_hotkey, legacy_name_of, main_default_hotkeys, parse_legacy_script_hotkeys,
    portable_keys,
};

/// Returns the localized display label for a built-in hotkey action ID.
pub fn hotkey_label(id: i32, i18n: &I18n) -> Option<Cow<'_, str>> {
    hotkey_ftl_id(id).map(|ftl_id| i18n.get(ftl_id))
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
