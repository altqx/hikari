#![forbid(unsafe_code)]

use flate2::Compression;
use flate2::write::GzEncoder;
use hikari_ai::cli::{AgentCli, AgentInstall, AgentInstallMethod, AgentUpdateOutcome};
use hikari_ai::features::{
    AiFeaturePorts, AiFeatures, AiMcp, AiMcpServers, AiSettingsStore, DynKeyStore, McpServerForm,
};
use hikari_ai::mcp_clients::{McpSecrets, McpServerEntry, McpTransport, mcp_secret_entry};
use hikari_ai::providers::{
    Capabilities, Config, ConfigStore, KeyError, KeyStore, Model, ModelRef, Preset, Role,
    SearchService, preset_provider,
};
use hikari_ai::settings_controller::{AiSettingsController, ProviderForm};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::signin::{
    AiSignIn, HttpResponse, SignInClock, SignInEndpoints, SignInHttp, write_codex_auth,
};
use hikari_ai::updater::{
    AiSidecarUpdater, CHANNEL_MANIFEST, CHANNEL_SIGNATURE, ChannelTransport, ChannelVerifier,
    FetchOutcome, SidecarCompat, SidecarInstall, SidecarRollback, bundle_asset_name,
    runtime_asset_name, sha256_hex, sidecar_platform,
};
use hikari_ai::{AiApiHost, ApiCaller, ApiError};
use hikari_settings::{MemoryStorage, ids as setting_ids};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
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
        _etag: Option<&str>,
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
        map.get(name)
            .cloned()
            .map(|bytes| FetchOutcome::Body { bytes, etag: None })
            .ok_or_else(|| format!("404 {name}"))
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
    signin_http: Arc<FakeSignInHttp>,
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
        let signin_http = Arc::new(FakeSignInHttp::new("ok"));

        let k_c = Arc::clone(&keys);
        let c_c = Arc::clone(&cfg);
        let d_c = dir.clone();
        let ch_c = Arc::clone(&channel);
        let u_dir = dir.join("sidecar");
        let sh_c = Arc::clone(&signin_http);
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
            sidecar_host: Some(Arc::new(move |_| spawn_fake_host(&d_c))),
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
            signin_http,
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

// parity: AiSettingsTest.AddingGeminiTestsTheTypedKeyThenStoresItAndItsModels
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
}

// parity: AiSettingsTest.ANewProviderNeedsAKeyAndACustomOneAValidAddress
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

// parity: AiSettingsTest.AFailedKeychainWriteAddsNothingAndSaysWhy
#[test]
fn failed_keychain_write_adds_nothing_and_says_why() {
    let e = Env::new("fail-keychain", true);
    e.keys.lock().unwrap().fail_with = Some(KeyError::Denied);
    let err = e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap_err();
    assert_eq!(err.state, "failed");
    assert_eq!(err.error, "keychainDenied");
    assert!(e.ctrl.providers().is_empty());
}

// parity: AiSettingsTest.EditingKeepsTheStoredKeyUnlessANewOneIsTypedAndDeletingRemovesIt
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

// parity: AiSettingsTest.TestingAProviderShowsTheProvidersAnswer
#[test]
fn testing_provider_shows_providers_answer() {
    let e = Env::new("test-prov", true);
    let id = e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    let st = e.ctrl.test_provider(&id);
    assert_eq!(st.state, "ok");
    assert_eq!(e.ctrl.providers()[0].status.state, "ok");
}

// parity: AiSettingsTest.ARoleRowsPickerListsOnlyProvidersModelsAndVisionOnlyThoseThatReadImages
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
    assert_eq!(e.ctrl.role_options(Role::Chat).len(), 2);
    let vis = e.ctrl.role_options(Role::Vision);
    assert_eq!(vis.len(), 1);
    assert_eq!(vis[0].model_id, "with-vision");
}

// parity: AiSettingsTest.RoleModelsChangeOnlyWhenApplied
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

// parity: AiSettingsTest.TheFirstProviderDownloadsTheComponentOnceItsSizeIsShown
#[test]
fn first_provider_downloads_component_once_size_shown() {
    let e = Env::new("first-dl", false);
    e.channel.publish("1.0.0");
    e.ctrl.open_draft();
    let dl = e.ctrl.download();
    assert!(dl.needed);
    assert!(dl.size > 0);
    let tested = e.ctrl.test_draft(&gemini_form("sk-gem"));
    assert_eq!(tested.state, "ok");
    assert!(!e.ctrl.download().needed);
    assert!(e.ctrl.components().installed);
}

