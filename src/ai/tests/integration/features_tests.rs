#![forbid(unsafe_code)]

use crate::mcp_clients_tests::start_mcp_server;
use hikari_ai::broker::{AGENT_START, AgentSpec, custom_acp_agent};
use hikari_ai::cli::find_agent_cli;
use hikari_ai::features::{AcpAgent, AiFeaturePorts, AiFeatures, AiMcp, AiSettingsStore};
use hikari_ai::mcp_clients::McpServerEntry;
use hikari_ai::mcp_server::{McpBridgeClient, read_mcp_endpoint};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, ModelRef, Preset, Role, preset_provider,
};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::updater::SidecarInstall;
use hikari_ai::{AiApiHost, ApiCaller, ApiError};
use hikari_settings::{MemoryStorage, ids as setting_ids};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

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
            Some(spawn_fake_host(&d3, install))
        })),
        local_sidecar: Some(local_fake_sidecar()),
        working_dir: Some(dir.to_path_buf()),
        ..AiFeaturePorts::default()
    }
}

#[test]
fn fresh_profile_starts_with_ai_off_and_nothing_built() {
    let dir = temp_dir("fresh");
    let counts = Arc::new(Counts::default());
    let settings = new_settings();
    let mut ports = base_ports(&dir, Arc::clone(&counts), false);
    ports.local_sidecar = None;
    assert!(!AiFeatures::settle_off_default(
        &mut settings.lock().unwrap(),
        &ports
    ));
    assert!(settings.lock().unwrap().boolean(setting_ids::AI_OFF));
    let ai = AiFeatures::new(settings, ports);
    assert!(!ai.on());
    assert_eq!(counts.key_stores.load(Ordering::SeqCst), 0);
    assert_eq!(counts.sidecar_hosts.load(Ordering::SeqCst), 0);
    let _ = fs::remove_dir_all(&dir);
}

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

#[test]
fn callers_racing_to_start_the_sidecar_share_one_live_host() {
    let dir = temp_dir("race");
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mut ports = base_ports(&dir, Arc::new(Counts::default()), true);
    let build = ports.sidecar_host.take().unwrap();
    let both_building = Barrier::new(2);
    ports.sidecar_host = Some(Arc::new(move |install| {
        both_building.wait();
        build(install)
    }));
    let ai = AiFeatures::new(settings, ports);
    let hosts = [ai.clone(), ai.clone()]
        .map(|ai| std::thread::spawn(move || ai.ensure_sidecar().unwrap()))
        .map(|starting| starting.join().unwrap());
    assert!(hosts.iter().all(|host| host.is_alive()));
    assert!(hosts[0].ptr_eq(&hosts[1]));
    drop(ai);
    let _ = fs::remove_dir_all(&dir);
}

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
    let folder = dir.join("agent");
    ports.acp_spec = Some(Arc::new(move |agent, _lease| {
        Some(custom_acp_agent(
            &agent.program,
            Vec::new(),
            &folder,
            "hikarisub",
        ))
    }));
    let ai = AiFeatures::new(Arc::clone(&settings), ports);
    assert!(ai.sidecar_for_action().is_some());
    assert!(ai.agent_broker().unwrap().has_spec("acp:opencode"));
    assert!(!ai.agent_broker().unwrap().has_spec("acp:custom-1"));

    let unknown = r#"{"id":"from a newer version","run":"x"}"#.to_owned();
    let stored = Arc::clone(&settings);
    let stored = || stored.lock().unwrap().list(setting_ids::AI_AGENTS_CUSTOM);
    let rows = vec![unknown.clone()];
    let set = settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AGENTS_CUSTOM, rows);
    set.unwrap();
    ai.save_custom_agent(&AcpAgent {
        id: "custom-1".to_owned(),
        name: "My ACP".to_owned(),
        command: "my-acp".to_owned(),
        ..AcpAgent::default()
    });
    assert!(ai.agent_broker().unwrap().has_spec("acp:custom-1"));
    assert_eq!(stored().len(), 2);
    ai.remove_custom_agent("custom-1");
    assert_eq!(stored(), [unknown]);
    assert!(!ai.agent_broker().unwrap().has_spec("acp:custom-1"));
    assert!(ai.agent_broker().unwrap().has_spec("acp:opencode"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn signing_out_or_quitting_ends_the_agents_and_takes_back_what_they_were_lent() {
    let dir = temp_dir("close");
    let settings = new_settings();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let returned = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&returned);
    let mut ports = base_ports(&dir, Arc::new(Counts::default()), true);
    ports.agents = Some(Arc::new(move |broker, _| {
        let counted = Arc::clone(&counted);
        let spec = AgentSpec {
            program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
            arguments: vec!["agent".to_owned()],
            after: Some(Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            })),
            ..AgentSpec::default()
        };
        broker.register("signed-in", spec);
    }));
    let ai = AiFeatures::new(settings, ports);
    assert!(ai.sidecar_for_action().is_some());
    let broker = ai.agent_broker().unwrap();
    let sign_out = |ai: &AiFeatures| ai.end_agent("signed-in");
    for (times, end) in [
        (1, &sign_out as &dyn Fn(&AiFeatures)),
        (2, &AiFeatures::close as &dyn Fn(&AiFeatures)),
    ] {
        let (started, start) = channel();
        broker.call(
            AGENT_START,
            &json!({ "process": times, "agent": "signed-in" }),
            Box::new(move |answer| started.send(answer).unwrap()),
        );
        start.recv().unwrap().unwrap();
        assert_eq!(broker.running_count(), 1);

        end(&ai);

        assert_eq!(broker.running_count(), 0);
        assert_eq!(returned.load(Ordering::SeqCst), times);
    }
    assert!(ai.agent_broker().is_none());
    let _ = fs::remove_dir_all(&dir);
}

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

#[test]
fn the_users_own_mcp_servers_start_in_the_home_folder() {
    let dir = temp_dir("mcp-home");
    let settings = new_settings();
    let server = McpServerEntry {
        id: "own".to_owned(),
        name: "Own".to_owned(),
        command: env!("CARGO_BIN_EXE_fake_ai_sidecar").to_owned(),
        arguments: vec!["agent".to_owned()],
        ..McpServerEntry::default()
    };
    {
        let mut settings = settings.lock().unwrap();
        settings.set(setting_ids::AI_OFF, false).unwrap();
        let rows = vec![server.to_json().to_string()];
        settings.set(setting_ids::AI_MCP_SERVERS, rows).unwrap();
    }
    let mut ports = base_ports(&dir, Arc::default(), true);
    ports.working_dir = None;
    let ai = AiFeatures::new(settings, ports);
    ai.mcp_clients().unwrap().set_servers(ai.mcp_servers());
    assert!(ai.sidecar_for_action().is_some());
    let (started, printed) = start_mcp_server(&ai.agent_broker().unwrap(), "own", &[]);
    started.unwrap();
    let told = printed.recv_timeout(Duration::from_secs(20)).unwrap();
    let folder = told["started"]["folder"].as_str().unwrap();
    let home = std::env::home_dir().unwrap();
    assert_eq!(
        Path::new(folder).canonicalize().unwrap(),
        home.canonicalize().unwrap()
    );
    let _ = fs::remove_dir_all(&dir);
}
