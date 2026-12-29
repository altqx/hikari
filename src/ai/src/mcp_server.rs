use crate::policy::is_change;
use crate::sandbox::{AgentPipe, PipeConnection};
use crate::sidecar_host::WeakSidecarHost;
use crate::{ApiCaller, ApiError, api_errors};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const MCP_MESSAGE: &str = "_hikari/mcp.message";
pub const MCP_CLOSED: &str = "_hikari/mcp.closed";
pub const MCP_NOTIFY: &str = "_hikari/mcp.notify";
pub const HTTP_CONNECTION_NAME: &str = "http";
pub const NOT_LISTENING_MESSAGE: &str = "HikariSub isn't running with its MCP server on. Start HikariSub, turn the MCP server on in Settings > AI, then connect again.";

const MAX_HEADER_BYTES: usize = 32 << 10;
pub(crate) const MAX_MESSAGE_BYTES: usize = 16 << 20;
const TOKEN_WAIT: Duration = Duration::from_secs(10);
const LOCAL_WRITE_QUEUE_CAP: usize = 128;
const MAX_HTTP_SESSIONS: usize = 256;
const DEFAULT_HTTP_SESSION_IDLE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_MCP_GROUPS: usize = 32;
const MAX_MCP_CONFIG_TOKEN_LEN: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpEndpoint {
    pub socket: String,
    pub token: String,
    pub port: u16,
}

pub fn mcp_endpoint_file(user_folder: &Path) -> PathBuf {
    user_folder.join("ai").join("mcp.json")
}

pub fn read_mcp_endpoint(file: &Path) -> Option<McpEndpoint> {
    let bytes = fs::read(file).ok()?;
    let parsed: Value = serde_json::from_slice(&bytes).ok()?;
    let obj = parsed.as_object()?;
    let token = obj.get("token")?.as_str()?.to_owned();
    if token.is_empty() {
        return None;
    }
    let socket = obj
        .get("socket")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let port = obj.get("port").and_then(Value::as_u64).unwrap_or(0) as u16;
    Some(McpEndpoint {
        socket,
        token,
        port,
    })
}

pub fn write_mcp_endpoint(file: &Path, endpoint: &McpEndpoint) -> bool {
    if let Some(parent) = file.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let mut obj = Map::new();
    obj.insert("token".to_owned(), json!(endpoint.token));
    if !endpoint.socket.is_empty() {
        obj.insert("socket".to_owned(), json!(endpoint.socket));
    }
    if endpoint.port != 0 {
        obj.insert("port".to_owned(), json!(endpoint.port));
    }
    let payload = match serde_json::to_vec(&Value::Object(obj)) {
        Ok(v) => v,
        Err(_) => return false,
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true).mode(0o600);
        let Ok(mut f) = opts.open(file) else {
            return false;
        };
        if fs::set_permissions(file, fs::Permissions::from_mode(0o600)).is_err() {
            return false;
        }
        f.write_all(&payload).is_ok() && f.flush().is_ok()
    }
    #[cfg(not(unix))]
    {
        let Ok(mut f) = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(file)
        else {
            return false;
        };
        f.write_all(&payload).is_ok() && f.flush().is_ok()
    }
}

pub fn new_mcp_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable for MCP token");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn same_secret(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// Closing alone can leave the port busy: a process another thread is starting holds a copy of the
// socket until its `exec`.
#[cfg(unix)]
fn stop_listening(listener: &TcpListener) {
    let _ = rustix::net::shutdown(listener, rustix::net::Shutdown::Both);
}

pub type SidecarFor = Arc<dyn Fn() -> Option<WeakSidecarHost> + Send + Sync>;
pub type SkillsFor = Arc<dyn Fn() -> Option<String> + Send + Sync>;
/// Whether a process may use an agent's pipe.
pub type PipeAdmits = Box<dyn Fn(u32) -> bool + Send>;

enum ClientCloser {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
    Pipe(Box<dyn PipeConnection>),
}

impl ClientCloser {
    fn close(&self) {
        match self {
            Self::Tcp(s) => {
                let _ = s.shutdown(Shutdown::Both);
            }
            #[cfg(unix)]
            Self::Unix(s) => {
                let _ = s.shutdown(Shutdown::Both);
            }
            Self::Pipe(s) => s.close(),
        }
    }
}

struct ServerInner {
    token: String,
    channel: String,
    skills: Option<SkillsFor>,
    host: Option<WeakSidecarHost>,
    notify_id: Option<u64>,
    dropped: bool,
    local_socket_name: String,
    local_stop: Option<Arc<AtomicBool>>,
    pipe: Option<Arc<dyn AgentPipe>>,
    http_port: u16,
    http_stop: Option<Arc<AtomicBool>>,
    http_join: Option<thread::JoinHandle<()>>,
    http_session_idle_ttl: Duration,
    http_sessions: HashMap<String, Instant>,
    next_id: u64,
    local_clients: HashMap<u64, (String, ClientCloser)>,
    local_writers: HashMap<String, (u64, SyncSender<String>)>,
    http_clients: HashMap<u64, ClientCloser>,
}

/// Hosts HikariSub's MCP server over a private local socket and localhost Streamable HTTP.
pub struct McpServer {
    sidecar_for: SidecarFor,
    inner: Arc<Mutex<ServerInner>>,
}

