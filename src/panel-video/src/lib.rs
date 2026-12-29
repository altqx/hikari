#![forbid(unsafe_code)]

pub mod commands;
pub mod context_menu;
pub mod fit;
pub mod hud;
mod panel_menu;
pub mod snapshot;
pub mod source;
pub mod stage;
pub mod transport;
pub mod view;

pub use commands::{active_video_panel, register_video_commands, video_loaded, video_panel_in};
pub use fit::{
    CHROME_HEIGHT, DockVideoResizeSink, ResizeContext, VideoResizeSink, VideoResizeSinkHandle,
    VideoScrollSettings, compute_snapped_panel_size, compute_wheel_panel_size,
    install_video_resize_sink,
};
pub use hud::format_video_timecode;
pub use snapshot::{
    SnapshotPicture, SnapshotPixels, UnsavedSnapshot, VideoSnapshot, VideoSnapshotMode,
};
pub use source::{
    DummyVideoFrameSource, SUBTITLE_SURFACE_ID, VIDEO_SURFACE_ID, VideoFrameSource,
    VideoFrameSourceHandle, VideoSourceMeta, install_video_frame_source,
};
pub use view::{
    ANSWER_ASSOCIATION_COMMAND, AspectChoice, AssociationOfferPrompt, CANCEL_VIDEO_OPEN_COMMAND,
    ChapterMark, FullscreenLeave, FullscreenSettings, OUTPUT_MENU_COMMAND, PANEL_VIDEO,
    ProjectViewState, VideoFullscreenLeaveFn, VideoFullscreenLeaveHandler, VideoFullscreenOpener,
    VideoFullscreenOpenerFn, VideoFullscreenRoot, VideoIndexing, VideoMonitors,
    VideoPanelRegistration, VideoPanelView, install_video_fullscreen_leave_handler,
    install_video_fullscreen_opener, mark_chapters, register_video_panel, video_fullscreen_root,
    video_open_policy_from_settings,
};
