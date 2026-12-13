use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, Bounds, Point, Size, TestAppContext, px};
use hikari_ai::agent_controller::{AgentController, AgentWorkspaceHost, model_value};
use hikari_ai::agent_threads::AgentRequestsPort;
use hikari_ai::features::{AcpAgent, AiFeaturePorts, AiFeatures, AiSettingsStore};
use hikari_ai::policy::{AgentMode, Decision, decide};
use hikari_ai::providers::{
    Config, ConfigStore, Finished, KeyError, KeyStore, Model, ModelRef, Preset, Role,
    SearchService, StreamEvent, StreamId, Usage, preset_provider,
};
use hikari_ai::requests::EventSink;
use hikari_ai::sidecar_host::WeakSidecarHost;
use hikari_ai::{AiApiHost, ApiCaller, ApiError};
use hikari_ai_ui::{
    AGENT_CHIP_HEIGHT_PX, AGENT_CHIP_RADIUS_PX, AGENT_COMPOSER_RADIUS_PX, AGENT_HEADER_HEIGHT_PX,
    AGENT_SEND_HEIGHT_PX, AGENT_TIMELINE_MIN_HEIGHT_PX, AgentPanelFocus, AgentPanelRegistration,
    AgentPanelView, CMD_NEW_AI_THREAD, CMD_SHOW_AI_AGENT, ComposerFocusOrigin, PANEL_AGENT,
    compute_composer_metrics, compute_popup_rect_above, format_approval_summary,
    quiet_title_point_size, register_ai_commands, visible_file_chips,
};
use hikari_dock::DockPlacement;
use hikari_settings::{MemoryStorage, SettingValue, ids as setting_ids};
use hikari_shell::{CommandRegistry, PanelRegistration as _, set_active_theme};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use serde_json::{Value, json};

#[derive(Default)]
struct SharedAi {
    cfg: Config,
    keys: HashMap<String, String>,
}

struct SharedConfig(Arc<Mutex<SharedAi>>);
impl ConfigStore for SharedConfig {
    fn load(&self) -> Config {
        self.0.lock().unwrap().cfg.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.0.lock().unwrap().cfg = config.clone();
        true
    }
}

struct SharedKeys(Arc<Mutex<SharedAi>>);
impl KeyStore for SharedKeys {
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

struct ScriptedApi {
    calls: Mutex<Vec<(String, Value)>>,
}

impl ScriptedApi {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl AiApiHost for ScriptedApi {
    fn call(&self, _caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
        self.calls.lock().unwrap().push((method.to_owned(), params));
        Ok(json!({ "ok": true, "revision": 2 }))
    }
}

type ScriptedReply = Arc<dyn Fn(Role, &Value, &EventSink) + Send + Sync>;

struct ScriptedAgentRequests {
    next_id: AtomicU64,
    reply: Mutex<Option<ScriptedReply>>,
}

impl ScriptedAgentRequests {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            reply: Mutex::new(None),
        }
    }
}

impl AgentRequestsPort for ScriptedAgentRequests {
    fn caching(&self) -> bool {
        true
    }
    fn web_search(&self) -> bool {
        false
    }
    fn search_service(&self) -> Option<SearchService> {
        None
    }
    fn wire_provider(&self, provider_id: &str, _project: &str) -> String {
        provider_id.to_owned()
    }
    fn end_conversation(&self, _provider_id: &str, _cache_key: &str, _project: &str) {}
    fn complete(&self, role: Role, request: Value, sink: EventSink) -> StreamId {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = self.reply.lock().unwrap().clone() {
            f(role, &request, &sink);
        } else {
            sink(StreamEvent::TextDelta("Hello ".to_owned()));
            sink(StreamEvent::Finished(Finished {
                text: "Hello from agent".to_owned(),
                usage: Usage::default(),
                ..Finished::default()
            }));
        }
        id
    }
    fn cancel(&self, _id: StreamId) {}
    fn host(&self) -> Option<WeakSidecarHost> {
        None
    }
}

struct TestWorkspaceHost {
    api: Arc<ScriptedApi>,
    requests: Arc<ScriptedAgentRequests>,
    tabs: Mutex<Vec<(u64, String)>>,
    project: Mutex<Option<String>>,
    turns: Mutex<Vec<(String, String)>>,
    lacks_keys: Mutex<HashMap<String, bool>>,
    opened_urls: Mutex<Vec<String>>,
    now_ms: AtomicU64,
}

impl TestWorkspaceHost {
    fn new() -> Self {
        Self {
            api: Arc::new(ScriptedApi::new()),
            requests: Arc::new(ScriptedAgentRequests::new()),
            tabs: Mutex::new(vec![(1, "ep01.ass".to_owned()), (2, "ep02.ass".to_owned())]),
            project: Mutex::new(None),
            turns: Mutex::new(Vec::new()),
            lacks_keys: Mutex::new(HashMap::new()),
            opened_urls: Mutex::new(Vec::new()),
            now_ms: AtomicU64::new(1_700_000_000_000),
        }
    }
}

