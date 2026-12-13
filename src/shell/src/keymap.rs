use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use gpui::{Context, Entity, EventEmitter, Global, Keystroke, Modifiers, Subscription};
use hikari_hotkeys::{
    Hotkey, HotkeyAnswer, HotkeyConflict, HotkeyMap, HotkeyNowResult, RegisteredMacroCommand,
    RegisteredPluginCommand, SavedScriptBinding, ScriptShortcutRegistry, default_hotkey,
    default_hotkeys, map_hotkey_now, map_hotkey_now_conflict,
};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, HotkeyOverride, ids};

use crate::adapters::{SettingsChanged, SettingsEntity};

pub use hikari_hotkeys::{
    AUDIO_DEFAULTS, AUDIO_ORDER, CaptureRefusal, CommandsByKind, CustomShortcutKind,
    EDITOR_FIRST_ID, EDITOR_ORDER, EDITOR_TAG_BUTTON_1_ID, EDITOR_TAG_BUTTON_20_ID,
    FIRST_SCRIPT_HOTKEY_ID, GLOBAL_CLOSE_WINDOW_ID, GLOBAL_FIRST_ID, GLOBAL_ORDER, GRID_FIRST_ID,
    GRID_ORDER, HOTKEY_ACTIONS, HOTKEY_FTL_IDS, HOTKEY_NAMES, HOTKEY_SYMBOLS_BY_ID, HOTKEY_WINDOWS,
    HotkeyActionDef, HotkeyBinding, HotkeyCapture, HotkeyDefaultDef, HotkeyKey, HotkeyWindow,
    LegacyMacroBinding, MAIN_DEFAULTS, NODE_GRAPH_FIRST_ID, NODE_GRAPH_LAST_ID, NODE_GRAPH_ORDER,
    ScriptCommandEntry, VIDEO_ORDER, VIDEO_PLAY_PAUSE_ID, accel_of_portable, alias_of_legacy_name,
    audio_default_hotkeys, display_shortcut, hotkey_actions, hotkey_ftl_id, hotkey_id_of,
    hotkey_name, hotkey_symbol, hotkey_window_of, is_ai_command, is_ai_command_id,
    is_retired_hotkey, legacy_name_of, main_default_hotkeys, parse_legacy_script_hotkeys,
    portable_keys,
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
            .retain(|action, _| !action.starts_with("automation:"));
        for m in macros {
            let normalized = normalize_hotkey_accel(&m.shortcut);
            if normalized.is_empty() {
                continue;
            }
            let window =
                HotkeyWindow::from_toml_table_name(&m.window).unwrap_or(HotkeyWindow::Global);
            let action = format!("automation:{}", m.id);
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

    pub fn unregister_macro(&mut self, id: &str, cx: &mut Context<Self>) {
        self.scripts.unregister_macro(id);
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.emit_changed(cx);
    }

    /// Assigns an explicit shortcut to a macro or plugin command and persists it if bound to settings.
    pub fn set_script_binding(
        &mut self,
        id: &str,
        window: HotkeyWindow,
        shortcut: &str,
        cx: &mut Context<Self>,
    ) {
        self.scripts.set_keys(id, window, shortcut);
        self.scripts.resolve(&self.hotkey_map);
        self.sync_script_bindings_into_keymap();
        self.persist_scripts(cx);
        self.emit_changed(cx);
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
            if is_retired_hotkey(key.id) || hotkey.accel.is_empty() {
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
            if !seen.contains(&saved.id) && !saved.shortcut.trim().is_empty() {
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

/// Global handle holding the shared reactive [`KeymapEntity`].
#[derive(Clone)]
pub struct KeymapHandle(pub Entity<KeymapEntity>);

impl Global for KeymapHandle {}
