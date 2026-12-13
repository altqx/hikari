#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, Context, Entity, Focusable as _,
    IntoElement, Keystroke, ParentElement as _, Render, Styled as _, Subscription, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use gpui_component::{Root, Theme};
use hikari_i18n::Pseudo;
use hikari_settings::{
    Defaults, SETTING_DEFINITIONS, SettingDisposition, SettingValue, WindowId, ids,
    parse_setting_link,
};
use hikari_settings_ui::{
    CustomShortcutRow, FontUpdateState, SETTINGS_COMMAND_ID, SETTINGS_PANEL_NAME,
    SettingsLinkTarget, SettingsPanelView, ShortcutListItem, SystemColorScheme,
    apply_validated_settings, register_settings_ui,
};
use hikari_shell::{
    AppLinkRouter, CommandRegistry, ContextMenuHost, ContextMenuSpec, DialogHost, DialogSpec,
    HotkeyWindow, I18nEntity, I18nHandle, Keymap, LayoutDirection, MenuBarHost, MenuItem,
    PanelCatalog, PanelRegistrationStore, SettingsChanged, SettingsEntity, SettingsHandle,
    SettingsPageId, SettingsPageMeta, SettingsPageRegistration, SettingsPageRegistry,
    SettingsPageState, SettingsSectionMeta, SettingsTab, WorkspaceEntity, WorkspaceHandle,
    active_theme, assert_pseudo_localized, default_menu_bar, install_shell_globals,
};
use hikari_theme::{BuiltinTheme, ThemeType};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "hikari-settings-ui-{}-{tag}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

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

struct MenuSurfaceHost {
    menu_bar: Entity<MenuBarHost>,
    context_menu: Entity<ContextMenuHost>,
}

impl Render for MenuSurfaceHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(roles.field().to_gpui_rgba())
            .child(self.menu_bar.clone())
            .child(self.context_menu.clone())
    }
}

// parity: ThemeStartupTests::menusOpenOnTheThemesSurface
#[gpui::test]
fn menus_open_on_the_themes_surface(cx: &mut TestAppContext) {
    let _sub = cx.update(|cx| {
        setup_globals(
            cx,
            SettingsEntity::in_memory(Defaults::default()),
            Some(ThemeType::Dark),
        )
    });

    let mut host_slot: Option<Entity<MenuSurfaceHost>> = None;
    let window = cx.open_window(size(px(900.0), px(600.0)), |window, cx| {
        let win_id = window.window_handle().window_id();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let keymap = Keymap::with_defaults();
        let menu_bar = cx.new(|_| {
            let mut bar = MenuBarHost::new(default_menu_bar(), i18n.clone(), keymap.clone());
            bar.bind_window(win_id);
            bar
        });
        let context_menu = cx.new(|_| {
            let mut menu = ContextMenuHost::new(i18n, keymap);
            menu.bind_window(win_id);
            menu
        });
        let host = cx.new(|_| MenuSurfaceHost {
            menu_bar,
            context_menu,
        });
        host_slot = Some(host.clone());
        Root::new(host, window, cx)
    });
    let host = host_slot.expect("menu host");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));

    vcx.update(|window, cx| {
        let theme = active_theme(cx);
        let panel = theme.roles.panel();
        let field = theme.roles.field();
        let lightness = (u16::from(panel.r()) + u16::from(panel.g()) + u16::from(panel.b())) / 3;
        assert!(lightness < 128, "dark panel lightness was {lightness}");
        assert_eq!(Theme::global(cx).colors.muted, panel.to_hsla());
        assert_eq!(
            Theme::global(cx).colors.background,
            theme.roles.background().to_hsla()
        );
        assert_ne!(field, panel);

        let context_menu = host.read(cx).context_menu.clone();
        let menu_bar = host.read(cx).menu_bar.clone();

        context_menu.update(cx, |menu, cx| {
            menu.open(
                ContextMenuSpec {
                    anchor: gpui::point(px(20.0), px(20.0)),
                    items: vec![MenuItem::command("GLOBAL_OPEN_SUBS", "main-window-open")],
                },
                cx,
            );
        });
        assert!(context_menu.read(cx).is_open());
        window.draw(cx).clear(cx);

        menu_bar.update(cx, |bar, cx| {
            bar.open_menu(0, cx);
        });
        assert_eq!(menu_bar.read(cx).open_menu_index(), Some(0));
        window.draw(cx).clear(cx);

        context_menu.update(cx, |menu, cx| menu.close(cx));
        menu_bar.update(cx, |bar, cx| bar.close(cx));
        assert!(!context_menu.read(cx).is_open());
        assert_eq!(menu_bar.read(cx).open_menu_index(), None);
    });
}

