use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, Keystroke, Modifiers,
    MouseButton, ParentElement as _, Pixels, Point, Render, ScrollDelta, ScrollEvent, Size,
    Styled as _, VisualTestContext, Window, div, point, px,
};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, HotkeyOverride, WindowId};
use hikari_shell::{
    CaptureRefusal, CrashFrame, CrashRecord, CrashScrubber, DialogControl, DialogMemoryStore,
    DialogRequest, DialogResult, DialogValue, FileDialogRole, FileFilter, ForwardedLaunchQueue,
    ForwardedRequest, HotkeyCapture, HotkeyWindow, I18nEntity, Keymap, LastDirMemory, MAX_TOASTS,
    ToastHandle, ToastHost, ToastHostEvent, ToastLevel, WindowRequest, WorkspaceEntity,
    WorkspaceHandle, accel_of_portable, accepted_dialog_value, alias_of_legacy_name,
    audio_default_hotkeys, cancel_answer, capture_hotkey, clamp_popup_origin, default_menu_bar,
    diagnose_freeze, display_shortcut, ensure_default_extension, filter_matching_paths,
    format_accel, format_crash_record, format_plugins_busy, format_selection_status,
    hotkey_actions, hotkey_id_of, hotkey_name, hotkey_symbol, hotkey_window_of, is_ai_command,
    is_app_link, is_question, is_retired_hotkey, launch_files, legacy_name_of, lyrics_filters,
    main_default_hotkeys, parse_accel, parse_app_link, parse_crash_record, parse_file_url,
    parse_legacy_script_hotkeys, parse_mnemonic, portable_keys, register_shell_window, same_dialog,
    shown_keys, subtitles_filters, text_field_owns_key, text_filters,
};

