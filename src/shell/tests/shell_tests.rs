use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui::{AppContext, BorrowAppContext, Point, Size, px};
use hikari_document::{DocumentTime, PlaybackCursor, Selection, SessionDiff};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, Defaults, HotkeyOverride, WindowId, ids};
use hikari_shell::{
    AppLinkRouter, CaptureRefusal, CommandAvailability, CommandError, CommandRegistry,
    ContextMenuHost, ContextMenuSpec, CrashFrame, CrashRecord, CrashScrubber, DialogButton,
    DialogControl, DialogHost, DialogMemoryStore, DialogRequest, DialogResult, DialogSpec,
    DialogValue, DockPanelEntry, DockPlacement, DocumentSessionEntity, FileDialogRole, FileFilter,
    ForwardedLaunchQueue, ForwardedRequest, HotkeyCapture, HotkeyWindow, I18nEntity, Keymap,
    LastDirMemory, MAX_TOASTS, MenuBarHost, MenuItem, PanelDescriptor, PanelRegistrationStore,
    ProgressSlot, SettingsEntity, SharedSessionEntity, StatusAlignment, StatusBarHost, ToastHost,
    ToastLevel, WindowRequest, WorkspaceEntity, accel_of_portable, accepted_dialog_value,
    alias_of_legacy_name, audio_default_hotkeys, cancel_answer, capture_hotkey, clamp_popup_origin,
    default_menu_bar, diagnose_freeze, display_shortcut, ensure_default_extension,
    filter_matching_paths, format_accel, format_crash_record, format_plugins_busy,
    format_selection_status, hotkey_actions, hotkey_id_of, hotkey_name, hotkey_symbol,
    hotkey_window_of, install_shell_globals, is_ai_command, is_app_link, is_question,
    is_retired_hotkey, launch_files, legacy_name_of, lyrics_filters, main_default_hotkeys,
    parse_accel, parse_app_link, parse_crash_record, parse_file_url, parse_legacy_script_hotkeys,
    parse_mnemonic, portable_keys, same_dialog, subtitles_filters, text_field_owns_key,
    text_filters,
};
use serde_json::json;

#[test]
fn hotkey_tables_match_qt_final_and_round_trip() {
    assert_eq!(hotkey_actions().len(), 493);
    assert_eq!(main_default_hotkeys().len(), 131);
    assert_eq!(audio_default_hotkeys().len(), 28);

    for action in hotkey_actions() {
        assert_eq!(hotkey_id_of(action.symbol), Some(action.id));
        assert_eq!(hotkey_symbol(action.id), Some(action.symbol));
    }

    assert_eq!(hotkey_id_of("GLOBAL_OPEN_SUBS"), Some(5100));
    assert_eq!(hotkey_window_of(1010), HotkeyWindow::Audio);
    assert_eq!(hotkey_window_of(2000), HotkeyWindow::Video);
    assert_eq!(hotkey_window_of(3010), HotkeyWindow::Editor);
    assert_eq!(hotkey_window_of(3105), HotkeyWindow::Editor);
    assert_eq!(hotkey_window_of(4514), HotkeyWindow::Grid);
    assert_eq!(hotkey_window_of(5100), HotkeyWindow::Global);
    assert_eq!(hotkey_window_of(6000), HotkeyWindow::NodeGraph);
    assert!(is_retired_hotkey(5015));
    assert!(is_retired_hotkey(5022));
    assert!(!is_retired_hotkey(5100));
    assert!(is_ai_command("GLOBAL_AI_ASSISTANT") || is_ai_command("GLOBAL_QUICK_FIX_AI"));
    assert!(!is_ai_command("GLOBAL_OPEN_SUBS"));
    assert!(hotkey_name(5100).is_some());
}

