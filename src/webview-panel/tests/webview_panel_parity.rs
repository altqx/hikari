#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, WindowId, div, point, px, size,
};
use hikari_plugin_protocol::{
    PanelArea, PluginApiBridge, PluginLifecycleEvent, PluginRpcError, TrustTier, WebViewPanelSpec,
};
use hikari_shell::{
    I18nEntity, I18nHandle, OcclusionRegion, OverlayOcclusion, OverlayOcclusionHandle,
    PanelCatalog, PanelRegistrationStore, install_shell_globals,
};
use hikari_webview_core::{
    DisplaySupport, FULL_TRUST_REQUIRED_ERROR, FakeWebViewBackend, PanelLifecycleState,
    WebViewSnapshot,
};
use hikari_webview_panel::{
    WebViewPanelView, WebViewRuntime, register_webview_panel, unregister_webview_panel,
};
use serde_json::{Value, json};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hikari-webview-panel-{}-{tag}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[derive(Default)]
struct TestBridge {
    warnings: Mutex<Vec<(String, String, String)>>,
    ready_count: AtomicUsize,
    closed_count: AtomicUsize,
}

impl PluginApiBridge for TestBridge {
    fn dispatch_rpc(
        &self,
        _plugin_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, PluginRpcError> {
        match method {
            "lines.count" => Ok(json!({ "count": 2 })),
            "echo" => Ok(json!({ "text": format!("{}!", params["text"].as_str().unwrap_or("")) })),
            other => Err(PluginRpcError::unknown_operation(other)),
        }
    }

    fn notify_panel_ready(&self, _plugin_id: &str, _panel_id: &str) {
        self.ready_count.fetch_add(1, Ordering::Relaxed);
    }

    fn notify_panel_closed(&self, _plugin_id: &str, _panel_id: &str) {
        self.closed_count.fetch_add(1, Ordering::Relaxed);
    }

    fn log_panel_warning(&self, plugin_id: &str, panel_title: &str, message: &str) {
        self.warnings.lock().unwrap().push((
            plugin_id.to_string(),
            panel_title.to_string(),
            message.to_string(),
        ));
    }
}

fn make_spec(root: PathBuf, trust: TrustTier, entry: &str, icon: Option<&str>) -> WebViewPanelSpec {
    WebViewPanelSpec {
        plugin_id: "com.example.board".into(),
        panel_id: "board".into(),
        dock_id: "plugin:com.example.board/board".into(),
        title: "Board".into(),
        icon: icon.map(str::to_string),
        area: PanelArea::Right,
        minimum_size: (220, 100),
        entry: entry.into(),
        plugin_root: root,
        version: "1.0.0".into(),
        trust,
    }
}

fn setup_test_env(
    cx: &mut App,
    backend: Arc<FakeWebViewBackend>,
    bridge: Arc<TestBridge>,
    ledger_path: PathBuf,
    support: DisplaySupport,
) {
    install_shell_globals(cx);
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    let (runtime, _) = WebViewRuntime::new(backend, bridge, ledger_path);
    cx.set_global(runtime.with_support_override(support));
}

fn pump_frames(vcx: &mut VisualTestContext, view: &gpui::Entity<WebViewPanelView>, count: usize) {
    for _ in 0..count {
        let _ = vcx.refresh();
        vcx.update(|_, cx| {
            view.update(cx, |v, cx| v.tick(cx));
        });
        let _ = vcx.refresh();
    }
}

// parity: PluginQmlPanelTests::aFullTrustQmlPanelLoadsOnFirstShowAndReachesItsApi
#[gpui::test]
fn full_trust_panel_loads_on_first_show_and_reaches_its_api(cx: &mut TestAppContext) {
    let dir = temp_dir("first-show");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    fs::write(plugin_root.join("ui/board.html"), b"<h1>v1</h1>").unwrap();
    let ledger_path = dir.join("plugin-panels.json");

    let backend = Arc::new(FakeWebViewBackend::new(false));
    let bridge = Arc::new(TestBridge::default());
    let spec = make_spec(
        plugin_root.clone(),
        TrustTier::Unrestricted,
        "ui/board.html",
        Some("plugins"),
    );

    cx.update(|cx| {
        setup_test_env(
            cx,
            Arc::clone(&backend),
            Arc::clone(&bridge),
            ledger_path.clone(),
            DisplaySupport::ReadyX11,
        );
        register_webview_panel(spec.clone(), cx);
    });

    assert!(backend.records().is_empty());

    let (view, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        WebViewPanelView::new(spec.clone(), i18n, window, cx)
    });
    assert!(backend.records().is_empty());

