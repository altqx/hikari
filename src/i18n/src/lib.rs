#![forbid(unsafe_code)]

pub mod ftl;
pub mod id;
pub mod pseudo;
pub mod runtime;
pub mod verify;

pub use fluent_bundle::{FluentArgs, FluentValue};
pub use pseudo::Pseudo;
pub use runtime::{
    I18n, LAYOUT_DIRECTION_ID, LoadError, first_start_language, ids_by_english, native_name,
    resolve, with_bundled,
};

pub const LOCALES: &[&str] = &[
    "en", "id", "ja", "ko-KR", "pl", "pt", "ru", "ta", "th-TH", "vi", "zh-Hans", "zh-Hant",
];
pub const GETTEXT_CONTEXT: &str = "HikariSub.Automation.Gettext";
pub const GETTEXT_DOMAIN: &str = "automation-gettext";

pub fn data_size(bytes: i64) -> String {
    const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.2} {}", UNITS[unit])
}
