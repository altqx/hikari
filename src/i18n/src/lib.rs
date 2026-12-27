#![forbid(unsafe_code)]

pub mod context_lint;
pub mod ftl;
pub mod id;
pub mod pseudo;
pub mod runtime;
pub mod verify;

pub use fluent_bundle::{FluentArgs, FluentValue};
pub use pseudo::Pseudo;
pub use runtime::{
    I18n, LAYOUT_DIRECTION_ID, LoadError, first_start_language, ids_by_english, native_name,
    resolve,
};

pub const LOCALES: &[&str] = &[
    "en", "id", "ja", "ko-KR", "pl", "pt", "ru", "ta", "th-TH", "vi", "zh-Hans", "zh-Hant",
];
pub const GETTEXT_CONTEXT: &str = "HikariSub.Automation.Gettext";
pub const GETTEXT_DOMAIN: &str = "automation-gettext";
