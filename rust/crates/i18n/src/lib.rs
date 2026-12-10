#![forbid(unsafe_code)]

pub mod ftl;
pub mod id;
pub mod verify;

pub const LOCALES: &[&str] = &["en", "pl", "ko-KR", "ta", "th-TH"];
pub const GETTEXT_CONTEXT: &str = "HikariSub.Automation.Gettext";
pub const GETTEXT_DOMAIN: &str = "automation-gettext";
