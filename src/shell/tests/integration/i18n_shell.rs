use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AppContext as _, Context, Entity, Render, Window, div, prelude::*, px};
use hikari_dock::DockLabels;
use hikari_i18n::{I18n, Pseudo};
use hikari_shell::keymap_data::HOTKEY_NAMES;
use hikari_shell::{
    DialogHost, DialogSpec, I18nEntity, Keymap, LocaleChanged, MenuBarHost, MenuItem,
    PanelRegistration as _, SheetHost, StatusBarHost, assert_pseudo_localized, default_menu_bar,
    hotkey_ftl_id, hotkey_label, install_shell_globals, is_pseudo_localized, parse_mnemonic,
};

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

struct LocalizedDialogBody {
    i18n: Entity<I18nEntity>,
    keys: &'static [&'static str],
}

impl Render for LocalizedDialogBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let i18n = self.i18n.read(cx);
        let mut col = div().flex().flex_col().gap(px(4.0));
        for &key in self.keys {
            col = col.child(div().child(i18n.get(key).into_owned()));
        }
        col
    }
}

struct FontScaledDialogRoot {
    dialogs: Entity<DialogHost>,
    font_size_px: f32,
}

impl Render for FontScaledDialogRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .text_size(px(self.font_size_px))
            .child(self.dialogs.clone())
    }
}

#[test]
fn dialogs_size_after_a_switch_as_at_start() {
    let measure_dialogs = |pseudo: Pseudo,
                           font_size_px: f32,
                           switch_live: bool|
     -> Vec<(f32, f32)> {
        let measured = Rc::new(RefCell::new(Vec::new()));
        let measured_out = Rc::clone(&measured);
        let res = hikari_test_support::run_headless_no_gpu(move |session| async move {
            let i18n_slot: Rc<RefCell<Option<Entity<I18nEntity>>>> = Rc::new(RefCell::new(None));
            let dialogs_slot: Rc<RefCell<Option<Entity<DialogHost>>>> = Rc::new(RefCell::new(None));
            let root_slot: Rc<RefCell<Option<Entity<FontScaledDialogRoot>>>> =
                Rc::new(RefCell::new(None));
            let i18n_init = Rc::clone(&i18n_slot);
            let dialogs_init = Rc::clone(&dialogs_slot);
            let root_init = Rc::clone(&root_slot);

            let start_pseudo = if switch_live { Pseudo::None } else { pseudo };
            let start_font = if switch_live { 13.0 } else { font_size_px };

            let win = session
                .open_window(hikari_test_support::viewport(800, 600), move |_, cx| {
                    install_shell_globals(cx);
                    let i18n = cx.new(|cx| {
                        let mut e = I18nEntity::bundled();
                        if start_pseudo != Pseudo::None {
                            e.set_pseudo(start_pseudo, cx);
                        }
                        e
                    });
                    let dialogs = cx.new(|_| DialogHost::new(i18n.clone()));
                    let root = cx.new(|_| FontScaledDialogRoot {
                        dialogs: dialogs.clone(),
                        font_size_px: start_font,
                    });
                    *i18n_init.borrow_mut() = Some(i18n);
                    *dialogs_init.borrow_mut() = Some(dialogs);
                    *root_init.borrow_mut() = Some(root.clone());
                    root
                })
                .await?;

            let i18n = i18n_slot.borrow().clone().expect("i18n");
            let dialogs = dialogs_slot.borrow().clone().expect("dialogs");
            let root = root_slot.borrow().clone().expect("root");

            if switch_live {
                session.draw_window(win)?;
                session.update(|cx| {
                    if pseudo != Pseudo::None {
                        i18n.update(cx, |e, cx| e.set_pseudo(pseudo, cx));
                    }
                    if (font_size_px - start_font).abs() > f32::EPSILON {
                        root.update(cx, |r, cx| {
                            r.font_size_px = font_size_px;
                            cx.notify();
                        });
                    }
                });
            }

            let specs: [(&str, &str, &'static [&'static str]); 2] = [
                (
                    "about",
                    "main-window-about-hikarisub",
                    &[
                        "options-the-audio-panel-s-shortcuts",
                        "options-screen-size-draws-subtitles-at",
                    ],
                ),
                (
                    "credits",
                    "script-properties-credits",
                    &[
                        "options-hikarisub-makes-each-request-over",
                        "options-script-dialogs-open-with-the",
                    ],
                ),
            ];

            let mut out = Vec::new();
            for (id, title_ftl, body_keys) in specs {
                session.update(|cx| {
                    let body = cx.new(|_| LocalizedDialogBody {
                        i18n: i18n.clone(),
                        keys: body_keys,
                    });
                    dialogs.update(cx, |host, cx| {
                        let mut spec = DialogSpec::confirm(id, title_ftl, "");
                        spec.message = None;
                        spec.body = Some(body.into());
                        host.open(spec, cx);
                    });
                });
                session.draw_window(win)?;
                session.update(|cx| {
                    let bounds = dialogs
                        .read(cx)
                        .last_card_bounds()
                        .expect("dialog card bounds recorded");
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    out.push((w.round(), h.round()));
                    dialogs.update(cx, |host, cx| {
                        host.dismiss_escape(cx);
                    });
                });
            }
            *measured_out.borrow_mut() = out;
            Ok(())
        });
        assert!(res.is_ok(), "{res:?}");
        measured.borrow().clone()
    };

    let english = measure_dialogs(Pseudo::None, 13.0, false);
    let switched_pseudo = measure_dialogs(Pseudo::Accents, 13.0, true);
    let cold_pseudo = measure_dialogs(Pseudo::Accents, 13.0, false);
    assert_eq!(switched_pseudo, cold_pseudo);
    assert_ne!(switched_pseudo, english);
    for (p, e) in switched_pseudo.iter().zip(&english) {
        assert!(p.1 > e.1, "pseudo height {p:?} should exceed English {e:?}");
    }

    let switched_large = measure_dialogs(Pseudo::None, 18.0, true);
    let cold_large = measure_dialogs(Pseudo::None, 18.0, false);
    assert_eq!(switched_large, cold_large);
    assert_ne!(switched_large, english);
    for (l, e) in switched_large.iter().zip(&english) {
        assert!(
            l.1 > e.1,
            "large-font height {l:?} should exceed base {e:?}"
        );
    }
}

