#![forbid(unsafe_code)]

use std::sync::Arc;

use gpui::{
    App, AppContext as _, Entity, Focusable as _, Keystroke, Subscription, TestAppContext,
    VisualTestContext, px, size,
};
use gpui_component::Root;
use hikari_i18n::Pseudo;
use hikari_settings::{Defaults, SETTING_DEFINITIONS, SettingDisposition, SettingValue, ids};
use hikari_settings_ui::{
    CustomShortcutRow, SettingsPanelView, ShortcutListItem, SystemColorScheme, register_settings_ui,
};
use hikari_shell::{
    HotkeyWindow, I18nEntity, I18nHandle, LayoutDirection, SettingsChanged, SettingsEntity,
    SettingsHandle, WorkspaceEntity, WorkspaceHandle, assert_pseudo_localized,
    install_shell_globals,
};
use hikari_theme::{BuiltinTheme, ThemeType};

fn setup_globals(
    cx: &mut App,
    settings_entity: SettingsEntity,
    system_scheme: Option<ThemeType>,
) -> Subscription {
    install_shell_globals(cx);
    cx.set_global(SystemColorScheme(system_scheme));
    let settings = cx.new(|_| settings_entity);
    let i18n = cx.new(|_| I18nEntity::bundled());
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(SettingsHandle(settings));
    cx.set_global(I18nHandle(i18n));
    cx.set_global(WorkspaceHandle(workspace));
    register_settings_ui(cx)
}

#[gpui::test]
fn every_active_setting_notifies_subscribers_live_through_settings_entity(cx: &mut TestAppContext) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));
    let seen_cb = Arc::clone(&seen);

    let (settings, _sub) = cx.update(|cx| {
        install_shell_globals(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let sub = cx.subscribe(&settings, move |_, event: &SettingsChanged, _| {
            seen_cb
                .lock()
                .unwrap()
                .extend_from_slice(&event.changed_ids);
        });
        (settings, sub)
    });

    let defaults = Defaults::default();
    let mut expected_count = 0usize;
    cx.update(|cx| {
        for def in SETTING_DEFINITIONS {
            if def.disposition == SettingDisposition::Excluded {
                continue;
            }
            let next = defaults.next_value(def);
            settings.update(cx, |entity, cx| {
                entity.set(def.id, next, cx).unwrap();
            });
            expected_count += 1;
        }
    });
    cx.run_until_parked();

    let recorded = seen.lock().unwrap();
    assert_eq!(recorded.len(), expected_count);
}