impl McpServer {
    pub fn new(sidecar_for: SidecarFor, token: impl Into<String>) -> Self {
        Self {
            sidecar_for,
            inner: Arc::new(Mutex::new(ServerInner {
                token: token.into(),
                channel: String::new(),
                skills: None,
                host: None,
                notify_id: None,
                dropped: false,
                local_socket_name: String::new(),
                local_stop: None,
                pipe: None,
                http_port: 0,
                http_stop: None,
                http_join: None,
                http_session_idle_ttl: DEFAULT_HTTP_SESSION_IDLE_TTL,
                http_sessions: HashMap::new(),
                next_id: 1,
                local_clients: HashMap::new(),
                local_writers: HashMap::new(),
                http_clients: HashMap::new(),
            })),
        }
    }

    pub fn token(&self) -> String {
        self.inner.lock().expect("mcp server mutex").token.clone()
    }

    pub fn socket_name(&self) -> String {
        self.inner
            .lock()
            .expect("mcp server mutex")
            .local_socket_name
            .clone()
    }

    pub fn http_port(&self) -> u16 {
        self.inner.lock().expect("mcp server mutex").http_port
    }

    pub fn set_channel(&self, session: impl Into<String>) {
        self.inner.lock().expect("mcp server mutex").channel = session.into();
    }

    pub fn set_skills(&self, skills: SkillsFor) {
        self.inner.lock().expect("mcp server mutex").skills = Some(skills);
    }

    pub fn set_http_session_idle_ttl(&self, ttl: Duration) {
        self.inner
            .lock()
            .expect("mcp server mutex")
            .http_session_idle_ttl = ttl;
    }

    pub fn connections(&self) -> usize {
        let g = self.inner.lock().expect("mcp server mutex");
        g.local_clients.len() + g.http_clients.len()
    }

    pub fn set_token(&self, token: impl Into<String>) {
        let (closers, host_opt, closed_conns) = {
            let mut g = self.inner.lock().expect("mcp server mutex");
            g.token = token.into();
            let mut closers = Vec::new();
            for (_, (_, c)) in g.local_clients.drain() {
                closers.push(c);
            }
            g.local_writers.clear();
            for (_, c) in g.http_clients.drain() {
                closers.push(c);
            }
            let mut closed_conns: Vec<String> = g
                .http_sessions
                .drain()
                .map(|(sid, _)| http_session_conn(&sid))
                .collect();
            if !g.channel.is_empty() && g.http_port != 0 {
                closed_conns.push(format!("channel:{}", g.channel));
            }
            let host = g.host.clone();
            (closers, host, closed_conns)
        };
        for c in closers {
            c.close();
        }
        if let Some(host) = host_opt {
            for conn in closed_conns {
                host.notify(MCP_CLOSED, json!({ "connection": conn }));
            }
        }
    }

    pub fn caller_for(&self, mcp: &Value, operation: &str) -> Result<ApiCaller, ApiError> {
        caller_for_inner(&self.inner, mcp, operation, &Value::Null)
    }

    pub fn caller_for_call(
        &self,
        mcp: &Value,
        operation: &str,
        params: &Value,
    ) -> Result<ApiCaller, ApiError> {
        caller_for_inner(&self.inner, mcp, operation, params)
    }

    pub fn listen_local(&self) -> Result<String, String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            use std::os::unix::net::UnixListener;

            let name = format!("hikarisub-mcp-{}.sock", &new_mcp_token()[..16]);
            let path = std::env::temp_dir().join(name);
            let _ = fs::remove_file(&path);
            let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            listener.set_nonblocking(true).map_err(|e| e.to_string())?;

            let socket_str = path.to_string_lossy().into_owned();
            let stop = Arc::new(AtomicBool::new(false));
            {
                let mut g = self.inner.lock().expect("mcp server mutex");
                if let Some(prev) = g.local_stop.take() {
                    prev.store(true, Ordering::SeqCst);
                }
                g.local_socket_name = socket_str.clone();
                g.local_stop = Some(Arc::clone(&stop));
            }

