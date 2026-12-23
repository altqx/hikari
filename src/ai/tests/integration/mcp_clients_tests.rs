#![forbid(unsafe_code)]

use hikari_ai::broker::{AGENT_OUTPUT, AGENT_START, AgentBroker};
use hikari_ai::http_relay::{HTTP_DATA, HttpRelay, RelayExchange, RelayTargets};
use hikari_ai::mcp_clients::*;
use hikari_ai::providers::{AiError, ErrorKind, KeyError, KeyStore};
use hikari_ai::sandbox::{ProcessStart, start_unconfined};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(20);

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

/// Starts a stdio server as the sidecar does, with what the server then prints.
pub(crate) fn start_mcp_server(
    broker: &AgentBroker,
    server: &str,
    arguments: &[&str],
) -> (Result<Value, (i32, String)>, Receiver<Value>) {
    let (print, printed) = channel();
    broker.set_notify(Arc::new(move |method, params| {
        if method == AGENT_OUTPUT && params["stream"] == "stdout" {
            let data = hikari_base64::decode(params["data"].as_str().unwrap().as_bytes()).unwrap();
            for line in data.split_inclusive(|&byte| byte == b'\n') {
                let _ = print.send(serde_json::from_slice(line).unwrap());
            }
        }
    }));
    let (answer, answers) = channel();
    broker.call(
        AGENT_START,
        &json!({ "process": 1, "agent": format!("mcp:{server}"), "args": arguments }),
        Box::new(move |result| {
            let _ = answer.send(result);
        }),
    );
    (answers.recv_timeout(PATIENCE).unwrap(), printed)
}

#[test]
fn a_stdio_server_starts_with_its_secrets_and_only_its_own_arguments() {
    let secrets = McpSecrets {
        environment: BTreeMap::from([("HIKARI_TEST_SECRET".to_owned(), "tok-42".to_owned())]),
        ..McpSecrets::default()
    };
    let mut keys = MemKeys::default();
    keys.write(&mcp_secret_entry("s1"), &secrets.to_json())
        .unwrap();
    let clients = McpClients::new(Arc::new(Mutex::new(keys)), std::env::temp_dir());
    let broker = Arc::new(AgentBroker::new(None));
    clients.use_broker(&broker);
    clients.set_servers(vec![McpServerEntry {
        id: "s1".to_owned(),
        name: "S1".to_owned(),
        command: fake_bin(),
        arguments: vec!["agent".to_owned(), "own".to_owned()],
        ..McpServerEntry::default()
    }]);

    let (refused, _) = start_mcp_server(&broker, "s1", &["--more"]);
    assert!(refused.is_err());

    let (started, printed) = start_mcp_server(&broker, "s1", &[]);
    started.unwrap();
    let told = printed.recv_timeout(PATIENCE).unwrap();
    assert_eq!(told["started"]["args"], json!(["own"]));
    assert_eq!(told["started"]["secret"], "tok-42");

    clients.set_servers(Vec::new());
    let (removed, _) = start_mcp_server(&broker, "s1", &[]);
    assert!(removed.is_err());
}

#[test]
fn a_plugin_starts_its_own_server_or_says_why_not() {
    let keys = Arc::new(Mutex::new(MemKeys::default()));
    let clients = McpClients::new(keys, std::env::temp_dir());
    let broker = Arc::new(AgentBroker::new(None));
    clients.use_broker(&broker);
    clients.set_plugin_start(Arc::new(|plugin, server| {
        let own = ProcessStart {
            program: fake_bin().into(),
            arguments: vec!["agent".to_owned(), format!("{plugin}/{server}")],
            ..ProcessStart::default()
        };
        start_unconfined(&own).map_err(|why| why.to_string())
    }));
    let id = plugin_mcp_server_id("tools", "srv");
    clients.set_servers(vec![McpServerEntry {
        id: id.clone(),
        name: "Tools".to_owned(),
        plugin: "tools".to_owned(),
        plugin_server: "srv".to_owned(),
        ..McpServerEntry::default()
    }]);
    let (started, printed) = start_mcp_server(&broker, &id, &[]);
    started.unwrap();
    let told = printed.recv_timeout(PATIENCE).unwrap();
    assert_eq!(told["started"]["args"], json!(["tools/srv"]));

    broker.kill_all();
    clients.set_plugin_start(Arc::new(|plugin, server| {
        Err(format!("{plugin}/{server} needs a sandbox"))
    }));
    let (_, why) = start_mcp_server(&broker, &id, &[]).0.unwrap_err();
    assert!(why.contains("tools/srv needs a sandbox"), "{why}");
}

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
