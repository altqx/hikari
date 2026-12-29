use hikari_ai::ApiCaller;
use hikari_ai::http_relay::HttpRelay;
use hikari_ai::providers::*;
use hikari_ai::requests::*;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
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

fn make_host(tag: &str) -> (AiSidecarHost, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "hikari-req-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let opts = SidecarOptions {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        working_directory: Some(dir.clone()),
        ..SidecarOptions::default()
    };
    (
        AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false)),
        dir,
    )
}

fn make_providers(model_id: &str) -> Arc<Mutex<Providers<MemConfig, MemKeys>>> {
    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let mut p = preset_provider(Preset::OpenAI, "oa", "OpenAI");
    p.models = vec![Model {
        id: model_id.to_owned(),
        name: model_id.to_owned(),
        ..Model::default()
    }];
    providers.lock().unwrap().add(p, "sk-user-secret").unwrap();
    providers
}

fn run_complete(
    reqs: &AiRequests<MemConfig, MemKeys>,
    role: Role,
    body: Value,
    project: &str,
) -> Vec<StreamEvent> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events);
    let (tx, rx) = std::sync::mpsc::channel();
    reqs.complete(
        role,
        body,
        Arc::new(move |ev| {
            let done = matches!(ev, StreamEvent::Finished(_) | StreamEvent::Failed(_));
            events_c.lock().unwrap().push(ev);
            if done {
                let _ = tx.send(());
            }
        }),
        project,
    );
    rx.recv_timeout(Duration::from_secs(5))
        .expect("complete finished");
    let cloned = events.lock().unwrap().clone();
    drop(events);
    cloned
}

#[test]
fn ai_requests_without_provider_nothing_sent_no_sidecar_starts() {
    let starts = Arc::new(AtomicUsize::new(0));
    let starts_c = Arc::clone(&starts);
    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let reqs = AiRequests::new(
        providers,
        Arc::new(move || {
            starts_c.fetch_add(1, Ordering::SeqCst);
            None
        }),
    );
    let events = run_complete(&reqs, Role::Chat, json!({}), "");
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert!(matches!(
        events.last(),
        Some(StreamEvent::Failed(e)) if e.kind == ErrorKind::NoProvider
    ));
}