#[test]
fn accel_parsing_formatting_and_text_field_rules() {
    for sample in [
        "Ctrl-Shift-O",
        "Alt-F4",
        "Ctrl-S",
        "PgDn",
        "PgUp",
        "Num +",
        "Num 0",
        "Num Enter",
        "Enter",
        "Backspace",
        "Space",
    ] {
        let ks = parse_accel(sample).unwrap_or_else(|| panic!("failed to parse {sample}"));
        assert_eq!(format_accel(&ks).as_deref(), Some(sample));
    }

    assert_eq!(display_shortcut("Ctrl-Shift-O"), "Ctrl+Shift+O");
    assert_eq!(display_shortcut("Num +"), "Num++");
    assert_eq!(display_shortcut("Num 5"), "Num+5");
    assert_eq!(accel_of_portable("Ctrl+Shift+O"), "Ctrl-Shift-O");
    assert_eq!(accel_of_portable("Num++"), "Num +");
    assert_eq!(accel_of_portable("Ctrl+PgDown"), "Ctrl-PgDn");
    assert_eq!(portable_keys("Ctrl-Shift--"), "Ctrl+Shift+-");

    let ctrl_c = parse_accel("Ctrl-C").unwrap();
    assert!(text_field_owns_key(&ctrl_c, false));
    let num1 = parse_accel("Num 1").unwrap();
    assert!(text_field_owns_key(&num1, false));
    assert!(!text_field_owns_key(&num1, true));
    let ctrl_o = parse_accel("Ctrl-O").unwrap();
    assert!(!text_field_owns_key(&ctrl_o, false));

    let plain_a = parse_accel("A").unwrap();
    assert_eq!(
        capture_hotkey(&plain_a, HotkeyWindow::Global, None),
        HotkeyCapture::Refused(CaptureRefusal::NeedsModifier)
    );
    assert_eq!(
        capture_hotkey(&ctrl_c, HotkeyWindow::Global, None),
        HotkeyCapture::Refused(CaptureRefusal::ReservedClipboard)
    );
    let alt_f4 = parse_accel("Alt-F4").unwrap();
    assert_eq!(
        capture_hotkey(&alt_f4, HotkeyWindow::Global, Some(5001)),
        HotkeyCapture::Refused(CaptureRefusal::ReservedAltF4)
    );
    assert_eq!(
        capture_hotkey(&alt_f4, HotkeyWindow::Global, Some(5263)),
        HotkeyCapture::Accepted("Alt-F4".to_owned())
    );
}

#[test]
fn keymap_defaults_overrides_and_scope_resolution() {
    let mut keymap = Keymap::with_defaults();
    assert!(keymap.binding_count() >= 150);

    let ctrl_t = parse_accel("Ctrl-T").unwrap();
    assert_eq!(
        keymap.resolve_keystroke(HotkeyWindow::Grid, &ctrl_t, false, false),
        Some("GLOBAL_ADD_PAGE")
    );

    let g_key = parse_accel("G").unwrap();
    assert_eq!(
        keymap.resolve_keystroke(HotkeyWindow::Audio, &g_key, false, false),
        Some("AUDIO_COMMIT_ALT")
    );

    keymap.apply_overrides(&[
        HotkeyOverride {
            window: "global".to_owned(),
            action: "GLOBAL_ADD_PAGE".to_owned(),
            shortcut: "Ctrl+Shift+T".to_owned(),
        },
        HotkeyOverride {
            window: "global".to_owned(),
            action: "5015".to_owned(),
            shortcut: "Ctrl+9".to_owned(),
        },
    ]);
    assert_eq!(
        keymap.shortcut_for("GLOBAL_ADD_PAGE", Some(HotkeyWindow::Global)),
        Some("Ctrl-Shift-T")
    );
    assert_eq!(
        keymap.resolve_keystroke(HotkeyWindow::Global, &ctrl_t, false, false),
        None
    );

    keymap.apply_automation_hotkeys(&[AutomationHotkey {
        id: "demo.lua:0".to_owned(),
        shortcut: "Ctrl+Alt+M".to_owned(),
        window: "global".to_owned(),
        name: "Demo".to_owned(),
        script_sha256: String::new(),
    }]);
    let ctrl_alt_m = parse_accel("Alt-Ctrl-M").unwrap();
    assert_eq!(
        keymap.resolve_keystroke(HotkeyWindow::Grid, &ctrl_alt_m, false, false),
        Some("automation:demo.lua:0")
    );

    assert_eq!(
        alias_of_legacy_name(&legacy_name_of("clean.lua", 2)),
        Some("clean.lua:2".to_owned())
    );
    let legacy = parse_legacy_script_hotkeys("Script clean.lua-0=Ctrl-Shift-K\nIGNORED=1\n");
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].alias, "clean.lua:0");
    assert_eq!(legacy[0].keys, "Ctrl+Shift+K");
}

