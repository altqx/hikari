#![forbid(unsafe_code)]

//! L3 GPUI Video panel hosting GPU YUV video + subtitle overlay surfaces, `VideoOverlayRegistry`
//! visual tools, `#1672` wheel resize & bar-less snap, and transport chrome.

pub mod commands;
pub mod context_menu;
pub mod dummy_video_dialog;
pub mod fit;
pub mod fullscreen;
pub mod hud;
pub mod source;
pub mod stage;
pub mod view;

pub use commands::{
    ActiveVideoFullscreenHandle, ActiveVideoPanelHandle, active_video_fullscreen,
    active_video_panel, register_video_commands, set_active_video_fullscreen,
    set_active_video_panel,
};
pub use context_menu::{
    CapturedRgbaSnapshot, FullscreenBarMenuItem, MemorySnapshotClipboard, MonitorMenuItem,
    RecentMenuFile, VideoContextMenuInputs, VideoContextMenuItem, VideoContextMenuModel,
    VideoFilterEntry, VideoSnapshotClipboard, VideoSnapshotClipboardHandle, VideoSnapshotMode,
    build_video_context_menu, capture_video_snapshot, install_video_snapshot_clipboard,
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
pub use fullscreen::{
    FULLSCREEN_STRIP_BELOW_HEIGHT, FULLSCREEN_STRIP_OVER_HEIGHT, FullscreenAudioMenuModel,
    FullscreenFocusTarget, FullscreenHostAction, FullscreenLineBoxState, FullscreenMonitorInfo,
    FullscreenOnStartGuard, FullscreenStripButton, FullscreenStripMenuModel,
    FullscreenSubtitleLine, FullscreenToast, FullscreenTransition, VIDEO_VOLUME_MIN_STEP,
    VideoFullscreenView, VideoLinePresentation, format_monitor_menu_label, monitor_submenu_count,
};
pub use hud::{
    JumpToFieldState, RenderCostOverlayState, RenderCostSample, TransportIconDescriptor,
    build_transport_icons, format_video_timecode, parse_jump_target,
};
pub use source::{
    DummyVideoFrameSource, SUBTITLE_SURFACE_ID, VIDEO_SURFACE_ID, VideoFrameSource,
    VideoFrameSourceHandle, VideoMatrixChoice, VideoSourceMeta, install_video_frame_source,
};
pub use stage::StagePaintStats;
pub use view::{
    AspectChoice, PANEL_VIDEO, VideoPanelRegistration, VideoPanelView, ZoomPreset,
    register_video_panel,
};
