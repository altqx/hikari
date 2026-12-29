#![forbid(unsafe_code)]

use std::collections::HashMap;

use gpui::{App, AppContext as _, Subscription, TestAppContext};
use hikari_settings::{Defaults, SettingValue, WindowId, ids};
use hikari_settings_ui::{SettingsPanelView, SystemColorScheme, install_settings_live_sync};
use hikari_shell::{
    CommandAvailability, CommandRegistry, HotkeyWindow, I18nEntity, I18nHandle, KeyDispatchContext,
    Keymap, SettingsEntity, SettingsHandle, ShellPreferences, StatusAlignment, StatusBarHost,
    ToastHandle, ToastHost, ToastLevel, WorkspaceEntity, WorkspaceHandle, install_shell_globals,
    install_status_bar, parse_accel, status_bar_in, toggle_status_bar_item_visibility,
};
use hikari_theme::{IconBridge, PluginIconTheme};
use serde_json::Value;

fn setup_live_env(cx: &mut App) -> Subscription {
    install_shell_globals(cx);
    cx.set_global(SystemColorScheme(None));
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let i18n = cx.new(|_| I18nEntity::bundled());
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let toasts = cx.new(|_| ToastHost::new(i18n.clone()));
    let status_bar = cx.new(|_| StatusBarHost::new(i18n.clone()));
    cx.set_global(SettingsHandle(settings));
    cx.set_global(I18nHandle(i18n));
    cx.set_global(WorkspaceHandle(workspace));
    cx.set_global(ToastHandle(toasts));
    install_status_bar(WindowId(0), status_bar, cx);
    install_settings_live_sync(cx)
}

#[gpui::test]
fn icon_theme_and_ai_off_apply_live_to_globals(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());

    cx.update(|cx| {
        let mut icons = HashMap::new();
        icons.insert(
            "save".to_owned(),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"><rect width=\"16\" height=\"16\"/></svg>".to_vec(),
        );
        let theme = PluginIconTheme {
            id: "alt-icons".to_owned(),
            title: "Alt Icons".to_owned(),
            plugin: "test.plugin".to_owned(),
            icons,
        };
        IconBridge::global(cx).set_plugin_themes(vec![theme], |_| false);
    });

    let gen_before = cx.read(|cx| IconBridge::global(cx).generation());
    settings.update(cx, |s, cx| {
        s.set(
            ids::APPEARANCE_ICON_THEME,
            SettingValue::Text("alt-icons".to_owned()),
            cx,
        )
        .unwrap();
    });
    assert_eq!(
        cx.read(|cx| IconBridge::global(cx).active_icon_theme()),
        Some("alt-icons".to_owned())
    );
    assert!(cx.read(|cx| IconBridge::global(cx).generation()) > gen_before);

    assert!(!cx.read(|cx| cx.global::<CommandRegistry>().ai_enabled()));
    cx.update(|cx| {
        cx.global_mut::<CommandRegistry>()
            .register_handler("GLOBAL_SHOW_AI_AGENT", |_, _, _| Ok(Value::Null));
    });
    assert_eq!(
        cx.read(|cx| cx
            .global::<CommandRegistry>()
            .availability("GLOBAL_SHOW_AI_AGENT", cx)),
        CommandAvailability::Hidden
    );

    settings.update(cx, |s, cx| {
        s.set(ids::AI_OFF, SettingValue::Bool(false), cx).unwrap();
    });
    assert!(cx.read(|cx| cx.global::<CommandRegistry>().ai_enabled()));
    assert_eq!(
        cx.read(|cx| cx
            .global::<CommandRegistry>()
            .availability("GLOBAL_SHOW_AI_AGENT", cx)),
        CommandAvailability::Enabled
    );

    settings.update(cx, |s, cx| {
        s.set(ids::AI_OFF, SettingValue::Bool(true), cx).unwrap();
    });
    assert!(!cx.read(|cx| cx.global::<CommandRegistry>().ai_enabled()));
    assert_eq!(
        cx.read(|cx| cx
            .global::<CommandRegistry>()
            .availability("GLOBAL_SHOW_AI_AGENT", cx)),
        CommandAvailability::Hidden
    );
}

#[gpui::test]
fn toasts_setting_applies_live(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());
    let toasts = cx.read(|cx| cx.global::<ToastHandle>().0.clone());

    let shown_id = toasts.update(cx, |t, cx| t.push(ToastLevel::Info, "Saved", None, cx));
    assert_ne!(shown_id, 0);
    assert_eq!(toasts.read_with(cx, |t, _| t.len()), 1);

    settings.update(cx, |s, cx| {
        s.set(ids::NOTICES_TOASTS, SettingValue::Bool(false), cx)
            .unwrap();
    });
    assert_eq!(toasts.read_with(cx, |t, _| t.len()), 0);
    let suppressed = toasts.update(cx, |t, cx| t.push(ToastLevel::Info, "Hidden", None, cx));
    assert_eq!(suppressed, 0);
}

