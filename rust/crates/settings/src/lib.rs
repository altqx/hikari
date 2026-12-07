#![forbid(unsafe_code)]

pub mod colour;
pub mod convert;
pub mod migrations;
pub mod value;

pub use colour::parse_colour;
pub use convert::{convert, parse_integer};
pub use value::{SettingType, SettingValue};
