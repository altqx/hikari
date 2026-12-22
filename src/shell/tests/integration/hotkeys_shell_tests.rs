use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    AppContext as _, BorrowAppContext as _, Context, FocusHandle, InteractiveElement as _,
    IntoElement, Render, Styled as _, TestAppContext, Window, div,
};
use hikari_hotkeys::{HotkeyAnswer, RegisteredPluginCommand, VIDEO_PLAY_PAUSE_ID, hotkey_id_of};
use hikari_i18n::I18n;
use hikari_settings::{AutomationHotkey, Defaults};
use hikari_shell::{
    CommandRegistry, HotkeyCaptureHandle, HotkeyWindow, Keymap, KeymapChanged, KeymapEntity,
    KeymapHandle, SettingsEntity, install_shell_globals, parse_accel, route_shell_keys,
    text_field_owns_key,
};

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
            Some("Ctrl+Alt+H")
        );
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