            let inner = Arc::clone(&self.inner);
            let sidecar_for = Arc::clone(&self.sidecar_for);
            let path_cleanup = path;
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let inner_c = Arc::clone(&inner);
                            let sc_c = Arc::clone(&sidecar_for);
                            thread::spawn(move || {
                                if let (Ok(to), Ok(closer)) =
                                    (stream.try_clone(), stream.try_clone())
                                {
                                    handle_local_stream(
                                        stream,
                                        to,
                                        ClientCloser::Unix(closer),
                                        &inner_c,
                                        &sc_c,
                                    );
                                }
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
                let _ = fs::remove_file(&path_cleanup);
            });
            Ok(socket_str)
        }
        #[cfg(not(unix))]
        {
            let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
            let addr = listener.local_addr().map_err(|e| e.to_string())?;
            listener.set_nonblocking(true).map_err(|e| e.to_string())?;
            let socket_str = format!("tcp://127.0.0.1:{}", addr.port());
            let stop = Arc::new(AtomicBool::new(false));
            {
                let mut g = self.inner.lock().expect("mcp server mutex");
                if let Some(prev) = g.local_stop.take() {
                    prev.store(true, Ordering::SeqCst);
                }
                g.local_socket_name = socket_str.clone();
                g.local_stop = Some(Arc::clone(&stop));
            }
            let inner = Arc::clone(&self.inner);
            let sidecar_for = Arc::clone(&self.sidecar_for);
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let inner_c = Arc::clone(&inner);
                            let sc_c = Arc::clone(&sidecar_for);
                            thread::spawn(move || {
                                if let (Ok(to), Ok(closer)) =
                                    (stream.try_clone(), stream.try_clone())
                                {
                                    handle_local_stream(
                                        stream,
                                        to,
                                        ClientCloser::Tcp(closer),
                                        &inner_c,
                                        &sc_c,
                                    );
                                }
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Ok(socket_str)
        }
    }

    /// Serves this session's agent over `pipe`: the first client that `admits` allows and that sends
    /// the token first. Then the pipe is closed.
    pub fn listen_pipe(&self, pipe: Arc<dyn AgentPipe>, admits: PipeAdmits) {
        self.inner.lock().expect("mcp server mutex").pipe = Some(Arc::clone(&pipe));
        let inner = Arc::clone(&self.inner);
        let sidecar_for = Arc::clone(&self.sidecar_for);
        thread::spawn(move || {
            while let Ok(client) = pipe.accept(&*admits) {
                if let (Ok(to), Ok(closer)) = (client.try_clone(), client.try_clone()) {
                    let closer = ClientCloser::Pipe(closer);
                    if handle_local_stream(client, to, closer, &inner, &sidecar_for) {
                        break;
                    }
                }
            }
            pipe.close();
        });
    }

    pub fn listen_http(&self, port: u16) -> Result<u16, String> {
        self.close_http();
        let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string())?;
        let bound_port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;

        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut g = self.inner.lock().expect("mcp server mutex");
            g.http_port = bound_port;
            g.http_stop = Some(Arc::clone(&stop));
        }

        let inner = Arc::clone(&self.inner);
        let sidecar_for = Arc::clone(&self.sidecar_for);
        let join = thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let inner_c = Arc::clone(&inner);
                        let sc_c = Arc::clone(&sidecar_for);
                        thread::spawn(move || {
                            handle_http_connection(stream, bound_port, inner_c, sc_c);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            #[cfg(unix)]
            stop_listening(&listener);
        });
        self.inner.lock().expect("mcp server mutex").http_join = Some(join);
        Ok(bound_port)
    }

    pub fn close_http(&self) {
        let (closers, host_opt, closed_conns, join) = {
            let mut g = self.inner.lock().expect("mcp server mutex");
            if let Some(stop) = g.http_stop.take() {
                stop.store(true, Ordering::SeqCst);
            }
            let was_open = g.http_port != 0;
            g.http_port = 0;
            let closers: Vec<ClientCloser> = g.http_clients.drain().map(|(_, c)| c).collect();
            let mut closed_conns: Vec<String> = g
                .http_sessions
                .drain()
                .map(|(sid, _)| http_session_conn(&sid))
                .collect();
            if was_open && !g.channel.is_empty() {
                closed_conns.push(format!("channel:{}", g.channel));
            }
            (closers, g.host.clone(), closed_conns, g.http_join.take())
        };
        if let Some(j) = join {
            let _ = j.join();
        }
        for c in closers {
            c.close();
        }
        if let Some(host) = host_opt {
            for conn in closed_conns {
                host.notify(MCP_CLOSED, json!({ "connection": conn }));
            }
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.close_http();
        let (closers, host_opt, notify_id, pipe) = {
            let mut g = self.inner.lock().expect("mcp server mutex");
            g.dropped = true;
            if let Some(stop) = g.local_stop.take() {
                stop.store(true, Ordering::SeqCst);
            }
            let closers: Vec<ClientCloser> = g.local_clients.drain().map(|(_, (_, c))| c).collect();
            g.local_writers.clear();
            let gated = g.channel.is_empty();
            let host = g.host.clone();
            let notify_id = g.notify_id.take();
            (closers, host.map(|h| (h, gated)), notify_id, g.pipe.take())
        };
        if let Some(pipe) = pipe {
            pipe.close();
        }
        for c in closers {
            c.close();
        }
        if let Some((host, gated)) = host_opt {
            if let Some(id) = notify_id {
                host.remove_mcp_notify(id);
            }
            if gated {
                host.set_mcp_gate(None);
            }
        }
    }
}

pub fn is_dry_run_allowed_in_mcp(operation: &str, params: &Value) -> bool {
    let is_dry = params.get("dryRun").and_then(Value::as_bool) == Some(true)
        || (operation == "hss.patch"
            && params.get("dry_run").and_then(Value::as_bool) == Some(true));
    is_dry
        && matches!(
            operation,
            "document.export"
                | "document.resample"
                | "fonts.collect"
                | "hss.patch"
                | "timing.snap_to_keyframes"
                | "timing.fix_overlaps"
                | "timing.apply_lead"
                | "motion.apply_tracking"
                | "node.trace_image"
        )
}

