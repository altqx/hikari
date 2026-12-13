use std::path::PathBuf;
use std::time::{Duration, Instant};

use hikari_dock::DockPlacement;
use hikari_hotkeys::{Hotkey, HotkeyKey, HotkeyMap, HotkeyWindow, SavedScriptBinding};
use hikari_plugin_protocol::manifest::{
    Command as ManifestCommand, Keybinding, Manifest, NodeContribution, NodePort, Panel, PanelArea,
    Setting, SettingType, TrustTier,
};
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_protocol::rpc::PluginApiBridge;
use hikari_plugin_runtime::marketplace::{ListedVersion, Listing};
use hikari_plugin_runtime::supervisor::PluginRunState;
use hikari_plugins_ui::{
    CANCEL_GRACE, ManagedPluginSnapshot, PANEL_PLUGINS, PLUGINS_SETTINGS_PAGE_ID,
    PLUGINS_SETTINGS_PAGE_ORDER, PROGRESS_COALESCE_INTERVAL, PluginRuntimeGlobal,
    PluginRuntimeState, PluginWidgetPanelRegistration, PluginsPanelController,
    PluginsPanelRegistration, PluginsSettingsPageRegistration, PluginsTab, SelectedPluginTarget,
    StatusItemState, resolved_panel_icon_role,
};
use hikari_shell::{PanelRegistration, SettingsPageRegistration};
use serde_json::json;

fn sample_manifest(id: &str, name: &str) -> Manifest {
    Manifest {
        id: id.to_owned(),
        name: name.to_owned(),
        version: "1.2.0".to_owned(),
        api: 1,
        tier: TrustTier::Restricted,
        authors: vec!["HikariSub".to_owned()],
        summary: format!("{name} summary"),
        commands: vec![ManifestCommand {
            id: "run".to_owned(),
            title: format!("Run {name}"),
            icon: String::new(),
            when: Vec::new(),
            description: String::new(),
            palette: true,
        }],
        settings: vec![Setting {
            id: "threshold".to_owned(),
            title: "Threshold".to_owned(),
            definition: json!({ "type": "integer", "default": 10, "minimum": 1, "maximum": 100 }),
            setting_type: SettingType::Integer,
        }],
        ..Default::default()
    }
}

fn sample_snapshot(manifest: Manifest, enabled: bool) -> ManagedPluginSnapshot {
    let installed = InstalledPlugin {
        version: manifest.version.clone(),
        enabled,
        source: Source::Marketplace,
        ..Default::default()
    };
    PluginRuntimeState::snapshot_from_installed(
        &manifest.id.clone(),
        &installed,
        manifest,
        PathBuf::from("/tmp/hikari-plugin-data"),
    )
}

#[test]
fn plugins_panel_lives_in_right_sidebar_with_settings_link_and_retired_builtin() {
    let reg = PluginsPanelRegistration;
    let desc = reg.descriptor();
    assert_eq!(desc.name, PANEL_PLUGINS);
    assert_eq!(desc.preferred_placement, DockPlacement::Right);
    assert!(desc.allowed_in_sidebar);
    assert_eq!(desc.icon.as_deref(), Some("plugins"));

    let runtime = PluginRuntimeGlobal::new(None);
    let m = sample_manifest("org.example.chains", "Macro Chains");
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/pkg"),
            None,
        );
    });

    let mut ctrl = PluginsPanelController::new();
    let (installed, retired, details) = runtime.with_state(|st| {
        ctrl.select(Some(SelectedPluginTarget::Installed(
            "org.example.chains".to_owned(),
        )));
        (
            ctrl.installed_rows(st),
            ctrl.retired_rows(st),
            ctrl.details(st),
        )
    });
    assert_eq!(installed.len(), 1);
    assert_eq!(retired.len(), 1);
    assert_eq!(retired[0].id, "git-line-marks");
    assert_eq!(retired[0].built_in_since, "0.1.0-beta.7");

    let det = details.expect("selected installed details");
    assert!(det.has_settings_link);
    assert_eq!(det.settings_target_section, "plugins.org.example.chains");
    assert!(det.built_in_since.is_none());

    ctrl.select(Some(SelectedPluginTarget::RetiredBuiltIn(
        "git-line-marks".to_owned(),
    )));
    let retired_det = runtime.with_state(|st| ctrl.details(st)).unwrap();
    assert_eq!(retired_det.built_in_since.as_deref(), Some("0.1.0-beta.7"));
    assert!(!retired_det.has_settings_link);
}