#[test]
fn menu_bar_and_shell_fluent_ids_resolve_in_bundled_english() {
    let i18n = I18n::bundled();
    let bar = default_menu_bar();
    assert_eq!(bar.menus.len(), 8);
    assert_eq!(bar.find_by_mnemonic('f', &i18n), Some(0));
    assert_eq!(bar.find_by_mnemonic('e', &i18n), Some(1));

    let mut ids = Vec::new();
    bar.collect_fluent_ids(&mut ids);
    assert!(ids.len() >= 200);
    for id in ids {
        assert!(
            i18n.try_get(id).is_some(),
            "menu bar references missing Fluent ID `{id}`"
        );
    }

    for filter in subtitles_filters()
        .into_iter()
        .chain(lyrics_filters())
        .chain(text_filters())
    {
        assert!(
            i18n.try_get(filter.label_ftl.as_ref()).is_some(),
            "file filter references missing Fluent ID `{}`",
            filter.label_ftl
        );
    }

    for required in [
        "main-window-ok",
        "main-window-cancel",
        "main-window-close",
        "status-bar-stop",
    ] {
        assert!(
            i18n.try_get(required).is_some(),
            "missing required shell Fluent ID `{required}`"
        );
    }

    let parsed = parse_mnemonic("Save &as…");
    assert_eq!(parsed.text, "Save as…");
    assert_eq!(parsed.mnemonic, Some('a'));
    let escaped = parse_mnemonic("Search && &Replace");
    assert_eq!(escaped.text, "Search & Replace");
    assert_eq!(escaped.mnemonic, Some('r'));

    assert_eq!(format_selection_status(&i18n, 1, 0), "1 line selected");
    assert!(format_selection_status(&i18n, 4, 2).contains("4"));
    assert!(format_plugins_busy(&i18n, 1).contains("1"));
    assert!(format_plugins_busy(&i18n, 3).contains("3"));
}

#[test]
fn dialog_memory_and_popup_clamping() {
    let req = DialogRequest {
        controls: vec![
            DialogControl {
                kind: "intedit".to_owned(),
                name: "count".to_owned(),
                int_min: 1,
                int_max: 10,
                initial: DialogValue::Integer(2),
                ..Default::default()
            },
            DialogControl {
                kind: "dropdown".to_owned(),
                name: "mode".to_owned(),
                items: vec!["fast".to_owned(), "accurate".to_owned()],
                initial: DialogValue::Text("fast".to_owned()),
                ..Default::default()
            },
        ],
        buttons: vec!["OK".to_owned(), "Cancel".to_owned()],
        button_ids: vec!["ok".to_owned(), "cancel".to_owned()],
    };

    assert!(same_dialog(&req, &req));
    assert!(!is_question(&req));
    assert!(cancel_answer(&req, 1));
    assert!(!cancel_answer(&req, 0));
    assert_eq!(
        accepted_dialog_value(&req.controls[0], &DialogValue::Integer(99)),
        Some(DialogValue::Integer(10))
    );
    assert_eq!(
        accepted_dialog_value(&req.controls[1], &DialogValue::Text("invalid".to_owned())),
        None
    );

    let mut store = DialogMemoryStore::new();
    let answer = DialogResult {
        pressed: 0,
        values: vec![
            DialogValue::Integer(7),
            DialogValue::Text("accurate".to_owned()),
        ],
    };
    store.record("macro.demo", &req, &answer);

    let prefilled = store.prefill("macro.demo", &req);
    assert_eq!(prefilled.values[0], DialogValue::Integer(7));
    assert_eq!(
        prefilled.values[1],
        DialogValue::Text("accurate".to_owned())
    );

    let mut changed_default = req.clone();
    changed_default.controls[0].initial = DialogValue::Integer(5);
    let safe = store.prefill("macro.demo", &changed_default);
    assert_eq!(safe.values[0], DialogValue::Integer(5));
    assert_eq!(safe.values[1], DialogValue::Text("accurate".to_owned()));

    let clamped = clamp_popup_origin(
        Point {
            x: px(750.0),
            y: px(550.0),
        },
        Size {
            width: px(220.0),
            height: px(160.0),
        },
        Size {
            width: px(800.0),
            height: px(600.0),
        },
    );
    assert_eq!(clamped.x, px(576.0));
    assert_eq!(clamped.y, px(436.0));
}

