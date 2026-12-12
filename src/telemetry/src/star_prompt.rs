use std::cell::RefCell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_settings::{SettingValue, Settings, SettingsStorage};
use serde_json::Map;

use crate::analytics::{Analytics, BatchTransport, civil_from_days};

pub const REPOSITORY_URL: &str = "https://github.com/altqx/hikari";

const DAYS_KEY: &str = "starPrompt.days";
const LAST_DAY_KEY: &str = "starPrompt.lastDay";
const EDITING_SECONDS_KEY: &str = "starPrompt.editingSeconds";
const SHOWN_KEY: &str = "starPrompt.shown";
const SNOOZED_UNTIL_KEY: &str = "starPrompt.snoozedUntil";
const STARRED_KEY: &str = "starPrompt.starred";

/// Input event forwarded from the UI shell into [`StarPrompt::handle_input`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEventKind {
    KeyPress,
    Other,
}

/// Configuration and injectable environment for [`StarPrompt`].
pub struct StarPromptConfig {
    pub now_ms: Box<dyn Fn() -> i64>,
    pub editing: Box<dyn Fn() -> bool>,
    pub open_url: Box<dyn FnMut(&str) -> bool>,
    pub tick_ms: i64,
    pub min_days: i64,
    pub min_editing_seconds: i64,
    pub session_wait_seconds: i64,
    pub snooze_seconds: i64,
    pub max_shows: i64,
    pub typing_quiet_ms: i64,
    pub save_every_seconds: i64,
}

impl Default for StarPromptConfig {
    fn default() -> Self {
        Self {
            now_ms: Box::new(system_now_ms),
            editing: Box::new(|| true),
            open_url: Box::new(|_| false),
            tick_ms: 60 * 1000,
            min_days: 5,
            min_editing_seconds: 3 * 60 * 60,
            session_wait_seconds: 10 * 60,
            snooze_seconds: 30 * 24 * 60 * 60,
            max_shows: 2,
            typing_quiet_ms: 10 * 1000,
            save_every_seconds: 10 * 60,
        }
    }
}

/// Suggests starring HikariSub on GitHub after real use, at most twice ever.
pub struct StarPrompt<S: SettingsStorage> {
    settings: Rc<RefCell<Settings<S>>>,
    config: StarPromptConfig,
    started_ms: i64,
    last_tick_ms: i64,
    last_key_ms: Option<i64>,
    last_save_ms: i64,
    unsaved_seconds: i64,
    quiet_run: bool,
}

impl<S: SettingsStorage> StarPrompt<S> {
    pub fn new(settings: Rc<RefCell<Settings<S>>>, config: StarPromptConfig) -> Self {
        let now = (config.now_ms)();
        let mut this = Self {
            settings,
            config,
            started_ms: now,
            last_tick_ms: now,
            last_key_ms: None,
            last_save_ms: now,
            unsaved_seconds: 0,
            quiet_run: false,
        };
        if !this.finished() {
            this.count_day();
        }
        this
    }

    pub fn quiet_run(&mut self) {
        self.quiet_run = true;
    }

    pub fn key_pressed(&mut self) {
        self.last_key_ms = Some((self.config.now_ms)());
    }

    pub fn handle_input(&mut self, event: InputEventKind) {
        if event == InputEventKind::KeyPress {
            self.key_pressed();
        }
    }

    pub fn finished(&self) -> bool {
        let s = self.settings.borrow();
        s.boolean(STARRED_KEY) || s.integer(SHOWN_KEY) >= self.config.max_shows
    }

    /// Counts the day and editing time since the last tick; returns `true` when due.
    pub fn tick(&mut self) -> bool {
        let t = (self.config.now_ms)();
        let ms = (t - self.last_tick_ms).clamp(0, 2 * self.config.tick_ms);
        self.last_tick_ms = t;
        if self.finished() {
            return false;
        }
        self.count_day();
        if ms >= 1000 && (self.config.editing)() {
            self.unsaved_seconds += ms / 1000;
        }
        if (t - self.last_save_ms) / 1000 >= self.config.save_every_seconds {
            self.save_editing();
        }
        self.waiting(false, false, false)
    }

    pub fn waiting(&self, playing: bool, full_screen: bool, dialog_open: bool) -> bool {
        if self.finished()
            || self.quiet_run
            || !self.counters_ready()
            || playing
            || full_screen
            || dialog_open
        {
            return false;
        }
        let t = (self.config.now_ms)();
        let typing = self
            .last_key_ms
            .is_some_and(|key| t - key < self.config.typing_quiet_ms);
        let snoozed_until = self.settings.borrow().integer(SNOOZED_UNTIL_KEY);
        !typing
            && (t - self.started_ms) / 1000 >= self.config.session_wait_seconds
            && t / 1000 >= snoozed_until
    }

    /// Returns `true` when the toast may show now, then counts it as shown and snoozed.
    pub fn offer<T: BatchTransport>(
        &mut self,
        analytics: &mut Analytics<S, T>,
        playing: bool,
        full_screen: bool,
        dialog_open: bool,
    ) -> bool {
        if !self.waiting(playing, full_screen, dialog_open) {
            return false;
        }
        let now_secs = (self.config.now_ms)() / 1000;
        let shown = self.settings.borrow().integer(SHOWN_KEY);
        {
            let mut s = self.settings.borrow_mut();
            let _ = s.set(SHOWN_KEY, SettingValue::Int(shown + 1));
            let _ = s.set(
                SNOOZED_UNTIL_KEY,
                SettingValue::Int(now_secs + self.config.snooze_seconds),
            );
        }
        analytics.capture("star_prompt_shown", Map::new());
        true
    }

    /// Opens the repository URL and marks the prompt finished permanently.
    pub fn star<T: BatchTransport>(&mut self, analytics: &mut Analytics<S, T>) {
        let _ = self
            .settings
            .borrow_mut()
            .set(STARRED_KEY, SettingValue::Bool(true));
        analytics.capture("star_prompt_clicked", Map::new());
        (self.config.open_url)(REPOSITORY_URL);
    }

    pub fn save_editing(&mut self) {
        self.last_save_ms = (self.config.now_ms)();
        if self.unsaved_seconds == 0 {
            return;
        }
        let total = self.editing_seconds();
        let _ = self
            .settings
            .borrow_mut()
            .set(EDITING_SECONDS_KEY, SettingValue::Int(total));
        self.unsaved_seconds = 0;
    }

    fn editing_seconds(&self) -> i64 {
        self.settings.borrow().integer(EDITING_SECONDS_KEY) + self.unsaved_seconds
    }

    fn counters_ready(&self) -> bool {
        self.settings.borrow().integer(DAYS_KEY) >= self.config.min_days
            && self.editing_seconds() >= self.config.min_editing_seconds
    }

    fn count_day(&mut self) {
        let today = format_iso_date((self.config.now_ms)() / 1000);
        let prev = self.settings.borrow().text(LAST_DAY_KEY);
        if prev == today {
            return;
        }
        let days = self.settings.borrow().integer(DAYS_KEY);
        let mut s = self.settings.borrow_mut();
        let _ = s.set(LAST_DAY_KEY, SettingValue::Text(today));
        let _ = s.set(DAYS_KEY, SettingValue::Int(days + 1));
    }
}

impl<S: SettingsStorage> Drop for StarPrompt<S> {
    fn drop(&mut self) {
        self.save_editing();
    }
}

fn system_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn format_iso_date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}
