use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use gpui::{
    App, Bounds, Context, Entity, EventEmitter, Global, Keystroke, KeystrokeEvent, Modifiers,
    Pixels, Point, Subscription, Window,
};
use hikari_hotkeys::{
    AUDIO_COMMIT_ID, AUDIO_NEXT_ID, Hotkey, HotkeyAnswer, HotkeyConflict, HotkeyMap,
    HotkeyNowResult, RegisteredMacroCommand, RegisteredPluginCommand, SavedScriptBinding,
    ScriptShortcutRegistry, UnusableMacro, VIDEO_5_SECONDS_BACKWARD_ID, default_hotkey,
    default_hotkeys, invalid_hotkey_key, map_hotkey_now, map_hotkey_now_conflict, same_chord,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{AutomationHotkey, HotkeyOverride, ids};

use crate::adapters::{SettingsChanged, SettingsEntity};
use crate::app_log::{LogSeverity, notice};
use crate::hotkey_capture::{HotkeyCaptureConflict, HotkeyCaptureHandle};
use crate::seams_adapters::I18nHandle;

pub use hikari_hotkeys::{
    AUDIO_DEFAULTS, AUDIO_ORDER, CaptureRefusal, CommandsByKind, CustomShortcutKind,
    EDITOR_FIRST_ID, EDITOR_ORDER, EDITOR_TAG_BUTTON_1_ID, EDITOR_TAG_BUTTON_20_ID,
    FIRST_SCRIPT_HOTKEY_ID, GLOBAL_CLOSE_WINDOW_ID, GLOBAL_FIRST_ID, GLOBAL_ORDER, GRID_FIRST_ID,
    GRID_ORDER, HOTKEY_ACTIONS, HOTKEY_FTL_IDS, HOTKEY_NAMES, HOTKEY_SYMBOLS_BY_ID, HOTKEY_WINDOWS,
    HotkeyActionDef, HotkeyBinding, HotkeyCapture, HotkeyDefaultDef, HotkeyKey, HotkeyWindow,
    LegacyMacroBinding, LegacyScriptImport, MAIN_DEFAULTS, NODE_GRAPH_FIRST_ID, NODE_GRAPH_LAST_ID,
    NODE_GRAPH_ORDER, ScriptCommandEntry, VIDEO_ORDER, VIDEO_PLAY_PAUSE_ID, accel_of_portable,
    alias_of_legacy_name, audio_default_hotkeys, display_shortcut, hotkey_actions, hotkey_ftl_id,
    hotkey_id_of, hotkey_name, hotkey_symbol, hotkey_window_of, is_ai_command, is_ai_command_id,
    is_retired_hotkey, legacy_name_of, main_default_hotkeys, parse_legacy_script_hotkeys,
    portable_keys, shown_keys,
};

/// Returns the localized display label for a built-in hotkey action ID.
pub fn hotkey_label(id: i32, i18n: &I18n) -> Option<Cow<'_, str>> {
    hotkey_ftl_id(id).map(|ftl_id| i18n.get(ftl_id))
}

/// Returns the Fluent message ID for a short window scope name (`Global`, `Subtitles`, `Editor`, `Video`, `Audio`, `Node graph`).
pub const fn hotkey_window_short_ftl_id(window: HotkeyWindow) -> &'static str {
    match window {
        HotkeyWindow::Global => "hotkeys-global",
        HotkeyWindow::Grid => "hotkeys-subtitles",
        HotkeyWindow::Editor => "hotkeys-editor",
        HotkeyWindow::Video => "hotkeys-video",
        HotkeyWindow::Audio => "hotkeys-audio",
        HotkeyWindow::NodeGraph => "hotkeys-node-graph",
    }
}

/// Returns the localized short window scope label for `window`.
pub fn hotkey_window_label(window: HotkeyWindow, i18n: &I18n) -> Cow<'_, str> {
    i18n.get(hotkey_window_short_ftl_id(window))
}

/// Returns the Fluent message ID explaining why a captured shortcut was refused.
pub const fn capture_refusal_ftl(refusal: CaptureRefusal) -> &'static str {
    match refusal {
        CaptureRefusal::NeedsModifier => "hotkeys-global-and-editor-shortcuts-must",
        CaptureRefusal::ReservedClipboard => "hotkeys-you-cannot-use-shortcuts-for",
        CaptureRefusal::ReservedAltF4 => "hotkeys-alt-f4-is-kept-for",
    }
}

/// Returns the localized refusal message for `refusal`.
pub fn capture_refusal_text(refusal: CaptureRefusal, i18n: &I18n) -> Cow<'_, str> {
    i18n.get(capture_refusal_ftl(refusal))
}

