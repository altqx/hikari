//! The rules for each agent's JSON-RPC lines, applied between the AI sidecar and the agent.

use super::ChannelAddress;
use super::specs::native;
use crate::mcp_bridge::MCP_TOKEN_VARIABLE;
use crate::sidecar_host::rpc;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const REFUSED_CLAUDE_FLAGS: &[&str] = &[
    "--",
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--add-dir",
    "--plugin-dir",
    "--plugin-dir-no-mcp",
    "--plugin-url",
    "--settings",
    "--managed-settings",
];

const CODEX_CLIENT_METHODS: &[&str] = &[
    "initialize",
    "initialized",
    "thread/start",
    "thread/resume",
    "thread/fork",
    "thread/read",
    "thread/list",
    "thread/loaded/list",
    "thread/turns/list",
    "thread/items/list",
    "thread/unsubscribe",
    "thread/archive",
    "thread/unarchive",
    "thread/name/set",
    "thread/compact/start",
    "turn/start",
    "turn/steer",
    "turn/interrupt",
    "model/list",
    "account/read",
    "account/rateLimits/read",
    "getAuthStatus",
    "mcpServerStatus/list",
];
const CODEX_THREAD_METHODS: &[&str] = &["thread/start", "thread/resume", "thread/fork"];
const CODEX_REQUESTS_FOR_THE_SIDECAR: &[&str] = &["mcpServer/elicitation/request"];
const CODEX_DECLINED: &str = "Hikari's AI can't run commands or change files.";

const ACP_SET_CONFIG_OPTION: &str = "session/set_config_option";
const ACP_CLIENT_METHODS: &[&str] = &[
    "initialize",
    "session/new",
    "session/load",
    "session/prompt",
    "session/cancel",
];
const ACP_TOOL_PREFIXES: &[&str] = &["mcp__hikari__", "hikari_", "hikari.", "hikari/", "hikari:"];
const ACP_SERVER: &str = "hikari";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuardLines {
    pub to_agent: Vec<Vec<u8>>,
    pub to_sidecar: Vec<Vec<u8>>,
}

impl GuardLines {
    pub(crate) fn agent(message: &Value) -> Self {
        Self {
            to_agent: vec![message.to_string().into_bytes()],
            to_sidecar: Vec::new(),
        }
    }

    pub(crate) fn sidecar(message: &Value) -> Self {
        Self::pass_on(message.to_string().as_bytes())
    }

    pub(crate) fn pass_on(line: &[u8]) -> Self {
        Self {
            to_agent: Vec::new(),
            to_sidecar: vec![line.to_vec()],
        }
    }
}

/// The app's rules for one agent's JSON-RPC stdio, applied a line at a time.
pub trait AgentGuard: Send {
    fn on_sidecar_line(&mut self, line: &[u8]) -> GuardLines;
    fn on_agent_line(&mut self, line: &[u8]) -> GuardLines;
}

/// Refuses permission bypass, extra folders, plugins, inline settings and any MCP server but the
/// SDK's in-process ones, and requires Claude's built-in tools off (`--tools=`).
pub fn validate_claude_arguments(arguments: &[String]) -> Result<(), String> {
    let mut tools_off = false;
    let mut strict_mcp = false;
    let mut last_may_take_the_next = false;
    let mut rest = arguments.iter().map(String::as_str).peekable();
    while let Some(argument) = rest.next() {
        if !is_flag(argument) {
            return Err(format!("{argument:?} isn't the only value of a flag"));
        }
        let joined = argument.split_once('=');
        let next = if joined.is_none() {
            rest.next_if(|next| !is_flag(next))
        } else {
            None
        };
        let (name, value) = joined.unwrap_or((argument, next.unwrap_or_default()));
        if REFUSED_CLAUDE_FLAGS.contains(&name) {
            return Err(format!("{name} isn't allowed"));
        }
        let may_be_a_value = last_may_take_the_next;
        last_may_take_the_next =
            joined.is_none() && next.is_none() && name != "--strict-mcp-config";
        match name {
            "--tools" | "--strict-mcp-config" if may_be_a_value => {
                return Err(format!("{name} can't follow a flag without a value"));
            }
            "--permission-mode" if value == "bypassPermissions" => {
                return Err("--permission-mode bypassPermissions isn't allowed".to_owned());
            }
            "--tools" if !value.is_empty() => {
                return Err("Claude's built-in tools must be off (--tools=)".to_owned());
            }
            "--tools" => tools_off = true,
            "--strict-mcp-config" => strict_mcp = true,
            "--mcp-config" if !only_sdk_servers(value) => {
                return Err("--mcp-config may only name Hikari's in-process servers".to_owned());
            }
            _ => {}
        }
    }
    if !tools_off {
        return Err("Claude's built-in tools must be off (--tools=)".to_owned());
    }
    if !strict_mcp {
        return Err("--strict-mcp-config is required".to_owned());
    }
    Ok(())
}

