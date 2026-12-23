use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_settings::{Hub, WindowId};
use serde_json::{Map, Value};

use crate::activity::{
    Activity, Choices, PresenceTexts, ProjectChoice, Scene, WORKSPACE_PRESETS, compose,
    shown_activity,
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

/// What the active window shows now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceState {
    /// One of [`WORKSPACE_PRESETS`]; anything else counts as Editing.
    pub mode: String,
    pub going: BTreeSet<Activity>,
    pub tab: TabState,
    pub project: ProjectChoice,
}

/// The user's own `privacy.discord*` settings, without any Project's, and the words to send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresenceOptions {
    pub enabled: bool,
    pub idle_minutes: i64,
    pub idle_in_background: bool,
    pub choices: Choices,
    pub texts: PresenceTexts,
}

impl PresenceOptions {
    pub fn from_hub(hub: &Hub, texts: PresenceTexts) -> Self {
        Self {
            enabled: hub.boolean(ENABLED_SETTING, WindowId::YOURS),
            idle_minutes: hub.integer(IDLE_MINUTES_SETTING, WindowId::YOURS),
            idle_in_background: hub.boolean(IDLE_BACKGROUND_SETTING, WindowId::YOURS),
            choices: Choices::read(|id| hub.value_by_id(id, WindowId::YOURS)),
            texts,
        }
    }
}