#[gpui::test]
fn shortcuts_group_headers_order_skip_nav_and_hide_when_empty(cx: &mut TestAppContext) {
    let _sub =
        cx.update(|cx| setup_globals(cx, SettingsEntity::in_memory(Defaults::default()), None));
    let mut view_slot: Option<Entity<SettingsPanelView>> = None;
    let window = cx.open_window(size(px(960.0), px(720.0)), |window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
        view_slot = Some(panel.clone());
        Root::new(panel, window, cx)
    });
    let view = view_slot.expect("panel");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);

    let (base_count, header_count, second_header_idx) = vcx.update(|_, cx| {
        view.update(cx, |panel, cx| {
            panel.select_page("hotkeys", cx);
            let base_count = panel.shortcuts_model(cx).command_count();
            assert!(
                base_count >= 450,
                "expected ~452+ named commands, got {base_count}"
            );

            let items = panel.shortcuts_model(cx).visible_items().to_vec();
            let headers: Vec<_> = items
                .iter()
                .filter_map(ShortcutListItem::header)
                .map(|h| (h.id.clone(), h.title.clone(), h.is_menu))
                .collect();

            let expected_menu_prefix = [
                ("global.menu.file", "File", true),
                ("global.menu.edit", "Edit", true),
                ("global.menu.subtitles", "Subtitles", true),
                ("global.menu.video", "Video", true),
                ("global.menu.audio", "Audio", true),
                ("global.menu.automation", "Automation", true),
                ("global.menu.view", "View", true),
                ("global.menu.help", "Help", true),
            ];
            for (idx, (exp_id, exp_title, exp_menu)) in expected_menu_prefix.iter().enumerate() {
                assert_eq!(
                    (
                        headers[idx].0.as_str(),
                        headers[idx].1.as_str(),
                        headers[idx].2
                    ),
                    (*exp_id, *exp_title, *exp_menu),
                    "menu header {idx} out of menu bar order"
                );
            }

            let expected_off_menu_global = [
                ("global.files-and-session", "Files and session", false),
                ("global.editing-lines", "Editing lines", false),
                ("global.timing", "Timing", false),
                (
                    "global.view-panels-and-layouts",
                    "View, panels and layouts",
                    false,
                ),
                ("global.tools-and-automation", "Tools and automation", false),
            ];
            for (offset, (exp_id, exp_title, exp_menu)) in
                expected_off_menu_global.iter().enumerate()
            {
                let idx = expected_menu_prefix.len() + offset;
                assert_eq!(
                    (
                        headers[idx].0.as_str(),
                        headers[idx].1.as_str(),
                        headers[idx].2
                    ),
                    (*exp_id, *exp_title, *exp_menu),
                    "off-menu global header {offset} out of #1493 order"
                );
            }

            assert_eq!(
                panel.shortcuts_model(cx).visible_command_count(),
                base_count
            );
            assert!(items[0].is_header());
            assert_eq!(panel.shortcuts_model(cx).selected_item(), Some(1));

            let second_header_idx = items
                .iter()
                .enumerate()
                .skip(1)
                .find_map(|(i, item)| item.is_header().then_some(i))
                .expect("second group header");
            assert!(!panel.select_shortcut_item(0, cx));
            assert!(!panel.select_shortcut_item(second_header_idx, cx));
            assert!(!panel.begin_edit_shortcut_item(0, cx));
            assert!(!panel.begin_edit_shortcut_item(second_header_idx, cx));
            assert_eq!(panel.shortcuts_model(cx).selected_item(), Some(1));
            assert_eq!(panel.shortcuts_model(cx).editing_item(), None);

            assert!(panel.select_shortcut_item(second_header_idx - 1, cx));
            assert_eq!(
                panel.select_next_shortcut(cx),
                Some(second_header_idx + 1),
                "Down navigation must jump over group header"
            );
            assert_eq!(
                panel.select_previous_shortcut(cx),
                Some(second_header_idx - 1),
                "Up navigation must jump over group header"
            );
            (base_count, headers.len(), second_header_idx)
        })
    });

    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        window.draw(cx).clear(cx);
        view.update(cx, |panel, cx| {
            assert!(panel.select_shortcut_item(second_header_idx - 1, cx));
        });
        window.draw(cx).clear(cx);
        window.dispatch_keystroke(Keystroke::parse("down").unwrap(), cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        view.update(cx, |panel, cx| {
            assert_eq!(
                panel.shortcuts_model(cx).selected_item(),
                Some(second_header_idx + 1),
                "real GPUI Down keystroke must fire on_key_down and jump over group header"
            );
        });
        window.draw(cx).clear(cx);
        window.dispatch_keystroke(Keystroke::parse("up").unwrap(), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        view.update(cx, |panel, cx| {
            assert_eq!(
                panel.shortcuts_model(cx).selected_item(),
                Some(second_header_idx - 1),
                "real GPUI Up keystroke must fire on_key_down and jump back over group header"
            );

            assert!(panel.begin_edit_shortcut_item(1, cx));
            assert_eq!(panel.shortcuts_model(cx).editing_item(), Some(1));

            panel.set_search_query("Duplicate, swap and move", cx);
            assert_eq!(
                panel.shortcuts_model(cx).visible_command_count(),
                0,
                "search must skip group headers"
            );
            assert_eq!(
                panel.shortcuts_model(cx).visible_header_count(),
                0,
                "headers with no matching rows must hide"
            );

            panel.set_search_query("Open subtitles", cx);
            let matched_headers: Vec<String> = panel
                .shortcuts_model(cx)
                .visible_items()
                .iter()
                .filter_map(ShortcutListItem::header)
                .map(|h| h.id.clone())
                .collect();
            assert!(matched_headers.contains(&"global.menu.file".to_owned()));
            assert!(
                matched_headers.len() < header_count,
                "non-matching group headers must hide"
            );

            panel.set_search_query("", cx);
            panel.set_shortcut_context_filter(Some(HotkeyWindow::Audio), cx);
            let audio_headers: Vec<&str> = panel
                .shortcuts_model(cx)
                .visible_items()
                .iter()
                .filter_map(ShortcutListItem::header)
                .map(|h| h.title.as_str())
                .collect();
            assert_eq!(
                audio_headers,
                vec!["Playback", "Navigation", "Editing", "Karaoke"]
            );

            panel.set_shortcut_context_filter(None, cx);
            panel.set_custom_shortcuts(
                vec![
                    CustomShortcutRow {
                        window: HotkeyWindow::Global,
                        symbol: "automation:macro-10".to_owned(),
                        name: "Macro 10".to_owned(),
                        accel: String::new(),
                    },
                    CustomShortcutRow {
                        window: HotkeyWindow::Global,
                        symbol: "automation:macro-2".to_owned(),
                        name: "Macro 2".to_owned(),
                        accel: "Ctrl-Alt-2".to_owned(),
                    },
                ],
                cx,
            );
            assert_eq!(panel.shortcuts_model(cx).command_count(), base_count + 2);
            let macro_names: Vec<&str> = panel
                .shortcuts_model(cx)
                .commands()
                .iter()
                .filter(|r| r.group_id == "global.macros-and-plugins")
                .map(|r| r.name.as_str())
                .collect();
            assert_eq!(macro_names, vec!["Macro 2", "Macro 10"]);
        });
    });
}