    pump_frames(vcx, &view, 3);
    assert_eq!(backend.records().len(), 1);
    vcx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(v.lifecycle_state(), &PanelLifecycleState::Ready);
        assert!(v.has_live_webview());
        assert!(v.load_error().is_none());
    });
    assert!(ledger_path.exists());

    backend.emit_ipc(
        0,
        r#"{"kind":"rpc","id":1,"method":"lines.count","params":{}}"#,
    );
    backend.emit_ipc(
        0,
        r#"{"kind":"rpc","id":2,"method":"does.not.exist","params":{}}"#,
    );
    backend.emit_ipc(
        0,
        r#"{"kind":"rpc","id":3,"method":"echo","params":{"text":"hi"}}"#,
    );
    backend.emit_ipc(0, r#"{"kind":"panel_message","payload":{"echo":"ping"}}"#);
    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.drain_ipc(cx);
            v.push_panel_message(&json!({"from": "plugin"}));
        });
    });

    let rec0 = backend.records()[0].clone();
    {
        let r = rec0.lock().unwrap();
        assert_eq!(
            r.initial_url,
            "hikari-plugin://com.example.board/ui/board.html"
        );
        assert!(r.init_script.contains("\"locale\":\"en\""));
        assert!(r.scripts.iter().any(|s| s.contains("\"count\":2")));
        assert!(r.scripts.iter().any(|s| s.contains("unknown_operation")));
        assert!(r.scripts.iter().any(|s| s.contains("hi!")));
        assert!(r.scripts.iter().any(|s| s.contains("\"from\":\"plugin\"")));
    }
    vcx.read(|cx| {
        assert_eq!(view.read(cx).panel_messages(), &[json!({"echo": "ping"})]);
    });

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_plugin_event(&PluginLifecycleEvent::Stopped, None, Some(window), cx);
        });
    });
    vcx.read(|cx| {
        let v = view.read(cx);
        assert_eq!(v.lifecycle_state(), &PanelLifecycleState::Stopped);
        assert!(!v.has_live_webview());
    });
    assert!(
        !ledger_path.exists(),
        "ledger still exists with: {:?}",
        fs::read_to_string(&ledger_path)
    );

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_plugin_event(&PluginLifecycleEvent::Ready, None, Some(window), cx);
        });
    });
    assert_eq!(backend.records().len(), 2);

    fs::write(plugin_root.join("ui/board.html"), b"<h1>v2</h1>").unwrap();
    let mut updated = spec.clone();
    updated.version = "1.0.1".into();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_plugin_event(
                &PluginLifecycleEvent::Reloaded {
                    version: "1.0.1".into(),
                },
                Some(updated),
                Some(window),
                cx,
            );
        });
    });
    assert_eq!(backend.records().len(), 3);

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_plugin_event(&PluginLifecycleEvent::Disabled, None, Some(window), cx);
        });
    });
    vcx.read(|cx| {
        assert_eq!(
            view.read(cx).lifecycle_state(),
            &PanelLifecycleState::Disabled
        );
        assert!(!view.read(cx).has_live_webview());
    });
    assert!(
        !ledger_path.exists(),
        "ledger still exists with: {:?}",
        fs::read_to_string(&ledger_path)
    );

    let catalog = PanelCatalog::new();
    vcx.update(|_, cx| {
        let _ = unregister_webview_panel(&spec.dock_id, Some(&catalog), cx);
        assert!(
            cx.global::<PanelRegistrationStore>()
                .get(&spec.dock_id)
                .is_none()
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

// parity: PluginQmlPanelTests::aQmlPanelThatCantLoadSaysWhyAndLoadsAgainOnceFixed
#[gpui::test]
fn broken_panel_says_why_and_loads_again_once_fixed(cx: &mut TestAppContext) {
    let dir = temp_dir("broken-reload");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    let ledger_path = dir.join("plugin-panels.json");

    let backend = Arc::new(FakeWebViewBackend::new(false));
    let bridge = Arc::new(TestBridge::default());
    let spec = make_spec(
        plugin_root.clone(),
        TrustTier::Unrestricted,
        "ui/board.html",
        None,
    );

    cx.update(|cx| {
        setup_test_env(
            cx,
            Arc::clone(&backend),
            Arc::clone(&bridge),
            ledger_path.clone(),
            DisplaySupport::ReadyX11,
        );
    });

    let (view, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        WebViewPanelView::new(spec.clone(), i18n, window, cx)
    });
    pump_frames(vcx, &view, 3);

    vcx.read(|cx| {
        let v = view.read(cx);
        assert!(!v.has_live_webview());
        let err = v
            .load_error()
            .expect("missing file should report load error");
        assert!(err.starts_with("ui/board.html:"), "unexpected error: {err}");
    });
    assert!(
        !ledger_path.exists(),
        "ledger still exists with: {:?}",
        fs::read_to_string(&ledger_path)
    );
    assert!(
        bridge
            .warnings
            .lock()
            .unwrap()
            .iter()
            .any(|(_, _, msg)| msg.starts_with("Its panel “Board” couldn't load: ui/board.html:"))
    );

    let mut bad_scheme = spec.clone();
    bad_scheme.entry = "https://example.com/evil.html".into();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_plugin_event(
                &PluginLifecycleEvent::Reloaded {
                    version: "1.0.1".into(),
                },
                Some(bad_scheme),
                Some(window),
                cx,
            );
            v.load_again(window, cx);
        });
    });
    vcx.read(|cx| {
        let err = view.read(cx).load_error().expect("external URL rejected");
        assert!(err.contains("disallowed URL scheme"));
    });

    fs::write(plugin_root.join("ui/board.html"), b"<h1>fixed</h1>").unwrap();
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.on_plugin_event(
                &PluginLifecycleEvent::Reloaded {
                    version: "1.0.2".into(),
                },
                Some(spec.clone()),
                Some(window),
                cx,
            );
            v.load_again(window, cx);
        });
    });
    vcx.read(|cx| {
        let v = view.read(cx);
        assert!(v.has_live_webview());
        assert!(v.load_error().is_none());
    });

    let _ = fs::remove_dir_all(&dir);
}

