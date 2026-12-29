#![forbid(unsafe_code)]

use flate2::Compression;
use flate2::write::GzEncoder;
use hikari_ai::features::{
    AiFeaturePorts, AiFeatures, AiMcp, AiMcpServers, AiSettingsStore, DynKeyStore, McpServerForm,
};
use hikari_ai::mcp_clients::{McpSecrets, mcp_secret_entry};
use hikari_ai::model_picker::ModelPickerRequest;
use hikari_ai::providers::{
    Capabilities, Config, ConfigStore, KeyError, KeyStore, Model, Preset, Role, SearchService,
    preset_provider,
};
use hikari_ai::settings_controller::{AiSettingsController, ProviderForm};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::signin::{AiSignIn, HttpResponse, SignInClock, SignInEndpoints, SignInHttp};
use hikari_ai::updater::{
    AiSidecarUpdater, CHANNEL_MANIFEST, CHANNEL_SIGNATURE, ChannelTransport, ChannelVerifier,
    FetchOutcome, SidecarCompat, SidecarDownloadError, SidecarInstall, bundle_asset_name,
    runtime_asset_name, sha256_hex, sidecar_platform,
};
use hikari_ai::{AiApiHost, ApiCaller, ApiError};
use hikari_settings::{MemoryStorage, ids as setting_ids};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use url::Url;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "hikari-ai-settings-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).expect("temp dir");
    p
}

fn new_settings() -> Arc<Mutex<AiSettingsStore>> {
    Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())))
}

#[derive(Default)]
struct KeychainState {
    keys: BTreeMap<String, String>,
    fail_with: Option<KeyError>,
    prompt: Option<Prompt>,
}

struct Prompt {
    shown: mpsc::Sender<()>,
    answered: mpsc::Receiver<()>,
}

struct SharedMemKeys {
    state: Arc<Mutex<KeychainState>>,
}

impl KeyStore for SharedMemKeys {
    fn read(&mut self, provider_id: &str) -> Result<String, KeyError> {
        let st = self.state.lock().unwrap();
        if let Some(err) = st.fail_with {
            return Err(err);
        }
        st.keys.get(provider_id).cloned().ok_or(KeyError::NotFound)
    }

    fn write(&mut self, provider_id: &str, secret: &str) -> Result<(), KeyError> {
        let prompt = self.state.lock().unwrap().prompt.take();
        if let Some(prompt) = prompt {
            prompt.shown.send(()).unwrap();
            prompt.answered.recv().unwrap();
        }
        let mut st = self.state.lock().unwrap();
        if let Some(err) = st.fail_with {
            return Err(err);
        }
        st.keys.insert(provider_id.to_owned(), secret.to_owned());
        Ok(())
    }

    fn remove(&mut self, provider_id: &str) -> Result<(), KeyError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = st.fail_with {
            return Err(err);
        }
        st.keys
            .remove(provider_id)
            .map(|_| ())
            .ok_or(KeyError::NotFound)
    }
}

struct SharedMemConfig {
    cfg: Arc<Mutex<Config>>,
}

impl ConfigStore for SharedMemConfig {
    fn load(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        *self.cfg.lock().unwrap() = config.clone();
        true
    }
}

