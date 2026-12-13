use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, TestAppContext};
use hikari_ai::cli::AgentCli;
use hikari_ai::features::{
    AcpAgent, AiFeaturePorts, AiFeatures, AiMcpServers, AiSettingsStore, McpServerForm,
};
use hikari_ai::providers::{Config, ConfigStore, KeyError, KeyStore, Preset, preset_provider};
use hikari_ai::settings_controller::{AiSettingsController, ProviderForm};
use hikari_ai::updater::{
    AiSidecarUpdater, CHANNEL_MANIFEST, CHANNEL_SIGNATURE, ChannelTransport, ChannelVerifier,
    FetchOutcome, SidecarCompat, SidecarInstall, bundle_asset_name, runtime_asset_name,
    sidecar_platform,
};
use hikari_ai_ui::{
    AI_SETTINGS_PAGE_ID, AI_SETTINGS_PAGE_ORDER, AiSettingsPageRegistration, AiSettingsPageView,
    LOW_RIGHTS_WARNING_TEXT,
};
use hikari_settings::{MemoryStorage, ids as setting_ids};
use hikari_shell::{
    SettingsPageId, SettingsPageRegistration as _, SettingsPageRegistry, SettingsPageState,
    set_active_theme,
};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use serde_json::json;

#[derive(Default)]
struct SharedMemoryAi {
    cfg: Config,
    keys: HashMap<String, String>,
}

struct MemConfig(Arc<Mutex<SharedMemoryAi>>);
impl ConfigStore for MemConfig {
    fn load(&self) -> Config {
        self.0.lock().unwrap().cfg.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.0.lock().unwrap().cfg = config.clone();
        true
    }
}

struct MemKeys(Arc<Mutex<SharedMemoryAi>>);
impl KeyStore for MemKeys {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        self.0
            .lock()
            .unwrap()
            .keys
            .get(id)
            .cloned()
            .ok_or(KeyError::NotFound)
    }
    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0
            .lock()
            .unwrap()
            .keys
            .insert(id.to_owned(), key.to_owned());
        Ok(())
    }
    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().keys.remove(id);
        Ok(())
    }
}

fn setup_theme(cx: &mut TestAppContext) {
    let resolved = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    cx.update(|cx| {
        set_active_theme("light", resolved, cx);
    });
}

fn new_settings_on() -> Arc<Mutex<AiSettingsStore>> {
    let s = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
    s.lock().unwrap().set(setting_ids::AI_OFF, false).unwrap();
    s
}

fn base_ports(mem: Arc<Mutex<SharedMemoryAi>>) -> AiFeaturePorts {
    let m1 = Arc::clone(&mem);
    let m2 = Arc::clone(&mem);
    AiFeaturePorts {
        config_store: Some(Arc::new(move || Box::new(MemConfig(Arc::clone(&m1))))),
        key_store: Some(Arc::new(move || Box::new(MemKeys(Arc::clone(&m2))))),
        local_sidecar: Some(SidecarInstall {
            version: "0.0.0-dev".to_owned(),
            runtime: PathBuf::new(),
            bundle: PathBuf::new(),
            packages: Default::default(),
        }),
        ..AiFeaturePorts::default()
    }
}

