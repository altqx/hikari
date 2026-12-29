//! `hikarisub --mcp`: the stdio MCP server an agent starts, relayed to the running app.

use crate::mcp_server::{LocalStream, MAX_MESSAGE_BYTES, McpEndpoint, connect_local, error_reply};
use crate::sandbox::PipeConnection;
use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc;
use std::thread;
use url::Url;

pub const MCP_TOKEN_VARIABLE: &str = "HIKARI_MCP_TOKEN";
pub const MCP_PROFILE_VARIABLE: &str = "HIKARI_MCP_PROFILE";
pub const MCP_GROUPS_VARIABLE: &str = "HIKARI_MCP_GROUPS";
pub const LOOPBACK_ONLY_MESSAGE: &str = "HikariSub's tools channel is on 127.0.0.1 only.";
pub const CHANNEL_CLOSED_MESSAGE: &str = "HikariSub closed this session's tools channel.";

const MAX_BRIDGE_GROUPS: usize = 32;
const VALID_PROFILES: &[&str] = &["progressive", "code-mode", "full"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpBridgeConfig {
    pub profile: Option<String>,
    pub groups: Vec<String>,
}

impl McpBridgeConfig {
    pub fn from_env_and_overrides(profile: Option<String>, groups: Option<String>) -> Self {
        let profile = profile
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                std::env::var(MCP_PROFILE_VARIABLE)
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .map(|v| v.trim().to_owned());
        let raw_groups = groups
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                std::env::var(MCP_GROUPS_VARIABLE)
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .unwrap_or_default();
        let mut seen = HashSet::new();
        let groups = raw_groups
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty() && seen.insert((*v).to_owned()))
            .map(str::to_owned)
            .collect();
        Self { profile, groups }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(profile) = &self.profile
            && !VALID_PROFILES.contains(&profile.as_str())
        {
            return Err(format!(
                "Unknown MCP profile: {profile}. Expected one of {}.",
                VALID_PROFILES.join(", ")
            ));
        }
        if self.groups.len() > MAX_BRIDGE_GROUPS {
            return Err(format!(
                "Too many MCP tool groups (limit {MAX_BRIDGE_GROUPS})."
            ));
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.profile.is_none() && self.groups.is_empty()
    }

    pub fn configure_notification(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut params = serde_json::Map::new();
        if let Some(profile) = &self.profile {
            params.insert("profile".to_owned(), serde_json::json!(profile));
        }
        if !self.groups.is_empty() {
            params.insert("groups".to_owned(), serde_json::json!(self.groups));
        }
        serde_json::to_string(&serde_json::json!({
            "jsonrpc": "2.0",
            "method": "_hikari/mcp.configure",
            "params": params,
        }))
        .ok()
    }
}

/// Relays one JSON-RPC message per line between `from_agent` and the app's local socket until the
/// app closes it. The app closes it once it has answered everything sent before `from_agent` ended.
pub fn relay_local(
    endpoint: &McpEndpoint,
    from_agent: impl Read + Send + 'static,
    to_agent: impl Write,
) -> Result<(), String> {
    relay_local_with_config(endpoint, &McpBridgeConfig::default(), from_agent, to_agent)
}

/// Relays like [`relay_local`], sending an initial session configuration notification when set.
pub fn relay_local_with_config(
    endpoint: &McpEndpoint,
    config: &McpBridgeConfig,
    from_agent: impl Read + Send + 'static,
    to_agent: impl Write,
) -> Result<(), String> {
    config.validate()?;
    let app = connect_local(endpoint)?;
    let mut to_app = app.try_clone().map_err(|e| e.to_string())?;
    if let Some(configure) = config.configure_notification() {
        to_app
            .write_all(configure.as_bytes())
            .and_then(|()| to_app.write_all(b"\n"))
            .and_then(|()| to_app.flush())
            .map_err(|e| e.to_string())?;
    }
    thread::spawn(move || {
        let _ = copy_flushed(from_agent, &to_app);
        let _ = to_app.shutdown(Shutdown::Write);
    });
    let _ = copy_flushed(&app as &LocalStream, to_agent);
    Ok(())
}

/// Relays like [`relay_local`], over the agent's private pipe `app`. A pipe has no half-close, so
/// what is still unanswered when `from_agent` ends is dropped.
pub fn relay_pipe(
    app: Box<dyn PipeConnection>,
    token: &str,
    from_agent: impl Read + Send + 'static,
    to_agent: impl Write,
) -> Result<(), String> {
    relay_pipe_with_config(
        app,
        token,
        &McpBridgeConfig::default(),
        from_agent,
        to_agent,
    )
}

/// Relays like [`relay_pipe`], sending an initial session configuration notification when set.
pub fn relay_pipe_with_config(
    app: Box<dyn PipeConnection>,
    token: &str,
    config: &McpBridgeConfig,
    from_agent: impl Read + Send + 'static,
    to_agent: impl Write,
) -> Result<(), String> {
    config.validate()?;
    let mut to_app = app.try_clone().map_err(|e| e.to_string())?;
    to_app
        .write_all(format!("{token}\n").as_bytes())
        .map_err(|_| CHANNEL_CLOSED_MESSAGE)?;
    if let Some(configure) = config.configure_notification() {
        to_app
            .write_all(configure.as_bytes())
            .and_then(|()| to_app.write_all(b"\n"))
            .and_then(|()| to_app.flush())
            .map_err(|_| CHANNEL_CLOSED_MESSAGE)?;
    }
    thread::spawn(move || {
        let _ = copy_flushed(from_agent, &mut to_app);
        to_app.close();
    });
    let _ = copy_flushed(app, to_agent);
    Ok(())
}

/// Relays like [`relay_local`], over the HTTP channel at `url`. A message waiting for its answer
/// doesn't hold up the next one.
pub fn relay_http(
    url: &str,
    token: &str,
    from_agent: impl Read + Send + 'static,
    to_agent: impl Write,
) -> Result<(), String> {
    relay_http_with_config(
        url,
        token,
        &McpBridgeConfig::default(),
        from_agent,
        to_agent,
    )
}

/// Relays like [`relay_http`], forwarding `config` as query parameters on each HTTP request.
pub fn relay_http_with_config(
    url: &str,
    token: &str,
    config: &McpBridgeConfig,
    from_agent: impl Read + Send + 'static,
    mut to_agent: impl Write,
) -> Result<(), String> {
    config.validate()?;
    let mut channel = Url::parse(url)
        .ok()
        .filter(|url| url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
        .ok_or(LOOPBACK_ONLY_MESSAGE)?;
    if !config.is_empty() {
        let mut pairs = channel.query_pairs_mut();
        if let Some(profile) = &config.profile {
            pairs.append_pair("profile", profile);
        }
        if !config.groups.is_empty() {
            pairs.append_pair("groups", &config.groups.join(","));
        }
    }
    let token = token.to_owned();
    let (answer, answers) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(from_agent).split(b'\n') {
            let Ok(line) = line else { break };
            let message = line.trim_ascii().to_vec();
            if message.is_empty() {
                continue;
            }
            let (channel, token, answer) = (channel.clone(), token.clone(), answer.clone());
            thread::spawn(move || {
                let _ = answer.send(post(&channel, &token, &message));
            });
        }
    });
    for reply in answers {
        let reply = reply.ok_or(CHANNEL_CLOSED_MESSAGE)?;
        let body = reply.trim_ascii();
        if !body.is_empty() && write_line(&mut to_agent, body).is_err() {
            break;
        }
    }
    Ok(())
}

