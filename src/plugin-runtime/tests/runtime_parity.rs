use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hikari_plugin_protocol::manifest::{Manifest, Setting, SettingType, TrustTier, parse_manifest};
use hikari_plugin_protocol::rpc::{PluginApiBridge, PluginLifecycleEvent};
use hikari_plugin_protocol::wire::{HostReply, HostRequest};
use hikari_plugin_runtime::net::{
    HttpRequest, HttpResponse, HttpTransport, MAX_BODY_BYTES, NetError, PluginHttpRelay,
};
use hikari_plugin_runtime::popups::{ActivePopup, PopupController};
use hikari_plugin_runtime::secrets::PluginSecrets;
use hikari_plugin_runtime::supervisor::{
    HostError, HostLaunchConfig, HostProcess, HostProcessFactory, PluginRegistryBridge,
    PluginRunState, PluginSupervisor,
};
use hikari_seams::{
    CredentialStore, EditorCompletionProvider, EditorField, NodePluginProvider,
    NoopCredentialStore, ServiceError,
};
use serde_json::{Map, Value, json};

#[derive(Default)]
struct MemoryCredentialStore {
    inner: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    entries: HashMap<String, String>,
    fail_writes: bool,
    removed: Vec<String>,
}

impl MemoryCredentialStore {
    fn put(&self, account: &str, value: &str) {
        self.inner
            .lock()
            .unwrap()
            .entries
            .insert(account.to_owned(), value.to_owned());
    }

    fn get_raw(&self, account: &str) -> Option<String> {
        self.inner.lock().unwrap().entries.get(account).cloned()
    }

    fn set_fail_writes(&self, fail: bool) {
        self.inner.lock().unwrap().fail_writes = fail;
    }

    fn removed_list(&self) -> Vec<String> {
        self.inner.lock().unwrap().removed.clone()
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn read(&self, _service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        Ok(self.inner.lock().unwrap().entries.get(account).cloned())
    }

    fn write(&self, _service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.fail_writes {
            return Err(ServiceError::new("keychain write refused"));
        }
        guard.entries.insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn remove(&self, _service: &str, account: &str) -> Result<bool, ServiceError> {
        let mut guard = self.inner.lock().unwrap();
        guard.removed.push(account.to_owned());
        Ok(guard.entries.remove(account).is_some())
    }
}

fn secret_manifest() -> Manifest {
    Manifest {
        id: "com.example.kf".to_owned(),
        settings: vec![
            Setting {
                id: "token".to_owned(),
                title: "Token".to_owned(),
                setting_type: SettingType::Secret,
                definition: json!({"type": "secret"}),
            },
            Setting {
                id: "size".to_owned(),
                title: "Size".to_owned(),
                setting_type: SettingType::Integer,
                definition: json!({"type": "integer"}),
            },
            Setting {
                id: "key".to_owned(),
                title: "Key".to_owned(),
                setting_type: SettingType::Secret,
                definition: json!({"type": "secret"}),
            },
        ],
        ..Default::default()
    }
}

// parity: PluginSecretsTests::theKeychainNameHoldsThePluginAndTheSetting
#[test]
fn the_keychain_name_holds_the_plugin_and_the_setting() {
    assert_eq!(
        PluginSecrets::keychain_name("com.example.kf", "token"),
        "plugin/com.example.kf/token"
    );
}

// parity: PluginSecretsTests::loadingReadsEachSecretOnceAndFillsTheValues
#[test]
fn loading_reads_each_secret_once_and_fills_the_values() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "s3cret");
    let mut secrets = PluginSecrets::new(store);
    let m = secret_manifest();
    secrets.load(&m);
    assert_eq!(secrets.take_changes().len(), 1);
    secrets.load(&m);
    assert!(secrets.take_changes().is_empty());

    let mut base = Map::new();
    base.insert("size".to_owned(), json!(3));
    let filled = secrets.fill(&m, base);
    assert_eq!(filled["size"], json!(3));
    assert_eq!(filled["token"], json!("s3cret"));
    assert_eq!(filled["key"], Value::Null);
    assert_eq!(secrets.text("com.example.kf", "token"), Some("s3cret"));
    assert_eq!(secrets.text("com.example.kf", "key"), None);
}

