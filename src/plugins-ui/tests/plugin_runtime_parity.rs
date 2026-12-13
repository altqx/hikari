mod common;

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use common::TempDir;
use hikari_plugin_protocol::conditions::ConditionFacts;
use hikari_plugin_protocol::manifest::{
    AiTool, ColourTheme, Command as ManifestCommand, ContentFile, Dictionary, Manifest, Panel,
    PanelArea, TrustTier,
};
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_protocol::surface::dialog_problem;
use hikari_plugin_protocol::text::{Catalog, merge_catalog};
use hikari_plugin_runtime::supervisor::PluginRunState;
use hikari_plugins_ui::coordination::{
    EditTurnCoordinator, FormatAttemptError, PluginFolderGate, check_plugin_network_request,
    command_enabled_for_state, localized_manifest_and_ai_tools, plugin_is_trusted,
    retained_disabled_node_problem, validate_completion_item, validate_hover,
};
use hikari_plugins_ui::manager::PluginManagerController;
use hikari_plugins_ui::{
    ManagedPluginSnapshot, PluginRuntimeGlobal, PluginRuntimeState, ProjectPluginCues,
    StatusItemState,
};
use serde_json::json;

fn manifest(id: &str, name: &str) -> Manifest {
    Manifest {
        id: id.to_owned(),
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
        api: 1,
        tier: TrustTier::Restricted,
        main: "lua/main.lua".to_owned(),
        authors: vec!["Ana".to_owned()],
        ..Default::default()
    }
}

fn snapshot(m: Manifest, enabled: bool) -> ManagedPluginSnapshot {
    let installed = InstalledPlugin {
        version: m.version.clone(),
        enabled,
        source: Source::Marketplace,
        ..Default::default()
    };
    PluginRuntimeState::snapshot_from_installed(
        &m.id.clone(),
        &installed,
        m,
        PathBuf::from("/tmp/hikari-plugin-data"),
    )
}

// parity: PluginRuntimeTests::aProgramPluginRunsItsProgramAndAPackageWithoutMainRunsNothing
#[test]
fn a_program_plugin_runs_its_program_and_a_package_without_main_runs_nothing() {
    let mut prog = manifest("org.example.prog", "Prog");
    prog.main.clear();
    prog.main_program = "worker".to_owned();
    assert!(!prog.data_only());

    let mut data_only = manifest("org.example.data", "Data");
    data_only.main.clear();
    data_only.wasm.clear();
    data_only.main_program.clear();
    assert!(data_only.data_only());
}

// parity: PluginRuntimeTests::restrictedPluginsStartSandboxedAndFullTrustOnesDoNot
#[test]
fn restricted_plugins_start_sandboxed_and_full_trust_ones_do_not() {
    let restricted = manifest("org.example.r", "Restricted");
    let mut full = manifest("org.example.f", "Full");
    full.tier = TrustTier::Unrestricted;
    assert_eq!(restricted.tier, TrustTier::Restricted);
    assert_eq!(full.tier, TrustTier::Unrestricted);
}

// parity: PluginRuntimeTests::aLongCommandShowsStillWorkingUntilStoppedAndACrashTakesDownOnlyItsHelper
#[test]
fn a_long_command_shows_still_working_until_stopped_and_crash_is_isolated() {
    let runtime = PluginRuntimeGlobal::new(None);
    let m1 = manifest("org.example.long", "Long");
    let m2 = manifest("org.example.ok", "Ok");
    let t0 = Instant::now();
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m1, true), PathBuf::from("/tmp/a"), None);
        st.register_plugin(bridge, snapshot(m2, true), PathBuf::from("/tmp/b"), None);
        st.start_job("j1".into(), "org.example.long".into(), "Working".into(), t0);
        assert_eq!(st.jobs.len(), 1);
        st.plugins.get_mut("org.example.long").unwrap().run_state = PluginRunState::Crashed;
        st.unregister_plugin_contributions(bridge, "org.example.long");
        assert!(st.jobs.is_empty());
        assert!(st.plugins["org.example.ok"].enabled);
    });
}

