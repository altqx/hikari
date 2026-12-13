use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    AppContext as _, Bounds, Keystroke, Point, Size, TestAppContext, VisualTestContext, px,
};
use hikari_hotkeys::{
    EDITOR_TAG_BUTTON_1_ID, HOTKEY_NAMES, HotkeyAnswer, RegisteredPluginCommand,
    VIDEO_PLAY_PAUSE_ID, hotkey_id_of, hotkey_symbol,
};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, Defaults, SettingValue, WindowId, ids};
use hikari_shell::{
    CaptureRefusal, CommandRegistry, ContextMenuEvent, ContextMenuHost, ContextMenuSpec,
    HotkeyCapture, HotkeyCaptureConflict, HotkeyCaptureHandle, HotkeyCaptureMode,
    HotkeyCapturePopup, HotkeyCaptureRequest, HotkeyWindow, HoveredPanelKeyRouter, I18nEntity,
    Keymap, KeymapChanged, KeymapEntity, KeymapHandle, MenuBarEvent, MenuBarHost, MenuItem,
    SettingsEntity, capture_hotkey, capture_refusal_ftl, default_menu_bar, hotkey_ftl_id,
    hotkey_window_short_ftl_id, install_shell_globals, parse_accel, split_key_parts,
    text_field_owns_key,
};

// parity: CommandNamesTests::everyHotkeyCommandNameIsExtracted
#[test]
fn every_hotkey_command_name_is_extracted() {
    let i18n = I18n::bundled();
    for &(id, english) in HOTKEY_NAMES {
        let ftl_id = hotkey_ftl_id(id)
            .unwrap_or_else(|| panic!("missing Fluent ID for hotkey {id} ({english})"));
        let resolved = i18n
            .try_get(ftl_id)
            .unwrap_or_else(|| panic!("missing Fluent message `{ftl_id}` for hotkey {id}"));
        assert!(
            !resolved.trim().is_empty(),
            "empty Fluent message `{ftl_id}` for hotkey {id}"
        );
    }
    for window in HotkeyWindow::ALL {
        let short_id = hotkey_window_short_ftl_id(window);
        let short = i18n
            .try_get(short_id)
            .unwrap_or_else(|| panic!("missing window short Fluent ID `{short_id}`"));
        assert!(!short.trim().is_empty());

        let full_id = window.fluent_id();
        let full = i18n
            .try_get(full_id)
            .unwrap_or_else(|| panic!("missing window shortcut Fluent ID `{full_id}`"));
        assert!(!full.trim().is_empty());
    }
}

// parity: CommandNamesTests::everyHotkeyRefusalIsExtracted
#[test]
fn every_hotkey_refusal_is_extracted() {
    let i18n = I18n::bundled();
    let cases = [
        ("K", HotkeyWindow::Global, CaptureRefusal::NeedsModifier),
        (
            "Ctrl-V",
            HotkeyWindow::Video,
            CaptureRefusal::ReservedClipboard,
        ),
        ("Alt-F4", HotkeyWindow::Video, CaptureRefusal::ReservedAltF4),
    ];
    for (accel, window, expected) in cases {
        let ks = parse_accel(accel).unwrap_or_else(|| panic!("failed to parse `{accel}`"));
        let capture = capture_hotkey(&ks, window, None);
        assert_eq!(capture, HotkeyCapture::Refused(expected));
        let ftl_id = capture_refusal_ftl(expected);
        let text = i18n
            .try_get(ftl_id)
            .unwrap_or_else(|| panic!("missing refusal Fluent message `{ftl_id}`"));
        assert!(!text.trim().is_empty());
    }
}

