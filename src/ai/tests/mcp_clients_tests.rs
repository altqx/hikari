#![forbid(unsafe_code)]

use hikari_ai::ApiCaller;
use hikari_ai::http_relay::{HTTP_DATA, HttpRelay, RelayExchange, RelayTargets};
use hikari_ai::mcp_clients::*;
use hikari_ai::providers::{AiError, ErrorKind, KeyError, KeyStore};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Default)]
struct MemKeys(HashMap<String, String>);
impl KeyStore for MemKeys {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        self.0.get(id).cloned().ok_or(KeyError::NotFound)
    }
    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0.insert(id.to_owned(), key.to_owned());
        Ok(())
    }
    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0.remove(id);
        Ok(())
    }
}

fn fake_bin() -> String {
    env!("CARGO_BIN_EXE_fake_ai_sidecar").to_owned()
}

// parity: McpClientsTest.QtStartsAStdioServerUnsandboxedWithItsSecretsAndOnlyItsOwnArguments
#[test]
fn mcp_clients_starts_stdio_server_with_secrets_and_own_args() {
    let keys = Arc::new(Mutex::new(MemKeys::default()));
    let mut secrets = McpSecrets::default();
    secrets
        .environment
        .insert("MCP_SECRET_TOKEN".to_owned(), "tok-42".to_owned());
    keys.lock()
        .unwrap()
        .write(&mcp_secret_entry("s1"), &secrets.to_json())
        .unwrap();

    let dir = std::env::temp_dir();
    let clients = McpClients::new(keys, dir);
    clients.set_servers(vec![McpServerEntry {
        id: "s1".to_owned(),
        name: "S1".to_owned(),
        transport: McpTransport::Stdio,
        command: fake_bin(),
        arguments: vec!["--build-id".to_owned(), "own-arg-only".to_owned()],
        ..McpServerEntry::default()
    }]);

    let (tx, rx) = std::sync::mpsc::channel();
    let sess = clients
        .start_stdio(
            "s1",
            Box::new(move |msg| {
                let _ = tx.send(msg);
            }),
        )
        .expect("start stdio");
    sess.send_from_sidecar(
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    );
    let init = rx.recv_timeout(Duration::from_secs(5)).expect("init reply");
    assert_eq!(init["result"]["versions"]["buildId"], json!("own-arg-only"));
    sess.stop();
}

// parity: McpClientsTest.APluginServerStartsInItsSandboxWithOnlyItsOwnEnvironment
#[test]
fn mcp_clients_plugin_server_starts_sandboxed_with_own_env() {
    let keys = Arc::new(Mutex::new(MemKeys::default()));
    let clients = McpClients::new(keys, std::env::temp_dir());
    let saw_sandboxed = Arc::new(Mutex::new(false));
    let saw_c = Arc::clone(&saw_sandboxed);
    clients.set_plugin_start(Arc::new(move |plugin, server| {
        assert_eq!(plugin, "my-plugin");
        assert_eq!(server, "tool");
        *saw_c.lock().unwrap() = true;
        let mut env = BTreeMap::new();
        env.insert("PLUGIN_ONLY".to_owned(), "yes".to_owned());
        Ok(PluginServerLaunch {
            program: PathBuf::from(fake_bin()),
            arguments: vec![],
            environment: env,
            working_directory: None,
            sandboxed: true,
        })
    }));

    let pid = plugin_mcp_server_id("my-plugin", "tool");
    clients.set_servers(vec![McpServerEntry {
        id: pid.clone(),
        name: "Plugin Tool".to_owned(),
        transport: McpTransport::Stdio,
        command: "ignored".to_owned(),
        plugin: "my-plugin".to_owned(),
        plugin_server: "tool".to_owned(),
        ..McpServerEntry::default()
    }]);

    let (tx, rx) = std::sync::mpsc::channel();
    let sess = clients
        .start_stdio(
            &pid,
            Box::new(move |msg| {
                let _ = tx.send(msg);
            }),
        )
        .expect("start plugin server");
    sess.send_from_sidecar(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }));
    let _ = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(*saw_sandboxed.lock().unwrap());
    sess.stop();
}

// parity: McpClientsTest.APluginServerThatCantStartSaysWhy
#[test]
fn mcp_clients_plugin_server_that_cant_start_says_why() {
    let keys = Arc::new(Mutex::new(MemKeys::default()));
    let clients = McpClients::new(keys, std::env::temp_dir());
    clients.set_plugin_start(Arc::new(
        |_, _| Err("missing runtime permission".to_owned()),
    ));
    let pid = plugin_mcp_server_id("bad-plugin", "srv");
    clients.set_servers(vec![McpServerEntry {
        id: pid.clone(),
        name: "Bad".to_owned(),
        transport: McpTransport::Stdio,
        command: "ignored".to_owned(),
        plugin: "bad-plugin".to_owned(),
        plugin_server: "srv".to_owned(),
        ..McpServerEntry::default()
    }]);
    let err = clients
        .start_stdio(&pid, Box::new(|_| {}))
        .err()
        .expect("must fail");
    assert!(err.contains("missing runtime permission"));
}

