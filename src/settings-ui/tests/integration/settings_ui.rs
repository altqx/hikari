#![forbid(unsafe_code)]

use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, Modifiers,
    ParentElement as _, Render, Styled as _, Subscription, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use gpui_component::Root;
use hikari_i18n::Pseudo;
use hikari_settings::{
    Defaults, SETTING_DEFINITIONS, SettingDisposition, SettingValue, WindowId, ids,
};
use hikari_settings_ui::{
    SettingsPanelView, ShortcutItem, ShortcutsPageView, SystemColorScheme, open_settings_dialog,
    register_settings_ui,
};
use hikari_shell::keymap_data::{
    HotkeyAnswer, HotkeyFilterMode, RegisteredMacroCommand, RegisteredPluginCommand,
};
use hikari_shell::{
    DialogHost, HotkeyWindow, I18nEntity, I18nHandle, KeymapEntity, KeymapHandle, LayoutDirection,
    SettingsChanged, SettingsEntity, SettingsHandle, WorkspaceEntity, WorkspaceHandle,
    assert_pseudo_localized, dialog_window_handle, install_shell_globals,
};
use hikari_theme::ThemeType;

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

fn open_shortcuts_page(cx: &mut TestAppContext) -> (Entity<ShortcutsPageView>, VisualTestContext) {
    let mut page_slot: Option<Entity<ShortcutsPageView>> = None;
    let window = cx.open_window(size(px(960.0), px(720.0)), |window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let page = cx.new(|cx| ShortcutsPageView::new(i18n, window, cx));
        page_slot = Some(page.clone());
        Root::new(page, window, cx)
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    (page_slot.expect("page"), vcx)
}

fn select_row(page: &mut ShortcutsPageView, title: &str, cx: &mut Context<ShortcutsPageView>) {
    let position = page
        .rows()
        .iter()
        .position(|row| page.row_title(row) == title)
        .unwrap_or_else(|| panic!("no row {title}"));
    page.select(position, cx);
}

#[gpui::test]
fn shortcuts_page_saves_macro_plugin_and_built_in_edits_and_undoes_them(cx: &mut TestAppContext) {
    let _sub =
        cx.update(|cx| setup_globals(cx, SettingsEntity::in_memory(Defaults::default()), None));
    let keymap = cx.update(|cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let keymap = cx.new(|cx| {
            let mut keymap = KeymapEntity::with_defaults();
            keymap.bind_settings(&settings, cx);
            keymap.register_macro(
                RegisteredMacroCommand {
                    id: "Script blur.lua-0".to_owned(),
                    title: "Blur edges".to_owned(),
                    script_name: "blur.lua".to_owned(),
                    script_sha256: String::new(),
                },
                cx,
            );
            keymap.register_plugin_command(
                RegisteredPluginCommand {
                    id: "plugin.demo.run".to_owned(),
                    title: "Run".to_owned(),
                    plugin_name: "Demo".to_owned(),
                    default_key: Some("Ctrl+Alt+9".to_owned()),
                },
                cx,
            );
            keymap
        });
        cx.set_global(KeymapHandle(keymap.clone()));
        keymap
    });
    let (page, mut vcx) = open_shortcuts_page(cx);
    let accel = |id: &str, vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let keymap = keymap.read(cx);
            keymap
                .script_registry()
                .active_shortcut(id)
                .map(|(_, accel)| accel.to_owned())
        })
    };

    page.update(&mut vcx, |page, cx| {
        page.set_filter(HotkeyFilterMode::Automation, cx);
        select_row(page, "blur.lua › Blur edges", cx);
        page.map_selected("Alt-Ctrl-8", HotkeyWindow::Global, HotkeyAnswer::Cancel, cx);
        page.set_filter(HotkeyFilterMode::Plugins, cx);
        select_row(page, "Demo › Run", cx);
        page.delete_selected(cx);
    });
    vcx.run_until_parked();
    assert_eq!(
        accel("Script blur.lua-0", &mut vcx).as_deref(),
        Some("Alt-Ctrl-8")
    );
    assert_eq!(accel("plugin.demo.run", &mut vcx), None);
    let saved: Vec<(String, String)> = vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.read(cx);
        settings
            .automation_hotkeys()
            .into_iter()
            .map(|saved| (saved.id, saved.shortcut))
            .collect()
    });
    assert_eq!(
        saved,
        [
            ("Script blur.lua-0".to_owned(), "Alt-Ctrl-8".to_owned()),
            ("plugin.demo.run".to_owned(), String::new()),
        ]
    );

    page.update(&mut vcx, |page, cx| page.undo(cx));
    vcx.run_until_parked();
    assert_eq!(
        accel("plugin.demo.run", &mut vcx).as_deref(),
        Some("Alt-Ctrl-9")
    );

    page.update(&mut vcx, |page, cx| {
        page.set_filter(HotkeyFilterMode::All, cx);
        select_row(page, "Save", cx);
        page.map_selected(
            "Alt-Ctrl-8",
            HotkeyWindow::Global,
            HotkeyAnswer::SetAnyway,
            cx,
        );
        page.set_conflicts_only(true, cx);
        let macro_row = page
            .rows()
            .iter()
            .find(|row| page.row_title(row) == "blur.lua › Blur edges")
            .expect("the clash lists both holders")
            .clone();
        assert_eq!(macro_row.clashes.len(), 1);
        assert_eq!(
            page.row_note(&macro_row, cx).as_deref(),
            Some("Save takes it")
        );

        select_row(page, "blur.lua › Blur edges", cx);
        page.toggle_block(-1, cx);
        let kept = page.editor().selected_row().expect("a selected row");
        assert_eq!(page.row_title(&kept), "blur.lua › Blur edges");

        page.set_filter(HotkeyFilterMode::Audio, cx);
        let bound = |name: &str| (name.to_owned(), Some("Alt-Ctrl-8".to_owned()));
        assert_eq!(
            page.matching("EDGES blur"),
            [bound("blur.lua › Blur edges")]
        );
        assert!(page.matching("global save").contains(&bound("Global Save")));
        assert_eq!(page.matching("Alt-Ctrl-8"), []);
        assert_eq!(page.matching("  "), []);
    });
}