fn caller_for_inner(
    inner: &Arc<Mutex<ServerInner>>,
    mcp: &Value,
    operation: &str,
    params: &Value,
) -> Result<ApiCaller, ApiError> {
    let connection = mcp
        .as_object()
        .and_then(|o| o.get("connection"))
        .and_then(Value::as_str);
    let Some(connection) = connection else {
        return Err(ApiError::new(
            api_errors::NOT_GRANTED,
            "The call names no MCP connection.",
        ));
    };
    if is_change(operation) {
        if operation == "document.reload" {
            if params.get("force").and_then(Value::as_bool) == Some(true) {
                return Err(ApiError::new(
                    api_errors::REFUSED,
                    "Through MCP, document.reload only reloads unmodified tabs (force: true is not allowed).",
                ));
            }
        } else if !matches!(
            operation,
            "document.apply" | "hss.patch" | "project.open_document"
        ) && !is_dry_run_allowed_in_mcp(operation, params)
        {
            return Err(ApiError::new(
                api_errors::REFUSED,
                "Through MCP, only document.apply and hss.patch write (landing in review), project.open_document opens tabs, clean document.reload reloads unmodified tabs, and supported operations may preview with dryRun: true.",
            ));
        }
    }
    let client_label = mcp
        .get("client")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("MCP agent");
    let skills_fn = inner.lock().expect("mcp server mutex").skills.clone();
    let mut caller = ApiCaller {
        id: format!("mcp:{connection}"),
        label: client_label.to_owned(),
        reviewed: true,
        all_documents: true,
        ..ApiCaller::default()
    };
    if let Some(project) = skills_fn.and_then(|f| f()) {
        caller.skills = true;
        caller.project = Some(project);
    }
    Ok(caller)
}

fn ensure_host(
    inner: &Arc<Mutex<ServerInner>>,
    sidecar_for: &SidecarFor,
) -> Option<WeakSidecarHost> {
    let host = sidecar_for()?;
    let (needs_gate, old_notify, same_host) = {
        let mut g = inner.lock().expect("mcp server mutex");
        if g.dropped {
            return None;
        }
        let is_channel = !g.channel.is_empty();
        let same = g.host.as_ref().is_some_and(|prev| prev.ptr_eq(&host));
        let old = if same {
            None
        } else {
            g.host.clone().zip(g.notify_id.take())
        };
        g.host = Some(host.clone());
        (!is_channel, old, same)
    };
    if let Some((prev_host, id)) = old_notify {
        prev_host.remove_mcp_notify(id);
    }
    if !same_host {
        let inner_notify = Arc::clone(inner);
        if let Some(notify_id) = host.add_mcp_notify(Arc::new(move |connection, text| {
            let tx = inner_notify
                .lock()
                .expect("mcp server mutex")
                .local_writers
                .get(connection)
                .map(|(_, tx)| tx.clone());
            if let Some(tx) = tx {
                match tx.try_send(text.to_owned()) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => {
                        let closer = {
                            let mut g = inner_notify.lock().expect("mcp server mutex");
                            g.local_writers
                                .remove(connection)
                                .and_then(|(id, _)| g.local_clients.remove(&id))
                                .map(|(_, c)| c)
                        };
                        if let Some(c) = closer {
                            c.close();
                        }
                    }
                    Err(TrySendError::Disconnected(_)) => {
                        inner_notify
                            .lock()
                            .expect("mcp server mutex")
                            .local_writers
                            .remove(connection);
                    }
                }
            }
        })) {
            let stale = {
                let mut g = inner.lock().expect("mcp server mutex");
                if g.dropped || !g.host.as_ref().is_some_and(|h| h.ptr_eq(&host)) {
                    true
                } else {
                    g.notify_id = Some(notify_id);
                    false
                }
            };
            if stale {
                host.remove_mcp_notify(notify_id);
            }
        }
    }
    if needs_gate {
        let still_active = {
            let g = inner.lock().expect("mcp server mutex");
            !g.dropped && g.host.as_ref().is_some_and(|h| h.ptr_eq(&host))
        };
        if still_active {
            let inner_gate = Arc::clone(inner);
            host.set_mcp_gate(Some(Arc::new(move |mcp, op, params| {
                caller_for_inner(&inner_gate, mcp, op, params)
            })));
        }
    }
    Some(host)
}

pub(crate) fn error_reply(text: &[u8], code: i32, message: &str) -> String {
    let id = serde_json::from_slice::<Value>(text)
        .ok()
        .and_then(|v| v.get("id").cloned())
        .unwrap_or(Value::Null);
    serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    }))
    .unwrap_or_default()
}

type Relayed = Box<dyn FnOnce() -> (Option<String>, u16) + Send>;

