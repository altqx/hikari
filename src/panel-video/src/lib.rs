#![forbid(unsafe_code)]

//! L3 GPUI Video panel hosting GPU YUV video + subtitle overlay surfaces, `VideoOverlayRegistry`
//! visual tools, `#1672` wheel resize & bar-less snap, and transport chrome.

pub mod commands;
pub mod fit;
pub mod source;
pub mod stage;
pub mod view;

pub use commands::{
    ActiveVideoPanelHandle, active_video_panel, register_video_commands, set_active_video_panel,
};
pub use fit::{
    CHROME_BOTTOM_HEIGHT, CHROME_TOP_HEIGHT, DockVideoResizeSink, ResizeContext, VideoResizeSink,
    VideoResizeSinkHandle, VideoScrollSettings, compute_snapped_panel_size,
    compute_wheel_panel_size, install_video_resize_sink,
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
