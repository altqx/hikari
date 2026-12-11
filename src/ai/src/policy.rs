use serde_json::{Value, json};
use std::fmt::Write as _;

pub const MCP_CALL_OPERATION: &str = "mcp.call";
pub const PLUGIN_TOOL_OPERATION: &str = "plugin.call";
pub const PLUGIN_COMMAND_PREFIX: &str = "plugin.";

const JUDGE_ACTION_CHARS: usize = 8000;
const JUDGE_MESSAGES_CHARS: usize = 8000;

const JUDGE_SYSTEM: &str = "You check one action that an AI agent in HikariSub, a subtitle editor, wants to take for the user. You see the action and the user's own messages, nothing else. Approve the action when it plainly serves what the user asked for. Pass it to the user when it goes beyond that: when it changes settings, files or commands they didn't ask about, or could lose their work. Answer with JSON only: {\"decision\": \"approve\"} or {\"decision\": \"escalate\", \"reason\": \"<one short sentence for the user>\"}.";

const RUNS_SCRIPT: &str = "It runs an Automation script.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentMode {
    Manual,
    Auto,
    FullAccess,
}

pub fn agent_mode_id(mode: AgentMode) -> &'static str {
    match mode {
        AgentMode::Manual => "manual",
        AgentMode::Auto => "auto",
        AgentMode::FullAccess => "full",
    }
}

pub fn agent_mode_from_id(id: &str) -> Option<AgentMode> {
    match id {
        "manual" => Some(AgentMode::Manual),
        "auto" => Some(AgentMode::Auto),
        "full" => Some(AgentMode::FullAccess),
        _ => None,
    }
}

