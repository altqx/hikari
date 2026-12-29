use crate::convert::convert;
use crate::schema::{SettingDefinition, project_may_set};
use crate::value::SettingValue;
use std::collections::BTreeMap;

/// Where a value is kept.
pub trait SettingsStorage {
    /// The stored value converted to the setting's type, or `None` when it was never stored.
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue>;
    fn write(&mut self, setting: &SettingDefinition, value: SettingValue);
    fn remove(&mut self, setting: &SettingDefinition);
}

/// Values kept as written; `read` converts them to the setting's type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryStorage {
    values: BTreeMap<&'static str, SettingValue>,
}

impl SettingsStorage for MemoryStorage {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        self.values
            .get(setting.id)
            .map(|value| convert(value, setting.setting_type))
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        self.values.insert(setting.id, value);
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        self.values.remove(setting.id);
    }
}

pub(crate) fn layered_read(
    user: &dyn SettingsStorage,
    project: Option<&dyn SettingsStorage>,
    trusted: bool,
    setting: &SettingDefinition,
) -> Option<SettingValue> {
    project
        .filter(|_| project_may_set(setting, trusted))
        .and_then(|project| project.read(setting))
        .or_else(|| user.read(setting))
}
