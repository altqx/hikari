use hikari_settings::{
    Defaults, Hub, MemoryStorage, SetError, SettingValue, SettingsStorage, WindowId, find_setting,
};
use std::cell::RefCell;
use std::rc::Rc;

const A: WindowId = WindowId(1);
const B: WindowId = WindowId(2);

const DICTIONARY: &str = "editor.dictionaryLanguage";
const SPELLCHECKER: &str = "editor.spellchecker";
const COLUMNS: &str = "grid.copyColumns";
const VOLUME: &str = "audio.volume";

type Calls = Rc<RefCell<Vec<(&'static str, WindowId, SettingValue)>>>;

struct Fixture {
    hub: Hub,
    calls: Calls,
}

impl Fixture {
    fn new() -> Self {
        let mut hub = Hub::new(Defaults::default());
        hub.open_window(A, None, false);
        hub.open_window(B, None, false);
        Self {
            hub,
            calls: Calls::default(),
        }
    }

    fn bind(&mut self, id: &'static str, window: WindowId) {
        let calls = Rc::clone(&self.calls);
        self.hub.bind(
            find_setting(id).unwrap(),
            window,
            move |value: &SettingValue| calls.borrow_mut().push((id, window, value.clone())),
        );
    }

    fn take(&self) -> Vec<(&'static str, WindowId, SettingValue)> {
        self.calls.borrow_mut().drain(..).collect()
    }
}

fn layer(values: &[(&str, SettingValue)]) -> MemoryStorage {
    let mut storage = MemoryStorage::default();
    for (id, value) in values {
        storage.write(find_setting(id).unwrap(), value.clone());
    }
    storage
}

#[test]
fn setting_a_user_value_applies_once_to_each_window_it_changes() {
    let mut f = Fixture::new();
    f.hub
        .set_project(B, Some(layer(&[(DICTIONARY, "en_GB".into())])));
    f.bind(DICTIONARY, A);
    f.bind(DICTIONARY, B);
    f.bind(VOLUME, A);

    assert_eq!(f.hub.set(DICTIONARY, "pl"), Ok(()));
    assert_eq!(f.take(), vec![(DICTIONARY, A, "pl".into())]);

    assert_eq!(f.hub.set(DICTIONARY, "pl"), Ok(()));
    assert_eq!(f.take(), vec![]);

    assert_eq!(f.hub.set(VOLUME, "50"), Ok(()));
    assert_eq!(f.take(), vec![]);

    assert_eq!(f.hub.set("no.such.setting", true), Err(SetError::NotFound));
    assert_eq!(f.hub.set("program.theme", "x"), Err(SetError::Excluded));
    assert_eq!(f.take(), vec![]);
}

#[test]
fn resetting_a_user_value_applies_once_to_each_window_it_changes() {
    let mut f = Fixture::new();
    f.hub
        .set_project(B, Some(layer(&[(DICTIONARY, "en_GB".into())])));
    f.hub.set(DICTIONARY, "pl").unwrap();
    f.bind(DICTIONARY, A);
    f.bind(DICTIONARY, B);

    f.hub.reset(DICTIONARY);
    assert_eq!(f.take(), vec![(DICTIONARY, A, "en_US".into())]);

    f.hub.reset(DICTIONARY);
    f.hub.reset("no.such.setting");
    assert_eq!(f.take(), vec![]);
}

#[test]
fn reset_all_applies_once_to_each_binding_it_changes() {
    let mut f = Fixture::new();
    f.hub.set(DICTIONARY, "pl").unwrap();
    f.hub.set(COLUMNS, 3i64).unwrap();
    f.hub.set(VOLUME, 50i64).unwrap();
    f.bind(DICTIONARY, A);
    f.bind(COLUMNS, A);
    f.bind(COLUMNS, B);
    f.bind(VOLUME, A);
    f.bind(SPELLCHECKER, A);

    f.hub.reset_all();
    assert_eq!(
        f.take(),
        vec![
            (DICTIONARY, A, "en_US".into()),
            (COLUMNS, A, 0i64.into()),
            (COLUMNS, B, 0i64.into()),
        ]
    );
    assert!(f.hub.user().read(find_setting(VOLUME).unwrap()).is_none());

    f.hub.reset_all();
    assert_eq!(f.take(), vec![]);
}

#[test]
fn a_reload_that_changes_nothing_applies_nothing() {
    let mut f = Fixture::new();
    f.hub.set(DICTIONARY, "pl").unwrap();
    f.hub.set(COLUMNS, 3i64).unwrap();
    f.bind(DICTIONARY, A);
    f.bind(DICTIONARY, B);
    f.bind(COLUMNS, A);
    f.bind(VOLUME, A);

    f.hub.reload(layer(&[
        (DICTIONARY, "pl".into()),
        (COLUMNS, "3".into()),
        (VOLUME, 50i64.into()),
    ]));
    assert_eq!(f.take(), vec![]);
}

#[test]
fn an_unbound_callback_is_never_applied() {
    let mut f = Fixture::new();
    let calls = Rc::clone(&f.calls);
    let binding = f
        .hub
        .bind(find_setting(DICTIONARY).unwrap(), A, move |value| {
            calls.borrow_mut().push((DICTIONARY, A, value.clone()));
        });
    f.hub.unbind(binding);
    f.hub.set(DICTIONARY, "pl").unwrap();
    assert_eq!(f.take(), vec![]);
}
