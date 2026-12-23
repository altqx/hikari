use crate::api_errors;
use crate::http_relay::{KEY_PLACEHOLDER, RelayTarget, RelayTargets};
use crate::providers::{AiError, ErrorKind, KeyStore};
use crate::sidecar_host::{AiSidecarHost, SidecarRequest, SidecarState, WeakSidecarHost, rpc};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use url::Url;

pub const MCP_SERVERS_SET: &str = "_hikari/mcpServers.set";
pub const MCP_SERVERS_STATUS: &str = "_hikari/mcpServers.status";
pub const MCP_SERVERS_ADMIT: &str = "_hikari/mcpServers.admit";
pub const MCP_CALL_OPERATION: &str = "mcp.call";

const SIDECAR_METHODS: &[&str] = &[
    "initialize",
    "ping",
    "tools/list",
    "tools/call",
    "notifications/initialized",
    "notifications/cancelled",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTransport {
    Stdio,
    Http,
}

impl McpTransport {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerEntry {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    pub command: String,
    pub arguments: Vec<String>,
    pub url: String,
    pub trusted: bool,
    pub approved: BTreeSet<String>,
    pub revision: i64,
    pub plugin: String,
    pub plugin_server: String,
}

impl Default for McpServerEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            transport: McpTransport::Stdio,
            command: String::new(),
            arguments: Vec::new(),
            url: String::new(),
            trusted: false,
            approved: BTreeSet::new(),
            revision: 1,
            plugin: String::new(),
            plugin_server: String::new(),
        }
    }
}

impl McpServerEntry {
    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("id".to_owned(), json!(self.id));
        obj.insert("name".to_owned(), json!(self.name));
        obj.insert("transport".to_owned(), json!(self.transport.id()));
        match self.transport {
            McpTransport::Stdio => {
                obj.insert("command".to_owned(), json!(self.command));
                obj.insert("arguments".to_owned(), json!(self.arguments));
            }
            McpTransport::Http => {
                obj.insert("url".to_owned(), json!(self.url));
            }
        }
        obj.insert("trusted".to_owned(), json!(self.trusted));
        let approved: Vec<&String> = self.approved.iter().collect();
        obj.insert("approved".to_owned(), json!(approved));
        obj.insert("revision".to_owned(), json!(self.revision));
        Value::Object(obj)
    }

    pub fn from_json(json: &Value) -> Option<Self> {
        let obj = json.as_object()?;
        let id = obj.get("id")?.as_str()?.to_owned();
        let name = obj.get("name")?.as_str()?.to_owned();
        let transport_str = obj.get("transport")?.as_str()?;
        if id.is_empty() || name.is_empty() {
            return None;
        }
        let transport = match transport_str {
            "stdio" => McpTransport::Stdio,
            "http" => McpTransport::Http,
            _ => return None,
        };
        let command = obj
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let arguments = obj
            .get("arguments")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let url = obj
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        match transport {
            McpTransport::Stdio => {
                if command.is_empty() {
                    return None;
                }
            }
            McpTransport::Http => {
                if url.is_empty() || Url::parse(&url).is_err() {
                    return None;
                }
            }
        }
        let trusted = obj.get("trusted").and_then(Value::as_bool).unwrap_or(false);
        let approved = obj
            .get("approved")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let revision = obj.get("revision").and_then(Value::as_i64).unwrap_or(1);
        Some(Self {
            id,
            name,
            transport,
            command,
            arguments,
            url,
            trusted,
            approved,
            revision,
            plugin: String::new(),
            plugin_server: String::new(),
        })
    }
}

pub fn mcp_servers_from_json(json: &Value) -> Vec<McpServerEntry> {
    let mut out: Vec<McpServerEntry> = Vec::new();
    let Some(arr) = json.as_array() else {
        return out;
    };
    for item in arr {
        if let Some(entry) = McpServerEntry::from_json(item)
            && !out.iter().any(|e| e.id == entry.id)
        {
            out.push(entry);
        }
    }
    out
}

pub fn mcp_servers_to_json(servers: &[McpServerEntry]) -> Value {
    Value::Array(servers.iter().map(McpServerEntry::to_json).collect())
}

pub fn plugin_mcp_server_id(plugin: &str, server: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{plugin}/{server}").as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    format!("p-{hex}-{server}")
}

