use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
#[cfg(not(windows))]
use std::path::Path;
use std::time::Duration;

use interprocess::ConnectWaitMode;
use interprocess::local_socket::{ConnectOptions, Stream, prelude::*};
use serde_json::{Map, Value, json};

use crate::uuid_v4;

const HEADER_LEN: usize = 8;

/// Hard upper bound on any single Discord IPC JSON frame payload.
pub const MAX_PAYLOAD: usize = 64 * 1024;
pub const DEFAULT_HANDSHAKE_TIMEOUT_MS: i64 = 5_000;

/// Discord local RPC frame opcodes.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opcode {
    Handshake = 0,
    Frame = 1,
    Close = 2,
    Ping = 3,
    Pong = 4,
}

impl Opcode {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Handshake),
            1 => Some(Self::Frame),
            2 => Some(Self::Close),
            3 => Some(Self::Ping),
            4 => Some(Self::Pong),
            _ => None,
        }
    }
}

/// One decoded Discord IPC frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcMessage {
    pub opcode: Opcode,
    pub payload: Map<String, Value>,
}

/// Encodes one Discord IPC frame (`u32 le opcode`, `u32 le length`, compact JSON object).
pub fn encode(opcode: Opcode, payload: &Map<String, Value>) -> Vec<u8> {
    let json =
        serde_json::to_vec(&Value::Object(payload.clone())).unwrap_or_else(|_| b"{}".to_vec());
    let mut frame = Vec::with_capacity(HEADER_LEN + json.len());
    frame.extend_from_slice(&(opcode as u32).to_le_bytes());
    frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
    frame.extend_from_slice(&json);
    frame
}

/// Removes and decodes one complete frame from the front of `buffer`.
///
/// Sets `*broken = true` on invalid opcodes, oversized payloads (`> MAX_PAYLOAD`), or
/// non-object JSON payloads before allocating for oversized frames.
pub fn decode(buffer: &mut Vec<u8>, broken: &mut bool) -> Option<IpcMessage> {
    *broken = false;
    if buffer.len() < HEADER_LEN {
        return None;
    }
    let raw_op = u32::from_le_bytes(buffer[0..4].try_into().unwrap());
    let raw_len = u32::from_le_bytes(buffer[4..8].try_into().unwrap());
    let Some(opcode) = Opcode::from_u32(raw_op) else {
        *broken = true;
        return None;
    };
    let length = raw_len as usize;
    if length > MAX_PAYLOAD {
        *broken = true;
        return None;
    }
    let total = HEADER_LEN + length;
    if buffer.len() < total {
        return None;
    }
    let parsed: Result<Value, _> = serde_json::from_slice(&buffer[HEADER_LEN..total]);
    buffer.drain(..total);
    match parsed {
        Ok(Value::Object(payload)) => Some(IpcMessage { opcode, payload }),
        _ => {
            *broken = true;
            None
        }
    }
}

/// Candidate Discord IPC endpoints for the current platform, deduplicated in search order.
pub fn default_candidates(environment: &BTreeMap<String, String>) -> Vec<String> {
    #[cfg(windows)]
    {
        let _ = environment;
        (0..10)
            .map(|n| format!(r"\\.\pipe\discord-ipc-{n}"))
            .collect()
    }
    #[cfg(not(windows))]
    {
        let mut bases = Vec::new();
        for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
            if let Some(val) = environment.get(key)
                && !val.is_empty()
            {
                bases.push(val.as_str());
            }
        }
        bases.push("/tmp");

        let folders = [
            "",
            "app/com.discordapp.Discord",
            "app/com.discordapp.DiscordCanary",
            "snap.discord",
            "snap.discord-canary",
        ];
        let mut out = Vec::new();
        for base in bases {
            for folder in folders {
                for n in 0..10 {
                    let raw = if folder.is_empty() {
                        format!("{base}/discord-ipc-{n}")
                    } else {
                        format!("{base}/{folder}/discord-ipc-{n}")
                    };
                    let cleaned = clean_unix_path(&raw);
                    if !out.contains(&cleaned) {
                        out.push(cleaned);
                    }
                }
            }
        }
        out
    }
}

#[cfg(not(windows))]
fn clean_unix_path(raw: &str) -> String {
    let leading_slash = raw.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        parts.push(seg);
    }
    let mut out = String::new();
    if leading_slash {
        out.push('/');
    }
    out.push_str(&parts.join("/"));
    out
}

/// Outcome of a non-blocking read attempt from an [`IpcConnection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadStatus {
    Bytes(usize),
    WouldBlock,
    Eof,
}