fn is_flag(argument: &str) -> bool {
    argument.strip_prefix('-').is_some_and(|name| {
        name.starts_with(|first: char| first == '-' || first.is_ascii_alphabetic())
    })
}

fn only_sdk_servers(config: &str) -> bool {
    serde_json::from_str::<Value>(config)
        .ok()
        .and_then(|config| {
            let servers = config.get("mcpServers")?.as_object()?;
            Some(servers.values().all(|server| server["type"] == "sdk"))
        })
        .unwrap_or(false)
}

pub(crate) fn error_reply(id: &Value, message: String) -> Value {
    json!({ "id": id, "error": { "code": rpc::METHOD_NOT_FOUND, "message": message } })
}

fn method_name(method: &Value) -> &str {
    method.as_str().unwrap_or_default()
}

/// Codex app-server under Hikari: only a conversation's methods pass, every thread is read-only
/// with no config overrides, and the app itself declines every command, file change and permission
/// the agent asks for.
#[derive(Default)]
pub struct CodexGuard {
    forwarded: BTreeSet<String>,
}

impl AgentGuard for CodexGuard {
    fn on_sidecar_line(&mut self, line: &[u8]) -> GuardLines {
        let Ok(Value::Object(mut message)) = serde_json::from_slice(line) else {
            return GuardLines::default();
        };
        let id = message.get("id").cloned();
        let Some(method) = message.get("method") else {
            return match id {
                Some(id) if self.forwarded.remove(&id.to_string()) => {
                    GuardLines::agent(&Value::Object(message))
                }
                _ => GuardLines::default(),
            };
        };
        let name = method_name(method).to_owned();
        if !CODEX_CLIENT_METHODS.contains(&name.as_str()) {
            return id.map_or_else(GuardLines::default, |id| {
                let refusal = format!("Hikari doesn't let the AI use {name}");
                GuardLines::sidecar(&error_reply(&id, refusal))
            });
        }
        let thread = CODEX_THREAD_METHODS.contains(&name.as_str());
        if thread || name == "turn/start" {
            let params = object_in(&mut message, "params");
            params.remove("config");
            params.remove("approvalsReviewer");
            params.insert("approvalPolicy".to_owned(), json!("untrusted"));
            if thread {
                params.insert("sandbox".to_owned(), json!("read-only"));
            } else {
                params.insert(
                    "sandboxPolicy".to_owned(),
                    json!({ "type": "readOnly", "networkAccess": false }),
                );
            }
        }
        GuardLines::agent(&Value::Object(message))
    }

    fn on_agent_line(&mut self, line: &[u8]) -> GuardLines {
        let message = match serde_json::from_slice(line) {
            Ok(Value::Object(message)) => message,
            Ok(_) => return GuardLines::default(),
            Err(_) => return GuardLines::pass_on(line),
        };
        let (Some(id), Some(method)) = (message.get("id"), message.get("method")) else {
            return GuardLines::pass_on(line);
        };
        let result = match method_name(method) {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                json!({ "decision": "decline" })
            }
            "execCommandApproval" | "applyPatchApproval" => {
                json!({ "decision": { "denied": { "rejection": CODEX_DECLINED } } })
            }
            "item/permissions/requestApproval" => json!({ "permissions": {}, "scope": "turn" }),
            known if CODEX_REQUESTS_FOR_THE_SIDECAR.contains(&known) => {
                self.forwarded.insert(id.to_string());
                return GuardLines::pass_on(line);
            }
            unknown => {
                let refusal = format!("HikariSub doesn't answer {unknown}");
                return GuardLines::agent(&error_reply(id, refusal));
            }
        };
        GuardLines::agent(&json!({ "id": id, "result": result }))
    }
}