// parity: PluginSecretsTests::settingTextKeepsItAndNullRemovesIt
#[test]
fn setting_text_keeps_it_and_null_removes_it() {
    let store = Arc::new(MemoryCredentialStore::default());
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    secrets.set("com.example.kf", "key", &json!("abc")).unwrap();
    assert_eq!(
        store.get_raw("plugin/com.example.kf/key").as_deref(),
        Some("abc")
    );
    assert_eq!(secrets.text("com.example.kf", "key"), Some("abc"));

    secrets.set("com.example.kf", "key", &Value::Null).unwrap();
    assert_eq!(store.get_raw("plugin/com.example.kf/key"), None);
    assert_eq!(secrets.text("com.example.kf", "key"), None);

    secrets.set("com.example.kf", "key", &json!("")).unwrap();
    assert!(secrets.take_write_failures().is_empty());

    assert!(secrets.set("com.example.kf", "key", &json!(3)).is_err());
    assert_eq!(store.get_raw("plugin/com.example.kf/key"), None);
}

// parity: PluginSecretsTests::aRefusedWriteBringsTheOldValueBack
#[test]
fn a_refused_write_brings_the_old_value_back() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "old");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    secrets.load(&secret_manifest());
    store.set_fail_writes(true);
    assert!(
        secrets
            .set("com.example.kf", "token", &json!("new"))
            .is_err()
    );
    assert_eq!(secrets.text("com.example.kf", "token"), Some("old"));
    assert_eq!(secrets.take_write_failures().len(), 1);
}

// parity: PluginSecretsTests::withoutAKeychainSettingIsRefused
#[test]
fn without_a_keychain_setting_is_refused() {
    let mut secrets = PluginSecrets::new(Arc::new(NoopCredentialStore));
    assert!(!secrets.has_keychain());
    assert!(
        secrets
            .set("com.example.kf", "token", &json!("abc"))
            .is_err()
    );
}

// parity: PluginSecretsTests::forgettingRemovesEverySecretOfThePlugin
#[test]
fn forgetting_removes_every_secret_of_the_plugin() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "a");
    store.put("plugin/com.example.kf/key", "b");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let m = secret_manifest();
    secrets.load(&m);
    secrets.forget(&m);
    assert_eq!(secrets.text("com.example.kf", "token"), None);
    assert_eq!(secrets.text("com.example.kf", "key"), None);
    let removed = store.removed_list();
    assert!(removed.contains(&"plugin/com.example.kf/token".to_owned()));
    assert!(removed.contains(&"plugin/com.example.kf/key".to_owned()));
}

// parity: PluginPopupsTests::anAskedPickAnswersThePickedIdsAndCloses
#[test]
fn an_asked_pick_answers_the_picked_ids_and_closes() {
    let mut ctrl = PopupController::new();
    let id = ctrl
        .open_quick_pick(
            "tidy",
            &json!({"items": [{"id": "a", "label": "Alpha"}, {"id": "b", "label": "Beta"}]}),
            false,
            true,
        )
        .unwrap();
    assert_eq!(id, "q1");
    ctrl.accept_quick_pick(vec!["a".to_owned(), "missing".to_owned()]);
    assert!(ctrl.shown().is_none());
    let answers = ctrl.take_answers();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].result["items"], json!(["a"]));
}

// parity: PluginPopupsTests::anAskedPickAnswersBackAButtonOrACancel
#[test]
fn an_asked_pick_answers_back_a_button_or_a_cancel() {
    let mut ctrl = PopupController::new();
    ctrl.open_quick_pick("tidy", &json!({"items": [], "back": true}), false, true)
        .unwrap();
    ctrl.trigger_back();
    assert_eq!(ctrl.take_answers()[0].result["back"], json!(true));

    ctrl.open_quick_pick(
        "tidy",
        &json!({"items": [{"id": "a", "label": "A"}]}),
        false,
        true,
    )
    .unwrap();
    ctrl.trigger_button("edit", Some("a"));
    let btn_ans = ctrl.take_answers();
    assert_eq!(btn_ans[0].result["button"], json!("edit"));
    assert_eq!(btn_ans[0].result["item"], json!("a"));

    ctrl.open_quick_pick("tidy", &json!({"items": []}), false, true)
        .unwrap();
    ctrl.dismiss_shown();
    assert_eq!(ctrl.take_answers()[0].result["cancelled"], json!(true));
}

