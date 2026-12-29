//! L1 versioned C ABI and `libloading` loader for the optional Linux web view add-on (`libhikari_webview.so`).

mod abi;
mod export;
mod loader;

pub use abi::{
    ADDON_LIBRARY_FILENAME, AbiEntryFn, AddonLoadError, CaptureSnapshotFn, CloseFn, CreateChildFn,
    DestroyChildFn, FinishTextMenuFn, HIKARI_WEBVIEW_ABI_MAGIC, HIKARI_WEBVIEW_ABI_SYMBOL,
    HIKARI_WEBVIEW_ABI_VERSION, HikariCallbacksV1, HikariCreateConfigV1, HikariErrSink, HikariRect,
    HikariSlice, HikariSnapshotSink, HikariTextMenu, HikariWebViewAbiV1, ParkOffscreenFn,
    PumpEventsFn, SetBoundsFn, SetVisibleFn, StringOpFn, UnitOpFn,
};
pub use export::export_backend_v1;
pub use loader::DynamicWebViewBackend;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::validate_abi_v1;
    use hikari_plugin_protocol::{PanelArea, TrustTier, WebViewPanelSpec};
    use hikari_webview_core::{
        LimitsProof, LogicalRect, PageTextCommand, PageTextMenu, SnapshotDone, WebViewBackend,
        WebViewCallbacks, WebViewCreateConfig, WebViewHandle, WebViewSnapshot,
    };
    use raw_window_handle::{RawWindowHandle, WaylandWindowHandle, XcbWindowHandle};
    use std::num::NonZeroU32;
    use std::path::{Path, PathBuf};
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, LazyLock, Mutex, OnceLock, mpsc};
    use std::time::Duration;

    fn dummy_x11_parent() -> RawWindowHandle {
        RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(0x1234).unwrap()))
    }

    fn sample_config() -> WebViewCreateConfig {
        let spec = WebViewPanelSpec {
            plugin_id: "demo-plugin".to_owned(),
            panel_id: "main".to_owned(),
            dock_id: "plugin.demo-plugin.main".to_owned(),
            title: "Demo".to_owned(),
            icon: None,
            area: PanelArea::Right,
            minimum_size: (200, 100),
            entry: "panel.html".to_owned(),
            plugin_root: PathBuf::from("/tmp/demo-root"),
            version: "0.1.0".to_owned(),
            trust: TrustTier::Unrestricted,
        };
        WebViewCreateConfig {
            spec,
            init_script: "window.__init = 1;".to_owned(),
            initial_url: "hikari-plugin://demo-plugin/panel.html".to_owned(),
            initial_bounds: LogicalRect::new(10.0, 20.0, 320.0, 240.0),
            https_scheme: false,
            data_folder: PathBuf::from("/tmp/demo-data"),
        }
    }

    #[test]
    fn rejects_null_bad_magic_bad_version_small_size_and_missing_fn() {
        // SAFETY: Null pointer check happens before any dereference.
        let null_err = unsafe { validate_abi_v1(std::ptr::null()) }.err();
        assert_eq!(null_err, Some(AddonLoadError::NullAbiTable));

        let base_ptr = export_backend_v1::<TestBackend>();
        // SAFETY: `export_backend_v1` returns a valid static `HikariWebViewAbiV1`.
        let valid = unsafe { *base_ptr };

        let mut bad_magic = valid;
        bad_magic.magic = 0xDEAD_BEEF;
        // SAFETY: `bad_magic` is a stack-local aligned `HikariWebViewAbiV1`.
        let magic_err = unsafe { validate_abi_v1(&bad_magic) }.err();
        assert_eq!(
            magic_err,
            Some(AddonLoadError::BadMagic { found: 0xDEAD_BEEF })
        );

        let mut bad_ver = valid;
        bad_ver.abi_version = 99;
        // SAFETY: `bad_ver` is a stack-local aligned `HikariWebViewAbiV1`.
        let ver_err = unsafe { validate_abi_v1(&bad_ver) }.err();
        assert_eq!(
            ver_err,
            Some(AddonLoadError::UnsupportedAbiVersion {
                expected: HIKARI_WEBVIEW_ABI_VERSION,
                found: 99,
            })
        );

        let mut small = valid;
        small.struct_size = 16;
        // SAFETY: `small` is a stack-local aligned `HikariWebViewAbiV1`.
        let size_err = unsafe { validate_abi_v1(&small) }.err();
        assert_eq!(
            size_err,
            Some(AddonLoadError::StructTooSmall {
                expected: std::mem::size_of::<HikariWebViewAbiV1>() as u32,
                found: 16,
            })
        );

        let mut empty_name = valid;
        empty_name.backend_name = HikariSlice::from_str("   ");
        // SAFETY: `empty_name` is a stack-local aligned `HikariWebViewAbiV1`.
        let name_err = unsafe { validate_abi_v1(&empty_name) }.err();
        assert_eq!(name_err, Some(AddonLoadError::InvalidBackendName));

        let mut null_fn = valid;
        null_fn.pump_events = None;
        // SAFETY: `null_fn` is a stack-local aligned `HikariWebViewAbiV1`.
        let fn_err = unsafe { validate_abi_v1(&null_fn) }.err();
        assert_eq!(fn_err, Some(AddonLoadError::MissingFunction("pump_events")));
    }

    #[test]
    fn rejects_relative_and_missing_library_paths() {
        assert_eq!(
            DynamicWebViewBackend::load_from_path(Path::new("libhikari_webview.so")).err(),
            Some(AddonLoadError::RelativePath)
        );
        let missing = std::env::temp_dir().join("hikari-nonexistent-webview-addon-99999.so");
        assert!(matches!(
            DynamicWebViewBackend::load_from_path(&missing),
            Err(AddonLoadError::LibraryOpenFailed(_))
        ));
    }

    const TEXT_MENU: PageTextMenu = PageTextMenu {
        at: (0.25, 0.5),
        can_undo: true,
        can_redo: false,
        can_copy: false,
        can_paste: true,
    };

    #[derive(Default)]
    struct TestState {
        pumps: AtomicUsize,
        events: Mutex<Vec<String>>,
        drop_order: Mutex<Vec<&'static str>>,
        drop_snapshot_without_calling: AtomicBool,
        panic_on_eval: AtomicBool,
    }

    fn test_state() -> &'static TestState {
        static STATE: OnceLock<TestState> = OnceLock::new();
        STATE.get_or_init(TestState::default)
    }

    #[derive(Default)]
    struct TestBackend;

    struct TestHandle {
        callbacks: WebViewCallbacks,
    }

    impl WebViewHandle for TestHandle {
        fn set_bounds(&mut self, rect: LogicalRect) -> Result<(), String> {
            test_state()
                .events
                .lock()
                .unwrap()
                .push(format!("bounds:{},{}", rect.width, rect.height));
            Ok(())
        }

        fn set_visible(&mut self, visible: bool) -> Result<(), String> {
            test_state()
                .events
                .lock()
                .unwrap()
                .push(format!("visible:{visible}"));
            Ok(())
        }

        fn park_offscreen(&mut self, _rect: LogicalRect) -> Result<(), String> {
            test_state().events.lock().unwrap().push("park".to_owned());
            Ok(())
        }

        fn set_scale(&mut self, scale: f32) -> Result<(), String> {
            let event = format!("scale:{scale}");
            test_state().events.lock().unwrap().push(event);
            Ok(())
        }

        fn cut_out(&mut self, places: &[LogicalRect]) -> Result<(), String> {
            let widths: Vec<f32> = places.iter().map(|place| place.width).collect();
            let event = format!("cut_out:{widths:?}");
            test_state().events.lock().unwrap().push(event);
            Ok(())
        }

        fn evaluate_script(&self, js: &str) -> Result<(), String> {
            if test_state().panic_on_eval.load(Ordering::Relaxed) {
                panic!("boom inside addon");
            }
            if js == "emit" {
                (self.callbacks.on_ipc)("hello-ipc".to_owned());
                (self.callbacks.on_blocked_navigation)("https://bad.example".to_owned());
                (self.callbacks.on_blocked_popup)("https://popup.example".to_owned());
                (self.callbacks.on_text_menu)(TEXT_MENU);
                return Ok(());
            }
            Err(format!("eval-err:{js}"))
        }

        fn load_url(&self, url: &str) -> Result<(), String> {
            test_state()
                .events
                .lock()
                .unwrap()
                .push(format!("url:{url}"));
            Ok(())
        }

        fn focus(&self) -> Result<(), String> {
            test_state().events.lock().unwrap().push("focus".to_owned());
            Ok(())
        }

        fn focus_parent(&self) -> Result<(), String> {
            test_state()
                .events
                .lock()
                .unwrap()
                .push("focus_parent".to_owned());
            Ok(())
        }

        fn finish_text_menu(&self, chosen: Option<PageTextCommand>) -> Result<(), String> {
            let event = format!("text_menu:{chosen:?}");
            test_state().events.lock().unwrap().push(event);
            Ok(())
        }

        fn capture_snapshot(&self, _scale_factor: f32, done: SnapshotDone) {
            if test_state()
                .drop_snapshot_without_calling
                .load(Ordering::Relaxed)
            {
                drop(done);
                return;
            }
            std::thread::spawn(move || {
                let snap = WebViewSnapshot::new(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]);
                done(snap, 42);
            });
        }

        fn close(&mut self) {
            test_state().drop_order.lock().unwrap().push("close");
        }
    }

    impl Drop for TestHandle {
        fn drop(&mut self) {
            test_state().drop_order.lock().unwrap().push("handle_drop");
        }
    }

    static LIMITS: LazyLock<LimitsProof> = LazyLock::new(LimitsProof::default);

    impl WebViewBackend for TestBackend {
        fn name(&self) -> &'static str {
            "wry"
        }

        fn limits_proof(&self) -> &LimitsProof {
            &LIMITS
        }

        fn uses_https_scheme(&self) -> bool {
            false
        }

        fn create_child(
            &self,
            _parent: RawWindowHandle,
            config: WebViewCreateConfig,
            callbacks: WebViewCallbacks,
        ) -> Result<Box<dyn WebViewHandle>, String> {
            assert_eq!(config.data_folder, sample_config().data_folder);
            test_state()
                .events
                .lock()
                .unwrap()
                .push(format!("create:{}", config.spec.plugin_id));
            Ok(Box::new(TestHandle { callbacks }))
        }

        fn pump_events(&self) {
            test_state().pumps.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn round_trips_all_ops_callbacks_async_snapshot_panic_and_drop_order() {
        let state = test_state();
        state.events.lock().unwrap().clear();
        state.drop_order.lock().unwrap().clear();
        state.pumps.store(0, Ordering::Relaxed);
        state
            .drop_snapshot_without_calling
            .store(false, Ordering::Relaxed);
        state.panic_on_eval.store(false, Ordering::Relaxed);

        // SAFETY: `export_backend_v1` pins a `'static` validated ABI table.
        let backend =
            unsafe { DynamicWebViewBackend::from_static_abi(export_backend_v1::<TestBackend>()) }
                .expect("valid ABI");
        assert_eq!(backend.addon_name(), "wry");
        assert_eq!(backend.name(), "wry-addon");
        assert!(!backend.uses_https_scheme());

        let wayland = RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::dangling()));
        assert!(
            backend
                .create_child(wayland, sample_config(), WebViewCallbacks::default())
                .is_err()
        );

        struct CallbackDropProbe;
        impl Drop for CallbackDropProbe {
            fn drop(&mut self) {
                test_state()
                    .drop_order
                    .lock()
                    .unwrap()
                    .push("callbacks_drop");
            }
        }

        let got_ipc = Arc::new(Mutex::new(Vec::new()));
        let got_nav = Arc::new(Mutex::new(Vec::new()));
        let got_pop = Arc::new(Mutex::new(Vec::new()));
        let got_menu = Arc::new(Mutex::new(Vec::new()));
        let probe = Arc::new(CallbackDropProbe);

        let callbacks = WebViewCallbacks {
            on_ipc: {
                let got = Arc::clone(&got_ipc);
                let _p = Arc::clone(&probe);
                Arc::new(move |m| {
                    let _ = &_p;
                    got.lock().unwrap().push(m);
                })
            },
            on_blocked_navigation: {
                let got = Arc::clone(&got_nav);
                Arc::new(move |u| got.lock().unwrap().push(u))
            },
            on_blocked_popup: {
                let got = Arc::clone(&got_pop);
                Arc::new(move |u| got.lock().unwrap().push(u))
            },
            on_text_menu: {
                let got = Arc::clone(&got_menu);
                Arc::new(move |menu| got.lock().unwrap().push(menu))
            },
        };
        drop(probe);

        let mut handle = backend
            .create_child(dummy_x11_parent(), sample_config(), callbacks)
            .expect("create_child");
        handle
            .set_bounds(LogicalRect::new(0.0, 0.0, 400.0, 300.0))
            .unwrap();
        handle.set_visible(true).unwrap();
        handle
            .park_offscreen(LogicalRect::new(0.0, 0.0, 400.0, 300.0))
            .unwrap();
        handle
            .cut_out(&[5.0, 7.0].map(|width| LogicalRect::new(0.0, 0.0, width, 1.0)))
            .unwrap();
        handle.cut_out(&[]).unwrap();
        handle.set_scale(1.5).unwrap();
        handle
            .load_url("hikari-plugin://demo-plugin/next.html")
            .unwrap();
        handle.focus().unwrap();
        handle.focus_parent().unwrap();
        assert_eq!(
            *state.events.lock().unwrap(),
            [
                "create:demo-plugin",
                "bounds:400,300",
                "visible:true",
                "park",
                "cut_out:[5.0, 7.0]",
                "cut_out:[]",
                "scale:1.5",
                "url:hikari-plugin://demo-plugin/next.html",
                "focus",
                "focus_parent",
            ]
        );
        handle.evaluate_script("emit").unwrap();
        assert_eq!(handle.evaluate_script("fail").unwrap_err(), "eval-err:fail");
        let chosen = [
            None,
            Some(PageTextCommand::Undo),
            Some(PageTextCommand::SelectAll),
        ];
        for chosen in chosen {
            handle.finish_text_menu(chosen).unwrap();
            let finished = state.events.lock().unwrap().pop();
            assert_eq!(finished, Some(format!("text_menu:{chosen:?}")));
        }

        state.panic_on_eval.store(true, Ordering::Relaxed);
        let panic_err = handle.evaluate_script("boom").unwrap_err();
        assert!(panic_err.contains("boom inside addon"), "{panic_err}");
        state.panic_on_eval.store(false, Ordering::Relaxed);

        let (tx, rx) = mpsc::channel();
        handle.capture_snapshot(
            1.0,
            Box::new(move |snap, elapsed| {
                let _ = tx.send((snap, elapsed));
            }),
        );
        let (snap, elapsed) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(elapsed, 42);
        let snap = snap.expect("snapshot");
        assert_eq!((snap.width, snap.height), (2, 1));
        assert_eq!(snap.bgra, vec![1, 2, 3, 4, 5, 6, 7, 8]);

        state
            .drop_snapshot_without_calling
            .store(true, Ordering::Relaxed);
        let (drop_tx, drop_rx) = mpsc::channel();
        handle.capture_snapshot(
            1.0,
            Box::new(move |snap, _| {
                let _ = drop_tx.send(snap);
            }),
        );
        assert_eq!(drop_rx.recv_timeout(Duration::from_secs(5)).unwrap(), None);

        backend.pump_events();
        assert_eq!(state.pumps.load(Ordering::Relaxed), 1);

        handle.close();
        drop(handle);

        assert_eq!(*got_ipc.lock().unwrap(), vec!["hello-ipc"]);
        assert_eq!(*got_nav.lock().unwrap(), vec!["https://bad.example"]);
        assert_eq!(*got_pop.lock().unwrap(), vec!["https://popup.example"]);
        assert_eq!(*got_menu.lock().unwrap(), vec![TEXT_MENU]);
        assert_eq!(
            *state.drop_order.lock().unwrap(),
            vec!["close", "handle_drop", "callbacks_drop"]
        );
    }
}
