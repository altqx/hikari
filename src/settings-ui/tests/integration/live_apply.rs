#![forbid(unsafe_code)]

use std::collections::HashMap;

use gpui::{App, AppContext as _, Subscription, TestAppContext};
use hikari_settings::{Defaults, SettingValue, apply_notice_ftl, ids};
use hikari_settings_ui::{SettingsPanelView, SystemColorScheme, install_settings_live_sync};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DialogControl, DialogHost, DialogMemoryStore,
    DialogRequest, DialogResult, DialogSpec, DialogValue, HotkeyWindow, I18nEntity, I18nHandle,
    KeyDispatchContext, Keymap, SettingsEntity, SettingsHandle, ShellPreferences, StatusAlignment,
    StatusBarHandle, StatusBarHost, ToastHandle, ToastHost, ToastLevel, WorkspaceEntity,
    WorkspaceHandle, install_shell_globals, parse_accel, toggle_status_bar_item_visibility,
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
    cx.set_global(StatusBarHandle(status_bar));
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
        IconBridge::global(cx).install_plugin_theme(PluginIconTheme {
            id: "alt-icons".to_owned(),
            title: "Alt Icons".to_owned(),
            plugin: "test.plugin".to_owned(),
            icons,
        });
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
fn toasts_hidden_questions_and_dialog_memory_apply_live(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());
    let toasts = cx.read(|cx| cx.global::<ToastHandle>().0.clone());
    let i18n = cx.read(|cx| cx.global::<I18nHandle>().0.clone());
    let dialogs = cx.new(|_| DialogHost::new(i18n));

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

    settings.update(cx, |s, cx| {
        s.set(
            ids::NOTICES_HIDDEN_QUESTIONS,
            SettingValue::List(vec!["confirm-delete".to_owned()]),
            cx,
        )
        .unwrap();
    });
    let opened = dialogs.update(cx, |host, cx| {
        host.open_question(
            DialogSpec::confirm("confirm-delete", "main-window-ok", "Delete?"),
            cx,
        )
    });
    assert!(!opened);
    let other_opened = dialogs.update(cx, |host, cx| {
        host.open_question(
            DialogSpec::confirm("confirm-export", "main-window-ok", "Export?"),
            cx,
        )
    });
    assert!(other_opened);

    let request = DialogRequest {
        controls: vec![DialogControl {
            kind: "intedit".to_owned(),
            name: "blur".to_owned(),
            initial: DialogValue::Integer(1),
            int_min: 0,
            int_max: 100,
            ..DialogControl::default()
        }],
        buttons: vec!["OK".to_owned()],
        button_ids: vec!["ok".to_owned()],
    };
    settings.update(cx, |s, cx| {
        s.set(
            ids::AUTOMATION_DIALOG_ANSWERS,
            SettingValue::List(vec![
                "blur-macro\t{\"sent\":{\"blur\":1},\"answered\":{\"blur\":5},\"button\":0}"
                    .to_owned(),
            ]),
            cx,
        )
        .unwrap();
    });
    let default_disabled_prefill = cx.read(|cx| {
        cx.global::<DialogMemoryStore>()
            .prefill("blur-macro", &request)
    });
    assert_eq!(
        default_disabled_prefill.values,
        vec![DialogValue::Integer(1)]
    );

    settings.update(cx, |s, cx| {
        s.set(
            ids::AUTOMATION_FILL_LAST_ANSWERS,
            SettingValue::Bool(true),
            cx,
        )
        .unwrap();
    });
    let prefilled = cx.read(|cx| {
        cx.global::<DialogMemoryStore>()
            .prefill("blur-macro", &request)
    });
    assert_eq!(
        prefilled,
        DialogResult {
            pressed: -1,
            values: vec![DialogValue::Integer(5)],
        }
    );

    settings.update(cx, |s, cx| {
        s.set(
            ids::AUTOMATION_FILL_LAST_ANSWERS,
            SettingValue::Bool(false),
            cx,
        )
        .unwrap();
    });
    let not_prefilled = cx.read(|cx| {
        cx.global::<DialogMemoryStore>()
            .prefill("blur-macro", &request)
    });
    assert_eq!(not_prefilled.values, vec![DialogValue::Integer(1)]);

    settings.update(cx, |s, cx| {
        s.set(
            ids::AUTOMATION_FILL_LAST_ANSWERS,
            SettingValue::Bool(true),
            cx,
        )
        .unwrap();
        s.set(
            ids::AUTOMATION_DIALOG_ANSWERS,
            SettingValue::List(Vec::new()),
            cx,
        )
        .unwrap();
    });
    assert!(cx.read(|cx| cx.global::<DialogMemoryStore>().is_empty()));
}

#[gpui::test]
fn shell_preferences_numpad_title_bar_ai_sidebar_and_fit_video_apply_live(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());

    let mut keymap = Keymap::with_defaults();
    keymap.set_binding(HotkeyWindow::Global, "GLOBAL_SAVE_SUBS", "Num 1");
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
        s.set(
            ids::APPEARANCE_AI_SIDE_BAR,
            SettingValue::Text("left".to_owned()),
            cx,
        )
        .unwrap();
        s.set(ids::VIDEO_FIT_PANEL_TO_VIDEO, SettingValue::Bool(true), cx)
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
        Some("GLOBAL_SAVE_SUBS")
    );

    cx.read(|cx| {
        let prefs = cx.global::<ShellPreferences>();
        assert!(prefs.uses_system_title_bar());
        assert!(prefs.ai_side_bar_on_left());
        assert!(prefs.fit_panel_to_video);
    });
}

#[gpui::test]
fn rows_say_when_their_change_waits_for_the_next_open(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());
    let i18n = cx.read(|cx| cx.global::<I18nHandle>().0.clone());
    let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
    panel.update(cx, |view, cx| {
        view.select_page("audio", cx);
    });
    let mut rows = cx.read(|cx| panel.read(cx).visible_rows_for_active_page(cx));

    panel.update(cx, |view, cx| {
        view.select_page("video", cx);
    });
    let video_rows = cx.read(|cx| panel.read(cx).visible_rows_for_active_page(cx));
    rows.extend(video_rows.iter().cloned());
    let waiting: Vec<_> = rows
        .iter()
        .filter_map(|row| Some((row, apply_notice_ftl(&row.id)?)))
        .collect();
    assert!(waiting.iter().any(|(row, _)| row.id == ids::AUDIO_DELAY));
    for (row, notice) in waiting {
        let notice = cx.read(|cx| {
            cx.global::<I18nHandle>()
                .0
                .read(cx)
                .get(notice)
                .into_owned()
        });
        assert!(row.description.contains(&notice), "{}", row.id);
    }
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
    let status_bar = cx.read(|cx| cx.global::<StatusBarHandle>().0.clone());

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
    assert!(cx.read(|cx| cx.global::<ShellPreferences>().is_status_item_hidden("cps")));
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
    assert!(!cx.read(|cx| cx.global::<ShellPreferences>().is_status_item_hidden("cps")));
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
        settings.read_with(cx, |s, _| s
            .text(ids::WORKSPACE_SETTINGS_PAGE, hikari_settings::WindowId(0))),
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