// parity: PluginPopupsTests::badSpecsAreInvalidParams
#[test]
fn bad_specs_are_invalid_params() {
    let mut ctrl = PopupController::new();
    assert_eq!(
        ctrl.open_quick_pick("tidy", &json!({}), false, true)
            .unwrap_err()
            .code(),
        "invalid_params"
    );
    assert_eq!(
        ctrl.open_quick_pick("tidy", &json!({"items": [{"label": "NoId"}]}), false, true)
            .unwrap_err()
            .code(),
        "invalid_params"
    );
    assert_eq!(
        ctrl.open_input_box(
            "tidy",
            &json!({"validation": {"pattern": "[unclosed"}}),
            false,
            true
        )
        .unwrap_err()
        .code(),
        "invalid_params"
    );
    assert_eq!(
        ctrl.open_input_box(
            "tidy",
            &json!({"selection": {"from": 4, "to": 2}}),
            false,
            true
        )
        .unwrap_err()
        .code(),
        "invalid_params"
    );
}

// parity: PluginPopupsTests::onlyAPluginAnsweringTheUserMayOpenOne
#[test]
fn only_a_plugin_answering_the_user_may_open_one() {
    let mut ctrl = PopupController::new();
    assert_eq!(
        ctrl.open_quick_pick("tidy", &json!({"items": []}), false, false)
            .unwrap_err()
            .code(),
        "refused"
    );
    assert_eq!(
        ctrl.open_input_box("tidy", &json!({}), true, false)
            .unwrap_err()
            .code(),
        "refused"
    );
}

// parity: PluginPopupsTests::aLivePickSendsEventsAndChangesUntilClosed
#[test]
fn a_live_pick_sends_events_and_changes_until_closed() {
    let mut ctrl = PopupController::new();
    let id = ctrl
        .open_quick_pick(
            "tidy",
            &json!({"items": [{"id": "a", "label": "Alpha"}]}),
            true,
            true,
        )
        .unwrap();
    assert_eq!(id, "q1");
    ctrl.edit_value("gl");
    ctrl.set_active_item("a");
    ctrl.accept_quick_pick(vec!["a".to_owned()]);
    ctrl.trigger_button("edit", Some("a"));
    ctrl.trigger_back();

    let events = ctrl.take_delivered();
    assert_eq!(events.len(), 5);
    assert_eq!(events[0].data["kind"], "value");
    assert_eq!(events[0].coalesce_key, "quick_pick:q1:value");
    assert_eq!(events[1].data["item"], "a");
    assert_eq!(events[2].data["items"], json!(["a"]));
    assert_eq!(events[3].data["button"], "edit");
    assert_eq!(events[4].data["kind"], "back");

    assert_eq!(
        ctrl.close_quick_pick("other", "q1").unwrap_err().code(),
        "not_found"
    );
    assert_eq!(ctrl.close_quick_pick("tidy", "q1").unwrap()["pick"], "q1");
    assert!(ctrl.shown().is_none());
    assert_eq!(ctrl.take_delivered().last().unwrap().data["kind"], "hide");
    assert_eq!(
        ctrl.update_quick_pick("tidy", "q1", &json!({"busy": true}))
            .unwrap_err()
            .code(),
        "not_found"
    );
}