#[test]
fn hotkey_tables_match_qt_final_and_round_trip() {
    assert_eq!(hotkey_actions().len(), 537);
    assert_eq!(main_default_hotkeys().len(), 138);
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
    for (stored, shown) in [
        ("Alt-Delete", "Alt+Delete"),
        ("Shift-Insert", "Shift+Insert"),
        ("Ctrl-PgUp", "Ctrl+PgUp"),
        ("Ctrl-PgDn", "Ctrl+PgDn"),
        ("Ctrl-Shift-Backspace", "Ctrl+Shift+Backspace"),
        ("Alt-Ctrl-Left", "Alt+Ctrl+Left"),
        ("Ctrl-Num +", "Ctrl+Num +"),
        ("Ctrl--", "Ctrl+-"),
        ("Num -", "Num -"),
        ("F1", "F1"),
    ] {
        assert_eq!(shown_keys(stored), shown, "{stored}");
    }
    assert_eq!(accel_of_portable("Ctrl+Shift+O"), "Ctrl-Shift-O");
    assert_eq!(accel_of_portable("Num++"), "Num +");
    assert_eq!(accel_of_portable("Ctrl+PgDown"), "Ctrl-PgDn");
    assert_eq!(portable_keys("Ctrl-Shift--"), "Ctrl+Shift+-");

    let ctrl_c = parse_accel("Ctrl-C").unwrap();
    assert!(text_field_owns_key(&ctrl_c, false));
    let num1 = parse_accel("Num 1").unwrap();
    assert!(text_field_owns_key(&num1, false));
    assert!(!text_field_owns_key(&num1, true));
    let typed_num1 = Keystroke {
        key_char: Some("1".to_owned()),
        ..num1
    };
    assert!(!text_field_owns_key(&typed_num1, true));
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
    for (key, in_text_field, command) in [
        ("V", false, Some("AUDIO_LEAD_OUT")),
        ("V", true, None),
        (";", false, Some("VIDEO_5_SECONDS_BACKWARD")),
        ("Down", false, None),
    ] {
        let pressed = parse_accel(key).unwrap();
        assert_eq!(
            keymap.resolve_keystroke(HotkeyWindow::Grid, &pressed, in_text_field, false),
            command,
            "{key} in the Grid"
        );
    }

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
fn number_pad_keys_run_their_shortcuts_but_type_into_text_fields() {
    let mut keymap = Keymap::with_defaults();
    keymap.set_binding(HotkeyWindow::Global, "GLOBAL_ABOUT", "Alt-7");
    keymap.set_binding(HotkeyWindow::Global, "GLOBAL_HELP", "Num *");
    keymap.set_binding(HotkeyWindow::Editor, "EDITBOX_COMMIT", "Num /");
    keymap.set_binding(HotkeyWindow::Editor, "EDITBOX_SPLIT_LINE", "Num 5");

    for (scope, pressed, in_text_field, allow_digits, command) in [
        (
            HotkeyWindow::Grid,
            "ctrl-numpad+",
            true,
            false,
            Some("GLOBAL_VIDEO_ZOOM_IN"),
        ),
        (
            HotkeyWindow::Video,
            "numpad.",
            false,
            false,
            Some("VIDEO_VOLUME_PLUS"),
        ),
        (
            HotkeyWindow::Video,
            ".",
            false,
            false,
            Some("VIDEO_NEXT_FILE"),
        ),
        (
            HotkeyWindow::Grid,
            "alt-numpad7",
            false,
            false,
            Some("GLOBAL_ABOUT"),
        ),
        (
            HotkeyWindow::Global,
            "numpad*",
            false,
            false,
            Some("GLOBAL_HELP"),
        ),
        (HotkeyWindow::Global, "numpad*", true, false, None),
        (HotkeyWindow::Editor, "numpad*", true, false, None),
        (
            HotkeyWindow::Editor,
            "numpad/",
            true,
            false,
            Some("EDITBOX_COMMIT"),
        ),
        (HotkeyWindow::Editor, "numpad5", true, false, None),
        (
            HotkeyWindow::Editor,
            "numpad5",
            true,
            true,
            Some("EDITBOX_SPLIT_LINE"),
        ),
    ] {
        let keystroke = Keystroke::parse(pressed).unwrap();
        assert_eq!(
            keymap.resolve_keystroke(scope, &keystroke, in_text_field, allow_digits),
            command,
            "{pressed} in {scope:?}, text field {in_text_field}"
        );
    }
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
    assert_eq!(chosen, PathBuf::from("/tmp/out.hss"));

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
    for (url, path) in [
        ("file:///tmp/ep.ass#t=10", "/tmp/ep.ass"),
        ("file:///tmp/ep.ass?x=/y", "/tmp/ep.ass"),
        ("file:///tmp/%23ep%3F.ass", "/tmp/#ep?.ass"),
    ] {
        assert_eq!(parse_file_url(url), Some(PathBuf::from(path)));
    }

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

#[gpui::test]
fn toast_host_keeps_three_evicting_info_first_then_folding(cx: &mut gpui::TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    let host = cx.new(|_| ToastHost::new(i18n));
    let ids: Vec<u64> = host.update(cx, |h, cx| {
        [
            ToastLevel::Warning,
            ToastLevel::Info,
            ToastLevel::Error,
            ToastLevel::Warning,
            ToastLevel::Error,
        ]
        .into_iter()
        .map(|level| h.push(level, "notice", None, cx))
        .collect()
    });
    host.read_with(cx, |h, _| {
        assert_eq!(h.len(), 3);
        assert!(h.toast(ids[1]).is_none(), "the info toast goes first");
        assert!(h.toast(ids[0]).is_none(), "then the oldest warning, folded");
        assert_eq!(h.folded_in(WindowId(0)), 1);
        assert!(h.toast(ids[4]).is_some());
    });
}

#[gpui::test]
fn each_window_keeps_its_own_notices_and_a_closed_one_leaves_only_running_work(
    cx: &mut gpui::TestAppContext,
) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let i18n = cx.new(|_| I18nEntity::bundled());
    let host = cx.new(|_| ToastHost::new(i18n));
    cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        cx.set_global(ToastHandle(host.clone()));
    });
    let [first, second] = [WindowId(0), WindowId(1)];
    let [_, second_window] = [first, second].map(|expected| {
        let window = cx.add_window(|_, _| gpui::Empty);
        let shell = window.update(cx, |_, window, cx| register_shell_window(window, cx));
        assert_eq!(shell.expect("open"), expected);
        window
    });
    let shown = |window, cx: &mut gpui::TestAppContext| {
        host.read_with(cx, |h, _| {
            let texts = h.toasts_in(window).map(|t| t.message.to_string());
            (texts.collect::<Vec<_>>(), h.folded_in(window))
        })
    };

    workspace.update(cx, |w, cx| w.activate_window(second, cx));
    host.update(cx, |h, cx| {
        h.push_logged(
            hikari_shell::LoggedToast {
                level: ToastLevel::Error,
                title: "of first".into(),
                text: "".into(),
                details: None,
                window: Some(first),
                actions: Vec::new(),
            },
            cx,
        );
        h.push_progress(ToastLevel::Info, "loading", None, None, None, cx);
        for name in ["a", "b", "c"] {
            h.push(ToastLevel::Error, name, None, cx);
        }
    });
    assert_eq!(shown(first, cx), (vec!["of first".into()], 0));
    assert_eq!(shown(second, cx).1, 1);

    host.update(cx, |h, cx| {
        h.push_progress(ToastLevel::Info, "exporting", None, None, None, cx);
    });
    second_window
        .update(cx, |_, window, _| window.remove_window())
        .expect("open");
    cx.run_until_parked();
    assert_eq!(shown(second, cx), (Vec::new(), 0));
    let left = (vec!["of first".into(), "exporting".into()], 0);
    assert_eq!(shown(first, cx), left);

    host.update(cx, |h, cx| {
        h.push_logged(
            hikari_shell::LoggedToast {
                level: ToastLevel::Error,
                title: "late".into(),
                text: "".into(),
                details: None,
                window: Some(second),
                actions: Vec::new(),
            },
            cx,
        );
    });
    assert_eq!(shown(first, cx).0.len(), 3, "a closed window's notice too");
}