#[test]
fn ai_requests_relay_reaches_provider_with_keychain_key() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap();
        let raw = String::from_utf8_lossy(&buf[..n]);
        assert!(raw.contains("authorization: Bearer sk-keychain-999"));
        let body = r#"{"ok":true}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
    });

    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let mut p = preset_provider(Preset::Custom, "c", "Custom");
    p.base_url = format!("http://127.0.0.1:{port}/v1");
    p.needs_key = true;
    p.models = vec![Model {
        id: "relay-echo".to_owned(),
        ..Model::default()
    }];
    providers.lock().unwrap().add(p, "sk-keychain-999").unwrap();

    let (host, dir) = make_host("relay-key");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    let relay = Arc::new(HttpRelay::with_system_network(reqs.relay_targets()));
    relay.attach(&host);

    let events = run_complete(&reqs, Role::Chat, json!({ "messages": [] }), "");
    server.join().unwrap();
    assert!(matches!(events.last(), Some(StreamEvent::Finished(_))));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_requests_carry_role_model_never_key_and_stream_answer() {
    let providers = make_providers("gpt-5");
    let (host, dir) = make_host("stream");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    let events = run_complete(&reqs, Role::Chat, json!({ "messages": [] }), "");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::TextDelta(t) if t == "Hi"))
    );
    let Some(StreamEvent::Finished(fin)) = events.last() else {
        panic!("expected Finished");
    };
    assert_eq!(fin.text, "Hi");
    assert_eq!(fin.usage.input_tokens, 3);
    assert_eq!(fin.usage.cache_write_hour_tokens, 1);

    let seen = host
        .request_sync("providers_seen", Value::Null, Duration::from_secs(5))
        .unwrap();
    assert!(
        !serde_json::to_string(&seen)
            .unwrap()
            .contains("sk-user-secret")
    );
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_requests_project_key_reaches_sidecar_only_as_alias() {
    let providers = make_providers("echo-request");
    let (host, dir) = make_host("proj-alias");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    reqs.set_project_keys(Arc::new(|project, pid| {
        (project == "/proj/a" && pid == "oa").then(|| "sk-project-secret".to_owned())
    }));

    let events = run_complete(&reqs, Role::Chat, json!({}), "/proj/a");
    let Some(StreamEvent::Finished(fin)) = events.last() else {
        panic!("expected Finished");
    };
    assert!(fin.text.contains("oa@p1"));
    assert!(!fin.text.contains("sk-project-secret"));

    let target = reqs.relay_targets()(&json!({ "kind": "provider", "id": "oa@p1" })).unwrap();
    assert_eq!(target.key, "sk-project-secret");
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_requests_translation_runs_project_keys_too() {
    let providers = make_providers("gpt-5");
    let (host, dir) = make_host("trans-proj");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    reqs.set_project_keys(Arc::new(|project, pid| {
        (project == "/proj/tr" && pid == "oa").then(|| "sk-tr-key".to_owned())
    }));

    let (tx, rx) = std::sync::mpsc::channel();
    reqs.request_translation(
        json!({
            "language": "French",
            "models": {
                "translator": { "providerId": "oa", "model": "gpt-5" },
                "reviewer": { "providerId": "oa", "model": "gpt-5" },
            },
            "lines": [{ "key": 1, "text": "hello", "start": 0, "end": 1000 }],
        }),
        TranslateSink {
            progress: None,
            done: Box::new(move |res| {
                let _ = tx.send(res);
            }),
        },
        "/proj/tr",
    );
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    assert_eq!(
        result["modelsSeen"]["translator"]["providerId"],
        json!("oa@p1")
    );
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_requests_whose_host_is_gone_still_answer() {
    let (host, dir) = make_host("host-gone");
    let weak = host.weak();
    drop(host);
    let reqs = AiRequests::new(
        make_providers("gpt-5"),
        Arc::new(move || Some(weak.clone())),
    );

    let (tx, rx) = std::sync::mpsc::channel();
    let translated = tx.clone();
    reqs.request_translation(
        json!({ "models": {}, "lines": [] }),
        TranslateSink {
            progress: None,
            done: Box::new(move |res| {
                let _ = translated.send(res.err());
            }),
        },
        "",
    );
    reqs.refresh_models(
        "oa",
        Box::new(move |error| {
            let _ = tx.send(error);
        }),
    );
    for _ in 0..2 {
        let error = rx.recv_timeout(Duration::from_secs(5)).expect("an answer");
        assert_eq!(error.map(|e| e.kind), Some(ErrorKind::Network));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_requests_refresh_catalogue_keeps_user_corrections() {
    let providers = make_providers("old/model");
    {
        let mut guard = providers.lock().unwrap();
        let mut corrected = guard.config().provider("oa").unwrap().clone();
        corrected.capability_overrides.insert(
            "b/model".to_owned(),
            Capabilities {
                tools: false,
                vision: true,
                video: true,
                ..Capabilities::default()
            },
        );
        guard.add(corrected, "sk-user-secret").unwrap();
    }
    let (host, dir) = make_host("refresh");
    let weak = host.weak();
    let reqs = AiRequests::new(Arc::clone(&providers), Arc::new(move || Some(weak.clone())));

    let (tx, rx) = std::sync::mpsc::channel();
    reqs.refresh_models(
        "oa",
        Box::new(move |err| {
            let _ = tx.send(err);
        }),
    );
    assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap().is_none());
    let guard = providers.lock().unwrap();
    let p = guard.config().provider("oa").unwrap();
    assert_eq!(p.models.len(), 1);
    assert_eq!(p.models[0].id, "b/model");
    let caps = capabilities_of(p, "b/model");
    assert!(!caps.tools);
    assert!(caps.vision);
    assert!(caps.video);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_requests_end_conversation_drops_cache() {
    let providers = make_providers("gpt-5");
    let (host, dir) = make_host("end-conv");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    reqs.end_conversation("oa", "cache-123", "");
    let ended = host
        .request_sync("ended_conversations", Value::Null, Duration::from_secs(5))
        .unwrap();
    assert_eq!(ended.as_array().unwrap().len(), 1);
    assert_eq!(ended[0]["providerId"], json!("oa"));
    assert_eq!(ended[0]["cacheKey"], json!("cache-123"));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_requests_probe_provider_lists_models_and_stores_nothing() {
    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let (host, dir) = make_host("probe");
    let weak = host.weak();
    let reqs = AiRequests::new(Arc::clone(&providers), Arc::new(move || Some(weak.clone())));
    let draft = preset_provider(Preset::OpenAI, "draft", "Draft");
    let (tx, rx) = std::sync::mpsc::channel();
    reqs.probe(
        draft,
        "sk-typed-draft".to_owned(),
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    let models = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "b/model");
    assert!(providers.lock().unwrap().config().providers.is_empty());
    assert!(providers.lock().unwrap().keys().0.is_empty());
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