#[test]
fn plugin_panel_icons_resolve_own_builtin_and_fallback_roles() {
    let mut m = sample_manifest("org.example.kf", "Keyframe Generator");
    let own_panel = Panel {
        id: "main".to_owned(),
        title: "Keyframes".to_owned(),
        icon: "own:kf-mark".to_owned(),
        area: PanelArea::Right,
        qml: String::new(),
        entry: String::new(),
    };
    assert_eq!(
        resolved_panel_icon_role(&m.id, &own_panel, &m),
        "plugin:org.example.kf:kf-mark"
    );

    let builtin_panel = Panel {
        id: "builtin".to_owned(),
        title: "Keyframes".to_owned(),
        icon: "file-keyframes".to_owned(),
        area: PanelArea::Right,
        qml: String::new(),
        entry: String::new(),
    };
    assert_eq!(
        resolved_panel_icon_role(&m.id, &builtin_panel, &m),
        "file-keyframes"
    );

    let fallback_panel = Panel {
        id: "fallback".to_owned(),
        title: "Fallback".to_owned(),
        icon: String::new(),
        area: PanelArea::Right,
        qml: String::new(),
        entry: String::new(),
    };
    assert_eq!(
        resolved_panel_icon_role(&m.id, &fallback_panel, &m),
        "plugins"
    );

    m.icon = "assets/plugin.svg".to_owned();
    assert_eq!(
        resolved_panel_icon_role(&m.id, &fallback_panel, &m),
        "plugin:org.example.kf:__manifest__"
    );
    m.icon.clear();

    m.panels.push(builtin_panel);
    let runtime = PluginRuntimeGlobal::new(None);
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/kf"),
            None,
        );
    });
    let panel_state = runtime.with_state(|st| {
        st.widget_panels
            .get("plugin:org.example.kf/builtin")
            .cloned()
            .expect("declarative panel registered")
    });
    let reg = PluginWidgetPanelRegistration::new(panel_state);
    assert_eq!(reg.descriptor().icon.as_deref(), Some("file-keyframes"));

    runtime.with_state_mut(|st, bridge| {
        st.set_plugin_enabled(bridge, "org.example.kf", false);
        assert!(st.widget_panels.is_empty());
        st.set_plugin_enabled(bridge, "org.example.kf", true);
        assert!(
            st.widget_panels
                .contains_key("plugin:org.example.kf/builtin")
        );
    });
}

#[test]
fn settings_page_orders_between_automation_and_hotkeys_and_supports_project_tab() {
    let meta = PluginsSettingsPageRegistration.meta();
    assert_eq!(meta.id.as_str(), PLUGINS_SETTINGS_PAGE_ID);
    assert_eq!(meta.order, PLUGINS_SETTINGS_PAGE_ORDER);
    assert!(meta.order > 1100 && meta.order < 1200);
    assert!(meta.supports_project_tab);
    assert_eq!(meta.icon.as_deref(), Some("plugins"));
}

#[test]
fn lazy_first_frame_gate_and_marketplace_min_hikari_filter() {
    let runtime = PluginRuntimeGlobal::new(None);
    assert!(!runtime.is_first_frame_ready());
    runtime.mark_first_frame_ready();
    assert!(runtime.is_first_frame_ready());

    let mut ctrl = PluginsPanelController::new();
    ctrl.set_tab(PluginsTab::Marketplace);
    ctrl.marketplace_listings.push(Listing {
        id: "org.example.future".to_owned(),
        author: "hikarisub".to_owned(),
        author_name: "HikariSub".to_owned(),
        repo: String::new(),
        public_key: hikari_minisign::PublicKey {
            id: [0; 8],
            key: [0; 32],
        },
        categories: vec!["timing".to_owned()],
        revoked: None,
        versions: vec![ListedVersion {
            version: "2.0.0".to_owned(),
            name: "Future Tool".to_owned(),
            summary: "Needs newer HikariSub".to_owned(),
            min_hikari: hikari_plugin_protocol::MinHikariVersion::parse_stable("9.0.0"),
            for_this_computer: true,
            ..Default::default()
        }],
    });
    let rows = runtime.with_state(|st| ctrl.marketplace_rows(st, "0.1.0"));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].min_hikari_blocked.as_deref(), Some("9.0.0"));
    assert!(rows[0].official);
}

