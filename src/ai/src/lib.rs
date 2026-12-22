#![forbid(unsafe_code)]

pub mod agent_controller;
pub mod agent_threads;
pub mod ai_review;
pub mod broker;
pub mod ca_bundle;
pub mod cited_answer;
pub mod cli;
pub mod compaction;
pub mod config_store;
pub mod features;
pub mod file_diff;
pub mod http_relay;
pub mod inline;
pub mod inline_controller;
pub mod inline_run;
pub mod instructions;
pub mod mcp_bridge;
pub mod mcp_clients;
pub mod mcp_server;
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
pub mod tasks;
pub mod thread;
pub mod tools;
pub mod updater;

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

/// Host bridge for invoking HikariSub API operations from the AI sidecar or MCP server.
pub trait AiApiHost: Send + Sync {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError>;

    fn is_write_operation(&self, method: &str) -> bool {
        matches!(
            method,
            "document.apply"
                | "commands.run"
                | "settings.set"
                | "workspace.open"
                | "workspace.close"
                | "workspace.save"
                | "project.write"
                | "files.write"
                | "automation.run"
                | "plugins.install"
                | "plugins.scaffold"
                | "plugins.run"
                | "typeset.apply"
                | "effects.apply"
                | "keyframes.set"
                | "discord.set"
                | "selection.set"
                | "panels.open"
                | "panels.close"
                | "panels.focus"
                | "settings.open"
                | "marks.set"
                | "marks.clear"
                | "status_items.set"
        )
    }

    fn write_target(&self, _caller: &ApiCaller, _params: &Value) -> Option<String> {
        None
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
