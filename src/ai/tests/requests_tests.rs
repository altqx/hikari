#![forbid(unsafe_code)]

use hikari_ai::ApiCaller;
use hikari_ai::http_relay::{HttpRelay, with_search_targets};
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

// parity: AiRequestsTest.WithoutAProviderNothingIsSentAndNoSidecarStarts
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

// parity: AiRequestsTest.WithAiOffOrNoSidecarInstalledTheRequestFails
#[test]
fn ai_requests_without_sidecar_installed_fails() {
    let providers = make_providers("gpt-5");
    let reqs = AiRequests::new(providers, Arc::new(|| None));
    let events = run_complete(&reqs, Role::Chat, json!({}), "");
    assert!(matches!(
        events.last(),
        Some(StreamEvent::Failed(e)) if e.kind == ErrorKind::Network
    ));
}

// parity: AiRequestsTest.TheRelayReachesAProviderWithItsKeychainKey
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

// parity: AiRequestsTest.RequestsCarryTheRolesModelButNeverAKeyAndStreamTheAnswer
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

// parity: AiRequestsTest.AProjectKeyReachesTheSidecarOnlyAsAnAliasAndNeverAsAKey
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

// parity: AiRequestsTest.AProviderWithoutAProjectKeyResolvesAsBefore
#[test]
fn ai_requests_provider_without_project_key_resolves_normally() {
    let providers = make_providers("echo-request");
    let (host, dir) = make_host("no-proj-key");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    reqs.set_project_keys(Arc::new(|_, _| None));

    let events = run_complete(&reqs, Role::Chat, json!({}), "/proj/b");
    let Some(StreamEvent::Finished(fin)) = events.last() else {
        panic!("expected Finished");
    };
    let parsed: Value = serde_json::from_str(&fin.text).unwrap();
    assert_eq!(parsed["providerId"], json!("oa"));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.ATranslationRunsTheProjectsKeysToo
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
            "models": { "translator": { "providerId": "oa", "modelId": "gpt-5" } },
            "lines": [{ "key": 1, "text": "hello" }],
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

// parity: AiRequestsTest.AProviderFailureKeepsItsKindStatusAndMessage
#[test]
fn ai_requests_provider_failure_keeps_kind_status_message() {
    let providers = make_providers("fail-401");
    let (host, dir) = make_host("fail401");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    let events = run_complete(&reqs, Role::Chat, json!({}), "");
    let Some(StreamEvent::Failed(err)) = events.last() else {
        panic!("expected Failed");
    };
    assert_eq!(err.kind, ErrorKind::Unauthorized);
    assert_eq!(err.http_status, 401);
    assert_eq!(err.detail, "bad key");
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.CancelAfterSendingCancelsTheSidecarRequest
#[test]
fn ai_requests_cancel_after_sending_cancels_sidecar() {
    let providers = make_providers("hang");
    let (host, dir) = make_host("cancel-req");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    let (tx, rx) = std::sync::mpsc::channel();
    let id = reqs.complete(
        Role::Chat,
        json!({}),
        Arc::new(move |ev| {
            if matches!(ev, StreamEvent::Failed(_) | StreamEvent::Finished(_)) {
                let _ = tx.send(ev);
            }
        }),
        "",
    );
    thread::sleep(Duration::from_millis(50));
    reqs.cancel(id);
    let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(ev, StreamEvent::Failed(e) if e.kind == ErrorKind::Cancelled));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.RefreshingTheCatalogueKeepsTheUsersCorrections
#[test]
fn ai_requests_refresh_catalogue_keeps_user_corrections() {
    let providers = make_providers("old/model");
    providers.lock().unwrap().set_capabilities(
        "oa",
        "b/model",
        Capabilities {
            tools: false,
            vision: true,
            video: true,
        },
    );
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

// parity: AiRequestsTest.EndingAConversationAsksTheSidecarToDropItsCache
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

// parity: AiRequestsTest.TestingAProviderBeforeItIsAddedListsItsModelsAndStoresNothing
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

// parity: AiRequestsTest.WithCachingOffRequestsAskTheSidecarForNoCache
#[test]
fn ai_requests_caching_off_sends_caching_false() {
    let providers = make_providers("echo-request");
    let (host, dir) = make_host("nocache");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    reqs.set_caching(false);
    let events = run_complete(&reqs, Role::Chat, json!({}), "");
    let Some(StreamEvent::Finished(fin)) = events.last() else {
        panic!("expected Finished");
    };
    let parsed: Value = serde_json::from_str(&fin.text).unwrap();
    assert_eq!(parsed["request"]["caching"], json!(false));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.WebSearchReachesTheSidecarOnlyWhileTheSwitchIsOn
#[test]
fn ai_requests_web_search_reaches_sidecar_only_when_on() {
    let providers = make_providers("echo-request");
    let (host, dir) = make_host("websearch");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));

    let ev_off = run_complete(&reqs, Role::Chat, json!({ "webSearch": true }), "");
    let Some(StreamEvent::Finished(fin_off)) = ev_off.last() else {
        panic!("expected Finished");
    };
    let parsed_off: Value = serde_json::from_str(&fin_off.text).unwrap();
    assert!(parsed_off["request"].get("webSearch").is_none());

    reqs.set_web_search(true, Some(SearchService::Brave));
    let ev_on = run_complete(&reqs, Role::Chat, json!({ "webSearch": true }), "");
    let Some(StreamEvent::Finished(fin_on)) = ev_on.last() else {
        panic!("expected Finished");
    };
    let parsed_on: Value = serde_json::from_str(&fin_on.text).unwrap();
    assert_eq!(parsed_on["request"]["webSearch"], json!(true));
    let seen = host
        .request_sync("providers_seen", Value::Null, Duration::from_secs(5))
        .unwrap();
    assert_eq!(seen["searchService"], json!("brave"));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.CitationsAndSearchSuggestionsComeBackWithTheAnswer
#[test]
fn ai_requests_citations_and_search_suggestions_returned() {
    let providers = make_providers("cited-web");
    let (host, dir) = make_host("cited");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    let events = run_complete(&reqs, Role::Chat, json!({}), "");
    let Some(StreamEvent::Finished(fin)) = events.last() else {
        panic!("expected Finished");
    };
    assert_eq!(fin.citations.len(), 1);
    assert_eq!(fin.citations[0].url, "https://example.com/1");
    assert_eq!(fin.citations[0].span, Some(CitedSpan { start: 0, end: 6 }));
    assert_eq!(fin.search_suggestions, "<div class=\"chip\">next</div>");
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.ACitationSpanLandsOnItsCharactersInThaiAndEmojiTextOrIsDropped
#[test]
fn ai_requests_citation_span_thai_and_emoji_or_dropped() {
    let providers = make_providers("cited-thai-emoji");
    let (host, dir) = make_host("thai-emoji");
    let weak = host.weak();
    let reqs = AiRequests::new(providers, Arc::new(move || Some(weak.clone())));
    let events = run_complete(&reqs, Role::Chat, json!({}), "");
    let Some(StreamEvent::Finished(fin)) = events.last() else {
        panic!("expected Finished");
    };
    assert_eq!(fin.citations.len(), 6);
    assert_eq!(fin.citations[0].span, Some(CitedSpan { start: 8, end: 16 }));
    assert_eq!(
        fin.citations[1].span,
        Some(CitedSpan { start: 25, end: 29 })
    );
    assert_eq!(fin.citations[2].span, None); // out of bounds
    assert_eq!(fin.citations[3].span, None); // splits 🎤 surrogate pair
    assert_eq!(fin.citations[4].span, None); // inverted start > end
    assert_eq!(fin.citations[5].span, None); // missing span
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.TestingASearchServiceReachesItOnlyWhileTheTestRunsWithTheTypedKey
#[test]
fn ai_requests_test_search_reaches_service_only_during_test_with_typed_key() {
    let providers = make_providers("gpt-5");
    let (host, dir) = make_host("test-search");
    let weak = host.weak();
    let reqs = Arc::new(AiRequests::new(
        providers,
        Arc::new(move || Some(weak.clone())),
    ));
    let search_keys = Arc::new(Mutex::new(SearchKeys::new(MemKeys::default())));
    let reqs_for_access = Arc::clone(&reqs);
    let targets = with_search_targets(
        reqs.relay_targets(),
        search_keys,
        Arc::new(move |svc| reqs_for_access.search_access(svc)),
    );

    assert!(reqs.search_access(SearchService::Brave).is_none());
    assert!(targets(&json!({ "kind": "search", "id": "brave" })).is_err());

    let (tx, rx) = std::sync::mpsc::channel();
    reqs.test_search(
        SearchService::Brave,
        Some("typed-brave-key".to_owned()),
        Box::new(move |err| {
            let _ = tx.send(err);
        }),
    );
    assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap().is_none());
    assert!(reqs.search_access(SearchService::Brave).is_none());

    let (tx2, rx2) = std::sync::mpsc::channel();
    reqs.test_search(
        SearchService::Exa,
        Some("bad".to_owned()),
        Box::new(move |err| {
            let _ = tx2.send(err);
        }),
    );
    let exa_err = rx2.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    assert_eq!(exa_err.kind, ErrorKind::Unauthorized);
    assert_eq!(exa_err.http_status, 401);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AiRequestsTest.TestingASearchServiceWithoutTheAiComponentFails
#[test]
fn ai_requests_test_search_without_sidecar_fails() {
    let providers = make_providers("gpt-5");
    let reqs = AiRequests::new(providers, Arc::new(|| None));
    let (tx, rx) = std::sync::mpsc::channel();
    reqs.test_search(
        SearchService::Brave,
        Some("k".to_owned()),
        Box::new(move |err| {
            let _ = tx.send(err);
        }),
    );
    let err = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    assert_eq!(err.kind, ErrorKind::Network);
}