// parity: ShellTest::settingsAiPageAddsGeminiAndFoldsAwayWhenAiIsOff
#[gpui::test]
fn settings_ai_page_adds_gemini_and_folds_away_when_ai_is_off(cx: &mut TestAppContext) {
    setup_theme(cx);
    let mem = Arc::new(Mutex::new(SharedMemoryAi::default()));
    let settings = new_settings_on();
    let features = AiFeatures::new(Arc::clone(&settings), base_ports(Arc::clone(&mem)));
    let mcp_servers = Arc::new(AiMcpServers::new(Arc::clone(&settings), features.clone()));

    let reg = AiSettingsPageRegistration::new(
        features.clone(),
        Arc::clone(&settings),
        Arc::clone(&mcp_servers),
        None,
    );
    let meta = reg.meta();
    assert_eq!(meta.id, SettingsPageId::new(AI_SETTINGS_PAGE_ID));
    assert_eq!(meta.order, AI_SETTINGS_PAGE_ORDER);
    assert!(meta.supports_project_tab);

    cx.update(|cx| {
        let mut registry = SettingsPageRegistry::new();
        registry.register(reg);
        assert!(registry.get(&SettingsPageId::new("ai")).is_some());
        cx.set_global(registry);
    });

    let page_state = cx.new(|_| SettingsPageState::default());
    let controller = AiSettingsController::new(features.clone());
    let view = cx.new(|cx| {
        AiSettingsPageView::new(
            page_state,
            features,
            settings,
            controller,
            mcp_servers,
            None,
            cx,
        )
    });

    let form = ProviderForm {
        preset: "gemini".to_owned(),
        id: "gemini".to_owned(),
        name: "Gemini".to_owned(),
        key: "AIza-test-key".to_owned(),
        ..ProviderForm::default()
    };

    view.update(cx, |v, cx| {
        assert!(v.ai_on());
        let saved = v.save_provider(&form, cx);
        assert!(saved.is_ok(), "save_provider failed: {saved:?}");
        assert_eq!(v.providers().len(), 1);
        assert_eq!(v.providers()[0].name, "Gemini");

        v.set_ai_on(false, cx);
        assert!(!v.ai_on());
        assert!(v.providers().is_empty());
    });
}

// parity: ShellTest::settingsAiWarnsOnTheRowsOfAgentsThatRunWithLowRights
#[gpui::test]
fn settings_ai_warns_on_rows_of_agents_that_run_with_low_rights(cx: &mut TestAppContext) {
    setup_theme(cx);
    for refused in [false, true] {
        let mem = Arc::new(Mutex::new(SharedMemoryAi::default()));
        let settings = new_settings_on();
        let mut ports = base_ports(mem);
        ports.find_agent = Some(Arc::new(|agent| {
            (
                Some(AgentCli {
                    agent: agent.to_owned(),
                    path: format!("/opt/{agent}/bin/{agent}"),
                    real_path: format!("/opt/{agent}/bin/{agent}"),
                    version: "9.9.9".to_owned(),
                }),
                String::new(),
            )
        }));
        ports.tools_channel_problem = Some(Arc::new(move || {
            if refused {
                "no pipe".to_owned()
            } else {
                String::new()
            }
        }));
        let features = AiFeatures::new(Arc::clone(&settings), ports);
        let mcp_servers = Arc::new(AiMcpServers::new(Arc::clone(&settings), features.clone()));
        let page_state = cx.new(|_| SettingsPageState::default());
        let controller = AiSettingsController::new(features.clone());
        let view = cx.new(|cx| {
            AiSettingsPageView::new(
                page_state,
                features,
                settings,
                controller,
                mcp_servers,
                None,
                cx,
            )
        });
        view.update(cx, |v, cx| {
            v.set_low_rights(true, cx);
            v.controller().check_agents();
            let rows = v.agents();
            let codex = rows.iter().find(|r| r.id == "codex").expect("codex row");
            if refused {
                assert!(!codex.refused.is_empty());
                assert!(v.low_rights_warning_for(codex).is_none());
            } else {
                assert!(codex.refused.is_empty());
                assert_eq!(
                    v.low_rights_warning_for(codex).as_deref(),
                    Some(LOW_RIGHTS_WARNING_TEXT)
                );
            }
        });
    }
}

// parity: ShellTest::settingsAiPageListsTheAcpAgentsAndTheUsersOwn
#[gpui::test]
fn settings_ai_page_lists_acp_agents_and_users_own(cx: &mut TestAppContext) {
    setup_theme(cx);
    let mem = Arc::new(Mutex::new(SharedMemoryAi::default()));
    let settings = new_settings_on();
    let mut ports = base_ports(mem);
    ports.acp_cli = Some(Arc::new(|cmd| {
        matches!(cmd, "opencode" | "agy" | "my-agent")
            .then(|| PathBuf::from(format!("/opt/{cmd}/bin/{cmd}")))
    }));
    let features = AiFeatures::new(Arc::clone(&settings), ports);
    let mcp_servers = Arc::new(AiMcpServers::new(Arc::clone(&settings), features.clone()));
    let page_state = cx.new(|_| SettingsPageState::default());
    let controller = AiSettingsController::new(features.clone());
    let view = cx.new(|cx| {
        AiSettingsPageView::new(
            page_state,
            features,
            settings,
            controller,
            mcp_servers,
            None,
            cx,
        )
    });

    view.update(cx, |v, cx| {
        v.set_custom_acp_agents(
            &[AcpAgent {
                id: "custom-myagent".to_owned(),
                name: "My Agent".to_owned(),
                command: "my-agent".to_owned(),
                arguments: "--acp".to_owned(),
                program: String::new(),
            }],
            cx,
        );
        let listed = v.acp_agents();
        assert!(
            listed
                .iter()
                .any(|a| a.id == "opencode" || a.command == "opencode")
        );
        assert!(
            listed
                .iter()
                .any(|a| a.id == "custom-myagent" && a.arguments == "--acp")
        );
    });
}

