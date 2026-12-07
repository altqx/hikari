#![forbid(unsafe_code)]

pub mod colour;
pub mod convert;
mod definitions;
pub mod migrations;
pub mod schema;
pub mod value;

pub use colour::parse_colour;
pub use convert::{convert, parse_integer};
pub use definitions::SETTING_DEFINITIONS;
pub use schema::{
    DefaultValue, SettingDefinition, SettingDisposition, SettingScope, find_legacy_setting,
    find_setting, project_may_set,
};
pub use value::{SettingType, SettingValue};