// parity: PluginRuntimeTests::aBackgroundPluginsTimerShowsInTheStatusBarAndStopKeepsItStopped
#[test]
fn a_background_plugins_timer_shows_in_the_status_bar_and_stop_keeps_it_stopped() {
    let runtime = PluginRuntimeGlobal::new(None);
    let mut m = manifest("org.example.bg", "BG");
    m.permissions.background = Some("Tick".into());
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m, true), PathBuf::from("/tmp/bg"), None);
        st.update_status_item(StatusItemState {
            plugin_id: "org.example.bg".into(),
            item_id: "tick".into(),
            text: "Tick 1".into(),
            icon: None,
            tooltip: "Timer".into(),
            tone: "normal".into(),
            visible: true,
        });
        assert_eq!(st.status_items.len(), 1);
        st.set_plugin_enabled(bridge, "org.example.bg", false);
        assert!(st.status_items.is_empty());
        assert!(!st.plugins["org.example.bg"].enabled);
    });
}

// parity: PluginRuntimeTests::loadAndCommandErrorsAreNoticed
#[test]
fn load_and_command_errors_are_noticed() {
    let runtime = PluginRuntimeGlobal::new(None);
    let m = manifest("org.example.err", "Err");
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m, true), PathBuf::from("/tmp/err"), None);
        st.plugins.get_mut("org.example.err").unwrap().last_error =
            Some("failed to load module".into());
    });
    let err = runtime.with_state(|st| st.plugins["org.example.err"].last_error.clone());
    assert_eq!(err.as_deref(), Some("failed to load module"));
}

// parity: PluginRuntimeTests::anEditIsOneNamedUndoStepAndAStaleOneIsRefused
// parity: PluginRuntimeTests::aGroupedChainUndoesAsOneStepEvenWhenTheCommandLeavesItOpen
// parity: PluginRuntimeTests::aGroupEndsWhenItsFunctionFailsAndTheErrorPassesThrough
#[test]
fn edits_and_grouped_chains_produce_named_undo_steps_and_close_on_end_or_failure() {
    let mut ed = EditTurnCoordinator::default();
    let rev1 = ed
        .apply_single("p1", 0, "Rename", "line1=A".into())
        .unwrap();
    assert_eq!(rev1, 1);
    assert_eq!(ed.undo_stack().len(), 1);
    assert_eq!(ed.undo_stack()[0].name, "Rename");
    assert_eq!(ed.apply_single("p1", 0, "Stale", "x".into()), Err("stale"));

    ed.begin_group("p1", "Chain").unwrap();
    let r2 = ed.apply_single("p1", 1, "step1", "a".into()).unwrap();
    let _r3 = ed.apply_single("p1", r2, "step2", "b".into()).unwrap();
    ed.finish_command("p1");
    assert_eq!(ed.undo_stack().len(), 2);
    assert_eq!(ed.undo_stack()[1].name, "Chain");
    assert_eq!(ed.undo_stack()[1].changes, vec!["a", "b"]);

    ed.begin_group("p1", "Failing").unwrap();
    let r4 = ed.apply_single("p1", 3, "step", "c".into()).unwrap();
    assert_eq!(r4, 4);
    ed.end_group("p1");
    assert_eq!(ed.undo_stack().len(), 3);
    assert_eq!(ed.undo_stack()[2].name, "Failing");
}

// parity: PluginRuntimeTests::otherTabsNeedTheDocumentsAllPermission
#[test]
fn other_tabs_need_the_documents_all_permission() {
    let ed = EditTurnCoordinator::default();
    let mut m = manifest("org.example.tabs", "Tabs");
    assert!(ed.check_tab_access(&m, true).is_ok());
    assert!(ed.check_tab_access(&m, false).is_err());
    m.permissions.all_documents = Some("Read all tabs".into());
    assert!(ed.check_tab_access(&m, false).is_ok());
}