struct Notices(Entity<ToastHost>);

impl Render for Notices {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

#[gpui::test]
fn a_notice_posted_before_the_first_draw_fades_only_after_it(cx: &mut gpui::TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    for (ttl, seconds) in [(None, 5), (Some(8), 8)] {
        let fade = std::time::Duration::from_secs(seconds);
        let ttl = ttl.map(std::time::Duration::from_secs);
        let host = cx.new(|_| ToastHost::new(i18n.clone()));
        let (id, later) = host.update(cx, |h, cx| {
            let id = h.push(ToastLevel::Info, "notice", ttl, cx);
            let later = std::time::Instant::now() + 2 * fade;
            assert_eq!(h.prune_expired(later, cx), 0);
            (id, later)
        });
        let before_draw = std::time::Instant::now();
        let shown = host.clone();
        cx.add_window(|_, _| Notices(shown));
        cx.run_until_parked();
        host.update(cx, |h, cx| {
            let ends = h.toast(id).and_then(|toast| toast.expires_at).unwrap();
            assert!(ends >= before_draw + fade && ends < later + fade);
            h.set_hovered(Some(id), cx);
            h.set_hovered(None, cx);
            let ends_after_hover = h.toast(id).and_then(|toast| toast.expires_at).unwrap();
            assert!(ends_after_hover >= ends && ends_after_hover < later + fade);
            assert_eq!(h.prune_expired(ends_after_hover, cx), 1);
        });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reached {
    click: bool,
    wheel: bool,
    pointer: bool,
}

struct UnderNotices {
    notices: Entity<ToastHost>,
    reached: Rc<Cell<Reached>>,
}

impl Render for UnderNotices {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let [click, wheel, pointer] = std::array::from_fn(|_| Rc::clone(&self.reached));
        let under = div()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                click.set(Reached {
                    click: true,
                    ..click.get()
                });
            })
            .on_scroll(move |_, _, _| {
                wheel.set(Reached {
                    wheel: true,
                    ..wheel.get()
                });
            })
            .on_mouse_move(move |_, _, _| {
                pointer.set(Reached {
                    pointer: true,
                    ..pointer.get()
                });
            });
        div()
            .relative()
            .size_full()
            .child(under)
            .child(self.notices.clone())
    }
}

