use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    App, Global, VideoColorMatrix, VideoColorRange, VideoFrameData, VideoPixelFormat, VideoPlane,
    VideoSurfaceId, VideoUploads,
};
use hikari_seams::VideoViewport;
use hikari_video::overlay::RenderCost;

use crate::snapshot::{VideoSnapshot, VideoSnapshotMode};

/// Persistent GPU surface slot for the planar YCbCr video frame.
pub const VIDEO_SURFACE_ID: VideoSurfaceId = VideoSurfaceId(1);

/// Persistent GPU surface slot for the premultiplied RGBA subtitle overlay.
pub const SUBTITLE_SURFACE_ID: VideoSurfaceId = VideoSurfaceId(2);

/// Colour matrix override options selectable from the Video panel chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VideoMatrixChoice {
    #[default]
    Auto,
    Tv601,
    Pc601,
    Tv709,
    Pc709,
    Tv2020,
    Pc2020,
}

impl VideoMatrixChoice {
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::Tv601,
        Self::Pc601,
        Self::Tv709,
        Self::Pc709,
        Self::Tv2020,
        Self::Pc2020,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Tv601 => "TV.601",
            Self::Pc601 => "PC.601",
            Self::Tv709 => "TV.709",
            Self::Pc709 => "PC.709",
            Self::Tv2020 => "TV.2020",
            Self::Pc2020 => "PC.2020",
        }
    }

    pub const fn to_gpui(self) -> Option<(VideoColorMatrix, VideoColorRange)> {
        match self {
            Self::Auto => None,
            Self::Tv601 => Some((VideoColorMatrix::Bt601, VideoColorRange::Limited)),
            Self::Pc601 => Some((VideoColorMatrix::Bt601, VideoColorRange::Full)),
            Self::Tv709 => Some((VideoColorMatrix::Bt709, VideoColorRange::Limited)),
            Self::Pc709 => Some((VideoColorMatrix::Bt709, VideoColorRange::Full)),
            Self::Tv2020 => Some((VideoColorMatrix::Bt2020, VideoColorRange::Limited)),
            Self::Pc2020 => Some((VideoColorMatrix::Bt2020, VideoColorRange::Full)),
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Auto => Self::Tv601,
            Self::Tv601 => Self::Pc601,
            Self::Pc601 => Self::Tv709,
            Self::Tv709 => Self::Pc709,
            Self::Pc709 => Self::Tv2020,
            Self::Tv2020 => Self::Pc2020,
            Self::Pc2020 => Self::Auto,
        }
    }
}

/// Decoded video stream metadata exposed to the Video panel.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoSourceMeta {
    pub width: i32,
    pub height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub fps: f64,
    pub frame_count: i64,
    pub bit_depth: u8,
    pub matrix: VideoColorMatrix,
    pub range: VideoColorRange,
    pub path_label: String,
}

impl VideoSourceMeta {
    pub fn dummy(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            sar_num: 1,
            sar_den: 1,
            fps: 24_000.0 / 1_001.0,
            frame_count: 1000,
            bit_depth: 8,
            matrix: VideoColorMatrix::Bt709,
            range: VideoColorRange::Limited,
            path_label: String::new(),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0
    }

    /// Returns the display aspect ratio expressed as `height / width` (matching
    /// `hikari-video-panel-fit`), applying `sar_num / sar_den` and any user `override_w_over_h`.
    pub fn fit_aspect_height_over_width(&self, override_w_over_h: Option<f64>) -> Option<f64> {
        if !self.is_valid() {
            return None;
        }
        if let Some(ratio) = override_w_over_h
            && ratio.is_finite()
            && ratio > 0.0
        {
            return Some(1.0 / ratio);
        }
        let sar = if self.sar_num > 0 && self.sar_den > 0 {
            f64::from(self.sar_num) / f64::from(self.sar_den)
        } else {
            1.0
        };
        let display_w = f64::from(self.width) * sar;
        if !display_w.is_finite() || display_w <= 0.0 {
            return None;
        }
        Some(f64::from(self.height) / display_w)
    }
}