// parity: PluginRuntimeTests::enabledPluginsStartAndListTheirCommands
#[test]
fn enabled_plugins_start_and_list_their_commands() {
    let runtime = PluginRuntimeGlobal::new(None);
    let m_on = sample_manifest("org.example.on", "Enabled Plugin");
    let m_off = sample_manifest("org.example.off", "Disabled Plugin");
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m_on, true),
            PathBuf::from("/tmp/on"),
            None,
        );
        st.register_plugin(
            bridge,
            sample_snapshot(m_off, false),
            PathBuf::from("/tmp/off"),
            None,
        );
    });
    let entries = runtime.plugin_shortcut_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "plugin.org.example.on.run");
    assert_eq!(entries[0].title, "Run Enabled Plugin");
    assert!(!entries[0].missing);

    let bridge = runtime.registry_bridge();
    assert!(
        bridge
            .dispatch_rpc("org.example.on", "api.version", json!({}))
            .is_ok()
    );
    assert!(
        bridge
            .dispatch_rpc("org.example.off", "api.version", json!({}))
            .is_err()
    );
}

// parity: PluginRuntimeTests::pluginCommandsTakeShortcutsUnderThePluginsFilter
#[test]
fn plugin_commands_take_shortcuts_under_the_plugins_filter() {
    let runtime = PluginRuntimeGlobal::new(None);
    let m = sample_manifest("org.example.words", "Word Count");
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/w"),
            None,
        );
    });
    runtime.set_plugin_shortcut("plugin.org.example.words.run", "Ctrl+Alt+W");

    let entries = runtime.plugin_shortcut_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "plugin.org.example.words.run");
    assert_eq!(entries[0].accel, "Alt-Ctrl-W");
    assert!(!entries[0].allows_window_choice);
    assert!(!entries[0].missing);

    runtime.with_state_mut(|st, bridge| {
        st.set_plugin_enabled(bridge, "org.example.words", false);
    });
    let after_disable = runtime.plugin_shortcut_entries();
    assert_eq!(after_disable.len(), 1);
    assert!(after_disable[0].missing);
    assert!(runtime.with_state(|st| {
        st.shortcuts
            .active_shortcut("plugin.org.example.words.run")
            .is_none()
    }));
}

// parity: PluginRuntimeTests::aDefaultShortcutAppliesUnlessTakenOrCleared
#[test]
fn default_shortcut_applies_unless_taken_or_cleared() {
    let runtime = PluginRuntimeGlobal::new(None);
    let mut built_ins = HotkeyMap::new();
    built_ins.insert(
        HotkeyKey {
            id: 1,
            window: HotkeyWindow::Global,
        },
        Hotkey {
            name: "Save Subtitles".to_owned(),
            accel: "Ctrl-S".to_owned(),
        },
    );
    runtime.set_built_in_hotkeys(built_ins);

    let mut m = sample_manifest("org.example.keys", "Keys");
    m.commands.push(ManifestCommand {
        id: "taken".to_owned(),
        title: "Taken".to_owned(),
        icon: String::new(),
        when: Vec::new(),
        description: String::new(),
        palette: true,
    });
    m.keybindings = vec![
        Keybinding {
            command: "run".to_owned(),
            key: "Ctrl+Alt+K".to_owned(),
        },
        Keybinding {
            command: "taken".to_owned(),
            key: "Ctrl+S".to_owned(),
        },
    ];
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/k"),
            None,
        );
    });

    assert_eq!(
        runtime.with_state(|st| st
            .shortcuts
            .active_shortcut("plugin.org.example.keys.run")
            .map(|(_, k)| k.to_owned())),
        Some("Alt-Ctrl-K".to_owned())
    );
    assert!(runtime.with_state(|st| {
        st.shortcuts
            .active_shortcut("plugin.org.example.keys.taken")
            .is_none()
    }));
    let entries = runtime.plugin_shortcut_entries();
    let taken = entries
        .iter()
        .find(|e| e.id == "plugin.org.example.keys.taken")
        .unwrap();
    assert!(taken.taken_default_note.is_some());

    runtime.clear_plugin_shortcut("plugin.org.example.keys.run");
    assert!(runtime.with_state(|st| {
        st.shortcuts
            .active_shortcut("plugin.org.example.keys.run")
            .is_none()
    }));
    let saved: Vec<SavedScriptBinding> = runtime.with_state(|st| st.shortcuts.saved_bindings());
    assert!(
        saved
            .iter()
            .any(|b| b.id == "plugin.org.example.keys.run" && b.shortcut.is_empty())
    );
}

