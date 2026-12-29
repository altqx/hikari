use hikari_hotkeys::{
    changes_repository, hotkey_actions, hotkey_id_of, hotkey_name, hotkey_window_of,
    is_retired_hotkey,
};
use serde_json::{Map, Value, json};

use crate::host::{
    APP_SETTINGS, ApiHost, MacroInfo, MacroRequest, MacroStart, PanelHost, PanelState, PluginRun,
    SettingInfo, SettingRefusal,
};
use crate::karaoke_ops::check_macro_may_run;
use crate::plugin_ops::{plugin_command_disabled, via_of};
use crate::registry::{
    ApiError, ApiResult, Caller, err, err_with, errors, fail, fail_with, panel_json, project_json,
};

const AI_EXCLUDE_SETTING: &str = "ai.exclude";
const SENDS_WITHOUT_ASKING: [&str; 3] = [
    "source_control.amend",
    "source_control.commit_and_push",
    "source_control.push",
];
const USER_ONLY_COMMANDS: [&str; 2] = ["GLOBAL_KEEP_AI_CHANGE", "GLOBAL_KEEP_ALL_AI_CHANGES"];

pub(crate) fn op_project_info(host: &ApiHost<'_>) -> ApiResult {
    Ok(json!({ "project": project_json(host) }))
}

fn macro_command(info: &MacroInfo) -> String {
    format!("macro:{}:{}", info.file, info.ordinal)
}

fn plugin_command(plugin: &str, command: &str) -> String {
    format!("plugin.{plugin}.{command}")
}

fn command_entry(
    command: &str,
    name: &str,
    window: &str,
    keys: &[String],
    kind: &str,
    disabled: Option<&str>,
) -> Value {
    let mut entry = json!({
        "command": command,
        "name": name,
        "window": window,
        "enabled": disabled.is_none(),
        "keys": keys,
        "kind": kind,
    });
    if let Some(reason) = disabled.filter(|reason| !reason.is_empty()) {
        entry["disabledReason"] = json!(reason);
    }
    entry
}

pub(crate) fn op_commands_list(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(commands) = host.commands.as_deref() else {
        return fail(errors::UNAVAILABLE, "No commands are available.");
    };
    let window = params.get("window").and_then(Value::as_str);
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let matches = |command: &str, name: &str| {
        command.to_ascii_lowercase().contains(&query) || name.to_ascii_lowercase().contains(&query)
    };

    let mut list = Vec::new();
    let mut actions: Vec<_> = hotkey_actions().iter().collect();
    actions.sort_by_key(|action| action.id);
    for action in actions {
        let Some(name) = hotkey_name(action.id).filter(|_| !is_retired_hotkey(action.id)) else {
            continue;
        };
        let window_name = hotkey_window_of(action.id)
            .display_name()
            .to_ascii_lowercase();
        if window.is_some_and(|window| window != window_name) || !matches(action.symbol, name) {
            continue;
        }
        if let Some(state) = commands.state(action.symbol) {
            list.push(command_entry(
                action.symbol,
                name,
                &window_name,
                &state.keys,
                "hotkey",
                (!state.enabled).then_some(&state.disabled_reason),
            ));
        }
    }
    if window.is_none_or(|window| window == "global") {
        for info in host
            .automation
            .as_deref()
            .into_iter()
            .flat_map(|a| a.macros())
        {
            let command = macro_command(&info);
            if !matches(&command, &info.macro_name) {
                continue;
            }
            let disabled = (!info.enabled).then_some(info.disabled_reason.as_str());
            let mut entry =
                command_entry(&command, &info.macro_name, "global", &[], "macro", disabled);
            entry["file"] = json!(info.file);
            entry["macro"] = json!(info.macro_name);
            list.push(entry);
        }
        for plugin in host
            .plugins
            .as_deref()
            .into_iter()
            .flat_map(|p| p.plugins())
        {
            for info in &plugin.commands {
                let command = plugin_command(&plugin.id, &info.id);
                if matches(&command, &info.title) {
                    let disabled = (!info.enabled).then_some(info.disabled_reason.as_str());
                    list.push(command_entry(
                        &command,
                        &info.title,
                        "global",
                        &[],
                        "plugin",
                        disabled,
                    ));
                }
            }
        }
    }
    Ok(json!({ "commands": list }))
}

fn no_command(command: &str) -> ApiResult {
    fail_with(
        errors::NOT_FOUND,
        format!("No command is named \"{command}\"."),
        json!({ "command": command }),
    )
}

fn disabled(reason: &str, otherwise: &str) -> ApiResult {
    fail_with(
        errors::REFUSED,
        if reason.is_empty() { otherwise } else { reason },
        json!({ "reason": "disabled" }),
    )
}

fn not_run() -> ApiResult {
    fail_with(
        errors::REFUSED,
        "The command did not run.",
        json!({ "reason": "not_run" }),
    )
}