#[test]
fn semantic_contexts_show_the_catalog_on_surfaces() {
    let en = I18n::bundled();
    let mut pl = I18n::bundled();
    assert!(pl.set_language("pl"));
    assert_eq!(pl.language(), "pl");

    assert_eq!(pl.get("documents-untitled").as_ref(), "Bez nazwy");
    assert_eq!(pl.get("main-window-file").as_ref(), "&Plik");

    let context_samples: [(&str, &str); 9] = [
        ("MainWindow", "main-window-start-time"),
        ("Audio", "audio-play"),
        ("Video", "video-aspect-ratio-ba72cf54"),
        ("Editor", "editor-text-position"),
        ("Grid", "grid-grid"),
        ("TimeShift", "time-shift-shift-by"),
        ("Options", "options-interface-theme"),
        ("Styles", "styles-style-manager"),
        ("Documents", "documents-untitled"),
    ];
    for (context, key) in context_samples {
        let english = en.get(key);
        let polish = pl.get(key);
        assert_ne!(
            english.as_ref(),
            key,
            "missing English key {key} for context {context}"
        );
        assert_ne!(
            polish.as_ref(),
            key,
            "missing Polish key {key} for context {context}"
        );
        assert_ne!(
            polish.as_ref(),
            english.as_ref(),
            "Polish translation for {context} ({key}) fell back to English {english:?}"
        );
    }

    assert_eq!(pl.gettext("Search bar").as_ref(), "Pasek szukania");
    assert_eq!(
        pl.gettext("no such legacy key").as_ref(),
        "no such legacy key"
    );
}

