#![forbid(unsafe_code)]

//! L3 GPUI Video panel hosting GPU YUV video + subtitle overlay surfaces, `VideoOverlayRegistry`
//! visual tools, `#1672` wheel resize & bar-less snap, and transport chrome.

pub mod commands;
pub mod context_menu;
pub mod dummy_video_dialog;
pub mod fit;
pub mod hud;
pub mod lifecycle;
pub mod source;
pub mod stage;
pub mod timing;
pub mod view;

pub use commands::{
    ActiveVideoPanelHandle, active_video_panel, register_video_commands, set_active_video_panel,
};
pub use context_menu::{
    CapturedRgbaSnapshot, MemorySnapshotClipboard, RecentMenuFile, VideoContextMenuInputs,
    VideoContextMenuItem, VideoContextMenuModel, VideoFilterEntry, VideoSnapshotClipboard,
    VideoSnapshotClipboardHandle, VideoSnapshotMode, build_video_context_menu,
    capture_video_snapshot, install_video_snapshot_clipboard,
};
pub use dummy_video_dialog::{
    DUMMY_FPS_PRESETS, DummyVideoDialogEvent, DummyVideoDialogView, DummyVideoField,
    VideoDetailsModel, build_dummy_frame_source, format_ass_rgb, parse_duration_ms,
};
pub use fit::{
    CHROME_BOTTOM_HEIGHT, CHROME_TOP_HEIGHT, DockVideoResizeSink, ResizeContext, VideoResizeSink,
    VideoResizeSinkHandle, VideoScrollSettings, compute_snapped_panel_size,
    compute_wheel_panel_size, install_video_resize_sink,
};
pub use hud::{
    JumpToFieldState, RenderCostOverlayState, RenderCostSample, TransportIconDescriptor,
    build_transport_icons, format_video_timecode, parse_jump_target,
};
pub use lifecycle::{
    MatrixPromptChoice, VIDEO_FILE_WALK_NOTICE_KEY, VideoFileWalkPrompt, VideoFolderNavigator,
    VideoIndexingState, VideoOpenFailureStage, VideoOpenLog, VideoOpenPropertyOffer,
    VideoPropertiesCoordinator, VideoRecentStore, enumerate_video_folder, format_video_open_error,
    normalize_lexical_path, warn_removed_ffms2_hotkeys,
};
pub use source::{
    DummyVideoFrameSource, SUBTITLE_SURFACE_ID, VIDEO_SURFACE_ID, VideoFrameSource,
    VideoFrameSourceHandle, VideoMatrixChoice, VideoSourceMeta, install_video_frame_source,
};
pub use stage::StagePaintStats;
pub use timing::{
    LiveEditOverlayBridge, LoadedTabTimecodes, MAX_TIMECODES_FILE_BYTES, SubtitleBoundary,
    SubtitleBoundaryStepper, TabTimecodesRegistry, VideoRefreshCoalescer,
    VideoSubtitleFilterBridge, center_selected_times_in_frames, insert_time_from_video,
    read_timecodes_file_bounded,
};
pub use view::{
    AspectChoice, PANEL_VIDEO, VideoPanelRegistration, VideoPanelView, ZoomPreset,
    register_video_panel,
};