fn run_macro(host: &mut ApiHost<'_>, command: &str) -> ApiResult {
    let Some(info) = host.automation.as_deref().and_then(|automation| {
        automation
            .macros()
            .into_iter()
            .find(|info| macro_command(info) == command)
    }) else {
        return no_command(command);
    };
    if !info.enabled {
        return disabled(&info.disabled_reason, "The macro is disabled.");
    }
    check_macro_may_run(host, &info.file)?;
    let request = MacroRequest {
        file: info.file,
        macro_name: info.macro_name,
        ..MacroRequest::default()
    };
    let Some(automation) = host.automation.as_deref_mut() else {
        return no_command(command);
    };
    match automation.start_macro(request) {
        Ok(_) => Ok(json!({ "command": command, "ran": true })),
        Err(MacroStart::Busy) => fail(
            errors::BUSY,
            "Another macro is running; try again when it ends.",
        ),
        Err(_) => not_run(),
    }
}

fn run_plugin_command(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    command: &str,
    plugin: &str,
    name: &str,
) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return no_command(command);
    };
    if caller.plugin_id() == Some(plugin) {
        return fail_with(
            errors::REFUSED,
            "A plugin can't run its own command through commands.run.",
            json!({ "reason": "self" }),
        );
    }
    match plugins.run(plugin, name, via_of(caller)) {
        PluginRun::Ran => Ok(json!({ "command": command, "ran": true })),
        PluginRun::Disabled => plugin_command_disabled(plugins, plugin, name),
        PluginRun::NotRunning => disabled("", "The plugin isn't running."),
        PluginRun::NotInstalled | PluginRun::UnknownCommand => no_command(command),
    }
}

pub(crate) fn op_commands_run(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.commands.is_none() {
        return fail(errors::UNAVAILABLE, "No commands are available.");
    }
    let command = params["command"].as_str().unwrap_or_default();
    if command.starts_with("macro:") {
        return run_macro(host, command);
    }
    if let Some(rest) = command.strip_prefix("plugin.") {
        return match rest
            .rsplit_once('.')
            .filter(|(plugin, _)| !plugin.is_empty())
        {
            Some((plugin, name)) => run_plugin_command(host, caller, command, plugin, name),
            None => no_command(command),
        };
    }
    if USER_ONLY_COMMANDS.contains(&command) {
        return fail_with(
            errors::REFUSED,
            "Only the user can keep AI changes.",
            json!({ "reason": "user_only" }),
        );
    }
    if caller.is_plugin() && !caller.vcs_write && changes_repository(command) {
        return fail(
            errors::NOT_GRANTED,
            "Only a plugin with vcs.write may change the Git repository.",
        );
    }
    if caller.is_plugin() && SENDS_WITHOUT_ASKING.contains(&command) {
        return fail_with(
            errors::REFUSED,
            "A plugin commits and pushes with vcs.commit and vcs.push, which ask the user.",
            json!({ "reason": "user_only" }),
        );
    }
    let commands = host
        .commands
        .as_deref_mut()
        .filter(|_| hotkey_id_of(command).is_some_and(|id| !is_retired_hotkey(id)));
    let Some((commands, state)) = commands.and_then(|commands| {
        let state = commands.state(command)?;
        Some((commands, state))
    }) else {
        return no_command(command);
    };
    if !state.enabled {
        return disabled(&state.disabled_reason, "The command is disabled.");
    }
    if !commands.run(command) {
        return not_run();
    }
    Ok(json!({ "command": command, "ran": true }))
}

pub(crate) fn op_panels_list(host: &ApiHost<'_>) -> ApiResult {
    let Some(panels) = host.panels.as_deref() else {
        return fail(errors::UNAVAILABLE, "No panels are available.");
    };
    let panels: Vec<Value> = panels.panels().iter().map(panel_json).collect();
    Ok(json!({ "panels": panels }))
}

fn panel_named(panels: &dyn PanelHost, id: &str) -> Option<PanelState> {
    panels.panels().into_iter().find(|panel| panel.id == id)
}

fn change_panel(
    host: &mut ApiHost<'_>,
    params: &Value,
    change: impl FnOnce(&mut dyn PanelHost, &str) -> bool,
) -> ApiResult {
    let Some(panels) = host.panels.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "No panels are available.");
    };
    let id = params["panel"].as_str().unwrap_or_default();
    let changed = panel_named(panels, id).is_some() && change(panels, id);
    match panel_named(panels, id).filter(|_| changed) {
        Some(panel) => Ok(panel_json(&panel)),
        None => fail_with(
            errors::NOT_FOUND,
            format!("No panel is named \"{id}\"."),
            json!({ "panel": id }),
        ),
    }
}

pub(crate) fn op_panels_set_open(host: &mut ApiHost<'_>, params: &Value, open: bool) -> ApiResult {
    change_panel(host, params, |panels, id| panels.set_open(id, open))
}

pub(crate) fn op_panels_focus(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    change_panel(host, params, |panels, id| panels.focus(id))
}

fn kept_from(caller: &Caller, key: &str) -> bool {
    caller.reviewed && (key.starts_with("privacy.") || key.starts_with("recent."))
}