// parity: SettingsApplyTests::aFontChangeRebuildsOpenDialogsOnEveryWritePath
#[gpui::test]
fn a_font_change_rebuilds_open_dialogs_on_every_write_path(cx: &mut TestAppContext) {
    let _sub = cx.update(|cx| {
        setup_globals(
            cx,
            SettingsEntity::in_memory(Defaults::default()),
            Some(ThemeType::Dark),
        )
    });

    let mut dialogs_slot: Option<Entity<DialogHost>> = None;
    let window = cx.open_window(size(px(800.0), px(500.0)), |window, cx| {
        let win_id = window.window_handle().window_id();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let dialogs = cx.new(|_| {
            let mut host = DialogHost::new(i18n);
            host.bind_window(win_id);
            host
        });
        dialogs_slot = Some(dialogs.clone());
        Root::new(dialogs, window, cx)
    });
    let dialogs = dialogs_slot.expect("dialog host");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();

    let gen0 = vcx.update(|_, cx| {
        dialogs.update(cx, |host, cx| {
            host.open(
                DialogSpec::confirm("select-lines", "select-lines-title", "Select lines"),
                cx,
            );
        });
        assert!(dialogs.read(cx).is_open());
        let gen0 = cx.global::<FontUpdateState>().generation;
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |entity, cx| {
            entity.set(ids::PROGRAM_FONT_SIZE, 14i64, cx).unwrap();
        });
        gen0
    });
    vcx.run_until_parked();

    let gen1 = vcx.update(|window, cx| {
        let gen1 = cx.global::<FontUpdateState>().generation;
        assert!(gen1 > gen0);
        assert_eq!(Theme::global(cx).font_size, px(14.0));
        window.draw(cx).clear(cx);

        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |entity, cx| {
            entity.reset(ids::PROGRAM_FONT_SIZE, cx);
        });
        gen1
    });
    vcx.run_until_parked();

    let gen2 = vcx.update(|_, cx| {
        let gen2 = cx.global::<FontUpdateState>().generation;
        assert!(gen2 > gen1);

        let settings = cx.global::<SettingsHandle>().0.clone();
        apply_validated_settings(
            &settings,
            &BTreeMap::from([
                (
                    ids::PROGRAM_FONT.to_owned(),
                    SettingValue::Text("Noto Serif".to_owned()),
                ),
                (ids::PROGRAM_FONT_SIZE.to_owned(), SettingValue::Int(15)),
            ]),
            false,
            cx,
        );
        gen2
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let gen3 = cx.global::<FontUpdateState>().generation;
        assert!(gen3 > gen2);
        let settings = cx.global::<SettingsHandle>().0.clone();
        assert_eq!(
            settings
                .read(cx)
                .integer(ids::PROGRAM_FONT_SIZE, WindowId(0)),
            15
        );
        assert_eq!(Theme::global(cx).font_family.as_ref(), "Noto Serif");
        assert_eq!(Theme::global(cx).font_size, px(15.0));
    });
}

