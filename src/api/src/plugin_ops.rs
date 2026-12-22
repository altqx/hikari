use serde::Serialize;
use serde_json::{Value, json};

use crate::formats::all_formats;
use crate::host::{
    ApiHost, PluginFile, PluginHost, PluginReview, PluginRun, StatusItemChange, StatusItemSet,
};
use crate::registry::{API_VERSION, Api, ApiError, ApiResult, Caller, errors, fail, fail_with};
use crate::schema::parse_strict_json;

const MAX_PACKAGE_TEXT: usize = 1024 * 1024;

fn no_plugins() -> ApiResult {
    fail(errors::UNAVAILABLE, "Plugins are not available.")
}

fn not_installed(plugin: &str) -> ApiResult {
    fail_with(
        errors::NOT_FOUND,
        format!("No plugin \"{plugin}\" is installed."),
        json!({ "plugin": plugin }),
    )
}

fn tier_name(full_trust: bool) -> &'static str {
    if full_trust {
        "unrestricted"
    } else {
        "restricted"
    }
}

/// A plugin handler's `context.via` for this caller.
pub(crate) fn via_of(caller: &Caller) -> &'static str {
    if caller.reviewed { "ai" } else { "api" }
}

/// Refused as disabled, with the reason `commands.list` gives the plugin command.
pub(crate) fn plugin_command_disabled(
    plugins: &dyn PluginHost,
    plugin: &str,
    command: &str,
) -> ApiResult {
    let reason = plugins
        .plugins()
        .into_iter()
        .filter(|p| p.id == plugin)
        .flat_map(|p| p.commands)
        .find(|c| c.id == command && !c.disabled_reason.is_empty())
        .map_or_else(
            || "The command is disabled.".to_owned(),
            |c| c.disabled_reason,
        );
    fail_with(errors::REFUSED, reason, json!({ "reason": "disabled" }))
}

pub(crate) fn op_plugins_list(host: &ApiHost<'_>) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref() else {
        return no_plugins();
    };
    let out: Vec<Value> = plugins
        .plugins()
        .into_iter()
        .map(|p| {
            let commands: Vec<Value> = p
                .commands
                .iter()
                .map(
                    |c| json!({ "command": format!("plugin.{}.{}", p.id, c.id), "title": c.title }),
                )
                .collect();
            json!({
                "id": p.id,
                "name": p.name,
                "version": p.version,
                "description": p.description,
                "source": p.source,
                "signed": p.signed,
                "enabled": p.enabled,
                "tier": tier_name(p.full_trust),
                "revoked": p.revoked,
                "commands": commands,
            })
        })
        .collect();
    Ok(json!({ "plugins": out }))
}

pub(crate) fn op_plugins_manifest(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref() else {
        return no_plugins();
    };
    let id = params["plugin"].as_str().unwrap_or("");
    let Some(text) = plugins.manifest(id) else {
        return not_installed(id);
    };
    let Ok(manifest) = parse_strict_json(&text) else {
        return fail_with(
            errors::REFUSED,
            "The plugin's hikari-plugin.json is not JSON.",
            json!({ "reason": "unreadable" }),
        );
    };
    Ok(json!({ "plugin": id, "manifest": manifest }))
}

fn lua_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn template_main(commands: &Value) -> String {
    commands
        .as_array()
        .into_iter()
        .flatten()
        .map(|command| {
            let id = lua_string(command["id"].as_str().unwrap_or(""));
            let title = lua_string(&format!("{}: ", command["title"].as_str().unwrap_or("")));
            format!(
                "hikari.commands.register({id}, function()\n    \
                 local info = hikari.call(\"documents.get\", {{}})\n    \
                 hikari.notify({title} .. info.title .. \" has \" .. info.lineCount .. \" lines.\")\n\
                 end)\n"
            )
        })
        .collect()
}

#[derive(Serialize)]
struct Contributes<'a> {
    commands: &'a Value,
}

