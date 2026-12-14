use std::collections::BTreeSet;

use gpui::Global;
use hikari_settings::{WindowId, ids};

use crate::adapters::SettingsEntity;
use crate::window_frame::{Desktop, uses_system_title_bar};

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
    pub ai_side_bar: String,
    pub fit_panel_to_video: bool,
    pub fill_last_answers: bool,
    pub hidden_questions: BTreeSet<String>,
    pub hidden_status_items: BTreeSet<String>,
    pub tab_text_max_chars: usize,
    pub toasts_enabled: bool,
    pub generation: u64,
}

impl Default for ShellPreferences {
    fn default() -> Self {
        Self {
            allow_numpad_hotkeys: false,
            title_bar: String::from("custom"),
            ai_side_bar: String::from("right"),
            fit_panel_to_video: false,
            fill_last_answers: true,
            hidden_questions: BTreeSet::new(),
            hidden_status_items: BTreeSet::new(),
            tab_text_max_chars: DEFAULT_TAB_TEXT_MAX_CHARS,
            toasts_enabled: true,
            generation: 0,
        }
    }
}

impl Global for ShellPreferences {}

impl ShellPreferences {
    pub fn is_question_hidden(&self, id: &str) -> bool {
        self.hidden_questions.contains(id)
    }

    pub fn is_status_item_hidden(&self, id: &str) -> bool {
        self.hidden_status_items.contains(id)
    }

    pub fn uses_system_title_bar(&self) -> bool {
        self.title_bar == "system"
    }

    pub fn uses_system_title_bar_for(&self, desktop: Desktop) -> bool {
        uses_system_title_bar(&self.title_bar, desktop)
    }

    pub fn ai_side_bar_on_left(&self) -> bool {
        self.ai_side_bar == "left"
    }

    /// Reads the live shell-wide settings from `settings` and bumps `generation` when any field changed.
    pub fn sync_from_settings(&mut self, settings: &SettingsEntity, window: WindowId) -> bool {
        let allow_numpad_hotkeys = settings.boolean(ids::EDITOR_ALLOW_NUMPAD_HOTKEYS, window);
        let raw_title_bar = settings.text(ids::APPEARANCE_TITLE_BAR, window);
        let title_bar = match raw_title_bar.as_str() {
            "system" => String::from("system"),
            "custom" => String::from("custom"),
            _ => String::from("auto"),
        };
        let raw_ai_side = settings.text(ids::APPEARANCE_AI_SIDE_BAR, window);
        let ai_side_bar = if raw_ai_side == "left" {
            String::from("left")
        } else {
            String::from("right")
        };
        let fit_panel_to_video = settings.boolean(ids::VIDEO_FIT_PANEL_TO_VIDEO, window);
        let fill_last_answers = settings.boolean(ids::AUTOMATION_FILL_LAST_ANSWERS, window);
        let hidden_questions: BTreeSet<String> = settings
            .list(ids::NOTICES_HIDDEN_QUESTIONS, window)
            .into_iter()
            .filter(|id| !id.is_empty())
            .collect();
        let hidden_status_items: BTreeSet<String> = settings
            .list(ids::STATUS_BAR_HIDDEN_ITEMS, window)
            .into_iter()
            .filter(|id| !id.is_empty())
            .collect();
        let tab_text_max_chars =
            effective_tab_text_max_chars(settings.integer(ids::PROGRAM_TAB_TEXT_MAX_CHARS, window));
        let toasts_enabled = settings.boolean(ids::NOTICES_TOASTS, window);

        let changed = self.allow_numpad_hotkeys != allow_numpad_hotkeys
            || self.title_bar != title_bar
            || self.ai_side_bar != ai_side_bar
            || self.fit_panel_to_video != fit_panel_to_video
            || self.fill_last_answers != fill_last_answers
            || self.hidden_questions != hidden_questions
            || self.hidden_status_items != hidden_status_items
            || self.tab_text_max_chars != tab_text_max_chars
            || self.toasts_enabled != toasts_enabled;

        if changed {
            self.allow_numpad_hotkeys = allow_numpad_hotkeys;
            self.title_bar = title_bar;
            self.ai_side_bar = ai_side_bar;
            self.fit_panel_to_video = fit_panel_to_video;
            self.fill_last_answers = fill_last_answers;
            self.hidden_questions = hidden_questions;
            self.hidden_status_items = hidden_status_items;
            self.tab_text_max_chars = tab_text_max_chars;
            self.toasts_enabled = toasts_enabled;
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }
}