// parity: PluginPopupsTests::anInputBoxBlocksEnterOnAnErrorAndWaitsWhileBusy
#[test]
fn an_input_box_blocks_enter_on_an_error_and_waits_while_busy() {
    let mut ctrl = PopupController::new();
    ctrl.open_input_box(
        "tidy",
        &json!({"value": "ab", "password": true, "validation": {"pattern": "[a-z]+", "message": "Letters, 3 or more", "min_length": 3}}),
        false,
        true,
    )
    .unwrap();
    if let Some(ActivePopup::InputBox(b)) = ctrl.shown() {
        assert!(b.password);
        assert_eq!(b.selection_from, -1);
        assert_eq!(b.severity(), "error");
        assert_eq!(b.message(), "Letters, 3 or more");
    } else {
        panic!("expected input box");
    }
    ctrl.accept_input_box();
    assert!(ctrl.take_answers().is_empty());

    ctrl.edit_value("ab1");
    ctrl.accept_input_box();
    assert!(ctrl.take_answers().is_empty());

    ctrl.edit_value("abc");
    ctrl.accept_input_box();
    assert_eq!(ctrl.take_answers()[0].result["value"], "abc");

    let id = ctrl
        .open_input_box(
            "tidy",
            &json!({"value": "Bo", "selection": {"from": 0, "to": 1}}),
            true,
            true,
        )
        .unwrap();
    assert_eq!(id, "b2");
    ctrl.update_input_box(
        "tidy",
        "b2",
        &json!({"message": {"severity": "error", "text": "Taken"}, "busy": true}),
    )
    .unwrap();
    ctrl.accept_input_box();
    assert!(ctrl.take_delivered().is_empty());

    ctrl.update_input_box("tidy", "b2", &json!({"message": null}))
        .unwrap();
    ctrl.accept_input_box();
    assert!(ctrl.take_delivered().is_empty());

    ctrl.update_input_box("tidy", "b2", &json!({"busy": false}))
        .unwrap();
    let delivered = ctrl.take_delivered();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].event, "input_box:b2");
    assert_eq!(delivered[0].data["kind"], "accept");
    assert_eq!(delivered[0].data["value"], "Bo");
}

// parity: PluginPopupsTests::oneShowsAtATimeAndAStoppedPluginsCloses
#[test]
fn one_shows_at_a_time_and_a_stopped_plugins_closes() {
    let mut ctrl = PopupController::new();
    ctrl.open_quick_pick("left", &json!({"items": []}), false, true)
        .unwrap();
    ctrl.open_quick_pick("right", &json!({}), true, true)
        .unwrap();
    assert_eq!(ctrl.take_answers()[0].result["cancelled"], json!(true));
    assert_eq!(ctrl.shown().unwrap().plugin_id(), "right");

    ctrl.open_input_box("left", &json!({}), true, true).unwrap();
    let events = ctrl.take_delivered();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].plugin_id, "right");
    assert_eq!(events[0].data["kind"], "hide");

    ctrl.close_of("right");
    assert!(ctrl.shown().is_some());
    ctrl.close_of("left");
    assert!(ctrl.shown().is_none());
    assert!(ctrl.take_delivered().is_empty());

    ctrl.open_input_box("left", &json!({}), false, true)
        .unwrap();
    ctrl.close_of("left");
    assert_eq!(ctrl.take_answers()[0].result["cancelled"], json!(true));

    ctrl.open_quick_pick("left", &json!({}), true, true)
        .unwrap();
    ctrl.dismiss_shown();
    assert_eq!(ctrl.take_delivered().last().unwrap().data["kind"], "hide");
}

struct MockTransport {
    responses: Mutex<VecDeque<Result<HttpResponse, NetError>>>,
    seen: Mutex<Vec<HttpRequest>>,
}

impl MockTransport {
    fn new(resps: Vec<Result<HttpResponse, NetError>>) -> Self {
        Self {
            responses: Mutex::new(resps.into()),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn seen(&self) -> Vec<HttpRequest> {
        self.seen.lock().unwrap().clone()
    }
}

impl HttpTransport for MockTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
        self.seen.lock().unwrap().push(request.clone());
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("queued mock response")
    }
}

fn hosts() -> Vec<String> {
    vec!["api.example.com".to_owned(), "cdn.example.com".to_owned()]
}

fn ok_resp(status: u16, url: &str, body: &[u8]) -> Result<HttpResponse, NetError> {
    Ok(HttpResponse {
        status,
        url: url.to_owned(),
        headers: BTreeMap::new(),
        body: body.to_vec(),
    })
}

// parity: PluginNetworkTests::requestsTheManifestDoesNotAllowNeverLeave
#[test]
fn requests_the_manifest_does_not_allow_never_leave() {
    let mock = Arc::new(MockTransport::new(vec![]));
    let relay = PluginHttpRelay::new(Arc::clone(&mock) as Arc<dyn HttpTransport>);

    assert_eq!(
        relay
            .fetch_api("p", &hosts(), &json!({"url": "https://evil.example.org/x"}))
            .unwrap_err()
            .code_label(),
        "not_granted"
    );
    assert_eq!(
        relay
            .fetch_api("p", &hosts(), &json!({"url": "http://api.example.com/x"}))
            .unwrap_err()
            .code_label(),
        "refused not_https"
    );
    assert_eq!(
        relay
            .fetch_api("p", &hosts(), &json!({"url": "https://127.0.0.1/x"}))
            .unwrap_err()
            .code_label(),
        "refused blocked_host"
    );
    assert!(mock.seen().is_empty());
}

