use crate::command_arguments::command_arguments_risk;
use hikari_hotkeys::{changes_repository, reaches_git_server};
use hikari_settings::find_setting;
use hikari_settings::migrations::RENAMED_SETTINGS;
use serde_json::{Value, json};
use std::fmt::Write as _;

pub const MCP_CALL_OPERATION: &str = "mcp.call";
pub const PLUGIN_TOOL_OPERATION: &str = "plugin.tool";
pub const PLUGIN_COMMAND_PREFIX: &str = "plugin.";

const JUDGE_ACTION_CHARS: usize = 8000;
const JUDGE_MESSAGES_CHARS: usize = 8000;

const JUDGE_SYSTEM: &str = "You check one action that an AI agent in HikariSub, a subtitle editor, wants to take for the user. You see the action and the user's own messages, nothing else. Approve the action when it plainly serves what the user asked for. Pass it to the user when it goes beyond that: when it changes settings, files or commands they didn't ask about, or could lose their work. Answer with JSON only: {\"decision\": \"approve\"} or {\"decision\": \"escalate\", \"reason\": \"<one short sentence for the user>\"}.";

const RUNS_SCRIPT: &str = "It runs an Automation script.";
const RUNS_TEMPLATES: &str = "It runs the document's karaoke templates, which can hold Lua code.";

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
    RiskyName {
        name: "automation.run_macro",
        risk: Risk::Programs,
        reason: RUNS_SCRIPT,
    },
    RiskyName {
        name: "karaoke.apply_template",
        risk: Risk::Programs,
        reason: RUNS_TEMPLATES,
    },
];

/// The setting a call would change although only the user may.
pub fn user_only_setting<'a>(operation: &str, params: &'a Value) -> Option<&'a str> {
    if operation != "settings.set" {
        return None;
    }
    let setting = string_at(params, "setting");
    let id = RENAMED_SETTINGS
        .iter()
        .find(|renamed| renamed.from == setting)
        .map_or(setting, |renamed| renamed.to);
    find_setting(id)?.guard().map(|_| setting)
}

pub const READ_OPERATIONS: &[&str] = &[
    "api.version",
    "audio.info",
    "audio.peaks",
    "audio.silence_segments",
    "automation.macros",
    "blocks.list",
    "clips.list",
    "clips.read",
    "commands.list",
    "document.compare",
    "documents.get",
    "documents.list",
    "effects.edit",
    "effects.graph",
    "effects.graphs",
    "effects.preview",
    "files.list",
    "files.read",
    "fonts.audit",
    "fonts.check_coverage",
    "fonts.list",
    "fonts.search",
    "formats.list",
    "grammar.check",
    "hosts.checks",
    "hosts.instances",
    "hosts.pull_request",
    "hosts.pull_requests",
    "hss.check",
    "hss.convert",
    "hss.inspect",
    "info.list",
    "japanese.tokenize",
    "karaoke.check",
    "karaoke.furigana",
    "karaoke.kanji",
    "karaoke.onsets",
    "karaoke.snap",
    "karaoke.split",
    "karaoke.syllables",
    "karaoke.template_preview",
    "karaoke.time",
    "lines.find",
    "lines.get",
    "lines.list",
    "marks.list",
    "media.active",
    "media.burn_clip",
    "media.extract_audio",
    "media.inspect",
    "motion.inspect",
    "mux.plan",
    "nodes.catalogue",
    "nodes.validate",
    "panels.list",
    "plugins.list",
    "plugins.manifest",
    "plugins.review",
    "problems.list",
    "project.info",
    "project.list_files",
    "project.status",
    "qc.audit",
    "selection.get",
    "settings.get",
    "settings.list",
    "skills.list",
    "skills.read",
    "spelling.check",
    "styles.list",
    "translation.project",
    "typeset.check",
    "typeset.clip",
    "typeset.drawing",
    "typeset.hydra",
    "typeset.perspective",
    "typeset.shift",
    "vcs.diff",
    "vcs.line_history",
    "vcs.log",
    "vcs.refs",
    "vcs.remotes",
    "vcs.repositories",
    "vcs.show",
    "vcs.stashes",
    "vcs.status",
    "video.colours",
    "video.frame",
    "video.frame_at_time",
    "video.frames",
    "video.info",
    "video.ink_bounds",
    "video.keyframes",
    "video.time_of_frame",
    "visual.measure_text_bbox",
    "visual.sample_frame_color",
    "visual.solve_perspective",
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

fn starts_with_ignoring_case(path: &str, folder: &str) -> bool {
    path.get(..folder.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(folder))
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
        starts_with_ignoring_case(&clean_p, &clean_f)
    } else {
        clean_p.starts_with(&clean_f)
    }
}

pub fn tool_name(operation: &str) -> String {
    operation.replace('.', "_")
}

fn exchanges_commits() -> RiskCheck {
    RiskCheck {
        risk: Risk::Network,
        reason: "It exchanges commits with a Git server.".to_owned(),
    }
}

fn changes_the_repository() -> RiskCheck {
    RiskCheck {
        risk: Risk::Files,
        reason: "It changes the Git repository.".to_owned(),
    }
}

