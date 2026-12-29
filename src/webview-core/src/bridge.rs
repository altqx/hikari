use hikari_plugin_protocol::RpcResponse;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_IPC_ENVELOPE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThemeTokens {
    pub dark: bool,
    pub background: String,
    pub surface: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub border: String,
    pub field: String,
    pub warning: String,
    pub danger: String,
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
            field: "#1c1e26".to_string(),
            warning: "#e5b567".to_string(),
            danger: "#e06c75".to_string(),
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
            field: "#ffffff".to_string(),
            warning: "#9a6700".to_string(),
            danger: "#c4314b".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InitPayload {
    pub plugin_id: String,
    pub panel_id: String,
    pub locale: String,
    pub theme: ThemeTokens,
    pub settings: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardedShortcut {
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcEnvelope {
    Rpc {
        id: Option<Value>,
        method: String,
        #[serde(default)]
        params: Value,
    },
    Shortcut {
        key: String,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        alt: bool,
    },
    PanelWarning {
        #[serde(default)]
        source: String,
        #[serde(default)]
        line: u32,
        message: String,
    },
    PanelMessage {
        #[serde(default)]
        payload: Value,
    },
    SetSetting {
        id: Option<Value>,
        setting: String,
        #[serde(default)]
        value: Value,
    },
    PageOpened,
    ViewFailed,
    LimitsCheckStarted,
    LimitsChecked {
        #[serde(default)]
        contained: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcParseError {
    TooLarge { bytes: usize, max: usize },
    InvalidJson(String),
}

impl std::fmt::Display for IpcParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { bytes, max } => {
                write!(f, "IPC envelope too large ({bytes} > {max} bytes)")
            }
            Self::InvalidJson(err) => write!(f, "invalid IPC envelope: {err}"),
        }
    }
}

impl std::error::Error for IpcParseError {}

pub fn parse_ipc_envelope(raw: &str) -> Result<IpcEnvelope, IpcParseError> {
    if raw.len() > MAX_IPC_ENVELOPE_BYTES {
        return Err(IpcParseError::TooLarge {
            bytes: raw.len(),
            max: MAX_IPC_ENVELOPE_BYTES,
        });
    }
    serde_json::from_str(raw).map_err(|e| IpcParseError::InvalidJson(e.to_string()))
}

pub fn build_init_script(payload: &InitPayload) -> String {
    let encoded = serde_json::to_string(payload).expect("init payload serializes");
    format!(
        r#"(function() {{
  const keptState = '__hikariState';
  const kept = {{}};
  try {{
    Object.assign(kept, JSON.parse(sessionStorage.getItem(keptState)));
  }} catch (_) {{}}
  const init = {{ ...{encoded}, ...kept }};
  const idsOfThisLoad = Date.now() * 1000;
  let nextId = idsOfThisLoad;
  const pending = new Map();
  const themeListeners = new Set();
  const localeListeners = new Set();
  const settingsListeners = new Set();
  const messageListeners = new Set();

  function applyCssVars(t) {{
    const root = document.documentElement;
    if (!root) return;
    root.style.setProperty('--hikari-bg', t.background);
    root.style.setProperty('--hikari-surface', t.surface);
    root.style.setProperty('--hikari-text', t.text);
    root.style.setProperty('--hikari-muted', t.muted);
    root.style.setProperty('--hikari-accent', t.accent);
    root.style.setProperty('--hikari-border', t.border);
    root.style.setProperty('--hikari-field', t.field);
    root.style.setProperty('--hikari-warning', t.warning);
    root.style.setProperty('--hikari-danger', t.danger);
    root.dataset.hikariTheme = t.dark ? 'dark' : 'light';
  }}

  function post(envelope) {{
    const message = JSON.stringify(envelope);
    if (new TextEncoder().encode(message).length > {MAX_IPC_ENVELOPE_BYTES}) {{
      const problem = 'the message is larger than {MAX_IPC_ENVELOPE_BYTES} bytes';
      throw Object.assign(new Error(problem), {{ code: 'too_large' }});
    }}
    window.ipc.postMessage(message);
  }}

  function ask(request) {{
    return new Promise((resolve, reject) => {{
      const id = nextId++;
      post({{ ...request, id }});
      pending.set(id, {{ resolve, reject }});
    }});
  }}

  function takeOver(name, next) {{
    if (JSON.stringify(api[name]) === JSON.stringify(next)) return false;
    api[name] = next;
    kept[name] = next;
    try {{
      sessionStorage.setItem(keptState, JSON.stringify(kept));
    }} catch (_) {{}}
    return true;
  }}

  const api = {{
    pluginId: init.plugin_id,
    panelId: init.panel_id,
    locale: init.locale,
    theme: Object.freeze({{ ...init.theme }}),
    settings: Object.freeze({{ ...init.settings }}),
    call(method, params) {{
      return ask({{ kind: 'rpc', method: String(method), params: params ?? {{}} }});
    }},
    setSetting(setting, value) {{
      return ask({{ kind: 'set_setting', setting: String(setting), value: value ?? null }});
    }},
    onSettings(fn) {{
      settingsListeners.add(fn);
      return () => settingsListeners.delete(fn);
    }},
    onTheme(fn) {{
      themeListeners.add(fn);
      return () => themeListeners.delete(fn);
    }},
    onLocale(fn) {{
      localeListeners.add(fn);
      return () => localeListeners.delete(fn);
    }},
    onMessage(fn) {{
      messageListeners.add(fn);
      return () => messageListeners.delete(fn);
    }},
    postMessage(payload) {{
      post({{ kind: 'panel_message', payload: payload ?? null }});
    }},
  }};

  Object.defineProperty(window, '__hikariReply', {{
    value(reply) {{
      const entry = pending.get(reply.id);
      if (!entry) return;
      pending.delete(reply.id);
      if (reply.error) {{
        const {{ kind, message, data }} = reply.error;
        entry.reject(Object.assign(new Error(message), {{ code: kind, data }}));
      }}
      else entry.resolve(reply.result);
    }},
    configurable: false,
    writable: false,
  }});

  Object.defineProperty(window, '__hikariTheme', {{
    value(nextTheme) {{
      if (!takeOver('theme', Object.freeze({{ ...nextTheme }}))) return;
      applyCssVars(api.theme);
      for (const fn of themeListeners) {{
        try {{ fn(api.theme); }} catch (_) {{}}
      }}
    }},
    configurable: false,
    writable: false,
  }});

  Object.defineProperty(window, '__hikariLocale', {{
    value(nextLocale) {{
      if (!takeOver('locale', String(nextLocale))) return;
      for (const fn of localeListeners) {{
        try {{ fn(api.locale); }} catch (_) {{}}
      }}
    }},
    configurable: false,
    writable: false,
  }});

  Object.defineProperty(window, '__hikariSettings', {{
    value(next) {{
      if (!takeOver('settings', Object.freeze({{ ...next }}))) return;
      for (const fn of settingsListeners) {{
        try {{ fn(api.settings); }} catch (_) {{}}
      }}
    }},
    configurable: false,
    writable: false,
  }});

  Object.defineProperty(window, '__hikariMessage', {{
    value(payload) {{
      for (const fn of messageListeners) {{
        try {{ fn(payload); }} catch (_) {{}}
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
  // WebView2 runs AddScriptToExecuteOnDocumentCreated before <html> is created.
  if (!document.documentElement && typeof MutationObserver !== 'undefined') {{
    const obs = new MutationObserver(() => {{
      if (document.documentElement) {{
        applyCssVars(api.theme);
        obs.disconnect();
      }}
    }});
    obs.observe(document, {{ childList: true }});
  }}
  document.addEventListener('DOMContentLoaded', () => {{
    applyCssVars(api.theme);
    post({{ kind: 'page_opened' }});
  }});
  window.addEventListener('pageshow', (ev) => {{
    if (ev.persisted) post({{ kind: 'page_opened' }});
  }});

  window.addEventListener('error', (ev) => {{
    post({{
      kind: 'panel_warning',
      source: String(ev.filename || ''),
      line: Number(ev.lineno || 0),
      message: String(ev.message || 'Script error'),
    }});
  }});

  const origWarn = console.warn;
  console.warn = function(...args) {{
    try {{
      post({{
        kind: 'panel_warning',
        source: '',
        line: 0,
        message: args.map(String).join(' '),
      }});
    }} catch (_) {{}}
    return origWarn.apply(this, args);
  }};

  let dialogWasOpen = false;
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
    if (key === 'escape') dialogWasOpen = !!document.querySelector('dialog[open]');
    if (isSave || isPalette || (!editable && isUndo)) {{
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

  window.addEventListener('keydown', (e) => {{
    if (e.key !== 'Escape' || e.isComposing || dialogWasOpen) return;
    setTimeout(() => {{
      if (e.defaultPrevented) return;
      post({{ kind: 'shortcut', key: e.key, ctrl: false, shift: false, alt: false }});
    }});
  }});
}})();"#
    )
}

pub fn reply_script(reply: &RpcResponse) -> String {
    let encoded = serde_json::to_string(reply).expect("rpc reply serializes");
    format!("window.__hikariReply({encoded});")
}

pub fn theme_push_script(theme: &ThemeTokens) -> String {
    let encoded = serde_json::to_string(theme).expect("theme serializes");
    format!("window.__hikariTheme({encoded});")
}

/// Sent by a backend whose web view has died.
pub const VIEW_FAILED_MESSAGE: &str = r#"{"kind":"view_failed"}"#;

/// Leaves no history entry to go back to.
pub fn open_page_script(url: &str) -> String {
    let encoded = serde_json::to_string(url).expect("a URL serializes");
    format!("location.replace({encoded});")
}

pub fn locale_push_script(locale: &str) -> String {
    let encoded = serde_json::to_string(locale).expect("locale serializes");
    format!("window.__hikariLocale({encoded});")
}

pub fn settings_push_script(settings: &Value) -> String {
    let encoded = serde_json::to_string(settings).expect("settings serialize");
    format!("window.__hikariSettings({encoded});")
}

pub fn panel_message_push_script(payload: &Value) -> String {
    let encoded = serde_json::to_string(payload).expect("panel message serializes");
    format!("window.__hikariMessage({encoded});")
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_plugin_protocol::PluginRpcError;
    use serde_json::json;

    #[test]
    fn init_script_includes_theme_locale_and_mutation_observer() {
        let script = build_init_script(&InitPayload {
            plugin_id: "com.example.board".into(),
            panel_id: "board".into(),
            locale: "ja-JP".into(),
            theme: ThemeTokens::dark_default(),
            settings: json!({}),
        });
        assert!(script.contains("\"locale\":\"ja-JP\""));
        assert!(script.contains("#181920"));
        assert!(script.contains("MutationObserver"));
        assert!(script.contains("window.ipc.postMessage"));
    }

    #[test]
    fn parses_valid_envelopes_and_rejects_oversized_payloads() {
        let rpc = parse_ipc_envelope(
            r#"{"kind":"rpc","id":7,"method":"lines.list","params":{"limit":10}}"#,
        )
        .unwrap();
        assert!(matches!(rpc, IpcEnvelope::Rpc { method, .. } if method == "lines.list"));

        let warn = parse_ipc_envelope(
            r#"{"kind":"panel_warning","source":"ui/board.js","line":9,"message":"ReferenceError: missingName"}"#,
        )
        .unwrap();
        assert!(matches!(warn, IpcEnvelope::PanelWarning { line: 9, .. }));

        let oversized = "x".repeat(MAX_IPC_ENVELOPE_BYTES + 1);
        assert!(matches!(
            parse_ipc_envelope(&oversized),
            Err(IpcParseError::TooLarge { .. })
        ));
    }

    #[test]
    fn formats_rpc_theme_locale_and_message_push_scripts() {
        let reply = RpcResponse::err(Some(json!(2)), PluginRpcError::permission_denied("denied"));
        let js = reply_script(&reply);
        assert!(js.starts_with("window.__hikariReply("));
        assert!(js.contains("not_granted"));

        assert!(theme_push_script(&ThemeTokens::light_default()).contains("#2563eb"));
        assert_eq!(
            locale_push_script("de-DE"),
            "window.__hikariLocale(\"de-DE\");"
        );
        assert!(panel_message_push_script(&json!({"echo": "hi"})).contains("\"echo\":\"hi\""));
    }
}