/// Thin presenter hook decoupling the L3 Video panel from L0/L1 decode and libass pipelines.
///
/// Implementations supply decoded planar YUV frames for [`VIDEO_SURFACE_ID`] and premultiplied
/// RGBA subtitle overlays for [`SUBTITLE_SURFACE_ID`]. Returning `None` from
/// [`Self::current_subtitle_overlay`] skips painting `SUBTITLE_SURFACE_ID` completely.
pub trait VideoFrameSource: Send + Sync + 'static {
    fn metadata(&self) -> Option<VideoSourceMeta>;

    fn current_video_frame(&self) -> Option<Arc<VideoFrameData>>;

    fn current_subtitle_overlay(&self) -> Option<Arc<VideoFrameData>>;

    /// Called when [`Self::current_subtitle_overlay`] is submitted to paint [`SUBTITLE_SURFACE_ID`].
    fn on_subtitle_overlay_painted(&self, _generation: u64) {}

    /// Called from `window.on_next_frame` with `MediaSessionEntity::position_us(now)`.
    /// Returns `true` when a new video or subtitle frame is ready to paint.
    fn poll_vsync(&self, _now: Instant, _pts_us: i64, _playing: bool) -> bool {
        false
    }

    /// Where the window that draws the next pictures wants them written. `None` for ordinary memory.
    fn use_window_memory(
        &self,
        _window_id: Option<gpui::WindowId>,
        _uploads: Option<Arc<dyn VideoUploads>>,
    ) {
    }

    /// Playback has been over for a while: what it keeps ready may go.
    fn rest(&self) {}

    /// The frame that could not be decoded, until the next seek or Play.
    fn failed_frame(&self) -> Option<i64> {
        None
    }

    /// Whether playback reached the end of the video, until the next seek or Play.
    fn ended(&self) -> bool {
        false
    }

    /// The frame the source last presented, for sources that play on their own clock.
    fn presented_frame(&self) -> Option<i64> {
        None
    }

    /// Why the graphics card does not decode this video while it plays, told once.
    fn take_fallback_reason(&self) -> Option<String> {
        None
    }

    /// Whether the picture of the last seek is still being decoded.
    fn is_seeking(&self) -> bool {
        false
    }

    /// Whether the picture that stands still waits for its newest subtitles, which
    /// [`Self::poll_vsync`] brings.
    fn is_drawing_subtitles(&self) -> bool {
        false
    }

    /// The frame's start time in ms on the source's own timeline.
    fn frame_time_ms(&self, _frame: i64) -> Option<i64> {
        None
    }

    /// What drawing the shown frame's subtitles cost; `None` without subtitles.
    fn subtitle_cost(&self) -> Option<RenderCost> {
        None
    }

    /// The shown frame as a picture; `None` while it plays or without a video.
    fn snapshot(&self, _mode: VideoSnapshotMode) -> Option<VideoSnapshot> {
        None
    }

    /// The next free name for a snapshot, beside the video file.
    fn next_snapshot_path(&self) -> Option<PathBuf> {
        None
    }

    fn on_seek_requested(&self, _frame: i64) {}

    /// No further seek came for a moment: the last one requested must be shown now.
    fn on_seek_settled(&self) {}

    fn on_play_pause_requested(&self) {}

    /// Sets an exclusive end bound in milliseconds for bounded span playback, or `None` to play on.
    fn set_play_end_ms(&self, _end_ms: Option<i64>) {}

    /// Current playback clock position in microseconds while playing on the source's own clock.
    fn playback_position_us(&self, _now: Instant) -> Option<i64> {
        None
    }

    fn on_stop_requested(&self) {}

    fn on_step_frame(&self, _delta: i64) {}

    fn on_volume_changed(&self, _volume: f32) {}

    fn on_aspect_override_changed(&self, _override_w_over_h: Option<f64>) {}

    fn on_color_matrix_changed(&self, _matrix: VideoMatrixChoice) {}

    fn on_viewport_changed(&self, _viewport: &VideoViewport) {}
}

/// GPUI global supplying the active [`VideoFrameSource`] to [`crate::VideoPanelView`].
pub struct VideoFrameSourceHandle(pub Arc<dyn VideoFrameSource>);

impl Global for VideoFrameSourceHandle {}

/// Installs `source` as the global [`VideoFrameSourceHandle`].
pub fn install_video_frame_source(source: Arc<dyn VideoFrameSource>, cx: &mut App) {
    cx.set_global(VideoFrameSourceHandle(source));
}

#[derive(Debug, Default)]
struct DummyState {
    meta: Option<VideoSourceMeta>,
    video_frame: Option<Arc<VideoFrameData>>,
    subtitle_frame: Option<Arc<VideoFrameData>>,
    generation: u64,
    subtitle_generation: u64,
    vsync_polls: usize,
    vsync_ready: bool,
    seeks: Vec<i64>,
    steps: Vec<i64>,
    play_pause_clicks: usize,
    stop_clicks: usize,
    last_volume: Option<f32>,
    last_aspect_override: Option<Option<f64>>,
    last_matrix: Option<VideoMatrixChoice>,
    last_viewport: Option<VideoViewport>,
}

/// Deterministic in-memory [`VideoFrameSource`] for headless GPUI tests and `overlay_drag` benches.
#[derive(Default)]
pub struct DummyVideoFrameSource {
    state: Mutex<DummyState>,
}

impl DummyVideoFrameSource {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn with_solid_frame(width: i32, height: i32) -> Self {
        let source = Self::default();
        source.set_solid_video(VideoSourceMeta::dummy(width, height), 64, 128, 128);
        source
    }

