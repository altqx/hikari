#![forbid(unsafe_code)]

use flate2::Compression;
use flate2::write::GzEncoder;
use hikari_ai::broker::acp_agent;
use hikari_ai::cli::find_agent_cli;
use hikari_ai::features::{AcpAgent, AiFeaturePorts, AiFeatures, AiMcp, AiSettingsStore, AiTiming};
use hikari_ai::mcp_server::{McpBridgeClient, read_mcp_endpoint};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, ModelRef, Preset, Role, preset_provider,
};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::updater::{
    AiSidecarUpdater, CHANNEL_MANIFEST, CHANNEL_SIGNATURE, ChannelTransport, ChannelVerifier,
    FetchOutcome, SidecarCompat, SidecarInstall, bundle_asset_name, runtime_asset_name, sha256_hex,
    sidecar_platform,
};
use hikari_ai::{AiApiHost, ApiCaller, ApiError};
use hikari_settings::{MemoryStorage, ids as setting_ids};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "hikari-ai-features-{label}-{}-{n}",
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
struct Counts {
    key_stores: AtomicUsize,
    key_reads: AtomicUsize,
    config_stores: AtomicUsize,
    sidecar_hosts: AtomicUsize,
    agent_lists: AtomicUsize,
    tools_checks: AtomicUsize,
}

struct CountingKeys {
    counts: Arc<Counts>,
}

impl KeyStore for CountingKeys {
    fn read(&mut self, _provider_id: &str) -> Result<String, KeyError> {
        self.counts.key_reads.fetch_add(1, Ordering::SeqCst);
        Err(KeyError::NotFound)
    }
    fn write(&mut self, _provider_id: &str, _secret: &str) -> Result<(), KeyError> {
        Ok(())
    }
    fn remove(&mut self, _provider_id: &str) -> Result<(), KeyError> {
        Ok(())
    }
}

struct FixedConfig {
    cfg: Config,
}

