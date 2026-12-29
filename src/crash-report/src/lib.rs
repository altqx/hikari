#![forbid(unsafe_code)]

pub mod minidump;
pub mod modules;
pub mod record;
pub mod report;
pub mod reports;
pub mod scrub;

pub use hikari_telemetry::analytics::is_debug_id;
pub use minidump::record_of_minidump;
pub use modules::{Module, NamedFolders, debug_id};
pub use record::{
    CRASH_FORMAT_HEADER, CrashFrame, CrashRecord, DIAGNOSIS_BLOCKED, DIAGNOSIS_BUSY,
    DIAGNOSIS_STARVED, FREEZE_RENDER_THREAD_TYPE, FREEZE_TYPE, RUST_PANIC_TYPE, SLOW_START_TYPE,
    STRICT_MAX_FRAMES, diagnose_freeze, format_crash_record, freeze_fingerprint,
    parse_strict_crash_record, read_crash_record, write_crash_record,
};
pub use report::{
    Issue, IssueKind, IssueLink, LOG_CHARS, LOG_LINE_CHARS, LOG_LINES, MAX_LINK_LENGTH,
    NEW_ISSUE_BASE, NOTE_CHARS, Report, Setting, System, Window, bound_log, settings_summary,
    windows_json, windows_of,
};
pub use reports::{
    ALWAYS_SEND_SETTING, CrashReports, CrashReportsConfig, FREEZE_SEND_GAP_MS, FreezeSendLimit,
    LogSeverity, OpenIssueResult, ReportCallback, ReportEvents, SkippedFreezes, TelemetrySink,
};
pub use scrub::{CrashScrubber, NamesProvider, TextsKey, TextsKeyProvider, TextsProvider};