// parity: AiSettingsTest.TurningMcpOnWithoutAProviderDownloadsTheComponentAndTheServerReachesIt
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

// parity: AiSettingsTest.DecliningTheComponentForMcpDownloadsNothing
#[test]
fn declining_component_for_mcp_downloads_nothing() {
    let e = Env::new("mcp-decline", false);
    e.channel.publish("1.0.0");
    assert!(e.ctrl.component_needed());
    e.ctrl.cancel_component();
    assert_eq!(e.channel.downloads.load(Ordering::SeqCst), 0);
    assert!(!e.ctrl.components().installed);
}

// parity: AiSettingsTest.AFailedComponentDownloadForMcpSaysWhy
#[test]
fn failed_component_download_for_mcp_says_why() {
    let e = Env::new("mcp-dl-fail", false);
    e.channel.fail_assets.store(true, Ordering::SeqCst);
    e.channel.publish("1.0.0");
    let err = e.ctrl.install_component().unwrap_err();
    assert_eq!(err, "downloadNetwork");
    assert_eq!(e.ctrl.download().error, "downloadNetwork");
}

// parity: AiSettingsTest.TheComponentsRowSaysNotInstalledUntilInstallPutsItOnDisk
#[test]
fn components_row_says_not_installed_until_install_puts_on_disk() {
    let e = Env::new("comp-not-inst", false);
    e.channel.publish("1.0.0");
    assert!(!e.ctrl.components().installed);
    e.ctrl.install_component().unwrap();
    let c = e.ctrl.components();
    assert!(c.installed);
    assert_eq!(c.version, "1.0.0");
}

// parity: AiSettingsTest.AFailedInstallStaysNotInstalledAndRetryInstalls
#[test]
fn failed_install_stays_not_installed_and_retry_installs() {
    let e = Env::new("retry-install", false);
    e.channel.fail_assets.store(true, Ordering::SeqCst);
    e.channel.publish("1.0.0");
    assert!(e.ctrl.install_component().is_err());
    assert!(!e.ctrl.components().installed);
    e.channel.fail_assets.store(false, Ordering::SeqCst);
    e.ctrl.install_component().unwrap();
    assert!(e.ctrl.components().installed);
}

// parity: AiSettingsTest.AFailedDownloadFailsTheTestAndSaysSo
#[test]
fn failed_download_fails_draft_test_and_says_so() {
    let e = Env::new("draft-dl-fail", false);
    e.channel.fail_assets.store(true, Ordering::SeqCst);
    e.channel.publish("1.0.0");
    let res = e.ctrl.test_draft(&gemini_form("sk-gem"));
    assert_eq!(res.state, "failed");
    assert_eq!(res.error, "downloadNetwork");
}

// parity: AiSettingsTest.AManifestSignedByAnotherKeyFailsTheTestAndInstallsNothing
#[test]
fn manifest_signed_by_another_key_fails_test_and_installs_nothing() {
    let e = Env::new("bad-sig-draft", false);
    e.channel.bad_sig.store(true, Ordering::SeqCst);
    e.channel.publish("1.0.0");
    let res = e.ctrl.test_draft(&gemini_form("sk-gem"));
    assert_eq!(res.state, "failed");
    assert_eq!(res.error, "downloadSignature");
    assert!(!e.ctrl.components().installed);
}

// parity: AiSettingsTest.AnMcpServerIsSavedWithoutItsSecretsWhichGoToTheKeychain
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