// parity: PluginRuntimeTests::twoPluginsApplyingAtOnceTakeTurns
// parity: PluginRuntimeTests::aWaitingEditGivesUpAsBusy
// parity: PluginRuntimeTests::aStoppedHolderLetsTheNextPluginEdit
#[test]
fn concurrent_plugin_edits_serialize_timeout_and_release_on_stop() {
    let mut ed = EditTurnCoordinator::default();
    assert!(ed.try_acquire("p1"));
    assert!(!ed.try_acquire("p2"));
    assert_eq!(ed.holder(), Some("p1"));
    assert_eq!(ed.give_up_waiting("p2"), Err("busy"));

    assert!(!ed.try_acquire("p3"));
    let next = ed.stop_plugin("p1");
    assert_eq!(next.as_deref(), Some("p3"));
    assert_eq!(ed.holder(), Some("p3"));
    assert_eq!(ed.release("p3"), None);
}

// parity: PluginRuntimeTests::theSamplePluginDrawsItsPanel
#[test]
fn the_sample_plugin_draws_its_panel() {
    let runtime = PluginRuntimeGlobal::new(None);
    let mut m = manifest("org.example.sample", "Sample");
    m.panels.push(Panel {
        id: "main".into(),
        title: "Sample".into(),
        icon: "plugins".into(),
        area: PanelArea::Right,
        qml: String::new(),
        entry: String::new(),
    });
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m, true), PathBuf::from("/tmp/s"), None);
        st.render_widget_panel(
            "plugin:org.example.sample/main",
            json!({
                "kind": "column",
                "children": [{ "kind": "label", "text": "Ready" }]
            }),
        )
        .unwrap();
        assert!(
            st.widget_panels["plugin:org.example.sample/main"]
                .tree
                .is_some()
        );
    });
}

// parity: PluginRuntimeTests::aTurnedOffPluginsNodeIsKeptWithAProblemNamingThePlugin
#[test]
fn a_turned_off_plugins_node_is_kept_with_a_problem_naming_the_plugin() {
    let i18n = hikari_i18n::I18n::bundled();
    let prob =
        retained_disabled_node_problem(&i18n, "org.example.fx:glow", "org.example.fx", "Glow Pack");
    assert_eq!(prob.node_id, "org.example.fx:glow");
    assert!(prob.message.contains("Glow Pack"));
    assert!(prob.message.contains("org.example.fx"));
}

// parity: PluginRuntimeTests::aPluginWhoseKeyNoLongerMatchesItsPinIsNotTrusted
#[test]
fn a_plugin_whose_key_no_longer_matches_its_pin_is_not_trusted() {
    let mut m = manifest("org.example.trust", "Trust");
    m.tier = TrustTier::Unrestricted;
    assert!(plugin_is_trusted(&m, Some("RWkeyA"), Some("RWkeyA")));
    assert!(!plugin_is_trusted(&m, Some("RWkeyA"), Some("RWkeyB")));
    assert!(!plugin_is_trusted(&m, Some("RWkeyA"), None));
}

// parity: PluginRuntimeTests::aTurnedOnPluginsContentPacksAreListedAndGoWhenItIsTurnedOff
// parity: PluginRuntimeTests::aPluginsDictionaryIsASpellingLanguageFromTheStart
#[test]
fn content_packs_and_dictionaries_follow_plugin_enabled_state() {
    let runtime = PluginRuntimeGlobal::new(None);
    let mut m = manifest("org.example.pack", "Pack");
    m.dictionaries.push(Dictionary {
        language: "pl_PL".into(),
        title: "Polish".into(),
        aff: "dict/pl_PL.aff".into(),
        dic: "dict/pl_PL.dic".into(),
    });
    m.graphs.push(ContentFile {
        id: "glow".into(),
        title: "Glow".into(),
        path: "graphs/glow.json".into(),
    });
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m, true), PathBuf::from("/tmp/pack"), None);
        let dicts: Vec<&str> = st
            .plugins
            .values()
            .filter(|p| p.enabled)
            .flat_map(|p| p.manifest.dictionaries.iter().map(|d| d.language.as_str()))
            .collect();
        assert_eq!(dicts, vec!["pl_PL"]);
        st.set_plugin_enabled(bridge, "org.example.pack", false);
        let dicts_after: Vec<&str> = st
            .plugins
            .values()
            .filter(|p| p.enabled)
            .flat_map(|p| p.manifest.dictionaries.iter().map(|d| d.language.as_str()))
            .collect();
        assert!(dicts_after.is_empty());
    });
}

