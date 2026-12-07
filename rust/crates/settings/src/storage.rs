use crate::convert::convert;
use crate::schema::{SettingDefinition, project_may_set};
use crate::value::SettingValue;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Where a value is kept.
pub trait SettingsStorage {
    /// The stored value converted to the setting's type, or `None` when it was never stored.
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue>;
    fn write(&mut self, setting: &SettingDefinition, value: SettingValue);
    fn remove(&mut self, setting: &SettingDefinition);
}

/// A Project's settings, shared with whoever loaded them.
pub type SharedStorage = Arc<dyn SettingsStorage + Send + Sync>;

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

/// Default < User < Project, per key. Writes go to the user's tier.
#[derive(Clone)]
pub struct LayeredStorage<U = MemoryStorage> {
    user: U,
    project: Option<SharedStorage>,
    trusted: bool,
}

impl<U: SettingsStorage> LayeredStorage<U> {
    pub fn new(user: U) -> Self {
        Self {
            user,
            project: None,
            trusted: false,
        }
    }

    pub fn set_project(&mut self, project: SharedStorage, trusted: bool) {
        self.project = Some(project);
        self.trusted = trusted;
    }

    /// No Project, and so nothing trusted.
    pub fn clear_project(&mut self) {
        self.project = None;
        self.trusted = false;
    }

    pub fn project(&self) -> Option<&SharedStorage> {
        self.project.as_ref()
    }

    pub fn trusted(&self) -> bool {
        self.trusted
    }

    pub fn user(&self) -> &U {
        &self.user
    }

    pub fn user_mut(&mut self) -> &mut U {
        &mut self.user
    }

    pub fn into_user(self) -> U {
        self.user
    }

    fn project_holds(&self, setting: &SettingDefinition) -> bool {
        self.project
            .as_ref()
            .is_some_and(|project| project.read(setting).is_some())
    }

    /// The Project's value is the one read.
    pub fn from_project(&self, setting: &SettingDefinition) -> bool {
        project_may_set(setting, self.trusted) && self.project_holds(setting)
    }

    /// The Project sets a widening setting it may not set until its folder is trusted.
    pub fn waits_for_trust(&self, setting: &SettingDefinition) -> bool {
        setting.projectable()
            && !project_may_set(setting, self.trusted)
            && self.project_holds(setting)
    }
}

impl<U: SettingsStorage> SettingsStorage for LayeredStorage<U> {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        let project = self
            .project
            .as_deref()
            .map(|project| project as &dyn SettingsStorage);
        layered_read(&self.user, project, self.trusted, setting)
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        self.user.write(setting, value);
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        self.user.remove(setting);
    }
}