// parity: ShellTest::settingsAiMcpServersAreAddedInPlaceWithTheirSecretsInTheKeychain
#[gpui::test]
fn settings_ai_mcp_servers_added_in_place_with_secrets_in_keychain(cx: &mut TestAppContext) {
    setup_theme(cx);
    let mem = Arc::new(Mutex::new(SharedMemoryAi::default()));
    let settings = new_settings_on();
    let features = AiFeatures::new(Arc::clone(&settings), base_ports(Arc::clone(&mem)));
    let mcp_servers = Arc::new(AiMcpServers::new(Arc::clone(&settings), features.clone()));
    let page_state = cx.new(|_| SettingsPageState::default());
    let controller = AiSettingsController::new(features.clone());
    let view = cx.new(|cx| {
        AiSettingsPageView::new(
            page_state,
            features,
            settings,
            controller,
            mcp_servers,
            None,
            cx,
        )
    });

    view.update(cx, |v, cx| {
        assert!(v.mcp_servers().is_empty());
        v.open_mcp_server_form(cx);
        assert!(v.mcp_form_open());

        let missing_cmd = McpServerForm {
            name: "Notes".to_owned(),
            ..McpServerForm::default()
        };
        assert!(v.save_mcp_server(missing_cmd, cx).is_err());
        assert!(!v.mcp_form_error().is_empty());

        let valid = McpServerForm {
            name: "Notes".to_owned(),
            transport: "stdio".to_owned(),
            command: "notes-mcp --stdio".to_owned(),
            environment: "NOTES_TOKEN=secret-123".to_owned(),
            ..McpServerForm::default()
        };
        let id = v.save_mcp_server(valid, cx).expect("save mcp server");
        assert!(!v.mcp_form_open());
        assert_eq!(v.mcp_servers().len(), 1);
        assert_eq!(v.mcp_servers()[0].name, "Notes");

        let stored_keys = mem.lock().unwrap();
        assert!(
            stored_keys
                .keys
                .values()
                .any(|val| val.contains("secret-123")),
            "MCP server secret must be stored in keychain, not settings"
        );
        drop(stored_keys);
        v.remove_mcp_server(&id, cx);
        assert!(v.mcp_servers().is_empty());
    });
}

struct StubFetcher {
    manifest: Vec<u8>,
    sig: Vec<u8>,
}

impl ChannelTransport for StubFetcher {
    fn fetch(
        &self,
        asset_name: &str,
        _etag: Option<&str>,
        _max_bytes: u64,
    ) -> Result<FetchOutcome, String> {
        if asset_name == CHANNEL_MANIFEST {
            Ok(FetchOutcome::Body {
                bytes: self.manifest.clone(),
                etag: Some("v1".to_owned()),
            })
        } else if asset_name == CHANNEL_SIGNATURE {
            Ok(FetchOutcome::Body {
                bytes: self.sig.clone(),
                etag: None,
            })
        } else {
            Err(format!("unexpected download {asset_name}"))
        }
    }
}

struct OkVerifier;
impl ChannelVerifier for OkVerifier {
    fn verify_manifest(&self, _m: &[u8], _s: &[u8], _tag: &str) -> Result<(), String> {
        Ok(())
    }
}