struct NoopApi;
impl AiApiHost for NoopApi {
    fn call(&self, _caller: &ApiCaller, _method: &str, _params: Value) -> Result<Value, ApiError> {
        Ok(json!({ "ok": true }))
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let nb = name.as_bytes();
        let len = data.len() as u32;
        let c = crc32(data);
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&c.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&c.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(nb);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn gzip_bytes(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

struct FakeChannel {
    files: Mutex<HashMap<String, Vec<u8>>>,
    fail_assets: AtomicBool,
    bad_sig: AtomicBool,
    downloads: AtomicUsize,
}

impl FakeChannel {
    fn new() -> Self {
        Self {
            files: Mutex::new(HashMap::new()),
            fail_assets: AtomicBool::new(false),
            bad_sig: AtomicBool::new(false),
            downloads: AtomicUsize::new(0),
        }
    }

    fn publish(&self, version: &str) {
        let rt_bytes = gzip_bytes(b"#!/bin/sh\nexit 0\n");
        let rt_sha = sha256_hex(&rt_bytes);
        let bundle_bytes = make_zip(&[("hikari-ai.js", b"// sidecar")]);
        let bundle_sha = sha256_hex(&bundle_bytes);
        let plat = sidecar_platform();
        let rt_id = "1.4.4-a1b2c3d4";
        let rt_name = runtime_asset_name(rt_id, plat);
        let bundle_name = bundle_asset_name(version);
        let manifest = json!({
            "schema": 1,
            "version": version,
            "runtimes": {
                rt_id: {
                    plat: {
                        "name": rt_name,
                        "sha256": rt_sha,
                        "size": rt_bytes.len()
                    }
                }
            },
            "releases": [{
                "version": version,
                "protocol": 1,
                "required_api": 1,
                "runtime": rt_id,
                "packages": { "bun": "1.4.4" },
                "bundle": {
                    "name": bundle_name,
                    "sha256": bundle_sha,
                    "size": bundle_bytes.len()
                }
            }]
        });
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let sig = if self.bad_sig.load(Ordering::SeqCst) {
            "sig:wrong-key".to_owned()
        } else {
            format!("sig:{}", sha256_hex(&manifest_bytes))
        };
        let mut map = self.files.lock().unwrap();
        map.insert(CHANNEL_MANIFEST.to_owned(), manifest_bytes);
        map.insert(CHANNEL_SIGNATURE.to_owned(), sig.into_bytes());
        map.insert(rt_name, rt_bytes);
        map.insert(bundle_name, bundle_bytes);
    }
}

impl ChannelTransport for FakeChannel {
    fn fetch(
        &self,
        asset_name: &str,
        etag: Option<&str>,
        _max_bytes: u64,
    ) -> Result<FetchOutcome, String> {
        let name = asset_name.rsplit('/').next().unwrap_or(asset_name);
        let is_asset = name != CHANNEL_MANIFEST && name != CHANNEL_SIGNATURE;
        if is_asset {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            if self.fail_assets.load(Ordering::SeqCst) {
                return Err("network down".to_owned());
            }
        }
        let map = self.files.lock().unwrap();
        let bytes = map.get(name).ok_or_else(|| format!("404 {name}"))?.clone();
        let fresh = sha256_hex(&bytes);
        if etag == Some(fresh.as_str()) {
            return Ok(FetchOutcome::NotModified);
        }
        Ok(FetchOutcome::Body {
            bytes,
            etag: Some(fresh),
        })
    }
}

struct HashVerifier;
impl ChannelVerifier for HashVerifier {
    fn verify_manifest(
        &self,
        manifest: &[u8],
        signature: &[u8],
        _expected_tag: &str,
    ) -> Result<(), String> {
        let expected = format!("sig:{}", sha256_hex(manifest));
        if std::str::from_utf8(signature).ok() == Some(expected.as_str()) {
            Ok(())
        } else {
            Err("bad signature".to_owned())
        }
    }
}

fn make_jwt(email: &str) -> String {
    let header = hikari_base64::encode(br#"{"alg":"none"}"#);
    let payload = hikari_base64::encode(
        json!({
            "email": email,
            "https://api.openai.com/auth": { "chatgpt_account_id": "acct-1" }
        })
        .to_string()
        .as_bytes(),
    );
    format!("{header}.{payload}.sig")
}

struct FakeSignInHttp {
    mode: Mutex<String>,
    polls: AtomicUsize,
}

impl FakeSignInHttp {
    fn new(mode: &str) -> Self {
        Self {
            mode: Mutex::new(mode.to_owned()),
            polls: AtomicUsize::new(0),
        }
    }
}

fn http_resp(status: u16, body: Vec<u8>) -> HttpResponse {
    HttpResponse {
        status,
        headers: HashMap::new(),
        body,
    }
}

impl SignInHttp for FakeSignInHttp {
    fn post(&self, url: &Url, _content_type: &str, body: &[u8]) -> Result<HttpResponse, String> {
        let mode = self.mode.lock().unwrap().clone();
        let path = url.path();
        if path.ends_with("/deviceauth/usercode") {
            if mode == "no-device-codes" {
                return Ok(http_resp(
                    404,
                    br#"{"error":"device_auth_disabled"}"#.to_vec(),
                ));
            }
            return Ok(http_resp(
                200,
                serde_json::to_vec(&json!({
                    "device_auth_id": "da-1",
                    "user_code": "ABCD-1234",
                    "interval": 1,
                    "expires_in": 900
                }))
                .unwrap(),
            ));
        }
        if path.ends_with("/deviceauth/token") {
            let n = self.polls.fetch_add(1, Ordering::SeqCst);
            if mode == "hang-device" || (mode == "poll-once" && n == 0) {
                return Ok(http_resp(
                    403,
                    br#"{"error":"authorization_pending"}"#.to_vec(),
                ));
            }
            return Ok(http_resp(
                200,
                serde_json::to_vec(&json!({
                    "authorization_code": "code-1",
                    "code_verifier": "verifier-1"
                }))
                .unwrap(),
            ));
        }
        if path.ends_with("/oauth/token") {
            if mode == "refuse-refresh"
                && String::from_utf8_lossy(body).contains("grant_type=refresh_token")
            {
                return Ok(http_resp(400, br#"{"error":"invalid_grant"}"#.to_vec()));
            }
            return Ok(http_resp(
                200,
                serde_json::to_vec(&json!({
                    "access_token": "tok-new",
                    "refresh_token": "ref-new",
                    "id_token": make_jwt("user@example.com"),
                    "expires_in": 3600
                }))
                .unwrap(),
            ));
        }
        if path.ends_with("/auth/keys") {
            if mode == "refuse-openrouter" {
                return Ok(http_resp(403, br#"{"error":"access_denied"}"#.to_vec()));
            }
            return Ok(http_resp(
                200,
                serde_json::to_vec(&json!({ "key": "sk-or-v1-signed" })).unwrap(),
            ));
        }
        Ok(http_resp(404, Vec::new()))
    }
}

fn spawn_fake_host(dir: &Path) -> AiSidecarHost {
    let opts = SidecarOptions {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        arguments: vec!["--build-id".to_owned(), "test".to_owned()],
        working_directory: Some(dir.join("work")),
        build_id: "test".to_owned(),
        hikari_api_version: 1,
        shutdown_ms: 500,
        ..SidecarOptions::default()
    };
    AiSidecarHost::new(
        opts,
        Some(Arc::new(NoopApi)),
        ApiCaller::new("ai", "AI", false),
    )
}

fn local_sidecar() -> SidecarInstall {
    SidecarInstall {
        version: "1.0.0-local".to_owned(),
        runtime: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        bundle: PathBuf::new(),
        packages: BTreeMap::new(),
    }
}

struct Env {
    dir: PathBuf,
    settings: Arc<Mutex<AiSettingsStore>>,
    keys: Arc<Mutex<KeychainState>>,
    channel: Arc<FakeChannel>,
    http: Arc<FakeSignInHttp>,
    ai: AiFeatures,
    ctrl: AiSettingsController,
}

impl Env {
    fn new(label: &str, with_local_sidecar: bool) -> Self {
        let dir = temp_dir(label);
        let settings = new_settings();
        settings
            .lock()
            .unwrap()
            .set(setting_ids::AI_OFF, false)
            .unwrap();
        let keys = Arc::new(Mutex::new(KeychainState::default()));
        let cfg = Arc::new(Mutex::new(Config::default()));
        let channel = Arc::new(FakeChannel::new());
        let http = Arc::new(FakeSignInHttp::new("ok"));
        let sh_c = Arc::clone(&http);

        let k_c = Arc::clone(&keys);
        let c_c = Arc::clone(&cfg);
        let d_c = dir.clone();
        let ch_c = Arc::clone(&channel);
        let u_dir = dir.join("sidecar");
        let codex_auth = dir.join("codex-auth.json");

        let ports = AiFeaturePorts {
            key_store: Some(Arc::new(move || {
                Box::new(SharedMemKeys {
                    state: Arc::clone(&k_c),
                })
            })),
            config_store: Some(Arc::new(move || {
                Box::new(SharedMemConfig {
                    cfg: Arc::clone(&c_c),
                })
            })),
            sidecar_host: Some(Arc::new(move |_| Some(spawn_fake_host(&d_c)))),
            sidecar_updater: Some(Arc::new(move || {
                AiSidecarUpdater::new(
                    &u_dir,
                    SidecarCompat {
                        protocol: 1,
                        api_version: 1,
                    },
                    ch_c.clone() as Arc<dyn ChannelTransport>,
                    Arc::new(HashVerifier),
                )
            })),
            local_sidecar: with_local_sidecar.then(local_sidecar),
            sign_in: Some(Arc::new(move |ks: Arc<Mutex<DynKeyStore>>| {
                let ep = SignInEndpoints {
                    codex_browser_port: 0,
                    ..SignInEndpoints::default()
                };
                AiSignIn::new(
                    ks,
                    ep,
                    sh_c.clone() as Arc<dyn SignInHttp>,
                    SignInClock {
                        now_ms: Arc::new(|| 1_700_000_000_000),
                        sleep_ms: Arc::new(|ms| thread::sleep(Duration::from_millis(ms.min(5)))),
                    },
                )
            })),
            codex_auth_path: Some(codex_auth),
            working_dir: Some(dir.clone()),
            ..AiFeaturePorts::default()
        };
        let ai = AiFeatures::new(Arc::clone(&settings), ports);
        let ctrl = AiSettingsController::new(ai.clone());
        Self {
            dir,
            settings,
            keys,
            channel,
            http,
            ai,
            ctrl,
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn gemini_form(key: &str) -> ProviderForm {
    ProviderForm {
        id: String::new(),
        preset: "gemini".to_owned(),
        name: "Gemini".to_owned(),
        base_url: String::new(),
        wire: String::new(),
        key: key.to_owned(),
    }
}

#[test]
fn signing_out_of_codex_ends_it_unless_the_keychain_refuses() {
    let env = Env::new("sign-out", false);
    let ended = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&ended);
    env.ai.on_agent_ending(Arc::new(move |agent| {
        seen.lock().unwrap().push(agent.to_owned())
    }));

    env.keys.lock().unwrap().fail_with = Some(KeyError::Denied);
    env.ctrl.sign_out_codex();
    assert_eq!(env.ctrl.codex().error, "keychain");
    assert!(ended.lock().unwrap().is_empty());

    env.keys.lock().unwrap().fail_with = None;
    env.ctrl.sign_out_codex();
    assert_eq!(env.ctrl.codex().signed_in, Some(false));
    assert_eq!(*ended.lock().unwrap(), ["codex"]);
}

#[test]
fn a_cancelled_codex_sign_in_leaves_nothing_and_one_openai_ended_says_so() {
    let env = Env::new("codex-ends", false);
    let set_mode = |mode: &str| mode.clone_into(&mut env.http.mode.lock().unwrap());
    set_mode("hang-device");
    let (changed, changes) = mpsc::channel();
    env.ctrl
        .on_changed(Arc::new(move || changed.send(()).is_ok()));
    env.ctrl.sign_in_codex_in_background(false);
    while env.ctrl.codex().state != "code" {
        changes.recv_timeout(Duration::from_secs(20)).unwrap();
    }
    assert_eq!(env.ctrl.codex().user_code, "ABCD-1234");
    env.ctrl.cancel_sign_in();
    let cancelled = env.ctrl.codex();
    assert_eq!((&*cancelled.state, &*cancelled.error), ("", ""));
    assert_eq!(cancelled.signed_in, None);

    set_mode("ok");
    let email = env.ctrl.sign_in_codex_device().unwrap();
    assert_eq!(email, "user@example.com");
    assert_eq!(env.ctrl.codex().signed_in, Some(true));

    set_mode("refuse-refresh");
    env.ctrl.check_codex();
    let ended = env.ctrl.codex();
    assert_eq!((ended.signed_in, &*ended.error), (Some(false), "expired"));
}

#[test]
fn adding_gemini_tests_typed_key_then_stores_it_and_models() {
    let e = Env::new("add-gemini", true);
    e.ctrl.open_draft();
    let tested = e.ctrl.test_draft(&gemini_form("sk-gem"));
    assert_eq!(tested.state, "ok");
    assert!(tested.models >= 1);
    let id = e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    assert_eq!(id, "gemini");
    assert_eq!(
        e.keys
            .lock()
            .unwrap()
            .keys
            .get("gemini")
            .map(String::as_str),
        Some("sk-gem")
    );
    assert_eq!(e.ctrl.providers()[0].model_count, tested.models);
    assert_eq!(e.ctrl.providers()[0].status.state, "ok");
}

#[test]
fn a_key_typed_after_the_test_is_not_saved_as_tested() {
    let e = Env::new("key-after-test", true);
    e.ctrl.open_draft();
    assert_eq!(e.ctrl.test_draft(&gemini_form("sk-gem")).state, "ok");
    e.ctrl.save_draft(&gemini_form("sk-other")).unwrap();
    assert_eq!(e.ctrl.providers()[0].status.state, "");
}

#[test]
fn new_provider_needs_key_and_custom_needs_valid_address() {
    let e = Env::new("validate-form", true);
    let no_key = e.ctrl.test_draft(&gemini_form(""));
    assert_eq!(no_key.state, "failed");
    assert_eq!(no_key.error, "key");

    let bad_url = ProviderForm {
        preset: "custom".to_owned(),
        name: "Local".to_owned(),
        base_url: "ftp://bad".to_owned(),
        wire: "responses".to_owned(),
        ..ProviderForm::default()
    };
    let bad = e.ctrl.test_draft(&bad_url);
    assert_eq!(bad.state, "failed");
    assert_eq!(bad.error, "form");
}

#[test]
fn failed_keychain_write_adds_nothing_and_says_why() {
    let e = Env::new("fail-keychain", true);
    e.keys.lock().unwrap().fail_with = Some(KeyError::Denied);
    let err = e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap_err();
    assert_eq!(err.state, "failed");
    assert_eq!(err.error, "keychainDenied");
    assert!(e.ctrl.providers().is_empty());
}

#[test]
fn editing_keeps_stored_key_unless_new_one_typed_and_deleting_removes_it() {
    let e = Env::new("edit-delete", true);
    let id = e.ctrl.save_draft(&gemini_form("sk-old")).unwrap();
    let mut form = e.ctrl.form(&id).unwrap();
    form.name = "My Gemini".to_owned();
    e.ctrl.save_draft(&form).unwrap();
    assert_eq!(
        e.keys.lock().unwrap().keys.get(&id).map(String::as_str),
        Some("sk-old")
    );
    assert_eq!(e.ctrl.providers()[0].name, "My Gemini");

    form.key = "sk-new".to_owned();
    e.ctrl.save_draft(&form).unwrap();
    assert_eq!(
        e.keys.lock().unwrap().keys.get(&id).map(String::as_str),
        Some("sk-new")
    );

    e.ctrl.remove_provider(&id).unwrap();
    assert!(e.ctrl.providers().is_empty());
    assert!(!e.keys.lock().unwrap().keys.contains_key(&id));
}

#[test]
fn role_picker_lists_only_providers_models_and_vision_only_vision_capable() {
    let e = Env::new("role-picker", true);
    let mut p = preset_provider(Preset::OpenRouter, "or", "OpenRouter");
    p.models = vec![
        Model {
            id: "text-only".to_owned(),
            name: "Text".to_owned(),
            capabilities: Some(Capabilities {
                tools: true,
                vision: false,
                video: false,
                ..Capabilities::default()
            }),
            ..Model::default()
        },
        Model {
            id: "with-vision".to_owned(),
            name: "Vision".to_owned(),
            capabilities: Some(Capabilities {
                tools: true,
                vision: true,
                video: false,
                ..Capabilities::default()
            }),
            ..Model::default()
        },
    ];
    e.ai.providers()
        .unwrap()
        .lock()
        .unwrap()
        .add(p, "sk-1")
        .unwrap();
    let offered = |role, empty_choice: Option<&str>| {
        let request = ModelPickerRequest {
            empty_choice: empty_choice.map(str::to_owned),
            ..ModelPickerRequest::default()
        };
        let items = e.ctrl.role_picker_items(role, request);
        items
            .into_iter()
            .filter_map(|item| item.value)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        offered(Role::Chat, None),
        ["or\ttext-only", "or\twith-vision"]
    );
    assert_eq!(
        offered(Role::Vision, Some("Same as chat")),
        ["", "or\twith-vision"]
    );
}

#[test]
fn role_models_change_only_when_applied() {
    let e = Env::new("apply-roles", true);
    let mut p = preset_provider(Preset::OpenRouter, "or", "OpenRouter");
    p.models = vec![
        Model {
            id: "a".to_owned(),
            name: "A".to_owned(),
            ..Model::default()
        },
        Model {
            id: "b".to_owned(),
            name: "B".to_owned(),
            ..Model::default()
        },
    ];
    e.ai.providers()
        .unwrap()
        .lock()
        .unwrap()
        .add(p, "sk-1")
        .unwrap();
    assert_eq!(e.ctrl.roles()["chat"], "or\ta");
    let mut pending = BTreeMap::new();
    pending.insert("chat".to_owned(), "or\tb".to_owned());
    pending.insert("translator".to_owned(), "or\ta".to_owned());
    assert!(e.ctrl.apply_roles(&pending));
    assert_eq!(e.ctrl.roles()["chat"], "or\tb");
    assert_eq!(e.ctrl.roles()["translator"], "or\ta");
}

#[test]
fn unchanged_channel_still_offers_downloads_and_keeps_an_update() {
    let e = Env::new("unchanged-channel", true);
    let root = e.dir.join("unchanged");
    let open = || {
        AiSidecarUpdater::new(
            &root,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            Arc::clone(&e.channel) as Arc<dyn ChannelTransport>,
            Arc::new(HashVerifier),
        )
    };
    let downloads = || e.channel.downloads.load(Ordering::SeqCst);

    e.channel.publish("1.0.0");
    let mut updater = open();
    updater.install().unwrap();
    e.channel.publish("1.1.0");
    assert_eq!(updater.check(false), Ok(None));
    assert_eq!(updater.available(), "1.1.0");

    e.channel.fail_assets.store(true, Ordering::SeqCst);
    assert_eq!(updater.check(true), Err(SidecarDownloadError::Network));
    e.channel.fail_assets.store(false, Ordering::SeqCst);
    assert_eq!(updater.check(true), Ok(Some("1.1.0".to_owned())));
    let downloaded = downloads();
    assert_eq!(updater.check(true), Ok(Some("1.1.0".to_owned())));
    assert_eq!(downloads(), downloaded);

    let state = root.join("state.json");
    let mut qt_state: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    qt_state.as_object_mut().unwrap().remove("releases");
    fs::write(&state, qt_state.to_string()).unwrap();
    let mut updater = open();
    assert_eq!(updater.current().unwrap().version, "1.0.0");
    assert!(updater.last_check().is_some());
    assert!(updater.switch_to_staged());
    let running = updater.current().unwrap();
    assert_eq!(running.version, "1.1.0");
    assert_eq!(running.packages["bun"], "1.4.4");
    assert_eq!(updater.available(), "");
}

#[test]
fn first_provider_downloads_component_once_size_shown() {
    let e = Env::new("first-dl", false);
    e.channel.publish("1.0.0");
    e.ctrl.open_draft();
    assert!(e.ctrl.download().needed);
    assert!(e.ai.take_describe_request());
    let tested = e.ctrl.test_draft(&gemini_form("sk-gem"));
    assert_eq!(tested.state, "ok");
    assert!(!e.ctrl.download().needed);
    assert!(e.ctrl.components().installed);
}

fn open_router_form(name: &str) -> ProviderForm {
    ProviderForm {
        preset: "openrouter".to_owned(),
        name: name.to_owned(),
        ..ProviderForm::default()
    }
}

fn pages_opened_by(ctrl: &AiSettingsController) -> mpsc::Receiver<Url> {
    let (tx, rx) = mpsc::channel();
    ctrl.set_open_url(Arc::new(move |url| tx.send(url.clone()).unwrap()));
    rx
}

fn callback_of(page: &Url) -> Url {
    let (_, callback) = page
        .query_pairs()
        .find(|(name, _)| name == "callback_url")
        .unwrap();
    Url::parse(&callback).unwrap()
}

fn answer_in_browser(callback: &Url) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", callback.port().unwrap())).unwrap();
    write!(stream, "GET {}?code=c1 HTTP/1.1\r\n\r\n", callback.path()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

#[test]
fn open_router_sign_in_saves_the_form_with_its_key_only_in_the_keychain() {
    let e = Env::new("or-sign-in", true);
    let pages = pages_opened_by(&e.ctrl);
    let ctrl = e.ctrl.clone();
    let sign_in = thread::spawn(move || ctrl.sign_in_draft(&open_router_form("My router")));
    let callback = callback_of(&pages.recv().unwrap());
    assert!(answer_in_browser(&callback).contains("You're signed in"));
    sign_in.join().unwrap();

    let rows = e.ctrl.providers();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "My router");
    assert!(rows[0].signed_in);
    let id = rows[0].id.clone();
    assert_eq!(e.keys.lock().unwrap().keys[&id], "sk-or-v1-signed");
    let config = format!("{:?}", e.ai.providers().unwrap().lock().unwrap().config());
    assert!(!config.contains("sk-or-v1-signed"));

    assert!(!e.ctrl.lacks_key(&id));
    e.ctrl.sign_out_provider(&id).unwrap();
    assert!(e.ctrl.lacks_key(&id));
    assert!(e.keys.lock().unwrap().keys.is_empty());
    assert!(!e.ctrl.providers()[0].signed_in);

    *e.http.mode.lock().unwrap() = "refuse-openrouter".to_owned();
    let ctrl = e.ctrl.clone();
    let refused = thread::spawn(move || ctrl.sign_in_draft(&open_router_form("Other")));
    answer_in_browser(&callback_of(&pages.recv().unwrap()));
    refused.join().unwrap();
    let draft = e.ctrl.draft();
    assert_eq!((&*draft.error, &*draft.detail), ("signIn", "denied"));
    assert_eq!(e.ctrl.providers().len(), 1);
}

/// Parallel tests can hold a closed port for a moment, by starting a helper or listening on it.
fn stops_listening(port: u16) -> bool {
    (0..500).any(|_| {
        let refused = TcpStream::connect(("127.0.0.1", port)).is_err();
        if !refused {
            thread::sleep(Duration::from_millis(10));
        }
        refused
    })
}

#[test]
fn closing_the_form_or_turning_ai_off_ends_the_sign_in_and_its_listener() {
    let turn_off = |e: &Env| {
        e.settings
            .lock()
            .unwrap()
            .set(setting_ids::AI_OFF, true)
            .unwrap();
        e.ai.sync_setting(setting_ids::AI_OFF);
    };
    let stops: [&dyn Fn(&Env); 3] = [
        &|e| e.ctrl.close_draft(),
        &|e| e.ctrl.cancel_sign_in(),
        &turn_off,
    ];
    for stop in stops {
        let e = Env::new("or-stop", true);
        let pages = pages_opened_by(&e.ctrl);
        let ctrl = e.ctrl.clone();
        let sign_in = thread::spawn(move || ctrl.sign_in_draft(&open_router_form("Router")));
        let callback = callback_of(&pages.recv().unwrap());
        stop(&e);
        sign_in.join().unwrap();
        assert!(stops_listening(callback.port().unwrap()));
        assert!(e.keys.lock().unwrap().keys.is_empty());
        assert_eq!(e.ctrl.draft().state, "");
    }
}

#[test]
fn a_keychain_prompt_leaves_the_provider_list_usable() {
    let e = Env::new("keychain-prompt", true);
    let (shown, is_shown) = mpsc::channel();
    let (answer, answered) = mpsc::channel();
    e.keys.lock().unwrap().prompt = Some(Prompt { shown, answered });
    let ctrl = e.ctrl.clone();
    let save = thread::spawn(move || ctrl.save_draft(&gemini_form("sk-gem")));
    is_shown.recv().unwrap();
    let usable = e.ai.providers().unwrap().try_lock().is_ok();
    answer.send(()).unwrap();
    assert_eq!(save.join().unwrap(), Ok("gemini".to_owned()));
    assert!(usable);
}

#[test]
fn turning_mcp_on_without_provider_downloads_component_and_server_reaches_it() {
    let e = Env::new("mcp-dl", false);
    e.channel.publish("1.0.0");
    assert!(e.ctrl.component_needed());
    e.ctrl.install_component().unwrap();
    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, true)
        .unwrap();
    let mcp = AiMcp::new(
        Arc::clone(&e.settings),
        e.ai.clone(),
        Some(e.dir.join("ep.json")),
        None,
        false,
    );
    assert!(mcp.server().is_some());
    assert!(e.ai.sidecar_for_mcp().is_some());
}

#[test]
fn mcp_server_saved_without_secrets_which_go_to_keychain() {
    let e = Env::new("mcp-secrets", true);
    let mgr = AiMcpServers::new(Arc::clone(&e.settings), e.ai.clone());
    let id = mgr
        .save(McpServerForm {
            name: "Docs".to_owned(),
            transport: "stdio".to_owned(),
            command: "npx docs-mcp".to_owned(),
            environment: "API_TOKEN=super-secret".to_owned(),
            ..McpServerForm::default()
        })
        .unwrap();
    let stored_rows = e.settings.lock().unwrap().list(setting_ids::AI_MCP_SERVERS);
    assert_eq!(stored_rows.len(), 1);
    assert!(!stored_rows[0].contains("super-secret"));
    let secret_json = e
        .keys
        .lock()
        .unwrap()
        .keys
        .get(&mcp_secret_entry(&id))
        .cloned()
        .unwrap();
    let parsed = McpSecrets::from_json(&secret_json);
    assert_eq!(
        parsed.environment.get("API_TOKEN").map(String::as_str),
        Some("super-secret")
    );
}

#[test]
fn a_running_component_learns_of_every_change_to_an_mcp_server() {
    let e = Env::new("mcp-announce", true);
    let servers = AiMcpServers::new(Arc::clone(&e.settings), e.ai.clone());
    let form = |id: &str| McpServerForm {
        id: id.to_owned(),
        name: "Docs".to_owned(),
        transport: "http".to_owned(),
        url: "https://example.com/mcp".to_owned(),
        bearer: "made-up-token".to_owned(),
        ..McpServerForm::default()
    };
    let (changed, news) = std::sync::mpsc::channel();
    e.ai.on_mcp_servers_changed(Arc::new(move || {
        let _ = changed.send(());
    }));
    let revision_seen = || {
        news.recv_timeout(Duration::from_secs(10)).unwrap();
        let status = servers.servers()[0].status.clone().unwrap();
        assert_eq!(status.state, "ready");
        status.tools
    };

    let id = servers.save(form("")).unwrap();
    let host = e.ai.ensure_sidecar().unwrap();
    host.request("providers_seen", Value::Null, Box::new(|_| {}));
    assert_eq!(revision_seen(), 1);
    servers.save(form(&id)).unwrap();
    assert_eq!(revision_seen(), 2);
}

#[test]
fn a_search_key_is_saved_once_its_service_accepts_it_or_when_added_anyway() {
    let e = Env::new("search-keys", true);
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    let choose = |service: &str| {
        let mut settings = e.settings.lock().unwrap();
        settings.set(setting_ids::AI_WEB_SEARCH, true).unwrap();
        settings
            .set(setting_ids::AI_SEARCH_SERVICE, service.to_owned())
            .unwrap();
    };
    let saved_in = || {
        let keychain = e.keys.lock().unwrap();
        let mut keys: Vec<_> = keychain.keys.values().cloned().collect();
        keys.retain(|key| key != "sk-gem");
        keys
    };
    let used = || e.ai.requests().unwrap().search_service();

    choose("brave");
    e.ctrl.check_search_key("brave").wait();
    assert!(!e.ctrl.search().has_key);
    e.ctrl.save_search_key("brave", " bv-1 ").wait();
    let shown = e.ctrl.search();
    assert_eq!((&*shown.state, shown.has_key), ("ok", true));
    assert_eq!(saved_in(), ["bv-1"]);
    assert_eq!(used(), Some(SearchService::Brave));
    e.ctrl.remove_search_key("brave").wait();
    assert_eq!((saved_in().len(), used()), (0, None));

    choose("exa");
    e.ctrl.save_search_key("exa", "exa-1").wait();
    let refused = e.ctrl.search();
    assert_eq!(
        (&*refused.error, refused.http_status),
        ("unauthorized", 401)
    );
    assert!(refused.can_add_anyway && !refused.has_key);
    assert!(saved_in().is_empty());
    e.ctrl.add_search_key_anyway("exa", "exa-1").wait();
    let added = e.ctrl.search();
    assert_eq!((&*added.error, added.has_key), ("unauthorized", true));
    assert!(added.saved_keys > refused.saved_keys);
    assert_eq!(saved_in(), ["exa-1"]);
}

#[test]
fn a_search_test_whose_service_was_changed_saves_nothing() {
    let e = Env::new("search-switch", true);
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    let test = e.ctrl.save_search_key("brave", "bv-1");
    e.ctrl.check_search_key("tavily").wait();
    e.ctrl.check_search_key("brave").wait();
    test.wait();
    assert_eq!(e.ctrl.search().state, "");
    assert_eq!(e.keys.lock().unwrap().keys.len(), 1);
}

#[test]
fn a_profile_that_never_chose_has_ai_on_only_with_a_provider_or_the_component() {
    let settled = |e: &Env| {
        let settings = new_settings();
        let mut settings = settings.lock().unwrap();
        let turned_on = AiFeatures::settle_off_default(&mut settings, e.ai.ports());
        assert_eq!(settings.is_set(setting_ids::AI_OFF), turned_on);
        !settings.boolean(setting_ids::AI_OFF)
    };
    let e = Env::new("settle-off", false);
    assert!(!settled(&e));
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    assert!(settled(&e));

    let with_component = Env::new("settle-off-component", false);
    with_component.channel.publish("1.0.0");
    with_component.ctrl.install_component().unwrap();
    assert!(settled(&with_component));

    let settings = new_settings();
    let mut settings = settings.lock().unwrap();
    settings.set(setting_ids::AI_OFF, true).unwrap();
    assert!(!AiFeatures::settle_off_default(&mut settings, e.ai.ports()));
    assert!(settings.boolean(setting_ids::AI_OFF));
}