impl ConfigStore for FixedConfig {
    fn load(&self) -> Config {
        self.cfg.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.cfg = config.clone();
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
    fetches: AtomicUsize,
    asset_downloads: AtomicUsize,
}

impl FakeChannel {
    fn new() -> Self {
        Self {
            files: Mutex::new(HashMap::new()),
            fetches: AtomicUsize::new(0),
            asset_downloads: AtomicUsize::new(0),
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
        let sig = format!("sig:{}", sha256_hex(&manifest_bytes));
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
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let name = asset_name.rsplit('/').next().unwrap_or(asset_name);
        if name != CHANNEL_MANIFEST && name != CHANNEL_SIGNATURE {
            self.asset_downloads.fetch_add(1, Ordering::SeqCst);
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

fn make_updater(root: &Path, channel: Arc<FakeChannel>) -> AiSidecarUpdater {
    AiSidecarUpdater::new(
        root,
        SidecarCompat {
            protocol: 1,
            api_version: 1,
        },
        channel,
        Arc::new(HashVerifier),
    )
}

fn local_fake_sidecar() -> SidecarInstall {
    SidecarInstall {
        version: "1.0.0-local".to_owned(),
        runtime: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        bundle: PathBuf::new(),
        packages: BTreeMap::new(),
    }
}

fn spawn_fake_host(dir: &Path, _install: &SidecarInstall) -> AiSidecarHost {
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

fn base_ports(dir: &Path, counts: Arc<Counts>, with_provider: bool) -> AiFeaturePorts {
    let mut cfg = Config::default();
    if with_provider {
        let p = preset_provider(Preset::OpenRouter, "or", "OpenRouter");
        cfg.providers.push(p);
        cfg.roles.insert(Role::Chat, ModelRef::new("or", "m"));
    }
    let c1 = Arc::clone(&counts);
    let c2 = Arc::clone(&counts);
    let c3 = Arc::clone(&counts);
    let d3 = dir.to_path_buf();
    AiFeaturePorts {
        key_store: Some(Arc::new(move || {
            c1.key_stores.fetch_add(1, Ordering::SeqCst);
            Box::new(CountingKeys {
                counts: Arc::clone(&c1),
            })
        })),
        config_store: Some(Arc::new(move || {
            c2.config_stores.fetch_add(1, Ordering::SeqCst);
            Box::new(FixedConfig { cfg: cfg.clone() })
        })),
        sidecar_host: Some(Arc::new(move |install| {
            c3.sidecar_hosts.fetch_add(1, Ordering::SeqCst);
            spawn_fake_host(&d3, install)
        })),
        local_sidecar: Some(local_fake_sidecar()),
        working_dir: Some(dir.to_path_buf()),
        ..AiFeaturePorts::default()
    }
}

// parity: AiFeaturesTest.AFreshProfileStartsWithAiOffAndNothingBuilt
#[test]
fn fresh_profile_starts_with_ai_off_and_nothing_built() {
    let dir = temp_dir("fresh");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    let mut ports = base_ports(&dir, Arc::clone(&counts), false);
    ports.local_sidecar = None;
    AiFeatures::settle_off_default(&mut settings.lock().unwrap(), &ports);
    assert!(settings.lock().unwrap().boolean(setting_ids::AI_OFF));
    let ai = AiFeatures::new(settings, ports);
    assert!(!ai.on());
    assert_eq!(counts.key_stores.load(Ordering::SeqCst), 0);
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 0);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.AProfileThatNeverSetAiOffKeepsItOnOnlyWithTheComponentOrAProvider
#[test]
fn profile_without_ai_off_keeps_on_only_with_component_or_provider() {
    let dir = temp_dir("settle");
    let counts = Arc::new(Counts::default());
    let s1 = new_settings();
    let p_with_prov = base_ports(&dir, Arc::clone(&counts), true);
    AiFeatures::settle_off_default(&mut s1.lock().unwrap(), &p_with_prov);
    assert!(!s1.lock().unwrap().boolean(setting_ids::AI_OFF));

    let s2 = new_settings();
    let mut p_empty = base_ports(&dir, Arc::clone(&counts), false);
    p_empty.local_sidecar = None;
    AiFeatures::settle_off_default(&mut s2.lock().unwrap(), &p_empty);
    assert!(s2.lock().unwrap().boolean(setting_ids::AI_OFF));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.WithoutAUserFolderNoComponentIsKeptOrFetched
#[test]
fn without_user_folder_no_component_kept_or_fetched() {
    let dir = temp_dir("no-folder");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.local_sidecar = None;
    ports.sidecar_updater = None;
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.on());
    assert!(ai.updater().is_none());
    assert!(ai.runnable().is_none());
    assert!(ai.sidecar_for_action().is_none());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ResettingAiOffTurnsAiOffAtOnceAndTheNextStartSettlesItAgain
#[test]
fn resetting_ai_off_turns_ai_off_and_next_start_settles_again() {
    let dir = temp_dir("reset");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ports = base_ports(&dir, Arc::clone(&counts), true);
    let ai = AiFeatures::new(Arc::clone(&settings), ports);
    assert!(ai.on());
    settings.lock().unwrap().reset(setting_ids::AI_OFF);
    ai.sync_setting(setting_ids::AI_OFF);
    assert!(!ai.on());

    let ports2 = base_ports(&dir, counts, true);
    AiFeatures::settle_off_default(&mut settings.lock().unwrap(), &ports2);
    assert!(!settings.lock().unwrap().boolean(setting_ids::AI_OFF));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.WithAiOffNothingIsBuiltAcrossStartupAndASession
#[test]
fn with_ai_off_nothing_is_built_across_startup_and_session() {
    let dir = temp_dir("off-session");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, true)
        .unwrap();
    let ai = AiFeatures::new(settings, base_ports(&dir, Arc::clone(&counts), true));
    assert!(!ai.on());
    assert!(ai.providers().is_none());
    assert!(ai.requests().is_none());
    assert!(ai.sidecar_for_action().is_none());
    assert!(ai.sidecar_for_mcp().is_none());
    assert_eq!(counts.key_stores.load(Ordering::SeqCst), 0);
    assert_eq!(counts.config_stores.load(Ordering::SeqCst), 0);
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 0);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.WithoutAProviderNoSidecarIsBuiltOrStarted
#[test]
fn without_provider_no_sidecar_is_built_or_started() {
    let dir = temp_dir("no-prov");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ai = AiFeatures::new(settings, base_ports(&dir, Arc::clone(&counts), false));
    assert!(ai.on());
    assert!(ai.sidecar_for_action().is_none());
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 0);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.StartupAndOpeningSettingsDontBuildTheSidecar
#[test]
fn startup_and_opening_settings_dont_build_sidecar() {
    let dir = temp_dir("lazy-start");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ai = AiFeatures::new(settings, base_ports(&dir, Arc::clone(&counts), true));
    assert!(ai.on());
    assert!(!ai.has_sidecar());
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 0);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.TurningAiOffAtRuntimeStopsTheSidecarAndTurningItOnBuildsOnDemand
#[test]
fn turning_ai_off_at_runtime_stops_sidecar_and_on_builds_on_demand() {
    let dir = temp_dir("runtime-toggle");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let ai = AiFeatures::new(
        Arc::clone(&settings),
        base_ports(&dir, Arc::clone(&counts), true),
    );
    assert!(ai.sidecar_for_action().is_some());
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 1);

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, true)
        .unwrap();
    ai.sync_setting(setting_ids::AI_OFF);
    assert!(!ai.on());
    assert!(!ai.has_sidecar());

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    ai.sync_setting(setting_ids::AI_OFF);
    assert!(ai.on());
    assert!(!ai.has_sidecar());
    assert!(ai.sidecar_for_action().is_some());
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 2);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ASidecarStartedForMcpServesAiActionsWithItsRelayAndAgents
#[test]
fn sidecar_started_for_mcp_serves_ai_actions_with_relay_and_agents() {
    let dir = temp_dir("mcp-shares");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let agents_bound = Arc::new(AtomicBool::new(false));
    let ab = Arc::clone(&agents_bound);
    let mut ports = base_ports(&dir, Arc::clone(&counts), false);
    ports.agents = Some(Arc::new(move |_broker, _keys| {
        ab.store(true, Ordering::SeqCst);
    }));
    let ai = AiFeatures::new(settings, ports);
    let mcp_host = ai.sidecar_for_mcp().expect("mcp sidecar");
    let action_host = ai.sidecar_for_action().expect("action reuses same host");
    assert!(mcp_host.is_alive());
    assert!(action_host.is_alive());
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 1);
    assert!(agents_bound.load(Ordering::SeqCst));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.McpClientsReadSkillsOnlyWithTheGrantAndFromTheActiveWindowsProject
#[test]
fn mcp_clients_read_skills_only_with_grant_and_active_project() {
    let dir = temp_dir("mcp-skills");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, true)
        .unwrap();
    let ai = AiFeatures::new(Arc::clone(&settings), base_ports(&dir, counts, true));
    let active_project = Arc::new(Mutex::new("/show-a".to_owned()));
    let proj_c = Arc::clone(&active_project);
    let mcp = AiMcp::new(
        Arc::clone(&settings),
        ai,
        Some(dir.join("mcp.json")),
        Some(Arc::new(move || proj_c.lock().unwrap().clone())),
        false,
    );
    let srv = mcp.server().expect("listening");
    let meta = json!({ "connection": "c1", "client": "Claude" });
    let caller_off = srv.caller_for(&meta, "skills.list").unwrap();
    assert!(!caller_off.skills);

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SKILLS, true)
        .unwrap();
    let caller_on = srv.caller_for(&meta, "skills.list").unwrap();
    assert!(caller_on.skills);
    assert_eq!(caller_on.project.as_deref(), Some("/show-a"));

    *active_project.lock().unwrap() = "/show-b".to_owned();
    let caller_b = srv.caller_for(&meta, "skills.list").unwrap();
    assert_eq!(caller_b.project.as_deref(), Some("/show-b"));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.TheAcpAgentsFoundAndTheUsersOwnAreAddedAgainWhenTheirListChanges
#[test]
fn acp_agents_found_and_users_own_added_again_when_list_changes() {
    let dir = temp_dir("acp-list");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.acp_cli = Some(Arc::new(|cmd| match cmd {
        "opencode" => Some(PathBuf::from("/usr/bin/opencode")),
        "my-acp" => Some(PathBuf::from("/usr/local/bin/my-acp")),
        _ => None,
    }));
    ports.acp_spec = Some(Arc::new(|agent, _lease| {
        Some(acp_agent(
            &agent.program,
            PathBuf::from("/tmp/acp-state"),
            PathBuf::from("/tmp/acp-work"),
            "hikarisub",
            false,
        ))
    }));
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.sidecar_for_action().is_some());
    assert!(ai.agent_broker().unwrap().has_spec("acp:opencode"));
    assert!(!ai.agent_broker().unwrap().has_spec("acp:custom-1"));

    ai.set_custom_agents(&[AcpAgent {
        id: "custom-1".to_owned(),
        name: "My ACP".to_owned(),
        command: "my-acp".to_owned(),
        arguments: String::new(),
        program: String::new(),
    }]);
    assert!(ai.agent_broker().unwrap().has_spec("acp:custom-1"));
    ai.set_custom_agents(&[]);
    assert!(!ai.agent_broker().unwrap().has_spec("acp:custom-1"));
    assert!(ai.agent_broker().unwrap().has_spec("acp:opencode"));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.WithoutFileSandboxingOnlyClaudeIsOfferedAndCodexCantStart
#[test]
fn without_file_sandboxing_only_claude_offered_and_codex_refused() {
    let dir = temp_dir("no-sandbox");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.agent_on_path = Some(Arc::new(|_| true));
    ports.file_sandbox_missing = Some(Arc::new(|| vec!["user namespaces disabled".to_owned()]));
    let ai = AiFeatures::new(settings, ports);
    assert_eq!(ai.offered_agents(), vec!["claude"]);
    assert!(ai.agent_refusal("claude").is_empty());
    assert!(ai.agent_refusal("codex").contains("user namespaces"));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.WithoutAToolsChannelOnlyClaudeIsOfferedAndTheProblemIsAskedOnce
#[test]
fn without_tools_channel_only_claude_offered_and_problem_asked_once() {
    let dir = temp_dir("no-channel");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, Arc::clone(&counts), true);
    ports.agent_on_path = Some(Arc::new(|_| true));
    let tc = Arc::clone(&counts);
    ports.tools_channel_problem = Some(Arc::new(move || {
        tc.tools_checks.fetch_add(1, Ordering::SeqCst);
        "pipe unavailable".to_owned()
    }));
    let ai = AiFeatures::new(settings, ports);
    assert_eq!(ai.offered_agents(), vec!["claude"]);
    assert!(!ai.agent_refusal("codex").is_empty());
    assert!(!ai.agent_refusal("codex").is_empty());
    assert_eq!(counts.tools_checks.load(Ordering::SeqCst), 1);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ACustomAcpAgentInsideAnOpenProjectIsRefused
#[test]
fn custom_acp_agent_inside_open_project_is_refused() {
    let dir = temp_dir("acp-project");
    let proj = dir.join("my-project");
    fs::create_dir_all(&proj).unwrap();
    let rogue = proj.join("evil-acp");
    fs::write(&rogue, b"#!/bin/sh\n").unwrap();
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    let rogue_c = rogue.clone();
    ports.acp_cli = Some(Arc::new(move |cmd| {
        (cmd == "evil-acp").then(|| rogue_c.clone())
    }));
    let ai = AiFeatures::new(settings, ports);
    let proj_c = proj.clone();
    ai.set_project_roots(Arc::new(move || vec![proj_c.clone()]));
    ai.set_custom_agents(&[AcpAgent {
        id: "custom-evil".to_owned(),
        name: "Evil".to_owned(),
        command: "evil-acp".to_owned(),
        arguments: String::new(),
        program: String::new(),
    }]);
    assert!(ai.acp_agents().is_empty());
    assert!(!ai.acp_refusal(&rogue.to_string_lossy()).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.NoMcpListenerUnlessTheUserTurnsItOnAndNeverWithAiOff
#[test]
fn no_mcp_listener_unless_turned_on_and_never_with_ai_off() {
    let dir = temp_dir("mcp-off");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, true)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, true)
        .unwrap();
    let ai = AiFeatures::new(Arc::clone(&settings), base_ports(&dir, counts, true));
    let mcp = AiMcp::new(
        Arc::clone(&settings),
        ai.clone(),
        Some(dir.join("ep.json")),
        None,
        false,
    );
    assert!(mcp.server().is_none());

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, false)
        .unwrap();
    ai.sync_setting(setting_ids::AI_OFF);
    mcp.apply();
    assert!(mcp.server().is_none());

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, true)
        .unwrap();
    mcp.apply();
    assert!(mcp.server().is_some());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.TheMcpTokenAndPortSurviveARestartAndHttpTurnsOffAlone
#[test]
fn mcp_token_and_port_survive_restart_and_http_turns_off_alone() {
    let dir = temp_dir("mcp-persist");
    let ep_file = dir.join("mcp.json");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, true)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_HTTP, true)
        .unwrap();
    let ai = AiFeatures::new(
        Arc::clone(&settings),
        base_ports(&dir, Arc::clone(&counts), true),
    );
    let (token1, port1) = {
        let mcp = AiMcp::new(
            Arc::clone(&settings),
            ai.clone(),
            Some(ep_file.clone()),
            None,
            false,
        );
        let ep = mcp.endpoint();
        assert!(!ep.token.is_empty());
        assert_ne!(ep.port, 0);
        (ep.token, ep.port)
    };
    let saved = read_mcp_endpoint(&ep_file).unwrap();
    assert_eq!(saved.token, token1);
    assert_eq!(saved.port, port1);
    assert!(saved.socket.is_empty());

    let mcp2 = AiMcp::new(Arc::clone(&settings), ai, Some(ep_file), None, false);
    assert_eq!(mcp2.endpoint().token, token1);
    assert_eq!(mcp2.endpoint().port, port1);
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_HTTP, false)
        .unwrap();
    mcp2.apply();
    assert_eq!(mcp2.server().unwrap().http_port(), 0);
    assert!(mcp2.server().is_some());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.CopySetupStartsThisProgramAndGivesJsonOnlyWhileHttpListens
#[test]
fn copy_setup_starts_this_program_and_gives_json_only_while_http_listens() {
    let dir = temp_dir("mcp-setup");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, true)
        .unwrap();
    let ai = AiFeatures::new(Arc::clone(&settings), base_ports(&dir, counts, true));
    let mcp = AiMcp::new(
        Arc::clone(&settings),
        ai,
        Some(dir.join("ep.json")),
        None,
        false,
    );
    let setup_no_http = mcp.setup();
    assert!(setup_no_http.claude_code.contains("--mcp"));
    assert!(setup_no_http.codex.contains("--mcp"));
    assert!(setup_no_http.json.is_empty());

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_HTTP, true)
        .unwrap();
    mcp.apply();
    let setup_http = mcp.setup();
    assert!(setup_http.json.contains("127.0.0.1"));
    assert!(setup_http.json.contains(&mcp.endpoint().token));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ResetTokenSavesANewOneThatTheServerAndTheJsonSetupUse
#[test]
fn reset_token_saves_new_one_used_by_server_and_json_setup() {
    let dir = temp_dir("mcp-reset-tok");
    let ep_file = dir.join("ep.json");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_SERVER, true)
        .unwrap();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_MCP_HTTP, true)
        .unwrap();
    let ai = AiFeatures::new(Arc::clone(&settings), base_ports(&dir, counts, true));
    let mcp = AiMcp::new(
        Arc::clone(&settings),
        ai,
        Some(ep_file.clone()),
        None,
        false,
    );
    let old = mcp.endpoint().token;
    mcp.reset_token();
    let new = mcp.endpoint().token;
    assert_ne!(old, new);
    assert_eq!(read_mcp_endpoint(&ep_file).unwrap().token, new);
    assert_eq!(mcp.server().unwrap().token(), new);
    assert!(mcp.setup().json.contains(&new));
    let _ = McpBridgeClient::open(&mcp.endpoint());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ASidecarThatFailsItsHandshakeRollsBackToThePreviousOne