    pub fn with_meta(meta: VideoSourceMeta) -> Self {
        let source = Self::default();
        source.set_solid_video(meta, 64, 128, 128);
        source
    }

    pub fn set_solid_video(&self, meta: VideoSourceMeta, y: u8, u: u8, v: u8) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.generation = s.generation.saturating_add(1);
        let w = meta.width.max(2) as u32;
        let h = meta.height.max(2) as u32;
        let (cw, ch) = VideoPixelFormat::Yuv420p8.chroma_size(w, h);
        let frame = Arc::new(VideoFrameData {
            generation: s.generation,
            width: w,
            height: h,
            format: VideoPixelFormat::Yuv420p8,
            color_matrix: meta.matrix,
            color_range: meta.range,
            planes: [
                Some(VideoPlane {
                    bytes: vec![y; (w * h) as usize],
                    stride: w,
                }),
                Some(VideoPlane {
                    bytes: vec![u; (cw * ch) as usize],
                    stride: cw,
                }),
                Some(VideoPlane {
                    bytes: vec![v; (cw * ch) as usize],
                    stride: cw,
                }),
            ],
            upload: None,
            dirty_rect: None,
        });
        s.meta = Some(meta);
        s.video_frame = Some(frame);
    }

    /// Replaces the stored metadata and GPU video frame directly.
    pub fn set_video_frame(&self, meta: VideoSourceMeta, frame: Arc<VideoFrameData>) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.generation = s.generation.saturating_add(1).max(frame.generation);
        s.meta = Some(meta);
        s.video_frame = Some(frame);
    }

    pub fn clear_video(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.meta = None;
        s.video_frame = None;
        s.subtitle_frame = None;
    }

    pub fn set_subtitle_overlay(&self, width: u32, height: u32, dirty_rect: Option<[u32; 4]>) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.subtitle_generation = s.subtitle_generation.saturating_add(1);
        let w = width.max(1);
        let h = height.max(1);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        if rgba.len() >= 4 {
            rgba[0] = 0xff;
            rgba[1] = 0xff;
            rgba[2] = 0xff;
            rgba[3] = 0xff;
        }
        s.subtitle_frame = Some(Arc::new(VideoFrameData {
            generation: s.subtitle_generation,
            width: w,
            height: h,
            format: VideoPixelFormat::Rgba8Premul,
            color_matrix: VideoColorMatrix::Bt709,
            color_range: VideoColorRange::Full,
            planes: [
                Some(VideoPlane {
                    bytes: rgba,
                    stride: w * 4,
                }),
                None,
                None,
            ],
            upload: None,
            dirty_rect,
        }));
    }

    pub fn clear_subtitle_overlay(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.subtitle_frame = None;
    }

    pub fn set_vsync_ready(&self, ready: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .vsync_ready = ready;
    }

    pub fn vsync_polls(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .vsync_polls
    }

    pub fn seeks(&self) -> Vec<i64> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .seeks
            .clone()
    }

    pub fn steps(&self) -> Vec<i64> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .steps
            .clone()
    }

    pub fn play_pause_clicks(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .play_pause_clicks
    }

    pub fn stop_clicks(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop_clicks
    }

    pub fn last_volume(&self) -> Option<f32> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_volume
    }

    pub fn last_aspect_override(&self) -> Option<Option<f64>> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_aspect_override
    }

    pub fn last_matrix(&self) -> Option<VideoMatrixChoice> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_matrix
    }

    pub fn last_viewport(&self) -> Option<VideoViewport> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_viewport
    }
}

impl VideoFrameSource for DummyVideoFrameSource {
    fn metadata(&self) -> Option<VideoSourceMeta> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .meta
            .clone()
    }

    fn current_video_frame(&self) -> Option<Arc<VideoFrameData>> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .video_frame
            .clone()
    }

    fn current_subtitle_overlay(&self) -> Option<Arc<VideoFrameData>> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subtitle_frame
            .clone()
    }

    fn poll_vsync(&self, _now: Instant, _pts_us: i64, _playing: bool) -> bool {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.vsync_polls += 1;
        let ready = s.vsync_ready;
        s.vsync_ready = false;
        ready
    }

    fn on_seek_requested(&self, frame: i64) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .seeks
            .push(frame);
    }

    fn on_play_pause_requested(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .play_pause_clicks += 1;
    }

    fn on_stop_requested(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop_clicks += 1;
    }

    fn on_step_frame(&self, delta: i64) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .steps
            .push(delta);
    }

    fn on_volume_changed(&self, volume: f32) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_volume = Some(volume);
    }

    fn on_aspect_override_changed(&self, override_w_over_h: Option<f64>) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_aspect_override = Some(override_w_over_h);
    }

    fn on_color_matrix_changed(&self, matrix: VideoMatrixChoice) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_matrix = Some(matrix);
    }

    fn on_viewport_changed(&self, viewport: &VideoViewport) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_viewport = Some(*viewport);
    }
}