/// Returns the Fluent message ID explaining why a stored retired shortcut was removed.
pub const fn retired_hotkey_notice_ftl(id: i32) -> Option<&'static str> {
    match id {
        5031 => Some("hotkeys-the-shortcut-of-view-all"),
        5032 => Some("hotkeys-the-shortcut-of-view-audio"),
        5033 => Some("hotkeys-the-shortcut-of-view-video"),
        5034 => Some("hotkeys-the-shortcut-of-view-only-1def75e6"),
        5035 => Some("hotkeys-the-shortcut-of-view-only-ed718651"),
        5109 => Some("hotkeys-the-shortcut-of-enable-disable"),
        5039 => Some("hotkeys-the-shortcut-of-open-shortcut"),
        5012 => Some("hotkeys-the-shortcut-of-fix-minor"),
        5020 => Some("hotkeys-the-shortcut-of-convert-to-edcbaea2"),
        5021 => Some("hotkeys-the-shortcut-of-convert-to-123dd3c9"),
        5022 => Some("hotkeys-the-shortcut-of-convert-to-0b1b6ce6"),
        5023 => Some("hotkeys-the-shortcut-of-convert-to-7142edba"),
        5024 => Some("hotkeys-the-shortcut-of-convert-to-5f0a0ca9"),
        5104 => Some("hotkeys-the-shortcut-of-open-blank"),
        5015 => Some("hotkeys-the-shortcut-of-open-video"),
        _ => None,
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

const SHIFTED_US_KEYS: &[(char, char)] = &[
    (':', ';'),
    ('<', ','),
    ('>', '.'),
    ('?', '/'),
    ('"', '\''),
    ('{', '['),
    ('}', ']'),
    ('|', '\\'),
    ('~', '`'),
    ('_', '-'),
    ('+', '='),
    ('!', '1'),
    ('@', '2'),
    ('#', '3'),
    ('$', '4'),
    ('%', '5'),
    ('^', '6'),
    ('&', '7'),
    ('*', '8'),
    ('(', '9'),
    (')', '0'),
];

/// GPUI reports Shift with a digit or symbol key as the shifted character without Shift. Stored
/// shortcuts name the unshifted US key with Shift (`"Shift-1"`), so this puts both back.
fn with_held_shift(ks: &Keystroke, shift_held: bool) -> Cow<'_, Keystroke> {
    let mut chars = ks.key.chars();
    let (Some(key), None) = (chars.next(), chars.next()) else {
        return Cow::Borrowed(ks);
    };
    if !shift_held || key.is_alphabetic() {
        return Cow::Borrowed(ks);
    }
    let unshifted = SHIFTED_US_KEYS
        .iter()
        .find_map(|&(shifted, base)| (shifted == key).then_some(base))
        .unwrap_or(key);
    let mut ks = ks.clone();
    ks.key = unshifted.to_string();
    ks.modifiers.shift = true;
    Cow::Owned(ks)
}

/// What a [`Keystroke`] leaves out about the key press it came from.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PressDetails {
    pub shift_held: bool,
    pub on_numpad: bool,
}

impl PressDetails {
    pub fn of(event: &KeystrokeEvent, window: &Window) -> Self {
        Self {
            shift_held: window.modifiers().shift,
            on_numpad: event.numpad,
        }
    }
}

/// The key press as stored shortcuts name it. Use it before [`capture_hotkey`] and
/// [`format_accel`]; [`Keymap::resolve_keystroke`] does it itself.
pub(crate) fn pressed_keystroke(ks: &Keystroke, details: PressDetails) -> Cow<'_, Keystroke> {
    if details.on_numpad && (ks.key == "enter" || is_navigation_key(ks)) {
        return Cow::Owned(Keystroke {
            key: format!("numpad{}", ks.key),
            ..ks.clone()
        });
    }
    with_held_shift(ks, details.shift_held)
}

/// The character a number pad key types, from its GPUI name (`"numpad5"`, `"numpad+"`).
fn numpad_character(ks: &Keystroke) -> Option<&str> {
    ks.key
        .strip_prefix("numpad")
        .filter(|character| character.len() == 1)
}

fn is_navigation_key(ks: &Keystroke) -> bool {
    matches!(
        ks.key.as_str(),
        "left"
            | "right"
            | "up"
            | "down"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "insert"
            | "delete"
    )
}

/// The key outside the number pad that a number pad key stands for.
fn main_row_keystroke(ks: &Keystroke, details: PressDetails) -> Option<Keystroke> {
    if details.on_numpad && is_navigation_key(ks) {
        return Some(ks.clone());
    }
    Some(Keystroke {
        key: numpad_character(ks)?.to_owned(),
        ..ks.clone()
    })
}

