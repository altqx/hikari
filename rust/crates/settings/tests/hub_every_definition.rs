use hikari_settings::{
    Defaults, Hub, MemoryStorage, SETTING_DEFINITIONS, SetError, SettingDefinition,
    SettingDisposition, SettingValue, SettingsStorage, WindowId, convert,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

const PLAIN: WindowId = WindowId(1);
const UNTRUSTED: WindowId = WindowId(2);
const TRUSTED: WindowId = WindowId(3);
const LATER: WindowId = WindowId(4);
const WINDOWS: [WindowId; 4] = [PLAIN, UNTRUSTED, TRUSTED, LATER];

type Call = (&'static str, WindowId, SettingValue);
type Values = BTreeMap<&'static str, SettingValue>;

fn definitions() -> impl Iterator<Item = &'static SettingDefinition> {
    SETTING_DEFINITIONS.iter()
}

fn next_values() -> Values {
    definitions()
        .map(|d| (d.id, Defaults::default().next_value(d)))
        .collect()
}

fn project_values() -> Values {
    definitions()
        .map(|d| {
            let value = match Defaults::default().value(d) {
                SettingValue::Bool(b) => SettingValue::Bool(!b),
                SettingValue::Int(i) => SettingValue::Int(i.wrapping_sub(2)),
                SettingValue::Text(t) => SettingValue::Text(format!("project {t}")),
                SettingValue::List(mut l) => {
                    l.insert(0, "project".to_owned());
                    SettingValue::List(l)
                }
            };
            (d.id, value)
        })
        .collect()
}

fn storage(values: &Values) -> MemoryStorage {
    let mut storage = MemoryStorage::default();
    for d in definitions() {
        if let Some(value) = values.get(d.id) {
            storage.write(d, value.clone());
        }
    }
    storage
}

#[derive(Clone, Default)]
struct ModelWindow {
    project: Option<Values>,
    trusted: bool,
}

/// What each window should read, kept apart from the hub's own layering.
#[derive(Default)]
struct Model {
    user: Values,
    windows: BTreeMap<WindowId, ModelWindow>,
}

impl Model {
    fn value(&self, d: &SettingDefinition, window: WindowId) -> SettingValue {
        let default = Defaults::default().value(d);
        if d.disposition == SettingDisposition::Excluded {
            return default;
        }
        let project = self.windows.get(&window).and_then(|w| {
            let allowed = d.projectable() && (w.trusted || !d.widens());
            allowed
                .then_some(w.project.as_ref())
                .flatten()
                .and_then(|p| p.get(d.id))
        });
        project
            .or_else(|| self.user.get(d.id))
            .cloned()
            .unwrap_or(default)
    }
}

/// Every definition bound in every window, with the calls the hub made.
struct Fixture {
    hub: Hub,
    model: Model,
    bound: Vec<(&'static SettingDefinition, WindowId)>,
    calls: Rc<RefCell<Vec<Call>>>,
}

impl Fixture {
    fn new() -> Self {
        let mut f = Self {
            hub: Hub::new(Defaults::default()),
            model: Model::default(),
            bound: Vec::new(),
            calls: Rc::default(),
        };
        let project = project_values();
        f.open(PLAIN, None, false);
        f.open(UNTRUSTED, Some(project.clone()), false);
        f.open(TRUSTED, Some(project), true);
        for d in definitions() {
            for window in WINDOWS {
                let calls = Rc::clone(&f.calls);
                f.hub.bind(d, window, move |value: &SettingValue| {
                    calls.borrow_mut().push((d.id, window, value.clone()))
                });
                f.bound.push((d, window));
            }
        }
        f
    }

    fn open(&mut self, window: WindowId, project: Option<Values>, trusted: bool) {
        self.hub
            .open_window(window, project.as_ref().map(storage), trusted);
        self.model
            .windows
            .insert(window, ModelWindow { project, trusted });
    }

    fn values(&self) -> Vec<SettingValue> {
        self.bound
            .iter()
            .map(|(d, window)| self.model.value(d, *window))
            .collect()
    }

    /// Runs `write` on the hub and the model, then checks the hub applied exactly the bindings
    /// whose value changed, once each, in bind order, with the new value.
    fn expect_applied(&mut self, what: &str, write: impl FnOnce(&mut Hub, &mut Model)) -> usize {
        self.calls.borrow_mut().clear();
        let before = self.values();
        write(&mut self.hub, &mut self.model);
        let expected: Vec<Call> = self
            .bound
            .iter()
            .zip(before)
            .filter_map(|((d, window), before)| {
                let after = self.model.value(d, *window);
                (after != before).then_some((d.id, *window, after))
            })
            .collect();
        let calls = self.calls.borrow_mut().split_off(0);
        if calls != expected {
            let first = calls
                .iter()
                .zip(&expected)
                .position(|(c, e)| c != e)
                .unwrap_or(calls.len().min(expected.len()));
            panic!(
                "{what}: {} calls, expected {}; first difference at {first}: {:?} instead of {:?}",
                calls.len(),
                expected.len(),
                calls.get(first),
                expected.get(first),
            );
        }
        expected.len()
    }

    fn ids_bound_in(&self, window: WindowId) -> Vec<&'static str> {
        self.bound
            .iter()
            .filter(|(_, w)| *w == window)
            .map(|(d, _)| d.id)
            .collect()
    }
}

#[test]
fn every_definition_has_a_next_value_of_its_type_that_is_stored_as_is() {
    for prerelease in [false, true] {
        let defaults = Defaults::for_build(prerelease);
        for d in definitions() {
            let next = defaults.next_value(d);
            assert_ne!(next, defaults.value(d), "{}", d.id);
            assert_eq!(next.setting_type(), d.setting_type, "{}", d.id);
            assert_eq!(convert(&next, d.setting_type), next, "{}", d.id);
            assert_eq!(defaults.stored_value(d, next.clone()), next, "{}", d.id);
        }
    }
}

#[test]
fn the_registry_lists_each_windows_bindings_in_bind_order() {
    let mut f = Fixture::new();
    for window in WINDOWS {
        let listed: Vec<&str> = f.hub.bindings(window).map(|(d, _)| d.id).collect();
        assert_eq!(listed, f.ids_bound_in(window), "{window:?}");
    }
    let (first, binding) = f.hub.bindings(PLAIN).next().unwrap();
    f.hub.unbind(binding);
    assert!(f.hub.bindings(PLAIN).all(|(d, _)| d.id != first.id));
    assert_eq!(f.hub.bindings(UNTRUSTED).count(), SETTING_DEFINITIONS.len());
    f.hub.close_window(TRUSTED);
    assert_eq!(f.hub.bindings(TRUSTED).count(), 0);
}

#[test]
fn setting_each_definition_applies_once_per_window_it_changes() {
    let mut f = Fixture::new();
    let next = next_values();
    for d in definitions() {
        let value = next[d.id].clone();
        let excluded = d.disposition == SettingDisposition::Excluded;
        let applied = f.expect_applied(d.id, |hub, model| {
            let result = hub.set(d.id, value.clone());
            if excluded {
                assert_eq!(result, Err(SetError::Excluded), "{}", d.id);
            } else {
                assert_eq!(result, Ok(()), "{}", d.id);
                model.user.insert(d.id, value.clone());
            }
        });
        assert_eq!(applied > 0, !excluded, "{}", d.id);
        let again = f.expect_applied(d.id, |hub, _| {
            let _ = hub.set(d.id, value.clone());
        });
        assert_eq!(again, 0, "{} set twice", d.id);
    }
}

#[test]
fn resetting_each_definition_applies_once_per_window_it_changes() {
    let mut f = Fixture::new();
    let next = next_values();
    for d in definitions() {
        let value = next[d.id].clone();
        f.expect_applied(d.id, |hub, model| {
            if hub.set(d.id, value.clone()).is_ok() {
                model.user.insert(d.id, value.clone());
            }
        });
        let excluded = d.disposition == SettingDisposition::Excluded;
        let applied = f.expect_applied(d.id, |hub, model| {
            hub.reset(d.id);
            model.user.remove(d.id);
        });
        assert_eq!(applied > 0, !excluded, "{}", d.id);
        let again = f.expect_applied(d.id, |hub, _| hub.reset(d.id));
        assert_eq!(again, 0, "{} reset twice", d.id);
    }
}

#[test]
fn a_reload_applies_each_changed_binding_once_and_a_same_reload_applies_none() {
    let mut f = Fixture::new();
    let next = next_values();
    let applied = f.expect_applied("reload", |hub, model| {
        hub.reload(storage(&next));
        model.user = next.clone();
    });
    assert!(applied > 0);
    let again = f.expect_applied("same reload", |hub, _| hub.reload(storage(&next)));
    assert_eq!(again, 0);
}

#[test]
fn reset_all_applies_each_changed_binding_once_and_again_applies_none() {
    let mut f = Fixture::new();
    let next = next_values();
    f.expect_applied("reload", |hub, model| {
        hub.reload(storage(&next));
        model.user = next.clone();
    });
    let applied = f.expect_applied("reset all", |hub, model| {
        hub.reset_all();
        model.user.clear();
    });
    assert!(applied > 0);
    let again = f.expect_applied("reset all again", |hub, _| hub.reset_all());
    assert_eq!(again, 0);
}

#[test]
fn opening_a_window_applies_its_project_to_the_bindings_made_before() {
    let mut f = Fixture::new();
    let project = project_values();
    let applied = f.expect_applied("open", |hub, model| {
        hub.open_window(LATER, Some(storage(&project)), true);
        model.windows.insert(
            LATER,
            ModelWindow {
                project: Some(project.clone()),
                trusted: true,
            },
        );
    });
    assert!(applied > 0);
    let again = f.expect_applied("open again", |hub, _| {
        hub.open_window(LATER, Some(storage(&project)), true)
    });
    assert_eq!(again, 0);
    let dropped = f.expect_applied("open without a project", |hub, model| {
        hub.open_window(LATER, None, false);
        model.windows.insert(LATER, ModelWindow::default());
    });
    assert_eq!(dropped, applied);
}

#[test]
fn replacing_a_project_applies_only_in_its_window() {
    let mut f = Fixture::new();
    let mut other = project_values();
    for value in other.values_mut() {
        *value = match value {
            SettingValue::Bool(b) => SettingValue::Bool(!*b),
            SettingValue::Int(i) => SettingValue::Int(i.wrapping_add(1)),
            SettingValue::Text(t) => SettingValue::Text(format!("{t} 2")),
            SettingValue::List(l) => SettingValue::List(l.split_off(1)),
        };
    }
    let applied = f.expect_applied("replace", |hub, model| {
        hub.set_project(UNTRUSTED, Some(storage(&other)));
        model.windows.get_mut(&UNTRUSTED).unwrap().project = Some(other.clone());
    });
    assert!(applied > 0);
    let again = f.expect_applied("replace again", |hub, _| {
        hub.set_project(UNTRUSTED, Some(storage(&other)))
    });
    assert_eq!(again, 0);
    let cleared = f.expect_applied("clear", |hub, model| {
        hub.set_project(UNTRUSTED, None);
        model.windows.get_mut(&UNTRUSTED).unwrap().project = None;
    });
    assert!(cleared > 0);
    let closed = f.expect_applied("a window that is not open", |hub, _| {
        hub.set_project(LATER, Some(storage(&other)))
    });
    assert_eq!(closed, 0);
}

#[test]
fn trusting_a_folder_applies_only_its_widening_settings_in_its_window() {
    let mut f = Fixture::new();
    let applied = f.expect_applied("trust", |hub, model| {
        hub.set_trusted(UNTRUSTED, true);
        model.windows.get_mut(&UNTRUSTED).unwrap().trusted = true;
    });
    assert!(applied > 0);
    let again = f.expect_applied("trust again", |hub, _| hub.set_trusted(UNTRUSTED, true));
    assert_eq!(again, 0);
    let distrusted = f.expect_applied("distrust", |hub, model| {
        hub.set_trusted(UNTRUSTED, false);
        model.windows.get_mut(&UNTRUSTED).unwrap().trusted = false;
    });
    assert_eq!(distrusted, applied);
}

#[test]
fn closing_a_window_applies_nothing_and_later_writes_skip_it() {
    let mut f = Fixture::new();
    let next = next_values();
    let applied = f.expect_applied("close", |hub, _| hub.close_window(TRUSTED));
    assert_eq!(applied, 0);
    f.bound.retain(|(_, window)| *window != TRUSTED);
    f.model.windows.remove(&TRUSTED);
    let reloaded = f.expect_applied("reload after close", |hub, model| {
        hub.reload(storage(&next));
        model.user = next.clone();
    });
    assert!(reloaded > 0);
}
