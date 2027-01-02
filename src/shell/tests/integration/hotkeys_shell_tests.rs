use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    AppContext as _, BorrowAppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext,
    Window, div,
};
use hikari_hotkeys::{
    HotkeyAnswer, MacroProblem, RegisteredMacroCommand, RegisteredPluginCommand, UnusableMacro,
    VIDEO_PLAY_PAUSE_ID, hotkey_id_of,
};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, Defaults, HotkeyOverride, SettingValue, ids};
use hikari_shell::{
    CommandRegistry, DialogHost, HotkeyCaptureHandle, HotkeyWindow, I18nEntity, I18nHandle, Keymap,
    KeymapChanged, KeymapEntity, KeymapHandle, LogPost, LogSeverity, SettingsEntity,
    SettingsHandle, check_stored_shortcuts, command_label, ensure_theme_initialized, hotkey_label,
    install_shell_globals, open_shortcut_gesture, parse_accel, route_shell_keys, set_app_log_sink,
    text_field_owns_key,
};

#[test]
fn the_same_one_of_two_equal_shortcuts_always_wins() {
    let own = |action: &str, shortcut: &str| HotkeyOverride {
        window: "global".to_owned(),
        action: action.to_owned(),
        shortcut: shortcut.to_owned(),
    };
    let overrides = [
        own("GLOBAL_INTERPOLATE_LINES", "Ctrl+Alt+Y"),
        own("GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT", "Ctrl+Alt+Y"),
        own("GLOBAL_BLUR_AND_GLOW_LAYERS", "Ctrl+Alt+G"),
    ];
    for _ in 0..16 {
        let mut keymap = Keymap::with_defaults();
        let default = keymap.owner_of_accel("Ctrl-Alt-G").unwrap().1;
        assert_eq!(default, "source_control.show");
        keymap.apply_overrides(&overrides);
        let runs = |accel| {
            let pressed = parse_accel(accel).unwrap();
            keymap.resolve_keystroke(HotkeyWindow::Grid, &pressed, false, false)
        };
        assert_eq!(runs("Ctrl-Alt-G"), Some("GLOBAL_BLUR_AND_GLOW_LAYERS"));
        assert_eq!(
            runs("Ctrl-Alt-Y"),
            Some("GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT")
        );
    }
}