// parity: SettingsApplyTests::recentTimecodesAreKeptForTheNextStart
#[gpui::test]
fn recent_timecodes_are_kept_for_the_next_start(cx: &mut TestAppContext) {
    let dir = temp_dir("recent-timecodes");
    let timecodes = dir.join("times.txt");
    fs::write(&timecodes, "# timecode format v2\n0\n100\n200\n").unwrap();
    let expected = timecodes.to_string_lossy().into_owned();

    cx.update(|cx| {
        let entity = cx.new(|_| SettingsEntity::open_folder(&dir, Defaults::default()));
        entity.update(cx, |store, cx| {
            store
                .set(ids::RECENT_TIMECODES, vec![expected.clone()], cx)
                .unwrap();
            assert!(store.flush());
        });
    });

    cx.update(|cx| {
        let reopened = cx.new(|_| SettingsEntity::open_folder(&dir, Defaults::default()));
        assert_eq!(
            reopened.read(cx).list(ids::RECENT_TIMECODES, WindowId(0)),
            vec![expected.clone()]
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[gpui::test]
fn sidebar_padding_child_indent_and_hover_geometry_hold_in_every_theme(cx: &mut TestAppContext) {
    let _sub = cx.update(|cx| {
        setup_globals(
            cx,
            SettingsEntity::in_memory(Defaults::default()),
            Some(ThemeType::Dark),
        )
    });

    let mut view_slot: Option<Entity<SettingsPanelView>> = None;
    let window = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let view = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
        view_slot = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = view_slot.expect("settings panel view");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);

    for builtin in [
        BuiltinTheme::Light,
        BuiltinTheme::Dark,
        BuiltinTheme::HighContrastWhite,
        BuiltinTheme::HighContrastBlack,
    ] {
        vcx.update(|window, cx| {
            let settings = cx.global::<SettingsHandle>().0.clone();
            settings.update(cx, |entity, cx| {
                entity
                    .set(ids::APPEARANCE_FOLLOW_SYSTEM, false, cx)
                    .unwrap();
                entity
                    .set(ids::APPEARANCE_THEME, builtin.id().to_owned(), cx)
                    .unwrap();
            });
            view.update(cx, |panel, cx| {
                panel.select_page("updates", cx);
            });
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        let (idle_rows, idle_labels, idle_model) = vcx.update(|_, cx| {
            let panel = view.read(cx);
            (
                panel.rendered_row_bounds(),
                panel.rendered_label_bounds(),
                panel.sidebar_geometry(cx),
            )
        });

        assert!(
            idle_rows.contains_key("updates") && idle_rows.contains_key("updates.plugins"),
            "missing rendered rows for {builtin:?}: {:?}",
            idle_rows.keys().collect::<Vec<_>>()
        );
        let parent_label_x = idle_labels["updates"].origin.x;
        let child_label_x = idle_labels["updates.plugins"].origin.x;
        assert!(
            child_label_x > parent_label_x,
            "{builtin:?}: child label x ({child_label_x:?}) must indent past parent label x ({parent_label_x:?})"
        );

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.set_hovered_row(Some("updates.plugins".to_owned()), cx);
            });
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        let (hover_rows, hover_model) = vcx.update(|_, cx| {
            let panel = view.read(cx);
            (panel.rendered_row_bounds(), panel.sidebar_geometry(cx))
        });

        assert_eq!(
            hover_rows, idle_rows,
            "{builtin:?}: hover shifted sidebar row bounds"
        );
        assert_eq!(
            hover_model, idle_model,
            "{builtin:?}: hover shifted model geometry"
        );

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.select_section("updates.plugins", cx);
            });
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        let (selected_rows, selected_model) = vcx.update(|_, cx| {
            let panel = view.read(cx);
            (panel.rendered_row_bounds(), panel.sidebar_geometry(cx))
        });

        assert_eq!(
            selected_rows, idle_rows,
            "{builtin:?}: selection shifted sidebar row bounds"
        );
        assert_eq!(
            selected_model, idle_model,
            "{builtin:?}: selection shifted model geometry"
        );
    }
}

struct FakeExternalAiPage {
    builds: Arc<AtomicUsize>,
    last_state: Arc<std::sync::Mutex<Option<Entity<SettingsPageState>>>>,
}

struct FakeExternalAiView {
    state: Entity<SettingsPageState>,
}

impl Render for FakeExternalAiView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.state.read(cx).tab;
        div().child(format!("external-ai:{tab:?}"))
    }
}

impl SettingsPageRegistration for FakeExternalAiPage {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new("ai"),
            title_ftl: Cow::Borrowed("options-ai"),
            icon: Some(Cow::Borrowed("ai-assistant")),
            order: 1300,
            supports_project_tab: true,
            sections: vec![SettingsSectionMeta {
                id: Cow::Borrowed("ai.privacy"),
                title_ftl: Cow::Borrowed("options-privacy"),
                keywords_ftl: None,
                project: true,
                setting_ids: vec![Cow::Borrowed(ids::AI_EXCLUDE)],
            }],
        }
    }

    fn build(
        &self,
        state: Entity<SettingsPageState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        self.builds.fetch_add(1, Ordering::Relaxed);
        *self.last_state.lock().unwrap() = Some(state.clone());
        cx.new(|_| FakeExternalAiView { state }).into()
    }
}

