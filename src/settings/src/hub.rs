use crate::convert::convert;
use crate::schema::{SettingDefinition, find_setting};
use crate::settings::{Defaults, SetError, writable};
use crate::storage::{MemoryStorage, SettingsStorage, layered_read};
use crate::value::SettingValue;
use std::collections::BTreeMap;

/// A window, chosen by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u32);

impl WindowId {
    /// Never opened, so it reads Yours: the user tier without any window's Project.
    pub const YOURS: Self = Self(u32::MAX);
}

/// One [`Hub::bind`], to undo with [`Hub::unbind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BindingId(u64);

#[derive(Default)]
struct Window {
    project: Option<MemoryStorage>,
    trusted: bool,
}

struct Layers {
    defaults: Defaults,
    user: MemoryStorage,
    windows: BTreeMap<WindowId, Window>,
}

impl Layers {
    fn value(&self, setting: &SettingDefinition, window: WindowId) -> SettingValue {
        let window = self.windows.get(&window);
        let project = window
            .and_then(|w| w.project.as_ref())
            .map(|p| p as &dyn SettingsStorage);
        let trusted = window.is_some_and(|w| w.trusted);
        self.defaults.resolve(setting, |setting| {
            layered_read(&self.user, project, trusted, setting)
        })
    }
}

struct Binding {
    id: BindingId,
    setting: &'static SettingDefinition,
    window: WindowId,
    apply: Box<dyn FnMut(&SettingValue)>,
}

/// The user's settings and each open window's Project, with callbacks bound to a setting in a
/// window. After every write each binding whose value in its window changed is applied exactly
/// once, in bind order, with the new value; no other binding is applied.
///
/// A window's value is Default < User < its Project, the Project's value taken only where
/// [`project_may_set`](crate::project_may_set) allows for the window's trust. A window that is
/// not open has no Project.
pub struct Hub {
    layers: Layers,
    bindings: Vec<Binding>,
    next_binding: u64,
}

impl Hub {
    pub fn new(defaults: Defaults) -> Self {
        Self {
            layers: Layers {
                defaults,
                user: MemoryStorage::default(),
                windows: BTreeMap::new(),
            },
            bindings: Vec::new(),
            next_binding: 0,
        }
    }

    pub fn defaults(&self) -> Defaults {
        self.layers.defaults
    }

    /// Calls `apply` with the setting's value in `window` whenever a write changes it. Binding
    /// does not apply the current value; read it with [`value`](Self::value).
    pub fn bind(
        &mut self,
        setting: &'static SettingDefinition,
        window: WindowId,
        apply: impl FnMut(&SettingValue) + 'static,
    ) -> BindingId {
        let id = BindingId(self.next_binding);
        self.next_binding += 1;
        self.bindings.push(Binding {
            id,
            setting,
            window,
            apply: Box::new(apply),
        });
        id
    }

    pub fn unbind(&mut self, binding: BindingId) {
        self.bindings.retain(|b| b.id != binding);
    }

