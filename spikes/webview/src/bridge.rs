use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThemeTokens {
    pub dark: bool,
    pub background: String,
    pub surface: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub border: String,
}

impl ThemeTokens {
    pub fn dark_default() -> Self {
        Self {
            dark: true,
            background: "#181920".to_string(),
            surface: "#22242e".to_string(),
            text: "#eceff4".to_string(),
            muted: "#9aa3b2".to_string(),
            accent: "#6aa6ff".to_string(),
            border: "#343846".to_string(),
        }
    }

    pub fn light_default() -> Self {
        Self {
            dark: false,
            background: "#f5f6f9".to_string(),
            surface: "#ffffff".to_string(),
            text: "#1d2026".to_string(),
            muted: "#5f6675".to_string(),
            accent: "#2563eb".to_string(),
            border: "#d6dae3".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitPayload {
    pub plugin_id: String,
    pub locale: String,
    pub theme: ThemeTokens,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcEnvelope {
    Rpc {
        id: Value,
        method: String,
        #[serde(default)]
        params: Value,
    },
    Shortcut {
        key: String,
        ctrl: bool,
        shift: bool,
        alt: bool,
    },
    TestReport {
        name: String,
        passed: bool,
        detail: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcReply {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i32,
    pub kind: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct GrantSet {
    allowed_methods: BTreeSet<String>,
}

impl GrantSet {
    pub fn from_methods<I, S>(methods: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            allowed_methods: methods.into_iter().map(Into::into).collect(),
        }
    }

    pub fn allows(&self, method: &str) -> bool {
        self.allowed_methods.contains(method)
    }
}

pub fn handle_rpc(grants: &GrantSet, id: Value, method: &str, params: &Value) -> RpcReply {
    if !grants.allows(method) {
        return RpcReply {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(RpcError {
                code: -32001,
                kind: "permission_denied",
                message: format!("method {method:?} is not granted to this plugin"),
            }),
        };
    }
    let result = match method {
        "api.version" => json!({ "version": 1 }),
        "document.line_count" => json!({ "count": 42 }),
        "settings.get" => {
            let key = params.get("key").and_then(Value::as_str).unwrap_or("");
            json!({ "key": key, "value": "default" })
        }
        _ => {
            return RpcReply {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(RpcError {
                    code: -32601,
                    kind: "unknown_operation",
                    message: format!("unknown method {method:?}"),
                }),
            };
        }
    };
    RpcReply {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    }
}

pub fn build_init_script(payload: &InitPayload) -> String {
    let encoded = serde_json::to_string(payload).expect("init payload serializes");
    format!(
        r#"(function() {{
  const init = {encoded};
  let nextId = 1;
  const pending = new Map();
  const themeListeners = new Set();

  function applyCssVars(t) {{
    const root = document.documentElement;
    if (!root) return;
    root.style.setProperty('--hikari-bg', t.background);
    root.style.setProperty('--hikari-surface', t.surface);
    root.style.setProperty('--hikari-text', t.text);
    root.style.setProperty('--hikari-muted', t.muted);
    root.style.setProperty('--hikari-accent', t.accent);
    root.style.setProperty('--hikari-border', t.border);
    root.dataset.hikariTheme = t.dark ? 'dark' : 'light';
  }}

  function post(envelope) {{
    window.ipc.postMessage(JSON.stringify(envelope));
  }}

  const api = {{
    pluginId: init.plugin_id,
    locale: init.locale,
    theme: Object.freeze({{ ...init.theme }}),
    call(method, params) {{
      return new Promise((resolve, reject) => {{
        const id = nextId++;
        pending.set(id, {{ resolve, reject }});
        post({{ kind: 'rpc', id, method: String(method), params: params ?? null }});
      }});
    }},
    onTheme(fn) {{
      themeListeners.add(fn);
      return () => themeListeners.delete(fn);
    }},
    reportTest(name, passed, detail) {{
      post({{ kind: 'test_report', name: String(name), passed: !!passed, detail: String(detail ?? '') }});
    }},
  }};

  Object.defineProperty(window, '__hikariReply', {{
    value(reply) {{
      const entry = pending.get(reply.id);
      if (!entry) return;
      pending.delete(reply.id);
      if (reply.error) entry.reject(reply.error);
      else entry.resolve(reply.result);
    }},
    configurable: false,
    writable: false,
  }});

  Object.defineProperty(window, '__hikariTheme', {{
    value(nextTheme) {{
      api.theme = Object.freeze({{ ...nextTheme }});
      applyCssVars(api.theme);
      for (const fn of themeListeners) {{
        try {{ fn(api.theme); }} catch (_) {{}}
      }}
    }},
    configurable: false,
    writable: false,
  }});

  Object.defineProperty(window, 'hikari', {{
    value: api,
    configurable: false,
    writable: false,
  }});

  applyCssVars(api.theme);
  if (!document.documentElement && typeof MutationObserver !== 'undefined') {{
    const obs = new MutationObserver(() => {{
      if (document.documentElement) {{
        applyCssVars(api.theme);
        obs.disconnect();
      }}
    }});
    obs.observe(document, {{ childList: true }});
  }}
  document.addEventListener('DOMContentLoaded', () => applyCssVars(api.theme));

  window.addEventListener('keydown', (e) => {{
    const target = e.target;
    const editable = target && (
      target.tagName === 'INPUT' ||
      target.tagName === 'TEXTAREA' ||
      target.isContentEditable
    );
    const key = e.key.toLowerCase();
    const isSave = (e.ctrlKey || e.metaKey) && !e.altKey && key === 's';
    const isPalette = (e.ctrlKey || e.metaKey) && e.shiftKey && !e.altKey && key === 'p';
    const isUndo = (e.ctrlKey || e.metaKey) && !e.altKey && key === 'z';
    const isEscape = key === 'escape';
    if (isSave || isPalette || isEscape || (!editable && isUndo)) {{
      e.preventDefault();
      post({{
        kind: 'shortcut',
        key: e.key,
        ctrl: !!(e.ctrlKey || e.metaKey),
        shift: !!e.shiftKey,
        alt: !!e.altKey,
      }});
    }}
  }}, true);
}})();"#
    )
}

pub fn reply_script(reply: &RpcReply) -> String {
    let encoded = serde_json::to_string(reply).expect("reply serializes");
    format!("window.__hikariReply({encoded});")
}

pub fn theme_push_script(theme: &ThemeTokens) -> String {
    let encoded = serde_json::to_string(theme).expect("theme serializes");
    format!("window.__hikariTheme({encoded});")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_gate_rpc_methods() {
        let grants = GrantSet::from_methods(["api.version", "document.line_count"]);
        let ok = handle_rpc(&grants, json!(1), "api.version", &Value::Null);
        assert_eq!(ok.result, Some(json!({ "version": 1 })));
        assert!(ok.error.is_none());

        let denied = handle_rpc(&grants, json!(2), "files.read_secret", &Value::Null);
        assert!(denied.result.is_none());
        assert_eq!(denied.error.unwrap().kind, "permission_denied");
    }

    #[test]
    fn init_script_embeds_theme_and_locale_before_load() {
        let script = build_init_script(&InitPayload {
            plugin_id: "demo".to_string(),
            locale: "ja-JP".to_string(),
            theme: ThemeTokens::dark_default(),
        });
        assert!(script.contains("\"locale\":\"ja-JP\""));
        assert!(script.contains("#181920"));
        assert!(script.contains("window.ipc.postMessage"));
    }

    #[test]
    fn parses_rpc_and_shortcut_envelopes() {
        let rpc: IpcEnvelope =
            serde_json::from_str(r#"{"kind":"rpc","id":7,"method":"api.version","params":{}}"#)
                .unwrap();
        assert!(matches!(rpc, IpcEnvelope::Rpc { method, .. } if method == "api.version"));

        let sc: IpcEnvelope = serde_json::from_str(
            r#"{"kind":"shortcut","key":"s","ctrl":true,"shift":false,"alt":false}"#,
        )
        .unwrap();
        assert!(matches!(sc, IpcEnvelope::Shortcut { ctrl: true, .. }));
    }
}
