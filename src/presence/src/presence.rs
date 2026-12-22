use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_settings::{SettingValue, Settings, SettingsStorage};
use serde_json::{Map, Value};

use crate::activity::{
    ACTIVITY_ORDER, Activity, Choices, DETAILS_SETTING, PROJECT_SETTING, ProjectChoice,
    SHOW_SETTING, STATE_SETTING, Scene, WORKSPACE_PRESETS, activity_key, compose, shown_activity,
};
use crate::ipc::{
    DEFAULT_HANDSHAKE_TIMEOUT_MS, DiscordIpc, IpcEvent, IpcTransport, default_candidates,
};

pub const DEFAULT_CLIENT_ID: &str = "1566681222510411967";
pub const SITE_URL: &str = "https://hikarisub.org";

const ENABLED_SETTING: &str = "privacy.discordPresence";
const IDLE_MINUTES_SETTING: &str = "privacy.discordIdleMinutes";
const IDLE_BACKGROUND_SETTING: &str = "privacy.discordIdleBackground";

/// Configuration for [`DiscordPresence`].
pub struct PresenceConfig {
    pub client_id: String,
    pub candidates: Vec<String>,
    pub retry_ms: i64,
    pub update_gap_ms: i64,
    pub minute_ms: i64,
    pub handshake_timeout_ms: i64,
    pub pid: u32,
    pub now_ms: Box<dyn Fn() -> i64>,
}

impl Default for PresenceConfig {
    fn default() -> Self {
        Self {
            client_id: DEFAULT_CLIENT_ID.to_owned(),
            candidates: Vec::new(),
            retry_ms: 20 * 1000,
            update_gap_ms: 4 * 1000,
            minute_ms: 60 * 1000,
            handshake_timeout_ms: DEFAULT_HANDSHAKE_TIMEOUT_MS,
            pid: std::process::id(),
            now_ms: Box::new(system_now_ms),
        }
    }
}

/// Active document tab fields shown in Discord presence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabState {
    pub open: bool,
    pub id: u64,
    pub file_name: String,
    pub title: String,
    pub project_name: String,
}

/// Snapshot of workspace and window state applied to [`DiscordPresence::apply_workspace`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePresenceState {
    pub preset: String,
    pub kanji_open: bool,
    pub node_effects: bool,
    pub template_editor_shown: bool,
    pub font_collector_working: bool,
    pub agent_running: bool,
    pub reported_activities: BTreeSet<String>,
    pub tab: TabState,
    pub project: ProjectChoice,
}

impl Default for WorkspacePresenceState {
    fn default() -> Self {
        Self {
            preset: String::from("Editing"),
            kanji_open: false,
            node_effects: false,
            template_editor_shown: false,
            font_collector_working: false,
            agent_running: false,
            reported_activities: BTreeSet::new(),
            tab: TabState::default(),
            project: ProjectChoice::default(),
        }
    }
}

/// Discord Rich Presence controller driven by `privacy.discord*` settings and workspace state.
pub struct DiscordPresence<S: SettingsStorage, T: IpcTransport> {
    settings: Rc<RefCell<Settings<S>>>,
    config: PresenceConfig,
    ipc: DiscordIpc<T>,
    sent: Option<Map<String, Value>>,
    mode: String,
    tab: TabState,
    project: ProjectChoice,
    project_reader: Option<Box<dyn Fn() -> ProjectChoice>>,
    going: BTreeSet<Activity>,
    holds: BTreeMap<Activity, i64>,
    plugin_texts: BTreeMap<String, String>,
    started_at_secs: i64,
    tab_since_secs: i64,
    idle: bool,
    background: bool,
    enabled: bool,
    retry_at_ms: Option<i64>,
    update_at_ms: Option<i64>,
    idle_at_ms: Option<i64>,
    last_sent_ms: Option<i64>,
}

