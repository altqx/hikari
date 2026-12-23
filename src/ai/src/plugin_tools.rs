use std::sync::{Arc, Mutex};

use hikari_api::schema::validate;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::policy::PLUGIN_TOOL_OPERATION;
use crate::sidecar_host::{
    AiSidecarHost, SidecarRequest, SidecarState, WeakSidecarHost, fail_api, rpc,
};
use crate::{ApiError, api_errors};

pub const PLUGIN_TOOL_NAME_LIMIT: usize = 64;
pub const PLUGIN_TOOLS_SET: &str = "_hikari/pluginTools.set";
pub const PLUGIN_TOOLS_CALL: &str = "_hikari/pluginTools.call";

pub type PluginToolAnswer = Box<dyn FnOnce(Result<Value, ApiError>) + Send>;
pub type RunPluginTool = Arc<dyn Fn(PluginToolEntry, Value, PluginToolAnswer) + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub struct PluginToolEntry {
    pub plugin: String,
    pub plugin_name: String,
    pub english_plugin_name: String,
    pub command: String,
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub result: Value,
    pub declared_read_only: bool,
    pub trusted: bool,
}

impl PluginToolEntry {
    pub fn read_only(&self) -> bool {
        self.declared_read_only && self.trusted
    }
}

pub fn plugin_tool_name(plugin: &str, command: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(plugin.as_bytes());
    hasher.update(b"/");
    hasher.update(command.as_bytes());
    let digest = hasher.finalize();
    let hex_prefix = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    let mut name = format!("p_{hex_prefix}_{}", command.replace('-', "_"));
    if name.len() > PLUGIN_TOOL_NAME_LIMIT {
        let mut cut = PLUGIN_TOOL_NAME_LIMIT;
        while cut > 0 && !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name.truncate(cut);
    }
    name
}

pub fn plugin_tool_call_params(tool: &PluginToolEntry, arguments: Value) -> Value {
    json!({
        "plugin": tool.plugin,
        "pluginName": tool.plugin_name,
        "command": tool.command,
        "tool": tool.name,
        "arguments": arguments,
        "readOnly": tool.read_only(),
    })
}

fn misfit(schema: &Value, value: &Value) -> Option<String> {
    let failure = validate(schema, value, &Map::new())?;
    let place = if failure.path.is_empty() {
        "its root"
    } else {
        &failure.path
    };
    Some(format!("{place}: {}", failure.message))
}

#[derive(Default)]
struct State {
    tools: Vec<PluginToolEntry>,
    run: Option<RunPluginTool>,
    host: Option<WeakSidecarHost>,
    sidecar_has_tools: bool,
}

/// The AI tools of plugins: tells the sidecar about them, and checks, gates and runs every call.
#[derive(Clone, Default)]
pub struct PluginTools {
    state: Arc<Mutex<State>>,
}

impl PluginTools {
    pub fn set_run(&self, run: RunPluginTool) {
        self.state.lock().expect("plugin tools").run = Some(run);
    }

    pub fn set_tools(&self, tools: Vec<PluginToolEntry>) {
        {
            let mut state = self.state.lock().expect("plugin tools");
            if state.tools == tools {
                return;
            }
            state.tools = tools;
        }
        self.announce();
    }

    /// Tells a sidecar that has just started about the tools.
    pub fn host_ready(&self) {
        self.state.lock().expect("plugin tools").sidecar_has_tools = false;
        self.announce();
    }

    fn announce(&self) {
        let host = self.state.lock().expect("plugin tools").host.clone();
        let Some(host) = host.filter(|host| host.state() == SidecarState::Ready) else {
            return;
        };
        let tools: Vec<Value> = {
            let mut state = self.state.lock().expect("plugin tools");
            if state.tools.is_empty() && !state.sidecar_has_tools {
                return;
            }
            state.sidecar_has_tools = !state.tools.is_empty();
            state.tools.iter().map(announced).collect()
        };
        let _ = host.request(
            PLUGIN_TOOLS_SET,
            json!({ "tools": tools }),
            Box::new(|_| {}),
        );
    }