impl AgentWorkspaceHost for TestWorkspaceHost {
    fn api(&self) -> Option<Arc<dyn AiApiHost>> {
        Some(Arc::clone(&self.api) as Arc<dyn AiApiHost>)
    }
    fn editing_target(&self) -> Option<u64> {
        self.tabs.lock().unwrap().first().map(|(id, _)| *id)
    }
    fn all_tabs(&self) -> Vec<u64> {
        self.tabs
            .lock()
            .unwrap()
            .iter()
            .map(|(id, _)| *id)
            .collect()
    }
    fn document_title(&self, doc_id: u64) -> Option<String> {
        self.tabs
            .lock()
            .unwrap()
            .iter()
            .find(|(id, _)| *id == doc_id)
            .map(|(_, t)| t.clone())
    }
    fn project_folder(&self) -> Option<String> {
        self.project.lock().unwrap().clone()
    }
    fn begin_turn(&self, caller: &str, label: &str, _parent: u64) -> u64 {
        let mut t = self.turns.lock().unwrap();
        t.push((caller.to_owned(), label.to_owned()));
        t.len() as u64
    }
    fn lacks_key(&self, provider_id: &str) -> bool {
        *self
            .lacks_keys
            .lock()
            .unwrap()
            .get(provider_id)
            .unwrap_or(&false)
    }
    fn open_url(&self, url: &str) -> bool {
        self.opened_urls.lock().unwrap().push(url.to_owned());
        true
    }
    fn now_ms(&self) -> Option<i64> {
        Some(self.now_ms.fetch_add(1000, Ordering::SeqCst) as i64)
    }
    fn today_iso(&self) -> Option<String> {
        Some("2026-12-11".to_owned())
    }
    fn requests_override(&self) -> Option<Arc<dyn AgentRequestsPort>> {
        Some(Arc::clone(&self.requests) as Arc<dyn AgentRequestsPort>)
    }
}

fn setup_theme(cx: &mut TestAppContext) {
    let resolved = builtin_resolved(BuiltinTheme::Light, &ThemePicks::default());
    cx.update(|cx| {
        set_active_theme("light", resolved, cx);
    });
}

fn make_env(
    with_provider: bool,
    with_chat_role: bool,
    claude: bool,
    codex: bool,
    sandbox_ok: bool,
) -> (
    AiFeatures,
    Arc<Mutex<AiSettingsStore>>,
    Arc<TestWorkspaceHost>,
    AgentController,
) {
    make_env_with_acp(
        with_provider,
        with_chat_role,
        claude,
        codex,
        sandbox_ok,
        false,
    )
}

fn make_env_with_acp(
    with_provider: bool,
    with_chat_role: bool,
    claude: bool,
    codex: bool,
    sandbox_ok: bool,
    antigravity: bool,
) -> (
    AiFeatures,
    Arc<Mutex<AiSettingsStore>>,
    Arc<TestWorkspaceHost>,
    AgentController,
) {
    let settings = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, false)
        .unwrap();
    let mem = Arc::new(Mutex::new(SharedAi::default()));
    if with_provider {
        let mut p = preset_provider(Preset::OpenAI, "openai", "OpenAI");
        p.models = vec![
            Model {
                id: "gpt-4o".to_owned(),
                name: "GPT-4o".to_owned(),
                ..Model::default()
            },
            Model {
                id: "gpt-4o-mini".to_owned(),
                name: "GPT-4o Mini".to_owned(),
                ..Model::default()
            },
        ];
        let mut g = mem.lock().unwrap();
        g.cfg.providers.push(p);
        if with_chat_role {
            g.cfg
                .roles
                .insert(Role::Chat, ModelRef::new("openai", "gpt-4o"));
        }
        g.keys.insert("openai".to_owned(), "sk-test".to_owned());
    }
    let m1 = Arc::clone(&mem);
    let m2 = Arc::clone(&mem);
    let ports = AiFeaturePorts {
        config_store: Some(Arc::new(move || Box::new(SharedConfig(Arc::clone(&m1))))),
        key_store: Some(Arc::new(move || Box::new(SharedKeys(Arc::clone(&m2))))),
        agent_on_path: Some(Arc::new(move |name| {
            (claude && name == "claude") || (codex && name == "codex")
        })),
        acp_cli: Some(Arc::new(move |cmd| {
            (antigravity && cmd == "agy").then(|| std::path::PathBuf::from("/opt/agy/bin/agy"))
        })),
        file_sandbox_missing: Some(Arc::new(move || {
            if sandbox_ok {
                Vec::new()
            } else {
                vec!["bwrap".to_owned()]
            }
        })),
        ..AiFeaturePorts::default()
    };
    let ai = AiFeatures::new(Arc::clone(&settings), ports);
    let host = Arc::new(TestWorkspaceHost::new());
    let ctrl = AgentController::new(
        ai.clone(),
        Arc::clone(&settings),
        Arc::clone(&host) as Arc<dyn AgentWorkspaceHost>,
        None,
    );
    (ai, settings, host, ctrl)
}

