use crate::sidecar_host::WeakSidecarHost;
use crate::{ApiCaller, ApiError, api_errors};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MCP_MESSAGE: &str = "_hikari/mcp.message";
pub const MCP_CLOSED: &str = "_hikari/mcp.closed";
pub const HTTP_CONNECTION_NAME: &str = "http";
pub const NOT_LISTENING_MESSAGE: &str = "HikariSub isn't running with its MCP server on. Start HikariSub, turn the MCP server on in Settings > AI, then connect again.";

const MAX_HEADER_BYTES: usize = 32 << 10;
const MAX_MESSAGE_BYTES: usize = 16 << 20;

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
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let mut hasher = Sha256::new();
    #[cfg(unix)]
    {
        if let Ok(mut urandom) = fs::File::open("/dev/urandom") {
            let mut seed = [0u8; 32];
            if urandom.read_exact(&mut seed).is_ok() {
                hasher.update(seed);
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    hasher.update(now.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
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

pub type SidecarFor = Arc<dyn Fn() -> Option<WeakSidecarHost> + Send + Sync>;
pub type SkillsFor = Arc<dyn Fn() -> Option<String> + Send + Sync>;

enum ClientCloser {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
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
        }
    }
}

struct ServerInner {
    token: String,
    channel: String,
    skills: Option<SkillsFor>,
    host: Option<WeakSidecarHost>,
    local_socket_name: String,
    local_stop: Option<Arc<AtomicBool>>,
    http_port: u16,
    http_stop: Option<Arc<AtomicBool>>,
    http_join: Option<thread::JoinHandle<()>>,
    next_id: u64,
    local_clients: HashMap<u64, (String, ClientCloser)>,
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
                local_socket_name: String::new(),
                local_stop: None,
                http_port: 0,
                http_stop: None,
                http_join: None,
                next_id: 1,
                local_clients: HashMap::new(),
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

    pub fn connections(&self) -> usize {
        let g = self.inner.lock().expect("mcp server mutex");
        g.local_clients.len() + g.http_clients.len()
    }

    pub fn set_token(&self, token: impl Into<String>) {
        let (closers, host_opt, http_conn) = {
            let mut g = self.inner.lock().expect("mcp server mutex");
            g.token = token.into();
            let mut closers = Vec::new();
            for (_, (_, c)) in g.local_clients.drain() {
                closers.push(c);
            }
            for (_, c) in g.http_clients.drain() {
                closers.push(c);
            }
            let conn = if g.channel.is_empty() {
                HTTP_CONNECTION_NAME.to_owned()
            } else {
                format!("channel:{}", g.channel)
            };
            let host = if g.http_port != 0 {
                g.host.clone()
            } else {
                None
            };
            (closers, host, conn)
        };
        for c in closers {
            c.close();
        }
        if let Some(host) = host_opt {
            host.notify(MCP_CLOSED, json!({ "connection": http_conn }));
        }
    }

    pub fn caller_for(&self, mcp: &Value, operation: &str) -> Result<ApiCaller, ApiError> {
        caller_for_inner(&self.inner, mcp, operation)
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
                                if let Ok(closer_stream) = stream.try_clone() {
                                    handle_local_stream(
                                        stream,
                                        ClientCloser::Unix(closer_stream),
                                        inner_c,
                                        sc_c,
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
                                if let Ok(closer_stream) = stream.try_clone() {
                                    handle_local_stream(
                                        stream,
                                        ClientCloser::Tcp(closer_stream),
                                        inner_c,
                                        sc_c,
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
        });
        self.inner.lock().expect("mcp server mutex").http_join = Some(join);
        Ok(bound_port)
    }

    pub fn close_http(&self) {
        let (closers, host_opt, http_conn, join) = {
            let mut g = self.inner.lock().expect("mcp server mutex");
            if let Some(stop) = g.http_stop.take() {
                stop.store(true, Ordering::SeqCst);
            }
            let was_open = g.http_port != 0;
            g.http_port = 0;
            let closers: Vec<ClientCloser> = g.http_clients.drain().map(|(_, c)| c).collect();
            let conn = if g.channel.is_empty() {
                HTTP_CONNECTION_NAME.to_owned()
            } else {
                format!("channel:{}", g.channel)
            };
            (
                closers,
                was_open.then(|| g.host.clone()).flatten(),
                conn,
                g.http_join.take(),
            )
        };
        if let Some(j) = join {
            let _ = j.join();
        }
        for c in closers {
            c.close();
        }
        if let Some(host) = host_opt {
            host.notify(MCP_CLOSED, json!({ "connection": http_conn }));
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.close_http();
        let (closers, host_opt) = {
            let mut g = self.inner.lock().expect("mcp server mutex");
            if let Some(stop) = g.local_stop.take() {
                stop.store(true, Ordering::SeqCst);
            }
            let closers: Vec<ClientCloser> = g.local_clients.drain().map(|(_, (_, c))| c).collect();
            let host = g.host.take();
            (closers, host)
        };
        for c in closers {
            c.close();
        }
        if let Some(host) = host_opt {
            host.set_mcp_gate(None);
        }
    }
}

fn is_mcp_write_op(operation: &str) -> bool {
    matches!(
        operation,
        "document.apply"
            | "commands.run"
            | "settings.set"
            | "workspace.open"
            | "workspace.close"
            | "workspace.save"
            | "project.write"
    )
}

fn caller_for_inner(
    inner: &Arc<Mutex<ServerInner>>,
    mcp: &Value,
    operation: &str,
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
    if is_mcp_write_op(operation) && operation != "document.apply" {
        return Err(ApiError::new(
            api_errors::REFUSED,
            "Through MCP, only document.apply writes; its edits land in the review.",
        ));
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
        attached: Vec::new(),
        skills: false,
        project: None,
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
    let mut g = inner.lock().expect("mcp server mutex");
    let is_channel = !g.channel.is_empty();
    let needs_gate = !is_channel;
    g.host = Some(host.clone());
    drop(g);
    if needs_gate {
        let inner_gate = Arc::clone(inner);
        host.set_mcp_gate(Some(Arc::new(move |mcp, op| {
            caller_for_inner(&inner_gate, mcp, op)
        })));
    }
    Some(host)
}

fn error_reply(text: &[u8], code: i32, message: &str) -> String {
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

fn relay_sync(
    inner: &Arc<Mutex<ServerInner>>,
    sidecar_for: &SidecarFor,
    connection: &str,
    text: &[u8],
    http_headers: Option<Value>,
) -> (Option<String>, u16) {
    let Ok(text_str) = std::str::from_utf8(text) else {
        return (Some(error_reply(text, -32700, "Parse error")), 400);
    };
    let Some(host) = ensure_host(inner, sidecar_for) else {
        return (
            Some(error_reply(
                text,
                -32603,
                "HikariSub's AI sidecar isn't installed; install it in Settings > AI.",
            )),
            503,
        );
    };
    let mut params = Map::new();
    params.insert("connection".to_owned(), json!(connection));
    params.insert("text".to_owned(), json!(text_str));
    if let Some(h) = http_headers {
        params.insert("http".to_owned(), h);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let sent = host.request(
        MCP_MESSAGE,
        Value::Object(params),
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    if sent.is_none() {
        return (
            Some(error_reply(
                text,
                -32603,
                "HikariSub's AI sidecar isn't installed; install it in Settings > AI.",
            )),
            503,
        );
    }
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(val)) => {
            let reply = val.get("reply").and_then(Value::as_str).map(str::to_owned);
            let status = val.get("status").and_then(Value::as_u64).unwrap_or(200) as u16;
            (reply, status)
        }
        Ok(Err(fail)) => (
            Some(error_reply(
                text,
                -32603,
                &format!("HikariSub's AI sidecar failed: {}", fail.message),
            )),
            503,
        ),
        Err(_) => (
            Some(error_reply(
                text,
                -32603,
                "HikariSub's AI sidecar timed out",
            )),
            503,
        ),
    }
}

fn handle_local_stream<S: Read + Write>(
    mut stream: S,
    closer: ClientCloser,
    inner: Arc<Mutex<ServerInner>>,
    sidecar_for: SidecarFor,
) {
    let mut reader = BufReader::new(stream);
    let mut first_line = String::new();
    let Ok(n) = reader.read_line(&mut first_line) else {
        return;
    };
    if n == 0 {
        return;
    }
    let auth_line = first_line.trim_end_matches(['\r', '\n']);

    let (client_id, conn_name) = {
        let mut g = inner.lock().expect("mcp server mutex");
        if !same_secret(auth_line.as_bytes(), g.token.as_bytes()) {
            return;
        }
        if !g.channel.is_empty() && !g.local_clients.is_empty() {
            return;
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

    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if line.len() > MAX_MESSAGE_BYTES {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let (reply, _) =
                    relay_sync(&inner, &sidecar_for, &conn_name, trimmed.as_bytes(), None);
                if let Some(reply_str) = reply {
                    stream = reader.into_inner();
                    let ok = stream
                        .write_all(reply_str.as_bytes())
                        .and_then(|_| stream.write_all(b"\n"))
                        .and_then(|_| stream.flush())
                        .is_ok();
                    if !ok {
                        break;
                    }
                    reader = BufReader::new(stream);
                }
            }
        }
    }

    let host_opt = {
        let mut g = inner.lock().expect("mcp server mutex");
        g.local_clients.remove(&client_id);
        g.host.clone()
    };
    if let Some(host) = host_opt {
        host.notify(MCP_CLOSED, json!({ "connection": conn_name }));
    }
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
        let path = parts[1].split('?').next().unwrap_or("");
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
        if method != "POST" {
            if !write_http_response(
                &mut stream,
                405,
                b"Only POST",
                keep_alive,
                false,
                "Allow: POST\r\n",
            ) || !keep_alive
            {
                break;
            }
            continue;
        }
        let (expected_token, conn_name) = {
            let g = inner.lock().expect("mcp server mutex");
            let conn = if g.channel.is_empty() {
                HTTP_CONNECTION_NAME.to_owned()
            } else {
                format!("channel:{}", g.channel)
            };
            (g.token.clone(), conn)
        };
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
        let (reply, status) = relay_sync(
            &inner,
            &sidecar_for,
            &conn_name,
            &body,
            Some(Value::Object(mcp_headers)),
        );
        let written = match reply {
            Some(r) => write_http_response(&mut stream, status, r.as_bytes(), keep_alive, true, ""),
            None => write_http_response(&mut stream, 202, b"", keep_alive, false, ""),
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

/// Client bridge connecting an external stdio agent (`hikarisub --mcp`) to [`McpServer`].
pub struct McpBridgeClient {
    #[cfg(unix)]
    unix: Option<std::os::unix::net::UnixStream>,
    #[cfg(not(unix))]
    tcp: Option<TcpStream>,
}

impl McpBridgeClient {
    pub fn open(endpoint: &McpEndpoint) -> Result<Self, String> {
        if endpoint.socket.is_empty() {
            return Err(NOT_LISTENING_MESSAGE.to_owned());
        }
        #[cfg(unix)]
        {
            use std::os::unix::net::UnixStream;
            let mut stream = UnixStream::connect(&endpoint.socket)
                .map_err(|_| NOT_LISTENING_MESSAGE.to_owned())?;
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .map_err(|e| e.to_string())?;
            stream
                .write_all(format!("{}\n", endpoint.token).as_bytes())
                .and_then(|_| stream.flush())
                .map_err(|_| NOT_LISTENING_MESSAGE.to_owned())?;
            Ok(Self { unix: Some(stream) })
        }
        #[cfg(not(unix))]
        {
            let addr = endpoint
                .socket
                .strip_prefix("tcp://")
                .ok_or_else(|| NOT_LISTENING_MESSAGE.to_owned())?;
            let mut stream =
                TcpStream::connect(addr).map_err(|_| NOT_LISTENING_MESSAGE.to_owned())?;
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .map_err(|e| e.to_string())?;
            stream
                .write_all(format!("{}\n", endpoint.token).as_bytes())
                .and_then(|_| stream.flush())
                .map_err(|_| NOT_LISTENING_MESSAGE.to_owned())?;
            Ok(Self { tcp: Some(stream) })
        }
    }

    pub fn send_and_read_line(&mut self, json_line: &str) -> Result<Option<String>, String> {
        #[cfg(unix)]
        let stream = self.unix.as_mut().ok_or("closed")?;
        #[cfg(not(unix))]
        let stream = self.tcp.as_mut().ok_or("closed")?;

        stream
            .write_all(json_line.as_bytes())
            .and_then(|_| stream.write_all(b"\n"))
            .and_then(|_| stream.flush())
            .map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => Ok(None),
            Ok(_) => Ok(Some(line.trim().to_owned())),
            Err(e) => Err(e.to_string()),
        }
    }
}
