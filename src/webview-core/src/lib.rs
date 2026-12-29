#![forbid(unsafe_code)]

pub mod backend;
pub mod bridge;
pub mod controller;
pub mod ledger;
pub mod limits;
pub mod platform;
pub mod protocol;
pub mod text_menu;
pub mod warnings;

pub use backend::{
    DisabledWebViewBackend, FakeWebViewBackend, FakeWebViewRecord, IpcCallback, LogicalRect,
    MAX_SNAPSHOT_BYTES, MAX_SNAPSHOT_DIM, OFFSCREEN_PARK_COORD, SnapshotDone, WebViewBackend,
    WebViewCallbacks, WebViewCreateConfig, WebViewHandle, WebViewSnapshot, WebViewStart,
};
pub use bridge::{
    ForwardedShortcut, InitPayload, IpcEnvelope, IpcParseError, MAX_IPC_ENVELOPE_BYTES,
    ThemeTokens, VIEW_FAILED_MESSAGE, build_init_script, locale_push_script, open_page_script,
    panel_message_push_script, parse_ipc_envelope, reply_script, settings_push_script,
    theme_push_script,
};
pub use controller::{
    PageQuestion, PanelLifecycleState, SessionEvent, ViewRequest, WebViewPanelSession,
};
pub use ledger::{LoadedPanelsLedger, MAX_LEDGER_BYTES};
pub use limits::{LIMITS_MISSING_ERROR, LimitsProof, LimitsToken};
pub use platform::{
    DisplaySupport, current_os_release, detect_support, parse_almalinux9, xwayland_relaunch_command,
};
pub use protocol::{
    AllowedNavigation, FULL_TRUST_REQUIRED_ERROR, MAX_ASSET_BYTES, PLUGIN_SCHEME, ProtocolResponse,
    serve_plugin_request, validate_panel_entry,
};
pub use text_menu::{PageTextCommand, PageTextMenu, TextMenuCallback};
pub use warnings::{MAX_WARNINGS_PER_MINUTE, PanelWarningLimiter, WARNING_WINDOW};

#[cfg(test)]
fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hikari-webview-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