// parity: PopupKitTests::hotkeyCaptureSaysWhyAndAsksOnTheForm
#[gpui::test]
fn hotkey_capture_says_why_and_asks_on_the_form(cx: &mut TestAppContext) {
    assert_eq!(split_key_parts("Ctrl++"), vec!["Ctrl", "+"]);
    assert_eq!(split_key_parts("Num++"), vec!["Num", "+"]);
    assert_eq!(
        split_key_parts("Ctrl+Shift+Num++"),
        vec!["Ctrl", "Shift", "Num", "+"]
    );
    assert_eq!(split_key_parts("Ctrl+Shift+J"), vec!["Ctrl", "Shift", "J"]);
    assert_eq!(split_key_parts("+"), vec!["+"]);

    cx.update(install_shell_globals);

    let (popup, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let mut popup = HotkeyCapturePopup::new(i18n, cx);
        popup.set_custom_validator(Some(Arc::new(|ks, _window, _cmd| {
            if ks.key.eq_ignore_ascii_case("f1")
                && !ks.modifiers.control
                && !ks.modifiers.alt
                && !ks.modifiers.shift
                && !ks.modifiers.platform
            {
                Some("F1 is Help".to_owned())
            } else {
                None
            }
        })));
        popup
    });

    let notes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let notes_capture = Rc::clone(&notes);

    vcx.update(|window, cx| {
        popup.update(cx, |p, cx| {
            p.open(
                HotkeyCaptureRequest {
                    action_name: "Save".to_owned(),
                    default_window: HotkeyWindow::Global,
                    offer_windows: true,
                    command_id: None,
                    mode: HotkeyCaptureMode::Anchored(Point {
                        x: px(16.0),
                        y: px(24.0),
                    }),
                    on_capture: Some(Box::new(move |accel, win, popup, cx| {
                        notes_capture
                            .borrow_mut()
                            .push(format!("{accel}@{}", win.index()));
                        let notes_answer = Rc::clone(&notes_capture);
                        popup.ask(
                            HotkeyCaptureConflict {
                                message: "taken".to_owned(),
                                can_switch: true,
                                can_set_anyway: true,
                                commands: vec!["Open".to_owned()],
                            },
                            Box::new(move |answer, _| {
                                let tag = match answer {
                                    HotkeyAnswer::Switch => "switch",
                                    HotkeyAnswer::Delete => "delete",
                                    HotkeyAnswer::SetAnyway => "anyway",
                                    HotkeyAnswer::Cancel => "cancel",
                                };
                                notes_answer.borrow_mut().push(format!("answer:{tag}"));
                            }),
                            cx,
                        );
                    })),
                    on_clear: None,
                },
                Some(window),
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let p = popup.read(cx);
        assert!(p.is_open());
        assert!(p.is_anchored());
        assert!(p.keys_focus_handle().is_focused(window));
    });

    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("f1").expect("parse f1"), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_window, cx| {
        let p = popup.read(cx);
        assert_eq!(p.refusal(), "F1 is Help");
        assert!(notes.borrow().is_empty());
    });

    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-k").expect("parse ctrl-k"), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_window, cx| {
        assert_eq!(notes.borrow().as_slice(), &["Ctrl-K@0"]);
        let p = popup.read(cx);
        assert!(p.is_open());
        assert_eq!(
            p.question_text(cx).as_deref(),
            Some("Ctrl+K is already used by Open.")
        );
        assert_eq!(p.switch_button_label(cx).as_deref(), Some("Swap with Open"));
        assert_eq!(
            p.delete_button_label(cx).as_deref(),
            Some("Take it from Open")
        );
        assert_eq!(p.set_anyway_button_label(cx).as_deref(), Some("Keep both"));
    });

    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("tab").expect("parse tab"), cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let p = popup.read(cx);
        assert!(!p.keys_focus_handle().is_focused(window));
        assert!(p.actions_focus_handle().is_focused(window));
        assert!(p.conflict().is_some());
    });

    vcx.update(|_window, cx| {
        popup.update(cx, |p, cx| {
            assert!(p.answer(HotkeyAnswer::Switch, cx));
        });
    });
    vcx.run_until_parked();
    vcx.update(|_window, cx| {
        assert_eq!(
            notes.borrow().last().map(String::as_str),
            Some("answer:switch")
        );
        assert!(!popup.read(cx).is_open());
    });

    notes.borrow_mut().clear();
    let open_compact = |vcx: &mut VisualTestContext, notes_ref: Rc<RefCell<Vec<String>>>| {
        vcx.update(|window, cx| {
            popup.update(cx, |p, cx| {
                p.open(
                    HotkeyCaptureRequest {
                        action_name: "Save".to_owned(),
                        default_window: HotkeyWindow::Editor,
                        offer_windows: false,
                        command_id: None,
                        mode: HotkeyCaptureMode::Compact,
                        on_capture: Some(Box::new(move |accel, win, _, _| {
                            notes_ref
                                .borrow_mut()
                                .push(format!("{accel}@{}", win.index()));
                        })),
                        on_clear: None,
                    },
                    Some(window),
                    cx,
                );
            });
        });
        vcx.run_until_parked();
    };

    open_compact(vcx, Rc::clone(&notes));
    vcx.update(|_window, cx| {
        let p = popup.read(cx);
        assert!(p.is_open());
        assert!(p.is_compact());
        assert!(!p.offer_windows());
    });
    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("escape").expect("parse escape"), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_window, cx| {
        assert!(!popup.read(cx).is_open());
        assert!(notes.borrow().is_empty());
    });

    open_compact(vcx, Rc::clone(&notes));
    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-k").expect("parse ctrl-k"), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_window, cx| {
        assert!(!popup.read(cx).is_open());
        assert_eq!(notes.borrow().as_slice(), &["Ctrl-K@2"]);
    });

    open_compact(vcx, Rc::clone(&notes));
    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("tab").expect("parse tab"), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_window, cx| {
        assert!(!popup.read(cx).is_open());
        assert_eq!(notes.borrow().last().map(String::as_str), Some("Tab@2"));
    });
}