// parity: AiSettingsTest.APluginMcpServerIsOffUntilTurnedOnAndGoesWithItsPlugin
#[test]
fn plugin_mcp_server_is_off_until_turned_on_and_goes_with_plugin() {
    let e = Env::new("plugin-mcp", true);
    e.ai.set_plugin_mcp_servers(vec![McpServerEntry {
        id: "plugin:org.p:docs".to_owned(),
        plugin: "org.p".to_owned(),
        name: "Plugin Docs".to_owned(),
        transport: McpTransport::Stdio,
        ..McpServerEntry::default()
    }]);
    let mgr = AiMcpServers::new(Arc::clone(&e.settings), e.ai.clone());
    assert!(!mgr.servers()[0].on);
    assert!(e.ai.mcp_servers().is_empty());

    mgr.set_on("plugin:org.p:docs", true);
    assert!(mgr.servers()[0].on);
    assert_eq!(e.ai.mcp_servers().len(), 1);

    e.ai.keep_plugin_mcp_choices(&BTreeSet::new());
    e.ai.set_plugin_mcp_servers(Vec::new());
    assert!(mgr.servers().is_empty());
    assert!(e.ai.mcp_servers().is_empty());
}

// parity: AiSettingsTest.AnMcpServerNeedsANameACommandOrAUrlAndWellFormedVariables
#[test]
fn mcp_server_needs_name_command_or_url_and_well_formed_vars() {
    let e = Env::new("mcp-validate", true);
    let mgr = AiMcpServers::new(Arc::clone(&e.settings), e.ai.clone());
    assert_eq!(mgr.save(McpServerForm::default()).unwrap_err(), "name");
    assert_eq!(
        mgr.save(McpServerForm {
            name: "S".to_owned(),
            transport: "stdio".to_owned(),
            ..McpServerForm::default()
        })
        .unwrap_err(),
        "command"
    );
    assert_eq!(
        mgr.save(McpServerForm {
            name: "S".to_owned(),
            transport: "http".to_owned(),
            url: "ftp://bad".to_owned(),
            ..McpServerForm::default()
        })
        .unwrap_err(),
        "url"
    );
    assert_eq!(
        mgr.save(McpServerForm {
            name: "S".to_owned(),
            transport: "stdio".to_owned(),
            command: "echo hi".to_owned(),
            environment: "1BAD=x".to_owned(),
            ..McpServerForm::default()
        })
        .unwrap_err(),
        "environment"
    );
}

// parity: AiSettingsTest.WithAiOffNoMcpServerIsBuiltOrStarted
#[test]
fn with_ai_off_no_mcp_server_built_or_started() {
    let e = Env::new("mcp-ai-off", true);
    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, true)
        .unwrap();
    e.ai.sync_setting(setting_ids::AI_OFF);
    assert!(e.ai.mcp_clients().is_none());
}

// parity: AiSettingsTest.TurningAiOffEmptiesThePageAndBuildsNothing
#[test]
fn turning_ai_off_empties_page_and_builds_nothing() {
    let e = Env::new("turn-off-page", true);
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    assert_eq!(e.ctrl.providers().len(), 1);
    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, true)
        .unwrap();
    e.ai.sync_setting(setting_ids::AI_OFF);
    assert!(e.ctrl.providers().is_empty());
    assert!(e.ctrl.draft().state.is_empty());
}

// parity: AiSettingsTest.TurningAiOnWithoutTheComponentInstallsItAtOnceAndAFailureOffersRetry
#[test]
fn turning_ai_on_without_component_installs_and_failure_offers_retry() {
    let e = Env::new("turn-on-install", false);
    e.channel.fail_assets.store(true, Ordering::SeqCst);
    e.channel.publish("1.0.0");
    assert!(e.ctrl.component_needed());
    assert_eq!(e.ctrl.install_component().unwrap_err(), "downloadNetwork");
    e.channel.fail_assets.store(false, Ordering::SeqCst);
    e.ctrl.install_component().unwrap();
    assert!(e.ctrl.components().installed);
}

// parity: AiSettingsTest.TurningAiOnWithItsOwnSidecarDownloadsNothing
#[test]
fn turning_ai_on_with_own_sidecar_downloads_nothing() {
    let e = Env::new("own-sidecar", true);
    assert!(!e.ctrl.component_needed());
    assert_eq!(e.channel.downloads.load(Ordering::SeqCst), 0);
    assert!(e.ctrl.components().installed);
}

// parity: AiSettingsTest.TheCachingSettingReachesEveryRequest
#[test]
fn caching_setting_reaches_every_request() {
    let e = Env::new("caching", true);
    assert!(e.ai.requests().unwrap().caching());
    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_PROMPT_CACHING, false)
        .unwrap();
    e.ai.sync_setting(setting_ids::AI_PROMPT_CACHING);
    assert!(!e.ai.requests().unwrap().caching());
}