fn write_line(to_agent: &mut impl Write, body: &[u8]) -> io::Result<()> {
    to_agent.write_all(body)?;
    to_agent.write_all(b"\n")?;
    to_agent.flush()
}

fn copy_flushed(mut from: impl Read, mut to: impl Write) -> io::Result<()> {
    let mut buffer = vec![0; 64 << 10];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => {
                to.write_all(&buffer[..read])?;
                to.flush()?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

fn refusal(message: &[u8], reason: &str) -> Vec<u8> {
    let awaits_no_answer =
        serde_json::from_slice::<serde_json::Value>(message).is_ok_and(|message| {
            message.is_object() && (message.get("id").is_none() || message.get("method").is_none())
        });
    if awaits_no_answer {
        return Vec::new();
    }
    error_reply(message, -32600, reason).into_bytes()
}

/// The body of the channel's answer, or nothing once the channel is closed to this session.
fn post(channel: &Url, token: &str, message: &[u8]) -> Option<Vec<u8>> {
    if message.len() > MAX_MESSAGE_BYTES {
        return Some(refusal(message, "Message too large"));
    }
    let port = channel.port_or_known_default()?;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    let target = match channel.query() {
        Some(query) if !query.is_empty() => format!("{}?{query}", channel.path()),
        _ => channel.path().to_owned(),
    };
    let head = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         Authorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n",
        message.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(message).ok()?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).ok()?;

    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut response = httparse::Response::new(&mut headers);
    let httparse::Status::Complete(body_start) = response.parse(&answer).ok()? else {
        return None;
    };
    if matches!(response.code, Some(401 | 403 | 404)) {
        return None;
    }
    let header = |name: &str| {
        response
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .and_then(|header| std::str::from_utf8(header.value).ok())
            .map(str::trim)
    };
    let length = header("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let body = answer.get(body_start..)?.get(..length)?;
    if body.is_empty() || header("content-type") == Some("application/json") {
        return Some(body.to_vec());
    }
    Some(refusal(message, &String::from_utf8_lossy(body)))
}
