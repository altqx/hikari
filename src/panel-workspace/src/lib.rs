#![forbid(unsafe_code)]

pub mod history;
pub mod log;

pub use history::{HistoryPanelRegistration, HistoryPanelView, PANEL_HISTORY};
pub use log::{
    AppLog, LogClock, LogController, LogEntry, LogMask, LogPanelRegistration, LogPanelView,
    LogSeverity, MAX_LOG_ENTRIES, PANEL_LOG, app_log, watch_app_log,
};
