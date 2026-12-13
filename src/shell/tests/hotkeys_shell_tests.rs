use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{AppContext as _, Keystroke, Point, TestAppContext, VisualTestContext, px};
use hikari_hotkeys::{
    HOTKEY_NAMES, HotkeyAnswer, RegisteredPluginCommand, VIDEO_PLAY_PAUSE_ID, hotkey_id_of,
};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, Defaults};
use hikari_shell::{
    CaptureRefusal, HotkeyCapture, HotkeyCaptureConflict, HotkeyCaptureHandle, HotkeyCaptureMode,
    HotkeyCapturePopup, HotkeyCaptureRequest, HotkeyWindow, I18nEntity, Keymap, KeymapChanged,
    KeymapEntity, KeymapHandle, SettingsEntity, capture_hotkey, capture_refusal_ftl, hotkey_ftl_id,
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