// parity: PluginNetworkTests::aDeclaredHostIsFetchedByHikariSub
#[test]
fn a_declared_host_is_fetched_by_hikari_sub() {
    let mock = Arc::new(MockTransport::new(vec![ok_resp(
        200,
        "https://api.example.com/v1?q=1",
        b"hello",
    )]));
    let relay = PluginHttpRelay::new(Arc::clone(&mock) as Arc<dyn HttpTransport>);
    let answer = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/v1?q=1", "headers": {"X-Test": "1"}}),
        )
        .expect("fetches");
    assert_eq!(answer["status"], 200);
    assert_eq!(answer["body"], "hello");
    assert_eq!(answer["url"], "https://api.example.com/v1?q=1");
    assert_eq!(
        mock.seen()[0].headers.get("X-Test").map(String::as_str),
        Some("1")
    );
}

// parity: PluginNetworkTests::anErrorStatusIsAnAnswerNotARefusal
#[test]
fn an_error_status_is_an_answer_not_a_refusal() {
    let mock = Arc::new(MockTransport::new(vec![ok_resp(
        404,
        "https://cdn.example.com/missing",
        b"nope",
    )]));
    let relay = PluginHttpRelay::new(mock);
    let answer = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://cdn.example.com/missing"}),
        )
        .expect("404 is answer");
    assert_eq!(answer["status"], 404);
    assert_eq!(answer["body"], "nope");
}

// parity: PluginNetworkTests::base64CarriesBytesBothWays
#[test]
fn base64_carries_bytes_both_ways() {
    let mock = Arc::new(MockTransport::new(vec![
        ok_resp(200, "https://api.example.com/up", b"\x89PNG"),
        ok_resp(200, "https://api.example.com/logo", b"\x89PNG"),
    ]));
    let relay = PluginHttpRelay::new(Arc::clone(&mock) as Arc<dyn HttpTransport>);
    let answer = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/up", "method": "PUT", "encoding": "base64", "body": "AP8="}),
        )
        .unwrap();
    assert_eq!(mock.seen()[0].body, vec![0x00, 0xFF]);
    assert_eq!(answer["body"], "iVBORw==");

    let non_utf8 = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/logo"}),
        )
        .unwrap_err();
    assert_eq!(non_utf8.code_label(), "refused not_text");

    let bad_b64 = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/up", "method": "PUT", "encoding": "base64", "body": "not base64!"}),
        )
        .unwrap_err();
    assert_eq!(bad_b64.code_label(), "invalid_params");
}

// parity: PluginNetworkTests::aRedirectMustStayOnDeclaredHosts
#[test]
fn a_redirect_must_stay_on_declared_hosts() {
    let redir = |loc: &str| {
        let mut headers = BTreeMap::new();
        headers.insert("location".to_owned(), loc.to_owned());
        Ok(HttpResponse {
            status: 302,
            url: "https://api.example.com/go".to_owned(),
            headers,
            body: Vec::new(),
        })
    };
    let mock = Arc::new(MockTransport::new(vec![
        redir("https://cdn.example.com/file"),
        redir("http://cdn.example.com/file"),
        redir("https://tracker.example.org/"),
    ]));
    let relay = PluginHttpRelay::new(mock);

    let downgrade = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/go"}),
        )
        .unwrap_err();
    assert_eq!(downgrade.code_label(), "refused not_https");

    let off_host = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/go"}),
        )
        .unwrap_err();
    assert_eq!(off_host.code_label(), "not_granted");
}

// parity: PluginNetworkTests::aResponseOverTheLimitIsRefused
#[test]
fn a_response_over_the_limit_is_refused() {
    let mock = Arc::new(MockTransport::new(vec![ok_resp(
        200,
        "https://cdn.example.com/huge",
        &vec![b'a'; MAX_BODY_BYTES + 1],
    )]));
    let relay = PluginHttpRelay::new(mock);
    let err = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://cdn.example.com/huge"}),
        )
        .unwrap_err();
    assert_eq!(err.code_label(), "refused too_large");
}