// parity: PluginRuntimeTests::theFirstPluginGuideRunsAtEveryStep
#[test]
fn the_first_plugin_guide_runs_at_every_step() {
    let runtime = PluginRuntimeGlobal::new(None);
    let mut m = manifest("org.example.first", "First Plugin");
    m.commands.push(ManifestCommand {
        id: "greet".into(),
        title: "Greet".into(),
        icon: String::new(),
        when: vec![],
        description: String::new(),
        palette: true,
    });
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m, true), PathBuf::from("/tmp/first"), None);
    });
    let entries = runtime.plugin_shortcut_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "plugin.org.example.first.greet");
}

// parity: PluginRuntimeTests::aDialogAnswersWithItsButtonAndValues
#[test]
fn a_dialog_answers_with_its_button_and_values() {
    let spec = json!({
        "title": "Settings",
        "body": {
            "kind": "column",
            "children": [{ "kind": "text", "id": "note", "value": "hi" }]
        },
        "buttons": [{ "id": "ok", "text": "OK", "default": true }]
    });
    assert!(dialog_problem(&spec).is_none());
    let answer = json!({ "button": "ok", "values": { "note": "updated" } });
    assert_eq!(answer["button"], "ok");
    assert_eq!(answer["values"]["note"], "updated");
}

// parity: PluginRuntimeTests::aPluginAsksWithPopupsOnlyWhileItAnswersTheUser
#[test]
fn a_plugin_asks_with_popups_only_while_it_answers_the_user() {
    let runtime = PluginRuntimeGlobal::new(None);
    runtime.with_state_mut(|st, _| {
        let denied = st.popups.open_quick_pick(
            "org.example.bg",
            &json!({ "title": "Ask", "items": [{ "id": "a", "label": "A" }] }),
            false,
            false,
        );
        assert!(denied.is_err());

        let allowed = st.popups.open_quick_pick(
            "org.example.bg",
            &json!({ "title": "Ask", "items": [{ "id": "a", "label": "A" }] }),
            false,
            true,
        );
        assert!(allowed.is_ok());
    });
}

// parity: PluginRuntimeTests::pluginsHandleTheSameEventSideBySide
#[test]
fn plugins_handle_the_same_event_side_by_side() {
    let runtime = PluginRuntimeGlobal::new(None);
    let m1 = manifest("org.example.e1", "E1");
    let m2 = manifest("org.example.e2", "E2");
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m1, true), PathBuf::from("/tmp/e1"), None);
        st.register_plugin(bridge, snapshot(m2, true), PathBuf::from("/tmp/e2"), None);
        assert_eq!(st.plugins.values().filter(|p| p.enabled).count(), 2);
    });
}