#[test]
fn pseudolocalized_window_leaves_no_source_text() {
    let result = hikari_test_support::run_headless_no_gpu(|session| async move {
        let i18n_slot: Rc<RefCell<Option<Entity<I18nEntity>>>> = Rc::new(RefCell::new(None));
        let menu_slot: Rc<RefCell<Option<Entity<MenuBarHost>>>> = Rc::new(RefCell::new(None));
        let status_slot: Rc<RefCell<Option<Entity<StatusBarHost>>>> = Rc::new(RefCell::new(None));
        let i18n_init = Rc::clone(&i18n_slot);
        let menu_init = Rc::clone(&menu_slot);
        let status_init = Rc::clone(&status_slot);

        let win = session
            .open_window(hikari_test_support::viewport(800, 320), move |_, cx| {
                install_shell_globals(cx);
                let i18n = cx.new(|_| I18nEntity::bundled());
                let menu_bar = cx.new(|_| {
                    MenuBarHost::new(default_menu_bar(), i18n.clone(), Keymap::with_defaults())
                });
                let status_bar = cx.new(|cx| {
                    let mut host = StatusBarHost::new(i18n.clone());
                    host.set_selection_counts(2, 1, cx);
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

        session.draw_window(win)?;
        session.update(|cx| {
            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::Accents, cx));
        });
        session.draw_window(win)?;

        session.update(|cx| {
            let mut shown: Vec<(String, String)> = Vec::new();
            for (idx, lbl) in menu_bar.read(cx).cached_top_labels().iter().enumerate() {
                shown.push((format!("window.menu.top.{idx}"), lbl.to_string()));
            }
            shown.push((
                "window.status.stop".to_owned(),
                status_bar.read(cx).cached_stop_label().to_string(),
            ));
            shown.push((
                "window.status.selection".to_owned(),
                status_bar.read(cx).selection_status_text().to_owned(),
            ));

            let runtime = i18n.read(cx).runtime();
            let dock = DockLabels::from_i18n(runtime);
            shown.push((
                "window.dock.dock_back".to_owned(),
                dock.dock_back.to_string(),
            ));
            shown.push((
                "window.dock.float_panel".to_owned(),
                dock.float_panel.to_string(),
            ));
            shown.push((
                "window.dock.floating_window_prefix".to_owned(),
                dock.floating_window_prefix.to_string(),
            ));
            shown.push((
                "window.dock.empty_sidebar".to_owned(),
                dock.empty_sidebar.to_string(),
            ));
            shown.push((
                "window.dock.more_options".to_owned(),
                dock.more_options.to_string(),
            ));
            shown.push((
                "window.dock.left_sidebar".to_owned(),
                dock.left_sidebar.to_string(),
            ));
            shown.push((
                "window.dock.right_sidebar".to_owned(),
                dock.right_sidebar.to_string(),
            ));

            let menu_model = default_menu_bar();
            for menu in &menu_model.menus {
                let raw = runtime.get(menu.label_ftl.as_ref());
                shown.push((
                    format!("window.menu.{}", menu.id),
                    parse_mnemonic(&raw).text.into_owned(),
                ));
                collect_menu_items(&menu.items, runtime, &mut shown);
            }
            for &(id, _) in HOTKEY_NAMES {
                let label = hotkey_label(id, runtime).expect("hotkey label");
                shown.push((format!("window.hotkey.{id}"), label.into_owned()));
            }
            assert!(
                shown.len() > 500,
                "expected >500 shown strings, got {}",
                shown.len()
            );
            assert_pseudo_localized(
                shown.iter().map(|(s, t)| (s.as_str(), t.as_str())),
                &["OK", "Default", "HikariSub"],
            );
        });

        Ok(())
    });

    assert!(result.is_ok(), "{result:?}");
}

struct TitledStub {
    focus: gpui::FocusHandle,
}

impl gpui::EventEmitter<hikari_dock::PanelEvent> for TitledStub {}

impl gpui::Focusable for TitledStub {
    fn focus_handle(&self, _cx: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

impl hikari_dock::BasePanel for TitledStub {
    fn panel_name(&self) -> &'static str {
        "grid"
    }
}

impl hikari_dock::Panel for TitledStub {}

impl Render for TitledStub {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct GridLikeRegistration;

impl hikari_shell::PanelRegistration for GridLikeRegistration {
    fn descriptor(&self) -> hikari_shell::PanelDescriptor {
        hikari_shell::PanelDescriptor::core_panel("grid", "grid-grid")
    }

    fn build_entry(
        &self,
        _i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        _cx: &mut gpui::App,
    ) -> hikari_shell::DockPanelEntry {
        unreachable!("the test inserts the entry itself")
    }
}

#[test]
fn docked_panel_titles_follow_a_live_language_switch() {
    let ran = Arc::new(AtomicBool::new(false));
    let ran_inner = Arc::clone(&ran);

    gpui_platform::headless().run(move |cx| {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let catalog = hikari_shell::PanelCatalog::new();
        let mut store = hikari_shell::PanelRegistrationStore::new();
        store.register(GridLikeRegistration);
        store.bind_to_dock_registry(&catalog, i18n.clone(), cx);

        let meta = GridLikeRegistration
            .descriptor()
            .to_dock_meta(i18n.read(cx).runtime());
        let focus = cx.focus_handle();
        let panel = cx.new(|_| TitledStub { focus });
        catalog.insert(hikari_shell::DockPanelEntry::new(meta, panel));
        assert_eq!(catalog.get("grid").expect("grid").title().as_ref(), "Grid");

        i18n.update(cx, |i, cx| i.set_language("pl", cx));
        assert_eq!(
            catalog.get("grid").expect("grid").title().as_ref(),
            "Lista napisów"
        );

        i18n.update(cx, |i, cx| i.set_language("", cx));
        assert_eq!(catalog.get("grid").expect("grid").title().as_ref(), "Grid");

        ran_inner.store(true, Ordering::Relaxed);
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    assert!(ran.load(Ordering::Relaxed));
}

#[test]
fn program_language_applies_at_first_start_and_switches_live() {
    let ran = Arc::new(AtomicBool::new(false));
    let ran_inner = Arc::clone(&ran);
    let folder =
        std::env::temp_dir().join(format!("hikari-i18n-first-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("profile folder");
    let profile = folder.clone();

    gpui_platform::headless().run(move |cx| {
        let settings = cx.new(|_| {
            hikari_shell::SettingsEntity::open_folder(
                &profile,
                hikari_settings::Defaults::default(),
            )
        });
        let i18n = cx.new(|_| I18nEntity::bundled());
        let missing: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let missing_sub = Rc::clone(&missing);
        let _sub = cx.subscribe(&i18n, move |_, ev: &hikari_shell::LanguageNotFound, _| {
            missing_sub.borrow_mut().push(ev.tag.clone());
        });
        let window = hikari_settings::WindowId(0);
        let system = vec!["pl-PL".to_owned(), "en-US".to_owned()];
        i18n.update(cx, |e, cx| {
            e.bind_settings_with_system_languages(&settings, window, &system, cx)
        });
        assert_eq!(i18n.read(cx).locale(), "pl");
        assert_eq!(
            settings.read(cx).text("editor.dictionaryLanguage", window),
            "pl"
        );

        settings.update(cx, |s, cx| {
            s.set("program.language", "ta", cx).expect("set")
        });
        assert_eq!(i18n.read(cx).locale(), "ta");
        assert_eq!(i18n.read(cx).get("grid-grid"), "கட்டம்");

        settings.update(cx, |s, cx| {
            s.set("program.language", "xx-YY", cx).expect("set")
        });
        assert_eq!(i18n.read(cx).locale(), "en");
        assert_eq!(missing.borrow().as_slice(), ["xx-YY".to_owned()]);

        ran_inner.store(true, Ordering::Relaxed);
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    let _ = std::fs::remove_dir_all(&folder);
    assert!(ran.load(Ordering::Relaxed));
}
