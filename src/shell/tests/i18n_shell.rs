use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::AppContext as _;
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{I18nEntity, LocaleChanged, SettingsEntity};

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
        cx.quit();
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
        cx.quit();
    });

    assert!(ran.load(Ordering::Relaxed));
}