// parity: PluginQmlPanelTests::onlyAFullTrustPluginsQmlPanelLoads
#[gpui::test]
fn only_full_trust_plugin_webview_panel_loads(cx: &mut TestAppContext) {
    let dir = temp_dir("trust-gate");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    fs::write(plugin_root.join("ui/board.html"), b"<h1>nope</h1>").unwrap();

    let backend = Arc::new(FakeWebViewBackend::new(false));
    let bridge = Arc::new(TestBridge::default());
    let spec = make_spec(plugin_root, TrustTier::Restricted, "ui/board.html", None);

    cx.update(|cx| {
        setup_test_env(
            cx,
            Arc::clone(&backend),
            Arc::clone(&bridge),
            dir.join("plugin-panels.json"),
            DisplaySupport::ReadyX11,
        );
    });

    let (view, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        WebViewPanelView::new(spec, i18n, window, cx)
    });
    pump_frames(vcx, &view, 3);

    vcx.read(|cx| {
        let v = view.read(cx);
        assert!(!v.has_live_webview());
        assert_eq!(v.load_error(), Some(FULL_TRUST_REQUIRED_ERROR));
    });
    assert!(backend.records().is_empty());

    let _ = fs::remove_dir_all(&dir);
}

// parity: PluginQmlPanelTests::aPanelOpenWhenHikariSubClosedWaitsForLoadAgain
#[gpui::test]
fn panel_open_when_hikarisub_closed_waits_for_load_again(cx: &mut TestAppContext) {
    let dir = temp_dir("crash-hold");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    fs::write(plugin_root.join("ui/board.html"), b"<h1>ok</h1>").unwrap();
    let ledger_path = dir.join("plugin-panels.json");
    fs::write(&ledger_path, r#"{"loaded":["com.example.board"]}"#).unwrap();

    let backend = Arc::new(FakeWebViewBackend::new(false));
    let bridge = Arc::new(TestBridge::default());
    let spec = make_spec(plugin_root, TrustTier::Unrestricted, "ui/board.html", None);

    cx.update(|cx| {
        setup_test_env(
            cx,
            Arc::clone(&backend),
            Arc::clone(&bridge),
            ledger_path.clone(),
            DisplaySupport::ReadyX11,
        );
    });

    let (view, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        WebViewPanelView::new(spec.clone(), i18n, window, cx)
    });
    pump_frames(vcx, &view, 3);

    vcx.read(|cx| {
        let v = view.read(cx);
        assert!(v.is_held());
        assert!(!v.has_live_webview());
    });
    assert!(backend.records().is_empty());

    vcx.update(|window, cx| {
        view.update(cx, |v, cx| v.load_again(window, cx));
    });
    vcx.read(|cx| {
        let v = view.read(cx);
        assert!(!v.is_held());
        assert!(v.has_live_webview());
    });
    let saved = fs::read_to_string(&ledger_path).unwrap();
    assert!(saved.contains("com.example.board"));

    vcx.update(|_, cx| {
        view.update(cx, |v, cx| v.close_panel(cx));
        cx.global::<WebViewRuntime>()
            .clear_loaded_on_clean_close()
            .unwrap();
    });
    assert!(
        !ledger_path.exists(),
        "ledger still exists with: {:?}",
        fs::read_to_string(&ledger_path)
    );

    let _ = fs::remove_dir_all(&dir);
}

