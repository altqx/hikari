//! `hikarisub --mcp`: the stdio MCP server an agent starts, relayed to the running app.

use crate::mcp_server::{LocalStream, McpEndpoint, connect_local};
use crate::sandbox::PipeConnection;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc;
use std::thread;
use url::Url;

pub const MCP_TOKEN_VARIABLE: &str = "HIKARI_MCP_TOKEN";
pub const LOOPBACK_ONLY_MESSAGE: &str = "HikariSub's tools channel is on 127.0.0.1 only.";
pub const CHANNEL_CLOSED_MESSAGE: &str = "HikariSub closed this session's tools channel.";

/// Relays one JSON-RPC message per line between `from_agent` and the app's local socket until the
/// app closes it. The app closes it once it has answered everything sent before `from_agent` ended.
pub fn relay_local(
    endpoint: &McpEndpoint,
    from_agent: impl Read + Send + 'static,
    to_agent: impl Write,
) -> Result<(), String> {
    let app = connect_local(endpoint)?;
    let to_app = app.try_clone().map_err(|e| e.to_string())?;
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
    let mut to_app = app.try_clone().map_err(|e| e.to_string())?;
    to_app
        .write_all(format!("{token}\n").as_bytes())
        .map_err(|_| CHANNEL_CLOSED_MESSAGE)?;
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
    mut to_agent: impl Write,
) -> Result<(), String> {
    let channel = Url::parse(url)
        .ok()
        .filter(|url| url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
        .ok_or(LOOPBACK_ONLY_MESSAGE)?;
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

/// The body of the channel's answer, or nothing once the channel is closed to this session.
fn post(channel: &Url, token: &str, message: &[u8]) -> Option<Vec<u8>> {
    let port = channel.port_or_known_default()?;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    let head = format!(
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         Authorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n",
        channel.path(),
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
    let length = response
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case("content-length"))
        .and_then(|header| std::str::from_utf8(header.value).ok()?.trim().parse().ok())
        .unwrap_or(0);
    answer.get(body_start..)?.get(..length).map(<[u8]>::to_vec)
}
