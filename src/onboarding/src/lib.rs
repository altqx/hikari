#![forbid(unsafe_code)]

//! Getting Started wizard setting list, page mapping, and non-destructive preview state.

use hikari_settings::{
    Hub, MemoryStorage, OptionsLists, OptionsState, SettingValue, Settings, SettingsStorage,
    WindowId, ids, open_options_dialog,
};
use std::collections::{BTreeMap, BTreeSet};

/// Value stored in `workspace.gettingStarted` when first-start onboarding is due.
pub const GETTING_STARTED_DUE: &str = "due";
/// Value stored in `workspace.gettingStarted` once onboarding has been finished or dismissed.
pub const GETTING_STARTED_DONE: &str = "done";

/// Returns whether `workspace.gettingStarted` is currently marked due in `hub` for `window`.
pub fn is_getting_started_due_for_window(hub: &Hub, window: WindowId) -> bool {
    hub.text(ids::WORKSPACE_GETTING_STARTED, window) == GETTING_STARTED_DUE
}

/// Settings presented in the Getting Started wizard, in page order.
pub const GETTING_STARTED_SETTINGS: &[&str] = &[
    "program.language",
    "appearance.theme",
    "appearance.followSystem",
    "appearance.accents",
    "appearance.lightTheme",
    "appearance.darkTheme",
    "appearance.highContrastLightTheme",
    "appearance.highContrastDarkTheme",
    "appearance.colours",
    "appearance.iconTheme",
    "appearance.titleBar",
    "video.subtitleProvider",
    "audio.outputDevice",
    "autosave.maxFiles",
    "editor.spellchecker",
    "editor.dictionaryLanguage",
    "grammar.language",
    "ai.off",
    "updater.checkForStable",
    "updater.autoCheck",
    "privacy.usageData",
    "privacy.discordPresence",
];

/// Computes the initial wizard state from `live` settings with `imported` overrides, without mutating `live`.
pub fn getting_started_state<S: SettingsStorage>(
    live: &Settings<S>,
    lists: &OptionsLists,
    imported: &BTreeMap<String, SettingValue>,
) -> OptionsState {
    let mut copy = Settings::new(MemoryStorage::default());
    let _ = copy.set(
        "audio.outputDeviceName",
        live.value("audio.outputDeviceName"),
    );
    for &id in GETTING_STARTED_SETTINGS {
        let _ = copy.set(id, live.value(id));
    }
    for (id, value) in imported {
        if GETTING_STARTED_SETTINGS.contains(&id.as_str()) || id == "audio.outputDeviceName" {
            let _ = copy.set(id, value.clone());
        }
    }
    let opened = open_options_dialog(&mut copy, lists).state;
    let mut state = OptionsState::new();
    for &id in GETTING_STARTED_SETTINGS {
        if let Some(value) = opened.get(id) {
            state.insert(id.to_owned(), value.clone());
        } else if id.starts_with("appearance.") {
            state.insert(id.to_owned(), copy.value(id));
        }
    }
    state
}

/// Returns the Getting Started page ID (`language`, `look`, `media`, `editing`, `ai`, or `updates`) owning `setting`.
pub fn getting_started_page_of(setting: &str) -> &'static str {
    if setting == "program.language" {
        return "language";
    }
    if setting.starts_with("appearance.") {
        return "look";
    }
    if setting.starts_with("video.") || setting.starts_with("audio.") {
        return "media";
    }
    if setting.starts_with("ai.") {
        return "ai";
    }
    if setting.starts_with("updater.") || setting.starts_with("privacy.") {
        return "updates";
    }
    "editing"
}

/// Returns the setting IDs that Finish writes from `pages` (omitting negative choice indices so imported values remain).
pub fn getting_started_page_settings(pages: &OptionsState) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for &id in GETTING_STARTED_SETTINGS {
        let Some(value) = pages.get(id) else {
            continue;
        };
        if let SettingValue::Int(index) = value
            && *index < 0
        {
            continue;
        }
        out.insert(id.to_owned());
        if id == "audio.outputDevice" {
            out.insert("audio.outputDeviceName".to_owned());
        }
    }
    out
}