    pub fn attach(&self, host: &AiSidecarHost) {
        let gate = host.weak();
        self.state.lock().expect("plugin tools").host = Some(gate.clone());
        let tools = self.clone();
        host.handle(
            PLUGIN_TOOLS_CALL,
            Arc::new(move |params: Value, request: Arc<SidecarRequest>| {
                tools.call(&gate, &params, request);
            }),
        );
    }

    fn call(&self, gate: &WeakSidecarHost, params: &Value, request: Arc<SidecarRequest>) {
        let tool = params["tool"].as_str().and_then(|name| {
            let state = self.state.lock().expect("plugin tools");
            state.tools.iter().find(|tool| tool.name == name).cloned()
        });
        let arguments = Some(&params["arguments"]).filter(|arguments| arguments.is_object());
        let (Some(tool), Some(arguments)) = (tool, arguments) else {
            let needs = format!("{PLUGIN_TOOLS_CALL} needs a plugin tool's name and its arguments");
            return request.fail(rpc::INVALID_PARAMS, needs, Value::Null);
        };
        if let Some(misfit) = misfit(&tool.parameters, arguments) {
            let message = format!("{}'s arguments don't fit at {misfit}", tool.name);
            return fail_api(&request, ApiError::new(api_errors::INVALID_PARAMS, message));
        }
        let session = params["sessionId"].as_str().unwrap_or_default();
        if session.is_empty() {
            if tool.read_only() {
                return self.run(tool, arguments.clone(), request);
            }
            let message =
                "HikariSub's MCP server runs only the read tools of plugins whose marks you trust.";
            return fail_api(&request, ApiError::new(api_errors::NOT_GRANTED, message));
        }
        let gated = plugin_tool_call_params(&tool, arguments.clone());
        let (tools, arguments) = (self.clone(), arguments.clone());
        gate.gate_session(
            session,
            PLUGIN_TOOL_OPERATION,
            &gated,
            request,
            Box::new(move |admitted| tools.run(tool, arguments, admitted)),
        );
    }

    fn run(&self, tool: PluginToolEntry, arguments: Value, request: Arc<SidecarRequest>) {
        let run = self.state.lock().expect("plugin tools").run.clone();
        let (name, result) = (tool.plugin_name.clone(), tool.result.clone());
        let Some(run) = run else {
            let message = format!("{name} isn't running.");
            return fail_api(&request, ApiError::new(api_errors::UNAVAILABLE, message));
        };
        let answer = move |answer: Result<Value, ApiError>| {
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => return fail_api(&request, error),
            };
            let misfit = (!result.is_null()).then(|| misfit(&result, &answer));
            if let Some(misfit) = misfit.flatten() {
                let message =
                    format!("{name}'s answer doesn't match its result schema at {misfit}");
                return fail_api(&request, ApiError::new(api_errors::UNAVAILABLE, message));
            }
            request.respond(json!({ "result": answer }));
        };
        run(tool, arguments, Box::new(answer));
    }
}

fn announced(tool: &PluginToolEntry) -> Value {
    let plugin = if tool.english_plugin_name.is_empty() {
        &tool.plugin_name
    } else {
        &tool.english_plugin_name
    };
    json!({
        "name": tool.name,
        "description": format!("{plugin}: {}", tool.description),
        "inputSchema": tool.parameters,
        "readOnly": tool.read_only(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_tool_name_hash_and_safe_chars() {
        assert_eq!(
            plugin_tool_name("org.example.words", "count"),
            "p_d9d72246_count"
        );
        assert_eq!(
            &plugin_tool_name("org.example.words", "word-count")[11..],
            "word_count"
        );
        assert_eq!(
            plugin_tool_name("org.example.words", &"a".repeat(80)).len(),
            PLUGIN_TOOL_NAME_LIMIT
        );
    }
}
