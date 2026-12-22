use crate::grants::{GrantScope, GrantSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRpcError {
    pub code: i32,
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<Value>>,
}

impl PluginRpcError {
    pub fn refused(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: -32000,
            kind: kind.into(),
            message: message.into(),
            data: None,
        }
    }

    pub fn with_reason(mut self, reason: &str) -> Self {
        self.data = Some(Box::new(serde_json::json!({ "reason": reason })));
        self
    }

    pub fn permission_denied(message: impl Into<String>) -> Self {
        Self {
            code: -32001,
            kind: "permission_denied".into(),
            message: message.into(),
            data: None,
        }
    }

    pub fn unknown_operation(operation: impl Into<String>) -> Self {
        let op = operation.into();
        Self {
            code: -32601,
            kind: "unknown_operation".into(),
            message: format!("unknown operation: {op}"),
            data: None,
        }
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            kind: "invalid_params".into(),
            message: message.into(),
            data: None,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: -32603,
            kind: "internal_error".into(),
            message: message.into(),
            data: None,
        }
    }
}

impl std::fmt::Display for PluginRpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.kind, self.code, self.message)
    }
}

impl std::error::Error for PluginRpcError {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginLifecycleEvent {
    Ready,
    Stopped,
    Disabled,
    Reloaded { version: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginPanelMessage {
    pub plugin_id: String,
    pub panel_id: String,
    pub payload: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<PluginRpcError>,
}

impl RpcResponse {
    pub fn ok(id: Option<Value>, result: Value) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Option<Value>, error: PluginRpcError) -> Self {
        Self {
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// Shared L0 bridge injected by `hikari-app` (L4) for both WASM plugins and web view panels.
pub trait PluginApiBridge: Send + Sync {
    fn dispatch_rpc(
        &self,
        plugin_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, PluginRpcError>;

    fn notify_panel_ready(&self, _plugin_id: &str, _panel_id: &str) {}

    fn notify_panel_closed(&self, _plugin_id: &str, _panel_id: &str) {}

    fn log_panel_warning(&self, _plugin_id: &str, _panel_title: &str, _message: &str) {}
}

/// Verifies that `grants` authorizes `method` before dispatching an RPC call.
pub fn check_rpc_grant(
    grants: &GrantSet,
    method: &str,
    _params: &Value,
) -> Result<(), PluginRpcError> {
    if grants.allows_operation(method) {
        return Ok(());
    }
    let scope = GrantScope::for_operation(method);
    Err(PluginRpcError::permission_denied(format!(
        "operation '{method}' requires grant {scope:?}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rpc_grant_check_enforces_scope_and_codes() {
        let mut grants = GrantSet::default();
        grants.allow(GrantScope::ApiRead);
        assert!(check_rpc_grant(&grants, "lines.list", &json!({})).is_ok());

        let denied = check_rpc_grant(&grants, "vcs.refs", &json!({})).unwrap_err();
        assert_eq!(denied.code, -32001);
        assert_eq!(denied.kind, "permission_denied");

        grants.allow(GrantScope::VcsRead);
        assert!(check_rpc_grant(&grants, "vcs.refs", &json!({})).is_ok());
    }
}
