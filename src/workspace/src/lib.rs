#![forbid(unsafe_code)]

mod associated_files;
mod background_open;
pub mod explorer;
pub mod explorer_model;
pub mod file_layout;
pub mod file_write_queue;
pub mod import_options;
mod legacy_autosaves;
pub mod legacy_dir;
pub mod list_files;
mod project;
pub mod project_credentials;
pub mod project_file;
pub mod project_keys;
pub mod quick_pick;
mod recent_files;
mod saved_path;
mod session_file;
pub mod side_bars;
pub mod toml_file;
mod workspace;

pub use associated_files::{
    AUDIO_TRACK_KEY, AssociationAnswer, AssociationLoad, AssociationOffer, KEYFRAMES_FILE_KEY,
    MediaAssociations, MediaKind, MediaReference, MissingMedia, SavedView, TIMECODES_FILE_KEY,
    TabMediaPaths, VIDEO_EXTENSIONS, association_load, association_offer, find_same_named_file,
    is_video_extension, project_value, resolve_media_associations, saved_view,
};
pub use background_open::{
    BackgroundOpenCoordinator, OpenEntryPoint, OpenJobId, OpenToastState, PROGRESS_TOAST_DELAY,
    SessionBatchId, SessionBatchStatus,
};
pub use explorer::{ExplorerFilter, ExplorerGroup, FileKind};
pub use file_layout::{
    attach_layout_source, layout_in_file_enabled, layout_in_file_enabled_for_window,
    layout_to_embed, layout_to_embed_for_window, needs_save_dialog_for_video_name,
    save_with_video_name_enabled, save_with_video_name_enabled_for_window, saved_file_layout,
    saved_file_layout_for_window, suggested_save_path_for_video,
};
pub use import_options::{
    LyricsImportPreferences, MAX_LYRICS_OPTION_MS, MAX_TEXT_IMPORT_OPTION_CHARS,
    load_lyrics_import_preferences, load_lyrics_import_preferences_for_window,
    load_text_import_options, load_text_import_options_for_window, save_lyrics_import_preferences,
    save_lyrics_import_preferences_for_hub, save_text_import_options,
    save_text_import_options_for_hub,
};
pub use legacy_autosaves::{
    LegacyAutosaveFile, LegacyAutosaveVersion, LocalTime, list_legacy_autosaves,
    list_legacy_autosaves_with_clock, local_day_start, system_local_time,
};
pub use legacy_dir::LegacyDirFlags;
pub use project::{
    FolderPlace, PROJECT_FOLDER, WindowRequest, folder_trusted, nearest_project_root, place_folder,
    project_key, project_name,
};
pub use recent_files::{
    OpenKind, RECENT_FILES_CAPACITY, RecentFiles, RecentKind, is_missing_local_file, open_kind_of,
};
pub use saved_path::{behind_drive, native_path, same_path};
pub use session_file::{
    Session, SessionTab, decode_session_bytes, parse_session, session_closed, write_legacy_session,
};
pub use workspace::{TargetRefusal, Workspace};
