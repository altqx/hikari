#![forbid(unsafe_code)]

use hikari_ai::mcp_bridge::{
    McpBridgeConfig, relay_http_with_config, relay_local, relay_local_with_config,
};
use hikari_ai::mcp_server::*;
#[cfg(unix)]
use hikari_ai::sandbox::{AgentPipe, PipeConnection};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::{AiApiHost, ApiCaller, ApiError, api_errors};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
#[cfg(unix)]
use std::io::{BufRead, BufReader};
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

struct HttpReq<'a> {
    port: u16,
    method: &'a str,
    path_and_query: &'a str,
    host_header: &'a str,
    origin: Option<&'a str>,
    token: &'a str,
    session_id: Option<&'a str>,
    body: &'a str,
}

fn http_request_raw(r: HttpReq<'_>) -> (u16, Option<String>, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", r.port)).expect("connect http");
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        r.method,
        r.path_and_query,
        r.host_header,
        r.token,
        r.body.len()
    );
    if !r.body.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(o) = r.origin {
        req.push_str(&format!("Origin: {o}\r\n"));
    }
    if let Some(sid) = r.session_id {
        req.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(r.body);
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    let (head, body_part) = resp.split_once("\r\n\r\n").unwrap_or((&resp, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let resp_sid = lines.find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("mcp-session-id")
            .then(|| v.trim().to_owned())
    });
    (status, resp_sid, body_part.to_owned())
}

fn http_post_path(
    port: u16,
    path_and_query: &str,
    host_header: &str,
    origin: Option<&str>,
    token: &str,
    body: &str,
) -> (u16, String) {
    let (status, _, body_part) = http_request_raw(HttpReq {
        port,
        method: "POST",
        path_and_query,
        host_header,
        origin,
        token,
        session_id: None,
        body,
    });
    (status, body_part)
}