#[gpui::test]
fn shell_preferences_numpad_and_title_bar_apply_live(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());

    let mut keymap = Keymap::with_defaults();
    keymap.set_binding(HotkeyWindow::Editor, "EDITBOX_COMMIT", "Num 1");
    let num1 = parse_accel("Num 1").unwrap();

    let ctx_before =
        cx.read(|cx| KeyDispatchContext::from_preferences(HotkeyWindow::Editor, true, cx));
    assert!(!ctx_before.allow_numpad_hotkeys);
    assert_eq!(
        keymap.resolve_keystroke(
            ctx_before.scope,
            &num1,
            ctx_before.in_text_field,
            ctx_before.allow_numpad_hotkeys,
        ),
        None
    );

    settings.update(cx, |s, cx| {
        s.set(
            ids::EDITOR_ALLOW_NUMPAD_HOTKEYS,
            SettingValue::Bool(true),
            cx,
        )
        .unwrap();
        s.set(
            ids::APPEARANCE_TITLE_BAR,
            SettingValue::Text("system".to_owned()),
            cx,
        )
        .unwrap();
    });

    let ctx_after =
        cx.read(|cx| KeyDispatchContext::from_preferences(HotkeyWindow::Editor, true, cx));
    assert!(ctx_after.allow_numpad_hotkeys);
    assert_eq!(
        keymap.resolve_keystroke(
            ctx_after.scope,
            &num1,
            ctx_after.in_text_field,
            ctx_after.allow_numpad_hotkeys,
        ),
        Some("EDITBOX_COMMIT")
    );

    cx.read(|cx| {
        let prefs = cx.global::<ShellPreferences>();
        assert_eq!(prefs.title_bar, "system");
    });
}

#[gpui::test]
fn rows_say_when_their_change_waits_for_the_next_open(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());
    let i18n = cx.read(|cx| cx.global::<I18nHandle>().0.clone());
    let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
    let audio_rows = cx.read(|cx| panel.read(cx).rows_of_page("audio", cx));
    let video_rows = cx.read(|cx| panel.read(cx).rows_of_page("video", cx));
    let notice = cx.read(|cx| {
        cx.global::<I18nHandle>()
            .0
            .read(cx)
            .get("options-applies-when-the-audio-opens")
            .into_owned()
    });
    let delay = audio_rows
        .iter()
        .find(|r| r.id == ids::AUDIO_DELAY)
        .unwrap();
    assert!(delay.description.contains(&notice));
    assert!(video_rows.iter().any(|r| r.id == ids::VIDEO_ZOOM_PERCENT));
    assert!(
        video_rows
            .iter()
            .any(|r| r.id == ids::VIDEO_FIT_PANEL_TO_VIDEO)
    );
    assert!(
        !video_rows
            .iter()
            .any(|r| r.id == ids::VIDEO_PLAYBACK_PLAYER)
    );
    assert!(
        !video_rows
            .iter()
            .any(|r| r.id == ids::VIDEO_SUBTITLE_PROVIDER)
    );
}

#[gpui::test]
fn status_bar_hidden_items_and_settings_page_apply_and_persist(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());
    let i18n = cx.read(|cx| cx.global::<I18nHandle>().0.clone());
    let status_bar = cx.read(|cx| status_bar_in(WindowId(0), cx).unwrap());

    status_bar.update(cx, |host, cx| {
        host.set_segment("cps", "15 CPS", None, StatusAlignment::Right, cx);
        host.set_segment("fps", "23.976", None, StatusAlignment::Right, cx);
    });
    assert_eq!(
        status_bar.read_with(cx, |host, _| {
            host.visible_segments()
                .into_iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>()
        }),
        vec!["cps".to_owned(), "fps".to_owned()]
    );

    let now_hidden = cx.update(|cx| toggle_status_bar_item_visibility(&settings, "cps", cx));
    assert!(now_hidden);
    assert_eq!(
        status_bar.read_with(cx, |host, _| {
            host.visible_segments()
                .into_iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>()
        }),
        vec!["fps".to_owned()]
    );

    let still_hidden = cx.update(|cx| toggle_status_bar_item_visibility(&settings, "cps", cx));
    assert!(!still_hidden);
    assert_eq!(
        status_bar.read_with(cx, |host, _| host.visible_segments().len()),
        2
    );

    let panel1 = cx.new(|cx| SettingsPanelView::new(settings.clone(), i18n.clone(), cx));
    assert_eq!(
        panel1.read_with(cx, |v, _| v.active_page().to_owned()),
        "general"
    );
    panel1.update(cx, |view, cx| {
        view.select_page("audio", cx);
    });
    assert_eq!(
        settings.read_with(cx, |s, _| s.text(ids::WORKSPACE_SETTINGS_PAGE, WindowId(0))),
        "audio"
    );

    let panel2 = cx.new(|cx| SettingsPanelView::new(settings.clone(), i18n.clone(), cx));
    assert_eq!(
        panel2.read_with(cx, |v, _| v.active_page().to_owned()),
        "audio"
    );

    settings.update(cx, |s, cx| {
        s.set(
            ids::WORKSPACE_SETTINGS_PAGE,
            SettingValue::Text("nonexistent-page".to_owned()),
            cx,
        )
        .unwrap();
    });
    let panel3 = cx.new(|cx| SettingsPanelView::new(settings.clone(), i18n, cx));
    assert_eq!(
        panel3.read_with(cx, |v, _| v.active_page().to_owned()),
        "general"
    );
}