#[gpui::test]
fn keymap_entity_syncs_overrides_plugins_gestures_and_text_field_guard(cx: &mut TestAppContext) {
    assert!(text_field_owns_key(&parse_accel("G").unwrap(), false));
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

// parity: ShellTest::storedConversionShortcutsAreDroppedWithANotice
#[gpui::test]
fn stored_conversion_shortcuts_are_dropped_with_a_notice(cx: &mut TestAppContext) {
    cx.update(|cx| {
        install_shell_globals(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings.update(cx, |s, cx| {
            s.set(
                ids::SHORTCUTS_HOTKEYS,
                SettingValue::List(vec![
                    "GLOBAL_CONVERT_TO_ASS G=F9".to_owned(),
                    "GLOBAL_CONVERT_TO_MPL2 G=Ctrl-Alt-2".to_owned(),
                    "GLOBAL_SAVE_SUBS G=Ctrl-S".to_owned(),
                ]),
                cx,
            )
            .expect("set shortcuts.hotkeys");
        });

        let i18n = I18n::bundled();
        let keymap = cx.new(|_| KeymapEntity::with_defaults());
        let notices = keymap.update(cx, |km, cx| {
            km.sanitize_and_sync_from_settings(&settings, &i18n, cx)
        });
        assert!(
            notices.iter().any(|n| n.contains(
                "The shortcut F9 of “Convert to ASS” was removed: choose ASS in File › Save as instead."
            )),
            "unexpected notices: {notices:?}"
        );
        assert!(
            notices.iter().any(|n| n.contains(
                "The shortcut Ctrl-Alt-2 of “Convert to MPL2” was removed: use File › Export as instead."
            )),
            "unexpected notices: {notices:?}"
        );
        assert_eq!(
            settings
                .read(cx)
                .list(ids::SHORTCUTS_HOTKEYS, WindowId(0)),
            vec!["GLOBAL_SAVE_SUBS G=Ctrl-S".to_owned()]
        );

        for symbol in [
            "GLOBAL_CONVERT_TO_ASS",
            "GLOBAL_CONVERT_TO_SRT",
            "GLOBAL_CONVERT_TO_TMP",
            "GLOBAL_CONVERT_TO_MDVD",
            "GLOBAL_CONVERT_TO_MPL2",
        ] {
            assert!(
                keymap
                    .read(cx)
                    .shortcut_for(symbol, Some(HotkeyWindow::Global))
                    .is_none(),
                "retired conversion shortcut `{symbol}` must not be installed"
            );
            assert!(
                CommandRegistry::dispatch_global(symbol, &serde_json::Value::Null, None, cx)
                    .is_err(),
                "retired conversion command `{symbol}` must not run"
            );
        }
    });
}

// parity: ShellTest::invalidShortcutsAreLogged
#[gpui::test]
fn invalid_shortcuts_are_logged(cx: &mut TestAppContext) {
    cx.update(|cx| {
        install_shell_globals(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings.update(cx, |s, cx| {
            s.set(
                ids::SHORTCUTS_HOTKEYS,
                SettingValue::List(vec![
                    "GLOBAL_SAVE_SUBS G=Ctrl-Bogus".to_owned(),
                    "GLOBAL_HISTORY G=Ctrl-Shift-H".to_owned(),
                ]),
                cx,
            )
            .expect("set shortcuts.hotkeys");
        });

        let i18n = I18n::bundled();
        let keymap = cx.new(|_| KeymapEntity::with_defaults());
        let notices = keymap.update(cx, |km, cx| {
            km.sanitize_and_sync_from_settings(&settings, &i18n, cx)
        });
        assert_eq!(notices, vec!["Shortcut “Bogus” is invalid".to_owned()]);
        let km = keymap.read(cx);
        assert_eq!(
            km.accel_of("GLOBAL_SAVE_SUBS", HotkeyWindow::Global),
            Some("Ctrl-Bogus")
        );
        assert!(
            km.shortcut_for("GLOBAL_SAVE_SUBS", Some(HotkeyWindow::Global))
                .is_none()
        );
        assert_eq!(
            km.shortcut_for("GLOBAL_HISTORY", Some(HotkeyWindow::Global)),
            Some("Ctrl-Shift-H")
        );
    });
}

// parity: ShellTest::hotkeysRouteByWindow
#[gpui::test]
fn hotkeys_route_by_window(cx: &mut TestAppContext) {
    cx.update(|cx| {
        install_shell_globals(cx);
        let keymap = cx.new(|_| KeymapEntity::with_defaults());
        keymap.update(cx, |km, cx| {
            let doubtful_id = hotkey_id_of("EDITBOX_FIND_NEXT_DOUBTFUL").unwrap();
            let dup_id = hotkey_id_of("GRID_DUPLICATE_LINES").unwrap();
            km.map_gesture(
                doubtful_id,
                "Ctrl-Shift-U",
                HotkeyWindow::Grid,
                HotkeyAnswer::Cancel,
                cx,
            );
            km.map_gesture(
                dup_id,
                "Ctrl-Shift-L",
                HotkeyWindow::Video,
                HotkeyAnswer::Cancel,
                cx,
            );
        });

        let km = keymap.read(cx);
        let ctrl_shift_u = parse_accel("Ctrl-Shift-U").unwrap();
        let ctrl_shift_l = parse_accel("Ctrl-Shift-L").unwrap();
        assert_eq!(
            km.action_for_window(HotkeyWindow::Grid, &ctrl_shift_u, false, 0)
                .as_deref(),
            Some("EDITBOX_FIND_NEXT_DOUBTFUL")
        );
        assert_eq!(
            km.action_for_window(HotkeyWindow::Editor, &ctrl_shift_u, false, 0),
            None
        );
        assert_eq!(
            km.action_for_window(HotkeyWindow::Video, &ctrl_shift_l, false, 0)
                .as_deref(),
            Some("GRID_DUPLICATE_LINES")
        );
        assert_eq!(
            km.action_for_window(HotkeyWindow::Grid, &ctrl_shift_l, false, 0),
            None
        );

        assert_eq!(
            km.action_for_window(HotkeyWindow::Grid, &parse_accel("Space").unwrap(), false, 0)
                .as_deref(),
            Some("VIDEO_PLAY_PAUSE")
        );
        assert_eq!(
            km.action_for_window(HotkeyWindow::Grid, &parse_accel("Up").unwrap(), false, 0),
            None
        );
        assert_eq!(
            km.action_for_window(HotkeyWindow::Video, &parse_accel("Up").unwrap(), false, 0)
                .as_deref(),
            Some("VIDEO_MINUTE_FORWARD")
        );
        assert_eq!(
            km.action_for_window(
                HotkeyWindow::Editor,
                &parse_accel("Ctrl-B").unwrap(),
                false,
                0
            )
            .as_deref(),
            Some("EDITBOX_INSERT_BOLD")
        );
        assert_eq!(
            km.action_for_window(
                HotkeyWindow::Editor,
                &parse_accel("Shift-Enter").unwrap(),
                false,
                0
            )
            .as_deref(),
            Some("EDITBOX_SPLIT_LINE")
        );
        assert_eq!(
            km.action_for_window(
                HotkeyWindow::Editor,
                &parse_accel("Shift-:").unwrap(),
                false,
                0
            ),
            None
        );
        assert_eq!(
            km.action_for_window(HotkeyWindow::Video, &parse_accel(";").unwrap(), false, 0)
                .as_deref(),
            Some("VIDEO_5_SECONDS_BACKWARD")
        );
        assert_eq!(
            km.action_for_window(
                HotkeyWindow::Editor,
                &parse_accel("Num 0").unwrap(),
                false,
                0
            ),
            None
        );

        keymap.update(cx, |km, cx| {
            let swap_id = hotkey_id_of("GRID_SWAP_LINES").unwrap();
            km.map_gesture(
                swap_id,
                "Ctrl-Shift-W",
                HotkeyWindow::Editor,
                HotkeyAnswer::Cancel,
                cx,
            );
            km.map_gesture(
                EDITOR_TAG_BUTTON_1_ID,
                "Alt-Ctrl-1",
                HotkeyWindow::Editor,
                HotkeyAnswer::Cancel,
                cx,
            );
        });
        let km = keymap.read(cx);
        assert_eq!(
            km.action_for_window(
                HotkeyWindow::Editor,
                &parse_accel("Ctrl-Shift-W").unwrap(),
                false,
                0
            ),
            None
        );
        assert_eq!(
            km.action_for_window(
                HotkeyWindow::Editor,
                &parse_accel("Alt-Ctrl-1").unwrap(),
                false,
                0
            ),
            None
        );
        assert_eq!(
            km.action_for_window(
                HotkeyWindow::Editor,
                &parse_accel("Alt-Ctrl-1").unwrap(),
                false,
                1
            )
            .as_deref(),
            hotkey_symbol(EDITOR_TAG_BUTTON_1_ID)
        );
    });
}

// parity: ShellTest::hotkeysFollowTheHoveredPanel
#[gpui::test]
fn hotkeys_follow_the_hovered_panel(cx: &mut TestAppContext) {
    cx.update(|cx| {
        install_shell_globals(cx);
        let keymap = cx.new(|_| KeymapEntity::with_defaults());
        let km = keymap.read(cx);

        let mut router = HoveredPanelKeyRouter::new(HotkeyWindow::Grid);
        router.set_panel_bounds(
            HotkeyWindow::Video,
            Bounds {
                origin: Point {
                    x: px(0.0),
                    y: px(0.0),
                },
                size: Size {
                    width: px(400.0),
                    height: px(300.0),
                },
            },
        );
        router.set_panel_bounds(
            HotkeyWindow::Audio,
            Bounds {
                origin: Point {
                    x: px(400.0),
                    y: px(0.0),
                },
                size: Size {
                    width: px(400.0),
                    height: px(300.0),
                },
            },
        );
        router.set_panel_bounds(
            HotkeyWindow::Grid,
            Bounds {
                origin: Point {
                    x: px(0.0),
                    y: px(300.0),
                },
                size: Size {
                    width: px(800.0),
                    height: px(300.0),
                },
            },
        );

        router.set_pointer(Some(Point {
            x: px(500.0),
            y: px(150.0),
        }));
        assert_eq!(router.hovered_panel(), Some(HotkeyWindow::Audio));
        assert_eq!(router.focused_panel(), HotkeyWindow::Grid);
        let (_, audio_stop) = router
            .resolve_keystroke(km, &parse_accel("H").unwrap(), false, false, 0)
            .expect("audio stop resolves under audio hover");
        assert_eq!(audio_stop, "AUDIO_STOP");
        assert_eq!(router.focused_panel(), HotkeyWindow::Grid);

        router.set_pointer(Some(Point {
            x: px(100.0),
            y: px(100.0),
        }));
        assert_eq!(router.hovered_panel(), Some(HotkeyWindow::Video));
        let (win, up_cmd) = router
            .resolve_keystroke(km, &parse_accel("Up").unwrap(), false, false, 0)
            .expect("video seek resolves under video hover");
        assert_eq!(win, HotkeyWindow::Video);
        assert_eq!(up_cmd, "VIDEO_MINUTE_FORWARD");
        let ctrl_d_in_video =
            router.resolve_keystroke(km, &parse_accel("Ctrl-D").unwrap(), false, false, 0);
        assert_ne!(
            ctrl_d_in_video.as_ref().map(|(_, s)| s.as_str()),
            Some("GRID_DUPLICATE_LINES")
        );

        router.set_pointer(Some(Point {
            x: px(999.0),
            y: px(999.0),
        }));
        assert_eq!(router.hovered_panel(), None);
        let (win, dup_cmd) = router
            .resolve_keystroke(km, &parse_accel("Ctrl-D").unwrap(), false, false, 0)
            .expect("grid duplicate resolves when pointer is over no panel");
        assert_eq!(win, HotkeyWindow::Grid);
        assert_eq!(dup_cmd, "GRID_DUPLICATE_LINES");

        router.set_pointer(Some(Point {
            x: px(500.0),
            y: px(150.0),
        }));
        assert_eq!(router.hovered_panel(), Some(HotkeyWindow::Audio));
        router.set_panel_bounds(
            HotkeyWindow::Audio,
            Bounds {
                origin: Point {
                    x: px(400.0),
                    y: px(0.0),
                },
                size: Size {
                    width: px(40.0),
                    height: px(30.0),
                },
            },
        );
        assert_eq!(router.hovered_panel(), None);

        router.set_focused_panel(HotkeyWindow::Audio);
        router.set_pointer(Some(Point {
            x: px(200.0),
            y: px(450.0),
        }));
        assert_eq!(router.hovered_panel(), Some(HotkeyWindow::Grid));
        let (win, dup_cmd) = router
            .resolve_keystroke(km, &parse_accel("Ctrl-D").unwrap(), false, false, 0)
            .expect("grid duplicate runs while hovering grid with audio focused");
        assert_eq!(win, HotkeyWindow::Grid);
        assert_eq!(dup_cmd, "GRID_DUPLICATE_LINES");
        assert_eq!(router.focused_panel(), HotkeyWindow::Audio);
    });
}

// parity: ShellTest::hotkeyGestureOnMenus
#[gpui::test]
fn hotkey_gesture_on_menus(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);

    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let i18n = cx.new(|_| I18nEntity::bundled());
    let keymap = cx.update(|cx| {
        let km = cx.global::<KeymapHandle>().0.clone();
        km.update(cx, |k, cx| k.bind_settings(&settings, cx));
        km
    });
    let capture = cx.update(|cx| cx.global::<HotkeyCaptureHandle>().0.clone());

    let triggered = Arc::new(AtomicUsize::new(0));
    let triggered_menu = Arc::clone(&triggered);
    let triggered_ctx = Arc::clone(&triggered);

    let i18n_for_menu = i18n.clone();
    let (menu_bar, vcx) = cx.add_window_view(move |_window, _cx| {
        MenuBarHost::new(
            default_menu_bar(),
            i18n_for_menu.clone(),
            Keymap::with_defaults(),
        )
    });
    vcx.update(|_window, cx| {
        cx.subscribe(&menu_bar, move |_, ev: &MenuBarEvent, _| {
            if matches!(ev, MenuBarEvent::CommandTriggered(_)) {
                triggered_menu.fetch_add(1, Ordering::Relaxed);
            }
        })
        .detach();
    });

    vcx.update(|window, cx| {
        menu_bar.update(cx, |mb, cx| {
            mb.open_menu(2, cx);
            mb.click_command_item("GLOBAL_OPEN_STYLE_MANAGER".to_owned(), true, window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        assert_eq!(triggered.load(Ordering::Relaxed), 0);
        assert!(!menu_bar.read(cx).is_open());
        let p = capture.read(cx);
        assert!(p.is_open());
        assert_eq!(p.title(cx), "Keys for “Style manager”");
        assert!(p.offer_windows());
        capture.update(cx, |p, cx| {
            assert!(p.handle_key_down(&parse_accel("Alt-Ctrl-K").unwrap(), Some(window), cx));
        });
    });
    vcx.run_until_parked();

    vcx.update(|_window, cx| {
        assert!(!capture.read(cx).is_open());
        assert_eq!(
            keymap
                .read(cx)
                .accel_of("GLOBAL_OPEN_STYLE_MANAGER", HotkeyWindow::Global),
            Some("Alt-Ctrl-K")
        );
        assert!(settings.read(cx).hotkey_overrides().iter().any(|ov| {
            ov.window == "global"
                && ov.action == "GLOBAL_OPEN_STYLE_MANAGER"
                && ov.shortcut == "Alt-Ctrl-K"
        }));
    });

    let ctx_menu = vcx.update(|_window, cx| {
        let host = cx.new(|_| ContextMenuHost::new(i18n.clone(), Keymap::with_defaults()));
        cx.subscribe(&host, move |_, ev: &ContextMenuEvent, _| {
            if matches!(ev, ContextMenuEvent::CommandTriggered(_)) {
                triggered_ctx.fetch_add(1, Ordering::Relaxed);
            }
        })
        .detach();
        host
    });

    vcx.update(|window, cx| {
        ctx_menu.update(cx, |cm, cx| {
            cm.open(
                ContextMenuSpec {
                    anchor: Point {
                        x: px(10.0),
                        y: px(10.0),
                    },
                    items: vec![MenuItem::submenu(
                        "filtering",
                        "hotkeys-group-filtering",
                        vec![MenuItem::command(
                            "GRID_FILTER_INVERT",
                            "hotkeys-reverse-filtering",
                        )],
                    )],
                },
                cx,
            );
            cm.click_command_item("GRID_FILTER_INVERT".to_owned(), true, window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        assert_eq!(triggered.load(Ordering::Relaxed), 0);
        assert!(!ctx_menu.read(cx).is_open());
        let p = capture.read(cx);
        assert!(p.is_open());
        assert_eq!(p.selected_window(), HotkeyWindow::Grid);
        capture.update(cx, |p, cx| {
            assert!(p.handle_key_down(&parse_accel("Alt-Ctrl-R").unwrap(), Some(window), cx));
        });
    });
    vcx.run_until_parked();

    vcx.update(|_window, cx| {
        assert!(!capture.read(cx).is_open());
        assert_eq!(
            keymap
                .read(cx)
                .accel_of("GRID_FILTER_INVERT", HotkeyWindow::Grid),
            Some("Alt-Ctrl-R")
        );
        assert_eq!(
            ctx_menu
                .read(cx)
                .display_shortcut_for_command("GRID_FILTER_INVERT", cx)
                .as_deref(),
            Some("Ctrl+Alt+R")
        );
    });
}