/// Discord Rich Presence controller; [`Self::tick`] drives its connection and timers.
pub struct DiscordPresence<T: IpcTransport> {
    options: PresenceOptions,
    config: PresenceConfig,
    ipc: DiscordIpc<T>,
    sent: Option<Map<String, Value>>,
    workspace: WorkspaceState,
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

impl<T: IpcTransport> DiscordPresence<T> {
    pub fn new(config: PresenceConfig, transport: T) -> Self {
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
        Self {
            options: PresenceOptions::default(),
            config,
            ipc,
            sent: None,
            workspace: WorkspaceState::default(),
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
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Applies the settings; turning presence on or off connects or clears the status at once.
    pub fn set_options(&mut self, options: PresenceOptions) {
        if options == self.options {
            return;
        }
        let idle_changed = options.idle_minutes != self.options.idle_minutes
            || options.idle_in_background != self.options.idle_in_background;
        self.options = options;
        let enable = self.options.enabled && !self.config.client_id.is_empty();
        match (enable, self.enabled) {
            (true, false) => self.start(),
            (false, true) => self.stop(),
            _ => {
                if idle_changed {
                    self.restart_idle();
                }
                self.schedule_update();
            }
        }
    }

    pub fn set_workspace(&mut self, workspace: WorkspaceState) {
        if workspace == self.workspace {
            return;
        }
        let (old, new) = (&self.workspace.tab, &workspace.tab);
        if new.open != old.open || new.id != old.id {
            self.tab_since_secs = self.now_secs();
        }
        self.workspace = workspace;
        self.schedule_update();
    }

    /// Counts `activity` as going for `duration_ms` more.
    pub fn hold_going(&mut self, activity: Activity, duration_ms: i64) {
        let deadline = self.now_ms() + duration_ms;
        self.holds.insert(activity, deadline);
        self.schedule_update();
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
        if std::mem::replace(&mut self.background, background) != background {
            self.restart_idle();
        }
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
        let before = self.plugin_texts.len();
        self.plugin_texts.retain(|id, _| running.contains(id));
        if self.plugin_texts.len() != before {
            self.schedule_update();
        }
    }

    /// Current composed activity payload; empty while presence is turned off.
    pub fn activity(&self) -> Map<String, Value> {
        if !self.enabled {
            return Map::new();
        }
        compose(&self.options.choices, &self.scene(), &self.options.texts)
    }

    /// What [`Self::activity`] is while the user isn't idle.
    pub fn preview(&self) -> Map<String, Value> {
        let scene = Scene {
            idle: false,
            ..self.scene()
        };
        compose(&self.options.choices, &scene, &self.options.texts)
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
        self.workspace.going.contains(&activity)
            || self
                .holds
                .get(&activity)
                .is_some_and(|&deadline| now < deadline)
    }

    fn scene(&self) -> Scene {
        let choices = &self.options.choices;
        let tab = &self.workspace.tab;
        let since = if choices.time == "file" {
            tab.open.then_some(self.tab_since_secs)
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
            tab_open: tab.open,
            layout_mode: WORKSPACE_PRESETS
                .into_iter()
                .find(|preset| *preset == self.workspace.mode)
                .unwrap_or("Editing")
                .to_owned(),
            activity: shown_activity(choices, |a| self.is_going(a)),
            file_name: tab.file_name.clone(),
            title: tab.title.clone(),
            project_name: tab.project_name.clone(),
            project: self.workspace.project.clone(),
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
        if !self.enabled || (self.background && !self.options.idle_in_background) {
            self.idle_at_ms = None;
            return;
        }
        let minutes = self.options.idle_minutes.clamp(1, 120);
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

impl<T: IpcTransport> Drop for DiscordPresence<T> {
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
    use crate::activity::{DETAILS_SETTING, PROJECT_SETTING, ProjectChoiceKind, SHOW_SETTING};
    use crate::ipc::{IpcConnection, Opcode, ReadStatus, decode, encode};
    use hikari_settings::{Defaults, MemoryStorage, SettingValue, SettingsStorage, find_setting};
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct FakeDiscord {
        received: Rc<RefCell<Vec<u8>>>,
        reply: Rc<RefCell<Vec<u8>>>,
    }

    impl FakeDiscord {
        fn take(&self) -> Vec<(Opcode, Map<String, Value>)> {
            let mut frames = Vec::new();
            let mut broken = false;
            while let Some(message) = decode(&mut self.received.borrow_mut(), &mut broken) {
                frames.push((message.opcode, message.payload));
            }
            assert!(!broken);
            frames
        }

        fn say(&self, message: Value) {
            let payload = message.as_object().unwrap();
            let frame = encode(Opcode::Frame, payload);
            self.reply.borrow_mut().extend(frame);
        }
    }

    impl IpcConnection for FakeDiscord {
        fn write_frame(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            self.received.borrow_mut().extend_from_slice(bytes);
            Ok(())
        }

        fn read_available(&mut self, out: &mut Vec<u8>) -> std::io::Result<ReadStatus> {
            let reply = std::mem::take(&mut *self.reply.borrow_mut());
            if reply.is_empty() {
                return Ok(ReadStatus::WouldBlock);
            }
            out.extend_from_slice(&reply);
            Ok(ReadStatus::Bytes(reply.len()))
        }

        fn close(&mut self) {}
    }

    impl IpcTransport for FakeDiscord {
        fn connect(&mut self, _candidates: &[String]) -> Option<Box<dyn IpcConnection>> {
            Some(Box::new(self.clone()))
        }
    }

    fn project(values: &[(&str, &str)]) -> MemoryStorage {
        let mut project = MemoryStorage::default();
        for (id, value) in values {
            project.write(
                find_setting(id).unwrap(),
                SettingValue::Text((*value).to_owned()),
            );
        }
        project
    }

    #[test]
    fn project_choice_enforces_trust_override_and_hide_rules() {
        let mut hub = Hub::new(Defaults::default());
        hub.set(DETAILS_SETTING, "User {show}").unwrap();
        let w = WindowId(1);
        let own = project(&[(PROJECT_SETTING, "own"), (SHOW_SETTING, "Frieren")]);
        hub.open_window(w, Some(own), false);
        assert_eq!(ProjectChoice::from_hub(&hub, w), ProjectChoice::default());

        hub.set_trusted(w, true);
        let trusted = ProjectChoice::from_hub(&hub, w);
        assert_eq!(trusted.kind, ProjectChoiceKind::Own);
        assert_eq!(trusted.show, "Frieren");
        assert_eq!(trusted.details, "");
        assert_eq!(trusted.state, "");

        hub.open_window(w, Some(project(&[(PROJECT_SETTING, "hide")])), false);
        assert_eq!(
            ProjectChoice::from_hub(&hub, w).kind,
            ProjectChoiceKind::Hide
        );
    }

    #[test]
    fn discord_gets_only_what_the_settings_allow_and_nothing_after_they_are_off() {
        let mut hub = Hub::new(Defaults::default());
        let texts = PresenceTexts {
            editing_subtitles: "Editing subtitles".to_owned(),
            modes: BTreeMap::from([("timing", "Timing".to_owned())]),
            ..PresenceTexts::default()
        };
        let clock = Rc::new(Cell::new(10_000_i64));
        let now = Rc::clone(&clock);
        let discord = FakeDiscord::default();
        let config = PresenceConfig {
            candidates: vec!["fake".to_owned()],
            now_ms: Box::new(move || now.get()),
            ..PresenceConfig::default()
        };
        let mut presence = DiscordPresence::new(config, discord.clone());
        let state = WorkspaceState {
            mode: "Timing".to_owned(),
            tab: TabState {
                open: true,
                id: 1,
                file_name: "Secret Show - 03.ass".to_owned(),
                title: "Secret title".to_owned(),
                project_name: "Secret project".to_owned(),
            },
            ..WorkspaceState::default()
        };
        presence.set_workspace(state.clone());
        presence.set_options(PresenceOptions::from_hub(&hub, texts.clone()));
        presence.tick();
        assert!(discord.take().is_empty(), "presence is off by default");

        hub.set(ENABLED_SETTING, true).unwrap();
        presence.set_options(PresenceOptions::from_hub(&hub, texts.clone()));
        assert_eq!(discord.take()[0].0, Opcode::Handshake);
        discord.say(json!({ "evt": "READY" }));
        presence.tick();
        let sent = discord.take();
        let activity = &sent[0].1["args"]["activity"];
        assert_eq!(activity["details"], "Editing subtitles");
        assert_eq!(activity["state"], "Timing");
        assert!(!format!("{sent:?}").contains("Secret"), "{sent:?}");

        hub.set("privacy.discordFileName", true).unwrap();
        presence.set_options(PresenceOptions::from_hub(&hub, texts.clone()));
        clock.set(clock.get() + 1_000);
        presence.tick();
        assert!(discord.take().is_empty(), "at most one update in 4 seconds");
        clock.set(clock.get() + 3_000);
        presence.tick();
        assert_eq!(
            discord.take()[0].1["args"]["activity"]["state"],
            "Timing · Secret Show - 03.ass"
        );

        hub.open_window(
            WindowId(1),
            Some(project(&[(PROJECT_SETTING, "hide")])),
            false,
        );
        presence.set_workspace(WorkspaceState {
            project: ProjectChoice::from_hub(&hub, WindowId(1)),
            ..state
        });
        clock.set(clock.get() + 4_000);
        presence.tick();
        assert!(discord.take()[0].1["args"].get("activity").is_none());

        hub.set(ENABLED_SETTING, false).unwrap();
        presence.set_options(PresenceOptions::from_hub(&hub, texts));
        assert!(discord.take()[0].1["args"].get("activity").is_none());
        clock.set(clock.get() + 60_000);
        presence.tick();
        assert!(discord.take().is_empty());
    }
}