#[test]
fn file_filters_and_last_dir_memory() {
    let ass = Path::new("/tmp/show/ep01.ASS");
    let filters = subtitles_filters();
    assert!(filters[0].matches(ass));
    assert!(!FileFilter::new("documents-text-files-txt", ["txt"]).matches(ass));

    let chosen = ensure_default_extension(PathBuf::from("/tmp/out"), &filters, None);
    assert_eq!(chosen, PathBuf::from("/tmp/out.ass"));

    let strict = vec![FileFilter::new("documents-text-files-txt", ["txt"])];
    let filtered = filter_matching_paths(
        vec![PathBuf::from("a.txt"), PathBuf::from("b.mkv")],
        &strict,
    );
    assert_eq!(filtered, vec![PathBuf::from("a.txt")]);

    let mut mem = LastDirMemory::new();
    mem.remember_chosen(FileDialogRole::Subtitles, ass, false);
    assert_eq!(
        mem.directory_for(FileDialogRole::Subtitles),
        Some(Path::new("/tmp/show"))
    );
    let resolved = mem.resolve(
        FileDialogRole::Subtitles,
        None,
        Some(Path::new("/fallback/other.ass")),
        None,
        WindowId(0),
    );
    assert_eq!(resolved, PathBuf::from("/tmp/show"));
}

#[test]
fn launch_args_app_links_and_crash_records() {
    assert!(is_app_link("hikarisub://plugin/install?id=foo"));
    assert!(is_app_link("HIKARISUB://settings/theme"));
    assert!(!is_app_link("https://example.com"));

    let link = parse_app_link("hikarisub://Plugin/install?id=abc").unwrap();
    assert_eq!(link.host, "plugin");
    assert_eq!(link.path, "install");
    assert_eq!(link.query, "id=abc");

    assert_eq!(
        parse_file_url("file:///tmp/my%20ep.ass"),
        Some(PathBuf::from("/tmp/my ep.ass"))
    );
    assert_eq!(
        parse_file_url("file:///C:/Users/alice/ep%2001.ass"),
        Some(PathBuf::from("C:/Users/alice/ep 01.ass"))
    );
    assert_eq!(parse_file_url("file://remote.host/tmp/ep.ass"), None);

    let files = launch_files(
        [
            "--flag",
            "ep01.ass",
            "file:///tmp/ep02.ass",
            "hikarisub://settings/theme",
        ],
        Path::new("/work/sub"),
    );
    assert_eq!(files.len(), 3);
    assert_eq!(
        PathBuf::from(&files[0]),
        Path::new("/work/sub").join("ep01.ass")
    );
    assert_eq!(PathBuf::from(&files[1]), Path::new("/tmp").join("ep02.ass"));
    assert_eq!(files[2], "hikarisub://settings/theme");

    let mut queue = ForwardedLaunchQueue::new();
    queue.take_request(ForwardedRequest {
        files,
        activation_token: "tok-1".to_owned(),
        window: WindowRequest::New,
        pick_folder: true,
    });
    assert!(!queue.is_empty());
    let drained = queue.drain();
    assert_eq!(drained.files.len(), 2);
    assert_eq!(drained.link.as_deref(), Some("hikarisub://settings/theme"));
    assert_eq!(drained.activation_token.as_deref(), Some("tok-1"));
    assert_eq!(drained.window_request, WindowRequest::New);
    assert!(drained.pick_folder);
    assert!(queue.is_empty());

    let rec = CrashRecord {
        version: "0.1.0-beta.7".to_owned(),
        record_type: "freeze".to_owned(),
        mechanism: "watchdog".to_owned(),
        seconds: Some(12),
        startup: true,
        cpu_ms: Some(1500),
        load: Some(2.25),
        memory_stall_ms: Some(300),
        memory_load: Some(92),
        diagnosis: diagnose_freeze(12_000, Some(1500), Some(2.25), Some(300), Some(92))
            .map(str::to_owned),
        frames: vec![CrashFrame {
            module: "hikarisub".to_owned(),
            offset: 0x1234,
            base: Some(0x1000),
            debug_id: Some("11111111-2222-3333-4444-555555555555".to_owned()),
        }],
        render_frames: vec![CrashFrame {
            module: "libgpui".to_owned(),
            offset: 0x5678,
            base: None,
            debug_id: None,
        }],
    };
    assert_eq!(rec.diagnosis.as_deref(), Some("starved"));
    let text = format_crash_record(&rec);
    let reparsed = parse_crash_record(&text).expect("crash record parses back");
    assert_eq!(reparsed, rec);
}

