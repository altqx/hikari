#![forbid(unsafe_code)]

pub mod agent_controller;
pub mod agent_threads;
pub mod ai_review;
pub mod broker;
pub mod ca_bundle;
pub mod cited_answer;
pub mod cli;
mod command_arguments;
mod command_line;
pub mod compaction;
pub mod config_store;
pub mod features;
pub mod file_diff;
pub mod follow;
pub mod http_relay;
pub mod inline;
pub mod inline_controller;
pub mod inline_run;
pub mod instructions;
pub mod mcp_bridge;
pub mod mcp_clients;
pub mod mcp_server;
pub mod mentions;
pub mod model_picker;
pub mod plugin_tools;
pub mod policy;
pub mod project_keys;
pub mod providers;
pub mod requests;
pub mod review_controller;
pub mod sandbox;
pub mod search_suggestions;
pub mod settings_controller;
pub mod sidecar_host;
pub mod signin;
pub mod swarm;
pub mod swarm_merge;
pub mod tasks;
pub mod thread;
pub mod tools;
pub mod updater;
pub mod workflows;

use serde_json::Value;

/// Caller identity passed through [`AiApiHost`] calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiCaller {
    pub id: String,
    pub label: String,
    pub reviewed: bool,
    pub all_documents: bool,
    pub attached: Vec<u64>,
    pub skills: bool,
    pub project: Option<String>,
    pub script_approved: bool,
    pub approved_package: Option<String>,
}

impl ApiCaller {
    pub fn new(id: impl Into<String>, label: impl Into<String>, reviewed: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            reviewed,
            all_documents: false,
            attached: Vec::new(),
            skills: false,
            project: None,
            script_approved: false,
            approved_package: None,
        }
    }
}

pub mod api_errors {
    pub const UNAVAILABLE: &str = "unavailable";
    pub const REFUSED: &str = "refused";
    pub const NOT_FOUND: &str = "not_found";
    pub const NOT_GRANTED: &str = "not_granted";
    pub const INVALID_PARAMS: &str = "invalid_params";
    pub const CONFLICT: &str = "conflict";
    pub const STALE_REVISION: &str = "stale_revision";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    pub data: Option<Value>,
}

impl ApiError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(code: impl Into<String>, message: impl Into<String>, data: Value) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data: Some(data),
        }
    }
}

/// Receives the result of a submitted operation.
pub type ApiReply = Box<dyn FnOnce(Result<Value, ApiError>) + Send>;

/// Whether somebody still waits for the result of a submitted operation.
pub type StillWaiting = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

/// A call that refuses once it isn't about the same thing any more.
#[derive(Debug, Clone, PartialEq)]
pub struct SettledCall {
    pub params: Value,
    /// The user has to be asked whatever they allowed before.
    pub must_ask: bool,
    /// What the user is told: a name for the interface to translate, and the text.
    pub about: Vec<(String, String)>,
}

/// Host bridge for invoking HikariSub API operations from the AI sidecar or MCP server.
pub trait AiApiHost: Send + Sync {
    /// Waits for the result, so the thread that runs the operations must use [`Self::submit`].
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError>;

    /// Hands the result to `done` and never waits for the calling thread itself.
    fn submit(&self, caller: &ApiCaller, method: &str, params: Value, done: ApiReply) {
        done(self.call(caller, method, params));
    }

    /// As [`Self::submit`], but slow work ends early once nobody is `waiting` for its result.
    fn submit_while(
        &self,
        caller: &ApiCaller,
        method: &str,
        params: Value,
        _waiting: StillWaiting,
        done: ApiReply,
    ) {
        self.submit(caller, method, params, done);
    }

    fn is_write_operation(&self, method: &str) -> bool {
        policy::is_change(method)
    }

    fn write_target(&self, _caller: &ApiCaller, _params: &Value) -> Option<String> {
        None
    }

    /// Whether the app runs code or reads settings from `path`.
    fn holds_code_or_settings(&self, _path: &str) -> bool {
        true
    }

    /// Settles what a Git change is about before the user is asked. `None` when that isn't needed.
    fn settle(
        &self,
        _caller: &ApiCaller,
        _operation: &str,
        _params: &Value,
    ) -> Result<Option<SettledCall>, ApiError> {
        Ok(None)
    }

    fn operation_summary(&self, _method: &str) -> Option<String> {
        None
    }

    fn api_reference(&self) -> Value {
        serde_json::json!({
            "version": 1,
            "operations": []
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyError {
    pub message: String,
}

/// Signature verifier injected from L4 for sidecar release manifests and archives.
pub trait SignatureVerifier: Send + Sync {
    fn verify(&self, payload: &[u8], signature: &str, public_key: &str) -> Result<(), VerifyError>;
}

/// Simple synchronous HTTP GET seam for low-volume metadata checks (e.g. CLI latest versions).
pub trait HttpFetcher: Send + Sync {
    fn get(&self, url: &str, max_bytes: usize, timeout_ms: u64) -> Result<Vec<u8>, String>;
}

/// Encodes `bytes` as standard base64.
pub fn encode_base64(bytes: &[u8]) -> String {
    let mut out = vec![0u8; hikari_base64::encoded_len(bytes.len())];
    hikari_base64::encode_into(bytes, &mut out);
    String::from_utf8(out).expect("base64 output is ASCII")
}

/// Decodes a standard base64 string (optionally stripping a `data:...;base64,` prefix and ASCII whitespace).
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let payload = input.split_once(";base64,").map_or(input, |(_, rest)| rest);
    if payload.bytes().any(|b| b.is_ascii_whitespace()) {
        let cleaned: Vec<u8> = payload
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        hikari_base64::decode(&cleaned)
    } else {
        hikari_base64::decode(payload.as_bytes())
    }
}