// parity: PluginRuntimeTests::jobsStackNewestFirstAndCancelOffersStopAfterTheGrace
#[test]
fn jobs_stack_newest_first_and_cancel_offers_stop_after_grace() {
    let runtime = PluginRuntimeGlobal::new(None);
    let t0 = Instant::now();
    runtime.with_state_mut(|st, _| {
        st.start_job(
            "j1".to_owned(),
            "org.example.a".to_owned(),
            "First".to_owned(),
            t0,
        );
        st.start_job(
            "j2".to_owned(),
            "org.example.b".to_owned(),
            "Second".to_owned(),
            t0 + Duration::from_millis(10),
        );
        assert_eq!(st.jobs[0].id, "j2");
        assert_eq!(st.jobs[1].id, "j1");
        assert!(st.request_cancel_job("j2", t0 + Duration::from_millis(20)));
        assert!(!st.jobs[0].offers_force_stop(t0 + Duration::from_millis(500)));
        assert!(st.jobs[0].offers_force_stop(t0 + Duration::from_millis(20) + CANCEL_GRACE));
    });
}

// parity: PluginRuntimeTests::rapidJobProgressUpdatesAreCoalesced
#[test]
fn rapid_job_progress_updates_are_coalesced() {
    let runtime = PluginRuntimeGlobal::new(None);
    let t0 = Instant::now();
    runtime.with_state_mut(|st, _| {
        st.start_job(
            "j1".to_owned(),
            "org.example.a".to_owned(),
            "Work".to_owned(),
            t0,
        );
        let emitted1 = st.update_job_progress(
            "j1",
            Some(0.1),
            "10%".to_owned(),
            t0 + Duration::from_millis(5),
        );
        let emitted2 = st.update_job_progress(
            "j1",
            Some(0.2),
            "20%".to_owned(),
            t0 + Duration::from_millis(10),
        );
        let emitted3 = st.update_job_progress(
            "j1",
            Some(0.5),
            "50%".to_owned(),
            t0 + PROGRESS_COALESCE_INTERVAL + Duration::from_millis(10),
        );
        assert!(!emitted1);
        assert!(!emitted2);
        assert!(emitted3);
        assert_eq!(st.jobs[0].coalesced_updates, 2);
        assert_eq!(st.jobs[0].message, "50%");
    });
}

// parity: PluginRuntimeTests::statusItemsChangeThroughTheApiAndGoWhenThePluginStops
#[test]
fn status_items_change_and_go_when_plugin_stops() {
    let runtime = PluginRuntimeGlobal::new(None);
    let m = sample_manifest("org.example.wc", "Word Count");
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/wc"),
            None,
        );
        st.update_status_item(StatusItemState {
            plugin_id: "org.example.wc".to_owned(),
            item_id: "words".to_owned(),
            text: "42 words".to_owned(),
            icon: None,
            tooltip: "Words".to_owned(),
            tone: "normal".to_owned(),
            visible: true,
        });
        assert_eq!(st.status_items.len(), 1);
        st.unregister_plugin_contributions(bridge, "org.example.wc");
        assert!(st.status_items.is_empty());
    });
}

