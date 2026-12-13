#![forbid(unsafe_code)]

mod associated_files;
mod background_open;
pub mod explorer;
pub mod explorer_model;
pub mod file_write_queue;
mod legacy_autosaves;
pub mod legacy_dir;
pub mod list_files;
mod project;
pub mod project_credentials;
pub mod project_file;
pub mod project_keys;
pub mod quick_pick;
mod recent_files;
mod session_file;
pub mod session_tabs;
pub mod side_bars;
pub mod toml_file;
mod workspace;

pub use associated_files::{
    AssociationAnswer, AssociationLoad, AssociationOffer, KEYFRAMES_FILE_KEY, MediaAssociations,
    MediaKind, MediaReference, MissingMedia, SavedView, TIMECODES_FILE_KEY, TabMediaPaths,
    VIDEO_EXTENSIONS, association_load, association_offer, find_same_named_file,
    is_video_extension, project_value, resolve_media_associations, saved_view,
};
pub use background_open::{
    BackgroundOpenCoordinator, OpenEntryPoint, OpenJobId, OpenToastState, PROGRESS_TOAST_DELAY,
};
pub use explorer::{ExplorerFilter, ExplorerGroup, FileKind};
pub use legacy_autosaves::{
    LegacyAutosaveFile, LegacyAutosaveVersion, LocalTime, list_legacy_autosaves,
    list_legacy_autosaves_with_clock, system_local_time,
};
pub use legacy_dir::LegacyDirFlags;
pub use project::{
    FolderPlace, PROJECT_FOLDER, WindowRequest, folder_trusted, nearest_project_root, place_folder,
    project_key, project_name,
};
pub use recent_files::{
    OpenKind, RECENT_FILES_CAPACITY, RecentFiles, is_missing_local_file, open_kind_of,
};
pub use session_file::{
    Session, SessionTab, decode_session_bytes, parse_session, session_closed, write_legacy_session,
};
pub use session_tabs::{
    ActiveAudioState, ActiveVideoState, DummyVideoSpec, HomeRecentRow, LAST_SESSION_LOCK_NAME,
    LastSessionLock, MAX_SESSION_FILE_BYTES, RecentMenuRow, RestoreKind, SESSION_JSON_VERSION,
    SaveSessionError, SessionCloseChoice, SessionCloseThen, SessionDocument, SessionDropKind,
    SessionDropResult, SessionGeometry, SessionReviewResult, SessionTabRecord,
    SessionTabsController, SessionUnsavedRow, SessionWindow, StartupPrompt, TabArrangement,
    TabBarRow, UnresolvedRestoreRow, VideoLoadState, dummy_audio_name, is_dummy_audio_name,
    is_dummy_video, network_hosts, network_target, parse_dummy_audio_samples, parse_dummy_video,
    parse_timecodes_v2, read_session, write_session_json,
};
pub use workspace::{TargetRefusal, Workspace};