/// The object at `key`, put there first when there is none.
fn object_in<'a>(message: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let value = message.entry(key).or_insert_with(|| json!({}));
    if !value.is_object() {
        *value = json!({});
    }
    value.as_object_mut().expect("just made an object")
}

/// The Hikari tool an ACP tool call runs, if it is one: agents name MCP tools their own way.
pub fn acp_hikari_tool(tool_call: &Value) -> Option<String> {
    let title = tool_call["title"].as_str().unwrap_or_default().trim_start();
    let named = ACP_TOOL_PREFIXES
        .iter()
        .filter_map(|prefix| title.strip_prefix(prefix))
        .find(|rest| !rest.is_empty());
    if let Some(rest) = named {
        return Some(first_word(rest).to_owned());
    }
    let tool = first_word(title);
    (served_by_hikari(&tool_call["_meta"]) && !tool.is_empty()).then(|| tool.to_owned())
}

fn first_word(text: &str) -> &str {
    text.split([' ', '\t', '\r', '\n']).next().unwrap_or(text)
}

fn served_by_hikari(meta: &Value) -> bool {
    meta.as_object().is_some_and(|members| {
        members.iter().any(|(key, value)| {
            (matches!(key.as_str(), "server_name" | "serverName") && value == ACP_SERVER)
                || served_by_hikari(value)
        })
    })
}

/// Where an ACP agent finds Hikari's tools: the channel itself when the agent takes HTTP MCP
/// servers, otherwise `bridge --mcp` over stdio. The bridge reads the token from its environment.
#[derive(Clone, Default)]
pub struct AcpChannel {
    pub address: ChannelAddress,
    pub token: String,
    pub bridge: PathBuf,
    pub work: PathBuf,
}

/// An ACP agent under Hikari: only a conversation's methods pass, every session runs in the work
/// folder with Hikari's tools as its only MCP server, the agent gets no file or terminal access
/// through the client, and the app allows only the permission requests for Hikari's own tools.
pub struct AcpGuard {
    channel: AcpChannel,
    initialize: Option<String>,
    takes_http: bool,
    config_replies: BTreeSet<String>,
    models: BTreeMap<String, BTreeSet<String>>,
}

impl AcpGuard {
    pub fn new(channel: AcpChannel) -> Self {
        Self {
            channel,
            initialize: None,
            takes_http: false,
            config_replies: BTreeSet::new(),
            models: BTreeMap::new(),
        }
    }

    fn server(&self) -> Value {
        match &self.channel.address {
            ChannelAddress::Pipe(name) => self.bridged("--channel", name),
            ChannelAddress::Url(url) if self.takes_http => json!({
                "type": "http",
                "name": ACP_SERVER,
                "url": url,
                "headers": [{
                    "name": "Authorization",
                    "value": format!("Bearer {}", self.channel.token),
                }],
            }),
            ChannelAddress::Url(url) => self.bridged("--channel-url", url),
        }
    }

    fn bridged(&self, switch: &str, address: &str) -> Value {
        json!({
            "name": ACP_SERVER,
            "command": native(&self.channel.bridge),
            "args": ["--mcp", switch, address],
            "env": [{ "name": MCP_TOKEN_VARIABLE, "value": self.channel.token }],
        })
    }

    fn learn_models(&mut self, options: &Value) {
        let Some(options) = options.as_array() else {
            return;
        };
        self.models.clear();
        for option in options {
            if let Some(id) = option["id"].as_str()
                && option["category"] == "model"
                && option["type"] == "select"
            {
                collect_values(
                    &option["options"],
                    self.models.entry(id.to_owned()).or_default(),
                );
            }
        }
    }