#[gpui::test]
fn only_the_space_around_the_notices_lets_the_pointer_through(cx: &mut gpui::TestAppContext) {
    let i18n = cx.new(|_| I18nEntity::bundled());
    let host = cx.new(|_| ToastHost::new(i18n));
    host.update(cx, |h, cx| {
        for notice in 0..=MAX_TOASTS {
            h.push(ToastLevel::Error, format!("notice {notice}"), None, cx);
        }
    });
    let reached = Rc::<Cell<Reached>>::default();
    let under = UnderNotices {
        notices: host,
        reached: Rc::clone(&reached),
    };
    let window = cx.add_window(|_, _| under);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let size = cx.update(|window, _| window.viewport_size());
    let mut at = |x: Pixels, y: Pixels| {
        let position = point(x, y);
        reached.take();
        cx.simulate_mouse_move(position, None, Modifiers::default());
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.0), px(10.0))),
            ..Default::default()
        });
        cx.simulate_click(position, Modifiers::default());
        reached.get()
    };

    let heights = || (1..200).map(|row| size.height - px(2.0 * row as f32));
    let through = Reached {
        click: true,
        wheel: true,
        pointer: true,
    };
    let mut over_the_stack: Vec<_> = heights().map(|y| at(size.width - px(360.0), y)).collect();
    over_the_stack.dedup();
    let cards_and_more_row = MAX_TOASTS + 1;
    let mut expected = [through, Reached::default()].repeat(cards_and_more_row);
    expected.push(through);
    assert_eq!(over_the_stack, expected);
    assert!(heights().all(|y| at(size.width - px(380.0), y) == through));
}

#[gpui::test]
fn toast_host_progress_sanitizes_updates_in_place_and_cancels(cx: &mut gpui::TestAppContext) {
    use std::borrow::Cow;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let i18n = cx.new(|_| I18nEntity::bundled());
    let host = cx.new(|_| ToastHost::new(i18n));
    let shown = Arc::new(AtomicUsize::new(0));
    let cancelled = Arc::new(AtomicUsize::new(0));
    let shown_sub = Arc::clone(&shown);
    let _sub = cx.update(|cx| {
        cx.subscribe(&host, move |_, ev: &ToastHostEvent, _| {
            if matches!(ev, ToastHostEvent::Shown(_)) {
                shown_sub.fetch_add(1, Ordering::Relaxed);
            }
        })
    });

    let cancel_cb = Arc::clone(&cancelled);
    let answers_with_a_notice = host.clone();
    let id = host.update(cx, |h, cx| {
        h.push_progress(
            ToastLevel::Info,
            "Opening big.ass \u{00B7} Reading\u{2026}",
            Some(f32::NAN),
            Some(Cow::Borrowed("documents-cancel")),
            Some(Arc::new(move |cx| {
                cancel_cb.fetch_add(1, Ordering::Relaxed);
                answers_with_a_notice.update(cx, |h, cx| {
                    h.push(ToastLevel::Info, "Cancelled", None, cx);
                });
            })),
            cx,
        )
    });
    assert_ne!(id, 0);
    assert_eq!(shown.load(Ordering::Relaxed), 1);
    host.read_with(cx, |h, _| {
        let item = h.toast(id).expect("progress toast exists");
        assert_eq!(item.progress, None);
        assert!(item.expires_at.is_none());
    });

    assert!(host.update(cx, |h, cx| {
        h.update_progress(
            id,
            "Opening big.ass \u{00B7} Parsing\u{2026}",
            Some(1.75),
            cx,
        )
    }));
    assert_eq!(shown.load(Ordering::Relaxed), 1);
    host.read_with(cx, |h, _| {
        let item = h.toast(id).expect("progress toast updated in place");
        assert_eq!(
            item.message.as_ref(),
            "Opening big.ass \u{00B7} Parsing\u{2026}"
        );
        assert_eq!(item.progress, Some(1.0));
    });

    assert!(host.update(cx, |h, cx| h.trigger_action(id, cx)));
    assert_eq!(cancelled.load(Ordering::Relaxed), 1);
    host.read_with(cx, |h, _| {
        assert!(h.toast(id).is_none());
        assert_eq!(h.len(), 1, "the action's own notice is shown");
    });
}
