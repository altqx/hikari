use std::collections::BTreeMap;

use hikari_settings::{
    Hub, LayeredStorage, SettingValue, Settings, SettingsStorage, WindowId, find_setting,
};
use serde_json::{Map, Value, json};

const MAX_TEXT: usize = 128;
const MIN_TEXT: usize = 2;
const MAX_LABEL: usize = 32;

/// Higher-priority activities override lower-priority ones when active simultaneously.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Activity {
    Watching,
    Effects,
    Styling,
    Spelling,
    Reviewing,
    Exporting,
    Agent,
}

pub const ACTIVITY_ORDER: [Activity; 7] = [
    Activity::Watching,
    Activity::Effects,
    Activity::Styling,
    Activity::Spelling,
    Activity::Reviewing,
    Activity::Exporting,
    Activity::Agent,
];

pub const WORKSPACE_PRESETS: [&str; 5] =
    ["Editing", "Timing", "Translation", "Typesetting", "Karaoke"];

pub fn activity_key(activity: Activity) -> &'static str {
    match activity {
        Activity::Watching => "watching",
        Activity::Effects => "effects",
        Activity::Styling => "styling",
        Activity::Spelling => "spelling",
        Activity::Reviewing => "reviewing",
        Activity::Exporting => "exporting",
        Activity::Agent => "agent",
    }
}

pub fn activity_label(activity: Activity) -> &'static str {
    match activity {
        Activity::Watching => "Watching",
        Activity::Effects => "Effects",
        Activity::Styling => "Styling",
        Activity::Spelling => "Spell-checking",
        Activity::Reviewing => "Reviewing",
        Activity::Exporting => "Exporting",
        Activity::Agent => "With the AI agent",
    }
}

pub fn activity_from_key(key: &str) -> Option<Activity> {
    ACTIVITY_ORDER
        .into_iter()
        .find(|&activity| activity_key(activity) == key)
}

pub fn preset_label(preset: &str) -> &str {
    match preset {
        "Editing" | "Timing" | "Translation" | "Typesetting" | "Karaoke" => preset,
        other => other,
    }
}

/// The `privacy.discord*` choices read from settings or staged UI values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    pub mode: bool,
    pub mode_icon: bool,
    pub file_name: bool,
    pub project_name: bool,
    pub activities: Vec<String>,
    pub own_text: bool,
    pub details: String,
    pub state: String,
    pub plugin: String,
    pub time: String,
    pub idle: String,
    pub get_button: bool,
    pub link: bool,
    pub link_label: String,
    pub link_url: String,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            mode: true,
            mode_icon: true,
            file_name: false,
            project_name: false,
            activities: Vec::new(),
            own_text: false,
            details: String::new(),
            state: String::new(),
            plugin: String::new(),
            time: String::from("started"),
            idle: String::from("idle"),
            get_button: true,
            link: false,
            link_label: String::new(),
            link_url: String::new(),
        }
    }
}

impl Choices {
    pub fn read(value: impl Fn(&str) -> SettingValue) -> Self {
        let text = |id: &str| match value(id) {
            SettingValue::Text(s) => s,
            _ => String::new(),
        };
        let on = |id: &str| matches!(value(id), SettingValue::Bool(true));
        let activities = match value("privacy.discordActivities") {
            SettingValue::List(list) => list,
            _ => Vec::new(),
        };
        Self {
            mode: on("privacy.discordMode"),
            mode_icon: on("privacy.discordModeIcon"),
            file_name: on("privacy.discordFileName"),
            project_name: on("privacy.discordProjectName"),
            activities,
            own_text: text("privacy.discordText") == "own",
            details: text("privacy.discordDetails"),
            state: text("privacy.discordState"),
            plugin: text("privacy.discordPlugin"),
            time: text("privacy.discordTime"),
            idle: text("privacy.discordIdle"),
            get_button: on("privacy.discordGetButton"),
            link: on("privacy.discordLink"),
            link_label: text("privacy.discordLinkLabel"),
            link_url: text("privacy.discordLinkUrl"),
        }
    }

    pub fn from_settings<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        Self::read(|id| settings.value(id))
    }

    pub fn from_staged<S: SettingsStorage>(
        settings: &Settings<S>,
        staged: &BTreeMap<String, SettingValue>,
    ) -> Self {
        Self::read(|id| {
            staged
                .get(id)
                .cloned()
                .unwrap_or_else(|| settings.value(id))
        })
    }
}

/// How the active project overrides presence text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProjectChoiceKind {
    #[default]
    Yours,
    Hide,
    Own,
}

pub const PROJECT_SETTING: &str = "privacy.discordProject";
pub const SHOW_SETTING: &str = "privacy.discordShow";
pub const DETAILS_SETTING: &str = "privacy.discordDetails";
pub const STATE_SETTING: &str = "privacy.discordState";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectChoice {
    pub kind: ProjectChoiceKind,
    pub show: String,
    pub details: String,
    pub state: String,
}