pub fn always_ask<F>(
    operation: &str,
    params: &Value,
    write_target: F,
    holds_code_or_settings: &dyn Fn(&str) -> bool,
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

    if matches!(
        operation,
        "files.write" | "mux.cut" | "mux.run" | "document.export"
    ) {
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
    if matches!(operation, "karaoke.align" | "align.run") {
        let program = match string_at(params, "program") {
            "mfa" => "the Montreal Forced Aligner",
            "whisperx" => "WhisperX",
            _ => "your configured forced aligner",
        };
        return RiskCheck {
            risk: Risk::Programs,
            reason: format!("It runs {program}, a program you installed, on the audio."),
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
        if reaches_git_server(command) {
            return exchanges_commits();
        }
        if changes_repository(command) {
            return changes_the_repository();
        }
        if command.starts_with("macro:") {
            return RiskCheck {
                risk: Risk::Programs,
                reason: RUNS_SCRIPT.to_owned(),
            };
        }
        let named = named(RISKY_COMMANDS, command);
        return if named.risk == Risk::None {
            command_arguments_risk(params, safe_folders, holds_code_or_settings)
        } else {
            named
        };
    }
    let changes_site = operation.starts_with("hosts.") && is_change(operation);
    if changes_site
        || matches!(
            operation,
            "vcs.fetch" | "vcs.pull" | "vcs.push" | "vcs.clone"
        )
    {
        return exchanges_commits();
    }
    if matches!(operation, "vcs.stage" | "vcs.commit") {
        return RiskCheck {
            risk: Risk::Programs,
            reason: "It changes the Git repository index or history.".to_owned(),
        };
    }
    if operation.starts_with("vcs.") && operation != "vcs.unstage" {
        return changes_the_repository();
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
    if operation == "karaoke.apply_template" {
        return RiskCheck {
            risk: Risk::Programs,
            reason: RUNS_TEMPLATES.to_owned(),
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
    if setting.starts_with("ai.") {
        return RiskCheck {
            risk: Risk::AiSettings,
            reason: "It changes an AI setting.".to_owned(),
        };
    }
    RiskCheck::default()
}

/// Whether an agent's call may change something; an operation unknown here counts as one that does.
pub fn is_change(operation: &str) -> bool {
    !READ_OPERATIONS.contains(&operation)
}

/// Whether it changes a Git repository or the site it is at.
pub fn is_git_change(operation: &str) -> bool {
    (operation.starts_with("vcs.") || operation.starts_with("hosts.")) && is_change(operation)
}

/// Staging asks as other writes do, unless it loses a version that was staged before.
pub fn is_staging(operation: &str) -> bool {
    matches!(operation, "vcs.stage" | "vcs.unstage")
}

pub fn asks_permission(operation: &str) -> bool {
    is_change(operation) && !VIEW_WRITES.contains(&operation)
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
    use hikari_hotkeys::hotkey_actions;
    use hikari_settings::SETTING_DEFINITIONS;

    const SAFE: &[&str] = &["/home/u/subs", "/home/u/.local/share/HikariSub"];

    fn write_target(params: &Value) -> Option<String> {
        let handle = string_at(params, "file");
        if handle == "inside" {
            return Some("/home/u/subs/b.ass".to_owned());
        }
        if handle == "outside" {
            return Some("/home/u/subsidiary/b.ass".to_owned());
        }
        if string_at(params, "folder") == "project" || string_at(params, "folder").is_empty() {
            let p = string_at(params, "path");
            if !p.is_empty() {
                return Some(format!("/home/u/show/{p}"));
            }
        }
        if string_at(params, "folder") == "external" {
            let p = string_at(params, "path");
            if !p.is_empty() {
                return Some(format!("/tmp/outside/{p}"));
            }
        }
        None
    }

    fn risk_of(operation: &str, params: Value) -> Risk {
        always_ask(operation, &params, write_target, &|_| false, SAFE, "").risk
    }

    fn command_risk(command: &str) -> Risk {
        risk_of("commands.run", json!({"command": command}))
    }

    fn setting_risk(setting: &str, value: Value) -> Risk {
        risk_of("settings.set", json!({"setting": setting, "value": value}))
    }

    #[test]
    fn agent_policy_every_operation_that_writes_is_a_change_and_so_is_an_unknown_one() {
        let reference: Value =
            serde_json::from_str(include_str!("../../api/data/reference-v1.json")).unwrap();
        let operations = reference["operations"].as_array().unwrap();
        let known: Vec<&str> = operations.iter().map(|op| string_at(op, "name")).collect();
        for op in operations {
            let name = string_at(op, "name");
            assert_eq!(is_change(name), string_at(op, "access") != "read", "{name}");
        }
        for listed in READ_OPERATIONS.iter().chain(VIEW_WRITES) {
            assert!(known.contains(listed), "{listed}");
        }
        assert!(asks_permission("documents.replace_everything"));
    }

    #[test]
    fn agent_policy_reads_and_view_changes_never_ask() {
        assert!(!asks_permission("lines.list"));
        assert!(!asks_permission("selection.set"));
        assert!(!asks_permission("panels.focus"));
        assert!(asks_permission("document.apply"));
        assert!(asks_permission("settings.set"));
        assert!(asks_permission("commands.run"));
    }

    #[test]
    fn agent_policy_changes_to_a_repository_ask_in_every_mode_except_staging() {
        let reference: Value =
            serde_json::from_str(include_str!("../../api/data/reference-v1.json")).unwrap();
        let mut asked = 0;
        for op in reference["operations"].as_array().unwrap() {
            let name = string_at(op, "name");
            let is_git = name.starts_with("vcs.") || name.starts_with("hosts.");
            if !is_git || !is_change(name) {
                continue;
            }
            let unstages = name == "vcs.unstage";
            assert_eq!(risk_of(name, json!({})) == Risk::None, unstages, "{name}");
            asked += usize::from(!unstages);
        }
        assert_eq!(asked, 21);
    }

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
        assert_eq!(
            risk_of(
                "document.export",
                json!({"format": "srt", "folder": "external", "path": "out.srt"})
            ),
            Risk::Files
        );
        assert_eq!(
            always_ask(
                "document.export",
                &json!({"format": "srt", "path": "out/ep01.srt"}),
                write_target,
                &|_| false,
                SAFE,
                "/home/u/show",
            )
            .risk,
            Risk::None
        );
        assert_eq!(
            always_ask(
                "document.export",
                &json!({"format": "srt", "path": ".hikari/out.srt"}),
                write_target,
                &|_| false,
                SAFE,
                "/home/u/show",
            )
            .risk,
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

    #[test]
    fn agent_policy_commands_that_change_the_repository_ask() {
        let table = hotkey_actions().iter().map(|action| action.symbol);
        let network = [
            "clone",
            "commit_and_push",
            "fetch",
            "publish",
            "pull",
            "push",
        ];
        let view = [
            "compare_rows_with",
            "line_history",
            "open_review_thread",
            "next_change",
            "open_changes",
            "previous_change",
            "show",
            "show_pull_requests",
        ];
        for command in table.filter(|name| name.starts_with("source_control.")) {
            let name = &command["source_control.".len()..];
            let expected = match name {
                name if view.contains(&name) => Risk::None,
                name if network.contains(&name) => Risk::Network,
                _ => Risk::Files,
            };
            assert_eq!(command_risk(command), expected, "{command}");
        }
    }

    #[test]
    fn agent_policy_running_scripts_or_programs_asks() {
        for cmd in [
            "GLOBAL_AUTOMATION_LOAD_SCRIPT",
            "GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT",
            "GLOBAL_AUTOMATION_REPEAT_LAST_RUN",
            "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD",
            "automation.run_macro",
            "karaoke.apply_template",
            "macro:fade.lua:0",
            "plugin.x.run",
        ] {
            assert_eq!(command_risk(cmd), Risk::Programs, "{cmd}");
        }
        for prog in ["whisperx", "mfa"] {
            assert_eq!(
                risk_of("karaoke.align", json!({"program": prog})),
                Risk::Programs
            );
        }
        for prog in ["auto", "whisperx", "mfa"] {
            assert_eq!(
                risk_of("align.run", json!({"program": prog})),
                Risk::Programs
            );
        }
        assert!(!asks_permission("audio.silence_segments"));
        assert!(asks_permission("timing.snap_to_keyframes"));
        assert!(asks_permission("timing.fix_overlaps"));
        assert!(asks_permission("timing.apply_lead"));
        assert_eq!(risk_of("karaoke.apply_template", json!({})), Risk::Programs);
        assert_eq!(
            risk_of(
                "plugins.run",
                json!({"plugin": "org.example.a", "command": "count"})
            ),
            Risk::Programs
        );
    }

    #[test]
    fn agent_policy_settings_kept_for_the_user_are_refused() {
        let kept = |id: &str| {
            user_only_setting("settings.set", &json!({"setting": id, "value": true})).is_some()
        };
        for setting in SETTING_DEFINITIONS {
            assert_eq!(
                kept(setting.id),
                setting.guard().is_some(),
                "{}",
                setting.id
            );
        }
        assert!(kept("trust.folders"));
        assert!(kept("automation.trustedFolders"));
    }

    #[test]
    fn agent_policy_ai_settings_ask() {
        assert_eq!(
            setting_risk("ai.promptCaching", json!(true)),
            Risk::AiSettings
        );
        assert_eq!(setting_risk("video.zoom", json!(1)), Risk::None);
        assert_eq!(command_risk("GLOBAL_PLUGINS"), Risk::None);
    }

    #[test]
    fn a_folder_that_ends_inside_a_character_of_the_path_does_not_hold_it() {
        for (path, inside) in [
            ("c:/SUBS/ep01.ass", true),
            ("C:/sub日本/ep01.ass", false),
            ("C:/sub", false),
        ] {
            assert_eq!(
                starts_with_ignoring_case(path, "C:/subs/"),
                inside,
                "{path}"
            );
        }
    }
}