// parity: PluginQmlPanelTests::aPanelIconWithAnUnknownNameDrawsNothingAndWarnsNothing
#[gpui::test]
fn panel_icon_with_unknown_name_draws_nothing_and_warns_nothing(cx: &mut TestAppContext) {
    let dir = temp_dir("unknown-icon");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    fs::write(plugin_root.join("ui/board.html"), b"<h1>ok</h1>").unwrap();

    let backend = Arc::new(FakeWebViewBackend::new(false));
    let bridge = Arc::new(TestBridge::default());
    let spec = make_spec(
        plugin_root,
        TrustTier::Unrestricted,
        "ui/board.html",
        Some("definitely-unknown-icon-role"),
    );

    cx.update(|cx| {
        setup_test_env(
            cx,
            Arc::clone(&backend),
            Arc::clone(&bridge),
            dir.join("plugin-panels.json"),
            DisplaySupport::ReadyX11,
        );
    });

    let (view, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        WebViewPanelView::new(spec, i18n, window, cx)
    });
    pump_frames(vcx, &view, 3);

    vcx.update(|window, cx| {
        assert!(!view.read(cx).icon_valid(window, cx));
    });
    assert!(bridge.warnings.lock().unwrap().is_empty());

    let _ = fs::remove_dir_all(&dir);
}