fn types_on_numpad(ks: &Keystroke) -> bool {
    let m = ks.modifiers;
    !m.control && !m.alt && !m.platform && numpad_character(ks).is_some()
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

    if let Some(character) = numpad_character(ks) {
        return no_mod
            && !allow_numpad_hotkeys
            && character.as_bytes().iter().all(u8::is_ascii_digit);
    }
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
    if (no_mod || shift_only)
        && (key == "space"
            || (key.len() == 1 && (0x20..0x7f).contains(&key.as_bytes()[0]))
            || ks
                .key_char
                .as_deref()
                .is_some_and(|s| !s.is_empty() && !s.chars().all(char::is_control)))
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

/// Marks a keymap action that runs a macro or plugin command; the rest is its command id.
const SCRIPT_ACTION: &str = "automation:";

/// The id in [`CommandRegistry`](crate::CommandRegistry) that a keymap action runs.
pub(crate) fn command_id_of(action: &str) -> &str {
    action.strip_prefix(SCRIPT_ACTION).unwrap_or(action)
}

/// Active keymap built from `qt-final` defaults overlaid with `hotkeys.toml` overrides.
#[derive(Debug, Clone, Default)]
pub struct Keymap {
    bindings: HashMap<String, [Option<String>; HOTKEY_WINDOWS]>,
    dispatch: HashMap<(HotkeyWindow, NormalizedKey), String>,
    generation: u64,
    last_press: PressDetails,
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
            let action = format!("{SCRIPT_ACTION}{}", m.id);
            let normalized = normalize_hotkey_accel(&m.shortcut);
            if normalized.is_empty() {
                self.remove_raw(window, &action);
            } else {
                self.insert_raw(window, &action, &normalized);
            }
        }
        self.rebuild_dispatch();
    }

    /// Replaces every `automation:*` binding atomically (dropping stale entries and empty-shortcut clear tombstones).
    pub fn replace_automation_hotkeys(&mut self, macros: &[AutomationHotkey]) {
        self.bindings
            .retain(|action, _| !action.starts_with(SCRIPT_ACTION));
        for m in macros {
            let normalized = normalize_hotkey_accel(&m.shortcut);
            if normalized.is_empty() {
                continue;
            }
            let window =
                HotkeyWindow::from_toml_table_name(&m.window).unwrap_or(HotkeyWindow::Global);
            let action = format!("{SCRIPT_ACTION}{}", m.id);
            self.insert_raw(window, &action, &normalized);
        }
        self.rebuild_dispatch();
    }

    /// Returns the first `(window, action)` holding `accel` across any scope, if any.
    pub fn owner_of_accel(&self, accel: &str) -> Option<(HotkeyWindow, String)> {
        let normalized = normalize_hotkey_accel(accel);
        if normalized.is_empty() {
            return None;
        }
        self.conflicts_for(&normalized).into_iter().next()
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

    /// The shortcut `ks` has in `scope` itself.
    pub fn own_shortcut(&self, scope: HotkeyWindow, ks: &Keystroke) -> Option<&str> {
        let key = NormalizedKey::from_keystroke(&pressed_keystroke(ks, self.last_press))?;
        self.dispatch.get(&(scope, key)).map(String::as_str)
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
        let typed_into_field = in_text_field && types_on_numpad(ks);
        if typed_into_field && scope != HotkeyWindow::Editor {
            return None;
        }
        let key = NormalizedKey::from_keystroke(&pressed_keystroke(ks, self.last_press))?;
        if let Some(action) = self.dispatch.get(&(scope, key)) {
            return Some(action.as_str());
        }
        if typed_into_field {
            return None;
        }
        let global = |key| self.dispatch.get(&(HotkeyWindow::Global, key));
        global(key)
            .or_else(|| {
                global(NormalizedKey::from_keystroke(&main_row_keystroke(
                    ks,
                    self.last_press,
                )?)?)
            })
            .map(String::as_str)
    }

    pub fn shortcut_for(&self, action: &str, preferred: Option<HotkeyWindow>) -> Option<&str> {
        let slots = self
            .bindings
            .get(action)
            .or_else(|| self.bindings.get(&format!("{SCRIPT_ACTION}{action}")))?;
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
        self.shortcut_for(action, preferred).map(shown_keys)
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
        let (scripts, built_ins): (Vec<_>, Vec<_>) = self
            .bindings
            .iter()
            .partition(|(action, _)| action.starts_with(SCRIPT_ACTION));
        for (action, slots) in scripts.into_iter().chain(built_ins) {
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

fn normalize_hotkey_accel(shortcut: &str) -> String {
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains('+') && !trimmed.starts_with("Num ") {
        accel_of_portable(trimmed)
    } else {
        trimmed.to_owned()
    }
}

/// Whether two shortcuts are the same keys. qt-final's files join them with `+`, the keymap with `-`.
fn same_keys(a: &str, b: &str) -> bool {
    same_chord(&normalize_hotkey_accel(a), &normalize_hotkey_accel(b))
}

/// Event emitted by [`KeymapEntity`] whenever live bindings, overrides, or script shortcuts change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeymapChanged {
    pub generation: u64,
}

/// Reactive GPUI [`Entity`] owning the live [`Keymap`], canonical [`HotkeyMap`], and [`ScriptShortcutRegistry`].
pub struct KeymapEntity {
    keymap: Keymap,
    hotkey_map: HotkeyMap,
    scripts: ScriptShortcutRegistry,
    saved_automation: Vec<AutomationHotkey>,
    generation: u64,
    settings: Option<Entity<SettingsEntity>>,
    _settings_sub: Option<Subscription>,
}

impl EventEmitter<KeymapChanged> for KeymapEntity {}

impl Default for KeymapEntity {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl KeymapEntity {
    pub fn with_defaults() -> Self {
        let hotkey_map = default_hotkeys();
        let keymap = Keymap::with_defaults();
        Self {
            keymap,
            hotkey_map,
            scripts: ScriptShortcutRegistry::new(),
            saved_automation: Vec::new(),
            generation: 1,
            settings: None,
            _settings_sub: None,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    /// The key press being handled, as stored shortcuts name it. Use it before [`capture_hotkey`].
    pub fn pressed<'a>(&self, ks: &'a Keystroke) -> Cow<'a, Keystroke> {
        pressed_keystroke(ks, self.keymap.last_press)
    }

    pub(crate) fn set_last_press(&mut self, details: PressDetails) {
        self.keymap.last_press = details;
    }

    pub fn hotkey_map(&self) -> &HotkeyMap {
        &self.hotkey_map
    }

    pub fn script_registry(&self) -> &ScriptShortcutRegistry {
        &self.scripts
    }

    pub fn resolve_keystroke(
        &self,
        scope: HotkeyWindow,
        ks: &Keystroke,
        in_text_field: bool,
        allow_numpad_hotkeys: bool,
    ) -> Option<&str> {
        self.keymap
            .resolve_keystroke(scope, ks, in_text_field, allow_numpad_hotkeys)
    }

    pub fn shortcut_for(&self, action: &str, preferred: Option<HotkeyWindow>) -> Option<&str> {
        self.keymap.shortcut_for(action, preferred)
    }

    pub fn display_shortcut_for(
        &self,
        action: &str,
        preferred: Option<HotkeyWindow>,
    ) -> Option<String> {
        self.keymap.display_shortcut_for(action, preferred)
    }

    /// Formats a control tooltip with its live shortcut (if any) and the Shift+click gesture hint.
    pub fn tooltip_with_gesture(
        &self,
        base_text: &str,
        action: &str,
        preferred: Option<HotkeyWindow>,
        i18n: &I18n,
    ) -> String {
        let hint = i18n.get("hotkeys-shift-click-to-set-a");
        match self.display_shortcut_for(action, preferred) {
            Some(key) if !key.is_empty() => format!("{base_text} ({key})\n{hint}"),
            _ => format!("{base_text}\n{hint}"),
        }
    }

    /// Syncs built-in overrides and macro/plugin shortcuts from `settings` and notifies listeners.
    pub fn sync_from_settings(
        &mut self,
        settings: &Entity<SettingsEntity>,
        cx: &mut Context<Self>,
    ) {
        let (overrides, automation) = {
            let s = settings.read(cx);
            (s.hotkey_overrides(), s.automation_hotkeys())
        };
        self.saved_automation = automation.clone();
        self.hotkey_map = build_hotkey_map(&overrides);
        let saved: Vec<SavedScriptBinding> = automation
            .iter()
            .map(|entry| SavedScriptBinding {
                id: entry.id.clone(),
                window: HotkeyWindow::from_toml_table_name(&entry.window)
                    .unwrap_or(HotkeyWindow::Global),
                shortcut: entry.shortcut.clone(),
            })
            .collect();
        self.scripts.load_saved(&saved);
        self.scripts.resolve(&self.hotkey_map);
        self.rebuild_live_keymap(&overrides);
        self.emit_changed(cx);
    }

    /// Syncs immediately from `settings` and subscribes to live [`SettingsChanged`] updates.
    pub fn bind_settings(&mut self, settings: &Entity<SettingsEntity>, cx: &mut Context<Self>) {
        self.settings = Some(settings.clone());
        self.sync_from_settings(settings, cx);
        let settings_clone = settings.clone();
        self._settings_sub = Some(cx.subscribe(
            settings,
            move |this, _, event: &SettingsChanged, cx| {
                if event.full_reload
                    || event.changed_ids.is_empty()
                    || event
                        .changed_ids
                        .contains(&ids::SHORTCUTS_AUTOMATION_MACROS)
                {
                    this.sync_from_settings(&settings_clone, cx);
                }
            },
        ));
    }

    pub fn register_plugin_command(
        &mut self,
        cmd: RegisteredPluginCommand,
        cx: &mut Context<Self>,
    ) {
        self.scripts.register_plugin_command(cmd);
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.emit_changed(cx);
    }

    pub fn unregister_plugin_commands(&mut self, plugin_prefix: &str, cx: &mut Context<Self>) {
        self.scripts.unregister_plugin_commands(plugin_prefix);
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.emit_changed(cx);
    }

    pub fn register_macro(&mut self, cmd: RegisteredMacroCommand, cx: &mut Context<Self>) {
        self.scripts.register_macro(cmd);
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.emit_changed(cx);
    }

    /// Replaces the loaded macros that can hold a shortcut, and those whose saved shortcut can't
    /// be used.
    pub fn set_macros(
        &mut self,
        macros: impl IntoIterator<Item = RegisteredMacroCommand>,
        unusable: BTreeMap<String, UnusableMacro>,
        cx: &mut Context<Self>,
    ) {
        if self.scripts.set_macros(macros, unusable) {
            self.scripts.resolve(&self.hotkey_map);
            self.sync_script_bindings_into_keymap();
            self.emit_changed(cx);
        }
    }

    /// The saved shortcut of a macro or plugin command, whether or not its script is loaded.
    pub fn saved_script_binding(&self, id: &str) -> Option<&AutomationHotkey> {
        self.saved_automation.iter().find(|saved| saved.id == id)
    }

    pub fn saved_script_bindings(&self) -> &[AutomationHotkey] {
        &self.saved_automation
    }

    /// The names of what `accel` runs besides the script command `except`, with the hotkey window
    /// of those that work only there.
    pub fn holders_of(&self, accel: &str, except: &str, i18n: &I18n) -> Vec<String> {
        self.keymap
            .conflicts_for(accel)
            .into_iter()
            .filter(|(_, action)| action.strip_prefix(SCRIPT_ACTION) != Some(except))
            .map(|(window, action)| {
                let name = self.holder_name(&action, i18n);
                if window == HotkeyWindow::Global {
                    return name;
                }
                format!("{name} ({})", i18n.get(hotkey_window_short_ftl_id(window)))
            })
            .collect()
    }

    /// The built-in command that takes `accel` everywhere, before any macro.
    pub fn built_in_holder(&self, accel: &str, i18n: &I18n) -> Option<String> {
        let holders = self.keymap.conflicts_for(accel).into_iter();
        holders
            .filter(|(window, _)| *window == HotkeyWindow::Global)
            .find(|(_, action)| !action.starts_with(SCRIPT_ACTION))
            .map(|(_, action)| self.holder_name(&action, i18n))
    }

    fn holder_name(&self, action: &str, i18n: &I18n) -> String {
        if let Some(id) = action.strip_prefix(SCRIPT_ACTION) {
            let saved = || {
                self.saved_script_binding(id)
                    .map(|saved| saved.name.as_str())
                    .filter(|name| !name.is_empty())
            };
            return self
                .scripts
                .title_of(id)
                .or_else(saved)
                .unwrap_or(id)
                .to_owned();
        }
        let id = hotkey_id_of(action);
        id.and_then(|id| hotkey_label(id, i18n))
            .map_or_else(|| action.to_owned(), Cow::into_owned)
    }

    /// Takes `accel` from the commands that have it: those that work everywhere if there are any,
    /// else those of every hotkey window.
    pub fn take_keys(&mut self, accel: &str, cx: &mut Context<Self>) {
        let mut holders = self.keymap.conflicts_for(accel);
        if holders.iter().any(|(w, _)| *w == HotkeyWindow::Global) {
            holders.retain(|(w, _)| *w == HotkeyWindow::Global);
        }
        let mut built_ins = self.hotkey_map.clone();
        for (window, action) in holders {
            if let Some(id) = action.strip_prefix(SCRIPT_ACTION) {
                self.scripts.clear_keys(id);
            } else if let Some(id) = hotkey_id_of(&action)
                && let Some(hotkey) = built_ins.get_mut(&HotkeyKey { id, window })
            {
                hotkey.accel.clear();
            }
        }
        self.persist_scripts(cx);
        self.apply_hotkey_map(built_ins, cx);
    }

    pub fn unregister_macro(&mut self, id: &str, cx: &mut Context<Self>) {
        self.scripts.unregister_macro(id);
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.emit_changed(cx);
    }

    /// Sets a user binding for a macro or plugin command. A macro whose script changed stays held
    /// back when its keys stay the same.
    pub fn set_script_binding(
        &mut self,
        id: &str,
        window: HotkeyWindow,
        shortcut: &str,
        cx: &mut Context<Self>,
    ) {
        let saved = self.saved_script_binding(id);
        let unchanged = saved.is_some_and(|saved| same_keys(&saved.shortcut, shortcut));
        self.save_script_binding(id, window, shortcut, !unchanged, cx);
    }

    /// Sets a shortcut the user just recorded for a macro, which accepts its script as it is now.
    pub fn record_macro_shortcut(&mut self, id: &str, shortcut: &str, cx: &mut Context<Self>) {
        self.save_script_binding(id, HotkeyWindow::Global, shortcut, true, cx);
    }

    fn save_script_binding(
        &mut self,
        id: &str,
        window: HotkeyWindow,
        shortcut: &str,
        accept_script: bool,
        cx: &mut Context<Self>,
    ) {
        self.scripts.set_keys(id, window, shortcut);
        if accept_script && let Some(command) = self.scripts.macro_command(id) {
            let binding = AutomationHotkey {
                id: id.to_owned(),
                shortcut: shortcut.to_owned(),
                window: window.toml_table_name().to_owned(),
                name: command.title.clone(),
                script_sha256: command.script_sha256.clone(),
            };
            self.saved_automation.retain(|saved| saved.id != id);
            self.saved_automation.push(binding);
        }
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.persist_scripts(cx);
        self.emit_changed(cx);
    }

    /// Adds and saves the free script shortcuts of a legacy `Hotkeys.txt`.
    pub fn import_legacy_script_shortcuts(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> LegacyScriptImport {
        let done = self.scripts.import_legacy(text);
        if done.added > 0 {
            self.scripts.resolve(&self.hotkey_map);
            self.sync_script_bindings_into_keymap();
            self.persist_scripts(cx);
            self.emit_changed(cx);
        }
        done
    }

    /// Explicitly clears a macro or plugin shortcut (storing a clear tombstone for plugin defaults).
    pub fn clear_script_binding(&mut self, id: &str, cx: &mut Context<Self>) {
        self.scripts.clear_keys(id);
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.persist_scripts(cx);
        self.emit_changed(cx);
    }

    /// Checks whether mapping `command_id` to `accel` in `window` via Shift+click would conflict.
    pub fn map_gesture_conflict(
        &self,
        command_id: i32,
        accel: &str,
        window: HotkeyWindow,
    ) -> Option<HotkeyConflict> {
        let normalized = normalize_hotkey_accel(accel);
        map_hotkey_now_conflict(&self.hotkey_map, command_id, &normalized, window)
    }

    /// Applies a Shift+click shortcut mapping with conflict resolution (`answer`), updating live dispatch and settings.
    pub fn map_gesture(
        &mut self,
        command_id: i32,
        accel: &str,
        window: HotkeyWindow,
        answer: HotkeyAnswer,
        cx: &mut Context<Self>,
    ) -> HotkeyNowResult {
        let normalized = normalize_hotkey_accel(accel);
        let name = hotkey_name(command_id)
            .or_else(|| hotkey_symbol(command_id))
            .unwrap_or_default();
        let before = self.hotkey_map.clone();
        let result = map_hotkey_now(
            &mut self.hotkey_map,
            command_id,
            name,
            &normalized,
            window,
            answer,
        );
        if !result.changed {
            return result;
        }
        self.scripts.resolve(&self.hotkey_map);
        self.rebuild_keymap_from_hotkey_map();

        if let Some(settings) = self.settings.clone() {
            let mut touched: BTreeSet<HotkeyKey> = BTreeSet::new();
            touched.extend(before.keys().copied());
            touched.extend(self.hotkey_map.keys().copied());
            let mut changes = Vec::new();
            for key in touched {
                let prev = before.get(&key).map(|h| h.accel.as_str()).unwrap_or("");
                let next = self
                    .hotkey_map
                    .get(&key)
                    .map(|h| h.accel.as_str())
                    .unwrap_or("");
                if prev == next {
                    continue;
                }
                let action = hotkey_symbol(key.id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| key.id.to_string());
                let def = default_hotkey(key);
                let override_value = if next == def {
                    None
                } else {
                    Some(next.to_owned())
                };
                changes.push((
                    key.window.toml_table_name().to_owned(),
                    action,
                    override_value,
                ));
            }
            if !changes.is_empty() {
                settings.update(cx, |s, cx| {
                    let _ = s.apply_hotkey_overrides(&changes, cx);
                });
            }
        }

        self.emit_changed(cx);
        result
    }

    fn rebuild_live_keymap(&mut self, overrides: &[HotkeyOverride]) {
        let mut map = Keymap::with_defaults();
        map.apply_overrides(overrides);
        self.keymap = map;
        self.sync_script_bindings_into_keymap();
    }

    fn rebuild_keymap_from_hotkey_map(&mut self) {
        let mut map = Keymap::default();
        for (key, hotkey) in &self.hotkey_map {
            if is_retired_hotkey(key.id)
                || hotkey.accel.is_empty()
                || invalid_hotkey_key(&hotkey.accel).is_some()
            {
                continue;
            }
            let action = hotkey_symbol(key.id)
                .map(str::to_owned)
                .unwrap_or_else(|| key.id.to_string());
            map.insert_raw(key.window, &action, &hotkey.accel);
        }
        map.rebuild_dispatch();
        self.keymap = map;
        self.sync_script_bindings_into_keymap();
    }

    fn sync_script_bindings_into_keymap(&mut self) {
        let mut merged: Vec<AutomationHotkey> = Vec::new();
        let mut seen = BTreeSet::new();
        for (id, (window, accel)) in self.scripts.active_bindings() {
            seen.insert(id.clone());
            merged.push(AutomationHotkey {
                id: id.clone(),
                shortcut: accel.clone(),
                window: window.toml_table_name().to_owned(),
                name: String::new(),
                script_sha256: String::new(),
            });
        }
        for saved in &self.saved_automation {
            let window =
                HotkeyWindow::from_toml_table_name(&saved.window).unwrap_or(HotkeyWindow::Global);
            let mut active = self.scripts.active_bindings().values();
            let taken = active.any(|(w, accel)| *w == window && same_keys(accel, &saved.shortcut));
            if !taken && !seen.contains(&saved.id) && !saved.shortcut.trim().is_empty() {
                merged.push(saved.clone());
            }
        }
        self.keymap.replace_automation_hotkeys(&merged);
    }

    fn persist_scripts(&mut self, cx: &mut Context<Self>) {
        let prev_meta: HashMap<String, (String, String)> = self
            .saved_automation
            .iter()
            .map(|entry| {
                (
                    entry.id.clone(),
                    (entry.name.clone(), entry.script_sha256.clone()),
                )
            })
            .collect();
        let updated: Vec<AutomationHotkey> = self
            .scripts
            .saved_bindings()
            .into_iter()
            .map(|saved| {
                let (name, script_sha256) = prev_meta.get(&saved.id).cloned().unwrap_or_default();
                AutomationHotkey {
                    id: saved.id,
                    shortcut: saved.shortcut,
                    window: saved.window.toml_table_name().to_owned(),
                    name,
                    script_sha256,
                }
            })
            .collect();
        self.saved_automation = updated.clone();
        if let Some(settings) = self.settings.clone() {
            settings.update(cx, |s, cx| {
                let _ = s.set_automation_hotkeys(&updated, cx);
            });
        }
    }

    fn emit_changed(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        cx.emit(KeymapChanged {
            generation: self.generation,
        });
        cx.notify();
    }

    /// Returns the stored accelerator string for `(symbol, window)` in the canonical [`HotkeyMap`] (even if invalid).
    pub fn accel_of(&self, symbol: &str, window: HotkeyWindow) -> Option<&str> {
        let id = hotkey_id_of(symbol)?;
        self.hotkey_map
            .get(&HotkeyKey { id, window })
            .map(|h| h.accel.as_str())
    }

    /// Replaces the canonical [`HotkeyMap`] from an editing session (for example Settings › Shortcuts) and persists diffs.
    pub fn apply_hotkey_map(&mut self, next_map: HotkeyMap, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.hotkey_map, next_map);
        self.scripts.resolve(&self.hotkey_map);
        self.rebuild_keymap_from_hotkey_map();
        self.persist_hotkey_map_diff(&before, cx);
        self.emit_changed(cx);
    }

    /// Restores all built-in shortcuts to defaults and clears all saved macro/plugin shortcuts immediately.
    pub fn reset_all_to_defaults(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.hotkey_map, default_hotkeys());
        self.scripts.load_saved(&[]);
        self.scripts.resolve(&self.hotkey_map);
        self.saved_automation.clear();
        self.rebuild_keymap_from_hotkey_map();
        if let Some(settings) = self.settings.clone() {
            let mut touched: BTreeSet<HotkeyKey> = BTreeSet::new();
            touched.extend(before.keys().copied());
            touched.extend(self.hotkey_map.keys().copied());
            let mut changes = Vec::new();
            for key in touched {
                let action = hotkey_symbol(key.id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| key.id.to_string());
                changes.push((key.window.toml_table_name().to_owned(), action, None));
            }
            let existing_overrides = settings.read(cx).hotkey_overrides();
            for ov in existing_overrides {
                changes.push((ov.window, ov.action, None));
            }
            settings.update(cx, |s, cx| {
                let _ = s.apply_hotkey_overrides(&changes, cx);
                let _ = s.set_automation_hotkeys(&[], cx);
                s.reset(ids::SHORTCUTS_HOTKEYS, cx);
                s.reset(ids::SHORTCUTS_AUDIO_HOTKEYS, cx);
            });
        }
        self.emit_changed(cx);
    }

    /// Removes the stored shortcuts of retired commands, and returns each command's id with its shortcut.
    pub fn drop_retired_shortcuts(&self, cx: &mut Context<Self>) -> Vec<(i32, String)> {
        let Some(settings) = self.settings.clone() else {
            return Vec::new();
        };
        let mut dropped = Vec::new();
        let mut changes = Vec::new();
        for ov in settings.read(cx).hotkey_overrides() {
            let id = ov.action.parse().ok().or_else(|| hotkey_id_of(&ov.action));
            if let Some(id) = id.filter(|&id| is_retired_hotkey(id)) {
                dropped.push((id, ov.shortcut));
                changes.push((ov.window, ov.action, None));
            }
        }
        settings.update(cx, |s, cx| s.apply_hotkey_overrides(&changes, cx));
        dropped
    }

    /// Resolves a non-global window-scoped keystroke following `qt-final` cross-window routing rules.
    pub fn action_for_window(
        &self,
        window: HotkeyWindow,
        ks: &Keystroke,
        allow_numpad_hotkeys: bool,
        installed_tag_buttons: usize,
    ) -> Option<String> {
        if window == HotkeyWindow::Editor && text_field_owns_key(ks, allow_numpad_hotkeys) {
            return None;
        }
        let pressed = format_accel(&pressed_keystroke(ks, self.keymap.last_press))?;
        let routed = |k: HotkeyKey| -> Option<HotkeyWindow> {
            let id = k.id;
            if k.window != HotkeyWindow::Audio {
                if (VIDEO_PLAY_PAUSE_ID..EDITOR_FIRST_ID).contains(&id)
                    && k.window != HotkeyWindow::Video
                {
                    return Some(if k.window == HotkeyWindow::Grid {
                        HotkeyWindow::Grid
                    } else {
                        HotkeyWindow::Editor
                    });
                }
                if (EDITOR_FIRST_ID..4000).contains(&id) && k.window != HotkeyWindow::Editor {
                    return Some(if k.window == HotkeyWindow::Grid {
                        HotkeyWindow::Grid
                    } else {
                        HotkeyWindow::Video
                    });
                }
                if (4000..GLOBAL_FIRST_ID).contains(&id) && k.window != HotkeyWindow::Grid {
                    return if k.window == HotkeyWindow::Video {
                        Some(HotkeyWindow::Video)
                    } else {
                        None
                    };
                }
            }
            Some(k.window)
        };

        for (&k, hotkey) in &self.hotkey_map {
            if hotkey.accel.is_empty()
                || k.window == HotkeyWindow::Global
                || invalid_hotkey_key(&hotkey.accel).is_some()
            {
                continue;
            }
            let Some(mut table) = routed(k) else {
                continue;
            };
            let mut also_grid = k.window == HotkeyWindow::Video
                && (VIDEO_PLAY_PAUSE_ID..=VIDEO_5_SECONDS_BACKWARD_ID).contains(&k.id);
            if k.window == HotkeyWindow::Audio {
                table = HotkeyWindow::Audio;
                also_grid = !(AUDIO_COMMIT_ID..=AUDIO_NEXT_ID).contains(&k.id);
            } else if k.window == HotkeyWindow::Grid
                && (AUDIO_COMMIT_ID..=AUDIO_NEXT_ID).contains(&k.id)
            {
                continue;
            }
            if table != window && !(also_grid && window == HotkeyWindow::Grid) {
                continue;
            }
            if table == HotkeyWindow::Editor
                && k.window == HotkeyWindow::Editor
                && k.id >= EDITOR_TAG_BUTTON_1_ID + installed_tag_buttons as i32
                && k.id <= EDITOR_TAG_BUTTON_20_ID
            {
                continue;
            }
            if same_chord(&hotkey.accel, &pressed) {
                // MUST KILL: ids under AUDIO_COMMIT (the _ALT ones) run as id + 10.
                let canonical_id = if k.id < AUDIO_COMMIT_ID {
                    k.id + 10
                } else {
                    k.id
                };
                return hotkey_symbol(canonical_id).map(str::to_owned);
            }
        }
        None
    }

    fn persist_hotkey_map_diff(&self, before: &HotkeyMap, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let mut touched: BTreeSet<HotkeyKey> = BTreeSet::new();
        touched.extend(before.keys().copied());
        touched.extend(self.hotkey_map.keys().copied());
        let mut changes = Vec::new();
        for key in touched {
            let prev = before.get(&key).map(|h| h.accel.as_str()).unwrap_or("");
            let next = self
                .hotkey_map
                .get(&key)
                .map(|h| h.accel.as_str())
                .unwrap_or("");
            if prev == next {
                continue;
            }
            let action = hotkey_symbol(key.id)
                .map(str::to_owned)
                .unwrap_or_else(|| key.id.to_string());
            let def = default_hotkey(key);
            let override_value = if next == def {
                None
            } else {
                Some(next.to_owned())
            };
            changes.push((
                key.window.toml_table_name().to_owned(),
                action,
                override_value,
            ));
        }
        if !changes.is_empty() {
            settings.update(cx, |s, cx| {
                let _ = s.apply_hotkey_overrides(&changes, cx);
            });
        }
    }
}

/// Routes panel shortcuts to whichever panel currently lies under the pointer, falling back to the focused panel.
#[derive(Debug, Clone, Default)]
pub struct HoveredPanelKeyRouter {
    focused_panel: HotkeyWindow,
    panel_bounds: HashMap<HotkeyWindow, Bounds<Pixels>>,
    pointer: Option<Point<Pixels>>,
}

impl HoveredPanelKeyRouter {
    pub fn new(focused_panel: HotkeyWindow) -> Self {
        Self {
            focused_panel,
            panel_bounds: HashMap::new(),
            pointer: None,
        }
    }

    pub fn focused_panel(&self) -> HotkeyWindow {
        self.focused_panel
    }

    pub fn set_focused_panel(&mut self, panel: HotkeyWindow) {
        self.focused_panel = panel;
    }

    pub fn set_panel_bounds(&mut self, panel: HotkeyWindow, bounds: Bounds<Pixels>) {
        self.panel_bounds.insert(panel, bounds);
    }

    pub fn remove_panel_bounds(&mut self, panel: HotkeyWindow) {
        self.panel_bounds.remove(&panel);
    }

    pub fn set_pointer(&mut self, pointer: Option<Point<Pixels>>) {
        self.pointer = pointer;
    }

    /// Returns the panel whose live bounds currently contain the pointer, clearing stale hover automatically.
    pub fn hovered_panel(&self) -> Option<HotkeyWindow> {
        let pt = self.pointer?;
        for window in HotkeyWindow::ALL {
            if let Some(bounds) = self.panel_bounds.get(&window)
                && pt.x >= bounds.origin.x
                && pt.x < bounds.origin.x + bounds.size.width
                && pt.y >= bounds.origin.y
                && pt.y < bounds.origin.y + bounds.size.height
            {
                return Some(window);
            }
        }
        None
    }

    /// Resolves `ks` in the hovered panel (if any) or the focused panel, falling back to [`HotkeyWindow::Global`].
    pub fn resolve_keystroke(
        &self,
        keymap: &KeymapEntity,
        ks: &Keystroke,
        in_text_field: bool,
        allow_numpad_hotkeys: bool,
        installed_tag_buttons: usize,
    ) -> Option<(HotkeyWindow, String)> {
        let target = self.hovered_panel().unwrap_or(self.focused_panel);
        if let Some(symbol) =
            keymap.action_for_window(target, ks, allow_numpad_hotkeys, installed_tag_buttons)
        {
            return Some((target, symbol));
        }
        if target != HotkeyWindow::Global
            && let Some(symbol) = keymap.keymap().resolve_keystroke(
                HotkeyWindow::Global,
                ks,
                in_text_field,
                allow_numpad_hotkeys,
            )
        {
            return Some((HotkeyWindow::Global, symbol.to_owned()));
        }
        None
    }
}

/// Opens the shortcut capture window for a Shift+click on a button or menu item, starting in the
/// command's own window. Returns `false` when the symbol is unknown.
pub fn open_shortcut_gesture(command_symbol: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(command_id) = hotkey_id_of(command_symbol) else {
        return false;
    };
    open_hotkey_capture(command_id, hotkey_window_of(command_id), true, window, cx)
}

/// Shift+click (primary) or Ctrl+click (`second`: the paired hotkey `id - 10`) on a panel button, as qt-final's
/// `hotkeyGesture` with a mapped command: opens shortcut capture for that hotkey in `hotkey_window`.
/// Returns `false` when the symbol, or its second hotkey, is unknown.
pub fn open_button_shortcut_gesture(
    command_symbol: &str,
    hotkey_window: HotkeyWindow,
    second: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(id) = hotkey_id_of(command_symbol) else {
        return false;
    };
    let id = if second { id - 10 } else { id };
    if hotkey_name(id).is_none() {
        return false;
    }
    open_hotkey_capture(id, hotkey_window, false, window, cx)
}

fn open_hotkey_capture(
    command_id: i32,
    default_window: HotkeyWindow,
    offer_windows: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(capture) = cx.try_global::<HotkeyCaptureHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    capture.update(cx, |popup, cx| {
        popup.capture_for_command(
            command_id,
            default_window,
            offer_windows,
            Box::new(move |accel, chosen_window, popup, cx| {
                let conflict =
                    keymap
                        .read(cx)
                        .map_gesture_conflict(command_id, &accel, chosen_window);
                if let Some(conflict) = conflict {
                    let keymap_answer = keymap.clone();
                    let accel_answer = accel.clone();
                    popup.ask(
                        HotkeyCaptureConflict::from(&conflict),
                        Box::new(move |answer, cx| {
                            keymap_answer.update(cx, |km, cx| {
                                km.map_gesture(
                                    command_id,
                                    &accel_answer,
                                    chosen_window,
                                    answer,
                                    cx,
                                );
                            });
                        }),
                        cx,
                    );
                } else {
                    keymap.update(cx, |km, cx| {
                        km.map_gesture(command_id, &accel, chosen_window, HotkeyAnswer::Cancel, cx);
                    });
                }
            }),
            window,
            cx,
        );
    });
    true
}

fn build_hotkey_map(overrides: &[HotkeyOverride]) -> HotkeyMap {
    let mut map = default_hotkeys();
    for ov in overrides {
        let Some(window) = HotkeyWindow::from_toml_table_name(&ov.window) else {
            continue;
        };
        let Some(id) = ov
            .action
            .parse::<i32>()
            .ok()
            .or_else(|| hotkey_id_of(&ov.action))
        else {
            continue;
        };
        if is_retired_hotkey(id) {
            continue;
        }
        let key = HotkeyKey { id, window };
        let normalized = normalize_hotkey_accel(&ov.shortcut);
        if normalized.is_empty() {
            map.remove(&key);
        } else {
            let name = hotkey_name(id)
                .map(str::to_owned)
                .unwrap_or_else(|| ov.action.clone());
            map.insert(
                key,
                Hotkey {
                    name,
                    accel: normalized,
                },
            );
        }
    }
    map
}

/// Removes stored shortcuts of retired commands, and tells the application Log what to use instead
/// and which shortcuts can't be pressed.
pub fn check_stored_shortcuts(cx: &mut App) {
    let keymap = cx.global::<KeymapHandle>().0.clone();
    let retired = keymap.update(cx, |keymap, cx| keymap.drop_retired_shortcuts(cx));
    let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
    let text = |message: &str, shortcut: String| {
        let mut args = FluentArgs::new();
        args.set("arg1", shortcut);
        i18n.format(message, &args)
    };
    let title = i18n.get("options-shortcuts").into_owned();
    let retired = retired
        .into_iter()
        .filter(|(_, shortcut)| !shortcut.is_empty())
        .filter_map(|(id, shortcut)| Some((retired_hotkey_notice_ftl(id)?, shortcut)))
        .map(|(message, shortcut)| (LogSeverity::Info, text(message, shortcut)));
    let invalid = keymap
        .read(cx)
        .hotkey_map
        .values()
        .filter_map(|hotkey| invalid_hotkey_key(&hotkey.accel))
        .map(|key| {
            (
                LogSeverity::Warning,
                text("hotkeys-shortcut-is-invalid", key),
            )
        });
    let notices: Vec<_> = retired.chain(invalid).collect();
    for (severity, text) in notices {
        notice(cx, severity, title.clone(), text);
    }
}

/// Global handle holding the shared reactive [`KeymapEntity`].
#[derive(Clone)]
pub struct KeymapHandle(pub Entity<KeymapEntity>);

impl Global for KeymapHandle {}
