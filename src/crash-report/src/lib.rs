#![forbid(unsafe_code)]

pub mod minidump;
pub mod modules;
pub mod record;
pub mod report;
pub mod reports;
pub mod scrub;

pub use minidump::record_of_minidump;
pub use modules::{Module, NamedFolders, debug_id};
pub use record::{
    CRASH_FORMAT_HEADER, CRASH_FREEZE_TYPE, CRASH_RUST_PANIC_TYPE, CRASH_SLOW_START_TYPE,
    CrashFrame, CrashRecord, DIAGNOSIS_BLOCKED, DIAGNOSIS_BUSY, DIAGNOSIS_STARVED,
    FREEZE_RENDER_THREAD_TYPE, FREEZE_TYPE, MAX_CRASH_FRAMES, RUST_PANIC_TYPE, SLOW_START_TYPE,
    STRICT_MAX_FRAMES, diagnose_freeze, format_crash_record, freeze_fingerprint, is_debug_id,
    parse_crash_record, parse_strict_crash_record, read_crash_record, write_crash_record,
};
pub use report::{
    Issue, IssueKind, IssueLink, LOG_CHARS, LOG_LINE_CHARS, LOG_LINES, MAX_LINK_LENGTH,
    NEW_ISSUE_BASE, NOTE_CHARS, Report, Setting, System, Window, bound_log, conforms_exception,
    conforms_report, settings_summary, windows_json, windows_of,
};
pub use reports::{
    ALWAYS_SEND_SETTING, CrashReports, CrashReportsConfig, FREEZE_SEND_GAP_MS, FreezeSendLimit,
    LogSeverity, OpenIssueResult, ReportCallback, ReportEvents, SkippedFreezes, TelemetrySink,
};
pub use scrub::{CrashScrubber, NamesProvider, TextsKey, TextsKeyProvider, TextsProvider};

pub(crate) fn uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable");
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}