#[gpui::test]
fn keymap_entity_syncs_overrides_plugins_gestures_and_text_field_guard(cx: &mut TestAppContext) {
    assert!(text_field_owns_key(&parse_accel("G").unwrap(), false));
    let defaults = Keymap::with_defaults();
    for accel in [
        "Shift-Delete",
        "Shift-Backspace",
        "Shift-Insert",
        "Ctrl-Insert",
        "Ctrl-Backspace",
        "Ctrl-Delete",
        "Ctrl-Left",
        "Ctrl-Right",
        "Ctrl-Shift-Left",
        "Ctrl-Shift-Right",
        "Home",
        "Shift-End",
        "Ctrl-Home",
        "Ctrl-Shift-End",
    ] {
        let key = parse_accel(accel).unwrap();
        for scope in [
            HotkeyWindow::Global,
            HotkeyWindow::Editor,
            HotkeyWindow::Grid,
            HotkeyWindow::NodeGraph,
        ] {
            assert_eq!(
                defaults.resolve_keystroke(scope, &key, true, false),
                None,
                "{accel} in {scope:?}"
            );
        }
    }
    let shift_delete = parse_accel("Shift-Delete").unwrap();
    assert_eq!(
        defaults.resolve_keystroke(HotkeyWindow::Global, &shift_delete, false, false),
        Some("GLOBAL_REMOVE_LINES")
    );
    assert!(text_field_owns_key(&parse_accel("Shift-G").unwrap(), false));
    assert!(text_field_owns_key(&parse_accel("Space").unwrap(), false));
    assert!(!text_field_owns_key(
        &parse_accel("Shift-Enter").unwrap(),
        false
    ));
    assert!(!text_field_owns_key(&parse_accel("Ctrl-R").unwrap(), false));
    assert!(!text_field_owns_key(
        &parse_accel("Alt-Down").unwrap(),
        false
    ));
    assert!(!text_field_owns_key(&parse_accel("F2").unwrap(), false));

    let mut plain_map = Keymap::with_defaults();
    plain_map.replace_automation_hotkeys(&[
        AutomationHotkey {
            id: "old.lua:0".to_owned(),
            shortcut: "Ctrl+Alt+1".to_owned(),
            window: "global".to_owned(),
            name: "Old".to_owned(),
            script_sha256: String::new(),
        },
        AutomationHotkey {
            id: "plugin.demo.cleared".to_owned(),
            shortcut: String::new(),
            window: "global".to_owned(),
            name: String::new(),
            script_sha256: String::new(),
        },
    ]);
    assert!(plain_map.owner_of_accel("Ctrl+Alt+1").is_some());
    assert!(
        plain_map
            .shortcut_for("automation:plugin.demo.cleared", Some(HotkeyWindow::Global))
            .is_none()
    );
    plain_map.replace_automation_hotkeys(&[AutomationHotkey {
        id: "new.lua:0".to_owned(),
        shortcut: "Ctrl+Alt+2".to_owned(),
        window: "global".to_owned(),
        name: "New".to_owned(),
        script_sha256: "abc123".to_owned(),
    }]);
    assert!(plain_map.owner_of_accel("Ctrl+Alt+1").is_none());
    assert_eq!(
        plain_map.owner_of_accel("Ctrl+Alt+2"),
        Some((HotkeyWindow::Global, "automation:new.lua:0".to_owned()))
    );

    let changed_events = Arc::new(AtomicUsize::new(0));
    let changed_counter = Arc::clone(&changed_events);

    let (settings, keymap) = cx.update(|cx| {
        install_shell_globals(cx);
        assert!(cx.has_global::<KeymapHandle>());
        assert!(cx.has_global::<HotkeyCaptureHandle>());

        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let keymap = cx.new(|_| KeymapEntity::with_defaults());
        cx.subscribe(&keymap, move |_, _: &KeymapChanged, _| {
            changed_counter.fetch_add(1, Ordering::Relaxed);
        })
        .detach();

        keymap.update(cx, |km, cx| {
            km.bind_settings(&settings, cx);
        });

        settings.update(cx, |s, cx| {
            assert!(s.set_hotkey_override("video", "VIDEO_PLAY_PAUSE", "Ctrl-Shift-P", cx));
        });
        (settings, keymap)
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let i18n = I18n::bundled();
        keymap.update(cx, |km, cx| {
            assert_eq!(
                km.shortcut_for("VIDEO_PLAY_PAUSE", Some(HotkeyWindow::Video)),
                Some("Ctrl-Shift-P")
            );
            assert_eq!(
                km.tooltip_with_gesture(
                    "Play or pause",
                    "VIDEO_PLAY_PAUSE",
                    Some(HotkeyWindow::Video),
                    &i18n
                ),
                "Play or pause (Ctrl+Shift+P)\nShift+click to set a shortcut"
            );

            km.register_plugin_command(
                RegisteredPluginCommand {
                    id: "plugin.hello.run".to_owned(),
                    title: "Hello".to_owned(),
                    plugin_name: "Hello".to_owned(),
                    default_key: Some("Ctrl+Alt+H".to_owned()),
                },
                cx,
            );
            assert_eq!(
                km.shortcut_for("automation:plugin.hello.run", Some(HotkeyWindow::Global)),
                Some("Alt-Ctrl-H")
            );
            km.clear_script_binding("plugin.hello.run", cx);
            assert_eq!(
                km.shortcut_for("automation:plugin.hello.run", Some(HotkeyWindow::Global)),
                None
            );
            assert!(
                settings
                    .read(cx)
                    .automation_hotkeys()
                    .iter()
                    .any(|e| e.id == "plugin.hello.run" && e.shortcut.is_empty())
            );

            let open_subs_id = hotkey_id_of("GLOBAL_OPEN_SUBS").expect("GLOBAL_OPEN_SUBS id");
            let conflict =
                km.map_gesture_conflict(VIDEO_PLAY_PAUSE_ID, "Ctrl-O", HotkeyWindow::Video);
            assert!(conflict.is_some());
            let res = km.map_gesture(
                VIDEO_PLAY_PAUSE_ID,
                "Ctrl-O",
                HotkeyWindow::Video,
                HotkeyAnswer::Switch,
                cx,
            );
            assert!(res.changed);
            assert_eq!(
                km.shortcut_for("VIDEO_PLAY_PAUSE", Some(HotkeyWindow::Video)),
                Some("Ctrl-O")
            );
            assert_eq!(
                km.shortcut_for(
                    hikari_shell::hotkey_symbol(open_subs_id).unwrap(),
                    Some(HotkeyWindow::Global)
                ),
                Some("Ctrl-Shift-P")
            );
        });
    });
    cx.run_until_parked();
    assert!(changed_events.load(Ordering::Relaxed) >= 4);
}

struct ShortcutRoot(FocusHandle);

impl Render for ShortcutRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        route_shell_keys(div().size_full().track_focus(&self.0))
    }
}