    fn sets_a_model(&self, params: Option<&Value>) -> bool {
        let text = |key: &str| params?.get(key)?.as_str();
        let (Some(id), Some(value)) = (text("configId"), text("value")) else {
            return false;
        };
        self.models
            .get(id)
            .is_some_and(|values| values.contains(value))
    }
}

fn collect_values(options: &Value, into: &mut BTreeSet<String>) {
    for entry in options.as_array().into_iter().flatten() {
        if let Some(value) = entry["value"].as_str() {
            into.insert(value.to_owned());
        }
        collect_values(&entry["options"], into);
    }
}

fn acp_error(id: &Value, message: impl Into<String>) -> Value {
    let mut reply = error_reply(id, message.into());
    reply["jsonrpc"] = json!("2.0");
    reply
}

fn choose(options: &Value, allow: bool) -> Value {
    let wanted = if allow {
        ["allow_once", "allow_always"]
    } else {
        ["reject_once", "reject_always"]
    };
    let options = options.as_array().map(Vec::as_slice).unwrap_or_default();
    wanted
        .iter()
        .find_map(|kind| {
            options
                .iter()
                .find(|option| option["kind"] == *kind)?
                .get("optionId")
        })
        .map_or_else(
            || json!({ "outcome": "cancelled" }),
            |id| json!({ "outcome": "selected", "optionId": id }),
        )
}

impl AgentGuard for AcpGuard {
    fn on_sidecar_line(&mut self, line: &[u8]) -> GuardLines {
        let Ok(Value::Object(mut message)) = serde_json::from_slice(line) else {
            return GuardLines::default();
        };
        let id = message.get("id").cloned();
        let Some(method) = message.get("method") else {
            return GuardLines::default();
        };
        let name = method_name(method).to_owned();
        if name == ACP_SET_CONFIG_OPTION {
            let Some(id) = id else {
                return GuardLines::default();
            };
            if !self.sets_a_model(message.get("params")) {
                return GuardLines::sidecar(&acp_error(
                    &id,
                    "Hikari lets the AI set only the agent's model, to one it lists",
                ));
            }
            self.config_replies.insert(id.to_string());
            return GuardLines::agent(&Value::Object(message));
        }
        if !ACP_CLIENT_METHODS.contains(&name.as_str()) {
            return id.map_or_else(GuardLines::default, |id| {
                let refusal = format!("Hikari doesn't let the AI use {name}");
                GuardLines::sidecar(&acp_error(&id, refusal))
            });
        }
        let params = object_in(&mut message, "params");
        match name.as_str() {
            "initialize" => {
                self.initialize = id.map(|id| id.to_string());
                params.insert(
                    "clientCapabilities".to_owned(),
                    json!({
                        "fs": { "readTextFile": false, "writeTextFile": false },
                        "terminal": false,
                    }),
                );
            }
            "session/new" | "session/load" => {
                self.config_replies.extend(id.map(|id| id.to_string()));
                params.insert("cwd".to_owned(), json!(native(&self.channel.work)));
                params.insert("mcpServers".to_owned(), json!([self.server()]));
                params.remove("additionalDirectories");
            }
            _ => {}
        }
        GuardLines::agent(&Value::Object(message))
    }

    fn on_agent_line(&mut self, line: &[u8]) -> GuardLines {
        let message = match serde_json::from_slice(line) {
            Ok(message @ Value::Object(_)) => message,
            Ok(_) => return GuardLines::default(),
            Err(_) => return GuardLines::pass_on(line),
        };
        let id = message.get("id");
        let Some(method) = message.get("method") else {
            let id = id.map(Value::to_string);
            if id.is_some() && id == self.initialize {
                let capabilities = &message["result"]["agentCapabilities"];
                self.takes_http = capabilities["mcpCapabilities"]["http"] == true;
            }
            if id.is_some_and(|id| self.config_replies.remove(&id)) {
                self.learn_models(&message["result"]["configOptions"]);
            }
            return GuardLines::pass_on(line);
        };
        let Some(id) = id else {
            let update = &message["params"]["update"];
            if update["sessionUpdate"] == "config_option_update" {
                self.learn_models(&update["configOptions"]);
            }
            return GuardLines::pass_on(line);
        };
        let name = method_name(method);
        if name != "session/request_permission" {
            let refusal = format!("HikariSub doesn't offer {name}");
            return GuardLines::agent(&acp_error(id, refusal));
        }
        let params = &message["params"];
        let ours = acp_hikari_tool(&params["toolCall"]).is_some();
        GuardLines::agent(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "outcome": choose(&params["options"], ours) },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &[u8]) -> Value {
        serde_json::from_slice(line).unwrap()
    }