#[gpui::test]
fn shortcuts_page_arrows_skip_headings_and_search_keeps_only_headings_with_matches(
    cx: &mut TestAppContext,
) {
    let _sub =
        cx.update(|cx| setup_globals(cx, SettingsEntity::in_memory(Defaults::default()), None));
    let (page, mut vcx) = open_shortcuts_page(cx);
    vcx.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.set_filter(HotkeyFilterMode::Audio, cx);
            window.focus(&page.focus_handle(cx), cx);
        });
        window.draw(cx).clear(cx);
    });
    let last_of_first_group = page.update(&mut vcx, |page, cx| {
        let next_heading = page.items()[3..]
            .iter()
            .position(|item| matches!(item, ShortcutItem::Group(_)))
            .expect("a second group")
            + 3;
        let ShortcutItem::Row(position) = page.items()[next_heading - 1] else {
            panic!("a row ends the group");
        };
        page.select(position, cx);
        position
    });
    vcx.simulate_keystrokes("down");
    page.update(&mut vcx, |page, _| {
        assert_eq!(page.editor().selected(), Some(last_of_first_group + 1));
    });
    vcx.simulate_keystrokes("up up");
    page.update(&mut vcx, |page, cx| {
        assert_eq!(page.editor().selected(), Some(last_of_first_group - 1));

        let all = page.rows().len();
        page.set_search("play", cx);
        assert!((1..all).contains(&page.rows().len()));
        for pair in page.items().windows(2) {
            if matches!(pair[0], ShortcutItem::Group(_)) {
                assert!(matches!(pair[1], ShortcutItem::Row(_)), "{pair:?}");
            }
        }
        page.set_search("no command is called this", cx);
        assert_eq!(page.items(), [ShortcutItem::Columns]);
    });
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
    let page_label = |page: &str, cx: &App| {
        view.read(cx)
            .sidebar_entries(cx)
            .into_iter()
            .find(|entry| entry.id == page)
            .expect("a page in the sidebar")
            .label
    };

    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_page(), "general");
        assert_eq!(page_label("general", cx), "General");
        let i18n = cx.global::<I18nHandle>().0.clone();
        i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::Accents, cx));
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let mut shown: Vec<(String, String)> = Vec::new();
        for page in ["general", "hotkeys"] {
            view.update(cx, |panel, cx| panel.select_page(page, cx));
            shown.push((format!("settings.page.{page}"), page_label(page, cx)));
        }
        let page = view.update(cx, |panel, cx| panel.shortcuts_page(window, cx));
        page.update(cx, |page, _| {
            assert!(page.rows().len() >= 450, "got {}", page.rows().len());
            for row in page.rows() {
                shown.push((format!("shortcut.{}", row.name), page.row_title(row)));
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

struct DialogOpener(Entity<DialogHost>);

impl Render for DialogOpener {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

#[gpui::test]
fn settings_open_again_at_the_page_shown_last(cx: &mut TestAppContext) {
    let _sub =
        cx.update(|cx| setup_globals(cx, SettingsEntity::in_memory(Defaults::default()), None));
    let (settings, i18n) = cx.update(|cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings
            .update(cx, |settings, cx| {
                let video = SettingValue::Text("video".to_owned());
                settings.set(ids::WORKSPACE_SETTINGS_PAGE, video, cx)
            })
            .expect("a page");
        (settings, cx.global::<I18nHandle>().0.clone())
    });
    let (_, opener) = cx.add_window_view(|_, cx| DialogOpener(cx.new(|_| DialogHost::new(i18n))));
    for time in ["first", "second"] {
        opener.update(|_, cx| open_settings_dialog(None, cx));
        opener.run_until_parked();
        let dialog = opener
            .update(|_, cx| dialog_window_handle("settings", cx)?.window(cx))
            .expect("Settings is open");
        let mut dialog = VisualTestContext::from_window(dialog, opener);
        dialog.simulate_accessibility_activation();
        dialog.simulate_click(point(px(600.0), px(620.0)), Modifiers::none());
        for _ in 0..5 {
            dialog.update(|window, cx| window.simulate_next_frame(cx));
            dialog.run_until_parked();
        }
        let page = settings.read_with(opener, |settings, _| {
            settings.text(ids::WORKSPACE_SETTINGS_PAGE, WindowId::YOURS)
        });
        assert_eq!(page, "video", "{time}");
        dialog.simulate_keystrokes("escape");
        dialog.run_until_parked();
        assert_eq!(opener.windows().len(), 1);
    }
}