/// One open Discord IPC stream.
pub trait IpcConnection {
    fn write_frame(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn read_available(&mut self, out: &mut Vec<u8>) -> io::Result<ReadStatus>;
    fn close(&mut self);
}

/// Factory that connects to the first available Discord IPC endpoint.
pub trait IpcTransport {
    fn connect(&mut self, candidates: &[String]) -> Option<Box<dyn IpcConnection>>;
}

/// Production local-socket transport backed by `interprocess` (non-blocking reads).
#[derive(Debug, Default)]
pub struct LocalSocketTransport;

struct LocalSocketConnection {
    stream: Option<Stream>,
}

impl IpcConnection for LocalSocketConnection {
    fn write_frame(&mut self, bytes: &[u8]) -> io::Result<()> {
        let Some(stream) = self.stream.as_mut() else {
            return Err(io::Error::new(ErrorKind::NotConnected, "socket closed"));
        };
        stream.write_all(bytes)?;
        stream.flush()
    }

    fn read_available(&mut self, out: &mut Vec<u8>) -> io::Result<ReadStatus> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(ReadStatus::Eof);
        };
        let mut chunk = [0u8; 4096];
        let mut total = 0usize;
        loop {
            if out.len() >= MAX_PAYLOAD + HEADER_LEN {
                return Ok(ReadStatus::Bytes(total));
            }
            match stream.read(&mut chunk) {
                Ok(0) => {
                    return if total > 0 {
                        Ok(ReadStatus::Bytes(total))
                    } else {
                        Ok(ReadStatus::Eof)
                    };
                }
                Ok(n) => {
                    out.extend_from_slice(&chunk[..n]);
                    total += n;
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    return if total > 0 {
                        Ok(ReadStatus::Bytes(total))
                    } else {
                        Ok(ReadStatus::WouldBlock)
                    };
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
    }

    fn close(&mut self) {
        self.stream = None;
    }
}

impl IpcTransport for LocalSocketTransport {
    fn connect(&mut self, candidates: &[String]) -> Option<Box<dyn IpcConnection>> {
        for candidate in candidates {
            #[cfg(not(windows))]
            if !Path::new(candidate).exists() {
                continue;
            }
            let Ok(name) = candidate_to_name(candidate) else {
                continue;
            };
            let connected = ConnectOptions::new()
                .name(name)
                .wait_mode(ConnectWaitMode::Timeout(Duration::ZERO))
                .connect_sync();
            if let Ok(stream) = connected {
                if stream.set_nonblocking(true).is_err() {
                    continue;
                }
                return Some(Box::new(LocalSocketConnection {
                    stream: Some(stream),
                }));
            }
        }
        None
    }
}

fn candidate_to_name(candidate: &str) -> io::Result<interprocess::local_socket::Name<'_>> {
    #[cfg(unix)]
    {
        use interprocess::local_socket::GenericFilePath;
        Path::new(candidate).to_fs_name::<GenericFilePath>()
    }
    #[cfg(windows)]
    {
        use interprocess::local_socket::GenericNamespaced;
        let pipe = candidate.strip_prefix(r"\\.\pipe\").unwrap_or(candidate);
        pipe.to_ns_name::<GenericNamespaced>()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IpcState {
    Closed,
    Handshaking,
    Ready,
}

/// Outcome of polling [`DiscordIpc::poll`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcEvent {
    None,
    Ready,
    Closed,
}

/// Stateful Discord IPC session over an injectable [`IpcTransport`].
pub struct DiscordIpc<T: IpcTransport> {
    client_id: String,
    candidates: Vec<String>,
    transport: T,
    connection: Option<Box<dyn IpcConnection>>,
    buffer: Vec<u8>,
    state: IpcState,
    handshake_started_ms: Option<i64>,
    handshake_timeout_ms: i64,
}

impl<T: IpcTransport> DiscordIpc<T> {
    pub fn new(client_id: String, candidates: Vec<String>, transport: T) -> Self {
        Self {
            client_id,
            candidates,
            transport,
            connection: None,
            buffer: Vec::new(),
            state: IpcState::Closed,
            handshake_started_ms: None,
            handshake_timeout_ms: DEFAULT_HANDSHAKE_TIMEOUT_MS,
        }
    }

    pub fn set_handshake_timeout_ms(&mut self, timeout_ms: i64) {
        self.handshake_timeout_ms = timeout_ms;
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn is_open(&self) -> bool {
        self.state != IpcState::Closed
    }

    pub fn is_ready(&self) -> bool {
        self.state == IpcState::Ready
    }

    /// Tries to connect and send the Discord RPC handshake. Returns `Closed` immediately if no
    /// candidate accepted the connection.
    pub fn open(&mut self, now_ms: i64) -> IpcEvent {
        if self.state != IpcState::Closed {
            return IpcEvent::None;
        }
        let Some(mut conn) = self.transport.connect(&self.candidates) else {
            return IpcEvent::Closed;
        };
        let mut payload = Map::new();
        payload.insert("v".into(), json!(1));
        payload.insert("client_id".into(), Value::String(self.client_id.clone()));
        if conn
            .write_frame(&encode(Opcode::Handshake, &payload))
            .is_err()
        {
            conn.close();
            return IpcEvent::Closed;
        }
        self.connection = Some(conn);
        self.buffer.clear();
        self.state = IpcState::Handshaking;
        self.handshake_started_ms = Some(now_ms);
        IpcEvent::None
    }

    /// Polls incoming frames and handshake timeout.
    pub fn poll(&mut self, now_ms: i64) -> IpcEvent {
        if self.state == IpcState::Closed {
            return IpcEvent::None;
        }
        if self.state == IpcState::Handshaking
            && self
                .handshake_started_ms
                .is_some_and(|start| now_ms - start >= self.handshake_timeout_ms)
        {
            self.lost();
            return IpcEvent::Closed;
        }
        let read_result = match self.connection.as_mut() {
            Some(conn) => conn.read_available(&mut self.buffer),
            None => return IpcEvent::None,
        };
        match read_result {
            Ok(ReadStatus::Bytes(_)) => {}
            Ok(ReadStatus::WouldBlock) => return IpcEvent::None,
            Ok(ReadStatus::Eof) | Err(_) => {
                self.lost();
                return IpcEvent::Closed;
            }
        }

        let mut became_ready = false;
        while matches!(self.state, IpcState::Handshaking | IpcState::Ready) {
            let mut broken = false;
            let message = decode(&mut self.buffer, &mut broken);
            if broken {
                self.lost();
                return IpcEvent::Closed;
            }
            let Some(message) = message else {
                break;
            };
            match message.opcode {
                Opcode::Frame => {
                    if self.state == IpcState::Handshaking
                        && message.payload.get("evt").and_then(Value::as_str) == Some("READY")
                    {
                        self.handshake_started_ms = None;
                        self.state = IpcState::Ready;
                        became_ready = true;
                    }
                }
                Opcode::Ping => {
                    if self.write(Opcode::Pong, &message.payload).is_err() {
                        self.lost();
                        return IpcEvent::Closed;
                    }
                }
                Opcode::Close => {
                    self.lost();
                    return IpcEvent::Closed;
                }
                Opcode::Handshake | Opcode::Pong => {}
            }
        }
        if became_ready {
            IpcEvent::Ready
        } else {
            IpcEvent::None
        }
    }

    /// Sends `SET_ACTIVITY` (an empty `activity` map clears it). Returns `false` until ready.
    pub fn set_activity(&mut self, activity: &Map<String, Value>, pid: u32) -> bool {
        if self.state != IpcState::Ready {
            return false;
        }
        let mut args = Map::new();
        args.insert("pid".into(), json!(pid));
        if !activity.is_empty() {
            args.insert("activity".into(), Value::Object(activity.clone()));
        }
        let mut payload = Map::new();
        payload.insert("cmd".into(), Value::String(String::from("SET_ACTIVITY")));
        payload.insert("args".into(), Value::Object(args));
        payload.insert("nonce".into(), Value::String(uuid_v4()));
        self.write(Opcode::Frame, &payload).is_ok()
    }

    pub fn close(&mut self) {
        if self.state == IpcState::Closed {
            return;
        }
        self.state = IpcState::Closed;
        self.handshake_started_ms = None;
        self.buffer.clear();
        if let Some(mut conn) = self.connection.take() {
            conn.close();
        }
    }

    fn lost(&mut self) {
        self.state = IpcState::Closed;
        self.handshake_started_ms = None;
        self.buffer.clear();
        if let Some(mut conn) = self.connection.take() {
            conn.close();
        }
    }

    fn write(&mut self, opcode: Opcode, payload: &Map<String, Value>) -> io::Result<()> {
        let Some(conn) = self.connection.as_mut() else {
            return Err(io::Error::new(ErrorKind::NotConnected, "not connected"));
        };
        conn.write_frame(&encode(opcode, payload))
    }
}