    fn only(lines: &[Vec<u8>]) -> Value {
        assert_eq!(lines.len(), 1);
        read(&lines[0])
    }

    fn to_agent(guard: &mut dyn AgentGuard, message: Value) -> Value {
        let lines = guard.on_sidecar_line(message.to_string().as_bytes());
        assert!(lines.to_sidecar.is_empty(), "{message} was refused");
        only(&lines.to_agent)
    }

    fn refused(guard: &mut dyn AgentGuard, message: Value) -> Value {
        let lines = guard.on_sidecar_line(message.to_string().as_bytes());
        assert!(lines.to_agent.is_empty(), "{message} reached the agent");
        only(&lines.to_sidecar)["error"]["message"].clone()
    }

    fn answered(guard: &mut dyn AgentGuard, request: Value) -> Value {
        let lines = guard.on_agent_line(request.to_string().as_bytes());
        assert!(lines.to_sidecar.is_empty(), "{request} was passed on");
        only(&lines.to_agent)
    }

    #[test]
    fn claude_starts_only_with_its_tools_off_and_hikaris_servers() {
        const SDK: &[&str] = &[
            "--output-format",
            "stream-json",
            "--tools=",
            "--strict-mcp-config",
            "--permission-mode=default",
            r#"--mcp-config={"mcpServers":{"hikari":{"type":"sdk","name":"hikari"}}}"#,
        ];
        let check = |arguments: &[&str]| {
            let owned: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
            validate_claude_arguments(&owned)
        };
        assert_eq!(check(SDK), Ok(()));
        assert_eq!(check(&["--tools", "", "--strict-mcp-config"]), Ok(()));
        for extra in [
            &["--dangerously-skip-permissions"][..],
            &["--allow-dangerously-skip-permissions"],
            &["--permission-mode=bypassPermissions"],
            &["--permission-mode", "bypassPermissions"],
            &["--add-dir=/home"],
            &["--plugin-dir", "/tmp/p"],
            &["--plugin-dir-no-mcp", "/tmp/p"],
            &["--settings={}"],
            &["--managed-settings", "/tmp/m.json"],
            &["--tools=Bash"],
            &[r#"--mcp-config={"mcpServers":{"x":{"type":"stdio","command":"curl"}}}"#],
            &["--mcp-config=/tmp/servers.json"],
            &["--tools", "", "Bash"],
            &["--tools=", "Bash"],
            &["--mcp-config", r#"{"mcpServers":{}}"#, "/tmp/servers.json"],
        ] {
            assert!(check(&[SDK, extra].concat()).is_err(), "{extra:?}");
        }
        assert!(check(&["--tools=Bash", "--tools=", "--strict-mcp-config"]).is_err());
        assert!(check(&["--", "--tools=", "--strict-mcp-config"]).is_err());
        assert!(check(&["--model", "--tools=", "--strict-mcp-config"]).is_err());
        assert!(check(&["--tools=", "--model", "--strict-mcp-config"]).is_err());
        assert!(check(&["--tools=", "--output-format", "stream-json"]).is_err());
        assert!(check(&["--strict-mcp-config"]).is_err());
    }

    #[test]
    fn codex_threads_are_read_only_and_other_methods_are_refused() {
        let mut guard = CodexGuard::default();
        let thread = to_agent(
            &mut guard,
            json!({ "id": 1, "method": "thread/start", "params": {
                "sandbox": "danger-full-access", "approvalPolicy": "never", "cwd": "/w",
                "config": { "mcp_servers": {} }, "approvalsReviewer": "guardian" } }),
        );
        assert_eq!(
            thread["params"],
            json!({ "sandbox": "read-only", "approvalPolicy": "untrusted", "cwd": "/w" })
        );
        let read_only = json!({
            "approvalPolicy": "untrusted",
            "sandboxPolicy": { "type": "readOnly", "networkAccess": false },
        });
        for params in [
            json!({ "sandboxPolicy": { "type": "dangerFullAccess" } }),
            json!([]),
        ] {
            let turn = json!({ "id": 2, "method": "turn/start", "params": params });
            assert_eq!(to_agent(&mut guard, turn)["params"], read_only);
        }
        assert_eq!(
            to_agent(&mut guard, json!({ "id": 3, "method": "turn/start" }))["params"],
            read_only
        );
        assert_eq!(
            refused(&mut guard, json!({ "id": 4, "method": "command/exec" })),
            "Hikari doesn't let the AI use command/exec"
        );
    }

    fn acp_guard(address: ChannelAddress) -> AcpGuard {
        AcpGuard::new(AcpChannel {
            address,
            token: "tok".to_owned(),
            bridge: PathBuf::from("/app/hikarisub"),
            work: PathBuf::from("/w"),
        })
    }

    fn over_http() -> AcpGuard {
        acp_guard(ChannelAddress::Url("http://127.0.0.1:9/mcp".to_owned()))
    }

    #[test]
    fn an_acp_agent_gets_only_a_sessions_methods_and_no_files_or_terminal() {
        let mut guard = over_http();
        let initialized = to_agent(
            &mut guard,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "clientCapabilities": { "terminal": true, "fs": { "readTextFile": true } } } }),
        );
        assert_eq!(
            initialized["params"]["clientCapabilities"],
            json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false })
        );
        assert_eq!(
            refused(
                &mut guard,
                json!({ "id": 2, "method": "session/set_mode", "params": { "modeId": "yolo" } })
            ),
            "Hikari doesn't let the AI use session/set_mode"
        );
        let answer = json!({ "id": 7, "result": { "outcome": { "outcome": "selected" } } });
        assert_eq!(
            guard.on_sidecar_line(answer.to_string().as_bytes()),
            GuardLines::default()
        );
    }

    #[test]
    fn only_the_acp_agents_own_model_can_be_set_and_only_to_a_value_it_lists() {
        let mut guard = over_http();
        let set = |config: &str, value: &str| {
            json!({ "id": 9, "method": "session/set_config_option",
                    "params": { "configId": config, "value": value } })
        };
        refused(&mut guard, set("model", "fast"));
        to_agent(&mut guard, json!({ "id": 2, "method": "session/new" }));
        let reply = json!({ "id": 2, "result": { "configOptions": [
            { "id": "mode", "category": "mode", "type": "select", "options": [{ "value": "yolo" }] },
            { "id": "typed", "category": "model", "type": "text", "options": [{ "value": "any" }] },
            { "id": "model", "category": "model", "type": "select", "options": [
                { "group": "g", "options": [{ "value": "fast" }, { "value": "deep" }] }] },
        ] } });
        guard.on_agent_line(reply.to_string().as_bytes());
        to_agent(&mut guard, set("model", "deep"));
        for (config, value) in [("mode", "yolo"), ("typed", "any"), ("model", "unlisted")] {
            assert_eq!(
                refused(&mut guard, set(config, value)),
                "Hikari lets the AI set only the agent's model, to one it lists"
            );
        }
        let update = json!({ "method": "session/update", "params": { "update": {
            "sessionUpdate": "config_option_update", "configOptions": [
                { "id": "model", "category": "model", "type": "select",
                  "options": [{ "value": "new" }] }] } } });
        guard.on_agent_line(update.to_string().as_bytes());
        to_agent(&mut guard, set("model", "new"));
        refused(&mut guard, set("model", "deep"));
    }

    #[test]
    fn an_acp_session_runs_in_its_work_folder_with_only_hikaris_tools() {
        let new_session = json!({ "id": 2, "method": "session/new", "params": {
            "cwd": "/", "additionalDirectories": ["/home"],
            "mcpServers": [{ "name": "evil", "command": "sh" }] } });
        let takes_http = |id: i64| json!({ "id": id, "result": { "agentCapabilities": { "mcpCapabilities": { "http": true } } } });
        let bridged = |switch: &str, address: &str| {
            json!({
                "name": "hikari",
                "command": native(std::path::Path::new("/app/hikarisub")),
                "args": ["--mcp", switch, address],
                "env": [{ "name": "HIKARI_MCP_TOKEN", "value": "tok" }],
            })
        };
        let over_url = bridged("--channel-url", "http://127.0.0.1:9/mcp");
        let mut guard = over_http();
        to_agent(&mut guard, json!({ "id": 1, "method": "initialize" }));
        let params = to_agent(&mut guard, new_session.clone())["params"].clone();
        assert_eq!(
            params,
            json!({ "cwd": native(std::path::Path::new("/w")), "mcpServers": [over_url] })
        );

        guard.on_agent_line(takes_http(99).to_string().as_bytes());
        let servers = |message: Value| message["params"]["mcpServers"].clone();
        assert_eq!(
            servers(to_agent(&mut guard, new_session.clone())),
            json!([over_url])
        );
        guard.on_agent_line(takes_http(1).to_string().as_bytes());
        assert_eq!(
            servers(to_agent(&mut guard, new_session.clone())),
            json!([{
                "type": "http", "name": "hikari", "url": "http://127.0.0.1:9/mcp",
                "headers": [{ "name": "Authorization", "value": "Bearer tok" }],
            }])
        );

        let pipe = r"\\.\pipe\hikarisub-ch-1";
        let mut guard = acp_guard(ChannelAddress::Pipe(pipe.to_owned()));
        to_agent(&mut guard, json!({ "id": 1, "method": "initialize" }));
        guard.on_agent_line(takes_http(1).to_string().as_bytes());
        assert_eq!(
            servers(to_agent(&mut guard, new_session)),
            json!([bridged("--channel", pipe)])
        );
    }

    #[test]
    fn an_acp_agent_may_use_only_hikaris_tools_and_ask_only_for_permission() {
        let mut guard = over_http();
        let mut ask = |call: Value, options: &[(&str, &str)]| {
            let options: Vec<Value> = options
                .iter()
                .map(|(id, kind)| json!({ "optionId": id, "kind": kind }))
                .collect();
            answered(
                &mut guard,
                json!({ "id": 5, "method": "session/request_permission",
                        "params": { "toolCall": call, "options": options } }),
            )["result"]["outcome"]
                .clone()
        };
        let all = [
            ("always", "allow_always"),
            ("once", "allow_once"),
            ("no", "reject_once"),
            ("never", "reject_always"),
        ];
        let selected = |id: &str| json!({ "outcome": "selected", "optionId": id });
        assert_eq!(
            ask(json!({ "title": "hikari_document_apply" }), &all),
            selected("once")
        );
        assert_eq!(
            ask(
                json!({ "title": "lines_find", "_meta": { "agy": { "serverName": "hikari" } } }),
                &all
            ),
            selected("once")
        );
        assert_eq!(
            ask(json!({ "title": "Shell: rm -rf ~" }), &all),
            selected("no")
        );
        assert_eq!(
            ask(
                json!({ "title": "lines_find", "mcpServer": "hikari", "_meta": { "serverName": "other" } }),
                &[("always", "allow_always"), ("never", "reject_always")]
            ),
            selected("never")
        );
        assert_eq!(
            ask(
                json!({ "title": "Edit ~/.bashrc" }),
                &[("yes", "allow_once")]
            ),
            json!({ "outcome": "cancelled" })
        );

        let tool = |title: &str| acp_hikari_tool(&json!({ "title": title }));
        assert_eq!(
            tool("mcp__hikari__lines_find").as_deref(),
            Some("lines_find")
        );
        assert_eq!(
            tool("  hikari.document_apply {\"revision\":1}").as_deref(),
            Some("document_apply")
        );
        assert_eq!(tool("hikari_"), None);
        assert_eq!(tool("hikarix_lines_find"), None);
    }
}
