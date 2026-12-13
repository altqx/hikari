#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{App, AppContext as _, Subscription, TestAppContext};
use hikari_settings::{Defaults, SettingValue, ids};
use hikari_settings_ui::{SettingsPanelView, SystemColorScheme, install_settings_live_sync};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DialogControl, DialogHost, DialogMemoryStore,
    DialogRequest, DialogResult, DialogSpec, DialogValue, HotkeyWindow, I18nEntity, I18nHandle,
    KeyDispatchContext, Keymap, SettingsEntity, SettingsHandle, ShellPreferences, ToastHandle,
    ToastHost, ToastLevel, WorkspaceChanged, WorkspaceEntity, WorkspaceHandle,
    install_shell_globals, parse_accel,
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
    cx.set_global(SettingsHandle(settings));
    cx.set_global(I18nHandle(i18n));
    cx.set_global(WorkspaceHandle(workspace));
    cx.set_global(ToastHandle(toasts));
    install_settings_live_sync(cx)
}

// parity: SettingsApplyTests::theTabNameLengthFollowsAWriteFromOutsideTheDialog
#[gpui::test]
fn the_tab_name_length_follows_a_write_from_outside_the_dialog(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let workspace = cx.read(|cx| cx.global::<WorkspaceHandle>().0.clone());
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());

    let doc_id = workspace.update(cx, |ws, cx| {
        let id = ws.create_new(cx);
        ws.set_destination(
            id,
            Some(PathBuf::from(
                "a-subtitle-file-with-a-rather-long-name-for-its-tab.ass",
            )),
            cx,
        );
        id
    });

    let initial_label = cx.read(|cx| workspace.read(cx).tab_label(doc_id, cx).unwrap());
    assert_eq!(initial_label.chars().count(), 40);

    let tab_events = Arc::new(AtomicUsize::new(0));
    let tab_events_clone = Arc::clone(&tab_events);
    let _ws_sub = cx.update(|cx| {
        cx.subscribe(&workspace, move |_, event: &WorkspaceChanged, _| {
            if matches!(event, WorkspaceChanged::TabLabelsChanged) {
                tab_events_clone.fetch_add(1, Ordering::SeqCst);
            }
        })
    });

    settings.update(cx, |s, cx| {
        s.set(ids::PROGRAM_TAB_TEXT_MAX_CHARS, SettingValue::Int(25), cx)
            .unwrap();
    });

    let updated_label = cx.read(|cx| workspace.read(cx).tab_label(doc_id, cx).unwrap());
    assert_eq!(updated_label.chars().count(), 25);
    assert_eq!(tab_events.load(Ordering::SeqCst), 1);
    assert_eq!(
        cx.read(|cx| cx.global::<ShellPreferences>().tab_text_max_chars),
        25
    );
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
fn settings_panel_uses_apply_notice_ftl_from_audit_table(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());
    let i18n = cx.read(|cx| cx.global::<I18nHandle>().0.clone());
    let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
    panel.update(cx, |view, cx| {
        view.select_page("audio", cx);
    });
    let rows = cx.read(|cx| panel.read(cx).visible_rows_for_active_page(cx));
    let delay_row = rows.iter().find(|r| r.id == ids::AUDIO_DELAY).unwrap();
    assert!(delay_row.next_open_notice);
    assert_eq!(
        delay_row.apply_notice_ftl,
        Some("options-applies-when-the-audio-opens")
    );
    let volume_row = rows.iter().find(|r| r.id == ids::AUDIO_AUTO_FOCUS).unwrap();
    assert!(!volume_row.next_open_notice);
    assert_eq!(volume_row.apply_notice_ftl, None);
}

// parity: ShellTest::lineEditorResetPageClearsTagButtons
#[gpui::test]
fn line_editor_reset_page_clears_tag_buttons(cx: &mut TestAppContext) {
    let _sub = cx.update(setup_live_env);
    let settings = cx.read(|cx| cx.global::<SettingsHandle>().0.clone());
    let i18n = cx.read(|cx| cx.global::<I18nHandle>().0.clone());

    settings.update(cx, |s, cx| {
        s.set(ids::EDITOR_TAG_BUTTONS, SettingValue::Int(2), cx)
            .unwrap();
        s.set(
            ids::EDITOR_TAG_BUTTON1,
            SettingValue::Text("{\n\t\\b1\n\t0\n\tBold\n\t\n}".to_owned()),
            cx,
        )
        .unwrap();
    });

    let panel = cx.new(|cx| SettingsPanelView::new(settings.clone(), i18n, cx));
    panel.update(cx, |view, cx| {
        view.select_page("lineEditor", cx);
    });
    assert_eq!(cx.read(|cx| panel.read(cx).tag_button_slots(cx).len()), 2);

    panel.update(cx, |view, cx| {
        view.reset_page("lineEditor", cx);
    });
    assert!(cx.read(|cx| panel.read(cx).tag_button_slots(cx).is_empty()));
    assert_eq!(
        cx.read(|cx| settings
            .read(cx)
            .integer(ids::EDITOR_TAG_BUTTONS, hikari_settings::WindowId(0))),
        0
    );
    assert!(!cx.read(|cx| {
        settings
            .read(cx)
            .modified_setting_ids(hikari_settings::WindowId(0))
            .contains(&ids::EDITOR_TAG_BUTTON1)
    }));
}