impl<S: SettingsStorage, T: IpcTransport> DiscordPresence<S, T> {
    pub fn new(settings: Rc<RefCell<Settings<S>>>, config: PresenceConfig, transport: T) -> Self {
        let candidates = if config.candidates.is_empty() {
            let env_map: BTreeMap<String, String> = std::env::vars_os()
                .filter_map(|(name, value)| {
                    Some((name.into_string().ok()?, value.into_string().ok()?))
                })
                .collect();
            default_candidates(&env_map)
        } else {
            config.candidates.clone()
        };
        let mut ipc = DiscordIpc::new(config.client_id.clone(), candidates, transport);
        ipc.set_handshake_timeout_ms(config.handshake_timeout_ms);
        let enable_now = settings.borrow().boolean(ENABLED_SETTING) && !config.client_id.is_empty();
        let mut this = Self {
            settings,
            config,
            ipc,
            sent: None,
            mode: String::from("Editing"),
            tab: TabState::default(),
            project: ProjectChoice::default(),
            project_reader: None,
            going: BTreeSet::new(),
            holds: BTreeMap::new(),
            plugin_texts: BTreeMap::new(),
            started_at_secs: 0,
            tab_since_secs: 0,
            idle: false,
            background: false,
            enabled: false,
            retry_at_ms: None,
            update_at_ms: None,
            idle_at_ms: None,
            last_sent_ms: None,
        };
        if enable_now {
            this.start();
        }
        this
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn connected(&self) -> bool {
        self.ipc.is_ready()
    }

    pub fn idle(&self) -> bool {
        self.idle
    }

    pub fn transport(&self) -> &T {
        self.ipc.transport()
    }

    pub fn transport_mut(&mut self) -> &mut T {
        self.ipc.transport_mut()
    }

    pub fn set_mode(&mut self, preset: &str) {
        self.mode = if WORKSPACE_PRESETS.contains(&preset) {
            preset.to_owned()
        } else {
            String::from("Editing")
        };
        self.schedule_update();
    }

    pub fn set_tab(&mut self, tab: TabState) {
        if tab.open != self.tab.open || tab.id != self.tab.id {
            self.tab_since_secs = self.now_secs();
        }
        self.tab = tab;
        self.schedule_update();
    }

    pub fn set_project(&mut self, project: ProjectChoice) {
        self.project = project;
        self.schedule_update();
    }

    /// Installs a reader for the active window's [`ProjectChoice`] and refreshes immediately.
    pub fn set_project_reader(&mut self, reader: impl Fn() -> ProjectChoice + 'static) {
        self.project = reader();
        self.project_reader = Some(Box::new(reader));
        self.schedule_update();
    }

    /// Re-reads the active window's [`ProjectChoice`] via the installed reader, if any.
    pub fn refresh_project(&mut self) {
        if let Some(reader) = &self.project_reader {
            self.project = reader();
            self.schedule_update();
        }
    }

    pub fn set_going(&mut self, activity: Activity, going: bool) {
        if going {
            self.going.insert(activity);
        } else {
            self.going.remove(&activity);
        }
        self.schedule_update();
    }

    pub fn hold_going(&mut self, activity: Activity, duration_ms: i64) {
        let deadline = self.now_ms() + duration_ms;
        self.holds.insert(activity, deadline);
        self.schedule_update();
    }

    /// Applies a full workspace snapshot (preset, kanji/typesetting overrides, tab, project, activities).
    pub fn apply_workspace(&mut self, state: &WorkspacePresenceState) {
        let mode = if state.kanji_open {
            "Timing"
        } else if state.reported_activities.contains("typesetting") {
            "Typesetting"
        } else {
            state.preset.as_str()
        };
        self.set_mode(mode);
        self.set_project(state.project.clone());
        self.set_tab(state.tab.clone());

        let has = |a: Activity| state.reported_activities.contains(activity_key(a));
        for activity in ACTIVITY_ORDER {
            let active = match activity {
                Activity::Watching => has(Activity::Watching),
                Activity::Effects => state.node_effects || state.template_editor_shown,
                Activity::Styling => has(Activity::Styling),
                Activity::Spelling => has(Activity::Spelling),
                Activity::Reviewing => has(Activity::Reviewing),
                Activity::Exporting => has(Activity::Exporting) || state.font_collector_working,
                Activity::Agent => state.agent_running,
            };
            self.set_going(activity, active);
        }
    }

    pub fn note_input(&mut self) {
        if std::mem::replace(&mut self.idle, false) {
            let now = self.now_secs();
            self.started_at_secs = now;
            self.tab_since_secs = now;
            self.schedule_update();
        }
        self.restart_idle();
    }

    pub fn set_in_background(&mut self, background: bool) {
        self.background = background;
        self.restart_idle();
    }

    pub fn set_plugin_text(&mut self, plugin: &str, text: &str) {
        if text.is_empty() {
            self.plugin_texts.remove(plugin);
        } else {
            self.plugin_texts.insert(plugin.to_owned(), text.to_owned());
        }
        self.schedule_update();
    }

    pub fn keep_plugin_texts(&mut self, running: &BTreeSet<String>) {
        self.plugin_texts.retain(|id, _| running.contains(id));
        self.schedule_update();
    }

    /// Current composed activity payload; empty while presence is turned off.
    pub fn activity(&self) -> Map<String, Value> {
        if !self.enabled {
            return Map::new();
        }
        let settings = self.settings.borrow();
        let choices = Choices::from_settings(&settings);
        compose(&choices, &self.scene(&choices))
    }

    /// Preview of what staged settings values would send right now (even while presence is off).
    pub fn preview(&self, staged: &BTreeMap<String, SettingValue>) -> Map<String, Value> {
        let settings = self.settings.borrow();
        let choices = Choices::from_staged(&settings, staged);
        let mut s = self.scene(&choices);
        s.idle = false;
        compose(&choices, &s)
    }

    /// Handles a setting change under `privacy.discord*`.
    pub fn setting_changed(&mut self, id: &str) {
        if !id.starts_with("privacy.discord") {
            return;
        }
        if matches!(
            id,
            PROJECT_SETTING | SHOW_SETTING | DETAILS_SETTING | STATE_SETTING
        ) && let Some(reader) = &self.project_reader
        {
            self.project = reader();
        }
        if id == IDLE_MINUTES_SETTING || id == IDLE_BACKGROUND_SETTING {
            self.restart_idle();
        }
        if id != ENABLED_SETTING {
            self.schedule_update();
            return;
        }
        let enable =
            self.settings.borrow().boolean(ENABLED_SETTING) && !self.config.client_id.is_empty();
        if enable == self.enabled {
            return;
        }
        if enable {
            self.start();
        } else {
            self.stop();
        }
    }

    /// Advances timers (retry, handshake timeout, idle timeout, hold expiry, rate-limited send)
    /// and polls incoming IPC frames.
    pub fn tick(&mut self) {
        let now = self.now_ms();

        let expired_hold = self.holds.values().any(|&deadline| now >= deadline);
        if expired_hold {
            self.holds.retain(|_, &mut deadline| now < deadline);
            self.schedule_update();
        }

        if self.enabled && !self.idle && self.idle_at_ms.is_some_and(|at| now >= at) {
            self.idle = true;
            self.idle_at_ms = None;
            self.schedule_update();
        }

        if self.enabled && !self.ipc.is_open() && self.retry_at_ms.is_some_and(|at| now >= at) {
            self.retry_at_ms = None;
            if self.ipc.open(now) == IpcEvent::Closed {
                self.on_ipc_closed(now);
            }
        }

        match self.ipc.poll(now) {
            IpcEvent::Ready => {
                self.sent = None;
                self.schedule_update();
            }
            IpcEvent::Closed => {
                self.on_ipc_closed(now);
            }
            IpcEvent::None => {}
        }

        if self.enabled && self.ipc.is_ready() && self.update_at_ms.is_some_and(|at| now >= at) {
            self.update_at_ms = None;
            self.send(now);
        }
    }

    fn now_ms(&self) -> i64 {
        (self.config.now_ms)()
    }

    fn now_secs(&self) -> i64 {
        self.now_ms() / 1000
    }

    fn is_going(&self, activity: Activity) -> bool {
        let now = self.now_ms();
        self.going.contains(&activity)
            || self
                .holds
                .get(&activity)
                .is_some_and(|&deadline| now < deadline)
    }

    fn scene(&self, choices: &Choices) -> Scene {
        let since = if choices.time == "file" {
            self.tab.open.then_some(self.tab_since_secs)
        } else if choices.time != "hidden" {
            Some(if self.started_at_secs != 0 {
                self.started_at_secs
            } else {
                self.now_secs()
            })
        } else {
            None
        };
        Scene {
            tab_open: self.tab.open,
            layout_mode: self.mode.clone(),
            activity: shown_activity(choices, |a| self.is_going(a)),
            file_name: self.tab.file_name.clone(),
            title: self.tab.title.clone(),
            project_name: self.tab.project_name.clone(),
            project: self.project.clone(),
            plugin_text: self
                .plugin_texts
                .get(&choices.plugin)
                .cloned()
                .unwrap_or_default(),
            idle: self.idle,
            since,
        }
    }

    fn restart_idle(&mut self) {
        let idle_bg = self.settings.borrow().boolean(IDLE_BACKGROUND_SETTING);
        if !self.enabled || (self.background && !idle_bg) {
            self.idle_at_ms = None;
            return;
        }
        let minutes = self
            .settings
            .borrow()
            .integer(IDLE_MINUTES_SETTING)
            .clamp(1, 120);
        self.idle_at_ms = Some(self.now_ms() + minutes * self.config.minute_ms);
    }

    fn start(&mut self) {
        self.enabled = true;
        self.idle = false;
        let now_secs = self.now_secs();
        self.started_at_secs = now_secs;
        self.tab_since_secs = now_secs;
        self.restart_idle();
        let now = self.now_ms();
        if self.ipc.open(now) == IpcEvent::Closed {
            self.on_ipc_closed(now);
        }
    }

    fn stop(&mut self) {
        self.enabled = false;
        self.retry_at_ms = None;
        self.update_at_ms = None;
        self.idle_at_ms = None;
        self.ipc.set_activity(&Map::new(), self.config.pid);
        self.ipc.close();
        self.sent = None;
    }

    fn on_ipc_closed(&mut self, now_ms: i64) {
        self.update_at_ms = None;
        self.sent = None;
        if self.enabled {
            self.retry_at_ms = Some(now_ms + self.config.retry_ms);
        }
    }

    fn schedule_update(&mut self) {
        if !self.enabled || !self.ipc.is_ready() || self.update_at_ms.is_some() {
            return;
        }
        let now = self.now_ms();
        let wait = match self.last_sent_ms {
            Some(last) => (self.config.update_gap_ms - (now - last)).max(0),
            None => 0,
        };
        self.update_at_ms = Some(now + wait);
    }

    fn send(&mut self, now_ms: i64) {
        if !self.enabled || !self.ipc.is_ready() {
            return;
        }
        let current = self.activity();
        if self.sent.as_ref() == Some(&current) {
            return;
        }
        if self.ipc.set_activity(&current, self.config.pid) {
            self.sent = Some(current);
            self.last_sent_ms = Some(now_ms);
        }
    }
}

impl<S: SettingsStorage, T: IpcTransport> Drop for DiscordPresence<S, T> {
    fn drop(&mut self) {
        self.ipc.set_activity(&Map::new(), self.config.pid);
        self.ipc.close();
    }
}

fn system_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::ProjectChoiceKind;
    use crate::ipc::{IpcConnection, ReadStatus};
    use hikari_settings::{Defaults, Hub, LayeredStorage, MemoryStorage, WindowId, find_setting};
    use std::cell::Cell;
    use std::sync::Arc;