#[gpui::test]
fn overlay_occlusion_runs_present_before_park_and_fast_paths_non_overlapping(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("occlusion");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    fs::write(plugin_root.join("ui/board.html"), b"<h1>ok</h1>").unwrap();

    let backend = Arc::new(FakeWebViewBackend::new(true));
    backend.set_next_snapshot(WebViewSnapshot::new(
        4,
        4,
        [0x66, 0x44, 0x22, 0xff].repeat(16),
    ));
    let bridge = Arc::new(TestBridge::default());
    let spec = make_spec(plugin_root, TrustTier::Unrestricted, "ui/board.html", None);

    cx.update(|cx| {
        setup_test_env(
            cx,
            Arc::clone(&backend),
            Arc::clone(&bridge),
            dir.join("plugin-panels.json"),
            DisplaySupport::ReadyWindows,
        );
    });

    let (view, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        WebViewPanelView::new(spec, i18n, window, cx)
    });
    pump_frames(vcx, &view, 3);

    let win_id: WindowId = vcx.update(|window, _| window.window_handle().window_id());
    let occ = vcx.read(|cx| cx.global::<OverlayOcclusionHandle>().0.clone());

    let fast_fired = Arc::new(AtomicBool::new(false));
    let fast_flag = Arc::clone(&fast_fired);
    vcx.update(|_, cx| {
        OverlayOcclusion::prepare_and_run(
            &occ,
            win_id,
            OcclusionRegion::Rect(Bounds::new(
                point(px(9000.0), px(9000.0)),
                size(px(50.0), px(50.0)),
            )),
            Duration::from_millis(60),
            cx,
            move |_| {
                fast_flag.store(true, Ordering::SeqCst);
            },
        );
    });
    assert!(fast_fired.load(Ordering::SeqCst));
    assert!(!vcx.read(|cx| view.read(cx).is_parked()));

    let overlap_fired = Arc::new(AtomicBool::new(false));
    let overlap_flag = Arc::clone(&overlap_fired);
    let occ_id = vcx.update(|_, cx| {
        OverlayOcclusion::prepare_and_run(
            &occ,
            win_id,
            OcclusionRegion::Window,
            Duration::from_millis(60),
            cx,
            move |_| {
                overlap_flag.store(true, Ordering::SeqCst);
            },
        );
        occ.update(cx, |o, cx| o.acquire(win_id, OcclusionRegion::Window, cx))
    });

    pump_frames(vcx, &view, 4);
    assert!(overlap_fired.load(Ordering::SeqCst));
    vcx.read(|cx| {
        let v = view.read(cx);
        assert!(v.is_parked());
        assert!(v.has_snapshot());
    });

    vcx.update(|_, cx| {
        occ.update(cx, |o, cx| {
            o.release(occ_id, cx);
        });
    });
    pump_frames(vcx, &view, 4);
    vcx.read(|cx| {
        let v = view.read(cx);
        assert!(!v.is_parked());
        assert!(!v.has_snapshot());
    });

    let rec = backend.records()[0].clone();
    let r = rec.lock().unwrap();
    assert_eq!(r.snapshot_calls, 1);
    assert_eq!(r.focus_parent_calls, 1);

    let _ = fs::remove_dir_all(&dir);
}

#[gpui::test]
fn native_wayland_and_almalinux9_never_touch_backend(cx: &mut TestAppContext) {
    let dir = temp_dir("platform-gates");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    fs::write(plugin_root.join("ui/board.html"), b"<h1>ok</h1>").unwrap();

    for (support, expected) in [
        (
            DisplaySupport::NeedsX11 {
                reason: "Wayland".into(),
            },
            PanelLifecycleState::NeedsX11("Wayland".into()),
        ),
        (
            DisplaySupport::DisabledAlmaLinux9,
            PanelLifecycleState::DisabledAlmaLinux9,
        ),
    ] {
        let backend = Arc::new(FakeWebViewBackend::new(false));
        let bridge = Arc::new(TestBridge::default());
        let spec = make_spec(
            plugin_root.clone(),
            TrustTier::Unrestricted,
            "ui/board.html",
            None,
        );
        cx.update(|cx| {
            setup_test_env(
                cx,
                Arc::clone(&backend),
                Arc::clone(&bridge),
                dir.join("plugin-panels.json"),
                support,
            );
        });
        let (view, vcx) = cx.add_window_view(|window, cx| {
            let i18n = cx.global::<I18nHandle>().0.clone();
            WebViewPanelView::new(spec, i18n, window, cx)
        });
        pump_frames(vcx, &view, 2);
        vcx.read(|cx| {
            assert_eq!(view.read(cx).lifecycle_state(), &expected);
            assert!(!view.read(cx).has_live_webview());
        });
        assert!(backend.records().is_empty());
    }

    let _ = fs::remove_dir_all(&dir);
}