// parity: ShellTest::settingsAiMcpOffersTheAiComponentWithoutAProvider
#[gpui::test]
fn settings_ai_mcp_offers_ai_component_without_provider(cx: &mut TestAppContext) {
    setup_theme(cx);
    let mem = Arc::new(Mutex::new(SharedMemoryAi::default()));
    let settings = new_settings_on();
    let dir = std::env::temp_dir().join(format!("hikari-ai-ui-mcp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let updater_dir = dir.clone();
    let mut ports = base_ports(mem);
    ports.local_sidecar = None;
    ports.sidecar_updater = Some(Arc::new(move || {
        AiSidecarUpdater::new(
            &updater_dir,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            Arc::new(StubFetcher {
                manifest: Vec::new(),
                sig: Vec::new(),
            }),
            Arc::new(OkVerifier),
        )
    }));
    let features = AiFeatures::new(Arc::clone(&settings), ports);
    let mcp_servers = Arc::new(AiMcpServers::new(Arc::clone(&settings), features.clone()));
    let page_state = cx.new(|_| SettingsPageState::default());
    let controller = AiSettingsController::new(features.clone());
    let view = cx.new(|cx| {
        AiSettingsPageView::new(
            page_state,
            features,
            settings,
            controller,
            mcp_servers,
            None,
            cx,
        )
    });

    view.read_with(cx, |v, _| {
        assert!(v.providers().is_empty());
        assert!(v.mcp_offers_component());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: ShellTest::settingsAiAgentsAndComponentsOfferTheirUpdates
#[gpui::test]
fn settings_ai_agents_and_components_offer_updates(cx: &mut TestAppContext) {
    setup_theme(cx);
    let mem = Arc::new(Mutex::new(SharedMemoryAi::default()));
    {
        let mut guard = mem.lock().unwrap();
        let p = preset_provider(Preset::OpenAI, "openai", "OpenAI");
        guard.cfg.providers.push(p);
    }
    let settings = new_settings_on();
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_AUTO_UPDATE, false)
        .unwrap();
    let dir = std::env::temp_dir().join(format!("hikari-ai-ui-upd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let plat = sidecar_platform();
    let sha = "0".repeat(64);
    let runtime_id = "1.4.4-01234567";
    let manifest = serde_json::to_vec(&json!({
        "schema": 1,
        "version": "2.0.0",
        "runtimes": {
            runtime_id: {
                plat: {
                    "name": runtime_asset_name(runtime_id, plat),
                    "size": 1024,
                    "sha256": sha
                }
            }
        },
        "releases": [
            {
                "version": "2.0.0",
                "protocol": 1,
                "required_api": 1,
                "runtime": runtime_id,
                "bundle": {
                    "name": bundle_asset_name("2.0.0"),
                    "size": 1024,
                    "sha256": sha
                }
            }
        ]
    }))
    .unwrap();
    let updater_dir = dir.clone();
    let mut ports = base_ports(mem);
    ports.local_sidecar = None;
    ports.sidecar_updater = Some(Arc::new(move || {
        AiSidecarUpdater::new(
            &updater_dir,
            SidecarCompat {
                protocol: 1,
                api_version: 1,
            },
            Arc::new(StubFetcher {
                manifest: manifest.clone(),
                sig: b"ok".to_vec(),
            }),
            Arc::new(OkVerifier),
        )
    }));
    ports.find_agent = Some(Arc::new(|agent| {
        if agent == "claude" {
            (
                Some(AgentCli {
                    agent: "claude".to_owned(),
                    path: "/opt/claude/bin/claude".to_owned(),
                    real_path: "/opt/claude/bin/claude".to_owned(),
                    version: "1.0.0".to_owned(),
                }),
                String::new(),
            )
        } else {
            (None, String::new())
        }
    }));
    let features = AiFeatures::new(Arc::clone(&settings), ports);
    let mcp_servers = Arc::new(AiMcpServers::new(Arc::clone(&settings), features.clone()));
    let page_state = cx.new(|_| SettingsPageState::default());
    let controller = AiSettingsController::new(features.clone());
    let view = cx.new(|cx| {
        AiSettingsPageView::new(
            page_state,
            features,
            settings,
            controller,
            mcp_servers,
            None,
            cx,
        )
    });

    view.update(cx, |v, _cx| {
        let checked = v.controller().check_components();
        assert!(checked.is_ok(), "check_components failed: {checked:?}");
        assert_eq!(v.components().available, "2.0.0");
        v.controller().check_agents();
        assert!(v.agents().iter().any(|a| a.id == "claude" && a.found));
    });
    let _ = std::fs::remove_dir_all(&dir);
}