#[test]
fn sidecar_failing_handshake_rolls_back_to_previous() {
    let dir = temp_dir("rollback");
    let ch = Arc::new(FakeChannel::new());
    ch.publish("1.0.0");
    let root = dir.join("sidecar");
    {
        let mut u = make_updater(&root, Arc::clone(&ch));
        u.install().unwrap();
        ch.publish("1.1.0");
        u.check(true).unwrap();
        assert!(u.switch_to_staged());
        assert_eq!(u.current().unwrap().version, "1.1.0");
    }
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.local_sidecar = None;
    let r_c = root.clone();
    let ch_c = Arc::clone(&ch);
    ports.sidecar_updater = Some(Arc::new(move || make_updater(&r_c, Arc::clone(&ch_c))));
    let rolled = Arc::new(Mutex::new(String::new()));
    let rolled_c = Arc::clone(&rolled);
    ports.report_rollback = Some(Arc::new(move |ver, _reason| {
        *rolled_c.lock().unwrap() = ver.to_owned();
        true
    }));
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.report_sidecar_failure("1.1.0", "handshake"));
    assert_eq!(ai.runnable().unwrap().version, "1.0.0");
    assert_eq!(*rolled.lock().unwrap(), "1.1.0");
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.WithoutAPreviousSidecarAFailingOneKeepsRunning
#[test]
fn without_previous_sidecar_failing_one_keeps_running() {
    let dir = temp_dir("no-prev");
    let ch = Arc::new(FakeChannel::new());
    ch.publish("1.0.0");
    let root = dir.join("sidecar");
    make_updater(&root, Arc::clone(&ch)).install().unwrap();
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.local_sidecar = None;
    let r_c = root.clone();
    let ch_c = Arc::clone(&ch);
    ports.sidecar_updater = Some(Arc::new(move || make_updater(&r_c, Arc::clone(&ch_c))));
    let ai = AiFeatures::new(settings, ports);
    assert!(!ai.report_sidecar_failure("1.0.0", "handshake"));
    assert_eq!(ai.runnable().unwrap().version, "1.0.0");
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ANewSidecarSwitchesInOnlyOnceNothingHasBeenBusyForTheIdleTime
#[test]
fn new_sidecar_switches_in_only_after_idle_time() {
    let dir = temp_dir("idle-switch");
    let ch = Arc::new(FakeChannel::new());
    ch.publish("1.0.0");
    let root = dir.join("sidecar");
    make_updater(&root, Arc::clone(&ch)).install().unwrap();
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.local_sidecar = None;
    ports.timing = AiTiming {
        idle_ms: 200,
        ..AiTiming::default()
    };
    let r_c = root.clone();
    let ch_c = Arc::clone(&ch);
    ports.sidecar_updater = Some(Arc::new(move || make_updater(&r_c, Arc::clone(&ch_c))));
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.sidecar_for_action().is_some());
    let busy = Arc::new(AtomicBool::new(true));
    let busy_c = Arc::clone(&busy);
    ai.add_busy_source(Arc::new(move || busy_c.load(Ordering::SeqCst)));

    ch.publish("1.1.0");
    ai.update_now().unwrap();
    let now = Instant::now();
    assert!(!ai.poll_idle_switch(now + Duration::from_secs(1)));
    assert_eq!(ai.runnable().unwrap().version, "1.0.0");

    busy.store(false, Ordering::SeqCst);
    assert!(!ai.poll_idle_switch(now + Duration::from_secs(1) + Duration::from_millis(50)));
    assert!(ai.poll_idle_switch(now + Duration::from_secs(2)));
    assert_eq!(ai.runnable().unwrap().version, "1.1.0");
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.OneSidecarServesEveryRequestAcrossChecksThatFindNothingNew
#[test]
fn one_sidecar_serves_every_request_across_no_op_checks() {
    let dir = temp_dir("noop-check");
    let ch = Arc::new(FakeChannel::new());
    ch.publish("1.0.0");
    let root = dir.join("sidecar");
    make_updater(&root, Arc::clone(&ch)).install().unwrap();
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, Arc::clone(&counts), true);
    ports.local_sidecar = None;
    let r_c = root.clone();
    let ch_c = Arc::clone(&ch);
    ports.sidecar_updater = Some(Arc::new(move || make_updater(&r_c, Arc::clone(&ch_c))));
    let ai = AiFeatures::new(settings, ports);
    let h1 = ai.sidecar_for_action().unwrap();
    ai.check_now().unwrap();
    assert!(!ai.poll_idle_switch(Instant::now() + Duration::from_secs(600)));
    let h2 = ai.sidecar_for_action().unwrap();
    assert!(h1.is_alive());
    assert!(h2.is_alive());
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 1);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.AComponentFirstInstalledByUpdateNowIsCheckedHourlyFromThen
#[test]
fn component_first_installed_by_update_now_is_checked_hourly() {
    let dir = temp_dir("first-update");
    let ch = Arc::new(FakeChannel::new());
    ch.publish("1.0.0");
    let root = dir.join("sidecar");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.local_sidecar = None;
    let r_c = root.clone();
    let ch_c = Arc::clone(&ch);
    ports.sidecar_updater = Some(Arc::new(move || make_updater(&r_c, Arc::clone(&ch_c))));
    let ai = AiFeatures::new(settings, ports);
    assert!(!ai.check_timer_active());
    ai.update_now().unwrap();
    assert_eq!(ai.runnable().unwrap().version, "1.0.0");
    assert!(ai.check_timer_active());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ThePolicyKeepsChecksButNeverDownloads
#[test]
fn policy_keeps_checks_but_never_downloads() {
    let dir = temp_dir("policy-no-dl");
    let ch = Arc::new(FakeChannel::new());
    ch.publish("1.0.0");
    let root = dir.join("sidecar");
    make_updater(&root, Arc::clone(&ch)).install().unwrap();
    ch.publish("1.1.0");
    let before_dl = ch.asset_downloads.load(Ordering::SeqCst);

    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    ports.local_sidecar = None;
    ports.auto_update_off_by_policy = Some(Arc::new(|| true));
    let r_c = root.clone();
    let ch_c = Arc::clone(&ch);
    ports.sidecar_updater = Some(Arc::new(move || make_updater(&r_c, Arc::clone(&ch_c))));
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.auto_update_off_by_policy());
    assert!(!ai.auto_update());
    ai.check_now().unwrap();
    assert_eq!(ch.asset_downloads.load(Ordering::SeqCst), before_dl);
    assert_eq!(ai.updater().unwrap().lock().unwrap().available(), "1.1.0");
    assert!(ai.updater().unwrap().lock().unwrap().staged().is_none());
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.ThePanelFindsAnAgentWhereExternalAgentsFindsIt
#[test]
fn panel_finds_agent_where_external_agents_finds_it() {
    let dir = temp_dir("panel-agent");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(windows)]
    let claude = bin.join("claude.cmd");
    #[cfg(not(windows))]
    let claude = bin.join("claude");
    #[cfg(windows)]
    fs::write(&claude, "@echo 2.1.322\r\n").unwrap();
    #[cfg(not(windows))]
    fs::write(&claude, "#!/bin/sh\necho 2.1.322\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path_str = bin.to_string_lossy().into_owned();
    let (found_cli, _) = find_agent_cli("claude", &[path_str.as_str()]);
    assert!(!found_cli.is_empty());
    let (missing_cli, _) = find_agent_cli("codex", &[path_str.as_str()]);
    assert!(missing_cli.is_empty());

    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, counts, true);
    let ps = path_str.clone();
    ports.agent_on_path = Some(Arc::new(move |name| {
        !find_agent_cli(name, &[ps.as_str()]).0.is_empty()
    }));
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.agent_found("claude"));
    assert!(!ai.agent_found("codex"));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiFeaturesTest.AgentDiscoveryIsCachedAcrossRepeatedReads
#[test]
fn agent_discovery_is_cached_across_repeated_reads() {
    let dir = temp_dir("cache-discovery");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, Arc::clone(&counts), true);
    let c = Arc::clone(&counts);
    ports.agent_on_path = Some(Arc::new(move |name| {
        if name == "claude" {
            c.agent_lists.fetch_add(1, Ordering::SeqCst);
        }
        name == "claude"
    }));
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.agent_found("claude"));
    assert!(ai.agent_found("claude"));
    assert!(ai.agent_found("claude"));
    assert_eq!(counts.agent_lists.load(Ordering::SeqCst), 1);
    ai.refresh_agents();
    assert_eq!(counts.agent_lists.load(Ordering::SeqCst), 2);
    let _ = fs::remove_dir_all(&dir);
}