fn no_settings() -> ApiResult {
    fail(errors::UNAVAILABLE, "No settings are available.")
}

fn no_setting(key: &str) -> Box<ApiError> {
    err_with(
        errors::NOT_FOUND,
        format!("No setting is named \"{key}\"."),
        json!({ "setting": key }),
    )
}

fn private(key: &str, message: String) -> Box<ApiError> {
    err_with(
        errors::REFUSED,
        message,
        json!({ "setting": key, "reason": "private" }),
    )
}

fn secret_refused(key: &str) -> Box<ApiError> {
    private(
        key,
        format!("\"{key}\" is a secret; only its plugin reads it."),
    )
}

fn kept_private(verb: &str, key: &str) -> Box<ApiError> {
    private(
        key,
        format!("AI callers can't {verb} \"{key}\": privacy.* and recent.* settings stay private."),
    )
}

pub(crate) fn op_settings_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(settings) = host.settings.as_deref() else {
        return no_settings();
    };
    let prefix = params
        .get("prefix")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let list: Vec<Value> = settings
        .list()
        .into_iter()
        .filter(|s| !s.secret && s.key.starts_with(prefix) && !kept_from(caller, &s.key))
        .map(|s| {
            let mut entry = json!({
                "setting": s.key,
                "type": s.setting_type,
                "scope": s.scope,
                "default": s.default_value,
                "value": s.value,
                "source": s.source,
                "projectable": s.projectable,
            });
            if !s.title.is_empty() || s.source != APP_SETTINGS {
                entry["title"] = json!(s.title);
            }
            entry
        })
        .collect();
    Ok(json!({ "settings": list }))
}

pub(crate) fn op_settings_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(settings) = host.settings.as_deref() else {
        return no_settings();
    };
    let mut values = Map::new();
    for key in params["settings"].as_array().into_iter().flatten() {
        let key = key.as_str().unwrap_or_default();
        let setting = settings.find(key).ok_or_else(|| no_setting(key))?;
        if setting.secret {
            return Err(secret_refused(key));
        }
        if kept_from(caller, key) {
            return Err(kept_private("read", key));
        }
        values.insert(key.to_owned(), setting.value);
    }
    Ok(json!({ "values": values }))
}

fn fits_type(value: &Value, setting_type: &str) -> bool {
    match setting_type {
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "string" => value.is_string(),
        "stringList" => value
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_string)),
        _ => false,
    }
}

fn bad_value(why: &str) -> Box<ApiError> {
    err_with(
        errors::INVALID_PARAMS,
        format!("Parameter /value: {why}"),
        json!({ "pointer": "/value" }),
    )
}

fn check_app_setting(
    caller: &Caller,
    setting: &SettingInfo,
    value: &Value,
) -> Result<(), Box<ApiError>> {
    let key = setting.key.as_str();
    if caller.reviewed && key == AI_EXCLUDE_SETTING {
        return Err(private(
            key,
            "AI callers can't change ai.exclude; only the user decides what is never sent."
                .to_owned(),
        ));
    }
    if kept_from(caller, key) {
        return Err(kept_private("change", key));
    }
    if setting.user_only {
        return Err(err_with(
            errors::REFUSED,
            format!("Only the user can change \"{key}\", in Settings."),
            json!({ "setting": key, "reason": "user_only" }),
        ));
    }
    if !fits_type(value, &setting.setting_type) {
        return Err(bad_value(&format!("expected {}.", setting.setting_type)));
    }
    Ok(())
}

pub(crate) fn op_settings_set(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(settings) = host.settings.as_deref_mut() else {
        return no_settings();
    };
    let key = params["setting"].as_str().unwrap_or_default();
    let value = &params["value"];
    let setting = settings.find(key).ok_or_else(|| no_setting(key))?;
    if setting.secret {
        return Err(secret_refused(key));
    }
    if setting.source == APP_SETTINGS {
        check_app_setting(caller, &setting, value)?;
    }
    settings.set(key, value).map_err(|refusal| match refusal {
        SettingRefusal::Invalid(why) => bad_value(&why),
        SettingRefusal::Refused => err_with(
            errors::REFUSED,
            "The setting cannot be changed.",
            json!({ "reason": "refused" }),
        ),
    })?;
    let now = settings.find(key).ok_or_else(|| no_setting(key))?;
    Ok(json!({ "setting": key, "value": now.value }))
}

pub(crate) fn op_settings_open(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let settings = host
        .settings
        .as_deref_mut()
        .ok_or_else(|| err(errors::UNAVAILABLE, "The Settings window isn't available."))?;
    let key = params
        .get("setting")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !key.is_empty() {
        settings.find(key).ok_or_else(|| no_setting(key))?;
        if kept_from(caller, key) {
            return Err(kept_private("open", key));
        }
    }
    let project = params.get("scope").and_then(Value::as_str) == Some("project");
    settings.open(key, project);
    Ok(json!({ "opened": true }))
}
