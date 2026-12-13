#![forbid(unsafe_code)]

pub mod desktop_handoff;
pub mod forwarded_launches;
pub mod launcher;

pub use desktop_handoff::{
    DesktopHandoff, DesktopRoutes, RECORDED_SCHEMES, RecordingDesktopGuard, StartedProcess,
    UNHANDLED_EXIT_CODE, file_url_from_path, issue_report_url, open_user_folder, user_guide_url,
};
pub use forwarded_launches::{
    BUSY_RETRY_MS, ForwardedLaunchRouter, ForwardedRequest, GATHER_MS, LaunchHost,
    LaunchWindowRequest, OpenKind, SessionFile, SessionTabEntry, decode_file_url, is_app_link,
    launch_files, open_kind_of, parse_install_link_id, parse_session_json, sanitize_logged_link,
    session_has_remote_paths,
};
pub use launcher::{
    APPLY_UPDATE_SWITCH, ArtVariant, DARK_LOOK, HIGH_CONTRAST_DARK_LOOK, HIGH_CONTRAST_LIGHT_LOOK,
    LIGHT_LOOK, Look, ThemeType, art_for, format_startup_look, parse_look, relative_luminance,
    starts_window, write_startup_look_if_changed,
};