#[derive(Serialize)]
struct ScaffoldManifest<'a> {
    id: &'a Value,
    name: &'a Value,
    version: &'a str,
    api: i64,
    main: &'a str,
    authors: [&'a str; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tier: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    permissions: Option<&'a Value>,
    contributes: Contributes<'a>,
}

fn scaffold_manifest<'a>(caller: &'a Caller, params: &'a Value) -> ScaffoldManifest<'a> {
    let text = |key: &str| params.get(key).and_then(Value::as_str);
    ScaffoldManifest {
        id: &params["plugin"],
        name: &params["name"],
        version: text("version").unwrap_or("0.1.0"),
        api: API_VERSION,
        main: "main.lua",
        authors: [if caller.label.is_empty() {
            "HikariSub AI"
        } else {
            caller.label.as_str()
        }],
        description: params.get("description"),
        tier: text("tier").filter(|tier| *tier == "unrestricted"),
        permissions: params.get("permissions"),
        contributes: Contributes {
            commands: &params["commands"],
        },
    }
}

pub(crate) fn op_plugins_scaffold(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return no_plugins();
    };
    let manifest = scaffold_manifest(caller, params);
    let (Ok(manifest_text), Ok(manifest)) = (
        serde_json::to_string_pretty(&manifest),
        serde_json::to_value(&manifest),
    ) else {
        return fail(errors::INVALID_PARAMS, "The manifest cannot be written.");
    };
    let main = match params.get("code").and_then(Value::as_str) {
        Some(code) => code.to_owned(),
        None => template_main(&params["commands"]),
    };
    let mut files = vec![
        PluginFile {
            path: "hikari-plugin.json".to_owned(),
            content: manifest_text + "\n",
        },
        PluginFile {
            path: "main.lua".to_owned(),
            content: main,
        },
    ];
    for more in params
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let path = more["path"].as_str().unwrap_or("");
        if files.iter().any(|known| known.path == path) {
            return fail_with(
                errors::INVALID_PARAMS,
                format!("Two files are named {path}."),
                json!({ "path": path }),
            );
        }
        files.push(PluginFile {
            path: path.to_owned(),
            content: more["text"].as_str().unwrap_or("").to_owned(),
        });
    }
    if files.iter().map(|f| f.content.len()).sum::<usize>() > MAX_PACKAGE_TEXT {
        return fail(errors::INVALID_PARAMS, "The plugin is larger than 1 MiB.");
    }
    let id = params["plugin"].as_str().unwrap_or("");
    let made = match plugins.scaffold(id, &files) {
        Ok(made) => made,
        Err(why) => return fail(errors::INVALID_PARAMS, why),
    };
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    Ok(json!({
        "plugin": id,
        "folder": made.folder,
        "package": made.package,
        "files": paths,
        "manifest": manifest,
    }))
}

fn package_of(
    api: &Api,
    plugins: &dyn PluginHost,
    caller: &Caller,
    params: &Value,
) -> Result<String, Box<ApiError>> {
    if let Some(handle) = params.get("file").and_then(Value::as_str) {
        return api
            .granted_path(&caller.id, handle)
            .map(str::to_owned)
            .ok_or_else(|| {
                Box::new(ApiError::with_data(
                    errors::NOT_GRANTED,
                    format!("No file \"{handle}\" was granted to this caller; see files.list."),
                    json!({ "file": handle }),
                ))
            });
    }
    let plugin = params["plugin"].as_str().unwrap_or("");
    plugins.scaffolded_package(plugin).ok_or_else(|| {
        Box::new(ApiError::with_data(
            errors::NOT_FOUND,
            format!("Nothing was scaffolded as \"{plugin}\"; plugins.scaffold makes it."),
            json!({ "plugin": plugin }),
        ))
    })
}