// parity: PluginRuntimeTests::aPanelDrawsWhenShownAndHearsItsWidgets
#[test]
fn panel_draws_when_shown_and_validates_widget_tree() {
    let runtime = PluginRuntimeGlobal::new(None);
    let mut m = sample_manifest("org.example.ui", "UI Plugin");
    m.panels.push(Panel {
        id: "inspector".to_owned(),
        title: "Inspector".to_owned(),
        icon: "plugins".to_owned(),
        area: PanelArea::Right,
        qml: String::new(),
        entry: String::new(),
    });
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/ui"),
            None,
        );
        let ok = st.render_widget_panel(
            "plugin:org.example.ui/inspector",
            json!({
                "kind": "column",
                "children": [
                    { "kind": "label", "text": "Hello", "style": "heading" },
                    { "kind": "button", "id": "go", "text": "Go" }
                ]
            }),
        );
        assert!(ok.is_ok());
        assert!(
            st.widget_panels["plugin:org.example.ui/inspector"]
                .tree
                .is_some()
        );
        let bad = st.render_widget_panel(
            "plugin:org.example.ui/inspector",
            json!({ "kind": "bogus" }),
        );
        assert!(bad.is_err());
    });
}

// parity: PluginRuntimeTests::theSamplePluginsNodeJoinsTheCatalogueWithItsOwnCode
#[test]
fn sample_plugins_node_joins_catalogue_and_removes_when_disabled() {
    let runtime = PluginRuntimeGlobal::new(None);
    let mut m = sample_manifest("org.example.node", "Node Plugin");
    m.tier = TrustTier::Unrestricted;
    m.nodes.push(NodeContribution {
        id: "tint".to_owned(),
        title: "Tint".to_owned(),
        summary: "Tints text".to_owned(),
        file: String::new(),
        inputs: vec![NodePort {
            name: "in".to_owned(),
            port_type: "text".to_owned(),
            fallback: json!(null),
        }],
        outputs: vec![NodePort {
            name: "out".to_owned(),
            port_type: "text".to_owned(),
            fallback: json!(null),
        }],
    });
    let provider = runtime.node_plugin_provider();
    let gen0 = provider.generation();
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/node"),
            None,
        );
    });
    assert!(provider.generation() > gen0);
    let nodes = provider.list_nodes();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, "org.example.node:tint");
    assert!(nodes[0].trusted);

    runtime.with_state_mut(|st, bridge| {
        st.set_plugin_enabled(bridge, "org.example.node", false);
    });
    assert!(provider.list_nodes().is_empty());
    assert_eq!(
        runtime.with_state(|st| st.plugins["org.example.node"].run_state),
        PluginRunState::Stopped
    );
}

// parity: PluginRuntimeTests::aStoppedPluginLosesItsPickerAndItsHandles
#[test]
fn stopped_plugin_loses_its_picker() {
    let runtime = PluginRuntimeGlobal::new(None);
    let m = sample_manifest("org.example.pick", "Picker");
    runtime.with_state_mut(|st, bridge| {
        st.register_plugin(
            bridge,
            sample_snapshot(m, true),
            PathBuf::from("/tmp/pick"),
            None,
        );
        let id = st
            .popups
            .open_quick_pick(
                "org.example.pick",
                &json!({
                    "title": "Pick one",
                    "items": [{ "id": "a", "label": "Alpha" }]
                }),
                true,
                true,
            )
            .expect("opens quick pick");
        assert!(!id.is_empty());
        assert!(st.popups.shown().is_some());

        st.unregister_plugin_contributions(bridge, "org.example.pick");
        assert!(st.popups.shown().is_none());
    });
}

// parity: PluginPopupsTests::theHostShowsThePopupAndPassesTheUsersKeysOn
#[test]
fn host_shows_popup_and_passes_user_keys_on() {
    let runtime = PluginRuntimeGlobal::new(None);
    runtime.with_state_mut(|st, _| {
        let id = st
            .popups
            .open_quick_pick(
                "org.example.pick",
                &json!({
                    "title": "Filter",
                    "items": [
                        { "id": "one", "label": "First" },
                        { "id": "two", "label": "Second" }
                    ]
                }),
                true,
                true,
            )
            .expect("quick pick opens");
        assert!(!id.is_empty());
        st.popups.edit_value("sec");
        st.popups.set_active_item("two");
        st.popups.accept_quick_pick(vec!["two".to_owned()]);
        let delivered = st.popups.take_delivered();
        assert!(delivered.iter().any(|e| e.data["kind"] == "value"));
        assert!(delivered.iter().any(|e| e.data["kind"] == "active"));
        assert!(delivered.iter().any(|e| e.data["kind"] == "accept"));
        st.popups
            .close_quick_pick("org.example.pick", &id)
            .expect("closes quick pick");
        assert!(st.popups.shown().is_none());
    });
}
