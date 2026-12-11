#![forbid(unsafe_code)]

pub mod cli;
pub mod compaction;
pub mod inline;
pub mod instructions;
pub mod plugin_tools;
pub mod policy;
pub mod providers;
pub mod search_suggestions;
pub mod tasks;
pub mod thread;

use serde_json::Value;

/// Caller identity passed through [`AiApiHost`] calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiCaller {
    pub id: String,
    pub label: String,
    pub reviewed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub code: i32,
    pub message: String,
    pub data: Option<Value>,
}

/// Host bridge for invoking HikariSub API operations from the AI sidecar or MCP server.
pub trait AiApiHost: Send + Sync {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError>;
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