#[gpui::test]
fn shortcuts_headers_lay_out_cleanly_across_all_themes_and_font_sizes(cx: &mut TestAppContext) {
    let _sub =
        cx.update(|cx| setup_globals(cx, SettingsEntity::in_memory(Defaults::default()), None));
    let mut view_slot: Option<Entity<SettingsPanelView>> = None;
    let window = cx.open_window(size(px(960.0), px(720.0)), |window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
        view_slot = Some(panel.clone());
        Root::new(panel, window, cx)
    });
    let view = view_slot.expect("panel");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);

    vcx.update(|_, cx| {
        view.update(cx, |panel, cx| {
            panel.select_page("hotkeys", cx);
            panel.set_shortcut_context_filter(Some(HotkeyWindow::Audio), cx);
        });
    });

    for theme in [
        BuiltinTheme::Light,
        BuiltinTheme::Dark,
        BuiltinTheme::HighContrastWhite,
        BuiltinTheme::HighContrastBlack,
    ] {
        for font_size in [11i64, 13, 16, 20] {
            vcx.update(|_, cx| {
                let settings = cx.global::<SettingsHandle>().0.clone();
                settings.update(cx, |entity, cx| {
                    entity
                        .set(ids::APPEARANCE_FOLLOW_SYSTEM, false, cx)
                        .unwrap();
                    entity
                        .set(
                            ids::APPEARANCE_THEME,
                            SettingValue::Text(theme.id().to_owned()),
                            cx,
                        )
                        .unwrap();
                    entity
                        .set(ids::PROGRAM_FONT_SIZE, SettingValue::Int(font_size), cx)
                        .unwrap();
                });
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });

            vcx.update(|_, cx| {
                let panel = view.read(cx);
                let header_bounds = panel.last_shortcut_header_bounds();
                let cmd_bounds = panel.last_shortcut_command_bounds();
                for group_id in [
                    "audio.playback",
                    "audio.navigation",
                    "audio.editing",
                    "audio.karaoke",
                ] {
                    let b = header_bounds
                        .get(group_id)
                        .unwrap_or_else(|| panic!("missing header bounds for {group_id}"));
                    assert!(
                        b.size.width > px(100.0) && b.size.height > px(10.0),
                        "theme={} font={font_size} header {group_id} collapsed: {b:?}",
                        theme.id()
                    );
                }
                let pb = header_bounds["audio.playback"];
                let nav = header_bounds["audio.navigation"];
                let ed = header_bounds["audio.editing"];
                let kar = header_bounds["audio.karaoke"];
                assert!(pb.origin.y < nav.origin.y);
                assert!(nav.origin.y < ed.origin.y);
                assert!(ed.origin.y < kar.origin.y);
                assert!(
                    cmd_bounds.len() >= 31,
                    "expected all 31 Audio commands laid out"
                );
            });
        }
    }
}

#[gpui::test]
fn settings_panel_localizes_page_headers_and_shortcuts_and_mirrors_rtl(cx: &mut TestAppContext) {
    let _sub =
        cx.update(|cx| setup_globals(cx, SettingsEntity::in_memory(Defaults::default()), None));
    let mut view_slot: Option<Entity<SettingsPanelView>> = None;
    let window = cx.open_window(size(px(960.0), px(720.0)), |window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
        view_slot = Some(panel.clone());
        Root::new(panel, window, cx)
    });
    let view = view_slot.expect("panel");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);

    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_page(), "general");
        assert_eq!(view.read(cx).active_page_title(cx), "General");
        let i18n = cx.global::<I18nHandle>().0.clone();
        i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::Accents, cx));
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let mut shown: Vec<(String, String)> = Vec::new();
        for page in ["general", "hotkeys"] {
            view.update(cx, |panel, cx| panel.select_page(page, cx));
            shown.push((
                format!("settings.page.{page}"),
                view.read(cx).active_page_title(cx),
            ));
        }
        view.update(cx, |panel, cx| {
            let model = panel.shortcuts_model(cx);
            assert!(
                model.command_count() >= 460,
                "expected all built-in shortcuts, got {}",
                model.command_count()
            );
            for row in model.commands() {
                shown.push((format!("shortcut.{}", row.symbol), row.name.clone()));
            }
        });
        assert_pseudo_localized(
            shown.iter().map(|(s, t)| (s.as_str(), t.as_str())),
            &["HikariSub"],
        );

        let i18n = cx.global::<I18nHandle>().0.clone();
        i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::RightToLeft, cx));
        assert_eq!(i18n.read(cx).direction(), LayoutDirection::Rtl);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}