/// Sends `text` to the sidecar at once, and gives what waits for its answer.
fn relay(
    inner: &Arc<Mutex<ServerInner>>,
    sidecar_for: &SidecarFor,
    connection: &str,
    text: &[u8],
    http_headers: Option<Value>,
    config: Option<Value>,
) -> Relayed {
    let answered = |code, message: &str, status| -> Relayed {
        let reply = error_reply(text, code, message);
        Box::new(move || (Some(reply), status))
    };
    let not_installed = || {
        answered(
            -32603,
            "HikariSub's AI sidecar isn't installed; install it in Settings > AI.",
            503,
        )
    };
    let Ok(text_str) = std::str::from_utf8(text) else {
        return answered(-32700, "Parse error", 400);
    };
    let Some(host) = ensure_host(inner, sidecar_for) else {
        return not_installed();
    };
    let mut params = Map::new();
    params.insert("connection".to_owned(), json!(connection));
    params.insert("text".to_owned(), json!(text_str));
    if let Some(h) = http_headers {
        params.insert("http".to_owned(), h);
    }
    if let Some(c) = config {
        params.insert("config".to_owned(), c);
    }
    let (tx, rx) = mpsc::channel();
    let sent = host.request(
        MCP_MESSAGE,
        Value::Object(params),
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    if sent.is_none() {
        return not_installed();
    }
    let text = text.to_vec();
    Box::new(move || {
        let why = match rx.recv() {
            Ok(Ok(answer)) => {
                let reply = answer["reply"].as_str().map(str::to_owned);
                let status = answer["status"].as_u64().unwrap_or(200) as u16;
                return (reply, status);
            }
            Ok(Err(failure)) => failure.message,
            Err(_) => "it was stopped".to_owned(),
        };
        let why = format!("HikariSub's AI sidecar failed: {why}");
        (Some(error_reply(&text, -32603, &why)), 503)
    })
}

/// The next line that isn't empty, or nothing at the end or when it's over the size limit.
fn next_message(from: &mut impl BufRead) -> Option<Vec<u8>> {
    loop {
        let mut line = Vec::new();
        let mut limited = from.by_ref().take(MAX_MESSAGE_BYTES as u64 + 1);
        let read = limited.read_until(b'\n', &mut line).ok()?;
        if read == 0 || read > MAX_MESSAGE_BYTES {
            return None;
        }
        let message = line.trim_ascii();
        if !message.is_empty() {
            return Some(message.to_vec());
        }
    }
}

/// The first line a client sends, if it is no longer than a token of `length` bytes and comes in
/// time.
fn read_token(
    from: &mut impl BufRead,
    length: usize,
    closer: ClientCloser,
) -> Option<(Vec<u8>, ClientCloser)> {
    let (arrived, waiting) = mpsc::channel::<()>();
    let timer = thread::spawn(move || {
        if waiting.recv_timeout(TOKEN_WAIT) == Err(RecvTimeoutError::Timeout) {
            closer.close();
        }
        closer
    });
    let mut line = Vec::new();
    let mut limited = from.by_ref().take(length as u64 + 2);
    let read = limited.read_until(b'\n', &mut line);
    drop(arrived);
    let closer = timer.join().ok()?;
    let complete = read.is_ok() && line.ends_with(b"\n");
    complete.then(|| (line.trim_ascii().to_vec(), closer))
}

/// Relays one client's messages until it leaves. Answers whether it sent the token.
fn handle_local_stream(
    from: impl Read,
    to: impl Write + Send + 'static,
    closer: ClientCloser,
    inner: &Arc<Mutex<ServerInner>>,
    sidecar_for: &SidecarFor,
) -> bool {
    let mut from = BufReader::new(from);
    let length = inner.lock().expect("mcp server mutex").token.len();
    let Some((token, closer)) = read_token(&mut from, length, closer) else {
        return false;
    };
    let still_reads_after_it_ends = !matches!(closer, ClientCloser::Pipe(_));
    let (client_id, conn_name) = {
        let mut g = inner.lock().expect("mcp server mutex");
        if !same_secret(&token, g.token.as_bytes()) {
            return false;
        }
        if !g.channel.is_empty() && !g.local_clients.is_empty() {
            return false;
        }
        let id = g.next_id;
        g.next_id += 1;
        let conn = if g.channel.is_empty() {
            format!("local-{id}")
        } else {
            format!("channel:{}", g.channel)
        };
        g.local_clients.insert(id, (conn.clone(), closer));
        (id, conn)
    };

    let (write_tx, write_rx) = mpsc::sync_channel::<String>(LOCAL_WRITE_QUEUE_CAP);
    let writer_join = thread::spawn(move || {
        let mut to = to;
        while let Ok(mut line) = write_rx.recv() {
            line.push('\n');
            if to
                .write_all(line.as_bytes())
                .and_then(|()| to.flush())
                .is_err()
            {
                break;
            }
        }
    });
    inner
        .lock()
        .expect("mcp server mutex")
        .local_writers
        .insert(conn_name.clone(), (client_id, write_tx.clone()));
    let mut answers = Vec::new();
    while let Some(message) = next_message(&mut from) {
        let relayed = relay(inner, sidecar_for, &conn_name, &message, None, None);
        let tx = write_tx.clone();
        answers.retain(|answer: &thread::JoinHandle<()>| !answer.is_finished());
        answers.push(thread::spawn(move || {
            if let (Some(reply), _) = relayed() {
                let _ = tx.send(reply);
            }
        }));
    }
    if still_reads_after_it_ends {
        for answer in answers {
            let _ = answer.join();
        }
    }

    drop(write_tx);
    let (client, host) = {
        let mut g = inner.lock().expect("mcp server mutex");
        g.local_writers.remove(&conn_name);
        (g.local_clients.remove(&client_id), g.host.clone())
    };
    if still_reads_after_it_ends {
        let _ = writer_join.join();
    }
    if let Some((_, closer)) = client {
        closer.close();
    }
    if let Some(host) = host {
        host.notify(MCP_CLOSED, json!({ "connection": conn_name }));
    }
    true
}

fn http_status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    body: &[u8],
    keep_alive: bool,
    is_json: bool,
    extra: &str,
) -> bool {
    let conn = if keep_alive { "keep-alive" } else { "close" };
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nConnection: {conn}\r\nContent-Length: {}\r\n",
        http_status_text(status),
        body.len()
    );
    if !body.is_empty() {
        head.push_str(if is_json {
            "Content-Type: application/json\r\n"
        } else {
            "Content-Type: text/plain; charset=utf-8\r\n"
        });
    }
    head.push_str(extra);
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(body))
        .and_then(|_| stream.flush())
        .is_ok()
}