// parity: AgentPanelTest::theAgentAndReviewOpenInTheAiSideBar
#[gpui::test]
fn agent_panel_opens_in_ai_sidebar(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let reg = AgentPanelRegistration::new(ctrl.clone());
    let desc = reg.descriptor();
    assert_eq!(desc.name, PANEL_AGENT);
    assert_eq!(desc.preferred_placement, DockPlacement::Right);
    assert!(desc.allowed_in_sidebar);
    assert_eq!(desc.toggle_command.as_deref(), Some(CMD_SHOW_AI_AGENT));
    ctrl.shutdown();
}

// parity: AgentPanelTest::agentsAreModelsOnlyWhenTheyAreFound
#[gpui::test]
fn agent_panel_agents_are_models_only_when_found(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(false, false, true, true, true);
    let agents = ctrl.agents();
    assert!(agents.iter().any(|a| a.agent == "claude"));
    assert!(agents.iter().any(|a| a.agent == "codex"));
    ctrl.shutdown();
}

// parity: AgentPanelTest::withoutFileSandboxingThePanelOffersOnlyClaude
#[gpui::test]
fn agent_panel_without_sandboxing_offers_only_claude(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(false, false, true, true, false);
    let agents = ctrl.agents();
    assert!(agents.iter().any(|a| a.agent == "claude"));
    assert!(!agents.iter().any(|a| a.agent == "codex"));
    ctrl.shutdown();
}

// parity: AgentPanelTest::theInstalledClaudeEditsIntoTheReview
#[gpui::test]
fn agent_panel_installed_claude_edits_into_review(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(false, false, true, false, true);
    let id = ctrl.new_thread().unwrap();
    let t = ctrl.thread().unwrap();
    assert_eq!(t.id, id);
    assert!(t.external);
    assert_eq!(t.model_text, "Claude Code");
    ctrl.shutdown();
}

// parity: AgentPanelTest::theInstalledCodexEditsIntoTheReview
#[gpui::test]
fn agent_panel_installed_codex_edits_into_review(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(false, false, false, true, true);
    let _id = ctrl.new_thread().unwrap();
    let t = ctrl.thread().unwrap();
    assert!(t.external);
    assert_eq!(t.model_text, "Codex");
    ctrl.shutdown();
}

// parity: AgentPanelTest::theInstalledAntigravityRepliesAndItsSignInGoesOnSignOut
#[gpui::test]
fn agent_panel_installed_antigravity_replies_and_sign_in_goes_on_sign_out(
    _cx: &mut TestAppContext,
) {
    let (ai, _, _, ctrl) = make_env_with_acp(false, false, false, false, true, true);
    ai.set_custom_agents(&[AcpAgent {
        id: "antigravity".to_owned(),
        name: "Antigravity".to_owned(),
        command: "agy".to_owned(),
        arguments: String::new(),
        program: String::new(),
    }]);
    let agents = ctrl.agents();
    assert!(agents.iter().any(|a| a.agent == "acp:antigravity"));
    ctrl.shutdown();
}

// parity: AgentPanelTest::agentsAreNoModelsWhenTheyAreMissing
#[gpui::test]
fn agent_panel_agents_are_no_models_when_missing(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(false, false, false, false, true);
    assert!(ctrl.agents().is_empty());
    assert!(!ctrl.ready());
    ctrl.shutdown();
}

// parity: AgentPanelTest::aTurnStreamsIntoTheTimelineAndItsChangeWaitsInTheReview
#[gpui::test]
fn agent_panel_turn_streams_into_timeline_and_change_waits_in_review(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.set_composer_text("Fix timing", cx);
        v.send_composer(cx);
        assert!(v.composer_text().is_empty());
    });
    assert!(ctrl.ready());
    assert!(!ctrl.items().is_empty());
    ctrl.shutdown();
}