fn review_json(review: PluginReview) -> Value {
    let files: Vec<Value> = review
        .files
        .into_iter()
        .map(|f| json!({ "path": f.path, "text": f.content }))
        .collect();
    json!({
        "plugin": review.id,
        "name": review.name,
        "version": review.version,
        "change": review.change,
        "installedVersion": review.installed_version,
        "tier": tier_name(review.full_trust),
        "needsRetrust": review.needs_retrust,
        "keyId": review.key_id,
        "pinnedKeyId": review.pinned_key_id,
        "permissions": review.permissions,
        "commands": review.commands,
        "files": files,
        "digest": review.digest,
    })
}

pub(crate) fn op_plugins_review(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return no_plugins();
    };
    let package = package_of(api, plugins, caller, params)?;
    match plugins.review(&package) {
        Ok(review) => Ok(review_json(review)),
        Err(why) => fail_with(errors::REFUSED, why, json!({ "reason": "not_installable" })),
    }
}

pub(crate) fn op_plugins_install(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if caller.approved_package.is_empty() {
        return fail(
            errors::NOT_GRANTED,
            "Only a plugin the user approved in HikariSub installs.",
        );
    }
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return no_plugins();
    };
    let package = package_of(api, plugins, caller, params)?;
    match plugins.install(&package, &caller.approved_package) {
        Ok(review) => {
            let mut out = review_json(review);
            out["installed"] = Value::Bool(true);
            Ok(out)
        }
        Err(why) => fail_with(errors::REFUSED, why, json!({ "reason": "not_installed" })),
    }
}

pub(crate) fn op_plugins_run(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return no_plugins();
    };
    let plugin = params["plugin"].as_str().unwrap_or("");
    let command = params["command"].as_str().unwrap_or("");
    match plugins.run(plugin, command, via_of(caller)) {
        PluginRun::Ran => Ok(json!({ "ran": true })),
        PluginRun::Disabled => plugin_command_disabled(plugins, plugin, command),
        PluginRun::NotInstalled => not_installed(plugin),
        PluginRun::UnknownCommand => fail_with(
            errors::NOT_FOUND,
            format!("The plugin has no command \"{command}\"; plugins.list gives its commands."),
            json!({ "command": command }),
        ),
        PluginRun::NotRunning => fail_with(
            errors::REFUSED,
            "The plugin isn't running; it may be off in Plugins.",
            json!({ "reason": "not_running" }),
        ),
    }
}

pub(crate) fn op_status_items_set(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(plugin) = caller.plugin_id() else {
        return fail_with(
            errors::NOT_GRANTED,
            "Only plugins have status bar items.",
            json!({}),
        );
    };
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return no_plugins();
    };
    let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_owned);
    let item = params["item"].as_str().unwrap_or("");
    let change = StatusItemChange {
        id: item.to_owned(),
        text: text("text"),
        icon: text("icon"),
        tooltip: text("tooltip"),
        tone: text("tone"),
        visible: params.get("visible").and_then(Value::as_bool),
    };
    match plugins.set_status_item(plugin, &change) {
        StatusItemSet::Set => Ok(json!({ "item": item })),
        StatusItemSet::UnknownItem => fail_with(
            errors::NOT_FOUND,
            format!("The plugin declares no status item \"{item}\"."),
            json!({ "item": item }),
        ),
        StatusItemSet::Empty => fail_with(
            errors::INVALID_PARAMS,
            "A status item needs text, an icon or both.",
            json!({ "item": item }),
        ),
        StatusItemSet::NotRunning => fail_with(
            errors::REFUSED,
            "The plugin isn't running.",
            json!({ "reason": "not_running" }),
        ),
    }
}

pub(crate) fn op_formats_list(host: &ApiHost<'_>) -> ApiResult {
    let out: Vec<Value> = all_formats(host)
        .into_iter()
        .map(|f| {
            let mut obj = json!({
                "id": f.id,
                "title": f.name,
                "extensions": f.extensions,
                "import": f.can_import,
                "export": f.can_export,
            });
            if !f.plugin.is_empty() {
                obj["plugin"] = Value::String(f.plugin);
            }
            obj
        })
        .collect();
    Ok(json!({ "formats": out }))
}