impl ProjectChoice {
    /// Reads `privacy.discordProject` and, when `"own"` in a trusted window, project-overridden
    /// `privacy.discordShow` / `privacy.discordDetails` / `privacy.discordState`.
    pub fn read(
        trusted: bool,
        value: impl Fn(&str) -> SettingValue,
        from_project: impl Fn(&str) -> bool,
    ) -> Self {
        let text = |id: &str| match value(id) {
            SettingValue::Text(s) => s,
            _ => String::new(),
        };
        match text(PROJECT_SETTING).as_str() {
            "hide" => Self {
                kind: ProjectChoiceKind::Hide,
                ..Self::default()
            },
            "own" if trusted => {
                let own = |id: &str| {
                    if from_project(id) {
                        text(id)
                    } else {
                        String::new()
                    }
                };
                Self {
                    kind: ProjectChoiceKind::Own,
                    show: own(SHOW_SETTING),
                    details: own(DETAILS_SETTING),
                    state: own(STATE_SETTING),
                }
            }
            _ => Self::default(),
        }
    }

    pub fn from_layered<U: SettingsStorage>(settings: &Settings<LayeredStorage<U>>) -> Self {
        Self::read(
            settings.storage().trusted(),
            |id| settings.value(id),
            |id| find_setting(id).is_some_and(|def| settings.storage().from_project(def)),
        )
    }

    pub fn from_hub(hub: &Hub, window: WindowId) -> Self {
        Self::read(
            hub.trusted(window),
            |id| hub.value_by_id(id, window),
            |id| hub.from_project(id, window),
        )
    }
}

/// Current workspace and tab inputs to [`compose`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    pub tab_open: bool,
    pub layout_mode: String,
    pub activity: Option<Activity>,
    pub file_name: String,
    pub title: String,
    pub project_name: String,
    pub project: ProjectChoice,
    pub plugin_text: String,
    pub idle: bool,
    pub since: Option<i64>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            tab_open: false,
            layout_mode: String::from("Editing"),
            activity: None,
            file_name: String::new(),
            title: String::new(),
            project_name: String::new(),
            project: ProjectChoice::default(),
            plugin_text: String::new(),
            idle: false,
            since: None,
        }
    }
}

/// Highest-priority active activity allowed by `choices`.
pub fn shown_activity(choices: &Choices, going: impl Fn(Activity) -> bool) -> Option<Activity> {
    ACTIVITY_ORDER.into_iter().find(|&activity| {
        choices
            .activities
            .iter()
            .any(|k| k == activity_key(activity))
            && going(activity)
    })
}

/// Extracts an episode number from common anime/subtitle filename patterns.
pub fn episode_in(file_name: &str) -> String {
    if let Some(ep) = match_season_episode(file_name) {
        return ep;
    }
    if let Some(ep) = match_standalone_e(file_name) {
        return ep;
    }
    if let Some(ep) = match_dash_episode(file_name) {
        return ep;
    }
    String::new()
}

/// Returns true only for well-formed `https://` URLs with a non-empty host.
pub fn link_url_valid(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    if rest.is_empty() || url.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((h, _)) => h,
            None => return false,
        }
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    !host.is_empty()
}