    struct StubConn;

    impl IpcConnection for StubConn {
        fn write_frame(&mut self, _bytes: &[u8]) -> std::io::Result<()> {
            Ok(())
        }

        fn read_available(&mut self, _out: &mut Vec<u8>) -> std::io::Result<ReadStatus> {
            Ok(ReadStatus::WouldBlock)
        }

        fn close(&mut self) {}
    }

    #[derive(Default)]
    struct StubTransport;

    impl IpcTransport for StubTransport {
        fn connect(&mut self, _candidates: &[String]) -> Option<Box<dyn IpcConnection>> {
            Some(Box::new(StubConn))
        }
    }

    #[test]
    fn project_choice_enforces_trust_override_and_hide_rules() {
        let mut hub = Hub::new(Defaults::default());
        hub.set("privacy.discordDetails", "User {show}").unwrap();
        let w = WindowId(1);
        let mut proj = MemoryStorage::default();
        proj.write(
            find_setting(PROJECT_SETTING).unwrap(),
            SettingValue::Text(String::from("own")),
        );
        proj.write(
            find_setting(SHOW_SETTING).unwrap(),
            SettingValue::Text(String::from("Frieren")),
        );
        hub.open_window(w, Some(proj.clone()), false);

        assert_eq!(ProjectChoice::from_hub(&hub, w), ProjectChoice::default());

        hub.set_trusted(w, true);
        let trusted = ProjectChoice::from_hub(&hub, w);
        assert_eq!(trusted.kind, ProjectChoiceKind::Own);
        assert_eq!(trusted.show, "Frieren");
        assert_eq!(trusted.details, "");
        assert_eq!(trusted.state, "");

        let mut hide_proj = MemoryStorage::default();
        hide_proj.write(
            find_setting(PROJECT_SETTING).unwrap(),
            SettingValue::Text(String::from("hide")),
        );
        hub.open_window(w, Some(hide_proj), false);
        assert_eq!(
            ProjectChoice::from_hub(&hub, w).kind,
            ProjectChoiceKind::Hide
        );

        let mut layered = LayeredStorage::new(MemoryStorage::default());
        layered.set_project(Arc::new(proj), true);
        let layered_settings = Settings::new(layered);
        let from_layered = ProjectChoice::from_layered(&layered_settings);
        assert_eq!(from_layered.kind, ProjectChoiceKind::Own);
        assert_eq!(from_layered.show, "Frieren");
        assert_eq!(from_layered.details, "");
    }