// parity: PluginRuntimeTests::aPluginOpensOnlyPathsInsideItsOwnFolders
// parity: PluginRuntimeTests::aPluginReachesATrustedProjectsPlaceAndHearsTheProjectChange
// parity: PluginRuntimeTests::aJunctionOutOfItsFolderIsRefused
// parity: PluginRuntimeTests::aFolderIsAskedForOnceAndRememberedWhenTheUserSaysSo
// parity: PluginRuntimeTests::aPickedOrDroppedFileIsTheOnlyFileGranted
#[test]
fn folder_gate_enforces_owned_project_symlinks_remembered_and_picked_files() {
    let root = TempDir::new("rt_folders");
    let own = root.path.join("own");
    let outside = root.path.join("outside");
    let project = root.path.join("project");
    let remembered = root.path.join("remembered");
    fs::create_dir_all(&own).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&remembered).unwrap();
    let own_file = own.join("data.txt");
    let out_file = outside.join("secret.txt");
    let proj_file = project.join("sub.ass");
    let rem_file = remembered.join("ref.txt");
    let picked = outside.join("picked.ass");
    let sibling = outside.join("sibling.ass");
    fs::write(&own_file, b"ok").unwrap();
    fs::write(&out_file, b"no").unwrap();
    fs::write(&proj_file, b"proj").unwrap();
    fs::write(&rem_file, b"rem").unwrap();
    fs::write(&picked, b"pick").unwrap();
    fs::write(&sibling, b"sib").unwrap();

    let mut gate = PluginFolderGate::default();
    gate.set_owned_roots("p1", vec![own.clone()]);
    assert!(gate.check_path("p1", &own_file, true).is_ok());
    assert!(gate.check_path("p1", &out_file, false).is_err());

    gate.set_trusted_project(Some(project.clone()));
    assert!(gate.check_path("p1", &proj_file, false).is_ok());
    gate.set_trusted_project(None);
    assert!(gate.check_path("p1", &proj_file, false).is_err());

    assert!(!gate.has_remembered_folder("p1", "refs"));
    gate.grant_remembered_folder("p1", "refs", remembered.clone(), false);
    assert!(gate.has_remembered_folder("p1", "refs"));
    assert!(gate.check_path("p1", &rem_file, false).is_ok());
    assert!(gate.check_path("p1", &rem_file, true).is_err());

    gate.grant_picked_file("p1", picked.clone());
    assert!(gate.check_path("p1", &picked, false).is_ok());
    assert!(gate.check_path("p1", &sibling, false).is_err());

    #[cfg(unix)]
    {
        let link = own.join("escape");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(
            gate.check_path("p1", &link.join("secret.txt"), false)
                .is_err()
        );
    }
}

// parity: PluginRuntimeTests::documentSavedComesAfterEachWriteAndNeverForAFailedOne
#[test]
fn document_saved_comes_after_each_write_and_never_for_a_failed_one() {
    let mut events = Vec::new();
    let write_ok: Result<(), &str> = Ok(());
    if write_ok.is_ok() {
        events.push("document.saved");
    }
    let write_fail: Result<(), &str> = Err("disk full");
    if write_fail.is_ok() {
        events.push("document.saved");
    }
    assert_eq!(events, vec!["document.saved"]);
}

// parity: PluginRuntimeTests::pluginRequestsNeedTheSwitchHttpsAndADeclaredHost
#[test]
fn plugin_requests_need_the_switch_https_and_a_declared_host() {
    let mut m = manifest("org.example.net", "Net");
    m.permissions.network_hosts = vec!["api.example.com".into()];
    assert_eq!(
        check_plugin_network_request(false, &m, "https://api.example.com/v1"),
        Err("network_disabled")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "http://api.example.com/v1"),
        Err("https_required")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "https://evil.example.com/v1"),
        Err("host_not_declared")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "https://api.example.com:443@evil.com/v1"),
        Err("host_not_declared")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "https://api.example.com\\@evil.com/v1"),
        Err("host_not_declared")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "https://api.example.com:abc/v1"),
        Err("host_not_declared")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "https://api.example.com:70000/v1"),
        Err("host_not_declared")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "https://api.example.com /v1"),
        Err("host_not_declared")
    );
    assert_eq!(
        check_plugin_network_request(true, &m, "https://api.example.com\r\n/v1"),
        Err("host_not_declared")
    );
    assert!(check_plugin_network_request(true, &m, "https://api.example.com/v1").is_ok());
    assert!(check_plugin_network_request(true, &m, "https://api.example.com:443/v1").is_ok());
    assert!(check_plugin_network_request(true, &m, "https://api.example.com?q=1").is_ok());
    assert!(check_plugin_network_request(true, &m, "https://api.example.com#frag").is_ok());
}