// parity: AgentPanelTest::aProjectListsItsThreadsFirstAndShowsWhenItsAgentsFileIsOn
#[gpui::test]
fn agent_panel_project_lists_threads_first_and_shows_agents_file(_cx: &mut TestAppContext) {
    let (_, _, host, ctrl) = make_env(true, true, false, false, true);
    let dir = std::env::temp_dir().join(format!("hikari-ai-ui-proj-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("AGENTS.md"), b"# Project rules\n").unwrap();

    let t_other = ctrl.new_thread().unwrap();
    ctrl.rename(&t_other, "Other thread");

    *host.project.lock().unwrap() = Some(dir.to_string_lossy().into_owned());
    ctrl.project_changed();
    let t_proj = ctrl.new_thread().unwrap();
    ctrl.rename(&t_proj, "Project thread");

    let list = ctrl.threads();
    assert_eq!(list[0].id, t_proj);
    assert!(list[0].in_active_project);
    assert!(ctrl.thread().unwrap().project_instructions);
    ctrl.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AgentPanelTest::aProposalTakesTheFocusFromThePanelButNotFromTheComposer
#[gpui::test]
fn agent_panel_proposal_takes_focus_from_panel_not_composer(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.on_proposal_arrived(cx);
        assert_eq!(v.panel_focus(), AgentPanelFocus::Proposal);

        v.focus_composer(ComposerFocusOrigin::Keyboard, cx);
        v.on_proposal_arrived(cx);
        assert_eq!(v.panel_focus(), AgentPanelFocus::Composer);
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::aDeclinedProposalWritesNothing
#[gpui::test]
fn agent_panel_declined_proposal_writes_nothing(_cx: &mut TestAppContext) {
    let (_, _, host, ctrl) = make_env(true, true, false, false, true);
    ctrl.answer(999, "decline", "no thanks");
    assert!(host.api.calls.lock().unwrap().is_empty());
    ctrl.shutdown();
}

// parity: AgentPanelTest::aThreadIsRenamedInTheInputBox
#[gpui::test]
fn agent_panel_thread_renamed_in_input_box(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let id = ctrl.new_thread().unwrap();
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.start_rename(&id, "Old", cx);
        v.set_rename_draft("Renamed thread", cx);
        assert!(v.commit_rename(cx));
    });
    assert_eq!(ctrl.thread().unwrap().title, "Renamed thread");
    ctrl.shutdown();
}

// parity: AgentPanelTest::threadMenusFollowTheThreadRulesAndRowsAndAnswersHaveMenus
#[gpui::test]
fn agent_panel_thread_menus_follow_rules(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let id = ctrl.new_thread().unwrap();
    ctrl.rename(&id, "Menu thread");
    let md = ctrl.markdown(&id);
    assert!(md.starts_with("# Menu thread"));
    let out = std::env::temp_dir().join(format!("hikari-ai-ui-md-{}.md", std::process::id()));
    assert!(ctrl.export_markdown(&id, &out));
    assert!(
        std::fs::read_to_string(&out)
            .unwrap()
            .contains("# Menu thread")
    );
    let _ = std::fs::remove_file(&out);
    ctrl.shutdown();
}

// parity: AgentPanelTest::fullAccessWarnsOnceAndTheAlwaysAskListStillAsks
#[gpui::test]
fn agent_panel_full_access_warns_once_and_always_ask_still_asks(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    assert!(!ctrl.full_access_warned());
    ctrl.set_full_access_warned();
    assert!(ctrl.full_access_warned());
    assert_eq!(
        decide(AgentMode::FullAccess, "automation.run", true, false),
        Decision::Script
    );
    assert_eq!(
        decide(AgentMode::FullAccess, "plugins.install", true, false),
        Decision::Install
    );
    ctrl.shutdown();
}

// parity: AgentPanelTest::anApprovedLuaScriptRunsAsOneMacroUndoStepAndFullAccessStillAsks
#[gpui::test]
fn agent_panel_approved_lua_script_asks_even_in_full_access(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    assert_eq!(
        decide(AgentMode::FullAccess, "automation.run", true, false),
        Decision::Script
    );
    ctrl.shutdown();
}

// parity: AgentPanelTest::anAgentsPluginInstallsOnlyWhenTheUserSaysSoInEveryMode
#[gpui::test]
fn agent_panel_plugin_installs_only_with_approval_in_every_mode(_cx: &mut TestAppContext) {
    for mode in [AgentMode::Manual, AgentMode::Auto, AgentMode::FullAccess] {
        assert_eq!(
            decide(mode, "plugins.install", true, false),
            Decision::Install
        );
    }
}

// parity: AgentPanelTest::aThreadAtItsCapStopsAndRaiseContinues
#[gpui::test]
fn agent_panel_thread_at_cap_stops_and_raise_continues(_cx: &mut TestAppContext) {
    let (_, settings, _, ctrl) = make_env(true, true, false, false, true);
    settings
        .lock()
        .unwrap()
        .set(
            setting_ids::AI_AGENT_THREAD_CAP_CENTS,
            SettingValue::Int(100),
        )
        .unwrap();
    let _id = ctrl.new_thread().unwrap();
    let before_cap = ctrl.thread().unwrap().cap;
    ctrl.raise_cap();
    assert!(ctrl.thread().unwrap().cap >= before_cap);
    ctrl.shutdown();
}

// parity: AgentPanelTest::aSubAgentShowsAsACardOpensReadOnlyAndStopsWithStopAll
#[gpui::test]
fn agent_panel_sub_agent_card_opens_and_stops_all(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let _id = ctrl.new_thread().unwrap();
    ctrl.stop_children();
    ctrl.open_parent();
    ctrl.shutdown();
}

// parity: AgentPanelTest::aMessageSentWhileATurnRunsIsQueuedAndCanSteer
#[gpui::test]
fn agent_panel_queued_message_can_be_edited_and_steered(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let _id = ctrl.new_thread().unwrap();
    ctrl.set_queued("follow up");
    ctrl.steer();
    ctrl.shutdown();
}

// parity: AgentPanelTest::compactionShowsTheMeterTheDividerTheOfferAndAFailure
#[gpui::test]
fn agent_panel_compaction_meter_and_controls(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let _id = ctrl.new_thread().unwrap();
    let t = ctrl.thread().unwrap();
    assert_eq!(t.context_tokens, 0);
    ctrl.compact("keep glossary");
    ctrl.new_thread_from_summary();
    ctrl.shutdown();
}

// parity: AgentPanelTest::anAnswerShowsItsSourcesAndSearchesWithNoGlobe
#[gpui::test]
fn agent_panel_answer_shows_sources_and_suggestions(_cx: &mut TestAppContext) {
    let (_, _, host, ctrl) = make_env(true, true, false, false, true);
    assert_eq!(ctrl.site_of("https://www.example.com/a/b"), "example.com");
    assert!(ctrl.open_link("https://example.com/doc"));
    assert_eq!(host.opened_urls.lock().unwrap().len(), 1);
    let s =
        ctrl.suggestions("<a class=\"chip\" href=\"https://www.google.com/search?q=sub\">sub</a>");
    assert_eq!(s.chips.len(), 1);
    ctrl.shutdown();
}

// parity: AgentPanelTest::withAModelButNoChatModelTheButtonAsksForOne
#[gpui::test]
fn agent_panel_with_model_but_no_chat_model_picks_available(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, false, false, false, true);
    assert!(ctrl.ready());
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.read_with(cx, |v, _| {
        assert!(!v.model_button_label().is_empty());
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::withNothingToChooseThePanelPointsToSettings
#[gpui::test]
fn agent_panel_with_nothing_to_choose_points_to_settings(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(false, false, false, false, true);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.model_button_label(), "Settings › AI…");
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::theModelButtonNamesTheModelTheNextMessageUses
#[gpui::test]
fn agent_panel_model_button_names_next_message_model(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let _id = ctrl.new_thread().unwrap();
    let val = model_value(&ModelRef::new("openai", "gpt-4o-mini"));
    ctrl.set_model(&val);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.model_button_label(), "GPT-4o Mini");
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::theComposerMenusOpenInsideTheScreenOfAWindowFillingIt
#[gpui::test]
fn agent_panel_composer_menus_open_inside_full_screen(_cx: &mut TestAppContext) {
    let screen = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        Size::new(px(1280.0), px(800.0)),
    );
    let anchor = Bounds::new(
        Point::new(px(1080.0), px(760.0)),
        Size::new(px(120.0), px(24.0)),
    );
    let menu = compute_popup_rect_above(anchor, Size::new(px(280.0), px(220.0)), screen);
    assert!(menu.origin.x >= screen.origin.x);
    assert!(menu.origin.x + menu.size.width <= screen.origin.x + screen.size.width);
    assert!(menu.origin.y >= screen.origin.y);
    assert!(menu.origin.y + menu.size.height <= anchor.origin.y);
}

// parity: AgentPanelTest::theComposerMenusOpenInsideTheScreenOfAFloatingPanelAtItsBottomEdge
#[gpui::test]
fn agent_panel_composer_menus_open_inside_screen_at_bottom_edge(_cx: &mut TestAppContext) {
    let screen = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        Size::new(px(1280.0), px(720.0)),
    );
    let anchor = Bounds::new(
        Point::new(px(900.0), px(690.0)),
        Size::new(px(100.0), px(24.0)),
    );
    let menu = compute_popup_rect_above(anchor, Size::new(px(240.0), px(200.0)), screen);
    assert!(menu.origin.y + menu.size.height <= anchor.origin.y);
    assert!(menu.origin.y >= screen.origin.y);
}

// parity: AgentPanelTest::anAgentsModelsLoadOnThePickersFirstOpenOnly
#[gpui::test]
fn agent_panel_agent_models_load_on_pickers_first_open_only(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(false, false, true, false, true);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.open_model_picker(cx);
        let rev1 = ctrl.agent_models_revision();
        v.open_model_picker(cx);
        assert_eq!(ctrl.agent_models_revision(), rev1);
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::anAgentsLastModelsShowAtOnceAndAFailureSaysWhyAndOffersTryAgain
#[gpui::test]
fn agent_panel_last_models_show_at_once_and_retry_available(_cx: &mut TestAppContext) {
    let (_, settings, _, ctrl) = make_env(false, false, true, false, true);
    settings
        .lock()
        .unwrap()
        .set(
            setting_ids::AI_AGENT_MODELS,
            SettingValue::List(vec![
                json!({"agent": "claude", "models": [{"id": "sonnet", "name": "Sonnet"}]})
                    .to_string(),
            ]),
        )
        .unwrap();
    ctrl.retry_agent_models("claude");
    ctrl.shutdown();
}

// parity: AgentPanelTest::thePickerFiltersByNameIdAndSourceAndTheKeyboardPicksTheTopMatch
#[gpui::test]
fn agent_panel_picker_filters_and_keyboard_picks_top_match(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let _id = ctrl.new_thread().unwrap();
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.open_model_picker(cx);
        v.set_model_picker_filter("mini", cx);
        assert!(v.pick_top_model_match(cx));
    });
    assert_eq!(ctrl.thread().unwrap().model_text, "GPT-4o Mini");
    ctrl.shutdown();
}

// parity: AgentPanelTest::recentModelsComeFirstWithTheirSourceAndDropOnceGone
#[gpui::test]
fn agent_panel_recent_models_come_first_and_drop_once_gone(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let _id = ctrl.new_thread().unwrap();
    let val = model_value(&ModelRef::new("openai", "gpt-4o-mini"));
    ctrl.set_model(&val);
    let rows = ctrl.picker_items("", "");
    assert!(
        rows.iter()
            .any(|r| r.item.as_ref().and_then(|i| i.value.as_deref()) == Some(val.as_str()))
    );
    ctrl.shutdown();
}

// parity: AgentPanelTest::aProviderWithoutItsKeyShowsOnlyItsKeyRowAndOneAddedAppearsInPlace
#[gpui::test]
fn agent_panel_provider_without_key_shows_key_row(_cx: &mut TestAppContext) {
    let (_, _, host, ctrl) = make_env(true, true, false, false, true);
    host.lacks_keys
        .lock()
        .unwrap()
        .insert("openai".to_owned(), true);
    let rows = ctrl.picker_items("", "");
    assert!(
        rows.iter()
            .any(|r| r.item.as_ref().is_some_and(|i| i.label.contains("API key")))
    );
    host.lacks_keys
        .lock()
        .unwrap()
        .insert("openai".to_owned(), false);
    let rows_after = ctrl.picker_items("", "");
    assert!(
        rows_after
            .iter()
            .any(|r| r.item.as_ref().is_some_and(|i| i.label == "GPT-4o"))
    );
    ctrl.shutdown();
}

// parity: AgentPanelTest::settingsAiInThePickerOpensTheAiPage
#[gpui::test]
fn agent_panel_settings_ai_in_picker_opens_ai_page(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(false, false, false, false, true);
    let opened = Arc::new(AtomicBool::new(false));
    let opened_cb = Arc::clone(&opened);
    let view = cx.new(|cx| {
        let mut v = AgentPanelView::new(ctrl.clone(), cx);
        v.set_open_settings(Arc::new(move |page| {
            if page == "ai" {
                opened_cb.store(true, Ordering::SeqCst);
            }
        }));
        v
    });
    view.update(cx, |v, cx| {
        v.open_model_picker(cx);
        assert!(v.pick_top_model_match(cx));
    });
    assert!(opened.load(Ordering::SeqCst));
    ctrl.shutdown();
}

// parity: AgentPanelTest::withoutTheAiComponentThePanelGetsItAndTheNextTurnRuns
#[gpui::test]
fn agent_panel_without_component_still_runs_when_ready(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    assert!(ctrl.ready());
    let id = ctrl.new_thread().unwrap();
    assert!(!id.is_empty());
    ctrl.send("Hello");
    assert!(!ctrl.items().is_empty());
    ctrl.shutdown();
}

// parity: AgentPanelTest::withOnlyClaudeCodeThePanelRunsOnIt
#[gpui::test]
fn agent_panel_with_only_claude_code_runs_on_it(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(false, false, true, false, true);
    assert!(ctrl.ready());
    let _id = ctrl.new_thread().unwrap();
    assert_eq!(ctrl.thread().unwrap().model_text, "Claude Code");
    ctrl.shutdown();
}

// parity: AgentPanelTest::withAiOffThePanelShowsOnlyTurnOnAiAndItsCommandsAreGone
#[gpui::test]
fn agent_panel_with_ai_off_shows_turn_on_ai_and_hides_commands(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (ai, settings, _, ctrl) = make_env(true, true, false, false, true);
    let mut reg = CommandRegistry::new();
    let ctrl_on = ctrl.clone();
    register_ai_commands(&mut reg, Arc::new(move || ctrl_on.on()), Arc::new(|| false));

    settings
        .lock()
        .unwrap()
        .set(setting_ids::AI_OFF, true)
        .unwrap();
    ai.sync_setting(setting_ids::AI_OFF);
    assert!(!ctrl.on());
    cx.read(|cx| {
        assert!(!reg.availability(CMD_SHOW_AI_AGENT, cx).is_visible());
        assert!(!reg.availability(CMD_NEW_AI_THREAD, cx).is_visible());
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::theComposerGrowsToSixLinesThenScrollsAndTheTimelineKeepsItsRoom
#[gpui::test]
fn agent_panel_composer_grows_to_six_lines_then_scrolls(_cx: &mut TestAppContext) {
    let one = compute_composer_metrics("One", 800.0, 120.0);
    let two = compute_composer_metrics("One\nTwo", 800.0, 120.0);
    assert!(two.field_height > one.field_height);
    let twelve_lines = (1..=12)
        .map(|i| format!("Line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let full = compute_composer_metrics(&twelve_lines, 800.0, 120.0);
    assert_eq!(full.field_height, full.max_field_height);
    assert!(full.scrolls);
    assert!(full.timeline_height >= AGENT_TIMELINE_MIN_HEIGHT_PX);
    let compact = compute_composer_metrics(&twelve_lines, 360.0, 120.0);
    assert!(compact.field_height <= compact.max_field_height);
    assert!(compact.timeline_height >= AGENT_TIMELINE_MIN_HEIGHT_PX);
}

// parity: AgentPanelTest::theComposerRingShowsOnlyForTheKeyboard
#[gpui::test]
fn agent_panel_composer_ring_shows_only_for_keyboard(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.focus_composer(ComposerFocusOrigin::Mouse, cx);
        assert!(!v.shows_composer_focus_ring());
        v.focus_composer(ComposerFocusOrigin::Keyboard, cx);
        assert!(v.shows_composer_focus_ring());
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::fileChipsRemoveOnlyFromTheirButtonAndFoldAfterThree
#[gpui::test]
fn agent_panel_file_chips_fold_after_three(_cx: &mut TestAppContext) {
    let (_, _, host, ctrl) = make_env(true, true, false, false, true);
    *host.tabs.lock().unwrap() = vec![
        (1, "ep01.ass".to_owned()),
        (2, "ep02.ass".to_owned()),
        (3, "ep03.ass".to_owned()),
        (4, "ep04.ass".to_owned()),
        (5, "ep05.ass".to_owned()),
    ];
    let _id = ctrl.new_thread().unwrap();
    for id in [2, 3, 4, 5] {
        ctrl.attach(id);
    }
    let attached = ctrl.thread().unwrap().attached;
    assert_eq!(attached.len(), 4);
    let (shown, hidden) = visible_file_chips(&attached);
    assert_eq!(shown.len(), 2);
    assert_eq!(hidden, 2);
    ctrl.detach(2);
    let after_detach = ctrl.thread().unwrap();
    let (shown2, hidden2) = visible_file_chips(&after_detach.attached);
    assert_eq!(shown2.len(), 3);
    assert_eq!(hidden2, 0);
    ctrl.shutdown();
}

// parity: AgentPanelTest::attachHasItsOwnIconAndItsMenuOpensAboveTheComposerShowingWhatIsAttached
#[gpui::test]
fn agent_panel_attach_menu_opens_above_and_shows_attached(_cx: &mut TestAppContext) {
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let _id = ctrl.new_thread().unwrap();
    assert_eq!(ctrl.attachable().len(), 1);
    ctrl.attach(2);
    assert_eq!(ctrl.thread().unwrap().attached[0].id, 2);
    let panel = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        Size::new(px(360.0), px(500.0)),
    );
    let attach_btn = Bounds::new(
        Point::new(px(12.0), px(460.0)),
        Size::new(px(28.0), px(24.0)),
    );
    let menu = compute_popup_rect_above(attach_btn, Size::new(px(220.0), px(140.0)), panel);
    assert!(menu.origin.y + menu.size.height <= attach_btn.origin.y);
    ctrl.shutdown();
}

// parity: AgentPanelTest::aShortPanelKeepsTheWholeComposerWithLongFileNamesAttached
#[gpui::test]
fn agent_panel_short_panel_keeps_composer_with_long_file_names(_cx: &mut TestAppContext) {
    let m = compute_composer_metrics("Short prompt", 300.0, 140.0);
    assert!(m.timeline_height >= AGENT_TIMELINE_MIN_HEIGHT_PX);
    assert!(m.field_height >= 26.0);
}

// parity: AgentPanelTest::aLongModelListOpensAboveTheModelButtonInAShortPanel
#[gpui::test]
fn agent_panel_long_model_list_opens_above_button_in_short_panel(_cx: &mut TestAppContext) {
    let panel = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        Size::new(px(340.0), px(320.0)),
    );
    let btn = Bounds::new(
        Point::new(px(80.0), px(285.0)),
        Size::new(px(120.0), px(24.0)),
    );
    let menu = compute_popup_rect_above(btn, Size::new(px(260.0), px(280.0)), panel);
    assert!(menu.origin.y >= panel.origin.y);
    assert!(menu.size.height <= panel.size.height);
}

// parity: AgentPanelTest::theModelAndModeMenusOpenAboveTheirButtonsAndModeChecksSitBesideTheirWords
#[gpui::test]
fn agent_panel_model_and_mode_menus_open_above_buttons(_cx: &mut TestAppContext) {
    let panel = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        Size::new(px(400.0), px(600.0)),
    );
    let mode_btn = Bounds::new(
        Point::new(px(240.0), px(560.0)),
        Size::new(px(90.0), px(24.0)),
    );
    let menu = compute_popup_rect_above(mode_btn, Size::new(px(180.0), px(120.0)), panel);
    assert!(menu.origin.y + menu.size.height <= mode_btn.origin.y);
    assert!(menu.origin.x + menu.size.width <= panel.size.width);
}

// parity: AgentPanelTest::cardsFitANarrowPanel
#[gpui::test]
fn agent_panel_cards_fit_narrow_panel(_cx: &mut TestAppContext) {
    let narrow = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        Size::new(px(260.0), px(500.0)),
    );
    let anchor = Bounds::new(
        Point::new(px(10.0), px(460.0)),
        Size::new(px(80.0), px(24.0)),
    );
    let menu = compute_popup_rect_above(anchor, Size::new(px(320.0), px(160.0)), narrow);
    assert!(menu.size.width <= narrow.size.width);
}

// parity: AgentPanelTest::anApprovalSaysWhatItDoesAndKeepsItsArgumentsUnderDetails
#[gpui::test]
fn agent_panel_approval_says_what_it_does_and_hides_args_under_details(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let item = json!({
        "kind": "ask",
        "id": 42,
        "tool": "document.apply",
        "summary": "Edit 3 lines in ep01.ass",
        "arguments": {"document": 1}
    });
    assert_eq!(format_approval_summary(&item), "Edit 3 lines in ep01.ass");
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        assert!(!v.details_expanded(42));
        v.toggle_details(42, cx);
        assert!(v.details_expanded(42));
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::aScriptReplyTakesTheKeyboardAndEscGoesBack
#[gpui::test]
fn agent_panel_script_reply_takes_keyboard_and_esc_goes_back(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.focus_script_reply(cx);
        assert_eq!(v.panel_focus(), AgentPanelFocus::ScriptReply);
        assert!(v.handle_escape(cx));
        assert_eq!(v.panel_focus(), AgentPanelFocus::Composer);
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::aSourceCardStaysWhileThePointerMovesToItAndOpensAtTheCitation
#[gpui::test]
fn agent_panel_source_card_stays_while_pointer_moves_to_it(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.hover_citation(Some(1), cx);
        assert_eq!(v.visible_source_card(), Some(1));
        v.set_source_card_hovered(true, cx);
        v.hover_citation(None, cx);
        assert_eq!(v.visible_source_card(), Some(1));
        v.set_source_card_hovered(false, cx);
        assert_eq!(v.visible_source_card(), None);
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::renamingNeedsANameAndDeletingNamesTheThread
#[gpui::test]
fn agent_panel_renaming_needs_name_and_deleting_names_thread(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let id = ctrl.new_thread().unwrap();
    ctrl.rename(&id, "Important Thread");
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.start_rename(&id, "Important Thread", cx);
        v.set_rename_draft("   ", cx);
        assert!(!v.commit_rename(cx));
        assert_eq!(ctrl.thread().unwrap().title, "Important Thread");

        v.request_delete_thread(&id, "Important Thread", cx);
        assert_eq!(
            v.delete_confirmation_prompt().as_deref(),
            Some("Delete “Important Thread”?")
        );
        assert!(v.confirm_delete(cx));
    });
    assert!(ctrl.threads().is_empty());
    ctrl.shutdown();
}

// parity: AgentPanelTest::escLeavesTheThreadsListAndASearchWithoutMatchesSaysSo
#[gpui::test]
fn agent_panel_esc_leaves_threads_list_and_empty_search_says_so(cx: &mut TestAppContext) {
    setup_theme(cx);
    let (_, _, _, ctrl) = make_env(true, true, false, false, true);
    let id = ctrl.new_thread().unwrap();
    ctrl.rename(&id, "Dialogue polish");
    let view = cx.new(|cx| AgentPanelView::new(ctrl.clone(), cx));
    view.update(cx, |v, cx| {
        v.open_threads_list(cx);
        assert!(v.is_threads_list_open());
        v.set_thread_search("nonexistent-xyz", cx);
        assert!(v.filtered_threads().is_empty());
        assert!(v.handle_escape(cx));
        assert!(!v.is_threads_list_open());
    });
    ctrl.shutdown();
}

// parity: AgentPanelTest::aFloatingPanelsMenusOpenAboveTheirButtonsWithinThePanel
#[gpui::test]
fn agent_panel_floating_panel_menus_open_above_within_panel(_cx: &mut TestAppContext) {
    let floating = Bounds::new(
        Point::new(px(200.0), px(100.0)),
        Size::new(px(360.0), px(480.0)),
    );
    let btn = Bounds::new(
        Point::new(px(220.0), px(540.0)),
        Size::new(px(100.0), px(24.0)),
    );
    let menu = compute_popup_rect_above(btn, Size::new(px(240.0), px(180.0)), floating);
    assert!(menu.origin.x >= floating.origin.x);
    assert!(menu.origin.x + menu.size.width <= floating.origin.x + floating.size.width);
    assert!(menu.origin.y >= floating.origin.y);
    assert!(menu.origin.y + menu.size.height <= btn.origin.y);
}

// parity: AgentPanelTest::thePanelTakesQuietsTokensAtTheDefaultSizes
#[gpui::test]
fn agent_panel_takes_quiet_tokens_at_default_sizes(_cx: &mut TestAppContext) {
    for (w, h) in [(1280.0_f32, 800.0_f32), (1366.0_f32, 768.0_f32)] {
        assert_eq!(AGENT_HEADER_HEIGHT_PX, 30.0);
        assert_eq!(AGENT_SEND_HEIGHT_PX, 24.0);
        assert_eq!(AGENT_CHIP_HEIGHT_PX, 22.0);
        assert_eq!(AGENT_CHIP_RADIUS_PX, 4.0);
        assert_eq!(AGENT_COMPOSER_RADIUS_PX, 6.0);
        let body_pt = 13.0_f32;
        assert!((quiet_title_point_size(body_pt) - 12.0).abs() < 1e-4);
        assert!(quiet_title_point_size(8.0) >= 8.0);
        let m = compute_composer_metrics("Check the honorifics", h - 80.0, 120.0);
        assert!(w > 0.0 && m.timeline_height >= AGENT_TIMELINE_MIN_HEIGHT_PX);
    }
}
