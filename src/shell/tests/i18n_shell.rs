use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AppContext as _, Context, Entity, Render, Window, div, prelude::*, px};
use hikari_dock::{DockLabels, SideBarEdge, SideBarFrameState};
use hikari_i18n::{FluentArgs, FluentValue, I18n, Pseudo};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::keymap_data::HOTKEY_NAMES;
use hikari_shell::{
    I18nEntity, Keymap, LayoutDirection, LocaleChanged, MenuBarHost, MenuBarModel, MenuItem,
    SettingsEntity, SheetHost, SheetSide, SheetSpec, StatusBarHost, TopMenu, active_theme,
    assert_pseudo_localized, default_menu_bar, hotkey_ftl_id, hotkey_label, install_shell_globals,
    is_pseudo_localized, parse_mnemonic,
};
use hikari_theme::ThemeMetrics;

#[test]
fn i18n_entity_set_language_emits_only_on_actual_locale_change() {
    let ran = Arc::new(AtomicBool::new(false));
    let ran_inner = Arc::clone(&ran);

    gpui_platform::headless().run(move |cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let events: Rc<RefCell<Vec<LocaleChanged>>> = Rc::new(RefCell::new(Vec::new()));
        let events_sub = Rc::clone(&events);
        let _sub = cx.subscribe(&i18n, move |_, ev: &LocaleChanged, _| {
            events_sub.borrow_mut().push(ev.clone());
        });

        assert_eq!(i18n.read(cx).generation(), 1);
        assert_eq!(i18n.read(cx).locale(), "en");

        let switched = i18n.update(cx, |i, cx| i.set_language("pl", cx));
        assert!(switched);
        assert_eq!(i18n.read(cx).language(), "pl");
        assert_eq!(i18n.read(cx).generation(), 2);
        assert_eq!(events.borrow().len(), 1);
        assert_eq!(events.borrow()[0].locale, "pl");

        let repeated = i18n.update(cx, |i, cx| i.set_language("pl", cx));
        assert!(!repeated);
        assert_eq!(i18n.read(cx).generation(), 2);
        assert_eq!(events.borrow().len(), 1);

        let fallback = i18n.update(cx, |i, cx| i.set_language("de", cx));
        assert!(fallback);
        assert_eq!(i18n.read(cx).language(), "");
        assert_eq!(i18n.read(cx).locale(), "en");
        assert_eq!(i18n.read(cx).generation(), 3);
        assert_eq!(events.borrow().len(), 2);
        assert_eq!(events.borrow()[1].language, "");
        assert_eq!(events.borrow()[1].locale, "en");

        let repeated_fallback = i18n.update(cx, |i, cx| i.set_language("de", cx));
        assert!(!repeated_fallback);
        assert_eq!(i18n.read(cx).generation(), 3);
        assert_eq!(events.borrow().len(), 2);

        ran_inner.store(true, Ordering::Relaxed);
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(ran.load(Ordering::Relaxed));
}

#[test]
fn i18n_entity_sync_from_settings_resets_to_english_when_empty() {
    let ran = Arc::new(AtomicBool::new(false));
    let ran_inner = Arc::clone(&ran);

    gpui_platform::headless().run(move |cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let events: Rc<RefCell<Vec<LocaleChanged>>> = Rc::new(RefCell::new(Vec::new()));
        let events_sub = Rc::clone(&events);
        let _sub = cx.subscribe(&i18n, move |_, ev: &LocaleChanged, _| {
            events_sub.borrow_mut().push(ev.clone());
        });

        settings.update(cx, |s, cx| {
            s.open_window(WindowId(1), None, false, cx);
            s.set(ids::PROGRAM_LANGUAGE, "pl", cx)
                .expect("set program.language");
        });
        assert!(i18n.update(cx, |i, cx| i.sync_from_settings(&settings, WindowId(1), cx)));
        assert_eq!(i18n.read(cx).language(), "pl");
        assert_eq!(i18n.read(cx).generation(), 2);
        assert_eq!(events.borrow().len(), 1);

        settings.update(cx, |s, cx| {
            s.reset(ids::PROGRAM_LANGUAGE, cx);
        });
        assert!(i18n.update(cx, |i, cx| i.sync_from_settings(&settings, WindowId(1), cx)));
        assert_eq!(i18n.read(cx).language(), "");
        assert_eq!(i18n.read(cx).locale(), "en");
        assert_eq!(i18n.read(cx).generation(), 3);
        assert_eq!(events.borrow().len(), 2);
        assert_eq!(events.borrow()[1].locale, "en");

        assert!(!i18n.update(cx, |i, cx| i.sync_from_settings(&settings, WindowId(1), cx)));
        assert_eq!(i18n.read(cx).generation(), 3);
        assert_eq!(events.borrow().len(), 2);

        ran_inner.store(true, Ordering::Relaxed);
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(ran.load(Ordering::Relaxed));
}

// parity: LanguageTest::settingsSwitchesTheLanguageLive
// parity: LanguageTest::coldStartReadsTheStoredLanguage
#[test]
fn settings_switches_language_live_and_reads_stored_language_on_cold_start() {
    let ran = Arc::new(AtomicBool::new(false));
    let ran_inner = Arc::clone(&ran);

    gpui_platform::headless().run(move |cx| {
        let cold_settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cold_settings.update(cx, |s, cx| {
            s.set(ids::PROGRAM_LANGUAGE, "pl_PL", cx)
                .expect("store pl_PL");
        });
        let cold_i18n = cx.new(|cx| {
            let mut entity = I18nEntity::bundled();
            entity.bind_settings(&cold_settings, WindowId(0), cx);
            entity
        });
        assert_eq!(cold_i18n.read(cx).language(), "pl");
        assert_eq!(cold_i18n.read(cx).get("main-window-file"), "&Plik");
        assert_eq!(
            cold_settings
                .read(cx)
                .text(ids::PROGRAM_LANGUAGE, WindowId(0)),
            "pl_PL"
        );

        let fallback_settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        fallback_settings.update(cx, |s, cx| {
            s.set(ids::PROGRAM_LANGUAGE, "de", cx).expect("store de");
        });
        let fallback_i18n = cx.new(|cx| {
            let mut entity = I18nEntity::bundled();
            entity.bind_settings(&fallback_settings, WindowId(0), cx);
            entity
        });
        assert_eq!(fallback_i18n.read(cx).language(), "");
        assert_eq!(fallback_i18n.read(cx).locale(), "en");
        assert_eq!(fallback_i18n.read(cx).get("main-window-file"), "&File");

        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|cx| {
            let mut entity = I18nEntity::bundled();
            entity.bind_settings(&settings, WindowId(0), cx);
            entity
        });
        let events: Rc<RefCell<Vec<LocaleChanged>>> = Rc::new(RefCell::new(Vec::new()));
        let events_sub = Rc::clone(&events);
        let _sub = cx.subscribe(&i18n, move |_, ev: &LocaleChanged, _| {
            events_sub.borrow_mut().push(ev.clone());
        });

        assert_eq!(i18n.read(cx).get("main-window-file"), "&File");

        settings.update(cx, |s, cx| {
            s.set(ids::PROGRAM_LANGUAGE, "pl", cx).expect("set pl");
        });
        assert_eq!(i18n.read(cx).language(), "pl");
        assert_eq!(i18n.read(cx).get("main-window-file"), "&Plik");
        assert_eq!(events.borrow().len(), 1);

        settings.update(cx, |s, cx| {
            s.set(ids::PROGRAM_LANGUAGE, "en", cx).expect("set en");
        });
        assert_eq!(i18n.read(cx).language(), "");
        assert_eq!(i18n.read(cx).get("main-window-file"), "&File");
        assert_eq!(events.borrow().len(), 2);

        settings.update(cx, |s, cx| {
            s.set(ids::PROGRAM_LANGUAGE, "ko_KR", cx)
                .expect("set ko_KR");
        });
        assert_eq!(i18n.read(cx).language(), "ko-KR");
        assert_eq!(events.borrow().len(), 3);

        settings.update(cx, |s, cx| {
            s.reset_all(cx);
        });
        assert_eq!(i18n.read(cx).language(), "");
        assert_eq!(i18n.read(cx).get("main-window-file"), "&File");
        assert_eq!(events.borrow().len(), 4);

        ran_inner.store(true, Ordering::Relaxed);
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(ran.load(Ordering::Relaxed));
}

struct ShellI18nRoot {
    menu_bar: Entity<MenuBarHost>,
    status_bar: Entity<StatusBarHost>,
    sheets: Entity<SheetHost>,
}

impl Render for ShellI18nRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .child(self.menu_bar.clone())
            .child(self.status_bar.clone())
            .child(self.sheets.clone())
    }
}

struct BlankSheetBody;

impl Render for BlankSheetBody {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

// parity: LanguageTest::cachedStringsFollowASwitch
#[test]
fn cached_shell_and_dock_strings_follow_live_language_switch() {
    let result = hikari_test_support::run_headless_no_gpu(|session| async move {
        let i18n_slot: Rc<RefCell<Option<Entity<I18nEntity>>>> = Rc::new(RefCell::new(None));
        let menu_slot: Rc<RefCell<Option<Entity<MenuBarHost>>>> = Rc::new(RefCell::new(None));
        let status_slot: Rc<RefCell<Option<Entity<StatusBarHost>>>> = Rc::new(RefCell::new(None));
        let i18n_init = Rc::clone(&i18n_slot);
        let menu_init = Rc::clone(&menu_slot);
        let status_init = Rc::clone(&status_slot);

        let win = session
            .open_window(hikari_test_support::viewport(600, 240), move |_, cx| {
                install_shell_globals(cx);
                let i18n = cx.new(|_| I18nEntity::bundled());
                let menu_bar = cx.new(|_| {
                    MenuBarHost::new(default_menu_bar(), i18n.clone(), Keymap::with_defaults())
                });
                let status_bar = cx.new(|cx| {
                    let mut host = StatusBarHost::new(i18n.clone());
                    host.start_progress("loading", Some(0.5), Some(Arc::new(|| {})), cx);
                    host
                });
                let sheets = cx.new(|_| SheetHost::new(i18n.clone()));
                *i18n_init.borrow_mut() = Some(i18n);
                *menu_init.borrow_mut() = Some(menu_bar.clone());
                *status_init.borrow_mut() = Some(status_bar.clone());
                cx.new(|_| ShellI18nRoot {
                    menu_bar,
                    status_bar,
                    sheets,
                })
            })
            .await?;

        let i18n = i18n_slot.borrow().clone().expect("i18n");
        let menu_bar = menu_slot.borrow().clone().expect("menu_bar");
        let status_bar = status_slot.borrow().clone().expect("status_bar");

        session.update(|cx| {
            assert_eq!(menu_bar.read(cx).cached_top_labels()[0].as_ref(), "File");
            assert_eq!(status_bar.read(cx).cached_stop_label().as_ref(), "Stop");
            let dock_en = DockLabels::from_i18n(i18n.read(cx).runtime());
            assert_eq!(dock_en.dock_back.as_ref(), "Dock");
            assert_eq!(dock_en.float_panel.as_ref(), "Float");
            assert_eq!(dock_en.empty_sidebar.as_ref(), "Drag a panel here");

            assert!(i18n.update(cx, |i, cx| i.set_language("pl", cx)));
        });
        session.draw_window(win)?;

        session.update(|cx| {
            let expected_stop = i18n.read(cx).get("status-bar-stop").into_owned();
            assert_eq!(menu_bar.read(cx).cached_top_labels()[0].as_ref(), "Plik");
            assert_eq!(
                status_bar.read(cx).cached_stop_label().as_ref(),
                expected_stop
            );
            let dock_pl = DockLabels::from_i18n(i18n.read(cx).runtime());
            assert_eq!(
                dock_pl.dock_back.as_ref(),
                i18n.read(cx).get("workspace-dock").as_ref()
            );
            assert_eq!(
                dock_pl.empty_sidebar.as_ref(),
                i18n.read(cx).get("workspace-drag-a-panel-here").as_ref()
            );

            assert!(i18n.update(cx, |i, cx| i.set_language("en", cx)));
        });
        session.draw_window(win)?;

        session.update(|cx| {
            assert_eq!(menu_bar.read(cx).cached_top_labels()[0].as_ref(), "File");
            assert_eq!(status_bar.read(cx).cached_stop_label().as_ref(), "Stop");
        });

        Ok(())
    });

    assert!(result.is_ok(), "{result:?}");
}

// parity: LanguageTest::rightToLeftMirrorsTheShell
#[test]
fn right_to_left_mirrors_shell_hosts_and_dock_layout() {
    assert_eq!(LayoutDirection::Ltr.chevron_forward(), "›");
    assert_eq!(LayoutDirection::Rtl.chevron_forward(), "‹");
    assert_eq!(LayoutDirection::Ltr.chevron_back(), "‹");
    assert_eq!(LayoutDirection::Rtl.chevron_back(), "›");
    assert_eq!(
        LayoutDirection::Rtl.flip_sheet_side(SheetSide::Right),
        SheetSide::Left
    );
    assert_eq!(
        LayoutDirection::Rtl.flip_sheet_side(SheetSide::Left),
        SheetSide::Right
    );
    assert_eq!(
        LayoutDirection::Rtl.flip_sheet_side(SheetSide::Bottom),
        SheetSide::Bottom
    );

    let mut sidebars = SideBarFrameState::with_defaults(&["ai"], &["tools"], 2400.0);
    assert_eq!(sidebars.visual_left_edge(), SideBarEdge::Left);
    assert_eq!(sidebars.visual_right_edge(), SideBarEdge::Right);
    sidebars.rtl = true;
    assert_eq!(sidebars.visual_left_edge(), SideBarEdge::Right);
    assert_eq!(sidebars.visual_right_edge(), SideBarEdge::Left);

    let result = hikari_test_support::run_headless(|session| async move {
        let i18n_slot: Rc<RefCell<Option<Entity<I18nEntity>>>> = Rc::new(RefCell::new(None));
        let sheets_slot: Rc<RefCell<Option<Entity<SheetHost>>>> = Rc::new(RefCell::new(None));
        let i18n_init = Rc::clone(&i18n_slot);
        let sheets_init = Rc::clone(&sheets_slot);

        let win = session
            .open_window(hikari_test_support::viewport(600, 240), move |_, cx| {
                install_shell_globals(cx);
                let i18n = cx.new(|_| I18nEntity::bundled());
                let single_menu = MenuBarModel {
                    menus: vec![TopMenu {
                        id: Cow::Borrowed("file"),
                        label_ftl: Cow::Borrowed("main-window-file"),
                        items: Vec::new(),
                    }],
                };
                let menu_bar = cx.new(|cx| {
                    let mut host =
                        MenuBarHost::new(single_menu, i18n.clone(), Keymap::with_defaults());
                    host.open_menu(0, cx);
                    host
                });
                let status_bar = cx.new(|_| StatusBarHost::new(i18n.clone()));
                let sheets = cx.new(|_| SheetHost::new(i18n.clone()));
                *i18n_init.borrow_mut() = Some(i18n);
                *sheets_init.borrow_mut() = Some(sheets.clone());
                cx.new(|_| ShellI18nRoot {
                    menu_bar,
                    status_bar,
                    sheets,
                })
            })
            .await?;

        let i18n = i18n_slot.borrow().clone().expect("i18n");
        let sheets = sheets_slot.borrow().clone().expect("sheets");

        let raised_rgba = session.update(|cx| {
            let r = active_theme(cx).roles.raised();
            [r.r(), r.g(), r.b(), r.a()]
        });

        let bar_y = (ThemeMetrics::HEADER_HEIGHT / 2.0) as u32;
        let has_highlight_in = |frame: &hikari_test_support::OffscreenFrame,
                                mut xs: std::ops::Range<u32>| {
            let bg = frame.pixel(300, bar_y);
            xs.any(|x| frame.pixel(x, bar_y) != bg)
        };

        let ltr_frame = session.capture_frame(win)?;
        assert!(has_highlight_in(&ltr_frame, 4..180));
        assert!(!has_highlight_in(&ltr_frame, 420..596));

        session.update(|cx| {
            i18n.update(cx, |i, cx| i.set_pseudo(Pseudo::RightToLeft, cx));
            assert!(i18n.read(cx).right_to_left());
            assert_eq!(i18n.read(cx).direction(), LayoutDirection::Rtl);
        });
        let rtl_frame = session.capture_frame(win)?;
        assert!(!has_highlight_in(&rtl_frame, 4..180));
        assert!(has_highlight_in(&rtl_frame, 420..596));

        session.update(|cx| {
            let body = cx.new(|_| BlankSheetBody).into();
            sheets.update(cx, |s, cx| {
                s.open(
                    SheetSpec {
                        id: "rtl-sheet".to_owned(),
                        title_ftl: Cow::Borrowed("main-window-settings"),
                        side: SheetSide::Right,
                        extent: px(180.0),
                        body,
                    },
                    cx,
                );
            });
        });
        let rtl_sheet_frame = session.capture_frame(win)?;
        hikari_test_support::assert_pixel_near(rtl_sheet_frame.pixel(50, 120), raised_rgba, 2);
        assert_ne!(rtl_sheet_frame.pixel(550, 120), raised_rgba);

        session.update(|cx| {
            i18n.update(cx, |i, cx| i.set_pseudo(Pseudo::None, cx));
            assert!(!i18n.read(cx).right_to_left());
            assert_eq!(i18n.read(cx).direction(), LayoutDirection::Ltr);
        });
        let ltr_sheet_frame = session.capture_frame(win)?;
        hikari_test_support::assert_pixel_near(ltr_sheet_frame.pixel(550, 120), raised_rgba, 2);
        assert_ne!(ltr_sheet_frame.pixel(50, 120), raised_rgba);

        session.update(|cx| {
            sheets.update(cx, |s, cx| {
                s.close(cx);
            });
        });
        let restored_frame = session.capture_frame(win)?;
        assert!(has_highlight_in(&restored_frame, 4..180));
        assert!(!has_highlight_in(&restored_frame, 420..596));

        Ok(())
    });

    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn pseudolocalized_shell_chrome_and_hotkeys_leave_no_source_text() {
    assert!(!is_pseudo_localized("File"));
    assert!(!is_pseudo_localized("Drag a panel here"));
    assert!(is_pseudo_localized("[Fîļé~~]"));
    assert!(is_pseudo_localized("✓ [Fîļé~~]"));
    assert!(is_pseudo_localized(
        "\u{200F}\u{202E}[Fîļé~~]\u{202C}\u{200F}"
    ));
    assert!(is_pseudo_localized("—"));

    let mut i18n = I18n::bundled();
    i18n.set_pseudo(Pseudo::Accents);

    let mut shown: Vec<(String, String)> = Vec::new();
    let menu = default_menu_bar();
    for top in &menu.menus {
        let raw = i18n.get(top.label_ftl.as_ref());
        shown.push((
            format!("menu.top.{}", top.id),
            parse_mnemonic(&raw).text.into_owned(),
        ));
        collect_menu_items(&top.items, &i18n, &mut shown);
    }
    shown.push((
        "status_bar.stop".to_owned(),
        i18n.get("status-bar-stop").into_owned(),
    ));
    shown.push((
        "overlay.close".to_owned(),
        i18n.get("main-window-close").into_owned(),
    ));

    let dock_labels = DockLabels::from_i18n(&i18n);
    shown.push((
        "dock.dock_back".to_owned(),
        dock_labels.dock_back.to_string(),
    ));
    shown.push((
        "dock.float_panel".to_owned(),
        dock_labels.float_panel.to_string(),
    ));
    shown.push((
        "dock.empty_sidebar".to_owned(),
        dock_labels.empty_sidebar.to_string(),
    ));
    shown.push((
        "dock.floating_window_prefix".to_owned(),
        dock_labels.floating_window_prefix.to_string(),
    ));
    shown.push((
        "dock.more_options".to_owned(),
        dock_labels.more_options.to_string(),
    ));
    shown.push((
        "dock.left_sidebar".to_owned(),
        dock_labels.left_sidebar.to_string(),
    ));
    shown.push((
        "dock.right_sidebar".to_owned(),
        dock_labels.right_sidebar.to_string(),
    ));

    for &(id, _) in HOTKEY_NAMES {
        let label = hotkey_label(id, &i18n)
            .unwrap_or_else(|| panic!("missing Fluent hotkey label for {id}"));
        shown.push((format!("hotkey.{id}"), label.into_owned()));
    }

    assert_pseudo_localized(
        shown.iter().map(|(s, t)| (s.as_str(), t.as_str())),
        &["HikariSub"],
    );
}

fn collect_menu_items(items: &[MenuItem], i18n: &I18n, out: &mut Vec<(String, String)>) {
    for item in items {
        match item {
            MenuItem::Separator => {}
            MenuItem::Command {
                command_id,
                label_ftl,
            } => {
                let raw = i18n.get(label_ftl.as_ref());
                out.push((
                    format!("menu.cmd.{command_id}"),
                    parse_mnemonic(&raw).text.into_owned(),
                ));
            }
            MenuItem::LabelOnly { label_ftl } => {
                let raw = i18n.get(label_ftl.as_ref());
                out.push((
                    format!("menu.label.{label_ftl}"),
                    parse_mnemonic(&raw).text.into_owned(),
                ));
            }
            MenuItem::Submenu {
                label_ftl, items, ..
            } => {
                let raw = i18n.get(label_ftl.as_ref());
                out.push((
                    format!("menu.sub.{label_ftl}"),
                    parse_mnemonic(&raw).text.into_owned(),
                ));
                collect_menu_items(items, i18n, out);
            }
        }
    }
}

#[test]
fn hotkey_ftl_ids_match_every_hotkey_name_in_english() {
    let i18n = I18n::bundled();
    for &(id, english_name) in HOTKEY_NAMES {
        let ftl_id = hotkey_ftl_id(id).unwrap_or_else(|| panic!("missing hotkey FTL ID for {id}"));
        let label = hotkey_label(id, &i18n).expect("label resolves");
        assert_eq!(
            label.as_ref(),
            english_name,
            "hotkey {id} ({ftl_id}) drifted from HOTKEY_NAMES"
        );
    }
}

// parity: LanguageTest::hiddenSelectionStatusFollowsASwitch
#[test]
fn hidden_selection_status_follows_a_switch() {
    let result = hikari_test_support::run_headless_no_gpu(|session| async move {
        let i18n_slot: Rc<RefCell<Option<Entity<I18nEntity>>>> = Rc::new(RefCell::new(None));
        let status_slot: Rc<RefCell<Option<Entity<StatusBarHost>>>> = Rc::new(RefCell::new(None));
        let i18n_init = Rc::clone(&i18n_slot);
        let status_init = Rc::clone(&status_slot);

        let win = session
            .open_window(hikari_test_support::viewport(600, 120), move |_, cx| {
                install_shell_globals(cx);
                let i18n = cx.new(|_| I18nEntity::bundled());
                let status_bar = cx.new(|cx| {
                    let mut host = StatusBarHost::new(i18n.clone());
                    host.set_selection_counts(2, 1, cx);
                    host
                });
                *i18n_init.borrow_mut() = Some(i18n);
                *status_init.borrow_mut() = Some(status_bar.clone());
                status_bar
            })
            .await?;

        let i18n = i18n_slot.borrow().clone().expect("i18n");
        let status_bar = status_slot.borrow().clone().expect("status_bar");

        let english = session.update(|cx| {
            let text = status_bar.read(cx).selection_status_text().to_owned();
            assert!(
                text.ends_with(" (1 hidden)"),
                "expected English hidden suffix, got: {text}"
            );
            text
        });

        session.update(|cx| {
            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::Accents, cx));
        });
        session.draw_window(win)?;

        session.update(|cx| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(1i64));
            let expected_suffix = i18n.read(cx).format("status-bar-hidden", &args);
            assert_ne!(expected_suffix, "(1 hidden)");
            assert!(is_pseudo_localized(&expected_suffix));

            let pseudo_text = status_bar.read(cx).selection_status_text().to_owned();
            assert!(
                pseudo_text.ends_with(&expected_suffix),
                "expected pseudo hidden suffix {expected_suffix:?} in {pseudo_text:?}"
            );
            assert!(is_pseudo_localized(&pseudo_text));

            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::None, cx));
        });
        session.draw_window(win)?;

        session.update(|cx| {
            assert_eq!(status_bar.read(cx).selection_status_text(), english);
        });

        Ok(())
    });

    assert!(result.is_ok(), "{result:?}");
}