fn handle_http_connection(
    mut stream: TcpStream,
    port: u16,
    inner: Arc<Mutex<ServerInner>>,
    sidecar_for: SidecarFor,
) {
    let client_id = {
        let mut g = inner.lock().expect("mcp server mutex");
        let id = g.next_id;
        g.next_id += 1;
        if let Ok(cloned) = stream.try_clone() {
            g.http_clients.insert(id, ClientCloser::Tcp(cloned));
        }
        id
    };

    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let port_str = port.to_string();

    loop {
        let head_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if buf.len() > MAX_HEADER_BYTES {
                write_http_response(&mut stream, 431, b"Headers too large", false, false, "");
                inner
                    .lock()
                    .expect("mcp server mutex")
                    .http_clients
                    .remove(&client_id);
                return;
            }
            match stream.read(&mut tmp) {
                Ok(0) | Err(_) => {
                    inner
                        .lock()
                        .expect("mcp server mutex")
                        .http_clients
                        .remove(&client_id);
                    return;
                }
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        };

        let head_str = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let mut lines = head_str.lines();
        let Some(req_line) = lines.next() else {
            write_http_response(&mut stream, 400, b"Bad request line", false, false, "");
            break;
        };
        let parts: Vec<&str> = req_line.trim().split(' ').collect();
        if parts.len() != 3 {
            write_http_response(&mut stream, 400, b"Bad request line", false, false, "");
            break;
        }
        let method = parts[0];
        let (path, query) = match parts[1].split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (parts[1], None),
        };
        let version = parts[2];

        let mut headers = HashMap::new();
        let mut bad_header = false;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().is_empty() {
                    bad_header = true;
                    break;
                }
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
            } else {
                bad_header = true;
                break;
            }
        }
        if bad_header {
            write_http_response(&mut stream, 400, b"Bad header", false, false, "");
            break;
        }
        if headers.contains_key("transfer-encoding") {
            write_http_response(
                &mut stream,
                501,
                b"Send the body with Content-Length",
                false,
                false,
                "",
            );
            break;
        }
        let content_length = match headers.get("content-length") {
            None => 0usize,
            Some(v) => match v.parse::<usize>() {
                Ok(n) => n,
                Err(_) => {
                    write_http_response(&mut stream, 400, b"Bad Content-Length", false, false, "");
                    break;
                }
            },
        };
        if content_length > MAX_MESSAGE_BYTES {
            write_http_response(&mut stream, 413, b"Message too large", false, false, "");
            break;
        }

        let body_start = head_end + 4;
        while buf.len() < body_start + content_length {
            match stream.read(&mut tmp) {
                Ok(0) | Err(_) => {
                    inner
                        .lock()
                        .expect("mcp server mutex")
                        .http_clients
                        .remove(&client_id);
                    return;
                }
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        }
        let body = buf[body_start..body_start + content_length].to_vec();
        buf.drain(..body_start + content_length);

        let keep_alive = version == "HTTP/1.1"
            && headers
                .get("connection")
                .map(|v| !v.eq_ignore_ascii_case("close"))
                .unwrap_or(true);

        let host = headers.get("host").map(String::as_str).unwrap_or("");
        let expected_h1 = format!("127.0.0.1:{port_str}");
        let expected_h2 = format!("localhost:{port_str}");
        if host != expected_h1 && host != expected_h2 {
            write_http_response(&mut stream, 403, b"Unknown Host", false, false, "");
            break;
        }
        if let Some(origin) = headers.get("origin")
            && !origin.is_empty()
            && *origin != format!("http://127.0.0.1:{port_str}")
            && *origin != format!("http://localhost:{port_str}")
        {
            write_http_response(&mut stream, 403, b"Unknown Origin", false, false, "");
            break;
        }
        if path != "/mcp" {
            if !write_http_response(&mut stream, 404, b"Not found", keep_alive, false, "")
                || !keep_alive
            {
                break;
            }
            continue;
        }
        if method != "POST" && method != "DELETE" {
            if !write_http_response(
                &mut stream,
                405,
                b"Only POST or DELETE",
                keep_alive,
                false,
                "Allow: POST, DELETE\r\n",
            ) || !keep_alive
            {
                break;
            }
            continue;
        }
        let expected_token = inner.lock().expect("mcp server mutex").token.clone();
        let auth = headers
            .get("authorization")
            .map(String::as_str)
            .unwrap_or("");
        let token_ok = auth
            .strip_prefix("Bearer ")
            .map(|t| same_secret(t.trim().as_bytes(), expected_token.as_bytes()))
            .unwrap_or(false);
        if !token_ok {
            if !write_http_response(
                &mut stream,
                401,
                b"Unauthorized",
                keep_alive,
                false,
                "WWW-Authenticate: Bearer\r\n",
            ) || !keep_alive
            {
                break;
            }
            continue;
        }

        if method == "DELETE" {
            let Some(sid) = headers
                .get("mcp-session-id")
                .filter(|s| valid_session_id(s))
            else {
                if !write_http_response(
                    &mut stream,
                    400,
                    b"Missing or invalid Mcp-Session-Id",
                    keep_alive,
                    false,
                    "",
                ) || !keep_alive
                {
                    break;
                }
                continue;
            };
            let (removed, host_opt, closed_conns) = {
                let mut g = inner.lock().expect("mcp server mutex");
                let mut closed = prune_http_sessions(&mut g, Instant::now());
                let removed = g.channel.is_empty() && g.http_sessions.remove(sid).is_some();
                if removed {
                    closed.push(http_session_conn(sid));
                }
                (removed, g.host.clone(), closed)
            };
            if let Some(host) = host_opt {
                for conn in closed_conns {
                    host.notify(MCP_CLOSED, json!({ "connection": conn }));
                }
            }
            let (status, msg): (u16, &[u8]) = if removed {
                (200, b"")
            } else {
                (404, b"Unknown or expired Mcp-Session-Id")
            };
            if !write_http_response(&mut stream, status, msg, keep_alive, false, "") || !keep_alive
            {
                break;
            }
            continue;
        }

        let ct = headers
            .get("content-type")
            .map(|v| v.to_ascii_lowercase())
            .unwrap_or_default();
        if !ct.starts_with("application/json") {
            if !write_http_response(
                &mut stream,
                415,
                b"Send application/json",
                keep_alive,
                false,
                "",
            ) || !keep_alive
            {
                break;
            }
            continue;
        }

        let config = match query.map(parse_query_config).transpose() {
            Ok(cfg) => cfg.flatten(),
            Err(reason) => {
                if !write_http_response(&mut stream, 400, reason.as_bytes(), keep_alive, false, "")
                    || !keep_alive
                {
                    break;
                }
                continue;
            }
        };

        let header_sid = headers.get("mcp-session-id").map(String::as_str);
        if let Some(sid) = header_sid
            && !valid_session_id(sid)
        {
            if !write_http_response(
                &mut stream,
                400,
                b"Invalid Mcp-Session-Id",
                keep_alive,
                false,
                "",
            ) || !keep_alive
            {
                break;
            }
            continue;
        }

        let rpc_method = jsonrpc_method(&body);
        let session_resolution = {
            let mut g = inner.lock().expect("mcp server mutex");
            let now = Instant::now();
            let mut closed = prune_http_sessions(&mut g, now);
            let host_opt = g.host.clone();
            if !g.channel.is_empty() {
                Ok((
                    format!("channel:{}", g.channel),
                    None,
                    false,
                    host_opt,
                    closed,
                ))
            } else if let Some(sid) = header_sid {
                if let Some(last_seen) = g.http_sessions.get_mut(sid) {
                    *last_seen = now;
                    Ok((
                        http_session_conn(sid),
                        Some(sid.to_owned()),
                        false,
                        host_opt,
                        closed,
                    ))
                } else {
                    Err((host_opt, closed))
                }
            } else if matches!(
                rpc_method.as_deref(),
                Some("initialize" | "server/discover")
            ) {
                if g.http_sessions.len() >= MAX_HTTP_SESSIONS
                    && let Some(oldest) = g
                        .http_sessions
                        .iter()
                        .min_by_key(|(_, ts)| **ts)
                        .map(|(k, _)| k.clone())
                {
                    g.http_sessions.remove(&oldest);
                    closed.push(http_session_conn(&oldest));
                }
                let sid = new_mcp_token()[..32].to_owned();
                g.http_sessions.insert(sid.clone(), now);
                Ok((http_session_conn(&sid), Some(sid), false, host_opt, closed))
            } else {
                let seq = g.next_id;
                g.next_id += 1;
                Ok((
                    format!("http-ephemeral-{seq}"),
                    None,
                    true,
                    host_opt,
                    closed,
                ))
            }
        };

        let (conn_name, response_sid, ephemeral) = match session_resolution {
            Ok((conn_name, response_sid, ephemeral, host_opt, closed_conns)) => {
                if let Some(host) = host_opt {
                    for conn in closed_conns {
                        host.notify(MCP_CLOSED, json!({ "connection": conn }));
                    }
                }
                (conn_name, response_sid, ephemeral)
            }
            Err((host_opt, closed_conns)) => {
                if let Some(host) = host_opt {
                    for conn in closed_conns {
                        host.notify(MCP_CLOSED, json!({ "connection": conn }));
                    }
                }
                if !write_http_response(
                    &mut stream,
                    404,
                    b"Unknown or expired Mcp-Session-Id",
                    keep_alive,
                    false,
                    "",
                ) || !keep_alive
                {
                    break;
                }
                continue;
            }
        };

        let mut mcp_headers = Map::new();
        for (hdr, key) in [
            ("mcp-protocol-version", "protocolVersion"),
            ("mcp-method", "method"),
            ("mcp-name", "name"),
        ] {
            if let Some(v) = headers.get(hdr)
                && !v.is_empty()
            {
                mcp_headers.insert(key.to_owned(), json!(v));
            }
        }
        let headers = Some(Value::Object(mcp_headers));
        let (reply, status) = relay(&inner, &sidecar_for, &conn_name, &body, headers, config)();
        if ephemeral && let Some(host) = inner.lock().expect("mcp server mutex").host.clone() {
            host.notify(MCP_CLOSED, json!({ "connection": conn_name }));
        }
        let extra = match response_sid {
            Some(sid) if status == 200 || status == 202 => format!("Mcp-Session-Id: {sid}\r\n"),
            _ => String::new(),
        };
        let written = match reply {
            Some(r) => {
                write_http_response(&mut stream, status, r.as_bytes(), keep_alive, true, &extra)
            }
            None => write_http_response(&mut stream, 202, b"", keep_alive, false, &extra),
        };
        if !written || !keep_alive {
            break;
        }
    }

    inner
        .lock()
        .expect("mcp server mutex")
        .http_clients
        .remove(&client_id);
}