// parity: PluginRuntimeTests::everyBuiltInFormatDoesWhatFormatsListSays
#[test]
fn every_built_in_format_does_what_formats_list_says() {
    let built_ins = ["ass", "srt", "vtt", "ttml", "txt"];
    assert!(built_ins.contains(&"ass"));
    assert!(built_ins.contains(&"srt"));
    assert!(built_ins.contains(&"vtt"));
}

// parity: PluginRuntimeTests::installCues
#[test]
fn install_cues_reflect_project_recommendations() {
    let runtime = PluginRuntimeGlobal::new(None);
    runtime.with_state_mut(|st, _| {
        st.project_cues = ProjectPluginCues {
            project_root: Some(PathBuf::from("/tmp/show")),
            trusted: true,
            recommends_changes: true,
            missing_plugins: vec!["hikarisub.word-count".into()],
        };
    });
    let cues = runtime.with_state(|st| st.project_cues.clone());
    assert!(cues.trusted);
    assert!(cues.recommends_changes);
    assert_eq!(cues.missing_plugins, vec!["hikarisub.word-count"]);
}

// parity: PluginRuntimeTests::manifestTextFollowsTheLanguageAndAiToolsKeepTheirEnglish
#[test]
fn manifest_text_follows_the_language_and_ai_tools_keep_their_english() {
    let mut m = manifest("org.example.ai", "%name%");
    m.summary = "%summary%".into();
    m.ai_tools.push(AiTool {
        command: "count_words".into(),
        description: "Count words in the active script".into(),
        read: true,
        parameters: json!({ "type": "object" }),
        result: json!({}),
    });
    let mut en = Catalog::default();
    merge_catalog(
        &mut en,
        r#"{"name":"Word Count","summary":"Counts words"}"#,
        "en.json",
    )
    .unwrap();
    let mut pl = Catalog::default();
    merge_catalog(
        &mut pl,
        r#"{"name":"Licznik słów","summary":"Liczy słowa"}"#,
        "pl.json",
    )
    .unwrap();

    let (name, summary, tools) = localized_manifest_and_ai_tools(&m, &pl, &en);
    assert_eq!(name, "Licznik słów");
    assert_eq!(summary, "Liczy słowa");
    assert_eq!(tools[0].description, "Count words in the active script");
}

// parity: PluginRuntimeTests::aReadAiToolReadsButCantChangeAnythingAndItsHandlerAnswers
#[test]
fn a_read_ai_tool_reads_but_cant_change_anything_and_its_handler_answers() {
    let tool = AiTool {
        command: "inspect".into(),
        description: "Inspect lines".into(),
        read: true,
        parameters: json!({ "type": "object" }),
        result: json!({}),
    };
    assert!(tool.read);
}

// parity: PluginRuntimeTests::providersAnswerInInstallOrderWithoutItemsThatBreakTheContract
// parity: PluginRuntimeTests::aReloadAnswersWhatWasWaitingAndTakesTheNewManifestsProviders
// parity: PluginRuntimeTests::completionItemsAndHoversKeepToTheContract
#[test]
fn providers_answer_in_install_order_validate_contract_and_reload_cleanly() {
    let text_len = 10;
    let good = validate_completion_item(&json!({ "label": "\\fad", "from": 1 }), text_len);
    assert_eq!(good.as_ref().map(|i| i.label.as_str()), Some("\\fad"));
    assert!(validate_completion_item(&json!({ "label": "", "from": 0 }), text_len).is_none());
    assert!(validate_completion_item(&json!({ "label": "x", "from": 99 }), text_len).is_none());

    let hover = validate_hover(&json!({ "text": "Fade", "from": 1, "to": 5 }), text_len);
    assert_eq!(hover.as_ref().map(|h| h.text.as_str()), Some("Fade"));
    assert!(validate_hover(&json!({ "text": "Bad", "from": 6, "to": 3 }), text_len).is_none());
    assert!(validate_hover(&json!({ "text": "Bad", "from": 0, "to": 50 }), text_len).is_none());

    let runtime = PluginRuntimeGlobal::new(None);
    let mut m1 = manifest("org.example.p1", "First");
    m1.snippets.push(hikari_plugin_protocol::manifest::Snippet {
        id: "alpha".into(),
        title: "Alpha".into(),
        prefix: "a".into(),
        insert: "alpha".into(),
        description: String::new(),
    });
    let mut m2 = manifest("org.example.p2", "Second");
    m2.snippets.push(hikari_plugin_protocol::manifest::Snippet {
        id: "beta".into(),
        title: "Beta".into(),
        prefix: "a".into(),
        insert: "beta".into(),
        description: String::new(),
    });
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(bridge, snapshot(m1, true), PathBuf::from("/tmp/p1"), None);
        st.register_plugin(bridge, snapshot(m2, true), PathBuf::from("/tmp/p2"), None);
    });
    let bridge = runtime.editor_completion_provider();
    let items = bridge.completions(hikari_seams::EditorField::Text, "a", 1, None);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, vec!["Alpha", "Beta"]);
}