fn http_post(
    port: u16,
    host_header: &str,
    origin: Option<&str>,
    token: &str,
    body: &str,
) -> (u16, String) {
    http_post_path(port, "/mcp", host_header, origin, token, body)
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

#[cfg(unix)]
mod agent_pipe {
    use super::*;
    use std::io;
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use std::sync::Weak;
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// Stands in for the Windows pipe: hands out the connections of `clients` in turn, each from
    /// the process id beside it.
    struct SocketPipe {
        clients: Mutex<Option<Receiver<(u32, UnixStream)>>>,
        open: Mutex<Weak<UnixStream>>,
    }

    struct Connection(Arc<UnixStream>);

    impl AgentPipe for SocketPipe {
        fn name(&self) -> &str {
            "pipe"
        }
        fn accept(&self, admits: &dyn Fn(u32) -> bool) -> io::Result<Box<dyn PipeConnection>> {
            loop {
                let clients = self.clients.lock().unwrap();
                let next = clients.as_ref().and_then(|clients| clients.recv().ok());
                let (pid, stream) = next.ok_or(io::ErrorKind::ConnectionAborted)?;
                if admits(pid) {
                    let stream = Arc::new(stream);
                    *self.open.lock().unwrap() = Arc::downgrade(&stream);
                    return Ok(Box::new(Connection(stream)));
                }
            }
        }
        fn close(&self) {
            self.clients.lock().unwrap().take();
            if let Some(open) = self.open.lock().unwrap().upgrade() {
                let _ = open.shutdown(Shutdown::Both);
            }
        }
    }

    impl PipeConnection for Connection {
        fn try_clone(&self) -> io::Result<Box<dyn PipeConnection>> {
            Ok(Box::new(Self(Arc::clone(&self.0))))
        }
        fn close(&self) {
            let _ = self.0.shutdown(Shutdown::Both);
        }
    }

    impl Read for Connection {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            (&*self.0).read(buf)
        }
    }

    impl Write for Connection {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            (&*self.0).write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            (&*self.0).flush()
        }
    }

    const AGENT: u32 = 7;

    fn asks(clients: &Sender<(u32, UnixStream)>, pid: u32, token: &str) -> UnixStream {
        let (mut client, app) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let _ = clients.send((pid, app));
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let _ = client.write_all(format!("{token}\n{ping}\n").as_bytes());
        client
    }

    fn serve() -> (McpServer, Sender<(u32, UnixStream)>) {
        let server = McpServer::new(Arc::new(|| None), "session-token");
        server.set_channel("t1");
        let (clients, waiting) = channel();
        let pipe = SocketPipe {
            clients: Mutex::new(Some(waiting)),
            open: Mutex::default(),
        };
        server.listen_pipe(Arc::new(pipe), Box::new(|pid| pid == AGENT));
        (server, clients)
    }

    fn gets_nothing(mut client: UnixStream) -> bool {
        let mut answer = Vec::new();
        let _ = client.read_to_end(&mut answer);
        answer.is_empty()
    }

    fn gets_an_answer(client: &UnixStream) -> bool {
        let mut answer = String::new();
        BufReader::new(client).read_line(&mut answer).unwrap();
        answer.contains("AI sidecar isn't installed")
    }

    #[test]
    fn a_pipe_serves_one_client_of_the_agent_with_the_token_and_ends_with_the_channel() {
        let (_server, clients) = serve();
        assert!(gets_nothing(asks(&clients, AGENT + 1, "session-token")));
        assert!(gets_nothing(asks(&clients, AGENT, "guess")));
        let (mut endless, app) = UnixStream::pair().unwrap();
        endless.write_all(&[b'x'; 100]).unwrap();
        clients.send((AGENT, app)).unwrap();
        assert!(gets_nothing(endless));

        let client = asks(&clients, AGENT, "session-token");
        assert!(gets_an_answer(&client));
        client.shutdown(Shutdown::Write).unwrap();
        assert!(gets_nothing(client));
        assert!(gets_nothing(asks(&clients, AGENT, "session-token")));

        let (server, clients) = serve();
        let open = asks(&clients, AGENT, "session-token");
        assert!(gets_an_answer(&open));
        drop(server);
        assert!(gets_nothing(open));
    }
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
        if op["access"] == "read"
            || matches!(
                name,
                "document.apply" | "hss.patch" | "project.open_document" | "document.reload"
            )
        {
            let caller = answer.unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert!(caller.reviewed, "{name}");
            assert!(caller.all_documents, "{name}");
        } else {
            let err = answer.unwrap_err();
            assert_eq!(err.code, api_errors::REFUSED, "{name}");
            assert_eq!(
                err.message,
                "Through MCP, only document.apply and hss.patch write (landing in review), project.open_document opens tabs, clean document.reload reloads unmodified tabs, and supported operations may preview with dryRun: true.",
                "{name}"
            );
        }
    }
    for allowed in [
        "document.apply",
        "hss.patch",
        "project.open_document",
        "document.reload",
        "hss.convert",
    ] {
        let caller = server
            .caller_for(&mcp, allowed)
            .unwrap_or_else(|e| panic!("{allowed}: {e:?}"));
        assert!(caller.reviewed, "{allowed}");
    }
    for dry_run_op in [
        "document.export",
        "document.resample",
        "fonts.collect",
        "timing.snap_to_keyframes",
        "timing.fix_overlaps",
        "timing.apply_lead",
        "motion.apply_tracking",
        "node.trace_image",
    ] {
        let ok = server
            .caller_for_call(&mcp, dry_run_op, &json!({ "dryRun": true }))
            .unwrap_or_else(|e| panic!("{dry_run_op} dryRun=true: {e:?}"));
        assert!(ok.reviewed, "{dry_run_op}");
        let refused = server
            .caller_for_call(&mcp, dry_run_op, &json!({ "dryRun": false }))
            .unwrap_err();
        assert_eq!(
            refused.code,
            api_errors::REFUSED,
            "{dry_run_op} dryRun=false"
        );
    }
    let clean_reload = server
        .caller_for_call(&mcp, "document.reload", &json!({ "document": 1 }))
        .expect("clean document.reload allowed");
    assert!(clean_reload.reviewed);
    let forced_reload = server
        .caller_for_call(
            &mcp,
            "document.reload",
            &json!({ "document": 1, "force": true }),
        )
        .unwrap_err();
    assert_eq!(forced_reload.code, api_errors::REFUSED);
    for refused in [
        "files.write",
        "document.export",
        "documents.replace_everything",
    ] {
        let err = server.caller_for(&mcp, refused).unwrap_err();
        assert_eq!(err.code, api_errors::REFUSED, "{refused}");
    }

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