fn http_session_conn(session_id: &str) -> String {
    format!("{HTTP_CONNECTION_NAME}:{session_id}")
}

fn valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= 64
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn jsonrpc_method(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(body)
        .ok()?
        .get("method")?
        .as_str()
        .map(str::to_owned)
}

fn prune_http_sessions(g: &mut ServerInner, now: Instant) -> Vec<String> {
    let ttl = g.http_session_idle_ttl;
    let mut expired = Vec::new();
    g.http_sessions.retain(|sid, last_seen| {
        if now.saturating_duration_since(*last_seen) >= ttl {
            expired.push(http_session_conn(sid));
            false
        } else {
            true
        }
    });
    expired
}

fn parse_query_config(query: &str) -> Result<Option<Value>, &'static str> {
    let parsed =
        url::Url::parse(&format!("http://127.0.0.1/mcp?{query}")).map_err(|_| "Invalid query")?;
    let mut profile: Option<String> = None;
    let mut groups: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "profile" => {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    if trimmed.len() > MAX_MCP_CONFIG_TOKEN_LEN {
                        return Err("MCP profile too long");
                    }
                    profile = Some(trimmed.to_owned());
                }
            }
            "groups" => {
                for g in v.split(',').map(str::trim).filter(|g| !g.is_empty()) {
                    if g.len() > MAX_MCP_CONFIG_TOKEN_LEN {
                        return Err("MCP group name too long");
                    }
                    if seen.insert(g.to_owned()) {
                        if groups.len() >= MAX_MCP_GROUPS {
                            return Err("Too many MCP groups");
                        }
                        groups.push(g.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    if profile.is_none() && groups.is_empty() {
        return Ok(None);
    }
    let mut obj = Map::new();
    if let Some(p) = profile {
        obj.insert("profile".to_owned(), json!(p));
    }
    if !groups.is_empty() {
        obj.insert("groups".to_owned(), json!(groups));
    }
    Ok(Some(Value::Object(obj)))
}

#[cfg(unix)]
pub(crate) type LocalStream = std::os::unix::net::UnixStream;
#[cfg(not(unix))]
pub(crate) type LocalStream = TcpStream;

/// Connects to a running app's local socket and sends the token it asks for.
pub(crate) fn connect_local(endpoint: &McpEndpoint) -> Result<LocalStream, String> {
    let not_listening = || NOT_LISTENING_MESSAGE.to_owned();
    if endpoint.socket.is_empty() {
        return Err(not_listening());
    }
    #[cfg(unix)]
    let address = &endpoint.socket;
    #[cfg(not(unix))]
    let address = endpoint
        .socket
        .strip_prefix("tcp://")
        .ok_or_else(not_listening)?;
    let mut stream = LocalStream::connect(address).map_err(|_| not_listening())?;
    stream
        .write_all(format!("{}\n", endpoint.token).as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|_| not_listening())?;
    Ok(stream)
}

/// Asks [`McpServer`]'s local socket one line at a time.
pub struct McpBridgeClient {
    stream: LocalStream,
}

impl McpBridgeClient {
    pub fn open(endpoint: &McpEndpoint) -> Result<Self, String> {
        let stream = connect_local(endpoint)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        Ok(Self { stream })
    }

    pub fn send_notification(&mut self, json_line: &str) -> Result<(), String> {
        self.stream
            .write_all(json_line.as_bytes())
            .and_then(|_| self.stream.write_all(b"\n"))
            .and_then(|_| self.stream.flush())
            .map_err(|e| e.to_string())
    }

    pub fn send_and_read_line(&mut self, json_line: &str) -> Result<Option<String>, String> {
        self.send_notification(json_line)?;
        let mut line = String::new();
        match BufReader::new(&mut self.stream).read_line(&mut line) {
            Ok(0) => Ok(None),
            Ok(_) => Ok(Some(line.trim().to_owned())),
            Err(e) => Err(e.to_string()),
        }
    }
}
