#![forbid(unsafe_code)]

use hikari_ai::ApiCaller;
use hikari_ai::http_relay::{HttpRelay, provider_targets};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, Preset, Provider, Providers, preset_provider,
};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions, rpc};
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Default)]
struct MemConfig(Config);
impl ConfigStore for MemConfig {
    fn load(&self) -> Config {
        self.0.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.0 = config.clone();
        true
    }
}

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

fn spawn_one_shot_http(
    handler: impl FnOnce(String, TcpStream) + Send + 'static,
) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let n = stream.read(&mut buf).unwrap_or(0);
            handler(String::from_utf8_lossy(&buf[..n]).into_owned(), stream);
        }
    });
    (port, handle)
}

// parity: AiRelaySidecarTest.TheSandboxedSidecarListsModelsThroughTheRelayWithQtsKey
#[test]
fn relay_sidecar_lists_models_through_relay_with_key() {
    let secret = "sk-relay-sidecar-secret";
    let (port, server) = spawn_one_shot_http(move |req, mut stream| {
        assert!(req.contains(&format!("authorization: Bearer {secret}")));
        let body = r#"{"models":[{"id":"gpt-5","name":"GPT 5"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
    });

    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let mut p: Provider = preset_provider(Preset::Custom, "local", "Local");
    p.base_url = format!("http://127.0.0.1:{port}/v1");
    p.needs_key = true;
    providers.lock().unwrap().add(p, secret).unwrap();

    let dir = std::env::temp_dir().join(format!("hikari-relay-sidecar-{}", std::process::id()));
    let opts = SidecarOptions {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        arguments: vec!["--mode".to_owned(), "relay-models".to_owned()],
        working_directory: Some(dir.clone()),
        sandbox: true,
        ..SidecarOptions::default()
    };
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let relay = Arc::new(HttpRelay::with_system_network(provider_targets(providers)));
    relay.attach(&host);

    assert!(
        host.request_sync(
            "_hikari/providers.set",
            json!({
                "providers": [{
                    "id": "local",
                    "preset": "custom",
                    "wire": "chat-completions",
                    "baseUrl": format!("http://127.0.0.1:{port}/v1")
                }]
            }),
            Duration::from_secs(5),
        )
        .is_ok()
    );
    let listed = host
        .request_sync(
            "_hikari/models.list",
            json!({ "providerId": "local" }),
            Duration::from_secs(5),
        )
        .expect("models listed via relay");
    server.join().unwrap();
    assert_eq!(listed["models"][0]["id"], json!("gpt-5"));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRelaySidecarTest.AnUnknownProviderFailsInQtsRelayLookup
#[test]
fn relay_sidecar_unknown_provider_fails_in_lookup() {
    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let dir = std::env::temp_dir().join(format!("hikari-relay-unknown-{}", std::process::id()));
    let opts = SidecarOptions {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        arguments: vec!["--mode".to_owned(), "relay-models".to_owned()],
        working_directory: Some(dir.clone()),
        sandbox: true,
        ..SidecarOptions::default()
    };
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let relay = Arc::new(HttpRelay::with_system_network(provider_targets(providers)));
    relay.attach(&host);

    let err = host
        .request_sync(
            "_hikari/models.list",
            json!({ "providerId": "ghost" }),
            Duration::from_secs(5),
        )
        .expect_err("unknown provider must fail");
    assert_eq!(err.code, rpc::PROVIDER_FAILED);
    assert_eq!(err.data["kind"], json!("noProvider"));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
