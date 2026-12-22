#![forbid(unsafe_code)]

use hikari_ai::mcp_bridge::relay_local;
use hikari_ai::mcp_server::*;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::{AiApiHost, ApiCaller, ApiError, api_errors};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct RecordingApi {
    calls: Mutex<Vec<(ApiCaller, String, Value)>>,
}

impl RecordingApi {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl AiApiHost for RecordingApi {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
        self.calls
            .lock()
            .unwrap()
            .push((caller.clone(), method.to_owned(), params));
        Ok(json!({
            "ok": true,
            "allDocuments": caller.all_documents,
            "reviewed": caller.reviewed,
            "label": caller.label,
            "method": method,
        }))
    }
}

fn make_host(tag: &str, api: Arc<RecordingApi>) -> (AiSidecarHost, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "hikari-mcp-srv-{}-{}-{}",
        tag,
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let opts = SidecarOptions {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        working_directory: Some(dir.clone()),
        ..SidecarOptions::default()
    };
    (
        AiSidecarHost::new(opts, Some(api), ApiCaller::new("ai", "AI", false)),
        dir,
    )
}

fn http_post(
    port: u16,
    host_header: &str,
    origin: Option<&str>,
    token: &str,
    body: &str,
) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect http");
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host_header}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(o) = origin {
        req.push_str(&format!("Origin: {o}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    let status = resp
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body_part = resp.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, body_part)
}

#[test]
fn mcp_bridge_reads_every_document_and_edit_waits_in_review() {
    let api = Arc::new(RecordingApi::new());
    let (host, dir) = make_host("bridge", Arc::clone(&api));
    let weak = host.weak();
    let token = new_mcp_token();
    let server = McpServer::new(Arc::new(move || Some(weak.clone())), token.clone());
    let sock = server.listen_local().expect("listen local");

    let mut client = McpBridgeClient::open(&McpEndpoint {
        socket: sock,
        token,
        port: 0,
    })
    .expect("bridge open");

    let init = client
        .send_and_read_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"Claude Code"}}}"#,
        )
        .unwrap()
        .unwrap();
    assert!(init.contains("HikariSub"));

    let read = client
        .send_and_read_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"documents_list","arguments":{}}}"#,
        )
        .unwrap()
        .unwrap();
    let read_val: Value = serde_json::from_str(&read).unwrap();
    let read_inner: Value =
        serde_json::from_str(read_val["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(read_inner["allDocuments"], json!(true));

    let edit = client
        .send_and_read_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"document_apply","arguments":{"edits":[]}}}"#,
        )
        .unwrap()
        .unwrap();
    let edit_val: Value = serde_json::from_str(&edit).unwrap();
    let edit_inner: Value =
        serde_json::from_str(edit_val["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(edit_inner["reviewed"], json!(true));

    let calls = api.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].0.all_documents);
    assert!(calls[1].0.reviewed);
    assert_eq!(calls[1].0.label, "Claude Code");
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn every_message_an_agent_sends_at_once_is_answered() {
    let (host, dir) = make_host("at-once", Arc::new(RecordingApi::new()));
    let weak = host.weak();
    let token = new_mcp_token();
    let server = McpServer::new(Arc::new(move || Some(weak.clone())), token.clone());
    let endpoint = McpEndpoint {
        socket: server.listen_local().expect("listen local"),
        token,
        port: 0,
    };
    let list = |id: i64| {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": "documents_list", "arguments": {} } })
        .to_string()
    };
    let messages = [list(1), list(2), list(3)].join("\n") + "\n";
    let mut answers = Vec::new();
    relay_local(&endpoint, Cursor::new(messages), &mut answers).unwrap();
    let answered: BTreeSet<i64> = String::from_utf8(answers)
        .unwrap()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["id"]
                .as_i64()
                .unwrap()
        })
        .collect();
    assert_eq!(answered, BTreeSet::from([1, 2, 3]));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_local_socket_drops_client_without_token() {
    let server = McpServer::new(Arc::new(|| None), "expected-secret-token");
    let sock = server.listen_local().expect("listen local");
    let mut client = McpBridgeClient::open(&McpEndpoint {
        socket: sock,
        token: "wrong-token".to_owned(),
        port: 0,
    })
    .expect("connect");
    let reply = client.send_and_read_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
    assert!(matches!(reply, Ok(None) | Err(_)));
}