#[test]
fn crash_scrubber_scrubs_known_texts_paths_names_and_quotes() {
    let mut scrubber = CrashScrubber::new();
    scrubber.set_known_names(Box::new(|| vec!["Episode 01.ass".to_owned()]));
    scrubber.set_known_texts(
        Box::new(|| {
            vec![
                "Kenta waits at the station, line 1.42".to_owned(),
                "short".to_owned(),
            ]
        }),
        Some(Box::new(|| vec![1, 1, 0])),
    );

    let scrubbed = scrubber.scrub(
        "macro printed: Kenta waits at the station, line 1.42 in /home/alice/Episode 01.ass with font \"SecretFont\" and \"secret quote\"",
    );
    assert!(!scrubbed.contains("Kenta waits"));
    assert!(!scrubbed.contains("/home/alice"));
    assert!(!scrubbed.contains("Episode 01.ass"));
    assert!(!scrubbed.contains("SecretFont"));
    assert!(!scrubbed.contains("secret quote"));
    assert!(scrubbed.contains("file1.ass"));
    assert!(scrubbed.contains("\u{2039}font\u{203A}"));
    assert!(scrubbed.contains("\u{2039}text\u{203A}"));

    let mut unkeyed = CrashScrubber::new();
    unkeyed.set_known_texts(
        Box::new(|| {
            vec![
                "Kenta waits at the station, line 0.9".to_owned(),
                "Other equal-length subtitle line 1.2".to_owned(),
                "Kenta waits at the station, line 0.9".to_owned(),
            ]
        }),
        None,
    );
    let out = unkeyed.scrub("notice: Kenta waits at the station, line 0.9");
    assert!(!out.contains("Kenta waits"));
    assert!(out.contains("\u{2039}text\u{203A}"));

    let mut keyed_dups = CrashScrubber::new();
    keyed_dups.set_known_texts(
        Box::new(|| {
            vec![
                "alpha beta".to_owned(),
                "gamma delt".to_owned(),
                "alpha beta".to_owned(),
                "gamma delt".to_owned(),
            ]
        }),
        Some(Box::new(|| vec![1])),
    );
    assert_eq!(
        keyed_dups.scrub("said alpha beta and gamma delt"),
        "said \u{2039}text\u{203A} and \u{2039}text\u{203A}"
    );
}

