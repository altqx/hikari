#![forbid(unsafe_code)]

//! L3 GPUI Video panel hosting GPU YUV video + subtitle overlay surfaces, `VideoOverlayRegistry`
//! visual tools, `#1672` wheel resize & bar-less snap, and transport chrome.

pub mod accessories;
pub mod commands;
pub mod context_menu;
pub mod dummy_video_dialog;
pub mod fit;
pub mod hud;
pub mod source;
pub mod stage;
pub mod transport;
pub mod view;

pub use accessories::{VideoPanelAccessories, install_video_panel_accessories};
pub use commands::{
    ActiveVideoPanelHandle, active_video_panel, register_video_commands, set_active_video_panel,
    video_loaded,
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
    CHROME_HEIGHT, CHROME_WIDTH, DockVideoResizeSink, ResizeContext, VideoResizeSink,
    VideoResizeSinkHandle, VideoScrollSettings, compute_snapped_panel_size,
    compute_wheel_panel_size, install_video_resize_sink,
};
pub use hikari_video::follow::{
    LineSelectionTrigger, MoveToActiveLine, PlayAfterSelection, VideoFollowDecision,
    VideoFollowPlaySpan, VideoFollowPolicy,
};
pub use hikari_video::fullscreen::{FullscreenBarMode, FullscreenBarPosition, FullscreenMode};
pub use hikari_video::properties::{
    LayoutResMismatch, Resolution, ResolutionMismatchPrompt, VideoColour, VideoOpenAutoAction,
    VideoOpenPlan, VideoOpenPolicy, VideoOpenPrompt, VideoOpenWarning, VideoPropertyAction,
    apply_video_open_auto_actions, evaluate_video_open_checks, resolutions_same_shape,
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
    ANSWER_ASSOCIATION_COMMAND, AspectChoice, AssociationOfferPrompt, CANCEL_VIDEO_OPEN_COMMAND,
    FullscreenLeave, FullscreenSettings, InstalledSubtitleProviders, PANEL_VIDEO,
    PlaybackPlayerBackend, ProjectViewState, VideoFullscreenLeaveFn, VideoFullscreenLeaveHandler,
    VideoFullscreenOpener, VideoFullscreenOpenerFn, VideoFullscreenRoot, VideoIndexing,
    VideoPanelRegistration, VideoPanelView, ZoomPreset, install_video_fullscreen_leave_handler,
    install_video_fullscreen_opener, register_video_panel, resolve_playback_player,
    resolve_subtitle_provider, video_fullscreen_root, video_open_policy_from_settings,
};