// parity: PluginNetworkTests::failuresAndTimeoutsAreRefusals
#[test]
fn failures_and_timeouts_are_refusals() {
    let mock = Arc::new(MockTransport::new(vec![
        Err(NetError::refused("failed", "the host was not found")),
        Err(NetError::refused("timeout", "the request timed out")),
    ]));
    let relay = PluginHttpRelay::new(mock);
    let lost = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/"}),
        )
        .unwrap_err();
    assert_eq!(lost.code_label(), "refused failed");
    let slow = relay
        .fetch_api(
            "com.example.net",
            &hosts(),
            &json!({"url": "https://api.example.com/"}),
        )
        .unwrap_err();
    assert_eq!(slow.code_label(), "refused timeout");
}

// parity: PluginNetworkTests::cancellingDropsAPluginsRequestsWithoutAnswering
#[test]
fn cancelling_drops_a_plugins_requests_without_answering() {
    let mock = Arc::new(MockTransport::new(vec![ok_resp(
        200,
        "https://api.example.com/",
        b"ok",
    )]));
    let relay = PluginHttpRelay::new(mock);
    let mine = relay.register_token("com.example.net");
    let other = relay.register_token("com.example.other");
    relay.cancel("com.example.net");

    let req = HttpRequest {
        url: "https://api.example.com/".to_owned(),
        method: "GET".to_owned(),
        headers: BTreeMap::new(),
        body: Vec::new(),
        encoding: Default::default(),
        max_response_bytes: MAX_BODY_BYTES,
        timeout_ms: 1000,
    };
    assert_eq!(
        relay.fetch_with_token(&hosts(), req.clone(), Some(&mine)),
        Err(NetError::Cancelled)
    );
    assert_eq!(
        relay
            .fetch_with_token(&hosts(), req, Some(&other))
            .unwrap()
            .body,
        b"ok"
    );
}

struct FakeHost {
    mode: FakeMode,
    killed: Arc<Mutex<bool>>,
    cancelled: Arc<Mutex<bool>>,
}

#[derive(Clone, Copy)]
enum FakeMode {
    Echo,
    Crash,
    HangThenKill,
}

impl HostProcess for FakeHost {
    fn send_request(&mut self, _request_id: u64, _req: &HostRequest) -> Result<(), HostError> {
        Ok(())
    }

    fn send_cancel(&mut self, _request_id: u64) -> Result<(), HostError> {
        *self.cancelled.lock().unwrap() = true;
        Ok(())
    }

    fn recv_reply(&mut self, _timeout: Duration) -> Result<HostReply, HostError> {
        match self.mode {
            FakeMode::Echo => Ok(HostReply::ok(json!({"ran": true}))),
            FakeMode::Crash => Err(HostError::Crashed("boom".to_owned())),
            FakeMode::HangThenKill => Err(HostError::TimedOut),
        }
    }

    fn kill(&mut self) {
        *self.killed.lock().unwrap() = true;
    }

    fn is_alive(&mut self) -> bool {
        !*self.killed.lock().unwrap()
    }
}

type FakeHostSpec = (FakeMode, Arc<Mutex<bool>>, Arc<Mutex<bool>>);

struct FakeFactory {
    modes: Mutex<HashMap<String, FakeHostSpec>>,
}

impl HostProcessFactory for FakeFactory {
    fn spawn(&self, config: &HostLaunchConfig) -> Result<Box<dyn HostProcess>, HostError> {
        let guard = self.modes.lock().unwrap();
        let (mode, killed, cancelled) = guard
            .get(&config.plugin_id)
            .cloned()
            .unwrap_or_else(|| (FakeMode::Echo, Arc::default(), Arc::default()));
        Ok(Box::new(FakeHost {
            mode,
            killed,
            cancelled,
        }))
    }
}

fn launch_cfg(id: &str) -> HostLaunchConfig {
    HostLaunchConfig {
        host_binary: PathBuf::from("hikari-plugin-host"),
        plugin_id: id.to_owned(),
        plugin_root: PathBuf::from("/tmp/p"),
        wasm_path: PathBuf::from("/tmp/p/main.wasm"),
        cache_dir: PathBuf::from("/tmp/cache"),
        data_dir: PathBuf::from("/tmp/data"),
        cancel_grace: Duration::from_millis(10),
    }
}