// parity: AiSettingsTest.CodexIsFoundOnPathWithItsVersion
#[test]
fn codex_is_found_on_path_with_its_version() {
    let dir = temp_dir("codex-found");
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ports = AiFeaturePorts {
        find_agent: Some(Arc::new(|name| {
            if name == "codex" {
                (
                    Some(AgentCli {
                        agent: "codex".to_owned(),
                        path: "/usr/bin/codex".to_owned(),
                        real_path: "/usr/bin/codex".to_owned(),
                        version: "0.42.0".to_owned(),
                    }),
                    String::new(),
                )
            } else {
                (None, String::new())
            }
        })),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(settings, ports);
    let ctrl = AiSettingsController::new(ai);
    ctrl.check_agents();
    assert!(ctrl.codex().found);
    assert_eq!(ctrl.codex().version, "0.42.0");
    let row = ctrl.agents().into_iter().find(|a| a.id == "codex").unwrap();
    assert!(row.found);
    assert_eq!(row.version, "0.42.0");
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSettingsTest.AnAgentThatWasFoundButCantBeUsedSaysWhy
#[test]
fn agent_found_but_cant_be_used_says_why() {
    let dir = temp_dir("agent-refused");
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ports = AiFeaturePorts {
        find_agent: Some(Arc::new(|name| {
            (
                Some(AgentCli {
                    agent: name.to_owned(),
                    path: format!("/usr/bin/{name}"),
                    real_path: format!("/usr/bin/{name}"),
                    version: "1.0.0".to_owned(),
                }),
                String::new(),
            )
        })),
        file_sandbox_missing: Some(Arc::new(|| vec!["no userns".to_owned()])),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(settings, ports);
    let ctrl = AiSettingsController::new(ai);
    ctrl.check_agents();
    let codex = ctrl.agents().into_iter().find(|a| a.id == "codex").unwrap();
    assert_eq!(codex.refused, "no userns");
    let claude = ctrl
        .agents()
        .into_iter()
        .find(|a| a.id == "claude")
        .unwrap();
    assert!(claude.refused.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSettingsTest.AgentBadgesCompareEachCliWithItsSourcesLatestVersion
#[test]
fn agent_badges_compare_each_cli_with_latest_version() {
    let dir = temp_dir("agent-badges");
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ports = AiFeaturePorts {
        find_agent: Some(Arc::new(|name| {
            (
                Some(AgentCli {
                    agent: name.to_owned(),
                    path: format!("/usr/bin/{name}"),
                    real_path: format!("/usr/bin/{name}"),
                    version: if name == "claude" { "2.1.0" } else { "0.1.0" }.to_owned(),
                }),
                String::new(),
            )
        })),
        agent_install: Some(Arc::new(|cli| AgentInstall {
            package: cli.agent.clone(),
            method: AgentInstallMethod::Npm,
            program: "npm".to_owned(),
            ..AgentInstall::default()
        })),
        agent_latest: Some(Arc::new(|inst| {
            Some(
                if inst.package == "claude" {
                    "2.1.0"
                } else {
                    "0.2.0"
                }
                .to_owned(),
            )
        })),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(settings, ports);
    let ctrl = AiSettingsController::new(ai);
    ctrl.check_agents();
    let claude = ctrl
        .agents()
        .into_iter()
        .find(|a| a.id == "claude")
        .unwrap();
    let codex = ctrl.agents().into_iter().find(|a| a.id == "codex").unwrap();
    assert_eq!(claude.badge, "current");
    assert_eq!(codex.badge, "update");
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSettingsTest.UpdateNowRunsTheOfficialCommandAndReadsTheVersionAgain
#[test]
fn update_now_runs_official_command_and_reads_version_again() {
    let dir = temp_dir("agent-update-ok");
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ports = AiFeaturePorts {
        find_agent: Some(Arc::new(|name| {
            (
                Some(AgentCli {
                    agent: name.to_owned(),
                    path: format!("/usr/bin/{name}"),
                    real_path: format!("/usr/bin/{name}"),
                    version: "1.0.0".to_owned(),
                }),
                String::new(),
            )
        })),
        agent_install: Some(Arc::new(|cli| AgentInstall {
            package: cli.agent.clone(),
            method: AgentInstallMethod::Native,
            program: "/usr/bin/claude".to_owned(),
            ..AgentInstall::default()
        })),
        agent_update: Some(Arc::new(|_, _, _| {
            (
                AgentUpdateOutcome::Updated,
                "1.1.0".to_owned(),
                "updated".to_owned(),
            )
        })),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(settings, ports);
    let ctrl = AiSettingsController::new(ai);
    ctrl.check_agents();
    ctrl.update_agent("claude");
    let claude = ctrl
        .agents()
        .into_iter()
        .find(|a| a.id == "claude")
        .unwrap();
    assert_eq!(claude.outcome, "updated");
    assert_eq!(claude.version, "1.1.0");
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSettingsTest.AnUpdateThatLeavesTheVersionAloneDidntTake
#[test]
fn update_leaving_version_alone_didnt_take() {
    let dir = temp_dir("agent-update-same");
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ports = AiFeaturePorts {
        find_agent: Some(Arc::new(|name| {
            (
                Some(AgentCli {
                    agent: name.to_owned(),
                    path: format!("/usr/bin/{name}"),
                    real_path: format!("/usr/bin/{name}"),
                    version: "1.0.0".to_owned(),
                }),
                String::new(),
            )
        })),
        agent_install: Some(Arc::new(|cli| AgentInstall {
            package: cli.agent.clone(),
            method: AgentInstallMethod::Native,
            program: "/usr/bin/claude".to_owned(),
            ..AgentInstall::default()
        })),
        agent_update: Some(Arc::new(|_, _, v| {
            (
                AgentUpdateOutcome::Unchanged,
                v.to_owned(),
                "still 1.0.0".to_owned(),
            )
        })),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(settings, ports);
    let ctrl = AiSettingsController::new(ai);
    ctrl.check_agents();
    ctrl.update_agent("claude");
    let claude = ctrl
        .agents()
        .into_iter()
        .find(|a| a.id == "claude")
        .unwrap();
    assert_eq!(claude.outcome, "unchanged");
    assert_eq!(claude.version, "1.0.0");
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSettingsTest.TheComponentsSectionOffersANewerVersionAndDownloadsItOnUpdateNow
#[test]
fn components_section_offers_newer_version_and_downloads_on_update_now() {
    let e = Env::new("comp-update", false);
    e.channel.publish("1.0.0");
    e.ctrl.install_component().unwrap();
    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AUTO_UPDATE, false)
        .unwrap();
    e.ai.sync_setting(setting_ids::AI_AUTO_UPDATE);

    e.channel.publish("1.2.0");
    e.ctrl.check_components().unwrap();
    assert_eq!(e.ctrl.components().available, "1.2.0");
    assert!(e.ctrl.components().staged.is_empty());

    e.ctrl.update_components().unwrap();
    assert_eq!(e.ctrl.components().staged, "1.2.0");
}

// parity: AiSettingsTest.AnUpdateListWithABadSignatureIsRefused
#[test]
fn update_list_with_bad_signature_is_refused() {
    let e = Env::new("comp-bad-sig", false);
    e.channel.publish("1.0.0");
    e.ctrl.install_component().unwrap();
    e.channel.bad_sig.store(true, Ordering::SeqCst);
    e.channel.publish("1.2.0");
    let err = e.ctrl.check_components().unwrap_err();
    assert_eq!(err, "downloadSignature");
    assert_eq!(e.ctrl.components().error, "downloadSignature");
}

// parity: AiSettingsTest.TheRollbackNoticeStaysUntilDismissed
#[test]
fn rollback_notice_stays_until_dismissed() {
    let e = Env::new("comp-rollback", false);
    e.ai.updater()
        .unwrap()
        .lock()
        .unwrap()
        .set_rollback(Some(SidecarRollback {
            version: "1.1.0".to_owned(),
            to: "1.0.0".to_owned(),
            reason: "crashed".to_owned(),
            report_sent: true,
        }));
    assert_eq!(e.ctrl.components().rollback.unwrap().version, "1.1.0");
    e.ctrl.dismiss_component_notice();
    assert!(e.ctrl.components().rollback.is_none());
}

// parity: AiSettingsTest.ACodexSignInShowsTheCodeOpensItsPageOnlyWhenAskedAndCancels
#[test]
fn codex_device_sign_in_shows_code_opens_page_only_when_asked_and_cancels() {
    let e = Env::new("codex-device", true);
    *e.signin_http.mode.lock().unwrap() = "hang-device".to_owned();
    let opened = Arc::new(Mutex::new(Vec::new()));
    let opened_c = Arc::clone(&opened);
    e.ctrl.set_open_url(Arc::new(move |u| {
        opened_c.lock().unwrap().push(u.to_string());
    }));
    let ctrl_bg = e.ctrl.clone();
    let handle = thread::spawn(move || ctrl_bg.sign_in_codex_device());
    let mut saw_code = false;
    for _ in 0..200 {
        if !e.ctrl.codex().user_code.is_empty() {
            saw_code = true;
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(saw_code);
    assert_eq!(e.ctrl.codex().user_code, "ABCD-1234");
    assert!(opened.lock().unwrap().is_empty());
    e.ctrl.open_sign_in_page();
    assert_eq!(opened.lock().unwrap().len(), 1);
    e.ctrl.cancel_sign_in();
    assert!(handle.join().unwrap().is_err());
    assert!(e.ctrl.codex().state.is_empty());
}

// parity: AiSettingsTest.TheBrowserSignInOpensAuthOpenaiComAtOnce
#[test]
fn browser_sign_in_opens_auth_openai_at_once() {
    let e = Env::new("codex-browser", true);
    let opened = Arc::new(Mutex::new(Vec::<Url>::new()));
    let opened_c = Arc::clone(&opened);
    e.ctrl.set_open_url(Arc::new(move |u| {
        opened_c.lock().unwrap().push(u.clone());
        // Simulate browser redirect back to localhost callback.
        if let Some((_, redirect)) = u.query_pairs().find(|(k, _)| k == "redirect_uri")
            && let Some((_, state)) = u.query_pairs().find(|(k, _)| k == "state")
            && let Ok(cb) = Url::parse(&redirect)
            && let Some(port) = cb.port()
            && let Ok(mut s) = TcpStream::connect(("127.0.0.1", port))
        {
            let req = format!(
                "GET {}?code=abc&state={} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                cb.path(),
                state
            );
            let _ = s.write_all(req.as_bytes());
        }
    }));
    let email = e.ctrl.sign_in_codex_browser().unwrap();
    assert_eq!(email, "user@example.com");
    assert_eq!(
        opened.lock().unwrap()[0].host_str(),
        Some("auth.openai.com")
    );
}

// parity: AiSettingsTest.ASignedInCodexShowsItsEmailUntilSignedOut
#[test]
fn signed_in_codex_shows_email_until_signed_out() {
    let e = Env::new("codex-email", true);
    let email = e.ctrl.sign_in_codex_device().unwrap();
    assert_eq!(email, "user@example.com");
    assert_eq!(e.ctrl.codex().signed_in, Some(true));
    assert_eq!(e.ctrl.codex().email, "user@example.com");
    e.ctrl.sign_out_codex();
    assert_eq!(e.ctrl.codex().signed_in, Some(false));
    assert!(e.ctrl.codex().email.is_empty());
}

// parity: AiSettingsTest.AWorkspaceWithoutCodesSaysSoAndNothingIsStored
#[test]
fn workspace_without_codes_says_so_and_nothing_stored() {
    let e = Env::new("codex-no-codes", true);
    *e.signin_http.mode.lock().unwrap() = "no-device-codes".to_owned();
    let fail = e.ctrl.sign_in_codex_device().unwrap_err();
    assert_eq!(fail.kind, "codesOff");
    assert!(e.keys.lock().unwrap().keys.is_empty());
}

// parity: AiSettingsTest.ImportCopiesTheCodexSignInAndLeavesAuthJsonAlone
#[test]
fn import_copies_codex_sign_in_and_leaves_auth_json_alone() {
    let e = Env::new("codex-import", true);
    let auth_path = e.ai.ports().codex_auth_path.clone().unwrap();
    let sess = hikari_ai::signin::CodexSession {
        access: "acc-1".to_owned(),
        refresh: "ref-1".to_owned(),
        id_token: make_jwt("imported@example.com"),
        account_id: "acct-1".to_owned(),
        email: "imported@example.com".to_owned(),
        expires_at: 2_000_000_000_000,
    };
    let (wr, _) = write_codex_auth(&auth_path, &sess, &|_| true);
    assert_eq!(wr, hikari_ai::signin::SecretWrite::Saved);
    let original = fs::read(&auth_path).unwrap();

    e.ctrl.check_codex();
    assert!(e.ctrl.codex().can_import);
    let email = e.ctrl.import_codex().unwrap();
    assert_eq!(email, "imported@example.com");
    assert_eq!(fs::read(&auth_path).unwrap(), original);
}

// parity: AiSettingsTest.AnExpiredSessionIsRefreshedAndARefusedRefreshAsksToSignInAgain
#[test]
fn expired_session_refreshed_and_refused_refresh_asks_sign_in_again() {
    let e = Env::new("codex-refresh", true);
    e.ctrl.sign_in_codex_device().unwrap();
    let email = e.ctrl.refresh_codex().unwrap();
    assert_eq!(email, "user@example.com");

    *e.signin_http.mode.lock().unwrap() = "refuse-refresh".to_owned();
    let fail = e.ctrl.refresh_codex().unwrap_err();
    assert_eq!(fail.kind, "expired");
    assert_eq!(e.ctrl.codex().signed_in, Some(false));
}

// parity: AiSettingsTest.SigningInToOpenRouterAddsTheProviderWithItsNewKey
#[test]
fn signing_in_to_openrouter_adds_provider_with_new_key() {
    let e = Env::new("or-signin", true);
    e.ctrl.set_open_url(Arc::new(|u| {
        if let Some((_, cb_url)) = u.query_pairs().find(|(k, _)| k == "callback_url")
            && let Ok(cb) = Url::parse(&cb_url)
            && let Some(port) = cb.port()
            && let Ok(mut s) = TcpStream::connect(("127.0.0.1", port))
        {
            let req = format!(
                "GET {}?code=or-code HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
                cb.path()
            );
            let _ = s.write_all(req.as_bytes());
        }
    }));
    let id = e.ctrl.sign_in_open_router().unwrap();
    assert_eq!(id, "openrouter");
    assert!(e.ctrl.providers()[0].signed_in);
    assert_eq!(
        e.keys
            .lock()
            .unwrap()
            .keys
            .get("openrouter")
            .map(String::as_str),
        Some("sk-or-v1-signed")
    );
}

// parity: AiSettingsTest.ARefusedOpenRouterSignInSaysSoAndAddsNothing
#[test]
fn refused_openrouter_sign_in_says_so_and_adds_nothing() {
    let e = Env::new("or-refuse", true);
    *e.signin_http.mode.lock().unwrap() = "refuse-openrouter".to_owned();
    e.ctrl.set_open_url(Arc::new(|u| {
        if let Some((_, cb_url)) = u.query_pairs().find(|(k, _)| k == "callback_url")
            && let Ok(cb) = Url::parse(&cb_url)
            && let Some(port) = cb.port()
            && let Ok(mut s) = TcpStream::connect(("127.0.0.1", port))
        {
            let req = format!(
                "GET {}?code=or-code HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
                cb.path()
            );
            let _ = s.write_all(req.as_bytes());
        }
    }));
    let err = e.ctrl.sign_in_open_router().unwrap_err();
    assert!(!err.kind.is_empty());
    assert!(e.ctrl.providers().is_empty());
    assert_eq!(e.ctrl.draft().state, "failed");
}

// parity: AiSettingsTest.SigningOutOfOpenRouterDeletesTheKeyAndAPastedKeyIsNoLongerSignedIn
#[test]
fn signing_out_of_openrouter_deletes_key_and_pasted_key_not_signed_in() {
    let e = Env::new("or-signout", true);
    e.ctrl.set_open_url(Arc::new(|u| {
        if let Some((_, cb_url)) = u.query_pairs().find(|(k, _)| k == "callback_url")
            && let Ok(cb) = Url::parse(&cb_url)
            && let Some(port) = cb.port()
            && let Ok(mut s) = TcpStream::connect(("127.0.0.1", port))
        {
            let req = format!(
                "GET {}?code=or-code HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
                cb.path()
            );
            let _ = s.write_all(req.as_bytes());
        }
    }));
    let id = e.ctrl.sign_in_open_router().unwrap();
    e.ctrl.sign_out_open_router(&id).unwrap();
    assert!(!e.keys.lock().unwrap().keys.contains_key(&id));
    assert!(!e.ctrl.providers()[0].signed_in);

    let mut form = e.ctrl.form(&id).unwrap();
    form.key = "sk-pasted".to_owned();
    e.ctrl.save_draft(&form).unwrap();
    assert!(!e.ctrl.providers()[0].signed_in);
    assert_eq!(
        e.keys.lock().unwrap().keys.get(&id).map(String::as_str),
        Some("sk-pasted")
    );
}

// parity: AiSettingsTest.ASearchKeyIsStoredOnlyAfterOneSearchPassesAndCanBeRemoved
#[test]
fn search_key_stored_only_after_search_passes_and_can_be_removed() {
    let e = Env::new("search-ok", true);
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    let st = e.ctrl.save_search_key("brave", "sk-brave");
    assert_eq!(st.state, "ok");
    assert!(st.has_key);
    assert!(e.ctrl.check_search_key("brave").has_key);
    let removed = e.ctrl.remove_search_key("brave");
    assert!(!removed.has_key);
}

// parity: AiSettingsTest.AKeyWhoseTestFailsSaysWhyStaysOutOfTheKeychainAndCanBeAddedAnyway
#[test]
fn search_key_whose_test_fails_says_why_and_can_be_added_anyway() {
    let e = Env::new("search-fail", true);
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    let failed = e.ctrl.save_search_key("exa", "sk-bad");
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.http_status, 401);
    assert!(!failed.has_key);
    assert!(failed.can_add_anyway);

    let added = e.ctrl.add_search_key_anyway("exa", "sk-bad");
    assert!(added.has_key);
    assert!(e.ctrl.check_search_key("exa").has_key);
}

// parity: AiSettingsTest.TestingASearchKeyWithoutAProviderStartsNothingButItCanBeAddedAnyway
#[test]
fn testing_search_key_without_provider_starts_nothing_but_can_be_added_anyway() {
    let e = Env::new("search-no-prov", true);
    let failed = e.ctrl.save_search_key("brave", "sk-brave");
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.error, "noProvider");
    assert!(failed.can_add_anyway);
    assert!(!e.ai.has_sidecar());

    let added = e.ctrl.add_search_key_anyway("brave", "sk-brave");
    assert!(added.has_key);
    assert!(!e.ai.has_sidecar());
}

// parity: AiSettingsTest.TheSidecarGetsTheSearchServiceOnlyWhileWebSearchIsOnAndItsKeyIsStored
#[test]
fn sidecar_gets_search_service_only_while_web_search_on_and_key_stored() {
    let e = Env::new("search-toggle", true);
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_SEARCH_SERVICE, "brave")
        .unwrap();
    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_WEB_SEARCH, true)
        .unwrap();
    e.ai.sync_setting(setting_ids::AI_WEB_SEARCH);
    assert_eq!(e.ai.requests().unwrap().search_service(), None);

    e.ctrl.save_search_key("brave", "sk-brave");
    assert_eq!(
        e.ai.requests().unwrap().search_service(),
        Some(SearchService::Brave)
    );

    e.settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_WEB_SEARCH, false)
        .unwrap();
    e.ai.sync_setting(setting_ids::AI_WEB_SEARCH);
    assert_eq!(e.ai.requests().unwrap().search_service(), None);
}

// parity: AiSettingsTest.EachProviderRowSaysWhetherItSearchesOnItsOwn
#[test]
fn each_provider_row_says_whether_it_searches_on_its_own() {
    let e = Env::new("searches-own", true);
    e.ctrl.save_draft(&gemini_form("sk-gem")).unwrap();
    let or_form = ProviderForm {
        preset: "openrouter".to_owned(),
        name: "OpenRouter".to_owned(),
        key: "sk-or".to_owned(),
        ..ProviderForm::default()
    };
    e.ctrl.save_draft(&or_form).unwrap();
    let rows = e.ctrl.providers();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .find(|r| r.id == "gemini")
            .unwrap()
            .searches_on_its_own
    );
    assert!(
        !rows
            .iter()
            .find(|r| r.id == "openrouter")
            .unwrap()
            .searches_on_its_own
    );
    let _ = ModelRef::new("gemini", "m");
}
