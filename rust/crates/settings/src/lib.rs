#![forbid(unsafe_code)]

pub mod colour;
pub mod convert;
mod definitions;
pub mod hub;
pub mod migrations;
pub mod schema;
pub mod settings;
pub mod storage;
pub mod value;

pub use colour::parse_colour;
pub use convert::{convert, parse_integer};
pub use definitions::SETTING_DEFINITIONS;
pub use hub::{BindingId, Hub, WindowId};
pub use schema::{
    DefaultValue, SettingDefinition, SettingDisposition, SettingScope, UNREAD_SETTINGS,
    find_legacy_setting, find_setting, project_may_set,
};
pub use settings::{Defaults, SetError, Settings};
pub use storage::{LayeredStorage, MemoryStorage, SettingsStorage, SharedStorage};
pub use value::{SettingType, SettingValue};