#[test]
fn mcp_http_session_isolation_delete_ttl_and_query_bounds() {
    let api = Arc::new(RecordingApi::new());
    let (host, dir) = make_host("http-sess", api);
    let weak = host.weak();
    let token = new_mcp_token();
    let server = McpServer::new(Arc::new(move || Some(weak.clone())), token.clone());
    let port = server.listen_http(0).expect("listen http");
    let host_hdr = format!("127.0.0.1:{port}");
    let origin = format!("http://127.0.0.1:{port}");

    let send =
        |method: &'static str, path_and_query: &str, session_id: Option<&str>, body: &str| {
            http_request_raw(HttpReq {
                port,
                method,
                path_and_query,
                host_header: &host_hdr,
                origin: Some(&origin),
                token: &token,
                session_id,
                body,
            })
        };

    let init_a = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"AgentA"}}}"#;
    let init_b = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"AgentB"}}}"#;
    let (st_a, sid_a, _) = send("POST", "/mcp", None, init_a);
    let (st_b, sid_b, _) = send("POST", "/mcp", None, init_b);
    assert_eq!(st_a, 200);
    assert_eq!(st_b, 200);
    let sid_a = sid_a.expect("session A id");
    let sid_b = sid_b.expect("session B id");
    assert_ne!(sid_a, sid_b);

    let list_req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;
    let (st_la, _, body_la) = send(
        "POST",
        "/mcp?profile=code-mode&groups=typeset,typeset,karaoke",
        Some(&sid_a),
        list_req,
    );
    let (st_lb, _, body_lb) = send("POST", "/mcp", Some(&sid_b), list_req);
    assert_eq!(st_la, 200);
    assert_eq!(st_lb, 200);
    let parsed_la: Value = serde_json::from_str(&body_la).unwrap();
    let parsed_lb: Value = serde_json::from_str(&body_lb).unwrap();
    assert_eq!(
        parsed_la["result"]["connection"],
        json!(format!("http:{sid_a}"))
    );
    assert_eq!(
        parsed_lb["result"]["connection"],
        json!(format!("http:{sid_b}"))
    );
    assert_eq!(
        parsed_la["result"]["config"],
        json!({ "profile": "code-mode", "groups": ["typeset", "karaoke"] })
    );

    let too_many: String = (0..33)
        .map(|i| format!("g{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let (st_too_many, _) = http_post_path(
        port,
        &format!("/mcp?groups={too_many}"),
        &host_hdr,
        Some(&origin),
        &token,
        list_req,
    );
    assert_eq!(st_too_many, 400);

    let (st_unknown, _, _) = send("POST", "/mcp", Some("unknown-session-id"), list_req);
    assert_eq!(st_unknown, 404);

    let (st_del, _, _) = send("DELETE", "/mcp", Some(&sid_a), "");
    assert_eq!(st_del, 200);
    let (st_after_del, _, _) = send("POST", "/mcp", Some(&sid_a), list_req);
    assert_eq!(st_after_del, 404);
    let (st_b_alive, _, _) = send("POST", "/mcp", Some(&sid_b), list_req);
    assert_eq!(st_b_alive, 200);

    server.set_http_session_idle_ttl(Duration::ZERO);
    let (st_b_expired, _, _) = send("POST", "/mcp", Some(&sid_b), list_req);
    assert_eq!(st_b_expired, 404);

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_http_query_profile_groups_and_local_notify_roundtrip() {
    let api = Arc::new(RecordingApi::new());
    let (host, dir) = make_host("cfg-notify", api);
    let weak = host.weak();
    let token = new_mcp_token();
    let server = McpServer::new(Arc::new(move || Some(weak.clone())), token.clone());
    let port = server.listen_http(0).expect("listen http");
    let socket = server.listen_local().expect("listen local");

    let list_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
    let (status, resp) = http_post_path(
        port,
        "/mcp?profile=code-mode&groups=typeset,karaoke",
        &format!("127.0.0.1:{port}"),
        Some(&format!("http://127.0.0.1:{port}")),
        &token,
        list_req,
    );
    assert_eq!(status, 200);
    let parsed: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(
        parsed["result"]["config"],
        json!({ "profile": "code-mode", "groups": ["typeset", "karaoke"] })
    );

    let bad_cfg = McpBridgeConfig {
        profile: Some("bogus".to_owned()),
        groups: vec![],
    };
    assert!(bad_cfg.validate().is_err());

    let endpoint = McpEndpoint {
        socket,
        token,
        port,
    };
    let config = McpBridgeConfig {
        profile: Some("progressive".to_owned()),
        groups: vec!["effects".to_owned()],
    };
    let search_req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_tools","arguments":{"group":"typeset"}}}"#;
    let messages = format!("{list_req}\n{search_req}\n");
    let mut output = Vec::new();
    relay_local_with_config(&endpoint, &config, Cursor::new(messages), &mut output).unwrap();
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        lines.iter().any(|m| m["id"] == json!(1)
            && m["result"]["config"] == json!({ "profile": "progressive", "groups": ["effects"] })),
        "expected configured tools/list reply in {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|m| m["method"] == json!("notifications/tools/list_changed")),
        "expected notifications/tools/list_changed notification in {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|m| m["id"] == json!(2)
                && m["result"]["structuredContent"] == json!({ "tools": [] })),
        "expected search_tools reply in {lines:?}"
    );

    let refused = McpBridgeConfig {
        profile: None,
        groups: vec!["g".repeat(65)],
    };
    let notification = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let mut output = Vec::new();
    relay_http_with_config(
        &format!("http://127.0.0.1:{port}/mcp"),
        &endpoint.token,
        &refused,
        Cursor::new(format!("{notification}\n{list_req}\n")),
        &mut output,
    )
    .unwrap();
    let answer: Value = serde_json::from_slice(&output).expect("one JSON-RPC answer");
    assert_eq!(answer["id"], json!(1));
    assert_eq!(answer["error"]["message"], json!("MCP group name too long"));

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}