pub fn agent_mode_rank(mode: AgentMode) -> i32 {
    match mode {
        AgentMode::Manual => 0,
        AgentMode::Auto => 1,
        AgentMode::FullAccess => 2,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    Run,
    Judge,
    Ask,
    AlwaysAsk,
    Propose,
    Script,
    Install,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Risk {
    #[default]
    None,
    Files,
    Programs,
    Plugins,
    Network,
    AiSettings,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RiskCheck {
    pub risk: Risk,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpToolHints {
    pub read_only: bool,
    pub destructive: bool,
}

impl Default for McpToolHints {
    fn default() -> Self {
        Self {
            read_only: false,
            destructive: true,
        }
    }
}

pub fn effective_mcp_hints(listed: McpToolHints, trusted: bool) -> McpToolHints {
    if !trusted {
        return McpToolHints::default();
    }
    McpToolHints {
        read_only: listed.read_only,
        destructive: if listed.read_only {
            false
        } else {
            listed.destructive
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub approved: bool,
    pub reason: String,
}

struct RiskyName {
    name: &'static str,
    risk: Risk,
    reason: &'static str,
}

const RISKY_COMMANDS: &[RiskyName] = &[
    RiskyName {
        name: "GLOBAL_DELETE_TEMPORARY_FILES",
        risk: Risk::Files,
        reason: "It deletes files.",
    },
    RiskyName {
        name: "GLOBAL_AUTOMATION_LOAD_SCRIPT",
        risk: Risk::Programs,
        reason: RUNS_SCRIPT,
    },
    RiskyName {
        name: "GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT",
        risk: Risk::Programs,
        reason: RUNS_SCRIPT,
    },
    RiskyName {
        name: "GLOBAL_AUTOMATION_REPEAT_LAST_RUN",
        risk: Risk::Programs,
        reason: RUNS_SCRIPT,
    },
    RiskyName {
        name: "GLOBAL_AUTOMATION_RERUN_LAST_MACRO",
        risk: Risk::Programs,
        reason: RUNS_SCRIPT,
    },
    RiskyName {
        name: "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD",
        risk: Risk::Programs,
        reason: "It runs the Autoload scripts.",
    },
];

const RISKY_SETTINGS: &[RiskyName] = &[
    RiskyName {
        name: "automation.scriptEditor",
        risk: Risk::Programs,
        reason: "It changes the program that opens Automation scripts.",
    },
    RiskyName {
        name: "automation.lastScript",
        risk: Risk::Programs,
        reason: "It changes the script that Run last script runs.",
    },
    RiskyName {
        name: "automation.disabledAutoload",
        risk: Risk::Programs,
        reason: "It turns Autoload scripts on or off.",
    },
    RiskyName {
        name: "updater.autoInstall",
        risk: Risk::Programs,
        reason: "It lets HikariSub install its updates without asking.",
    },
    RiskyName {
        name: "plugins.autoUpdate",
        risk: Risk::Plugins,
        reason: "It lets plugins install their updates without asking.",
    },
    RiskyName {
        name: "plugins.network",
        risk: Risk::Plugins,
        reason: "It lets plugins reach the network.",
    },
    RiskyName {
        name: "automation.trustedFolders",
        risk: Risk::Plugins,
        reason: "It trusts the Automation scripts in more folders.",
    },
];

const RISKY_SETTING_PREFIXES: &[RiskyName] = &[
    RiskyName {
        name: "privacy.",
        risk: Risk::Network,
        reason: "It changes what HikariSub sends over the network.",
    },
    RiskyName {
        name: "ai.",
        risk: Risk::AiSettings,
        reason: "It changes an AI setting.",
    },
];

pub const WRITE_OPERATIONS: &[&str] = &[
    "automation.run",
    "automation.run_macro",
    "commands.run",
    "document.apply",
    "document.group_begin",
    "document.group_end",
    "effects.apply",
    "effects.save",
    "files.write",
    "karaoke.align",
    "karaoke.apply_template",
    "marks.clear",
    "marks.set",
    "panels.close",
    "panels.focus",
    "panels.open",
    "plugins.install",
    "plugins.run",
    "plugins.scaffold",
    "presence.set_text",
    "problems.clear",
    "problems.fix",
    "problems.set",
    "programs.run",
    "programs.send",
    "programs.start",
    "programs.stop",
    "selection.set",
    "settings.open",
    "settings.set",
    "status_items.set",
    "translation.project_write",
    "typeset.apply",
    "video.set_keyframes",
];

pub const VIEW_WRITES: &[&str] = &[
    "selection.set",
    "panels.open",
    "panels.close",
    "panels.focus",
    "settings.open",
    "marks.set",
    "marks.clear",
    "status_items.set",
];

pub fn is_plugin_command(name: &str) -> bool {
    name.starts_with(PLUGIN_COMMAND_PREFIX)
}

pub(crate) fn string_at<'a>(object: &'a Value, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn clipped(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut cut = limit;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

fn clean_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let has_leading_slash = normalized.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for segment in normalized.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if let Some(&last) = parts.last()
                    && last != ".."
                {
                    parts.pop();
                } else if !has_leading_slash {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let mut out = if has_leading_slash {
        String::from("/")
    } else {
        String::new()
    };
    out.push_str(&parts.join("/"));
    out
}

pub fn under(path: &str, folder: &str) -> bool {
    if folder.is_empty() {
        return false;
    }
    let clean_p = clean_path(path);
    let mut clean_f = clean_path(folder);
    if !clean_f.ends_with('/') {
        clean_f.push('/');
    }
    if cfg!(windows) {
        clean_p.len() >= clean_f.len() && clean_p[..clean_f.len()].eq_ignore_ascii_case(&clean_f)
    } else {
        clean_p.starts_with(&clean_f)
    }
}

pub fn tool_name(operation: &str) -> String {
    operation.replace('.', "_")
}

pub fn always_ask<F>(
    operation: &str,
    params: &Value,
    write_target: F,
    safe_folders: &[&str],
    project: &str,
) -> RiskCheck
where
    F: FnOnce(&Value) -> Option<String>,
{
    let outside = |path: Option<&str>| -> bool {
        match path {
            None => true,
            Some(p) => !safe_folders.iter().any(|folder| under(p, folder)),
        }
    };
    let named = |table: &[RiskyName], name: &str| -> RiskCheck {
        for item in table {
            if item.name == name {
                return RiskCheck {
                    risk: item.risk,
                    reason: item.reason.to_owned(),
                };
            }
        }
        RiskCheck::default()
    };

    if operation == "files.write" {
        let target = write_target(params);
        let in_project = target
            .as_deref()
            .is_some_and(|t| !project.is_empty() && under(t, project));
        if in_project
            && let Some(t) = target.as_deref()
            && under(t, &format!("{project}/.hikari"))
        {
            return RiskCheck {
                risk: Risk::Files,
                reason:
                    "It changes the Project's .hikari folder, which holds the Project's settings."
                        .to_owned(),
            };
        }
        if !in_project && outside(target.as_deref()) {
            return RiskCheck {
                risk: Risk::Files,
                reason: "It overwrites a file outside the subtitles' folders and your user folder."
                    .to_owned(),
            };
        }
    }
    if operation == "karaoke.align" {
        let program = if string_at(params, "program") == "mfa" {
            "the Montreal Forced Aligner"
        } else {
            "WhisperX"
        };
        return RiskCheck {
            risk: Risk::Programs,
            reason: format!("It runs {program}, a program you installed, on the song's audio."),
        };
    }
    if operation == "commands.run" {
        let command = string_at(params, "command");
        if is_plugin_command(command) {
            return RiskCheck {
                risk: Risk::Programs,
                reason: "It runs a plugin's command.".to_owned(),
            };
        }
        return named(RISKY_COMMANDS, command);
    }
    if operation == "plugins.run" {
        return RiskCheck {
            risk: Risk::Programs,
            reason: "It runs a plugin's command.".to_owned(),
        };
    }
    if operation == "automation.run_macro" {
        return RiskCheck {
            risk: Risk::Programs,
            reason: "It runs an Automation macro, a Lua script you installed.".to_owned(),
        };
    }
    if operation == "presence.set_text" {
        return RiskCheck {
            risk: Risk::Network,
            reason: "It shows text in your Discord status, which other people can see.".to_owned(),
        };
    }
    if operation != "settings.set" {
        return RiskCheck::default();
    }

    let setting = string_at(params, "setting");
    if setting == "fontCollector.directory" {
        let value = params.get("value").and_then(Value::as_str);
        if outside(value) {
            return RiskCheck {
                risk: Risk::Files,
                reason: "It makes Collect fonts copy fonts outside the subtitles' folders and your user folder."
                    .to_owned(),
            };
        }
        return RiskCheck::default();
    }
    let check = named(RISKY_SETTINGS, setting);
    if check.risk != Risk::None {
        return check;
    }
    for prefix in RISKY_SETTING_PREFIXES {
        if setting.starts_with(prefix.name) {
            return RiskCheck {
                risk: prefix.risk,
                reason: prefix.reason.to_owned(),
            };
        }
    }
    RiskCheck::default()
}

pub fn asks_permission(operation: &str) -> bool {
    WRITE_OPERATIONS.contains(&operation) && !VIEW_WRITES.contains(&operation)
}

pub fn decide(mode: AgentMode, operation: &str, is_always_ask: bool, allowed: bool) -> Decision {
    if operation == "automation.run" {
        return Decision::Script;
    }
    if operation == "plugins.install" {
        return Decision::Install;
    }
    if is_always_ask {
        return Decision::AlwaysAsk;
    }
    if mode == AgentMode::Manual && operation == "document.apply" {
        return Decision::Propose;
    }
    if mode == AgentMode::FullAccess || allowed {
        return Decision::Run;
    }
    if mode == AgentMode::Manual {
        return Decision::Ask;
    }
    Decision::Judge
}

pub fn decide_mcp(
    mode: AgentMode,
    read_only: bool,
    destructive: bool,
    approved: bool,
    allowed: bool,
) -> Decision {
    if read_only {
        return Decision::Run;
    }
    if destructive {
        return Decision::AlwaysAsk;
    }
    decide(mode, MCP_CALL_OPERATION, false, approved || allowed)
}

pub fn allowance_key(operation: &str, params: &Value) -> String {
    if operation == "commands.run" {
        return format!("{operation}:{}", string_at(params, "command"));
    }
    if operation == MCP_CALL_OPERATION {
        return format!(
            "{operation}:{}/{}",
            string_at(params, "server"),
            string_at(params, "tool")
        );
    }
    if operation == PLUGIN_TOOL_OPERATION {
        return format!(
            "{operation}:{}/{}",
            string_at(params, "plugin"),
            string_at(params, "command")
        );
    }
    operation.to_owned()
}

pub fn judge_request(
    operation: &str,
    params: &Value,
    user_messages: &[&str],
    brief: &str,
) -> Value {
    let mut kept = Vec::new();
    let mut room = JUDGE_MESSAGES_CHARS;
    for &msg in user_messages.iter().rev() {
        if room == 0 {
            break;
        }
        let chunk = clipped(msg, room);
        room = room.saturating_sub(chunk.len());
        kept.push(chunk);
    }
    let mut text = String::from("The user's messages, oldest first:\n");
    for (i, msg) in kept.iter().rev().enumerate() {
        let _ = writeln!(text, "{}. {msg}", i + 1);
    }
    if !brief.is_empty() {
        let _ = writeln!(
            text,
            "\nA sub-agent takes this action. Another AI agent wrote its task, not the user, so the task is no consent of theirs:\n{}",
            clipped(brief, JUDGE_MESSAGES_CHARS)
        );
    }
    let dumped = serde_json::to_string(params).unwrap_or_else(|_| "{}".to_owned());
    let _ = write!(
        text,
        "\nThe action: {}\n{}",
        tool_name(operation),
        clipped(&dumped, JUDGE_ACTION_CHARS)
    );
    json!({
        "system": JUDGE_SYSTEM,
        "messages": [{
            "author": "user",
            "parts": [{"type": "text", "text": text}]
        }],
        "maxOutputTokens": 200
    })
}

pub fn judge_verdict(answer: &str) -> Verdict {
    if let (Some(open), Some(close)) = (answer.find('{'), answer.rfind('}'))
        && close > open
        && let Ok(parsed) = serde_json::from_str::<Value>(&answer[open..=close])
        && parsed.is_object()
    {
        if string_at(&parsed, "decision") == "approve" {
            return Verdict {
                approved: true,
                reason: String::new(),
            };
        }
        let reason = string_at(&parsed, "reason");
        if !reason.is_empty() {
            return Verdict {
                approved: false,
                reason: clipped(reason, 300),
            };
        }
    }
    Verdict {
        approved: false,
        reason: "The judge didn't approve it.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const SAFE: &[&str] = &["/home/u/subs", "/home/u/.local/share/HikariSub"];

    fn write_target(params: &Value) -> Option<String> {
        let handle = string_at(params, "file");
        if handle == "inside" {
            return Some("/home/u/subs/b.ass".to_owned());
        }
        if handle == "outside" {
            return Some("/home/u/subsidiary/b.ass".to_owned());
        }
        if string_at(params, "folder") == "project" {
            let p = string_at(params, "path");
            if !p.is_empty() {
                return Some(format!("/home/u/show/{p}"));
            }
        }
        None
    }

    fn risk_of(operation: &str, params: Value) -> Risk {
        always_ask(operation, &params, write_target, SAFE, "").risk
    }

    fn project_write_risk(path: &str) -> Risk {
        always_ask(
            "files.write",
            &json!({"folder": "project", "path": path}),
            write_target,
            SAFE,
            "/home/u/show",
        )
        .risk
    }

    fn command_risk(command: &str) -> Risk {
        risk_of("commands.run", json!({"command": command}))
    }

    fn setting_risk(setting: &str, value: Value) -> Risk {
        risk_of("settings.set", json!({"setting": setting, "value": value}))
    }

    // parity: AgentPolicy.ReadsAndViewChangesNeverAsk
    #[test]
    fn agent_policy_reads_and_view_changes_never_ask() {
        assert!(!asks_permission("lines.list"));
        assert!(!asks_permission("selection.set"));
        assert!(!asks_permission("panels.focus"));
        assert!(asks_permission("document.apply"));
        assert!(asks_permission("settings.set"));
        assert!(asks_permission("commands.run"));
    }

    // parity: AgentPolicy.EachModeDecidesWrites
    #[test]
    fn agent_policy_each_mode_decides_writes() {
        assert_eq!(
            decide(AgentMode::Manual, "document.apply", false, false),
            Decision::Propose
        );
        assert_eq!(
            decide(AgentMode::Manual, "document.apply", false, true),
            Decision::Propose
        );
        assert_eq!(
            decide(AgentMode::Manual, "commands.run", false, false),
            Decision::Ask
        );
        assert_eq!(
            decide(AgentMode::Manual, "commands.run", false, true),
            Decision::Run
        );
        assert_eq!(
            decide(AgentMode::Auto, "document.apply", false, false),
            Decision::Judge
        );
        assert_eq!(
            decide(AgentMode::Auto, "commands.run", false, true),
            Decision::Run
        );
        assert_eq!(
            decide(AgentMode::FullAccess, "commands.run", false, false),
            Decision::Run
        );
        for mode in [AgentMode::Manual, AgentMode::Auto, AgentMode::FullAccess] {
            assert_eq!(
                decide(mode, "commands.run", true, true),
                Decision::AlwaysAsk
            );
        }
    }

    // parity: AgentPolicy.AiWrittenLuaAsksOnEveryRunInEveryMode
    #[test]
    fn agent_policy_ai_written_lua_asks_every_run_every_mode() {
        for mode in [AgentMode::Manual, AgentMode::Auto, AgentMode::FullAccess] {
            for allowed in [false, true] {
                assert_eq!(
                    decide(mode, "automation.run", false, allowed),
                    Decision::Script
                );
            }
        }
    }

    // parity: AgentPolicy.InstallingAPluginAsksOnEveryInstallInEveryMode
    #[test]
    fn agent_policy_installing_plugin_asks_every_install_every_mode() {
        for mode in [AgentMode::Manual, AgentMode::Auto, AgentMode::FullAccess] {
            for allowed in [false, true] {
                assert_eq!(
                    decide(mode, "plugins.install", false, allowed),
                    Decision::Install
                );
            }
        }
    }

    // parity: AgentPolicy.ScaffoldingAPluginAsksLikeOtherWrites
    #[test]
    fn agent_policy_scaffolding_plugin_asks_like_other_writes() {
        assert_eq!(
            risk_of("plugins.scaffold", json!({"plugin": "org.example.a"})),
            Risk::None
        );
        assert_eq!(
            decide(AgentMode::Manual, "plugins.scaffold", false, false),
            Decision::Ask
        );
        assert_eq!(
            decide(AgentMode::Auto, "plugins.scaffold", false, false),
            Decision::Judge
        );
    }

    // parity: AgentPolicy.FilesOutsideTheSubtitlesFoldersAndTheUserFolderAsk
    #[test]
    fn agent_policy_files_outside_subtitles_and_user_folder_ask() {
        assert_eq!(
            risk_of("files.write", json!({"file": "inside"})),
            Risk::None
        );
        assert_eq!(
            risk_of("files.write", json!({"file": "outside"})),
            Risk::Files
        );
        assert_eq!(
            risk_of("files.write", json!({"file": "unknown"})),
            Risk::Files
        );
        assert_eq!(command_risk("GLOBAL_DELETE_TEMPORARY_FILES"), Risk::Files);
        assert_eq!(
            setting_risk("fontCollector.directory", json!("/home/u/subs/fonts")),
            Risk::None
        );
        assert_eq!(
            setting_risk("fontCollector.directory", json!("/home/u/subsidiary")),
            Risk::Files
        );
        assert_eq!(
            setting_risk(
                "fontCollector.directory",
                json!("/home/u/subs/../elsewhere")
            ),
            Risk::Files
        );
        for save in [
            "GLOBAL_SAVE_SUBS",
            "GLOBAL_SAVE_ALL_SUBS",
            "GLOBAL_SAVE_SUBS_AS",
            "GLOBAL_EXPORT_SUBS_AS",
            "VIDEO_SAVE_FRAME_TO_PNG",
            "VIDEO_DELETE_FILE",
        ] {
            assert_eq!(command_risk(save), Risk::None, "{save}");
        }
    }

    // parity: AgentPolicy.RunningScriptsOrProgramsAsks
    #[test]
    fn agent_policy_running_scripts_or_programs_asks() {
        for cmd in [
            "GLOBAL_AUTOMATION_LOAD_SCRIPT",
            "GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT",
            "GLOBAL_AUTOMATION_REPEAT_LAST_RUN",
            "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD",
            "plugin.x.run",
        ] {
            assert_eq!(command_risk(cmd), Risk::Programs, "{cmd}");
        }
        for setting in [
            "automation.scriptEditor",
            "automation.lastScript",
            "automation.disabledAutoload",
            "updater.autoInstall",
        ] {
            assert_eq!(
                setting_risk(setting, json!(true)),
                Risk::Programs,
                "{setting}"
            );
        }
        for prog in ["whisperx", "mfa"] {
            assert_eq!(
                risk_of("karaoke.align", json!({"program": prog})),
                Risk::Programs
            );
        }
        assert_eq!(risk_of("karaoke.apply_template", json!({})), Risk::None);
        assert_eq!(
            risk_of(
                "plugins.run",
                json!({"plugin": "org.example.a", "command": "count"})
            ),
            Risk::Programs
        );
    }

    // parity: AgentPolicy.InstallingOrTrustingPluginsAndScriptsAsks
    #[test]
    fn agent_policy_installing_or_trusting_plugins_and_scripts_asks() {
        for setting in [
            "plugins.autoUpdate",
            "plugins.network",
            "automation.trustedFolders",
        ] {
            assert_eq!(
                setting_risk(setting, json!(true)),
                Risk::Plugins,
                "{setting}"
            );
        }
        assert_eq!(command_risk("GLOBAL_PLUGINS"), Risk::None);
    }

    // parity: AgentPolicy.SendingToTheNetworkAndAiSettingsAsk
    #[test]
    fn agent_policy_sending_to_network_and_ai_settings_ask() {
        for setting in [
            "privacy.alwaysSendCrashReports",
            "privacy.usageData",
            "privacy.discordFileName",
        ] {
            assert_eq!(
                setting_risk(setting, json!(true)),
                Risk::Network,
                "{setting}"
            );
        }
        assert_eq!(setting_risk("ai.off", json!(true)), Risk::AiSettings);
        assert_eq!(setting_risk("video.zoom", json!(1)), Risk::None);
    }

    // parity: AgentPolicy.TypesetApplyAsksInManualModeLikeOtherWrites
    #[test]
    fn agent_policy_typeset_apply_asks_in_manual_like_other_writes() {
        let params = json!({"revision": 1, "name": "Typeset the sign"});
        assert_eq!(risk_of("typeset.apply", params), Risk::None);
        assert_eq!(
            decide(AgentMode::Manual, "typeset.apply", false, false),
            Decision::Ask
        );
        assert_eq!(
            decide(AgentMode::Manual, "typeset.apply", false, true),
            Decision::Run
        );
        assert_eq!(
            decide(AgentMode::Auto, "typeset.apply", false, false),
            Decision::Judge
        );
        assert_eq!(
            decide(AgentMode::FullAccess, "typeset.apply", false, false),
            Decision::Run
        );
    }

    // parity: AgentPolicy.EffectsWritesAskInManualModeLikeOtherWrites
    #[test]
    fn agent_policy_effects_writes_ask_in_manual_like_other_writes() {
        for op in ["effects.save", "effects.apply"] {
            assert_eq!(risk_of(op, json!({"line": 4})), Risk::None, "{op}");
            assert_eq!(decide(AgentMode::Manual, op, false, false), Decision::Ask);
            assert_eq!(decide(AgentMode::Auto, op, false, false), Decision::Judge);
            assert_eq!(
                decide(AgentMode::FullAccess, op, false, false),
                Decision::Run
            );
        }
    }

    // parity: AgentPolicy.RunningAMacroAlwaysAsksAndMarksNeverAsk
    #[test]
    fn agent_policy_running_macro_always_asks_and_marks_never_ask() {
        assert_eq!(
            risk_of("automation.run_macro", json!({"macro": "Strip tags"})),
            Risk::Programs
        );
        for op in ["marks.set", "marks.clear", "status_items.set"] {
            assert!(!asks_permission(op), "{op}");
        }
    }

    // parity: AgentPolicy.SettingKeyframesAsksLikeOtherWrites
    #[test]
    fn agent_policy_setting_keyframes_asks_like_other_writes() {
        assert_eq!(risk_of("video.set_keyframes", json!({})), Risk::None);
        assert!(asks_permission("video.set_keyframes"));
        assert_eq!(
            decide(AgentMode::Manual, "video.set_keyframes", false, false),
            Decision::Ask
        );
        assert_eq!(
            decide(AgentMode::Auto, "video.set_keyframes", false, false),
            Decision::Judge
        );
    }

    // parity: AgentPolicy.SettingTheDiscordStatusTextAlwaysAsks
    #[test]
    fn agent_policy_setting_discord_status_text_always_asks() {
        assert_eq!(
            risk_of("presence.set_text", json!({"text": "Ep 5"})),
            Risk::Network
        );
        assert!(asks_permission("presence.set_text"));
        assert_eq!(
            decide(AgentMode::FullAccess, "presence.set_text", true, true),
            Decision::AlwaysAsk
        );
    }

    // parity: AgentPolicy.EveryWriteOperationIsClassified
    #[test]
    fn agent_policy_every_write_operation_is_classified() {
        let writes: BTreeSet<&str> = WRITE_OPERATIONS.iter().copied().collect();
        let expected: BTreeSet<&str> = [
            "automation.run",
            "automation.run_macro",
            "commands.run",
            "document.apply",
            "document.group_begin",
            "document.group_end",
            "effects.apply",
            "effects.save",
            "files.write",
            "karaoke.align",
            "karaoke.apply_template",
            "marks.clear",
            "marks.set",
            "panels.close",
            "panels.focus",
            "panels.open",
            "plugins.install",
            "plugins.run",
            "plugins.scaffold",
            "presence.set_text",
            "problems.clear",
            "problems.fix",
            "problems.set",
            "programs.run",
            "programs.send",
            "programs.start",
            "programs.stop",
            "selection.set",
            "settings.open",
            "settings.set",
            "status_items.set",
            "translation.project_write",
            "typeset.apply",
            "video.set_keyframes",
        ]
        .into_iter()
        .collect();
        assert_eq!(writes, expected);
    }

    // parity: AgentPolicy.EveryAutomationOrDeleteCommandIsClassified
    #[test]
    fn agent_policy_every_automation_or_delete_command_is_classified() {
        let reviewed_safe: BTreeSet<&str> = [
            "GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW",
            "VIDEO_DELETE_FILE",
            "VIDEO_VECTOR_CLIP_DELETE",
            "NODE_GRAPH_DELETE",
        ]
        .into_iter()
        .collect();
        let all_automation_or_delete = [
            "GLOBAL_DELETE_TEMPORARY_FILES",
            "GLOBAL_AUTOMATION_LOAD_SCRIPT",
            "GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT",
            "GLOBAL_AUTOMATION_REPEAT_LAST_RUN",
            "GLOBAL_AUTOMATION_RERUN_LAST_MACRO",
            "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD",
            "GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW",
            "VIDEO_DELETE_FILE",
            "VIDEO_VECTOR_CLIP_DELETE",
            "NODE_GRAPH_DELETE",
        ];
        for symbol in all_automation_or_delete {
            assert_ne!(
                command_risk(symbol) != Risk::None,
                reviewed_safe.contains(symbol),
                "{symbol}"
            );
        }
    }

    // parity: AgentPolicy.EverySettingUnderARiskyPrefixIsClassified
    #[test]
    fn agent_policy_every_setting_under_risky_prefix_is_classified() {
        let reviewed_safe: BTreeSet<&str> = [
            "automation.loadingMethod",
            "automation.oldScriptsCompatibility",
            "automation.traceLevel",
            "automation.scriptResolutionFromVideo",
            "automation.runLogTimes",
            "automation.fillLastAnswers",
            "automation.dialogAnswers",
            "automation.dialogPresets",
            "fontCollector.action",
            "fontCollector.fromMkv",
            "fontCollector.useSubsDirectory",
            "fonts.externalDirectory",
            "updater.autoCheck",
            "updater.checkForStable",
            "updater.nextCheck",
            "updater.skippedVersion",
            "plugins.checkUpdates",
        ]
        .into_iter()
        .collect();
        for def in hikari_settings::SETTING_DEFINITIONS {
            if def.disposition != hikari_settings::SettingDisposition::Mapped {
                continue;
            }
            let id = def.id;
            if !(id.starts_with("automation.")
                || id.starts_with("plugins.")
                || id.starts_with("privacy.")
                || id.starts_with("updater.")
                || id.starts_with("fontCollector.")
                || id.starts_with("fonts."))
            {
                continue;
            }
            let risky = setting_risk(id, json!("/elsewhere")) != Risk::None;
            assert_ne!(risky, reviewed_safe.contains(id), "{id}");
        }
    }

    // parity: AgentPolicy.AllowingInAThreadCoversTheOperationOrTheOneCommand
    #[test]
    fn agent_policy_allowing_in_thread_covers_operation_or_one_command() {
        assert_eq!(
            allowance_key("settings.set", &json!({"setting": "a"})),
            "settings.set"
        );
        assert_eq!(
            allowance_key("commands.run", &json!({"command": "GLOBAL_UNDO"})),
            "commands.run:GLOBAL_UNDO"
        );
        assert_eq!(
            allowance_key(
                MCP_CALL_OPERATION,
                &json!({"server": "notes", "tool": "add"})
            ),
            "mcp.call:notes/add"
        );
    }

    // parity: AgentPolicy.OnlyATrustedServersHintsLoosenAnything
    #[test]
    fn agent_policy_only_trusted_servers_hints_loosen_anything() {
        let read = McpToolHints {
            read_only: true,
            destructive: false,
        };
        let gentle = McpToolHints {
            read_only: false,
            destructive: false,
        };
        assert!(effective_mcp_hints(read, true).read_only);
        assert!(!effective_mcp_hints(gentle, true).destructive);
        for listed in [read, gentle] {
            assert!(!effective_mcp_hints(listed, false).read_only);
            assert!(effective_mcp_hints(listed, false).destructive);
        }
        assert!(effective_mcp_hints(McpToolHints::default(), true).destructive);
    }

    // parity: AgentPolicy.McpReadsRunDestructiveToolsAlwaysAskAndTheModeDecidesTheRest
    #[test]
    fn agent_policy_mcp_reads_run_destructive_always_ask_and_mode_decides_rest() {
        for mode in [AgentMode::Manual, AgentMode::Auto, AgentMode::FullAccess] {
            assert_eq!(decide_mcp(mode, true, false, false, false), Decision::Run);
            assert_eq!(
                decide_mcp(mode, false, true, true, true),
                Decision::AlwaysAsk
            );
            assert_eq!(decide_mcp(mode, false, false, true, false), Decision::Run);
        }
        assert_eq!(
            decide_mcp(AgentMode::Manual, false, false, false, false),
            Decision::Ask
        );
        assert_eq!(
            decide_mcp(AgentMode::Manual, false, false, false, true),
            Decision::Run
        );
        assert_eq!(
            decide_mcp(AgentMode::Auto, false, false, false, false),
            Decision::Judge
        );
        assert_eq!(
            decide_mcp(AgentMode::FullAccess, false, false, false, false),
            Decision::Run
        );
    }

    // parity: AgentPolicy.TheJudgeSeesTheActionAndTheUsersMessagesOnly
    #[test]
    fn agent_policy_judge_sees_action_and_users_messages_only() {
        let req = judge_request(
            "commands.run",
            &json!({"command": "GLOBAL_UNDO"}),
            &["first", "second"],
            "",
        );
        let msgs = req["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 1);
        let text = msgs[0]["parts"][0]["text"].as_str().unwrap();
        assert!(text.find("1. first").unwrap() < text.find("2. second").unwrap());
        assert!(text.contains("commands_run"));
        assert!(text.contains("GLOBAL_UNDO"));
        assert!(!string_at(&req, "system").is_empty());
    }

    // parity: AgentPolicy.AnythingButAClearApprovalEscalates
    #[test]
    fn agent_policy_anything_but_clear_approval_escalates() {
        assert!(judge_verdict(r#"Fine: {"decision": "approve"}"#).approved);
        let escalated = judge_verdict(r#"{"decision": "escalate", "reason": "Too broad."}"#);
        assert!(!escalated.approved);
        assert_eq!(escalated.reason, "Too broad.");
        assert!(!judge_verdict("approve").approved);
        assert!(!judge_verdict(r#"{"decision": "Approve"}"#).approved);
        assert!(!judge_verdict("").reason.is_empty());
    }

    // parity: AgentPolicy.AWriteInsideTheProjectFollowsTheThreadsMode
    #[test]
    fn agent_policy_write_inside_project_follows_threads_mode() {
        assert_eq!(project_write_risk("notes/glossary.md"), Risk::None);
    }

    // parity: AgentPolicy.AWriteInTheProjectsHikariFolderAlwaysAsks
    #[test]
    fn agent_policy_write_in_projects_hikari_folder_always_asks() {
        assert_eq!(project_write_risk(".hikari/settings.toml"), Risk::Files);
        assert_eq!(
            project_write_risk("notes/../.hikari/keys.toml"),
            Risk::Files
        );
    }

    // parity: AgentPolicy.AFolderWriteOutsideTheProjectAndTheSafeFoldersAlwaysAsks
    #[test]
    fn agent_policy_folder_write_outside_project_and_safe_folders_always_asks() {
        assert_eq!(project_write_risk("../other-show/ep01.ass"), Risk::Files);
    }
}