    #[test]
    fn discord_presence_live_applies_privacy_discord_show_and_hide() {
        let user_settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        user_settings
            .borrow_mut()
            .set("privacy.discordPresence", true)
            .unwrap();
        user_settings
            .borrow_mut()
            .set("privacy.discordFileName", true)
            .unwrap();
        user_settings
            .borrow_mut()
            .set("privacy.discordText", "own")
            .unwrap();
        user_settings
            .borrow_mut()
            .set("privacy.discordDetails", "{show} - ep {episode}")
            .unwrap();

        let hub = Rc::new(RefCell::new(Hub::new(Defaults::default())));
        let w = WindowId(1);
        let mut proj = MemoryStorage::default();
        proj.write(
            find_setting(PROJECT_SETTING).unwrap(),
            SettingValue::Text(String::from("own")),
        );
        proj.write(
            find_setting(SHOW_SETTING).unwrap(),
            SettingValue::Text(String::from("Frieren")),
        );
        hub.borrow_mut().open_window(w, Some(proj), true);

        let clock = Rc::new(Cell::new(10_000_i64));
        let clock_ref = Rc::clone(&clock);
        let config = PresenceConfig {
            candidates: vec![String::from("stub")],
            now_ms: Box::new(move || clock_ref.get()),
            ..PresenceConfig::default()
        };
        let mut presence = DiscordPresence::new(Rc::clone(&user_settings), config, StubTransport);
        presence.set_tab(TabState {
            open: true,
            id: 1,
            file_name: String::from("Show - 03.ass"),
            title: String::from("Fallback Title"),
            project_name: String::from("Proj"),
        });
        let hub_reader = Rc::clone(&hub);
        presence.set_project_reader(move || ProjectChoice::from_hub(&hub_reader.borrow(), w));

        let initial = presence.activity();
        assert_eq!(
            initial.get("details").and_then(Value::as_str),
            Some("Frieren - ep 03")
        );

        let mut updated_proj = MemoryStorage::default();
        updated_proj.write(
            find_setting(PROJECT_SETTING).unwrap(),
            SettingValue::Text(String::from("own")),
        );
        updated_proj.write(
            find_setting(SHOW_SETTING).unwrap(),
            SettingValue::Text(String::from("Dungeon Meshi")),
        );
        hub.borrow_mut().set_project(w, Some(updated_proj));
        presence.setting_changed(SHOW_SETTING);
        assert_eq!(
            presence.activity().get("details").and_then(Value::as_str),
            Some("Dungeon Meshi - ep 03")
        );

        let mut hidden_proj = MemoryStorage::default();
        hidden_proj.write(
            find_setting(PROJECT_SETTING).unwrap(),
            SettingValue::Text(String::from("hide")),
        );
        hub.borrow_mut().set_project(w, Some(hidden_proj));
        presence.setting_changed(PROJECT_SETTING);
        assert!(presence.activity().is_empty());
    }
}