#[test]
fn headless_gpui_shell_commands_hosts_and_adapters() {
    let ran = Arc::new(AtomicBool::new(false));
    let ran_inner = Arc::clone(&ran);

    gpui_platform::headless().run(move |cx| {
        install_shell_globals(cx);

        let observed = Arc::new(AtomicUsize::new(0));
        let observed_cb = Arc::clone(&observed);
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.add_observer(move |_, _, _| {
                observed_cb.fetch_add(1, Ordering::Relaxed);
            });
            reg.register_handler("GLOBAL_OPEN_SUBS", |args, _window, _cx| {
                let path = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("default.ass");
                Ok(json!({ "opened": path }))
            });
            reg.register_handler("GLOBAL_SAVE_SUBS", |_args, window, _cx| {
                if window.is_none() {
                    return Err(CommandError::WindowRequired("GLOBAL_SAVE_SUBS".to_owned()));
                }
                Ok(json!({ "saved": true }))
            });
        });

        let ok = CommandRegistry::dispatch_global(
            "GLOBAL_OPEN_SUBS",
            &json!({ "path": "ep01.ass" }),
            None,
            cx,
        );
        assert_eq!(ok, Ok(json!({ "opened": "ep01.ass" })));
        assert_eq!(observed.load(Ordering::Relaxed), 1);

        let needs_win = CommandRegistry::dispatch_global(
            "GLOBAL_SAVE_SUBS",
            &serde_json::Value::Null,
            None,
            cx,
        );
        assert_eq!(
            needs_win,
            Err(CommandError::WindowRequired("GLOBAL_SAVE_SUBS".to_owned()))
        );

        let missing =
            CommandRegistry::dispatch_global("NO_SUCH_COMMAND", &serde_json::Value::Null, None, cx);
        assert_eq!(
            missing,
            Err(CommandError::NotFound("NO_SUCH_COMMAND".to_owned()))
        );

        assert_eq!(
            cx.global::<CommandRegistry>().recent_commands(),
            vec!["GLOBAL_OPEN_SUBS".to_owned()]
        );

        // AI command hidden until AI is enabled
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler("GLOBAL_TEST_AI", |_, _, _| Ok(json!(true)));
        });
        assert_eq!(
            cx.global::<CommandRegistry>()
                .availability("GLOBAL_TEST_AI", cx),
            CommandAvailability::Hidden
        );
        cx.update_global::<CommandRegistry, _>(|reg, _| reg.set_ai_enabled(true));
        assert_eq!(
            cx.global::<CommandRegistry>()
                .availability("GLOBAL_TEST_AI", cx),
            CommandAvailability::Enabled
        );

        // App link router
        let routed = Arc::new(AtomicBool::new(false));
        let routed_cb = Arc::clone(&routed);
        cx.update_global::<AppLinkRouter, _>(|router, _| {
            router.register_host("settings", move |link, _| {
                routed_cb.store(link.path == "theme", Ordering::Relaxed);
                true
            });
        });
        assert!(
            cx.global::<AppLinkRouter>()
                .can_handle("hikarisub://settings/theme")
        );
        let did_route = {
            let mut router = AppLinkRouter::new();
            let flag = Arc::clone(&routed);
            router.register_host("settings", move |link, _| {
                flag.store(link.path == "theme", Ordering::Relaxed);
                true
            });
            router.route("hikarisub://settings/theme", cx)
        };
        assert!(did_route);
        assert!(routed.load(Ordering::Relaxed));

        // Panel registration store & hikari-dock metadata bridge
        struct DummyPanel;
        impl hikari_shell::PanelRegistration for DummyPanel {
            fn descriptor(&self) -> PanelDescriptor {
                let mut d = PanelDescriptor::core_panel("grid", "main-window-grid");
                d.preferred_placement = DockPlacement::Bottom;
                d.minimum_body_hint = Size {
                    width: px(320.0),
                    height: px(180.0),
                };
                d
            }

            fn build_entry(
                &self,
                _i18n: &gpui::Entity<I18nEntity>,
                _window: &mut gpui::Window,
                _cx: &mut gpui::App,
            ) -> DockPanelEntry {
                unreachable!("not built in headless metadata check")
            }
        }
        cx.update_global::<PanelRegistrationStore, _>(|panels, _| panels.register(DummyPanel));
        assert_eq!(
            cx.global::<PanelRegistrationStore>()
                .minimum_body_hint("grid"),
            Some(Size {
                width: px(320.0),
                height: px(180.0),
            })
        );
        let dock_meta = cx
            .global::<PanelRegistrationStore>()
            .descriptor("grid")
            .expect("grid registered")
            .to_dock_meta(&I18n::bundled());
        assert_eq!(dock_meta.name, "grid");
        assert_eq!(dock_meta.preferred_placement, DockPlacement::Bottom);
        assert!(!dock_meta.allowed_in_sidebar);

        // Settings + I18n entity adapters
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        settings.update(cx, |s, cx| {
            s.open_window(WindowId(1), None, false, cx);
            s.set(ids::PROGRAM_LANGUAGE, "pl", cx)
                .expect("set program.language");
        });
        let switched = i18n.update(cx, |i, cx| i.sync_from_settings(&settings, WindowId(1), cx));
        assert!(switched);
        assert_eq!(i18n.read(cx).language(), "pl");

        // DocumentSession + SharedSession + Workspace entity adapters
        let shared = cx.new(|_| SharedSessionEntity::new());
        let before = shared.read(cx).generations();
        shared.update(cx, |st, cx| {
            st.set_playback(
                PlaybackCursor {
                    position: DocumentTime::from_microseconds(1_250_000),
                    frame: Some(30),
                    playing: true,
                },
                cx,
            );
        });
        assert_eq!(
            shared.read(cx).diff_since(before),
            SessionDiff {
                playback: true,
                ..Default::default()
            }
        );

        let doc_entity = cx.new(|_| DocumentSessionEntity::new_empty_ass());
        let first_line = doc_entity
            .read(cx)
            .parts()
            .lines()
            .next()
            .expect("empty ASS has 1 line")
            .id;
        doc_entity.update(cx, |doc, cx| {
            assert_eq!(doc.selection().active, Some(first_line));
            assert!(doc.set_selection(Selection::default(), cx));
            assert!(doc.set_selection(Selection::single(first_line), cx));
            assert!(doc.edit_draft_text(first_line, b"Hello GPUI".to_vec(), cx));
            assert!(doc.commit_draft(cx));
            assert!(doc.can_undo());
            assert!(doc.undo(cx));
            assert!(doc.can_redo());
        });

        let workspace = cx.new(|_| WorkspaceEntity::new());
        let (doc_a, doc_b) = workspace.update(cx, |ws, cx| {
            let a = ws.create_new(cx);
            let b = ws.create_new(cx);
            assert_eq!(ws.active_document(), Some(b));
            assert!(ws.close(b, cx));
            assert_eq!(ws.active_document(), Some(a));
            (a, b)
        });
        assert_ne!(doc_a, doc_b);

        // Menu bar, status bar, dialogs, toasts, context menu hosts
        let menu_bar =
            cx.new(|_| MenuBarHost::new(default_menu_bar(), i18n.clone(), Keymap::with_defaults()));
        menu_bar.update(cx, |mb, cx| {
            mb.open_menu(0, cx);
            assert_eq!(mb.open_menu_index(), Some(0));
            mb.move_menu(1, cx);
            assert_eq!(mb.open_menu_index(), Some(1));
            mb.close(cx);
            assert!(!mb.is_open());
        });

        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_cb = Arc::clone(&cancelled);
        let status = cx.new(|_| StatusBarHost::new(i18n.clone()));
        status.update(cx, |sb, cx| {
            sb.set_segment("sel", "1 line selected", None, StatusAlignment::Left, cx);
            let pid = sb.start_progress(
                "Loading",
                Some(0.5),
                Some(Arc::new(move || {
                    cancelled_cb.store(true, Ordering::Relaxed)
                })),
                cx,
            );
            assert!(sb.cancel_active_progress(cx));
            sb.clear_progress(pid, cx);
            assert!(sb.progress().is_none());
        });
        assert!(cancelled.load(Ordering::Relaxed));

        let mut raw_slot = ProgressSlot::new(1, "Work", Some(0.2), None);
        assert!(!raw_slot.cancel());

        let chosen_btn = Arc::new(AtomicBool::new(false));
        let chosen_cb = Arc::clone(&chosen_btn);
        let dialogs = cx.new(|_| DialogHost::new(i18n.clone()));
        dialogs.update(cx, |dh, cx| {
            let mut spec = DialogSpec::confirm("confirm.delete", "main-window-close", "Sure?");
            spec.buttons = vec![DialogButton::cancel(), DialogButton::ok()];
            spec.on_close = Some(Box::new(move |btn, _| {
                chosen_cb.store(btn == Some("ok"), Ordering::Relaxed);
            }));
            dh.open(spec, cx);
            assert_eq!(dh.top_id(), Some("confirm.delete"));
            assert!(dh.choose(Some("ok"), cx));
            assert!(!dh.is_open());
        });
        assert!(chosen_btn.load(Ordering::Relaxed));

        let toasts = cx.new(|_| ToastHost::new(i18n.clone()));
        toasts.update(cx, |th, cx| {
            for i in 0..(MAX_TOASTS + 2) {
                th.push(
                    ToastLevel::Info,
                    format!("msg {i}"),
                    Some(Duration::from_secs(5)),
                    cx,
                );
            }
            assert_eq!(th.len(), MAX_TOASTS);
            let removed = th.prune_expired(Instant::now() + Duration::from_secs(10), cx);
            assert_eq!(removed, MAX_TOASTS);
            assert!(th.is_empty());
        });

        let ctx_menu = cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults()));
        ctx_menu.update(cx, |cm, cx| {
            cm.open(
                ContextMenuSpec {
                    anchor: Point {
                        x: px(10.0),
                        y: px(20.0),
                    },
                    items: vec![MenuItem::command("GLOBAL_OPEN_SUBS", "main-window-file")],
                },
                cx,
            );
            assert!(cm.is_open());
            assert!(cm.close(cx));
        });

        ran_inner.store(true, Ordering::Relaxed);
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(ran.load(Ordering::Relaxed));
}