#[gpui::test]
fn external_pages_lazy_build_links_search_and_reset_page_work(cx: &mut TestAppContext) {
    let builds = Arc::new(AtomicUsize::new(0));
    let last_state = Arc::new(std::sync::Mutex::new(None));

    let _sub = cx.update(|cx| {
        let sub = setup_globals(
            cx,
            SettingsEntity::in_memory(Defaults::default()),
            Some(ThemeType::Dark),
        );
        cx.update_global::<SettingsPageRegistry, _>(|reg, _| {
            reg.register(FakeExternalAiPage {
                builds: Arc::clone(&builds),
                last_state: Arc::clone(&last_state),
            });
        });
        sub
    });

    cx.update(|cx| {
        let routed = cx.update_global::<AppLinkRouter, _>(|router, cx| {
            router.route("hikarisub://settings/ai.exclude?scope=project", cx)
        });
        assert!(routed);
        assert_eq!(
            cx.global::<SettingsLinkTarget>().pending,
            parse_setting_link("hikarisub://settings/ai.exclude?scope=project")
        );
        let cmd_out = CommandRegistry::dispatch_global(
            SETTINGS_COMMAND_ID,
            &serde_json::Value::Null,
            None,
            cx,
        );
        assert!(cmd_out.is_ok());
    });

    assert_eq!(builds.load(Ordering::Relaxed), 0);

    let mut view_slot: Option<Entity<SettingsPanelView>> = None;
    let window = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        assert!(
            cx.global::<PanelRegistrationStore>()
                .descriptor(SETTINGS_PANEL_NAME)
                .is_some()
        );
        let view = cx.new(|cx| SettingsPanelView::new(settings, i18n.clone(), cx));
        let catalog = PanelCatalog::new();
        let entry = cx
            .update_global::<PanelRegistrationStore, _>(|store, cx| {
                store.ensure_in_catalog(&catalog, SETTINGS_PANEL_NAME, &i18n, window, cx)
            })
            .expect("settings panel registered");
        assert_eq!(entry.name(), SETTINGS_PANEL_NAME);
        view_slot = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = view_slot.expect("settings panel");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));

    vcx.update(|_, cx| {
        assert_eq!(builds.load(Ordering::Relaxed), 1);
        let panel = view.read(cx);
        assert_eq!(panel.active_page(), "ai");
        assert_eq!(panel.tab(cx), SettingsTab::Project);
        assert!(panel.has_built_external_page("ai"));

        let shared_state = last_state.lock().unwrap().clone().expect("shared state");
        assert_eq!(shared_state.read(cx).tab, SettingsTab::Project);
        assert_eq!(
            shared_state.read(cx).focus_setting.as_deref(),
            Some(ids::AI_EXCLUDE)
        );
    });

    vcx.update(|_, cx| {
        view.update(cx, |panel, cx| {
            panel.set_tab(SettingsTab::Yours, cx);
            panel.select_page("video", cx);
            panel
                .set_setting(ids::VIDEO_FIT_PANEL_TO_VIDEO, SettingValue::Bool(true), cx)
                .unwrap();
            panel
                .set_setting(ids::NOTICES_TOASTS, SettingValue::Bool(false), cx)
                .unwrap();
        });
        let video_rows = view.read(cx).visible_rows_for_active_page(cx);
        assert!(
            video_rows
                .iter()
                .any(|row| row.id == ids::VIDEO_FIT_PANEL_TO_VIDEO
                    && row.value == SettingValue::Bool(true))
        );

        view.update(cx, |panel, cx| {
            panel.reset_page("video", cx);
        });
        let settings = cx.global::<SettingsHandle>().0.read(cx);
        assert!(!settings.boolean(ids::VIDEO_FIT_PANEL_TO_VIDEO, WindowId(0)));
        assert!(!settings.boolean(ids::NOTICES_TOASTS, WindowId(0)));

        view.update(cx, |panel, cx| {
            panel.set_search_query("@modified", cx);
        });
        let search = view.read(cx).search_result().expect("search result");
        assert!(search.settings.contains(ids::NOTICES_TOASTS));
        assert!(!search.settings.contains(ids::VIDEO_FIT_PANEL_TO_VIDEO));
    });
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

// parity: LanguageTest::programFontAppliesLive
#[gpui::test]
fn program_font_applies_live(cx: &mut TestAppContext) {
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
    let _view = view_slot.expect("panel");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();

    let default_state = vcx.update(|_, cx| {
        let state = cx.global::<FontUpdateState>().clone();
        assert_eq!(state.family.as_ref(), "Tahoma");
        assert_eq!(state.size_px, 10.0);
        assert_eq!(Theme::global(cx).font_family.as_ref(), "Tahoma");
        assert_eq!(Theme::global(cx).font_size, px(10.0));
        state
    });

    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |entity, cx| {
            entity.set(ids::PROGRAM_FONT_SIZE, 14i64, cx).unwrap();
            entity.set(ids::PROGRAM_FONT, "DejaVu Sans", cx).unwrap();
        });
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let state = cx.global::<FontUpdateState>();
        assert!(state.generation > default_state.generation);
        assert_eq!(state.family.as_ref(), "DejaVu Sans");
        assert_eq!(state.size_px, 14.0);
        assert_eq!(Theme::global(cx).font_family.as_ref(), "DejaVu Sans");
        assert_eq!(Theme::global(cx).font_size, px(14.0));

        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |entity, cx| {
            entity.set(ids::PROGRAM_FONT_SIZE, 0i64, cx).unwrap();
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let state = cx.global::<FontUpdateState>();
        assert_eq!(state.size_px, default_state.size_px);
        assert_eq!(state.family.as_ref(), "DejaVu Sans");
        assert_eq!(Theme::global(cx).font_size, px(default_state.size_px));

        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |entity, cx| {
            entity.reset(ids::PROGRAM_FONT, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let state = cx.global::<FontUpdateState>();
        assert_eq!(state.family, default_state.family);
        assert_eq!(state.size_px, default_state.size_px);
        assert_eq!(Theme::global(cx).font_family, default_state.family);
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