    /// The settings bound in `window`, in bind order.
    pub fn bindings(
        &self,
        window: WindowId,
    ) -> impl Iterator<Item = (&'static SettingDefinition, BindingId)> + '_ {
        self.bindings
            .iter()
            .filter(move |b| b.window == window)
            .map(|b| (b.setting, b.id))
    }

    pub fn value(&self, setting: &SettingDefinition, window: WindowId) -> SettingValue {
        self.layers.value(setting, window)
    }

    pub fn value_by_id(&self, id: &str, window: WindowId) -> SettingValue {
        match find_setting(id) {
            Some(setting) => self.layers.value(setting, window),
            None => SettingValue::Bool(false),
        }
    }

    pub fn boolean(&self, id: &str, window: WindowId) -> bool {
        matches!(
            convert(&self.value_by_id(id, window), crate::SettingType::Bool),
            SettingValue::Bool(true)
        )
    }

    pub fn integer(&self, id: &str, window: WindowId) -> i64 {
        match convert(&self.value_by_id(id, window), crate::SettingType::Int) {
            SettingValue::Int(i) => i,
            _ => 0,
        }
    }

    pub fn text(&self, id: &str, window: WindowId) -> String {
        match convert(&self.value_by_id(id, window), crate::SettingType::String) {
            SettingValue::Text(s) => s,
            _ => String::new(),
        }
    }

    pub fn list(&self, id: &str, window: WindowId) -> Vec<String> {
        match convert(
            &self.value_by_id(id, window),
            crate::SettingType::StringList,
        ) {
            SettingValue::List(l) => l,
            _ => Vec::new(),
        }
    }

    pub fn user(&self) -> &MemoryStorage {
        &self.layers.user
    }

    /// Whether `window` is trusted.
    pub fn trusted(&self, window: WindowId) -> bool {
        self.layers.windows.get(&window).is_some_and(|w| w.trusted)
    }

    /// Whether `window`'s Project sets `id` and is permitted to override it.
    pub fn from_project(&self, id: &str, window: WindowId) -> bool {
        let Some(setting) = find_setting(id) else {
            return false;
        };
        let Some(win) = self.layers.windows.get(&window) else {
            return false;
        };
        let Some(project) = win.project.as_ref() else {
            return false;
        };
        crate::schema::project_may_set(setting, win.trusted) && project.read(setting).is_some()
    }

    /// Whether `window`'s Project sets `id`, which it may not until its folder is trusted.
    pub fn waits_for_trust(&self, id: &str, window: WindowId) -> bool {
        let (Some(setting), Some(window)) = (find_setting(id), self.layers.windows.get(&window))
        else {
            return false;
        };
        setting.projectable()
            && !crate::schema::project_may_set(setting, window.trusted)
            && window
                .project
                .as_ref()
                .is_some_and(|project| project.read(setting).is_some())
    }

    /// Stores the user's `value` converted to the setting's type.
    pub fn set(&mut self, id: &str, value: impl Into<SettingValue>) -> Result<(), SetError> {
        let setting = writable(id)?;
        let typed = convert(&value.into(), setting.setting_type);
        self.write(
            |b| b.setting.id == setting.id,
            |layers| layers.user.write(setting, typed),
        );
        Ok(())
    }

    /// Removes the user's value; an unknown id is ignored.
    pub fn reset(&mut self, id: &str) {
        let Some(setting) = find_setting(id) else {
            return;
        };
        self.write(
            |b| b.setting.id == setting.id,
            |layers| layers.user.remove(setting),
        );
    }

    pub fn reset_all(&mut self) {
        self.reload(MemoryStorage::default());
    }

    /// Replaces every user value at once, as when the settings file is read again.
    pub fn reload(&mut self, user: MemoryStorage) {
        self.write(|_| true, |layers| layers.user = user);
    }

    /// Opens `window`, or replaces its Project and trust when it is open.
    pub fn open_window(&mut self, window: WindowId, project: Option<MemoryStorage>, trusted: bool) {
        self.write(
            |b| b.window == window,
            |layers| {
                layers.windows.insert(window, Window { project, trusted });
            },
        );
    }

    /// Closes `window` and drops its bindings without applying them.
    pub fn close_window(&mut self, window: WindowId) {
        self.layers.windows.remove(&window);
        self.bindings.retain(|b| b.window != window);
    }

    /// Replaces the Project of an open window; a window that is not open is ignored.
    pub fn set_project(&mut self, window: WindowId, project: Option<MemoryStorage>) {
        self.write_window(window, |w| w.project = project);
    }

    /// Trusts or distrusts the folder of an open window; a window that is not open is ignored.
    pub fn set_trusted(&mut self, window: WindowId, trusted: bool) {
        self.write_window(window, |w| w.trusted = trusted);
    }

    fn write_window(&mut self, window: WindowId, change: impl FnOnce(&mut Window)) {
        if !self.layers.windows.contains_key(&window) {
            return;
        }
        self.write(
            |b| b.window == window,
            |layers| {
                if let Some(w) = layers.windows.get_mut(&window) {
                    change(w);
                }
            },
        );
    }

    fn write(&mut self, touches: impl Fn(&Binding) -> bool, change: impl FnOnce(&mut Layers)) {
        let before: Vec<Option<SettingValue>> = self
            .bindings
            .iter()
            .map(|b| touches(b).then(|| self.layers.value(b.setting, b.window)))
            .collect();
        change(&mut self.layers);
        for (binding, before) in self.bindings.iter_mut().zip(before) {
            let Some(before) = before else {
                continue;
            };
            let after = self.layers.value(binding.setting, binding.window);
            if after != before {
                (binding.apply)(&after);
            }
        }
    }
}
