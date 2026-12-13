use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::AppContext as _;
use hikari_dock::DockLabels;
use hikari_i18n::{I18n, Pseudo};
use hikari_shell::keymap_data::HOTKEY_NAMES;
use hikari_shell::{
    I18nEntity, LocaleChanged, MenuItem, assert_pseudo_localized, default_menu_bar, hotkey_ftl_id,
    hotkey_label, is_pseudo_localized, parse_mnemonic,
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