pub fn new_mcp_server_id(name: &str, servers: &[McpServerEntry]) -> String {
    let mut base = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            base.push(ch.to_ascii_lowercase());
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
        if base.len() >= 24 {
            break;
        }
    }
    while base.ends_with('-') {
        base.pop();
    }
    if base.is_empty() {
        base = "server".to_owned();
    }
    let taken = |cand: &str| servers.iter().any(|s| s.id == cand);
    let mut id = base.clone();
    let mut n = 2usize;
    while taken(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

pub fn mcp_secret_entry(server: &str) -> String {
    format!("mcp-server:{server}")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpSecrets {
    pub environment: BTreeMap<String, String>,
    pub bearer: String,
}

impl McpSecrets {
    pub fn to_json(&self) -> String {
        let mut env = Map::new();
        for (k, v) in &self.environment {
            env.insert(k.clone(), json!(v));
        }
        serde_json::to_string(&json!({
            "environment": Value::Object(env),
            "bearer": self.bearer,
        }))
        .unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Self {
        let mut out = Self::default();
        let Ok(parsed) = serde_json::from_str::<Value>(text) else {
            return out;
        };
        if let Some(env) = parsed.get("environment").and_then(Value::as_object) {
            for (k, v) in env {
                if let Some(s) = v.as_str() {
                    out.environment.insert(k.clone(), s.to_owned());
                }
            }
        }
        if let Some(bearer) = parsed.get("bearer").and_then(Value::as_str) {
            out.bearer = bearer.to_owned();
        }
        out
    }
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

pub fn effective_hints(listed: McpToolHints, trusted: bool) -> McpToolHints {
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

/// Tracks one MCP server's JSON-RPC traffic: learns tool hints from solicited `tools/list`
/// responses and enforces single-use call admissions from the host.
#[derive(Default)]
pub struct McpTraffic {
    tools: BTreeMap<String, McpToolHints>,
    listing: BTreeMap<String, McpToolHints>,
    list_requests: BTreeSet<String>,
    admitted: Vec<(String, Value)>,
}

impl McpTraffic {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `Some(reason)` if the sidecar message is refused, or `None` if allowed.
    pub fn from_sidecar(&mut self, message: &Value) -> Option<String> {
        let Some(obj) = message.as_object() else {
            return Some("MCP messages must be JSON-RPC objects".to_owned());
        };
        let method_val = obj.get("method")?;
        let Some(method) = method_val.as_str() else {
            return Some("HikariSub doesn't let the AI send that".to_owned());
        };
        if !SIDECAR_METHODS.contains(&method) {
            return Some(format!("HikariSub doesn't let the AI send {method}"));
        }
        let id = obj.get("id");
        let params = obj.get("params");
        if method == "tools/list" {
            if let Some(id) = id
                && let Ok(key) = serde_json::to_string(id)
            {
                self.list_requests.insert(key);
            }
            let has_cursor = params
                .and_then(|p| p.get("cursor"))
                .is_some_and(|c| !c.is_null());
            if !has_cursor {
                self.listing.clear();
            }
            return None;
        }
        if method != "tools/call" {
            return None;
        }
        let tool = params
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let args = params
            .and_then(|p| p.get("arguments"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let pos = self
            .admitted
            .iter()
            .position(|(t, a)| t == tool && a == &args);
        match pos {
            Some(idx) => {
                self.admitted.remove(idx);
                None
            }
            None => Some(format!("HikariSub didn't allow this call to {tool}")),
        }
    }

    pub fn from_server(&mut self, message: &Value) {
        let Some(id) = message.get("id") else {
            return;
        };
        let Ok(key) = serde_json::to_string(id) else {
            return;
        };
        if !self.list_requests.remove(&key) {
            return;
        }
        let Some(result) = message.get("result") else {
            return;
        };
        let Some(tools) = result.get("tools").and_then(Value::as_array) else {
            return;
        };
        for tool in tools {
            let name = tool.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let mut hints = McpToolHints::default();
            if let Some(ann) = tool.get("annotations").and_then(Value::as_object) {
                hints.read_only = ann
                    .get("readOnlyHint")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                hints.destructive = ann
                    .get("destructiveHint")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
            }
            self.listing.insert(name.to_owned(), hints);
        }
        let has_next = result
            .get("nextCursor")
            .is_some_and(|c| !c.is_null() && c.as_str() != Some(""));
        if !has_next {
            self.tools = self.listing.clone();
        }
    }

    pub fn hints(&self, tool: &str) -> Option<McpToolHints> {
        self.tools.get(tool).copied()
    }

    pub fn tools(&self) -> Vec<String> {
        self.tools.keys().cloned().collect()
    }

    pub fn admit(&mut self, tool: impl Into<String>, arguments: Value) {
        self.admitted.push((tool.into(), arguments));
    }
}

pub fn guarded_body(traffic: &mut McpTraffic, body: &[u8]) -> Option<String> {
    let Ok(parsed) = serde_json::from_slice::<Value>(body) else {
        return Some("MCP requests must be JSON-RPC".to_owned());
    };
    if let Some(arr) = parsed.as_array() {
        for msg in arr {
            if let Some(refused) = traffic.from_sidecar(msg) {
                return Some(refused);
            }
        }
        None
    } else {
        traffic.from_sidecar(&parsed)
    }
}

/// Incrementally parses JSON or Server-Sent Events MCP HTTP responses as bytes arrive.
pub struct McpResponseReader {
    buffer: Vec<u8>,
    on_message: Box<dyn FnMut(Value) + Send>,
}

impl McpResponseReader {
    pub fn new(on_message: impl FnMut(Value) + Send + 'static) -> Self {
        Self {
            buffer: Vec::new(),
            on_message: Box::new(on_message),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
        let trimmed = trim_ascii(&self.buffer);
        if trimmed.starts_with(b"{") || trimmed.starts_with(b"[") {
            let Ok(parsed) = serde_json::from_slice::<Value>(trimmed) else {
                return;
            };
            self.buffer.clear();
            if let Some(arr) = parsed.as_array() {
                for msg in arr {
                    (self.on_message)(msg.clone());
                }
            } else {
                (self.on_message)(parsed);
            }
            return;
        }
        while let Some(pos) = self.buffer.iter().position(|&b| b == b'\n') {
            let line = self.buffer[..pos].to_vec();
            self.buffer.drain(..=pos);
            let trimmed = trim_ascii(&line);
            if let Some(rest) = trimmed.strip_prefix(b"data:")
                && let Ok(parsed) = serde_json::from_slice::<Value>(trim_ascii(rest))
            {
                (self.on_message)(parsed);
            }
        }
    }
}

fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if first.is_ascii_whitespace() {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if last.is_ascii_whitespace() {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

pub fn mcp_call_params(
    server: &McpServerEntry,
    tool: &str,
    arguments: &Value,
    hints: McpToolHints,
) -> Value {
    json!({
        "server": server.id,
        "serverName": server.name,
        "tool": tool,
        "arguments": arguments,
        "readOnly": hints.read_only,
        "destructive": hints.destructive,
        "approved": server.approved.contains(tool),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpServerStatus {
    pub state: String,
    pub tools: i32,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct PluginServerLaunch {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub working_directory: Option<PathBuf>,
    pub sandboxed: bool,
}

pub type PluginStartFn =
    Arc<dyn Fn(&str, &str) -> Result<PluginServerLaunch, String> + Send + Sync>;

pub type OutputHandler = Box<dyn FnMut(Value) + Send>;

/// A running stdio MCP server guarded by [`McpTraffic`].
pub struct GuardedStdioSession {
    child: Mutex<Option<Child>>,
    stdin: Mutex<Option<ChildStdin>>,
    traffic: Arc<Mutex<McpTraffic>>,
    on_output: Arc<Mutex<Option<OutputHandler>>>,
}

impl GuardedStdioSession {
    fn spawn(
        program: &str,
        arguments: &[String],
        env: &BTreeMap<String, String>,
        clear_env: bool,
        working_directory: Option<&PathBuf>,
        traffic: Arc<Mutex<McpTraffic>>,
        on_output: Box<dyn FnMut(Value) + Send>,
    ) -> Result<Arc<Self>, String> {
        let mut cmd = Command::new(program);
        cmd.args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if clear_env {
            cmd.env_clear();
        }
        cmd.envs(env);
        if let Some(dir) = working_directory {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to start {program}: {e}"))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let session = Arc::new(Self {
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(stdin),
            traffic,
            on_output: Arc::new(Mutex::new(Some(on_output))),
        });
        if let Some(stdout) = stdout {
            let traffic = Arc::clone(&session.traffic);
            let on_output = Arc::clone(&session.on_output);
            thread::spawn(move || {
                const MAX_STDIO_LINE_BYTES: usize = 16 << 20;
                let mut reader = BufReader::new(stdout);
                let mut buf = Vec::new();
                loop {
                    match read_bounded_line(&mut reader, &mut buf, MAX_STDIO_LINE_BYTES) {
                        BoundedLine::Eof => break,
                        BoundedLine::Overflow => continue,
                        BoundedLine::Line => {
                            if let Ok(text) = std::str::from_utf8(&buf)
                                && let Ok(msg) = serde_json::from_str::<Value>(text.trim())
                            {
                                traffic.lock().expect("traffic mutex").from_server(&msg);
                                if let Some(cb) = on_output.lock().expect("output mutex").as_mut() {
                                    cb(msg);
                                }
                            }
                        }
                    }
                }
            });
        }
        Ok(session)
    }

    /// Sends a JSON-RPC message from the sidecar to the MCP server; unadmitted or forbidden
    /// methods are refused immediately with a JSON-RPC error without touching the server's stdin.
    pub fn send_from_sidecar(&self, message: &Value) -> Option<Value> {
        let refused = self
            .traffic
            .lock()
            .expect("traffic mutex")
            .from_sidecar(message);
        if let Some(reason) = refused {
            let id = message.get("id")?;
            let err = json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32600, "message": reason }
            });
            if let Some(cb) = self.on_output.lock().expect("output mutex").as_mut() {
                cb(err.clone());
            }
            return Some(err);
        }
        let mut guard = self.stdin.lock().expect("stdin mutex");
        if let Some(stdin) = guard.as_mut() {
            let line = serde_json::to_string(message).unwrap_or_default();
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
        }
        None
    }

    pub fn stop(&self) {
        self.stdin.lock().expect("stdin mutex").take();
        if let Some(mut child) = self.child.lock().expect("child mutex").take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for GuardedStdioSession {
    fn drop(&mut self) {
        self.stop();
    }
}

enum BoundedLine {
    Line,
    Overflow,
    Eof,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> BoundedLine {
    out.clear();
    let mut overflow = false;
    let mut saw_any = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok([]) => {
                if !saw_any {
                    return BoundedLine::Eof;
                }
                return if overflow {
                    BoundedLine::Overflow
                } else {
                    BoundedLine::Line
                };
            }
            Ok(bytes) => bytes,
            Err(_) => return BoundedLine::Eof,
        };
        saw_any = true;
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if !overflow {
                if out.len() + pos <= max_bytes {
                    out.extend_from_slice(&chunk[..pos]);
                } else {
                    overflow = true;
                    out.clear();
                }
            }
            reader.consume(pos + 1);
            return if overflow {
                BoundedLine::Overflow
            } else {
                BoundedLine::Line
            };
        }
        let len = chunk.len();
        if !overflow {
            if out.len() + len <= max_bytes {
                out.extend_from_slice(chunk);
            } else {
                overflow = true;
                out.clear();
            }
        }
        reader.consume(len);
    }
}

struct ClientsState {
    servers: Vec<McpServerEntry>,
    secrets: HashMap<String, McpSecrets>,
    traffic: HashMap<String, Arc<Mutex<McpTraffic>>>,
    status: HashMap<String, McpServerStatus>,
    sessions: HashMap<String, Arc<GuardedStdioSession>>,
    plugin_start: Option<PluginStartFn>,
    host: Option<WeakSidecarHost>,
    generation: u64,
    secrets_read: bool,
    announced: bool,
    status_changed: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Manages external user-added and plugin-contributed MCP servers (stdio + HTTP).
pub struct McpClients<K: KeyStore + Send + 'static> {
    keys: Arc<Mutex<K>>,
    working_directory: PathBuf,
    state: Arc<Mutex<ClientsState>>,
}

impl<K: KeyStore + Send + 'static> McpClients<K> {
    pub fn new(keys: Arc<Mutex<K>>, working_directory: PathBuf) -> Self {
        Self {
            keys,
            working_directory,
            state: Arc::new(Mutex::new(ClientsState {
                servers: Vec::new(),
                secrets: HashMap::new(),
                traffic: HashMap::new(),
                status: HashMap::new(),
                sessions: HashMap::new(),
                plugin_start: None,
                host: None,
                generation: 0,
                secrets_read: false,
                announced: false,
                status_changed: None,
            })),
        }
    }

    pub fn set_plugin_start(&self, starter: PluginStartFn) {
        self.state.lock().expect("mcp clients mutex").plugin_start = Some(starter);
    }

    /// Calls `changed` after each status the sidecar reports.
    pub fn on_status_changed(&self, changed: Arc<dyn Fn() + Send + Sync>) {
        self.state.lock().expect("mcp clients mutex").status_changed = Some(changed);
    }

    /// Sets the servers and waits for their secrets, which may be a keychain prompt.
    pub fn set_servers(&self, servers: Vec<McpServerEntry>) {
        if let Some(generation) = self.replace_servers(servers) {
            Self::read_secrets(&self.state, &self.keys, generation);
        }
    }

    /// [`set_servers`](Self::set_servers) without waiting for the keychain.
    pub fn set_servers_in_background(&self, servers: Vec<McpServerEntry>) {
        if let Some(generation) = self.replace_servers(servers) {
            let (state, keys) = (Arc::clone(&self.state), Arc::clone(&self.keys));
            thread::spawn(move || Self::read_secrets(&state, &keys, generation));
        }
    }

    /// The number of this set of servers, when their secrets have to be read.
    fn replace_servers(&self, servers: Vec<McpServerEntry>) -> Option<u64> {
        let mut stopped = Vec::new();
        let wanted = {
            let mut st = self.state.lock().expect("mcp clients mutex");
            let same =
                |a: &McpServerEntry, b: &McpServerEntry| a.id == b.id && a.revision == b.revision;
            let gone: Vec<String> = st
                .servers
                .iter()
                .filter(|old| !servers.iter().any(|new| same(old, new)))
                .map(|old| old.id.clone())
                .collect();
            let has_new_secrets = servers
                .iter()
                .any(|new| new.plugin.is_empty() && !st.servers.iter().any(|old| same(old, new)));
            for id in gone {
                st.traffic.remove(&id);
                st.status.remove(&id);
                st.secrets.remove(&id);
                stopped.extend(st.sessions.remove(&id));
            }
            st.servers = servers;
            st.generation += 1;
            st.secrets_read &= !has_new_secrets;
            (!st.secrets_read).then_some(st.generation)
        };
        for session in stopped {
            session.stop();
        }
        if wanted.is_none() {
            Self::announce(&self.state);
        }
        wanted
    }

    fn read_secrets(state: &Mutex<ClientsState>, keys: &Mutex<K>, generation: u64) {
        let ids: Vec<String> = {
            let st = state.lock().expect("mcp clients mutex");
            let own = st.servers.iter().filter(|s| s.plugin.is_empty());
            own.map(|s| s.id.clone()).collect()
        };
        let mut secrets = HashMap::new();
        for id in ids {
            let read = keys
                .lock()
                .expect("keys mutex")
                .read(&mcp_secret_entry(&id));
            if let Ok(text) = read {
                secrets.insert(id, McpSecrets::from_json(&text));
            }
        }
        {
            let mut st = state.lock().expect("mcp clients mutex");
            if st.generation != generation {
                return;
            }
            st.secrets = secrets;
            st.secrets_read = true;
        }
        Self::announce(state);
    }

    /// Tells a sidecar that just started which servers there are.
    pub fn host_ready(&self) {
        self.state.lock().expect("mcp clients mutex").announced = false;
        Self::announce(&self.state);
    }

    fn announce(state: &Mutex<ClientsState>) {
        let host = state.lock().expect("mcp clients mutex").host.clone();
        let Some(host) = host.filter(|host| host.state() == SidecarState::Ready) else {
            return;
        };
        let servers: Vec<Value> = {
            let mut st = state.lock().expect("mcp clients mutex");
            if !st.secrets_read || (st.servers.is_empty() && !st.announced) {
                return;
            }
            st.announced = !st.servers.is_empty();
            let listed = |server: &McpServerEntry| {
                json!({
                    "id": server.id,
                    "name": server.name,
                    "transport": server.transport.id(),
                    "revision": server.revision,
                })
            };
            st.servers.iter().map(listed).collect()
        };
        let _ = host.request(
            MCP_SERVERS_SET,
            json!({ "servers": servers }),
            Box::new(|_| {}),
        );
    }

    pub fn attach(&self, host: &AiSidecarHost) {
        let weak_host = host.weak();
        let state = Arc::clone(&self.state);
        state.lock().expect("mcp clients mutex").host = Some(weak_host.clone());

        let state_lost = Arc::clone(&self.state);
        host.on_lost(Arc::new(move |_| {
            let sessions: Vec<Arc<GuardedStdioSession>> = state_lost
                .lock()
                .expect("mcp clients mutex")
                .sessions
                .drain()
                .map(|(_, s)| s)
                .collect();
            for s in sessions {
                s.stop();
            }
        }));

        let state_status = Arc::clone(&self.state);
        host.handle(
            MCP_SERVERS_STATUS,
            Arc::new(move |params: Value, req: Arc<SidecarRequest>| {
                let server = params
                    .get("server")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let mut st = state_status.lock().expect("mcp clients mutex");
                let changed = st.status_changed.clone();
                if !st.servers.iter().any(|s| s.id == server) {
                    req.fail(
                        rpc::INVALID_PARAMS,
                        "No MCP server has that id",
                        Value::Null,
                    );
                    return;
                }
                st.status.insert(
                    server,
                    McpServerStatus {
                        state: params
                            .get("state")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        tools: params.get("tools").and_then(Value::as_i64).unwrap_or(0) as i32,
                        error: params
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    },
                );
                drop(st);
                req.respond(json!({}));
                if let Some(changed) = changed {
                    changed();
                }
            }),
        );

        let state_admit = Arc::clone(&self.state);
        let host_admit = weak_host;
        host.handle(
            MCP_SERVERS_ADMIT,
            Arc::new(move |params: Value, req: Arc<SidecarRequest>| {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let tool = params
                    .get("tool")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let server_id = params
                    .get("server")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let arguments = params.get("arguments").filter(|v| v.is_object()).cloned();

                let (entry, traffic) = {
                    let mut st = state_admit.lock().expect("mcp clients mutex");
                    let entry = st.servers.iter().find(|s| s.id == server_id).cloned();
                    let traffic = st
                        .traffic
                        .entry(server_id.clone())
                        .or_insert_with(|| Arc::new(Mutex::new(McpTraffic::new())))
                        .clone();
                    (entry, traffic)
                };

                let (Some(entry), Some(arguments)) = (entry, arguments) else {
                    req.fail(
                        rpc::INVALID_PARAMS,
                        format!(
                            "{MCP_SERVERS_ADMIT} needs a session, a known server, a tool and its arguments"
                        ),
                        Value::Null,
                    );
                    return;
                };
                if session.is_empty() || tool.is_empty() {
                    req.fail(
                        rpc::INVALID_PARAMS,
                        format!(
                            "{MCP_SERVERS_ADMIT} needs a session, a known server, a tool and its arguments"
                        ),
                        Value::Null,
                    );
                    return;
                }
                let listed = traffic.lock().expect("traffic mutex").hints(&tool);
                let Some(listed) = listed else {
                    req.fail(
                        rpc::HIKARI_API_ERROR,
                        format!("The MCP server didn't list {tool}"),
                        json!({ "code": api_errors::NOT_FOUND }),
                    );
                    return;
                };
                let gate_params = mcp_call_params(
                    &entry,
                    &tool,
                    &arguments,
                    effective_hints(listed, entry.trusted),
                );
                let tool_c = tool.clone();
                let args_c = arguments.clone();
                host_admit.gate_session(
                    &session,
                    MCP_CALL_OPERATION,
                    &gate_params,
                    req,
                    Box::new(move |admitted| {
                        traffic.lock().expect("traffic mutex").admit(tool_c, args_c);
                        admitted.respond(json!({}));
                    }),
                );
            }),
        );
    }

    pub fn start_stdio(
        &self,
        server_id: &str,
        on_output: Box<dyn FnMut(Value) + Send>,
    ) -> Result<Arc<GuardedStdioSession>, String> {
        let (entry, secrets, traffic, plugin_start) = {
            let mut st = self.state.lock().expect("mcp clients mutex");
            let entry = st
                .servers
                .iter()
                .find(|s| s.id == server_id)
                .cloned()
                .ok_or_else(|| format!("MCP server {server_id} is not configured"))?;
            if entry.transport != McpTransport::Stdio {
                return Err(format!("MCP server {server_id} is not a stdio server"));
            }
            let secrets = st.secrets.get(server_id).cloned().unwrap_or_default();
            let traffic = st
                .traffic
                .entry(server_id.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(McpTraffic::new())))
                .clone();
            let plugin_start = st.plugin_start.clone();
            (entry, secrets, traffic, plugin_start)
        };

        let session = if !entry.plugin.is_empty() {
            let starter = plugin_start.ok_or_else(|| {
                format!(
                    "plugin {} cannot start MCP server {}",
                    entry.plugin, entry.plugin_server
                )
            })?;
            let launch = starter(&entry.plugin, &entry.plugin_server)?;
            if launch.sandboxed {
                return Err(format!(
                    "plugin {}'s MCP server {} needs a sandbox, which plugin servers don't have yet",
                    entry.plugin, entry.plugin_server
                ));
            }
            GuardedStdioSession::spawn(
                &launch.program.to_string_lossy(),
                &launch.arguments,
                &launch.environment,
                true,
                launch.working_directory.as_ref(),
                traffic,
                on_output,
            )?
        } else {
            GuardedStdioSession::spawn(
                &entry.command,
                &entry.arguments,
                &secrets.environment,
                false,
                Some(&self.working_directory),
                traffic,
                on_output,
            )?
        };

        self.state
            .lock()
            .expect("mcp clients mutex")
            .sessions
            .insert(server_id.to_owned(), Arc::clone(&session));
        Ok(session)
    }

    pub fn stop_all_sessions(&self) {
        let sessions: Vec<Arc<GuardedStdioSession>> = self
            .state
            .lock()
            .expect("mcp clients mutex")
            .sessions
            .drain()
            .map(|(_, s)| s)
            .collect();
        for s in sessions {
            s.stop();
        }
    }

    pub fn admit(&self, server_id: &str, tool: impl Into<String>, arguments: Value) {
        let traffic = self.traffic_for(server_id);
        traffic
            .lock()
            .expect("traffic mutex")
            .admit(tool, arguments);
    }

    pub fn relay_targets(&self, next: RelayTargets) -> RelayTargets {
        let state = Arc::clone(&self.state);
        Arc::new(move |target: &Value| {
            if target.get("kind").and_then(Value::as_str) != Some("mcp") {
                return next(target);
            }
            let id = target
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let (entry, bearer, traffic) = {
                let mut st = state.lock().expect("mcp clients mutex");
                let entry = st.servers.iter().find(|s| s.id == id).cloned();
                let bearer = st
                    .secrets
                    .get(&id)
                    .map(|s| s.bearer.clone())
                    .unwrap_or_default();
                let traffic = st
                    .traffic
                    .entry(id.clone())
                    .or_insert_with(|| Arc::new(Mutex::new(McpTraffic::new())))
                    .clone();
                (entry, bearer, traffic)
            };
            let Some(entry) = entry else {
                return Err(AiError::with_detail(
                    ErrorKind::Rejected,
                    "MCP server not added",
                ));
            };
            if entry.transport != McpTransport::Http {
                return Err(AiError::with_detail(
                    ErrorKind::Rejected,
                    "MCP server not added",
                ));
            }
            let base = Url::parse(&entry.url)
                .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "invalid MCP server URL"))?;
            let mut relay = RelayTarget::new(base, bearer.clone());
            relay.exact_url = true;
            if !bearer.is_empty() {
                relay.headers.push((
                    "authorization".to_owned(),
                    format!("Bearer {KEY_PLACEHOLDER}"),
                ));
            }
            let t_guard = Arc::clone(&traffic);
            relay.guard_body = Some(Arc::new(move |body: &[u8]| {
                guarded_body(&mut t_guard.lock().expect("traffic mutex"), body)
            }));
            let t_obs = Arc::clone(&traffic);
            relay.observer = Some(Arc::new(move || {
                let t = Arc::clone(&t_obs);
                let mut reader = McpResponseReader::new(move |msg| {
                    t.lock().expect("traffic mutex").from_server(&msg);
                });
                Box::new(move |bytes: &[u8]| reader.push(bytes))
            }));
            Ok(relay)
        })
    }

    pub fn status(&self, server: &str) -> Option<McpServerStatus> {
        self.state
            .lock()
            .expect("mcp clients mutex")
            .status
            .get(server)
            .cloned()
    }

    pub fn hints(&self, server: &str, tool: &str) -> Option<McpToolHints> {
        let st = self.state.lock().expect("mcp clients mutex");
        let entry = st.servers.iter().find(|s| s.id == server)?;
        let listed = st
            .traffic
            .get(server)?
            .lock()
            .expect("traffic mutex")
            .hints(tool)?;
        Some(effective_hints(listed, entry.trusted))
    }

    pub fn tools(&self, server: &str) -> Vec<String> {
        let st = self.state.lock().expect("mcp clients mutex");
        st.traffic
            .get(server)
            .map(|t| t.lock().expect("traffic mutex").tools())
            .unwrap_or_default()
    }

    fn traffic_for(&self, server: &str) -> Arc<Mutex<McpTraffic>> {
        let mut st = self.state.lock().expect("mcp clients mutex");
        st.traffic
            .entry(server.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(McpTraffic::new())))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_traffic_learns_hints_and_fills_defaults() {
        let mut t = McpTraffic::new();
        assert!(
            t.from_sidecar(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
                .is_none()
        );
        t.from_server(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "tools": [
                    { "name": "read_doc", "annotations": { "readOnlyHint": true } },
                    { "name": "edit_doc", "annotations": { "destructiveHint": false } },
                    { "name": "mystery" }
                ]
            }
        }));
        assert_eq!(
            t.hints("read_doc"),
            Some(McpToolHints {
                read_only: true,
                destructive: true
            })
        );
        assert_eq!(
            effective_hints(t.hints("read_doc").unwrap(), true),
            McpToolHints {
                read_only: true,
                destructive: false
            }
        );
        assert_eq!(
            effective_hints(t.hints("read_doc").unwrap(), false),
            McpToolHints {
                read_only: false,
                destructive: true
            }
        );
        assert_eq!(
            t.hints("edit_doc"),
            Some(McpToolHints {
                read_only: false,
                destructive: false
            })
        );
        assert_eq!(
            t.hints("mystery"),
            Some(McpToolHints {
                read_only: false,
                destructive: true
            })
        );
    }

    #[test]
    fn mcp_traffic_paginated_list_replaces_only_on_last_page() {
        let mut t = McpTraffic::new();
        assert!(
            t.from_sidecar(&json!({ "id": 1, "method": "tools/list" }))
                .is_none()
        );
        t.from_server(&json!({ "id": 1, "result": { "tools": [{ "name": "old" }] } }));
        assert_eq!(t.tools(), vec!["old"]);

        assert!(
            t.from_sidecar(&json!({ "id": 2, "method": "tools/list" }))
                .is_none()
        );
        t.from_server(&json!({
            "id": 2,
            "result": { "tools": [{ "name": "p1" }], "nextCursor": "c2" }
        }));
        assert_eq!(t.tools(), vec!["old"]);

        assert!(
            t.from_sidecar(
                &json!({ "id": 3, "method": "tools/list", "params": { "cursor": "c2" } })
            )
            .is_none()
        );
        t.from_server(&json!({ "id": 3, "result": { "tools": [{ "name": "p2" }] } }));
        assert_eq!(t.tools(), vec!["p1", "p2"]);
    }

    #[test]
    fn mcp_traffic_only_admitted_call_reaches_server_and_only_once() {
        let mut t = McpTraffic::new();
        let call = json!({
            "id": 5,
            "method": "tools/call",
            "params": { "name": "lookup", "arguments": { "q": "a" } }
        });
        assert!(t.from_sidecar(&call).is_some());

        t.admit("lookup", json!({ "q": "a" }));
        let wrong_args = json!({
            "id": 6,
            "method": "tools/call",
            "params": { "name": "lookup", "arguments": { "q": "b" } }
        });
        assert!(t.from_sidecar(&wrong_args).is_some());
        assert!(t.from_sidecar(&call).is_none());
        assert!(t.from_sidecar(&call).is_some());
    }

    #[test]
    fn mcp_traffic_sidecar_may_only_handshake_list_and_call() {
        let mut t = McpTraffic::new();
        for allowed in [
            "initialize",
            "ping",
            "tools/list",
            "notifications/initialized",
            "notifications/cancelled",
        ] {
            assert!(
                t.from_sidecar(&json!({ "id": 1, "method": allowed }))
                    .is_none(),
                "{allowed} should be allowed"
            );
        }
        for blocked in ["resources/read", "prompts/get", "sampling/createMessage"] {
            assert!(
                t.from_sidecar(&json!({ "id": 1, "method": blocked }))
                    .is_some(),
                "{blocked} should be blocked"
            );
        }
    }

    #[test]
    fn mcp_response_reader_reads_json_and_sse_incrementally() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_c = Arc::clone(&seen);
        let mut reader = McpResponseReader::new(move |v| seen_c.lock().unwrap().push(v));
        reader.push(br#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#);
        assert_eq!(seen.lock().unwrap().len(), 1);

        let sse_seen = Arc::new(Mutex::new(Vec::new()));
        let sse_c = Arc::clone(&sse_seen);
        let mut sse = McpResponseReader::new(move |v| sse_c.lock().unwrap().push(v));
        sse.push(b"event: message\ndata: {\"id\":1}\n\n");
        assert_eq!(sse_seen.lock().unwrap().len(), 1);
        sse.push(b"data: {\"id\":2");
        assert_eq!(sse_seen.lock().unwrap().len(), 1);
        sse.push(b"}\n\n");
        assert_eq!(sse_seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn mcp_server_settings_round_trip_and_drop_bad_rows() {
        let valid_stdio = McpServerEntry {
            id: "local".to_owned(),
            name: "Local".to_owned(),
            transport: McpTransport::Stdio,
            command: "/usr/bin/mcp".to_owned(),
            arguments: vec!["--flag".to_owned()],
            trusted: true,
            approved: BTreeSet::from(["read".to_owned()]),
            revision: 3,
            ..McpServerEntry::default()
        };
        let valid_http = McpServerEntry {
            id: "remote".to_owned(),
            name: "Remote".to_owned(),
            transport: McpTransport::Http,
            url: "https://mcp.example.test/rpc".to_owned(),
            ..McpServerEntry::default()
        };
        let rows = json!([
            valid_stdio.to_json(),
            valid_http.to_json(),
            { "id": "local", "name": "Duplicate", "transport": "stdio", "command": "x" },
            { "id": "bad1", "name": "Missing cmd", "transport": "stdio" },
            { "id": "bad2", "name": "Bad url", "transport": "http", "url": "not a url" },
            { "id": "bad3", "name": "Unknown transport", "transport": "ws" },
            "not-an-object"
        ]);
        let parsed = mcp_servers_from_json(&rows);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], valid_stdio);
        assert_eq!(parsed[1], valid_http);
        assert_eq!(mcp_servers_from_json(&mcp_servers_to_json(&parsed)), parsed);
    }
}