/// Composes the Discord activity payload; an empty map clears the status.
pub fn compose(choices: &Choices, scene: &Scene) -> Map<String, Value> {
    if scene.project.kind == ProjectChoiceKind::Hide || (scene.idle && choices.idle == "clear") {
        return Map::new();
    }
    let large = json!({
        "large_image": "hikari",
        "large_text": "HikariSub",
    });
    if scene.idle && choices.idle != "keep" {
        let mut idle = Map::new();
        idle.insert("details".into(), Value::String(String::from("Idle")));
        idle.insert("assets".into(), large);
        return idle;
    }

    let (mode_key, mode_label, details, state) = if !scene.tab_open {
        (
            String::new(),
            String::new(),
            String::from("In HikariSub"),
            String::from("Home"),
        )
    } else {
        let mode_key = match scene.activity {
            Some(a) => activity_key(a).to_owned(),
            None => scene.layout_mode.to_ascii_lowercase(),
        };
        let mode_label = match scene.activity {
            Some(a) => activity_label(a).to_owned(),
            None => preset_label(&scene.layout_mode).to_owned(),
        };
        let file = if choices.file_name {
            scene.file_name.as_str()
        } else {
            ""
        };
        let project = if choices.project_name {
            scene.project_name.as_str()
        } else {
            ""
        };
        let mode_fill = if choices.mode {
            mode_label.as_str()
        } else {
            ""
        };
        let show = if scene.project.show.is_empty() {
            scene.title.as_str()
        } else {
            scene.project.show.as_str()
        };
        let episode = episode_in(file);

        let mut fills = BTreeMap::new();
        fills.insert("mode", mode_fill);
        fills.insert("file", file);
        fills.insert("project", project);
        fills.insert("show", show);
        fills.insert("episode", episode.as_str());
        fills.insert("title", scene.title.as_str());
        fills.insert("plugin", scene.plugin_text.as_str());

        let mut parts = Vec::new();
        for part in [mode_fill, file, project] {
            if !part.is_empty() {
                parts.push(part);
            }
        }
        let standard_details = "Editing subtitles";
        let standard_state = parts.join(" · ");

        let line = |project_text: &str, own_text: &str, standard: &str| {
            if scene.project.kind == ProjectChoiceKind::Own && !project_text.is_empty() {
                expand(project_text, &fills)
            } else if choices.own_text {
                expand(own_text, &fills)
            } else {
                standard.to_owned()
            }
        };
        let details = line(&scene.project.details, &choices.details, standard_details);
        let state = line(&scene.project.state, &choices.state, &standard_state);
        (mode_key, mode_label, details, state)
    };

    let mut activity = Map::new();
    let details = fit(&details, MAX_TEXT);
    if details.chars().count() >= MIN_TEXT {
        activity.insert("details".into(), Value::String(details));
    }
    let state = fit(&state, MAX_TEXT);
    if state.chars().count() >= MIN_TEXT {
        activity.insert("state".into(), Value::String(state));
    }
    if let Some(since) = scene.since {
        activity.insert("timestamps".into(), json!({ "start": since }));
    }
    let mut assets = large.as_object().cloned().unwrap_or_default();
    if choices.mode_icon && !mode_key.is_empty() {
        assets.insert("small_image".into(), Value::String(mode_key));
        assets.insert("small_text".into(), Value::String(mode_label));
    }
    activity.insert("assets".into(), Value::Object(assets));

    let mut buttons = Vec::new();
    if choices.get_button {
        buttons.push(json!({
            "label": "Get HikariSub",
            "url": "https://hikarisub.org",
        }));
    }
    let label = fit(&choices.link_label, MAX_LABEL);
    if choices.link && !label.is_empty() && link_url_valid(&choices.link_url) {
        buttons.push(json!({
            "label": label,
            "url": choices.link_url,
        }));
    }
    if !buttons.is_empty() {
        activity.insert("buttons".into(), Value::Array(buttons));
    }
    activity
}

fn fit(text: &str, most: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= most {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(most - 1).collect();
    out.push('\u{2026}');
    out
}

fn expand(line: &str, fills: &BTreeMap<&str, &str>) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(end_rel) = bytes[i + 1..].iter().position(|&b| b == b'}')
        {
            let name = &line[i + 1..i + 1 + end_rel];
            if !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase()) {
                if let Some(fill) = fills.get(name) {
                    out.push_str(fill);
                } else {
                    out.push_str(&line[i..=i + 1 + end_rel]);
                }
                i += end_rel + 2;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn take_digits(bytes: &[u8], start: usize, max: usize) -> usize {
    let mut n = 0;
    while n < max && start + n < bytes.len() && bytes[start + n].is_ascii_digit() {
        n += 1;
    }
    n
}

fn match_season_episode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if !matches!(bytes[i], b'S' | b's') {
            continue;
        }
        let s_digits = take_digits(bytes, i + 1, 3);
        if s_digits == 0 {
            continue;
        }
        let e_pos = i + 1 + s_digits;
        if e_pos >= bytes.len() || !matches!(bytes[e_pos], b'E' | b'e') {
            continue;
        }
        let e_digits = take_digits(bytes, e_pos + 1, 4);
        if e_digits > 0 {
            return Some(s[e_pos + 1..e_pos + 1 + e_digits].to_owned());
        }
    }
    None
}

fn match_standalone_e(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if !matches!(bytes[i], b'E' | b'e') {
            continue;
        }
        if i > 0 && bytes[i - 1].is_ascii_alphabetic() {
            continue;
        }
        let e_digits = take_digits(bytes, i + 1, 4);
        if e_digits == 0 {
            continue;
        }
        let after = i + 1 + e_digits;
        if after < bytes.len() && bytes[after].is_ascii_digit() {
            continue;
        }
        return Some(s[i + 1..after].to_owned());
    }
    None
}

fn match_dash_episode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut pos = 0;
    while let Some(rel) = s[pos..].find(" - ") {
        let start = pos + rel + 3;
        let digits = take_digits(bytes, start, 4);
        if digits > 0 {
            let after = start + digits;
            if after >= bytes.len() || !bytes[after].is_ascii_digit() {
                return Some(s[start..after].to_owned());
            }
        }
        pos = start;
    }
    None
}