struct SwapHost {
    child: Option<Entity<WebViewPanelView>>,
}

impl Render for SwapHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().size_full();
        if let Some(child) = &self.child {
            root = root.child(child.clone());
        }
        root
    }
}

#[gpui::test]
fn panel_release_while_window_stays_open_cleans_up_hook_tokens_and_ledger(cx: &mut TestAppContext) {
    let dir = temp_dir("release-teardown");
    let plugin_root = dir.join("plugin");
    fs::create_dir_all(plugin_root.join("ui")).unwrap();
    fs::write(plugin_root.join("ui/board.html"), b"<h1>ok</h1>").unwrap();
    let ledger_path = dir.join("plugin-panels.json");

    let backend = Arc::new(FakeWebViewBackend::new(true));
    backend.set_next_snapshot(WebViewSnapshot::new(
        2,
        2,
        [0x11, 0x22, 0x33, 0xff].repeat(4),
    ));
    let bridge = Arc::new(TestBridge::default());
    let spec = make_spec(plugin_root, TrustTier::Unrestricted, "ui/board.html", None);

    cx.update(|cx| {
        setup_test_env(
            cx,
            Arc::clone(&backend),
            Arc::clone(&bridge),
            ledger_path.clone(),
            DisplaySupport::ReadyX11,
        );
    });

    let (host, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let child = cx.new(|cx| WebViewPanelView::new(spec, i18n, window, cx));
        SwapHost { child: Some(child) }
    });

    for _ in 0..3 {
        let _ = vcx.refresh();
        vcx.update(|_, cx| {
            if let Some(child) = host.read(cx).child.clone() {
                child.update(cx, |v, cx| v.tick(cx));
            }
        });
        let _ = vcx.refresh();
    }

    let win_id: WindowId = vcx.update(|window, _| window.window_handle().window_id());
    let occ = vcx.read(|cx| cx.global::<OverlayOcclusionHandle>().0.clone());
    assert_eq!(vcx.read(|cx| occ.read(cx).prepare_hook_count()), 1);
    assert!(ledger_path.exists());
    let rec0 = backend.records()[0].clone();
    assert!(!rec0.lock().unwrap().closed);

    let prepare_fired = Arc::new(AtomicBool::new(false));
    let prepare_flag = Arc::clone(&prepare_fired);
    vcx.update(|_, cx| {
        OverlayOcclusion::prepare_and_run(
            &occ,
            win_id,
            OcclusionRegion::Window,
            Duration::from_secs(60),
            cx,
            move |_| {
                prepare_flag.store(true, Ordering::SeqCst);
            },
        );
    });
    assert!(!prepare_fired.load(Ordering::SeqCst));

    vcx.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.child = None;
            cx.notify();
        });
    });
    let _ = vcx.refresh();
    vcx.run_until_parked();

    assert_eq!(vcx.read(|cx| occ.read(cx).prepare_hook_count()), 0);
    assert!(prepare_fired.load(Ordering::SeqCst));
    assert!(rec0.lock().unwrap().closed);
    assert_eq!(bridge.closed_count.load(Ordering::Relaxed), 1);
    assert!(
        !ledger_path.exists(),
        "ledger still exists after release: {:?}",
        fs::read_to_string(&ledger_path)
    );

    let _ = fs::remove_dir_all(&dir);
}