#[test]
fn mcp_streamable_http_serves_with_token_from_local_origin_only() {
    let api = Arc::new(RecordingApi::new());
    let (host, dir) = make_host("http-ok", api);
    let weak = host.weak();
    let token = new_mcp_token();
    let server = McpServer::new(Arc::new(move || Some(weak.clone())), token.clone());
    let port = server.listen_http(0).expect("listen http");

    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"Codex"}}}"#;
    let (st_ok, resp_ok) = http_post(
        port,
        &format!("127.0.0.1:{port}"),
        Some(&format!("http://127.0.0.1:{port}")),
        &token,
        body,
    );
    assert_eq!(st_ok, 200);
    assert!(resp_ok.contains("HikariSub"));

    let (st_bad_origin, _) = http_post(
        port,
        &format!("127.0.0.1:{port}"),
        Some("https://evil.example"),
        &token,
        body,
    );
    assert_eq!(st_bad_origin, 403);

    let (st_bad_token, _) = http_post(port, &format!("127.0.0.1:{port}"), None, "wrong", body);
    assert_eq!(st_bad_token, 401);

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_streamable_http_refuses_another_host() {
    let token = new_mcp_token();
    let server = McpServer::new(Arc::new(|| None), token.clone());
    let port = server.listen_http(0).expect("listen http");
    let (status, _) = http_post(
        port,
        "evil.test:80",
        None,
        &token,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
    );
    assert_eq!(status, 403);
}

#[test]
fn mcp_caller_for_sees_every_doc_under_client_name_and_only_apply_writes() {
    let server = McpServer::new(Arc::new(|| None), "tok");
    let mcp = json!({ "connection": "local-1", "client": "Codex CLI" });

    let read_caller = server.caller_for(&mcp, "lines.list").expect("read ok");
    assert_eq!(read_caller.id, "mcp:local-1");
    assert_eq!(read_caller.label, "Codex CLI");
    assert!(read_caller.all_documents);
    assert!(read_caller.reviewed);

    let reference: Value =
        serde_json::from_str(include_str!("../../../api/data/reference-v1.json")).unwrap();
    for op in reference["operations"].as_array().unwrap() {
        let name = op["name"].as_str().unwrap();
        let answer = server.caller_for(&mcp, name);
        if op["access"] == "read" || name == "document.apply" {
            assert!(answer.is_ok(), "{name}");
        } else {
            assert_eq!(answer.unwrap_err().code, api_errors::REFUSED, "{name}");
        }
    }
    let unknown = server.caller_for(&mcp, "documents.replace_everything");
    assert_eq!(unknown.unwrap_err().code, api_errors::REFUSED);

    let no_conn = server
        .caller_for(&json!({}), "lines.list")
        .expect_err("no conn");
    assert_eq!(no_conn.code, api_errors::NOT_GRANTED);
}

#[test]
fn mcp_connections_read_skills_only_while_grant_allows() {
    let server = McpServer::new(Arc::new(|| None), "tok");
    let mcp = json!({ "connection": "local-1", "client": "Agent" });

    let without = server.caller_for(&mcp, "skills.list").unwrap();
    assert!(!without.skills);
    assert!(without.project.is_none());

    let granted = Arc::new(Mutex::new(Some("/projects/anime".to_owned())));
    let g_c = Arc::clone(&granted);
    server.set_skills(Arc::new(move || g_c.lock().unwrap().clone()));

    let with = server.caller_for(&mcp, "skills.list").unwrap();
    assert!(with.skills);
    assert_eq!(with.project.as_deref(), Some("/projects/anime"));

    *granted.lock().unwrap() = None;
    let revoked = server.caller_for(&mcp, "skills.list").unwrap();
    assert!(!revoked.skills);
    assert!(revoked.project.is_none());
}

#[test]
fn mcp_bridge_says_what_to_do_when_nothing_listens() {
    let err = McpBridgeClient::open(&McpEndpoint {
        socket: String::new(),
        token: "tok".to_owned(),
        port: 0,
    })
    .err()
    .expect("must fail when not listening");
    assert_eq!(err, NOT_LISTENING_MESSAGE);
    assert!(err.contains("Settings > AI"));
}
