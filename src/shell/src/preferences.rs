use gpui::Global;
use hikari_settings::{WindowId, ids};

use crate::adapters::SettingsEntity;

/// Default tab name length when `program.tabTextMaxChars` is unset or `<= 19`.
pub const DEFAULT_TAB_TEXT_MAX_CHARS: usize = 40;
const MIN_EXPLICIT_TAB_TEXT_MAX_CHARS: i64 = 20;

/// Resolves `program.tabTextMaxChars` using `qt-final`'s threshold (`> 19`, otherwise `40`).
pub fn effective_tab_text_max_chars(raw: i64) -> usize {
    if raw >= MIN_EXPLICIT_TAB_TEXT_MAX_CHARS {
        raw as usize
    } else {
        DEFAULT_TAB_TEXT_MAX_CHARS
    }
}

/// Reactive shell-wide preferences kept synchronized with [`SettingsEntity`] (`#1698`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellPreferences {
    pub allow_numpad_hotkeys: bool,
    pub title_bar: String,
    pub toasts_enabled: bool,
}

impl Default for ShellPreferences {
    fn default() -> Self {
        Self {
            allow_numpad_hotkeys: false,
            title_bar: String::from("auto"),
            toasts_enabled: true,
        }
    }
}

impl Global for ShellPreferences {}

impl ShellPreferences {
    /// Reads the live shell-wide settings from `settings`; returns whether any field changed.
    pub fn sync_from_settings(&mut self, settings: &SettingsEntity, window: WindowId) -> bool {
        let allow_numpad_hotkeys = settings.boolean(ids::EDITOR_ALLOW_NUMPAD_HOTKEYS, window);
        let raw_title_bar = settings.text(ids::APPEARANCE_TITLE_BAR, window);
        let title_bar = match raw_title_bar.as_str() {
            "system" => String::from("system"),
            "custom" => String::from("custom"),
            _ => String::from("auto"),
        };
        let toasts_enabled = settings.boolean(ids::NOTICES_TOASTS, window);

        let changed = self.allow_numpad_hotkeys != allow_numpad_hotkeys
            || self.title_bar != title_bar
            || self.toasts_enabled != toasts_enabled;

        if changed {
            self.allow_numpad_hotkeys = allow_numpad_hotkeys;
            self.title_bar = title_bar;
            self.toasts_enabled = toasts_enabled;
        }
        changed
    }
}