#[test]
fn supervisor_lazy_start_crash_isolation_and_cancel_escalation() {
    let killed_hang = Arc::new(Mutex::new(false));
    let cancelled_hang = Arc::new(Mutex::new(false));
    let mut map = HashMap::new();
    map.insert(
        "com.example.ok".to_owned(),
        (FakeMode::Echo, Arc::default(), Arc::default()),
    );
    map.insert(
        "com.example.crash".to_owned(),
        (FakeMode::Crash, Arc::default(), Arc::default()),
    );
    map.insert(
        "com.example.hang".to_owned(),
        (
            FakeMode::HangThenKill,
            Arc::clone(&killed_hang),
            Arc::clone(&cancelled_hang),
        ),
    );
    let factory = Arc::new(FakeFactory {
        modes: Mutex::new(map),
    });
    let mut sup = PluginSupervisor::new(factory);
    for id in ["com.example.ok", "com.example.crash", "com.example.hang"] {
        sup.register(
            Manifest {
                id: id.to_owned(),
                ..Default::default()
            },
            launch_cfg(id),
        );
    }

    assert_eq!(
        sup.state("com.example.ok"),
        Some(PluginRunState::LazyPending)
    );
    assert_eq!(
        sup.ensure_started("com.example.ok"),
        Err(HostError::NotStarted)
    );

    sup.mark_first_frame_rendered();
    let res = sup
        .invoke_command("com.example.ok", "go", json!({}), Duration::from_secs(1))
        .expect("ok plugin runs");
    assert_eq!(res["ran"], json!(true));
    assert_eq!(sup.state("com.example.ok"), Some(PluginRunState::Running));

    assert!(
        sup.invoke_command("com.example.crash", "go", json!({}), Duration::from_secs(1))
            .is_err()
    );
    assert_eq!(sup.state("com.example.ok"), Some(PluginRunState::Running));

    assert_eq!(
        sup.invoke_command(
            "com.example.hang",
            "go",
            json!({}),
            Duration::from_millis(10)
        ),
        Err(HostError::TimedOut)
    );
    assert!(*cancelled_hang.lock().unwrap());
    assert!(*killed_hang.lock().unwrap());
    let events = sup.take_lifecycle_events();
    assert!(
        events
            .iter()
            .any(|(id, ev)| id == "com.example.ok" && *ev == PluginLifecycleEvent::Ready)
    );
}

#[test]
fn registry_bridge_implements_node_completion_and_rpc_seams() {
    let manifest_json = r#"{"id": "com.example.bridge", "name": "Bridge", "version": "1.0.0", "api": 1, "tier": "unrestricted", "main": "lua/main.lua", "authors": ["Ana"], "contributes": {"nodes": [{"id": "glow", "title": "Glow", "summary": "Adds glow", "file": "nodes/glow.lua", "inputs": [{"name": "in", "type": "Tags"}], "outputs": [{"name": "out", "type": "Tags"}]}], "snippets": [{"id": "s1", "title": "Fade", "prefix": "\\fa", "insert": "\\fad(100,100)", "description": "Quick fade"}]}}"#;
    let m = parse_manifest(manifest_json, 1).expect("parses");
    assert_eq!(m.tier, TrustTier::Unrestricted);
    let bridge = PluginRegistryBridge::new();
    let g0 = bridge.generation();
    bridge.upsert_manifest(m, PathBuf::from("/nonexistent"));
    assert!(bridge.generation() > g0);

    let nodes = bridge.list_nodes();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, "com.example.bridge:glow");
    assert_eq!(nodes[0].inputs, vec!["in"]);
    assert!(nodes[0].trusted);

    let comps = bridge.completions(EditorField::Text, "hello \\fa", 9, Some('\\'));
    assert_eq!(comps.len(), 1);
    assert_eq!(comps[0].insert_text, "\\fad(100,100)");

    assert!(
        bridge
            .dispatch_rpc("com.example.bridge", "lines.list", json!({}))
            .is_ok()
    );
    assert_eq!(
        bridge
            .dispatch_rpc("com.example.bridge", "vcs.refs", json!({}))
            .unwrap_err()
            .kind,
        "permission_denied"
    );
    bridge.notify_panel_ready("com.example.bridge", "main");
    bridge.notify_panel_closed("com.example.bridge", "main");
    assert_eq!(bridge.take_panel_events().len(), 2);
}