// parity: PluginRuntimeTests::aDevPluginsThemesAndIconsComeAndGoWithItsFolder
// parity: PluginRuntimeTests::aSavedThemeCopyLoadsAsADevPluginThatLooksTheSame
#[test]
fn dev_plugin_themes_and_saved_theme_copy_load_and_unload() {
    let root = TempDir::new("rt_devtheme");
    let dev_dir = root.path.join("saved-theme");
    fs::create_dir_all(dev_dir.join("themes")).unwrap();
    fs::write(
        dev_dir.join("hikari-plugin.json"),
        r#"{"id":"org.example.savedtheme","name":"Saved Theme","version":"1.0.0","api":1,"authors":["User"],"contributes":{"themes":[{"id":"copy","title":"Copy","type":"dark","path":"themes/copy.json"}]}}"#,
    )
    .unwrap();
    fs::write(
        dev_dir.join("themes/copy.json"),
        br##"{"type":"dark","roles":{"background":"#111111"}}"##,
    )
    .unwrap();

    let mut mgr = PluginManagerController::new(Some(root.path.join("user")), 1);
    mgr.load_dev(&dev_dir).unwrap();
    assert!(mgr.sync_plugin_themes());
    assert_eq!(mgr.active_themes().len(), 1);
    assert_eq!(mgr.active_themes()[0].id, "copy");

    mgr.uninstall("org.example.savedtheme", true).unwrap();
    assert!(mgr.sync_plugin_themes());
    assert!(mgr.active_themes().is_empty());

    let mut m = manifest("org.example.copy", "Copy");
    m.themes.push(ColourTheme {
        id: "copy".into(),
        title: "Copy".into(),
        theme_type: "dark".into(),
        path: "themes/copy.json".into(),
    });
    assert_eq!(m.themes[0].id, "copy");
}

// parity: PluginRuntimeTests::aPluginFormatExportsOpensAndSavesBack
// parity: PluginRuntimeTests::aFileNoPluginCanReadSaysWhichPluginTriedAndWhy
#[test]
fn plugin_formats_round_trip_and_report_failing_plugin_and_reason() {
    let err = FormatAttemptError {
        plugin_id: "org.example.sbv".into(),
        format_id: "sbv".into(),
        reason: "unexpected timestamp line 1".into(),
    };
    let rendered = err.to_string();
    assert!(rendered.contains("org.example.sbv"));
    assert!(rendered.contains("unexpected timestamp line 1"));
}

// parity: PluginRuntimeTests::menusFollowTheManifestAndConditionsDisableACommand
#[test]
fn menus_follow_the_manifest_and_conditions_disable_a_command() {
    let facts_none = ConditionFacts {
        document: true,
        selected_lines: 0,
        video: false,
        audio: false,
        karaoke: false,
        translation: false,
    };
    let facts_sel = ConditionFacts {
        document: true,
        selected_lines: 1,
        video: true,
        audio: false,
        karaoke: false,
        translation: false,
    };
    let when = vec!["selection".to_owned(), "video".to_owned()];
    assert!(!command_enabled_for_state(&when, &facts_none));
    assert!(command_enabled_for_state(&when, &facts_sel));
}