// parity: McpClientsTest.ACallQtDidntAdmitIsAnsweredWithAnErrorAndNeverReachesTheServer
#[test]
fn mcp_clients_unadmitted_call_answered_with_error_and_never_reaches_server() {
    let keys = Arc::new(Mutex::new(MemKeys::default()));
    let clients = McpClients::new(keys, std::env::temp_dir());
    clients.set_servers(vec![McpServerEntry {
        id: "s1".to_owned(),
        name: "S1".to_owned(),
        transport: McpTransport::Stdio,
        command: fake_bin(),
        ..McpServerEntry::default()
    }]);
    let (tx, rx) = std::sync::mpsc::channel();
    let sess = clients
        .start_stdio(
            "s1",
            Box::new(move |m| {
                let _ = tx.send(m);
            }),
        )
        .unwrap();
    let err = sess
        .send_from_sidecar(&json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": { "name": "delete_all", "arguments": {} }
        }))
        .expect("must return refusal error");
    assert_eq!(err["error"]["code"], json!(-32600));
    let received = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(received["id"], json!(7));
    assert!(received.get("error").is_some());
    sess.stop();
}

// parity: McpClientsTest.ServersEndWithTheSidecarAndARemovedOneCantStart
#[test]
fn mcp_clients_servers_end_with_sidecar_and_removed_cant_start() {
    let keys = Arc::new(Mutex::new(MemKeys::default()));
    let dir = std::env::temp_dir().join(format!("hikari-mcp-life-{}", std::process::id()));
    let clients = McpClients::new(keys, dir.clone());
    let opts = SidecarOptions {
        program: PathBuf::from(fake_bin()),
        working_directory: Some(dir.clone()),
        ..SidecarOptions::default()
    };
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    clients.attach(&host);
    clients.set_servers(vec![McpServerEntry {
        id: "s1".to_owned(),
        name: "S1".to_owned(),
        transport: McpTransport::Stdio,
        command: fake_bin(),
        ..McpServerEntry::default()
    }]);
    let _sess = clients.start_stdio("s1", Box::new(|_| {})).unwrap();
    let _ = host.request_sync("crash", Value::Null, Duration::from_secs(5));
    clients.set_servers(vec![]);
    assert!(clients.start_stdio("s1", Box::new(|_| {})).is_err());
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: McpClientsTest.AnHttpServerIsReachedAtItsOwnUrlWithItsTokenAndOnlyAdmittedCalls
#[test]
fn mcp_clients_http_server_uses_own_url_token_and_admitted_calls() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]);
            assert!(raw.contains("authorization: Bearer mcp-bearer-xyz"));
            let body = if raw.contains("tools/list") {
                r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"ping","annotations":{"readOnlyHint":true}}]}}"#
            } else {
                r#"{"jsonrpc":"2.0","id":2,"result":{"ok":true}}"#
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let keys = Arc::new(Mutex::new(MemKeys::default()));
    let secrets = McpSecrets {
        bearer: "mcp-bearer-xyz".to_owned(),
        ..McpSecrets::default()
    };
    keys.lock()
        .unwrap()
        .write(&mcp_secret_entry("h1"), &secrets.to_json())
        .unwrap();
    let clients = McpClients::new(keys, std::env::temp_dir());
    clients.set_servers(vec![McpServerEntry {
        id: "h1".to_owned(),
        name: "HTTP".to_owned(),
        transport: McpTransport::Http,
        url: format!("http://127.0.0.1:{port}/mcp"),
        trusted: true,
        ..McpServerEntry::default()
    }]);
    let fallback: RelayTargets =
        Arc::new(|_| Err(AiError::with_detail(ErrorKind::Rejected, "fallback")));
    let relay = HttpRelay::with_system_network(clients.relay_targets(fallback));

    let send = |body: &Value| {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx_ok = tx.clone();
        let body_out = Arc::new(Mutex::new(Vec::new()));
        let b_c = Arc::clone(&body_out);
        let _cancel = relay.request(
            json!({
                "stream": "m",
                "target": { "kind": "mcp", "id": "h1" },
                "method": "POST",
                "url": format!("http://127.0.0.1:{port}/ignored"),
                "body": hikari_base64::encode(serde_json::to_string(body).unwrap().as_bytes()),
            }),
            RelayExchange {
                notify: Arc::new(move |m, p| {
                    if m == HTTP_DATA
                        && let Some(b64) = p.get("data").and_then(Value::as_str)
                        && let Some(bytes) = hikari_base64::decode(b64.as_bytes())
                    {
                        b_c.lock().unwrap().extend_from_slice(&bytes);
                    }
                }),
                respond: Box::new(move |_| {
                    let _ = tx_ok.send(Ok(()));
                }),
                fail: Box::new(move |_, msg, _| {
                    let _ = tx.send(Err(msg));
                }),
            },
        );
        (
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            body_out.lock().unwrap().clone(),
        )
    };

    let (r1, _) = send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert!(r1.is_ok());
    assert_eq!(
        clients.hints("h1", "ping"),
        Some(McpToolHints {
            read_only: true,
            destructive: false
        })
    );

    let call = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "ping", "arguments": { "n": 1 } }
    });
    let (r_blocked, _) = send(&call);
    assert!(r_blocked.is_err());

    clients.admit("h1", "ping", json!({ "n": 1 }));
    let (r2, body2) = send(&call);
    assert!(r2.is_ok());
    assert!(String::from_utf8_lossy(&body2).contains("\"ok\":true"));
    server.join().unwrap();
}
