#![forbid(unsafe_code)]

pub mod desktop_handoff;
pub mod forwarded_launches;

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