#[gpui::test]
fn a_plugin_shortcut_runs_its_command_and_shows_in_its_menu_row(cx: &mut TestAppContext) {
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = runs.clone();
    let keymap = cx.update(|cx| {
        install_shell_globals(cx);
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler("plugin.hello.run", move |_, _, _| {
                counted.fetch_add(1, Ordering::Relaxed);
                Ok(serde_json::Value::Null)
            });
        });
        cx.global::<KeymapHandle>().0.clone()
    });
    keymap.update(cx, |km, cx| {
        km.register_plugin_command(
            RegisteredPluginCommand {
                id: "plugin.hello.run".to_owned(),
                title: "Hello".to_owned(),
                plugin_name: "Hello".to_owned(),
                default_key: Some("Ctrl+Alt+H".to_owned()),
            },
            cx,
        );
        assert_eq!(
            km.display_shortcut_for("plugin.hello.run", None).as_deref(),
            Some("Alt+Ctrl+H")
        );
        for n in 0..8 {
            let uninstalled = format!("plugin.uninstalled-{n}.run");
            km.set_script_binding(&uninstalled, HotkeyWindow::Global, "Alt-Ctrl-H", cx);
        }
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        ShortcutRoot(focus)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-alt-h");
    assert_eq!(runs.load(Ordering::Relaxed), 1);
}

#[gpui::test]
fn stored_shortcuts_of_retired_commands_are_removed_and_reported(cx: &mut TestAppContext) {
    let notices = Rc::new(RefCell::new(Vec::new()));
    let seen = notices.clone();
    let left = cx.update(|cx| {
        install_shell_globals(cx);
        let i18n = cx.new(|_| I18nEntity::bundled());
        cx.set_global(I18nHandle(i18n));
        set_app_log_sink(cx, move |post, _| {
            if let LogPost::Notice(notice) = post {
                seen.borrow_mut().push((notice.severity, notice.text));
            }
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings.update(cx, |s, cx| {
            for (window, action, shortcut) in [
                ("global", "GLOBAL_VIEW_ALL", "Ctrl-1"),
                ("video", "VIDEO_PLAY_PAUSE", "Ctrl-Shift-P"),
                ("global", "GLOBAL_SETTINGS", "Ctrl-Nokey"),
            ] {
                s.set_hotkey_override(window, action, shortcut, cx);
            }
        });
        let keymap = cx.global::<KeymapHandle>().0.clone();
        keymap.update(cx, |keymap, cx| keymap.bind_settings(&settings, cx));
        check_stored_shortcuts(cx);
        settings.read(cx).hotkey_overrides()
    });
    let left: Vec<_> = left.into_iter().map(|ov| ov.action).collect();
    assert_eq!(left, ["VIDEO_PLAY_PAUSE", "GLOBAL_SETTINGS"]);
    let notices = notices.borrow();
    assert_eq!(notices.len(), 2);
    assert_eq!(notices[0].0, LogSeverity::Info);
    assert!(notices[0].1.contains("Ctrl-1"));
    assert_eq!(notices[1].0, LogSeverity::Warning);
    assert!(notices[1].1.contains("Nokey"));
}

#[gpui::test]
fn a_changed_script_gets_its_shortcut_back_only_when_a_shortcut_is_recorded(
    cx: &mut TestAppContext,
) {
    const ID: &str = "Script clean.lua-0";
    let clean = |script_sha256: &str| RegisteredMacroCommand {
        id: ID.to_owned(),
        title: "Clean".to_owned(),
        script_name: "Cleaner".to_owned(),
        script_sha256: script_sha256.to_owned(),
    };
    let keymap = cx.new(|_| KeymapEntity::with_defaults());
    keymap.update(cx, |km, cx| {
        let saved_sha256 = |km: &KeymapEntity| {
            let saved = km.saved_script_binding(ID).unwrap();
            saved.script_sha256.clone()
        };
        km.set_macros([clean("old")], BTreeMap::new(), cx);
        km.set_script_binding(ID, HotkeyWindow::Global, "Alt-Ctrl-C", cx);
        assert_eq!(km.script_registry().macro_problem(ID), None);

        let changed = UnusableMacro {
            problem: MacroProblem::Changed,
            current: Some(clean("new")),
        };
        km.set_macros([], BTreeMap::from([(ID.to_owned(), changed)]), cx);
        assert_eq!(
            km.script_registry().macro_problem(ID),
            Some(MacroProblem::Changed)
        );
        assert_eq!(km.script_registry().active_shortcut(ID), None);

        km.set_script_binding(ID, HotkeyWindow::Global, "Ctrl+Alt+C", cx);
        assert_eq!(saved_sha256(km), "old");
        km.record_macro_shortcut(ID, "Alt-Ctrl-C", cx);
        assert_eq!(saved_sha256(km), "new");

        km.set_macros([], BTreeMap::new(), cx);
        assert_eq!(
            km.script_registry().macro_problem(ID),
            Some(MacroProblem::MissingScript)
        );
    });
}

struct DialogRoot(Entity<DialogHost>);

impl Render for DialogRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

#[gpui::test]
fn shortcut_capture_takes_every_key_in_its_own_window(cx: &mut TestAppContext) {
    let (capture, keymap) = cx.update(|cx| {
        ensure_theme_initialized(cx);
        install_shell_globals(cx);
        (
            cx.global::<HotkeyCaptureHandle>().0.clone(),
            cx.global::<KeymapHandle>().0.clone(),
        )
    });
    let (root, vcx) = cx.add_window_view(|_, cx| {
        let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
        DialogRoot(cx.new(|_| DialogHost::new(i18n)))
    });
    let dialogs = root.read_with(vcx, |root, _| root.0.clone());
    vcx.run_until_parked();
    let open = |symbol: &str, vcx: &mut VisualTestContext| {
        assert!(vcx.update(|window, cx| open_shortcut_gesture(symbol, window, cx)));
        vcx.run_until_parked();
        let window = dialogs
            .read_with(vcx, |host, _| host.dialog_windows())
            .first()
            .copied()
            .expect("the capture form opens in its own window");
        VisualTestContext::from_window(window, vcx)
    };
    let closed = |vcx: &mut VisualTestContext| {
        !capture.read_with(vcx, |capture, _| capture.is_open())
            && !dialogs.read_with(vcx, |host, _| host.is_open())
    };
    let previous_frame_keys = |vcx: &mut VisualTestContext| {
        keymap.read_with(vcx, |keymap, _| {
            keymap
                .shortcut_for("GLOBAL_PREVIOUS_FRAME", Some(HotkeyWindow::Global))
                .map(str::to_owned)
        })
    };

    let mut form = open("GLOBAL_PREVIOUS_FRAME", vcx);
    assert_eq!(
        capture.read_with(&form, |capture, _| capture.selected_window()),
        HotkeyWindow::Global
    );
    form.simulate_keystrokes("ctrl-shift-f9");
    form.run_until_parked();
    assert!(closed(vcx));
    assert_eq!(previous_frame_keys(vcx).as_deref(), Some("Ctrl-Shift-F9"));

    let mut form = open("GLOBAL_NEXT_FRAME", vcx);
    let on_keys = |form: &mut VisualTestContext| {
        form.update(|window, cx| capture.read(cx).keys_focus_handle().is_focused(window))
    };
    form.simulate_keystrokes("tab");
    assert!(on_keys(&mut form), "Tab is a key to capture");
    form.simulate_keystrokes("ctrl-shift-f9");
    form.run_until_parked();
    assert!(capture.read_with(&form, |capture, _| capture.conflict().is_some()));
    form.simulate_keystrokes("tab");
    assert!(!on_keys(&mut form), "Tab reaches the answers to a conflict");
    form.simulate_keystrokes("escape");
    form.run_until_parked();
    assert!(closed(vcx));
    assert_eq!(previous_frame_keys(vcx).as_deref(), Some("Ctrl-Shift-F9"));
}

#[gpui::test]
fn tag_button_commands_are_listed_by_the_name_and_tag_the_user_gave(cx: &mut TestAppContext) {
    let i18n = I18n::bundled();
    cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings.update(cx, |settings, cx| {
            for (id, value) in [
                (ids::EDITOR_TAG_BUTTONS, SettingValue::from(2_i64)),
                (
                    ids::EDITOR_TAG_BUTTON1,
                    SettingValue::from("{\n\t\\blur2\n\t1\n\tSoft edge\n}"),
                ),
                (
                    ids::EDITOR_TAG_BUTTON2,
                    SettingValue::from("{\n\t\\fad(200,0)\n\t1\n\t\n\ttag-bold\n}"),
                ),
                (
                    ids::EDITOR_TAG_BUTTON3,
                    SettingValue::from("{\n\t\\be1\n\t1\n\tRemoved\n}"),
                ),
            ] {
                settings.set(id, value, cx).expect("the setting is stored");
            }
        });
        cx.set_global(SettingsHandle(settings));

        let labels = [3100, 3101, 3102, 1000].map(|id| command_label(id, &i18n, cx));
        assert_eq!(
            labels.each_ref().map(Option::as_deref),
            [
                Some("Tag button 1: Soft edge (\\blur2)"),
                Some("Tag button 2: \\fad(200,0)"),
                Some("Tag button 3 (not added yet)"),
                hotkey_label(1000, &i18n).as_deref(),
            ]
        );
    });
}
