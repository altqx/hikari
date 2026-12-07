use crate::convert::convert;
use crate::definitions::SETTING_DEFINITIONS;
use crate::schema::{SettingDefinition, SettingDisposition, find_setting};
use crate::storage::SettingsStorage;
use crate::value::{SettingType, SettingValue};

const STABLE_ONLY_SETTING: &str = "updater.checkForStable";
const PREVIEW_TEXT_SETTING: &str = "styles.previewText";
const LEGACY_PREVIEW_TEXT: &str = "Podgląd";

/// The defaults of the build that runs: a prerelease build defaults `updater.checkForStable` to
/// false, every other default is the definition's. `Default` is a stable build.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Defaults {
    prerelease_build: bool,
}

impl Defaults {
    pub fn for_build(prerelease: bool) -> Self {
        Self {
            prerelease_build: prerelease,
        }
    }

    pub fn value(&self, setting: &SettingDefinition) -> SettingValue {
        if setting.id == STABLE_ONLY_SETTING {
            return SettingValue::Bool(!self.prerelease_build);
        }
        setting.default.to_value()
    }

    /// A value of the setting's type, other than its default, that reads back as written.
    pub fn next_value(&self, setting: &SettingDefinition) -> SettingValue {
        match self.value(setting) {
            SettingValue::Bool(b) => SettingValue::Bool(!b),
            SettingValue::Int(i) => SettingValue::Int(i.wrapping_add(1)),
            SettingValue::Text(mut text) => {
                text.push('+');
                SettingValue::Text(text)
            }
            SettingValue::List(mut list) => {
                list.push(String::from("+"));
                SettingValue::List(list)
            }
        }
    }

    /// A stored value equal to a default HikariSub replaced was never chosen and reads as the new
    /// default.
    pub fn stored_value(&self, setting: &SettingDefinition, value: SettingValue) -> SettingValue {
        if setting.id == PREVIEW_TEXT_SETTING
            && matches!(&value, SettingValue::Text(text) if text == LEGACY_PREVIEW_TEXT)
        {
            return self.value(setting);
        }
        value
    }

    /// The stored value converted to the setting's type, else the default; an excluded setting
    /// always reads as its default.
    pub(crate) fn resolve(
        &self,
        setting: &SettingDefinition,
        read: impl FnOnce(&SettingDefinition) -> Option<SettingValue>,
    ) -> SettingValue {
        if setting.disposition == SettingDisposition::Excluded {
            return self.value(setting);
        }
        match read(setting) {
            Some(stored) => self.stored_value(setting, convert(&stored, setting.setting_type)),
            None => self.value(setting),
        }
    }
}

/// Why a value was not stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetError {
    NotFound,
    /// The setting is never stored.
    Excluded,
}

pub(crate) fn writable(id: &str) -> Result<&'static SettingDefinition, SetError> {
    let setting = find_setting(id).ok_or(SetError::NotFound)?;
    if setting.disposition == SettingDisposition::Excluded {
        return Err(SetError::Excluded);
    }
    Ok(setting)
}

type Observer = Box<dyn FnMut(&'static SettingDefinition)>;

/// The settings of one storage, read through the build's [`Defaults`].
pub struct Settings<S> {
    storage: S,
    defaults: Defaults,
    observer: Option<Observer>,
}

impl<S: SettingsStorage> Settings<S> {
    pub fn new(storage: S) -> Self {
        Self::with_defaults(storage, Defaults::default())
    }

    pub fn with_defaults(storage: S, defaults: Defaults) -> Self {
        Self {
            storage,
            defaults,
            observer: None,
        }
    }

    pub fn storage(&self) -> &S {
        &self.storage
    }

    pub fn storage_mut(&mut self) -> &mut S {
        &mut self.storage
    }

    pub fn into_storage(self) -> S {
        self.storage
    }

    pub fn defaults(&self) -> Defaults {
        self.defaults
    }

    pub fn set_defaults(&mut self, defaults: Defaults) {
        self.defaults = defaults;
    }

    /// Hears each setting [`set`](Self::set) or [`reset`](Self::reset) changes.
    pub fn set_observer(&mut self, observer: impl FnMut(&'static SettingDefinition) + 'static) {
        self.observer = Some(Box::new(observer));
    }

    /// The stored value, else the default; an unknown id gives `Bool(false)`.
    pub fn value(&self, id: &str) -> SettingValue {
        match find_setting(id) {
            Some(setting) => self
                .defaults
                .resolve(setting, |setting| self.storage.read(setting)),
            None => SettingValue::Bool(false),
        }
    }

    pub fn boolean(&self, id: &str) -> bool {
        matches!(
            convert(&self.value(id), SettingType::Bool),
            SettingValue::Bool(true)
        )
    }

    pub fn integer(&self, id: &str) -> i64 {
        match convert(&self.value(id), SettingType::Int) {
            SettingValue::Int(i) => i,
            _ => 0,
        }
    }

    pub fn text(&self, id: &str) -> String {
        match convert(&self.value(id), SettingType::String) {
            SettingValue::Text(s) => s,
            _ => String::new(),
        }
    }

    pub fn list(&self, id: &str) -> Vec<String> {
        match convert(&self.value(id), SettingType::StringList) {
            SettingValue::List(l) => l,
            _ => Vec::new(),
        }
    }

    pub fn is_set(&self, id: &str) -> bool {
        find_setting(id).is_some_and(|setting| {
            setting.disposition != SettingDisposition::Excluded
                && self.storage.read(setting).is_some()
        })
    }

    /// Stores `value` converted to the setting's type.
    // MUST KILL: notifies on read != written, so a project override or a replaced default notifies with no change
    pub fn set(&mut self, id: &str, value: impl Into<SettingValue>) -> Result<(), SetError> {
        let setting = writable(id)?;
        let typed = convert(&value.into(), setting.setting_type);
        let before = self.value(id);
        let changed = before != typed;
        self.storage.write(setting, typed);
        if changed {
            self.notify(setting);
        }
        Ok(())
    }

    /// Removes the stored value; an unknown or excluded id is ignored.
    // MUST KILL: notifies on read != default, so a project override notifies with no change
    pub fn reset(&mut self, id: &str) {
        let Ok(setting) = writable(id) else {
            return;
        };
        let before = self.value(id);
        self.storage.remove(setting);
        if before != self.defaults.value(setting) {
            self.notify(setting);
        }
    }

    /// [`reset`](Self::reset) for every setting, in definition order.
    pub fn reset_all(&mut self) {
        for setting in SETTING_DEFINITIONS {
            self.reset(setting.id);
        }
    }

    fn notify(&mut self, setting: &'static SettingDefinition) {
        if let Some(observer) = &mut self.observer {
            observer(setting);
        }
    }
}
