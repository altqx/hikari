use crate::convert::convert;
use crate::hub::{Hub, WindowId};
use crate::ids;
use crate::schema::{SettingDisposition, find_setting};
use crate::value::{SettingType, SettingValue};
use std::collections::BTreeMap;

/// Appearance settings exposed on the Settings window outside `OptionsBinding`.
pub const APPEARANCE_SETTINGS: &[&str] = &[
    ids::APPEARANCE_TITLE_BAR,
    ids::APPEARANCE_THEME,
    ids::APPEARANCE_FOLLOW_SYSTEM,
    ids::APPEARANCE_AI_SIDE_BAR,
    ids::APPEARANCE_LIGHT_THEME,
    ids::APPEARANCE_DARK_THEME,
    ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME,
    ids::APPEARANCE_HIGH_CONTRAST_DARK_THEME,
    ids::APPEARANCE_ACCENTS,
    ids::APPEARANCE_COLOURS,
    ids::APPEARANCE_ICON_THEME,
];

/// What the user trusts on this computer. Settings from elsewhere can only take from it.
pub const GIVEN_HERE_ONLY: [&str; 2] = [ids::TRUST_FOLDERS, ids::TRUST_HSS_LUA];

/// List settings carried directly by the Settings window snapshot.
pub const EXTRA_DIALOG_SETTINGS: &[&str] = &[
    ids::NOTICES_HIDDEN_QUESTIONS,
    ids::AUTOMATION_DIALOG_ANSWERS,
    ids::TRUST_FOLDERS,
    ids::PRIVACY_DISCORD_ACTIVITIES,
    ids::AI_AGENTS_CUSTOM,
];

pub fn valid_ai_sidebar_edge(edge: &str) -> bool {
    matches!(edge, "start" | "end")
}

pub fn valid_title_bar(value: &str) -> bool {
    matches!(value, "auto" | "system" | "custom")
}

/// Validates an appearance setting write before applying it from the Settings dialog.
pub fn valid_appearance_value(id: &str, value: &SettingValue) -> bool {
    match id {
        ids::APPEARANCE_TITLE_BAR => matches!(value, SettingValue::Text(s) if valid_title_bar(s)),
        ids::APPEARANCE_AI_SIDE_BAR => {
            matches!(value, SettingValue::Text(s) if valid_ai_sidebar_edge(s))
        }
        ids::APPEARANCE_FOLLOW_SYSTEM => matches!(value, SettingValue::Bool(_)),
        ids::APPEARANCE_ACCENTS | ids::APPEARANCE_COLOURS => {
            matches!(value, SettingValue::List(_))
        }
        ids::APPEARANCE_THEME
        | ids::APPEARANCE_LIGHT_THEME
        | ids::APPEARANCE_DARK_THEME
        | ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME
        | ids::APPEARANCE_HIGH_CONTRAST_DARK_THEME
        | ids::APPEARANCE_ICON_THEME => matches!(value, SettingValue::Text(s) if !s.is_empty()),
        _ => false,
    }
}

/// Captures the Settings window's extra appearance and list settings for `window`.
pub fn settings_window_extras(hub: &Hub, window: WindowId) -> BTreeMap<String, SettingValue> {
    let mut out = BTreeMap::new();
    for &id in APPEARANCE_SETTINGS
        .iter()
        .chain(EXTRA_DIALOG_SETTINGS.iter())
    {
        out.insert(id.to_owned(), hub.value_by_id(id, window));
    }
    out
}

/// Applies validated Settings window values onto `hub`, optionally resetting all settings first.
pub fn apply_settings_batch(
    hub: &mut Hub,
    values: &BTreeMap<String, SettingValue>,
    reset_all: bool,
) -> Vec<&'static str> {
    if reset_all {
        hub.reset_all();
    }
    let mut written = Vec::new();
    for &id in APPEARANCE_SETTINGS {
        let Some(value) = values.get(id) else {
            continue;
        };
        if !valid_appearance_value(id, value) {
            continue;
        }
        if hub.value_by_id(id, WindowId(0)) != *value
            && hub.set(id, value.clone()).is_ok()
            && let Some(def) = find_setting(id)
        {
            written.push(def.id);
        }
    }

    for &id in &[
        ids::NOTICES_HIDDEN_QUESTIONS,
        ids::PRIVACY_DISCORD_ACTIVITIES,
        ids::AI_AGENTS_CUSTOM,
    ] {
        if let Some(value) = values.get(id)
            && let SettingValue::List(list) = convert(value, SettingType::StringList)
            && hub.list(id, WindowId(0)) != list
            && hub.set(id, list).is_ok()
            && let Some(def) = find_setting(id)
        {
            written.push(def.id);
        }
    }

    if let Some(value) = values.get("automation.dialogAnswers")
        && let SettingValue::List(list) = convert(value, SettingType::StringList)
        && list.is_empty()
        && !hub.list("automation.dialogAnswers", WindowId(0)).is_empty()
        && hub
            .set("automation.dialogAnswers", Vec::<String>::new())
            .is_ok()
        && let Some(def) = find_setting("automation.dialogAnswers")
    {
        written.push(def.id);
    }

    for id in GIVEN_HERE_ONLY {
        if let Some(value) = values.get(id)
            && let SettingValue::List(mut list) = convert(value, SettingType::StringList)
        {
            let kept = hub.list(id, WindowId(0));
            list.retain(|trusted| kept.contains(trusted));
            if list != kept
                && hub.set(id, list).is_ok()
                && let Some(def) = find_setting(id)
            {
                written.push(def.id);
            }
        }
    }

    for (id, value) in values {
        if APPEARANCE_SETTINGS.contains(&id.as_str())
            || EXTRA_DIALOG_SETTINGS.contains(&id.as_str())
            || GIVEN_HERE_ONLY.contains(&id.as_str())
        {
            continue;
        }
        let Some(def) = find_setting(id) else {
            continue;
        };
        if def.disposition == SettingDisposition::Excluded {
            continue;
        }
        let typed = convert(value, def.setting_type);
        if hub.value_by_id(def.id, WindowId(0)) != typed && hub.set(def.id, typed).is_ok() {
            written.push(def.id);
        }
    }

    written
}
