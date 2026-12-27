use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Instant;

use crate::picture_memory::{WindowMemory, lent_upload};
use gpui::{
    VideoColorMatrix, VideoColorRange, VideoFrameData, VideoPixelFormat, VideoPlane, VideoUploads,
};
use hikari_audio_core::DisplayAudio;
use hikari_audio_panel::AudioOutputControl;
use hikari_panel_video::{
    SnapshotPicture, SnapshotPixels, VideoFrameSource, VideoMatrixChoice, VideoSnapshot,
    VideoSnapshotMode, VideoSourceMeta,
};
use hikari_seams::{
    MediaIndex, SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderCost, SubtitleRenderStatus,
    SubtitleRenderer, SubtitleRendererFactory, SubtitleSurface, Timecodes, VideoMetadata,
    VideoViewport,
};
use hikari_telemetry::FrameCounter;
use hikari_tools::AegisubFrameTimes;
use hikari_video::frame::{
    ColorRange, ColorSpace, CpuPlanes, FramePool, FrameStorage, LentMemory, PictureLender,
    PixelFormat, VideoDecodeError, VideoDecoder, VideoDecoderFactory, VideoFrame,
};
use hikari_video::overlay::{
    FontLease, OverlayFrame, OverlayPixels, OverlaySize, PixelRect, RenderCost, RenderError,
    RenderSnapshot, ScreenView, overlay_size_for,
};
use hikari_video::playback::VideoSession;
use hikari_video::properties::MatrixInput;
use hikari_video::seek::SeekThrottle;
use hikari_video::selection::LIBASS_PROVIDER;
use hikari_video::subtitle_render::SubtitleRendererPort;
use hikari_video::timing::LegacyTimebase;
use hikari_video::view_model::{
    SnapshotImage, next_snapshot_path, snapshot_image, subtitles_image,
};

const MAX_SUBTITLE_SURFACES: usize = 8;
const MAX_READY_OVERLAYS: usize = 16;
const MAX_GPUI_POOLED_PLANES: usize = 16;
const MAX_RETIRING_FRAMES: usize = 6;
const MAX_PENDING_SUBTITLE_BOUNDS: usize = 8;

struct SubtitleSurfaceSlot {
    bytes: Arc<Vec<u8>>,
    prev_dirty: Option<SubtitleDirtyRect>,
    overlay_generation: u64,
    width: u32,
    height: u32,
    stride: u32,
}

struct ReadyOverlaySurface {
    generation: u64,
    width: u32,
    height: u32,
    stride: u32,
    bytes: Vec<u8>,
    drawn_bounds: SubtitleDirtyRect,
}

struct RetiringSubtitle {
    overlay_generation: u64,
    frame: Arc<VideoFrameData>,
    drawn_bounds: Option<SubtitleDirtyRect>,
}

#[derive(Default)]
struct SubtitlePoolState {
    in_flight: VecDeque<SubtitleSurfaceSlot>,
    ready: VecDeque<ReadyOverlaySurface>,
    retiring: VecDeque<RetiringSubtitle>,
    last_overlay: Option<OverlayFrame>,
    last_drawn_bounds: Option<SubtitleDirtyRect>,
    last_config: Option<SubtitleRenderConfig>,
    handoff: bool,
    count_cost: bool,
    frame_times: FrameTimes,
    newest_overlay: Arc<AtomicU64>,
}

pub(crate) type FrameTimes = Arc<OnceLock<FrameCounter>>;

/// The settings that change how the subtitles are drawn over the video.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubtitleDrawing {
    /// Drawn at the size they have on the screen instead of the video's size.
    pub at_screen_size: bool,
    pub count_cost: bool,
}

impl SubtitlePoolState {
    fn new_handoff() -> Self {
        Self {
            handoff: true,
            ..Self::default()
        }
    }

    /// For the next renderer: the one before it may still be drawing into the pictures here.
    fn settings_only(&self) -> Self {
        Self {
            last_config: self.last_config.clone(),
            handoff: self.handoff,
            count_cost: self.count_cost,
            frame_times: Arc::clone(&self.frame_times),
            newest_overlay: Arc::clone(&self.newest_overlay),
            ..Self::default()
        }
    }

    fn clear(&mut self) {
        self.in_flight.clear();
        self.ready.clear();
        self.retiring.clear();
        self.last_overlay = None;
        self.last_drawn_bounds = None;
    }

    fn push_in_flight(&mut self, slot: SubtitleSurfaceSlot) {
        if self.in_flight.len() >= MAX_SUBTITLE_SURFACES {
            self.in_flight.pop_front();
        }
        self.in_flight.push_back(slot);
    }

    fn reclaim_retired(&mut self) {
        let mut idx = 0;
        while idx < self.retiring.len() {
            if Arc::strong_count(&self.retiring[idx].frame) == 1 {
                let retired = self.retiring.remove(idx).expect("valid retiring index");
                let width = retired.frame.width;
                let height = retired.frame.height;
                if let Ok(mut owned) = Arc::try_unwrap(retired.frame)
                    && let Some(plane) = owned.planes[0].take()
                {
                    self.push_in_flight(SubtitleSurfaceSlot {
                        bytes: Arc::new(plane.bytes),
                        prev_dirty: retired.drawn_bounds,
                        overlay_generation: retired.overlay_generation,
                        width,
                        height,
                        stride: plane.stride,
                    });
                }
            } else {
                idx += 1;
            }
        }
    }

    fn retire(
        &mut self,
        overlay_generation: u64,
        frame: Option<Arc<VideoFrameData>>,
        drawn_bounds: Option<SubtitleDirtyRect>,
    ) {
        if let Some(frame) = frame {
            if self.retiring.len() >= MAX_RETIRING_FRAMES {
                self.retiring.pop_front();
            }
            self.retiring.push_back(RetiringSubtitle {
                overlay_generation,
                frame,
                drawn_bounds,
            });
        }
        self.reclaim_retired();
    }

    fn take_surface(&mut self, needed: usize) -> (Vec<u8>, Option<SubtitleDirtyRect>) {
        self.reclaim_retired();
        let pos = self
            .in_flight
            .iter()
            .position(|slot| {
                slot.overlay_generation == 0
                    && Arc::strong_count(&slot.bytes) == 1
                    && slot.bytes.len() == needed
            })
            .or_else(|| {
                self.in_flight.iter().position(|slot| {
                    Arc::strong_count(&slot.bytes) == 1 && slot.bytes.len() == needed
                })
            });
        if let Some(pos) = pos {
            let slot = self.in_flight.remove(pos).expect("valid pool index");
            match Arc::try_unwrap(slot.bytes) {
                Ok(buf) => return (buf, slot.prev_dirty),
                Err(bytes) => {
                    self.in_flight
                        .push_back(SubtitleSurfaceSlot { bytes, ..slot });
                }
            }
        }
        (vec![0u8; needed], None)
    }

    fn return_surface(&mut self, bytes: Arc<Vec<u8>>, prev_dirty: Option<SubtitleDirtyRect>) {
        self.push_in_flight(SubtitleSurfaceSlot {
            bytes,
            prev_dirty,
            overlay_generation: 0,
            width: 0,
            height: 0,
            stride: 0,
        });
    }

    fn push_ready(&mut self, entry: ReadyOverlaySurface) {
        if self.ready.len() >= MAX_READY_OVERLAYS
            && let Some(stale) = self.ready.pop_front()
        {
            self.return_surface(Arc::new(stale.bytes), Some(stale.drawn_bounds));
        }
        self.ready.push_back(entry);
    }

    fn take_ready(&mut self, generation: u64) -> Option<ReadyOverlaySurface> {
        if let Some(pos) = self
            .ready
            .iter()
            .position(|entry| entry.generation == generation)
        {
            return self.ready.remove(pos);
        }
        if generation == 0 {
            return None;
        }
        if let Some(pos) = self
            .retiring
            .iter()
            .position(|entry| entry.overlay_generation == generation)
        {
            let drawn_bounds = self.retiring[pos].drawn_bounds?;
            let width = self.retiring[pos].frame.width;
            let height = self.retiring[pos].frame.height;
            let bytes_and_stride = if Arc::strong_count(&self.retiring[pos].frame) == 1 {
                let retired = self.retiring.remove(pos).expect("valid retiring index");
                match Arc::try_unwrap(retired.frame) {
                    Ok(mut owned) => owned.planes[0].take().map(|p| (p.bytes, p.stride)),
                    Err(frame) => {
                        let copy = frame.planes[0]
                            .as_ref()
                            .map(|p| (p.bytes.clone(), p.stride));
                        self.retiring.push_back(RetiringSubtitle {
                            overlay_generation: retired.overlay_generation,
                            frame,
                            drawn_bounds: retired.drawn_bounds,
                        });
                        copy
                    }
                }
            } else {
                self.retiring[pos].frame.planes[0]
                    .as_ref()
                    .map(|p| (p.bytes.clone(), p.stride))
            };
            return bytes_and_stride.map(|(bytes, stride)| ReadyOverlaySurface {
                generation,
                width,
                height,
                stride,
                bytes,
                drawn_bounds,
            });
        }
        let pos = self
            .in_flight
            .iter()
            .position(|slot| slot.overlay_generation == generation && slot.prev_dirty.is_some())?;
        let slot = self.in_flight.remove(pos).expect("valid in_flight index");
        let drawn_bounds = slot.prev_dirty?;
        let bytes = match Arc::try_unwrap(slot.bytes) {
            Ok(buf) => buf,
            Err(shared) => {
                let copy = (*shared).clone();
                self.in_flight.push_back(SubtitleSurfaceSlot {
                    bytes: shared,
                    ..slot
                });
                copy
            }
        };
        Some(ReadyOverlaySurface {
            generation,
            width: slot.width,
            height: slot.height,
            stride: slot.stride,
            bytes,
            drawn_bounds,
        })
    }

    fn copy_ready_bytes(&self, generation: u64) -> Option<Vec<u8>> {
        if let Some(entry) = self
            .ready
            .iter()
            .find(|entry| entry.generation == generation)
        {
            return Some(entry.bytes.clone());
        }
        if generation == 0 {
            return None;
        }
        if let Some(bytes) = self
            .retiring
            .iter()
            .find(|entry| entry.overlay_generation == generation)
            .and_then(|entry| entry.frame.planes[0].as_ref())
            .map(|plane| plane.bytes.clone())
        {
            return Some(bytes);
        }
        self.in_flight
            .iter()
            .find(|slot| slot.overlay_generation == generation)
            .map(|slot| (*slot.bytes).clone())
    }
}

#[derive(Default)]
struct GpuiPlanePool {
    free: VecDeque<Vec<u8>>,
    retiring: VecDeque<Arc<VideoFrameData>>,
}

impl GpuiPlanePool {
    fn reclaim_retired(&mut self) {
        let mut idx = 0;
        while idx < self.retiring.len() {
            if Arc::strong_count(&self.retiring[idx]) == 1 {
                let frame = self.retiring.remove(idx).expect("valid retiring index");
                if let Ok(owned) = Arc::try_unwrap(frame) {
                    for plane in owned.planes.into_iter().flatten() {
                        self.recycle_vec(plane.bytes);
                    }
                }
            } else {
                idx += 1;
            }
        }
    }

    fn retire(&mut self, frame: Option<Arc<VideoFrameData>>) {
        if let Some(frame) = frame {
            if self.retiring.len() >= MAX_RETIRING_FRAMES {
                self.retiring.pop_front();
            }
            self.retiring.push_back(frame);
        }
        self.reclaim_retired();
    }

    fn recycle_vec(&mut self, buf: Vec<u8>) {
        if buf.capacity() == 0 {
            return;
        }
        if self.free.len() >= MAX_GPUI_POOLED_PLANES {
            self.free.pop_front();
        }
        self.free.push_back(buf);
    }

    fn take_copy(&mut self, src: &[u8]) -> Vec<u8> {
        self.reclaim_retired();
        let needed = src.len();
        let max_cap = needed.saturating_mul(2).max(4096);
        if let Some(pos) = self
            .free
            .iter()
            .position(|b| b.capacity() >= needed && b.capacity() <= max_cap)
        {
            let mut buf = self.free.remove(pos).expect("valid plane pool index");
            buf.clear();
            buf.extend_from_slice(src);
            return buf;
        }
        src.to_vec()
    }

    fn clear(&mut self) {
        self.retiring.clear();
        self.free.clear();
    }
}

fn next_generation(newest: &AtomicU64) -> u64 {
    newest.fetch_add(1, Relaxed) + 1
}

struct SeamSubtitlePort {
    renderer: Box<dyn SubtitleRenderer>,
    pool: Arc<Mutex<SubtitlePoolState>>,
    width: u32,
    height: u32,
    storage_width: u32,
    storage_height: u32,
    system_fonts: bool,
    default_family: Option<String>,
    count_cost: bool,
    frame_times: FrameTimes,
    newest_overlay: Arc<AtomicU64>,
    generation: u64,
}

/// A renderer that draws as the video's own does and shares nothing with it.
pub(crate) fn separate_renderer(
    factory: &dyn SubtitleRendererFactory,
) -> Option<Box<dyn SubtitleRendererPort>> {
    let renderer = factory.create().ok()?;
    Some(Box::new(SeamSubtitlePort::new(renderer, Arc::default())))
}

impl SeamSubtitlePort {
    fn new(mut renderer: Box<dyn SubtitleRenderer>, pool: Arc<Mutex<SubtitlePoolState>>) -> Self {
        let (last_config, count_cost, frame_times, newest_overlay) = {
            let pool = pool.lock().unwrap_or_else(|e| e.into_inner());
            (
                pool.last_config.clone(),
                pool.count_cost,
                Arc::clone(&pool.frame_times),
                Arc::clone(&pool.newest_overlay),
            )
        };
        if let Some(cfg) = &last_config {
            let _ = renderer.configure(cfg);
        }
        Self {
            renderer,
            pool,
            width: 0,
            height: 0,
            storage_width: 0,
            storage_height: 0,
            system_fonts: last_config.as_ref().is_none_or(|c| c.system_fonts),
            default_family: last_config.and_then(|c| c.default_family),
            count_cost,
            frame_times,
            newest_overlay,
            generation: 0,
        }
    }

    fn render_timed(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        storage_width: i32,
        storage_height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        if width <= 0 || height <= 0 || storage_width <= 0 || storage_height <= 0 {
            return Err(RenderError::InvalidSize);
        }
        let w = width as u32;
        let h = height as u32;
        let sw = storage_width as u32;
        let sh = storage_height as u32;
        let stride = (w as usize)
            .checked_mul(4)
            .ok_or(RenderError::InvalidSize)?;
        let needed = stride
            .checked_mul(h as usize)
            .ok_or(RenderError::InvalidSize)?;
        if self.width != w
            || self.height != h
            || self.storage_width != sw
            || self.storage_height != sh
        {
            self.pool.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.width = w;
            self.height = h;
            self.storage_width = sw;
            self.storage_height = sh;
            let cfg = SubtitleRenderConfig {
                frame_width: w,
                frame_height: h,
                storage_width: sw,
                storage_height: sh,
                system_fonts: self.system_fonts,
                default_family: self.default_family.clone(),
                count_cost: self.count_cost,
                ..SubtitleRenderConfig::default()
            };
            self.renderer
                .configure(&cfg)
                .map_err(|_| RenderError::BackendFailure)?;
            self.pool
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_config = Some(cfg);
        }

        let (mut buf, buf_prev_dirty) = self
            .pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take_surface(needed);
        let mut surface = SubtitleSurface {
            width: w,
            height: h,
            stride_bytes: stride,
            rgba8_premul: &mut buf,
        };
        let started = Instant::now();
        let status = self
            .renderer
            .render_into(time_us / 1000, buf_prev_dirty, &mut surface)
            .map_err(|_| RenderError::BackendFailure)?;
        let milliseconds = started.elapsed().as_secs_f64() * 1_000.0;
        let uncounted = RenderCost {
            milliseconds,
            ..RenderCost::default()
        };

        match status {
            SubtitleRenderStatus::Empty { .. } => {
                let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
                pool.return_surface(Arc::new(buf), None);
                pool.last_overlay = None;
                pool.last_drawn_bounds = None;
                drop(pool);
                self.generation = next_generation(&self.newest_overlay);
                Ok(OverlayFrame {
                    width,
                    height,
                    stride,
                    pixels: OverlayPixels::default(),
                    x: 0,
                    y: 0,
                    whole_width: width,
                    whole_height: height,
                    changed: Vec::new(),
                    bounds: None,
                    empty: true,
                    generation: self.generation,
                    cost: uncounted,
                })
            }
            SubtitleRenderStatus::Unchanged => {
                let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
                pool.return_surface(Arc::new(buf), buf_prev_dirty);
                if let Some(prev) = &pool.last_overlay {
                    let mut same = prev.clone();
                    same.cost.milliseconds = milliseconds;
                    Ok(same)
                } else {
                    Ok(OverlayFrame {
                        width,
                        height,
                        stride,
                        pixels: OverlayPixels::default(),
                        x: 0,
                        y: 0,
                        whole_width: width,
                        whole_height: height,
                        changed: Vec::new(),
                        bounds: None,
                        empty: true,
                        generation: self.generation,
                        cost: uncounted,
                    })
                }
            }
            SubtitleRenderStatus::Rendered {
                drawn_bounds,
                upload_rect,
                cost,
                ..
            } => {
                let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
                let effective_upload = match pool.last_drawn_bounds {
                    Some(prev) => dirty_rect_unite(upload_rect, prev),
                    None => upload_rect,
                };
                pool.last_drawn_bounds = Some(drawn_bounds);
                self.generation = next_generation(&self.newest_overlay);
                let bounds_rect = dirty_to_pixel_rect(drawn_bounds);
                let upload_pixel_rect = dirty_to_pixel_rect(effective_upload);
                let pixels = if pool.handoff {
                    if !bounds_rect.is_empty() {
                        pool.push_ready(ReadyOverlaySurface {
                            generation: self.generation,
                            width: w,
                            height: h,
                            stride: stride as u32,
                            bytes: buf,
                            drawn_bounds,
                        });
                    } else {
                        pool.return_surface(Arc::new(buf), Some(drawn_bounds));
                    }
                    OverlayPixels::default()
                } else {
                    let arc = Arc::new(buf);
                    pool.return_surface(Arc::clone(&arc), Some(drawn_bounds));
                    OverlayPixels::from_arc(arc)
                };
                let frame = OverlayFrame {
                    width,
                    height,
                    stride,
                    pixels,
                    x: 0,
                    y: 0,
                    whole_width: width,
                    whole_height: height,
                    changed: vec![upload_pixel_rect],
                    bounds: (!bounds_rect.is_empty()).then_some(bounds_rect),
                    empty: bounds_rect.is_empty(),
                    generation: self.generation,
                    cost: cost.map_or(uncounted, |cost| counted_cost(milliseconds, cost)),
                };
                pool.last_overlay = Some(frame.clone());
                Ok(frame)
            }
        }
    }
}

impl SubtitleRendererPort for SeamSubtitlePort {
    fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        self.system_fonts = snapshot.system_fonts;
        self.default_family =
            (!snapshot.default_family.is_empty()).then_some(snapshot.default_family);
        self.renderer.clear_memory_fonts();
        for font in &snapshot.fonts {
            self.renderer.add_memory_font(&font.family, &font.bytes);
        }
        self.renderer
            .set_script(&snapshot.script)
            .map_err(|_| RenderError::BackendFailure)?;
        self.pool.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.width = 0;
        self.height = 0;
        self.generation = next_generation(&self.newest_overlay);
        Ok(self.generation)
    }

    fn render(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        self.render_scaled(time_us, width, height, width, height)
    }

    fn render_scaled(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        let frame = self.render_timed(time_us, width, height, video_width, video_height)?;
        if let Some(times) = self.frame_times.get() {
            times.frame_rendered(frame.cost.milliseconds);
        }
        Ok(frame)
    }
}

fn counted_cost(milliseconds: f64, counts: SubtitleRenderCost) -> RenderCost {
    let count = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    RenderCost {
        milliseconds: (milliseconds - counts.count_ms).max(0.0),
        count_milliseconds: counts.count_ms,
        counted: true,
        events: count(counts.events),
        images: count(counts.images),
        area: i64::try_from(counts.area).unwrap_or(i64::MAX),
        blurred: count(counts.blurred),
        vector_clips: count(counts.vector_clips),
    }
}

fn dirty_rect_unite(a: SubtitleDirtyRect, b: SubtitleDirtyRect) -> SubtitleDirtyRect {
    if a.width == 0 || a.height == 0 {
        return b;
    }
    if b.width == 0 || b.height == 0 {
        return a;
    }
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = a.x.saturating_add(a.width).max(b.x.saturating_add(b.width));
    let y1 =
        a.y.saturating_add(a.height)
            .max(b.y.saturating_add(b.height));
    SubtitleDirtyRect {
        x: x0,
        y: y0,
        width: x1.saturating_sub(x0),
        height: y1.saturating_sub(y0),
    }
}

fn dirty_to_pixel_rect(rect: SubtitleDirtyRect) -> PixelRect {
    PixelRect::new(
        rect.x as i32,
        rect.y as i32,
        rect.width as i32,
        rect.height as i32,
    )
}

fn color_space_to_gpui(cs: ColorSpace) -> VideoColorMatrix {
    match cs {
        ColorSpace::Bt601 | ColorSpace::Fcc | ColorSpace::Smpte240m => VideoColorMatrix::Bt601,
        ColorSpace::Bt2020 => VideoColorMatrix::Bt2020,
        ColorSpace::Bt709 | ColorSpace::Unspecified => VideoColorMatrix::Bt709,
    }
}

fn color_range_to_gpui(range: ColorRange) -> VideoColorRange {
    match range {
        ColorRange::Full => VideoColorRange::Full,
        ColorRange::Limited | ColorRange::Unspecified => VideoColorRange::Limited,
    }
}

fn effective_color(
    cs: ColorSpace,
    range: ColorRange,
    override_choice: VideoMatrixChoice,
) -> (VideoColorMatrix, VideoColorRange) {
    override_choice
        .to_gpui()
        .unwrap_or_else(|| (color_space_to_gpui(cs), color_range_to_gpui(range)))
}

fn cpu_planes_to_gpui(
    frame: &VideoFrame,
    mut cpu: CpuPlanes,
    generation: u64,
    matrix: VideoColorMatrix,
    range: VideoColorRange,
) -> Option<Arc<VideoFrameData>> {
    let mut plane_of = |idx: usize| -> Option<VideoPlane> {
        cpu.planes[idx].take().map(|p| VideoPlane {
            stride: p.stride as u32,
            bytes: Arc::unwrap_or_clone(p.bytes),
        })
    };
    let (format, planes) = match frame.format {
        PixelFormat::Yuv420p8 => (
            VideoPixelFormat::Yuv420p8,
            [plane_of(0), plane_of(1), plane_of(2)],
        ),
        PixelFormat::Yv12 => (
            VideoPixelFormat::Yuv420p8,
            [plane_of(0), plane_of(2), plane_of(1)],
        ),
        PixelFormat::Yuv422p8 => (
            VideoPixelFormat::Yuv422p8,
            [plane_of(0), plane_of(1), plane_of(2)],
        ),
        PixelFormat::Yuv444p8 => (
            VideoPixelFormat::Yuv444p8,
            [plane_of(0), plane_of(1), plane_of(2)],
        ),
        PixelFormat::Nv12 => (VideoPixelFormat::Nv12, [plane_of(0), plane_of(1), None]),
        PixelFormat::Nv21 => {
            let y = plane_of(0);
            let mut uv = plane_of(1)?;
            for pair in uv.bytes.as_chunks_mut::<2>().0 {
                pair.swap(0, 1);
            }
            (VideoPixelFormat::Nv12, [y, Some(uv), None])
        }
        PixelFormat::P010 | PixelFormat::P016 => {
            (VideoPixelFormat::P010Le, [plane_of(0), plane_of(1), None])
        }
        PixelFormat::Yuv420p10 => (
            VideoPixelFormat::Yuv420p10Le,
            [plane_of(0), plane_of(1), plane_of(2)],
        ),
        PixelFormat::Bgra8 => {
            let mut rgba = plane_of(0)?;
            for px in rgba.bytes.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            (VideoPixelFormat::Rgba8Premul, [Some(rgba), None, None])
        }
    };
    planes[0].as_ref()?;
    Some(Arc::new(VideoFrameData {
        generation,
        width: frame.width,
        height: frame.height,
        format,
        color_matrix: matrix,
        color_range: range,
        planes,
        upload: None,
        dirty_rect: None,
    }))
}

fn lent_picture_to_gpui(
    frame: &VideoFrame,
    memory: &dyn LentMemory,
    generation: u64,
    color_matrix: VideoColorMatrix,
    color_range: VideoColorRange,
) -> Option<Arc<VideoFrameData>> {
    let (format, upload) = lent_upload(memory, frame.format)?;
    Some(Arc::new(VideoFrameData {
        generation,
        width: frame.width,
        height: frame.height,
        format,
        color_matrix,
        color_range,
        planes: [None, None, None],
        upload: Some(upload),
        dirty_rect: None,
    }))
}

/// The app's renderers draw subtitles as RGBA; the snapshot functions take qt-final's BGRA.
fn bgra_overlay(overlay: OverlayFrame) -> OverlayFrame {
    let mut pixels = overlay.pixels.as_slice().to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    OverlayFrame {
        pixels: OverlayPixels::from_vec(pixels),
        ..overlay
    }
}

fn clamp_pixel_rect(rect: PixelRect, width: u32, height: u32) -> PixelRect {
    let w = width as i32;
    let h = height as i32;
    let x0 = rect.x.clamp(0, w);
    let y0 = rect.y.clamp(0, h);
    let x1 = rect.x.saturating_add(rect.width).clamp(x0, w);
    let y1 = rect.y.saturating_add(rect.height).clamp(y0, h);
    PixelRect::new(x0, y0, x1 - x0, y1 - y0)
}

#[derive(Debug, Default)]
struct SubtitleDirtyTracker {
    size: Option<(u32, u32)>,
    gpu_generation: Option<u64>,
    gpu_bounds: Option<PixelRect>,
    pending: VecDeque<(u64, PixelRect)>,
}

impl SubtitleDirtyTracker {
    fn reset(&mut self) {
        self.size = None;
        self.gpu_generation = None;
        self.gpu_bounds = None;
        self.pending.clear();
    }

    fn bounds_for(&self, generation: u64) -> Option<PixelRect> {
        if self.gpu_generation == Some(generation) {
            return self.gpu_bounds;
        }
        self.pending
            .iter()
            .rev()
            .find(|&&(g, _)| g == generation)
            .map(|&(_, bounds)| bounds)
    }

    fn record_pending(&mut self, generation: u64, bounds: PixelRect) {
        if self.pending.len() >= MAX_PENDING_SUBTITLE_BOUNDS {
            self.pending.pop_front();
        }
        self.pending.push_back((generation, bounds));
    }

    fn mark_painted(&mut self, generation: u64) -> bool {
        if self.gpu_generation == Some(generation) {
            return false;
        }
        let Some(pos) = self.pending.iter().position(|&(g, _)| g == generation) else {
            return !self.pending.is_empty();
        };
        let (_, bounds) = self.pending[pos];
        self.gpu_generation = Some(generation);
        self.gpu_bounds = Some(bounds);
        self.pending.drain(..=pos);
        !self.pending.is_empty()
    }

    fn on_empty(&mut self) {}

    fn next_dirty_rect(
        &mut self,
        generation: u64,
        width: u32,
        height: u32,
        drawn_bounds: Option<PixelRect>,
    ) -> Option<[u32; 4]> {
        let full = PixelRect::new(0, 0, width as i32, height as i32);
        let cur = drawn_bounds
            .map(|b| clamp_pixel_rect(b, width, height))
            .filter(|b| !b.is_empty());

        if self.size != Some((width, height)) {
            self.size = Some((width, height));
            self.gpu_generation = None;
            self.gpu_bounds = None;
            self.pending.clear();
            self.record_pending(generation, cur.unwrap_or(full));
            return None;
        }

        let Some(cur_rect) = cur else {
            self.record_pending(generation, full);
            return None;
        };

        let Some(on_gpu) = self.gpu_bounds else {
            self.record_pending(generation, cur_rect);
            return None;
        };

        let union = on_gpu.unite(cur_rect);
        self.record_pending(generation, cur_rect);
        if union.x <= 0
            && union.y <= 0
            && union.width >= width as i32
            && union.height >= height as i32
        {
            None
        } else {
            Some([
                union.x as u32,
                union.y as u32,
                union.width as u32,
                union.height as u32,
            ])
        }
    }
}

fn overlay_plane_to_gpui(
    width: u32,
    height: u32,
    stride: u32,
    bytes: Vec<u8>,
    generation: u64,
    dirty_rect: Option<[u32; 4]>,
) -> Arc<VideoFrameData> {
    Arc::new(VideoFrameData {
        generation,
        width,
        height,
        format: VideoPixelFormat::Rgba8Premul,
        color_matrix: VideoColorMatrix::Bt709,
        color_range: VideoColorRange::Full,
        planes: [Some(VideoPlane { bytes, stride }), None, None],
        upload: None,
        dirty_rect,
    })
}

fn overlay_to_gpui(
    overlay: &OverlayFrame,
    generation: u64,
    dirty_rect: Option<[u32; 4]>,
    pool: &mut GpuiPlanePool,
) -> Option<Arc<VideoFrameData>> {
    if overlay.empty || overlay.pixels.is_empty() || overlay.width <= 0 || overlay.height <= 0 {
        return None;
    }
    let w = overlay.width as u32;
    let h = overlay.height as u32;
    Some(overlay_plane_to_gpui(
        w,
        h,
        overlay.stride as u32,
        pool.take_copy(overlay.pixels.as_slice()),
        generation,
        dirty_rect,
    ))
}

pub const MAX_INTERVAL_SAMPLES: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaybackMetricsSnapshot {
    pub presented_frames: u64,
    pub dropped_frames: u64,
    pub sample_count: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub playing: bool,
    pub current_frame: i64,
}

#[derive(Debug, Default)]
struct PlaybackMetrics {
    presented_frames: u64,
    dropped_frames: u64,
    last_frame_index: Option<i64>,
    last_present_at: Option<Instant>,
    intervals_us: Vec<u64>,
    write_cursor: usize,
}

impl PlaybackMetrics {
    fn reset(&mut self) {
        self.presented_frames = 0;
        self.dropped_frames = 0;
        self.last_frame_index = None;
        self.last_present_at = None;
        self.intervals_us.clear();
        self.write_cursor = 0;
    }

    fn on_paused(&mut self) {
        self.last_present_at = None;
    }

    fn record_presented(&mut self, frame_index: i64, now: Instant) {
        self.presented_frames = self.presented_frames.saturating_add(1);
        if let Some(prev_idx) = self.last_frame_index
            && frame_index > prev_idx + 1
        {
            self.dropped_frames = self
                .dropped_frames
                .saturating_add((frame_index - prev_idx - 1) as u64);
        }
        self.last_frame_index = Some(frame_index);
        if let Some(prev_at) = self.last_present_at {
            let dt_us = now
                .saturating_duration_since(prev_at)
                .as_micros()
                .min(u64::MAX as u128) as u64;
            if self.intervals_us.len() < MAX_INTERVAL_SAMPLES {
                self.intervals_us.push(dt_us);
            } else {
                self.intervals_us[self.write_cursor] = dt_us;
                self.write_cursor = (self.write_cursor + 1) % MAX_INTERVAL_SAMPLES;
            }
        }
        self.last_present_at = Some(now);
    }

    fn snapshot(&self, playing: bool, current_frame: i64) -> PlaybackMetricsSnapshot {
        let mut sorted = self.intervals_us.clone();
        sorted.sort_unstable();
        let percentile_ms = |pct: f64| -> f64 {
            if sorted.is_empty() {
                return 0.0;
            }
            let idx = (((sorted.len() - 1) as f64) * pct).round() as usize;
            let ms = sorted[idx.min(sorted.len() - 1)] as f64 / 1000.0;
            if ms.is_finite() { ms } else { 0.0 }
        };
        PlaybackMetricsSnapshot {
            presented_frames: self.presented_frames,
            dropped_frames: self.dropped_frames,
            sample_count: sorted.len(),
            p50_ms: percentile_ms(0.50),
            p95_ms: percentile_ms(0.95),
            p99_ms: percentile_ms(0.99),
            playing,
            current_frame,
        }
    }
}

struct LiveState {
    session: VideoSession,
    screen: Option<ScreenView>,
    drawing: SubtitleDrawing,
    uses_libass: bool,
    renderer_attached: bool,
    path: Option<PathBuf>,
    path_label: String,
    index: Option<MediaIndex>,
    matrix_override: VideoMatrixChoice,
    aspect_override: Option<f64>,
    volume: f32,
    seek_throttle: SeekThrottle,
    frame_pool: FramePool,
    gpui_pool: GpuiPlanePool,
    shown_pictures: GpuiPlanePool,
    subtitle_pool: Arc<Mutex<SubtitlePoolState>>,
    video_generation: u64,
    last_presented_gen: u64,
    cached_video: Option<Arc<VideoFrameData>>,
    subtitle_generation: u64,
    last_overlay_gen: u64,
    cached_subtitle: Option<Arc<VideoFrameData>>,
    cached_subtitle_bounds: Option<SubtitleDirtyRect>,
    cached_subtitle_from_pool: bool,
    subtitle_dirty: SubtitleDirtyTracker,
    last_window_id: Option<gpui::WindowId>,
    cached_meta: Option<VideoSourceMeta>,
    last_polled_video_gen: u64,
    last_polled_sub_gen: u64,
    last_polled_seeking: bool,
    last_pts_us: Option<i64>,
    play_end_ms: Option<i64>,
    metrics: PlaybackMetrics,
}

impl LiveState {
    fn new(now: Instant) -> Self {
        Self {
            session: VideoSession::new(now),
            screen: None,
            drawing: SubtitleDrawing::default(),
            uses_libass: true,
            renderer_attached: false,
            path: None,
            path_label: String::new(),
            index: None,
            matrix_override: VideoMatrixChoice::Auto,
            aspect_override: None,
            volume: 1.0,
            seek_throttle: SeekThrottle::default(),
            frame_pool: FramePool::default(),
            gpui_pool: GpuiPlanePool::default(),
            shown_pictures: GpuiPlanePool::default(),
            subtitle_pool: Arc::new(Mutex::new(SubtitlePoolState::new_handoff())),
            video_generation: 0,
            last_presented_gen: 0,
            cached_video: None,
            subtitle_generation: 0,
            last_overlay_gen: 0,
            cached_subtitle: None,
            cached_subtitle_bounds: None,
            cached_subtitle_from_pool: false,
            subtitle_dirty: SubtitleDirtyTracker::default(),
            last_window_id: None,
            cached_meta: None,
            last_polled_video_gen: 0,
            last_polled_sub_gen: 0,
            last_polled_seeking: false,
            last_pts_us: None,
            play_end_ms: None,
            metrics: PlaybackMetrics::default(),
        }
    }

    fn ensure_renderer(&mut self, factory: &Arc<dyn SubtitleRendererFactory>) {
        if self.renderer_attached {
            return;
        }
        self.attach_renderer(factory);
    }

    fn attach_renderer(&mut self, factory: &Arc<dyn SubtitleRendererFactory>) -> bool {
        let Ok(renderer) = factory.create() else {
            return false;
        };
        self.subtitle_pool = {
            let before = self.subtitle_pool.lock().unwrap_or_else(|e| e.into_inner());
            Arc::new(Mutex::new(before.settings_only()))
        };
        self.session.set_renderer(Box::new(SeamSubtitlePort::new(
            renderer,
            Arc::clone(&self.subtitle_pool),
        )));
        self.renderer_attached = true;
        self.last_overlay_gen = 0;
        self.subtitle_dirty.reset();
        true
    }

    fn apply_screen(&mut self) {
        let at_screen_size = self.drawing.at_screen_size && self.uses_libass;
        self.session
            .set_screen_view(self.screen.filter(|_| at_screen_size));
    }

    fn finish_seek(&mut self, now: Instant) -> bool {
        let waiting = self.seek_throttle.waiting();
        let last = self.seek_throttle.release(now);
        let Some(frame) = last.filter(|_| waiting) else {
            return false;
        };
        let _ = self.session.seek_frame(frame, now);
        self.sync_cached_frames(false);
        true
    }

    fn playing_from(&self, now: Instant) -> Option<(i64, Option<i64>, f64)> {
        self.session.is_playing().then(|| {
            (
                self.session.clock().position_ms(now),
                self.play_end_ms,
                f64::from(self.volume),
            )
        })
    }

    fn shown_color(
        &self,
        space: ColorSpace,
        range: ColorRange,
    ) -> (VideoColorMatrix, VideoColorRange) {
        let (space, range) = self
            .session
            .player_colour()
            .map_or((space, range), |input| {
                (
                    ColorSpace::from_ffms(input.color_space),
                    ColorRange::from_ffms(input.color_range),
                )
            });
        effective_color(space, range, self.matrix_override)
    }

    fn refresh_meta(&mut self) {
        self.cached_meta = self.session.metadata().map(|meta| {
            let cs = ColorSpace::from_ffms(meta.color_space);
            let cr = ColorRange::from_ffms(meta.color_range);
            let (matrix, range) = self.shown_color(cs, cr);
            let fps = if meta.duration_ms > 0 && meta.frame_count > 0 {
                (meta.frame_count as f64) * 1000.0 / (meta.duration_ms as f64)
            } else {
                24_000.0 / 1_001.0
            };
            VideoSourceMeta {
                width: meta.width,
                height: meta.height,
                sar_num: meta.sar_num.max(1),
                sar_den: meta.sar_den.max(1),
                fps,
                frame_count: meta.frame_count,
                bit_depth: meta.bit_depth.clamp(8, 16) as u8,
                matrix,
                range,
                path_label: self.path_label.clone(),
            }
        });
    }

    fn show_presented_picture(&mut self) {
        let taken = self.session.take_picture();
        let Some(presented) = self.session.current_presented() else {
            return;
        };
        let frame = &presented.frame;
        let (matrix, range) = self.shown_color(frame.color_space, frame.color_range);
        let generation = self.video_generation.saturating_add(1);
        let picture = match &frame.storage {
            FrameStorage::Cpu(_) => taken,
            FrameStorage::Gpu(lease) => lease.download_cpu_planes(&mut self.frame_pool).ok(),
            FrameStorage::Lent(_) => None,
        };
        let shown = match (&frame.storage, picture) {
            (FrameStorage::Lent(memory), _) => {
                lent_picture_to_gpui(frame, &**memory, generation, matrix, range)
            }
            (_, Some(picture)) => cpu_planes_to_gpui(frame, picture, generation, matrix, range),
            (_, None) => return self.recolor_picture(),
        };
        self.video_generation = generation;
        let previous = std::mem::replace(&mut self.cached_video, shown);
        self.retire_picture(previous);
    }

    /// The same picture again, read with the colours that hold now.
    fn recolor_picture(&mut self) {
        let Some(shown) = self.cached_video.take() else {
            return;
        };
        let Some(presented) = self.session.current_presented() else {
            return;
        };
        let (color_matrix, color_range) =
            self.shown_color(presented.frame.color_space, presented.frame.color_range);
        self.video_generation = self.video_generation.saturating_add(1);
        self.cached_video = Some(Arc::new(VideoFrameData {
            generation: self.video_generation,
            width: shown.width,
            height: shown.height,
            format: shown.format,
            color_matrix,
            color_range,
            planes: shown.planes.each_ref().map(|plane| {
                plane.as_ref().map(|p| VideoPlane {
                    bytes: p.bytes.clone(),
                    stride: p.stride,
                })
            }),
            upload: shown.upload.clone(),
            dirty_rect: None,
        }));
        self.retire_picture(Some(shown));
    }

    /// Only playing borrows the window's memory: a picture that stays is read back.
    fn keep_picture(&mut self) {
        let Some(upload) = self.cached_video.as_ref().and_then(|v| v.upload.clone()) else {
            return;
        };
        let (Some(planes), Some(shown)) = (upload.read(), self.cached_video.take()) else {
            let _ = self
                .session
                .seek_frame(self.session.shown_frame(), Instant::now());
            return;
        };
        self.video_generation = self.video_generation.saturating_add(1);
        self.cached_video = Some(Arc::new(VideoFrameData {
            generation: self.video_generation,
            width: shown.width,
            height: shown.height,
            format: shown.format,
            color_matrix: shown.color_matrix,
            color_range: shown.color_range,
            planes,
            upload: None,
            dirty_rect: None,
        }));
        self.session.forget_presented_memory();
    }

    /// The decoder fills the memory of pictures that are no longer drawn.
    fn retire_picture(&mut self, picture: Option<Arc<VideoFrameData>>) {
        let cpu_picture = picture.filter(|frame| frame.upload.is_none());
        self.shown_pictures.retire(cpu_picture);
        self.session.give_back(self.shown_pictures.free.drain(..));
    }

    fn drop_pictures(&mut self) {
        self.cached_video = None;
        self.shown_pictures.clear();
    }

    fn retire_subtitle(&mut self, frame: Option<Arc<VideoFrameData>>, overlay_generation: u64) {
        let bounds = self.cached_subtitle_bounds.take();
        let from_pool = std::mem::replace(&mut self.cached_subtitle_from_pool, false);
        if from_pool {
            self.subtitle_pool
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retire(overlay_generation, frame, bounds);
        } else {
            self.gpui_pool.retire(frame);
        }
    }

    fn replace_cached_subtitle_dirty_rect(
        &mut self,
        new_generation: Option<u64>,
        dirty_rect: Option<[u32; 4]>,
    ) {
        let Some(existing) = self.cached_subtitle.take() else {
            return;
        };
        let generation = new_generation.unwrap_or(existing.generation);
        if existing.generation == generation && existing.dirty_rect == dirty_rect {
            self.cached_subtitle = Some(existing);
            return;
        }
        let updated = match Arc::try_unwrap(existing) {
            Ok(mut frame) => {
                frame.generation = generation;
                frame.dirty_rect = dirty_rect;
                Arc::new(frame)
            }
            Err(shared) => Arc::new(VideoFrameData {
                generation,
                width: shared.width,
                height: shared.height,
                format: shared.format,
                color_matrix: shared.color_matrix,
                color_range: shared.color_range,
                planes: shared.planes.each_ref().map(|plane| {
                    plane.as_ref().map(|p| VideoPlane {
                        bytes: p.bytes.clone(),
                        stride: p.stride,
                    })
                }),
                upload: shared.upload.clone(),
                dirty_rect,
            }),
        };
        self.cached_subtitle = Some(updated);
    }

    fn reset_subtitle_dirty_for_window(&mut self) {
        let existing_bounds = self
            .cached_subtitle
            .as_ref()
            .and_then(|frame| self.subtitle_dirty.bounds_for(frame.generation))
            .or_else(|| self.cached_subtitle_bounds.map(dirty_to_pixel_rect));
        let existing_size = self
            .cached_subtitle
            .as_ref()
            .map(|frame| (frame.width, frame.height));
        self.subtitle_dirty.reset();
        let Some((width, height)) = existing_size else {
            return;
        };
        self.subtitle_generation = self.subtitle_generation.saturating_add(1);
        let generation = self.subtitle_generation;
        self.subtitle_dirty
            .next_dirty_rect(generation, width, height, existing_bounds);
        self.replace_cached_subtitle_dirty_rect(Some(generation), None);
    }

    fn sync_cached_frames(&mut self, force_video_rebuild: bool) {
        let Some(presented) = self.session.current_presented() else {
            self.drop_pictures();
            let prev_s = self.cached_subtitle.take();
            let prev_gen = self.last_overlay_gen;
            if prev_s.is_some() {
                self.subtitle_generation = self.subtitle_generation.saturating_add(1);
            }
            self.last_overlay_gen = 0;
            self.retire_subtitle(prev_s, prev_gen);
            self.subtitle_dirty.on_empty();
            return;
        };
        let presented_gen = presented.generation;
        let new_picture = presented_gen != self.last_presented_gen;
        let overlay_clone = presented.overlay.clone();

        if new_picture {
            self.last_presented_gen = presented_gen;
            self.show_presented_picture();
        } else if force_video_rebuild {
            self.recolor_picture();
        }
        if !self.session.is_playing() {
            self.keep_picture();
        }

        match overlay_clone {
            Some(overlay) if !overlay.empty && overlay.width > 0 && overlay.height > 0 => {
                if overlay.generation != self.last_overlay_gen || self.cached_subtitle.is_none() {
                    let prev_s = self.cached_subtitle.take();
                    let had_subtitle = prev_s.is_some();
                    let prev_gen = self.last_overlay_gen;
                    self.retire_subtitle(prev_s, prev_gen);
                    let ready = self
                        .subtitle_pool
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take_ready(overlay.generation);
                    if let Some(ready) = ready {
                        self.subtitle_generation = self.subtitle_generation.saturating_add(1);
                        let dirty_rect = self.subtitle_dirty.next_dirty_rect(
                            self.subtitle_generation,
                            ready.width,
                            ready.height,
                            Some(dirty_to_pixel_rect(ready.drawn_bounds)),
                        );
                        self.last_overlay_gen = overlay.generation;
                        self.cached_subtitle_bounds = Some(ready.drawn_bounds);
                        self.cached_subtitle_from_pool = true;
                        self.cached_subtitle = Some(overlay_plane_to_gpui(
                            ready.width,
                            ready.height,
                            ready.stride,
                            ready.bytes,
                            self.subtitle_generation,
                            dirty_rect,
                        ));
                    } else if !overlay.pixels.is_empty() {
                        self.subtitle_generation = self.subtitle_generation.saturating_add(1);
                        let dirty_rect = self.subtitle_dirty.next_dirty_rect(
                            self.subtitle_generation,
                            overlay.width as u32,
                            overlay.height as u32,
                            overlay.bounds,
                        );
                        self.last_overlay_gen = overlay.generation;
                        self.cached_subtitle_bounds = None;
                        self.cached_subtitle_from_pool = false;
                        self.cached_subtitle = overlay_to_gpui(
                            &overlay,
                            self.subtitle_generation,
                            dirty_rect,
                            &mut self.gpui_pool,
                        );
                    } else {
                        if had_subtitle {
                            self.subtitle_generation = self.subtitle_generation.saturating_add(1);
                        }
                        self.last_overlay_gen = 0;
                        self.subtitle_dirty.on_empty();
                    }
                }
            }
            _ => {
                if let Some(prev_s) = self.cached_subtitle.take() {
                    let prev_gen = self.last_overlay_gen;
                    self.subtitle_generation = self.subtitle_generation.saturating_add(1);
                    self.last_overlay_gen = 0;
                    self.retire_subtitle(Some(prev_s), prev_gen);
                }
                self.subtitle_dirty.on_empty();
            }
        }
    }
}

/// L4 adapter bridging `hikari-video`'s `VideoSession` + L1 FFMS2/libass factories to
/// `hikari-panel-video`'s [`VideoFrameSource`] seam (single boundary for beta.8 `#1763` GPU textures).
pub struct LiveVideoFrameSource {
    decoder_factory: Arc<dyn VideoDecoderFactory>,
    subtitle_factory: Mutex<Arc<dyn SubtitleRendererFactory>>,
    subtitle_providers: Mutex<SubtitleProviders>,
    audio_output: Mutex<Option<VideoAudioOutput>>,
    window_memory: Arc<WindowMemory>,
    inner: Mutex<LiveState>,
}

struct VideoAudioOutput {
    control: Arc<dyn AudioOutputControl>,
    audio: Arc<Mutex<Option<Arc<DisplayAudio>>>>,
    played: Weak<DisplayAudio>,
    play: Option<u64>,
    heard: bool,
    interrupted: bool,
}

const AUDIO_DRIFT_SLEW_US: i64 = 2_000;
const AUDIO_DRIFT_SNAP_US: i64 = 15_000;
const AUDIO_MAX_SLEW_STEP_US: i64 = 1_500;
/// How far the sound may be behind after an interruption before it starts again at the video.
const AUDIO_CATCH_UP_US: i64 = 500_000;

impl VideoAudioOutput {
    fn play_from_ms(&mut self, ms: i64, end_ms: Option<i64>, volume: f64) {
        let Some(audio) = self.audio.lock().ok().and_then(|slot| slot.clone()) else {
            return;
        };
        self.played = Arc::downgrade(&audio);
        let rate = i64::from(audio.sample_rate());
        if rate <= 0 {
            return;
        }
        let start = ms.max(0).saturating_mul(rate) / 1000;
        let end = match end_ms {
            Some(end_ms) => (end_ms.max(0).saturating_mul(rate) / 1000).min(audio.sample_count()),
            None => audio.sample_count(),
        };
        let count = (end - start).max(0);
        self.heard = false;
        self.interrupted = false;
        if count > 0 {
            self.play = Some(self.control.play(start, count, volume, 1.0));
        } else {
            self.stop();
        }
    }

    fn stop(&mut self) {
        if let Some(play) = self.play.take()
            && self.control.current_play() == Some(play)
        {
            self.control.stop();
        }
    }

    fn has_unplayed_audio(&self) -> bool {
        self.audio.lock().is_ok_and(|slot| {
            slot.as_ref()
                .is_some_and(|audio| !std::ptr::eq(Arc::as_ptr(audio), self.played.as_ptr()))
        })
    }
}

struct SubtitleProviders {
    libass: Arc<dyn SubtitleRendererFactory>,
    external: Vec<(String, Arc<dyn SubtitleRendererFactory>)>,
    active: String,
}

impl LiveVideoFrameSource {
    pub fn new(
        decoder_factory: Arc<dyn VideoDecoderFactory>,
        subtitle_factory: Arc<dyn SubtitleRendererFactory>,
    ) -> Self {
        Self {
            decoder_factory,
            subtitle_factory: Mutex::new(Arc::clone(&subtitle_factory)),
            subtitle_providers: Mutex::new(SubtitleProviders {
                libass: subtitle_factory,
                external: Vec::new(),
                active: LIBASS_PROVIDER.to_owned(),
            }),
            audio_output: Mutex::new(None),
            window_memory: Arc::default(),
            inner: Mutex::new(LiveState::new(Instant::now())),
        }
    }

    pub(crate) fn report_frame_times(&self, frame_times: FrameTimes) {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut pool = s.subtitle_pool.lock().unwrap_or_else(|e| e.into_inner());
        pool.frame_times = frame_times;
    }

    /// Plays the loaded audio through `player` while the video plays.
    pub fn attach_audio_output(
        &self,
        control: Arc<dyn AudioOutputControl>,
        audio: Arc<Mutex<Option<Arc<DisplayAudio>>>>,
    ) {
        *self.audio_output.lock().unwrap_or_else(|e| e.into_inner()) = Some(VideoAudioOutput {
            control,
            audio,
            played: Weak::new(),
            play: None,
            heard: false,
            interrupted: false,
        });
    }

    /// Starts the sound of the playing video again, where the video is now.
    pub(crate) fn play_audio_again(&self) {
        let mut output = self.audio_output.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(output) = output.as_mut() {
            output.played = Weak::new();
        }
    }

    fn follow_with_audio(&self, playing_from: Option<(i64, Option<i64>, f64)>) {
        let mut output = self.audio_output.lock().unwrap_or_else(|e| e.into_inner());
        let Some(output) = output.as_mut() else {
            return;
        };
        match playing_from {
            Some((ms, end_ms, volume)) => output.play_from_ms(ms, end_ms, volume),
            None => output.stop(),
        }
    }

    fn move_audio_with(&self, playing_from: Option<(i64, Option<i64>, f64)>) {
        if playing_from.is_some() {
            self.follow_with_audio(playing_from);
        }
    }

    fn has_unplayed_audio(&self) -> bool {
        let output = self.audio_output.lock().unwrap_or_else(|e| e.into_inner());
        output
            .as_ref()
            .is_some_and(VideoAudioOutput::has_unplayed_audio)
    }

    /// The sound's position in microseconds, and whether the sound was interrupted before it.
    fn audio_master_us(&self) -> Option<(i64, bool)> {
        let mut output = self.audio_output.lock().unwrap_or_else(|e| e.into_inner());
        let output = output.as_mut()?;
        if output.play.is_none() || output.control.current_play() != output.play {
            return None;
        }
        let Some(us) = output.control.heard_position_us() else {
            output.interrupted |= output.heard;
            return None;
        };
        output.heard = true;
        Some((us, std::mem::take(&mut output.interrupted)))
    }

    /// The subtitle renderer the user picked.
    pub fn active_subtitle_factory(&self) -> Arc<dyn SubtitleRendererFactory> {
        Arc::clone(
            &self
                .subtitle_factory
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    pub fn active_subtitle_provider_name(&self) -> String {
        self.subtitle_providers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .clone()
    }

    /// Makes `factory` selectable as the subtitle renderer `name`.
    pub fn add_subtitle_provider(&self, name: &str, factory: Arc<dyn SubtitleRendererFactory>) {
        let mut providers = self
            .subtitle_providers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        providers.external.retain(|(n, _)| n != name);
        providers.external.push((name.to_owned(), factory));
    }

    /// Switches to the renderer `name`, replaying the open script and fonts into it; unknown
    /// names fall back to `libass`.
    pub fn select_subtitle_provider(&self, name: &str) -> bool {
        let (uses_libass, factory) = {
            let mut providers = self
                .subtitle_providers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (chosen, factory) = providers
                .external
                .iter()
                .find(|(n, _)| n == name)
                .map(|(n, f)| (n.clone(), Arc::clone(f)))
                .unwrap_or_else(|| (LIBASS_PROVIDER.to_owned(), Arc::clone(&providers.libass)));
            if providers.active == chosen {
                return false;
            }
            let uses_libass = chosen == LIBASS_PROVIDER;
            providers.active = chosen;
            (uses_libass, factory)
        };
        *self
            .subtitle_factory
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Arc::clone(&factory);
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.uses_libass = uses_libass;
        if !s.renderer_attached {
            return true;
        }
        let swapped = s.attach_renderer(&factory);
        s.apply_screen();
        s.sync_cached_frames(false);
        swapped
    }

    pub fn set_subtitle_drawing(&self, drawing: SubtitleDrawing) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if s.drawing == drawing {
            return;
        }
        let counting_changed = s.drawing.count_cost != drawing.count_cost;
        s.drawing = drawing;
        s.subtitle_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .count_cost = drawing.count_cost;
        if counting_changed && s.renderer_attached {
            s.attach_renderer(&self.active_subtitle_factory());
        }
        s.apply_screen();
        s.sync_cached_frames(false);
    }

    pub fn decoder_factory(&self) -> Arc<dyn VideoDecoderFactory> {
        Arc::clone(&self.decoder_factory)
    }

    /// Shows the video `decoder` opened from `path`.
    pub fn show_opened(
        &self,
        path: &Path,
        mut decoder: Box<dyn VideoDecoder>,
        now: Instant,
    ) -> Result<(), VideoDecodeError> {
        decoder.borrow_from(Arc::clone(&self.window_memory) as Arc<dyn PictureLender>);
        let label = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.ensure_renderer(&self.active_subtitle_factory());
        s.path = Some(path.to_path_buf());
        s.path_label = label;
        s.index = decoder.index().cloned();
        s.session.open_threaded_decoder(decoder, now)?;
        s.drop_pictures();
        s.last_pts_us = None;
        s.metrics.reset();
        s.refresh_meta();
        s.sync_cached_frames(true);
        Ok(())
    }

    #[cfg(test)]
    pub fn open_decoder(
        &self,
        mut decoder: Box<dyn VideoDecoder>,
        path_label: impl Into<String>,
        now: Instant,
    ) -> Result<(), VideoDecodeError> {
        decoder.borrow_from(Arc::clone(&self.window_memory) as Arc<dyn PictureLender>);
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.ensure_renderer(&self.active_subtitle_factory());
        s.path = None;
        s.path_label = path_label.into();
        s.session.open_decoder(decoder, now)?;
        s.drop_pictures();
        let _ = s.session.fill_lookahead();
        s.last_pts_us = None;
        s.metrics.reset();
        s.refresh_meta();
        s.sync_cached_frames(true);
        Ok(())
    }

    pub fn media_index(&self) -> Option<MediaIndex> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .index
            .clone()
    }

    /// The legacy timebase, the shown frame's time in ms and that frame, for timing commands.
    pub fn timing_snapshot(&self) -> Option<(LegacyTimebase, i32, i64)> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.metadata()?;
        let frame = s.session.current_frame();
        let tell_ms = s.session.frame_start_us(frame)? / 1_000;
        Some((
            s.session.legacy_timebase(),
            i32::try_from(tell_ms).unwrap_or(i32::MAX),
            frame,
        ))
    }

    pub fn timebase_parts(&self) -> Option<(Vec<i32>, f64)> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.metadata()?;
        Some(s.session.legacy_timebase_parts())
    }

    /// A line's first frame and the last frame before its end.
    pub fn line_frames(&self, start_ms: i64, end_ms: i64) -> Option<(i64, i64)> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let last_frame = s.session.frame_count() - 1;
        Some((
            s.session
                .frame_at_or_after_ms(start_ms)
                .unwrap_or(last_frame),
            s.session.frame_before_end_ms(end_ms).unwrap_or(0),
        ))
    }

    pub fn set_replaced_timecodes(&self, timecodes: Option<Timecodes>) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.set_replaced_timecodes(timecodes);
        s.sync_cached_frames(false);
    }

    pub fn frame_times(&self) -> Option<AegisubFrameTimes> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tc) = s.session.replaced_timecodes() {
            let starts = match tc {
                Timecodes::Vfr { pts_ms, .. } => pts_ms.clone(),
                Timecodes::Cfr { frame_count, .. } => (0..*frame_count)
                    .filter_map(|frame| tc.ms_at_frame(frame))
                    .collect(),
                Timecodes::None => Vec::new(),
            };
            return AegisubFrameTimes::from_frame_starts(starts);
        }
        s.session.metadata()?;
        let starts = s
            .session
            .legacy_timebase_parts()
            .0
            .into_iter()
            .map(i64::from)
            .collect();
        AegisubFrameTimes::from_frame_starts(starts)
    }

    pub(crate) fn has_video(&self) -> bool {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.metadata().is_some()
    }

    pub fn timeline_snapshot(
        &self,
    ) -> Option<(Option<PathBuf>, VideoMetadata, Timecodes, Vec<i32>)> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let meta = s.session.metadata()?;
        let own = s
            .session
            .timecodes()
            .filter(|tc| !matches!(tc, Timecodes::None));
        let timecodes = own.cloned().unwrap_or_else(|| {
            let fps_num = if meta.duration_ms > 0 && meta.frame_count > 0 {
                (meta.frame_count as f64 * 1_000_000.0 / meta.duration_ms as f64).round() as i64
            } else {
                24_000
            };
            let fps_den = if meta.duration_ms > 0 && meta.frame_count > 0 {
                1_000
            } else {
                1_001
            };
            Timecodes::cfr(fps_num.max(1), fps_den, meta.frame_count)
        });
        let keyframes = s
            .session
            .keyframes()
            .iter()
            .filter_map(|&k| i32::try_from(k).ok())
            .collect();
        Some((s.path.clone(), meta, timecodes, keyframes))
    }

    pub fn pixel_format(&self) -> Option<PixelFormat> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.current_presented().map(|p| p.frame.format)
    }

    pub fn metrics_snapshot(&self) -> PlaybackMetricsSnapshot {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.metrics
            .snapshot(s.session.is_playing(), s.session.current_frame())
    }

    #[allow(dead_code)]
    pub fn reset_metrics(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .metrics
            .reset();
    }

    #[allow(dead_code)]
    pub fn set_subtitles(&self, ass_bytes: Vec<u8>) -> Result<u64, String> {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.ensure_renderer(&self.active_subtitle_factory());
        s.subtitle_dirty.reset();
        let prepared = s.session.set_subtitles(ass_bytes);
        s.sync_cached_frames(false);
        prepared
    }

    /// Shows the video in the script's `YCbCr Matrix`.
    pub fn set_document_matrix(&self, matrix: &str) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if s.session.set_document_matrix(matrix).is_some() {
            s.refresh_meta();
            s.sync_cached_frames(true);
        }
    }

    /// The colour space and range the video is read with, when they differ from the file's own.
    pub fn input_matrix(&self) -> Option<MatrixInput> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.player_colour()
    }

    /// The fonts the subtitles are drawn with besides the installed ones.
    pub fn subtitle_fonts(&self) -> Vec<FontLease> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.fonts().to_vec()
    }

    pub fn set_fonts(&self, fonts: Vec<FontLease>) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.ensure_renderer(&self.active_subtitle_factory());
        s.subtitle_dirty.reset();
        s.session.set_fonts(fonts);
        s.sync_cached_frames(false);
    }

    /// The shown frame without subtitles, also while playing.
    pub fn shown_picture(&self) -> Option<VideoSnapshot> {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let index = s.session.shown_frame();
        let ordered = s.session.order_picture(index, false).ok()?;
        Some(VideoSnapshot::new(ordered.width, ordered.height, || {
            let frame = ordered.wait().map_err(|e| e.to_string())?;
            let SnapshotImage { width, height, rgb } = snapshot_image(&frame, None);
            Ok(SnapshotPicture {
                width,
                height,
                pixels: SnapshotPixels::Rgb(rgb),
            })
        }))
    }

    #[allow(dead_code)]
    pub fn path(&self) -> Option<PathBuf> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .path
            .clone()
    }

    pub fn close(&self, now: Instant) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.close(now);
        s.path = None;
        s.path_label.clear();
        s.index = None;
        s.cached_meta = None;
        s.drop_pictures();
        s.cached_subtitle = None;
        s.cached_subtitle_bounds = None;
        s.cached_subtitle_from_pool = false;
        s.subtitle_dirty.reset();
        s.gpui_pool.clear();
        s.subtitle_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        s.last_presented_gen = 0;
        s.last_overlay_gen = 0;
        s.last_window_id = None;
        s.last_pts_us = None;
        s.play_end_ms = None;
        s.metrics.reset();
        self.window_memory.free();
    }

    #[cfg(test)]
    pub(crate) fn current_frame_index(&self) -> i64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session
            .current_frame()
    }

    pub(crate) fn subtitle_provider(&self) -> String {
        let providers = self.subtitle_providers.lock();
        let providers = providers.unwrap_or_else(|e| e.into_inner());
        providers.active.clone()
    }

    /// Returns the subtitle renderer factory matching `name` (`"libass"` or an external provider like `"vsfiltermod"`).
    pub(crate) fn subtitle_factory_for(
        &self,
        name: &str,
    ) -> Option<Arc<dyn SubtitleRendererFactory>> {
        let providers = self
            .subtitle_providers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if name.eq_ignore_ascii_case(LIBASS_PROVIDER) {
            return Some(Arc::clone(&providers.libass));
        }
        let needle = name.to_ascii_lowercase();
        providers
            .external
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name) || n.to_ascii_lowercase().contains(&needle))
            .map(|(_, factory)| Arc::clone(factory))
    }

    /// The size the subtitles are drawn at, for the video that is open.
    pub(crate) fn overlay_size(&self) -> Option<OverlaySize> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let meta = s.cached_meta.as_ref()?;
        let at_screen_size = s.drawing.at_screen_size && s.uses_libass;
        let screen = s.screen.filter(|_| at_screen_size);
        Some(overlay_size_for(meta.width, meta.height, screen))
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session
            .is_playing()
    }

    #[cfg(test)]
    pub(crate) fn seek_at(&self, frame: i64, now: Instant) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(target) = s.seek_throttle.move_to(frame, now) {
            let _ = s.session.seek_frame(target, now);
            s.sync_cached_frames(false);
        }
    }
}

impl VideoFrameSource for LiveVideoFrameSource {
    fn metadata(&self) -> Option<VideoSourceMeta> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cached_meta
            .clone()
    }

    fn current_video_frame(&self) -> Option<Arc<VideoFrameData>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cached_video
            .clone()
    }

    fn current_subtitle_overlay(&self) -> Option<Arc<VideoFrameData>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cached_subtitle
            .clone()
    }

    fn on_subtitle_overlay_painted(&self, generation: u64) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if s.subtitle_dirty.mark_painted(generation) {
            s.replace_cached_subtitle_dirty_rect(None, None);
        }
    }

    fn poll_vsync(&self, now: Instant, pts_us: i64, playing: bool) -> bool {
        let audio_master_us = if playing {
            self.audio_master_us()
        } else {
            None
        };
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((audio_us, interrupted)) = audio_master_us {
            let video_us = s.session.clock().position_us(now);
            let delta = audio_us - video_us;
            if interrupted && video_us - audio_us > AUDIO_CATCH_UP_US {
                self.follow_with_audio(Some((
                    video_us / 1_000,
                    s.play_end_ms,
                    f64::from(s.volume),
                )));
            } else if delta.abs() > AUDIO_DRIFT_SNAP_US {
                s.session.sync_audio_master_us(audio_us, now);
            } else if delta.abs() > AUDIO_DRIFT_SLEW_US {
                let step = (delta / 4).clamp(-AUDIO_MAX_SLEW_STEP_US, AUDIO_MAX_SLEW_STEP_US);
                s.session.sync_audio_master_us(video_us + step, now);
            }
        }
        if playing && s.session.is_playing() && self.has_unplayed_audio() {
            let video_ms = s.session.clock().position_ms(now);
            self.follow_with_audio(Some((video_ms, s.play_end_ms, f64::from(s.volume))));
        }
        let had_ended = s.session.ended();
        let before_video_gen = s.video_generation;
        if let Some(target) = s.seek_throttle.tick(now) {
            let _ = s.session.seek_frame(target, now);
            self.move_audio_with(s.playing_from(now));
        }
        if playing {
            if !s.session.is_playing() && !s.session.ended() {
                let _ = s.session.play(now);
            }
            if let Ok(Some(_)) = s.session.on_vsync(now) {
                let _ = s.session.fill_lookahead();
            } else if s.session.failed_frame().is_none()
                && pts_us > 0
                && Some(pts_us) != s.last_pts_us
                && let Some(target) = s.session.frame_at_us(pts_us)
                && target != s.session.current_frame()
            {
                let _ = s.session.seek_frame(target, now);
            }
            s.last_pts_us = (pts_us > 0).then_some(pts_us);
        } else {
            if s.session.is_playing() {
                s.session.pause(now);
            }
            let _ = s.session.receive();
            s.last_pts_us = None;
            s.metrics.on_paused();
        }
        s.sync_cached_frames(false);
        if playing && s.video_generation != before_video_gen {
            let idx = s.session.current_frame();
            s.metrics.record_presented(idx, now);
        }
        let changed = s.video_generation != s.last_polled_video_gen
            || s.subtitle_generation != s.last_polled_sub_gen
            || s.session.is_seeking() != s.last_polled_seeking;
        s.last_polled_seeking = s.session.is_seeking();
        s.last_polled_video_gen = s.video_generation;
        s.last_polled_sub_gen = s.subtitle_generation;
        let ended = s.session.ended() && !had_ended;
        drop(s);
        if ended {
            self.follow_with_audio(None);
        }
        changed
    }

    fn use_window_memory(
        &self,
        window_id: Option<gpui::WindowId>,
        uploads: Option<Arc<dyn VideoUploads>>,
    ) {
        self.window_memory.use_window(uploads);
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let prev = s.last_window_id;
        if let Some(next) = window_id {
            s.last_window_id = Some(next);
            if prev.is_some_and(|prev| prev != next) {
                s.reset_subtitle_dirty_for_window();
            }
        }
    }

    fn rest(&self) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !s.session.is_playing() {
            s.sync_cached_frames(false);
            s.session.rest();
            self.window_memory.free();
        }
    }

    fn ended(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session
            .ended()
    }

    fn failed_frame(&self) -> Option<i64> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.failed_frame()
    }

    fn presented_frame(&self) -> Option<i64> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.metadata().map(|_| s.session.shown_frame())
    }

    fn take_fallback_reason(&self) -> Option<String> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.take_fallback_reason()
    }

    fn is_seeking(&self) -> bool {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.is_seeking()
    }

    fn is_drawing_subtitles(&self) -> bool {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.is_drawing_subtitles()
    }

    fn frame_time_ms(&self, frame: i64) -> Option<i64> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session.frame_start_us(frame).map(|us| us / 1_000)
    }

    fn subtitle_cost(&self) -> Option<RenderCost> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let overlay = s.session.current_presented()?.overlay.as_ref()?;
        Some(overlay.cost)
    }

    fn snapshot(&self, mode: VideoSnapshotMode) -> Option<VideoSnapshot> {
        let (mut ordered, subtitle_pool, fallback_overlay) = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if s.session.is_playing() {
                return None;
            }
            let index = s.session.current_frame();
            let ordered = s
                .session
                .order_picture(index, mode != VideoSnapshotMode::RawVideo)
                .ok()?;
            let fallback = s
                .cached_subtitle
                .as_ref()
                .map(|frame| (s.last_overlay_gen, Arc::clone(frame)));
            (ordered, Arc::clone(&s.subtitle_pool), fallback)
        };
        let (width, height) = (ordered.width, ordered.height);
        Some(VideoSnapshot::new(width, height, move || {
            let overlay =
                ordered
                    .overlay()
                    .filter(|overlay| !overlay.empty)
                    .and_then(|mut overlay| {
                        if overlay.pixels.is_empty() {
                            let bytes = subtitle_pool
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .copy_ready_bytes(overlay.generation)
                                .or_else(|| {
                                    fallback_overlay
                                        .as_ref()
                                        .filter(|(generation, _)| *generation == overlay.generation)
                                        .and_then(|(_, frame)| frame.planes[0].as_ref())
                                        .map(|plane| plane.bytes.clone())
                                })?;
                            overlay.pixels = OverlayPixels::from_vec(bytes);
                        }
                        Some(bgra_overlay(overlay))
                    });
            if mode == VideoSnapshotMode::SubtitlesOnly {
                let blank = || vec![0; width as usize * height as usize * 4];
                let rgba = overlay.map_or_else(blank, |o| subtitles_image(&o).rgba);
                return Ok(SnapshotPicture {
                    width,
                    height,
                    pixels: SnapshotPixels::Rgba(rgba),
                });
            }
            let frame = ordered.wait().map_err(|e| e.to_string())?;
            let SnapshotImage { width, height, rgb } = snapshot_image(&frame, overlay.as_ref());
            Ok(SnapshotPicture {
                width,
                height,
                pixels: SnapshotPixels::Rgb(rgb),
            })
        }))
    }

    fn next_snapshot_path(&self) -> Option<PathBuf> {
        let video = self.path()?;
        let (timebase, _, frame) = self.timing_snapshot()?;
        let names: Vec<String> = std::fs::read_dir(video.parent()?)
            .ok()?
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let ms = timebase.ms_at(i32::try_from(frame).ok()?);
        let path = next_snapshot_path(&video.to_string_lossy(), &names, ms, |path| {
            Path::new(path).exists()
        });
        Some(PathBuf::from(path))
    }

    fn on_seek_requested(&self, frame: i64) {
        let now = Instant::now();
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(target) = s.seek_throttle.move_to(frame, now) {
            let _ = s.session.seek_frame(target, now);
            s.sync_cached_frames(false);
            self.move_audio_with(s.playing_from(now));
        }
    }

    fn on_seek_settled(&self) {
        let now = Instant::now();
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if s.finish_seek(now) {
            self.move_audio_with(s.playing_from(now));
        }
    }

    fn on_play_pause_requested(&self) {
        let now = Instant::now();
        let playing_from_ms = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            s.finish_seek(now);
            if s.session.is_playing() {
                s.session.pause(now);
                s.last_pts_us = None;
                s.metrics.on_paused();
                None
            } else {
                let _ = s.session.play(now);
                s.playing_from(now)
            }
        };
        self.follow_with_audio(playing_from_ms);
    }

    fn set_play_end_ms(&self, end_ms: Option<i64>) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .play_end_ms = end_ms;
    }

    fn playback_position_us(&self, now: Instant) -> Option<i64> {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.session
            .is_playing()
            .then(|| s.session.clock().position_us(now))
    }

    fn on_stop_requested(&self) {
        self.follow_with_audio(None);
        let now = Instant::now();
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.play_end_ms = None;
        s.finish_seek(now);
        s.session.pause(now);
        s.last_pts_us = None;
        s.metrics.on_paused();
        let _ = s.session.seek_frame(0, now);
        s.sync_cached_frames(false);
    }

    fn on_step_frame(&self, delta: i64) {
        let now = Instant::now();
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.finish_seek(now);
        let _ = s.session.step_frames(delta, now);
        s.sync_cached_frames(false);
    }

    fn on_volume_changed(&self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        let playing = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            s.volume = volume;
            s.session.is_playing()
        };
        if playing
            && let Some(output) = self
                .audio_output
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
        {
            output.control.set_volume(f64::from(volume));
        }
    }

    fn on_aspect_override_changed(&self, override_w_over_h: Option<f64>) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.aspect_override = override_w_over_h;
    }

    fn on_color_matrix_changed(&self, matrix: VideoMatrixChoice) {
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if s.matrix_override != matrix {
            s.matrix_override = matrix;
            s.refresh_meta();
            s.sync_cached_frames(true);
        }
    }

    fn on_viewport_changed(&self, viewport: &VideoViewport) {
        if !viewport.image_rect.width.is_finite() || !viewport.image_rect.height.is_finite() {
            return;
        }
        let w = viewport.image_rect.width.round() as i32;
        let h = viewport.image_rect.height.round() as i32;
        if w <= 0 || h <= 0 {
            return;
        }
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let next = ScreenView {
            width: w,
            height: h,
            visible: PixelRect::new(0, 0, w, h),
        };
        s.screen = Some(next);
        if s.drawing.at_screen_size && s.uses_libass {
            s.apply_screen();
            s.sync_cached_frames(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use gpui::VideoUpload;
    use hikari_seams::{
        FontDiagnostic, ServiceError, SubtitleAtlas, SubtitleAtlasStatus, SubtitleRenderCost,
        Timecodes, VideoMetadata,
    };
    use hikari_video::frame::{
        ChromaLocation, ColorPrimaries, ColorTransfer, GpuFrameLease, GpuSurfaceInfo,
        GpuTextureKind, Loan, PlaneBuffer,
    };
    use hikari_video::sources::DummyVideoDecoder;

    use super::*;

    struct FakeDecoder {
        meta: VideoMetadata,
        timecodes: Timecodes,
        keyframes: Vec<i64>,
        use_gpu: bool,
        bad_frame: Option<i64>,
        lender: Option<Arc<dyn PictureLender>>,
        decoded: Arc<Mutex<Vec<i64>>>,
    }

    impl FakeDecoder {
        fn new(frame_count: i64, use_gpu: bool) -> Self {
            let meta = VideoMetadata {
                width: 16,
                height: 8,
                sar_num: 1,
                sar_den: 1,
                aspect_override: None,
                color_space: ColorSpace::Bt709.to_ffms(),
                color_range: ColorRange::Limited.to_ffms(),
                primaries: 1,
                transfer: 1,
                bit_depth: 8,
                frame_count,
                duration_ms: frame_count * 40,
            };
            let timecodes = Timecodes::cfr(25, 1, frame_count);
            Self {
                meta,
                timecodes,
                keyframes: vec![0, 10],
                use_gpu,
                lender: None,
                bad_frame: None,
                decoded: Arc::default(),
            }
        }
    }

    #[derive(Debug)]
    struct FakeGpuLease {
        info: GpuSurfaceInfo,
        fill_y: u8,
    }

    impl GpuFrameLease for FakeGpuLease {
        fn info(&self) -> GpuSurfaceInfo {
            self.info
        }

        fn as_any(&self) -> &(dyn Any + Send + Sync) {
            self
        }

        fn download_cpu_planes(&self, pool: &mut FramePool) -> Result<CpuPlanes, VideoDecodeError> {
            let w = self.info.coded_width;
            let h = self.info.coded_height;
            let mut y = pool.take((w * h) as usize);
            y.fill(self.fill_y);
            let mut u = pool.take(((w / 2) * (h / 2)) as usize);
            u.fill(128);
            let mut v = pool.take(((w / 2) * (h / 2)) as usize);
            v.fill(128);
            Ok(CpuPlanes {
                planes: [
                    Some(PlaneBuffer {
                        bytes: Arc::new(y),
                        stride: w as usize,
                        width: w,
                        height: h,
                    }),
                    Some(PlaneBuffer {
                        bytes: Arc::new(u),
                        stride: (w / 2) as usize,
                        width: w / 2,
                        height: h / 2,
                    }),
                    Some(PlaneBuffer {
                        bytes: Arc::new(v),
                        stride: (w / 2) as usize,
                        width: w / 2,
                        height: h / 2,
                    }),
                ],
            })
        }
    }

    impl VideoDecoder for FakeDecoder {
        fn metadata(&self) -> VideoMetadata {
            self.meta
        }

        fn timecodes(&self) -> &Timecodes {
            &self.timecodes
        }

        fn keyframes(&self) -> &[i64] {
            &self.keyframes
        }

        fn decode_frame(
            &mut self,
            frame: i64,
            pool: &mut FramePool,
        ) -> Result<VideoFrame, VideoDecodeError> {
            if self.bad_frame == Some(frame) {
                return Err(VideoDecodeError::Backend("damaged".to_owned()));
            }
            self.decoded.lock().unwrap().push(frame);
            let w = self.meta.width as u32;
            let h = self.meta.height as u32;
            let fill = (frame.rem_euclid(200) + 20) as u8;
            let format = PixelFormat::Yuv420p8;
            let lent = self.lender.as_ref().map(|l| l.lend(format, w, h));
            let storage = if let Some(Loan::Memory(mut memory)) = lent {
                for (plane, fill) in memory.planes_mut().into_iter().zip([fill, 128, 128]) {
                    plane.expect("three planes").0.fill(fill);
                }
                FrameStorage::Lent(Arc::from(memory))
            } else if self.use_gpu {
                FrameStorage::Gpu(Arc::new(FakeGpuLease {
                    info: GpuSurfaceInfo {
                        kind: GpuTextureKind::DmaBuf,
                        coded_width: w,
                        coded_height: h,
                        crop_origin: (0, 0),
                        plane_count: 3,
                        adapter_id: Some(0),
                        byte_estimate: (w * h * 3 / 2) as usize,
                    },
                    fill_y: fill,
                }))
            } else {
                let mut y = pool.take((w * h) as usize);
                y.fill(fill);
                let mut u = pool.take(((w / 2) * (h / 2)) as usize);
                u.fill(128);
                let mut v = pool.take(((w / 2) * (h / 2)) as usize);
                v.fill(128);
                FrameStorage::Cpu(CpuPlanes {
                    planes: [
                        Some(PlaneBuffer {
                            bytes: Arc::new(y),
                            stride: w as usize,
                            width: w,
                            height: h,
                        }),
                        Some(PlaneBuffer {
                            bytes: Arc::new(u),
                            stride: (w / 2) as usize,
                            width: w / 2,
                            height: h / 2,
                        }),
                        Some(PlaneBuffer {
                            bytes: Arc::new(v),
                            stride: (w / 2) as usize,
                            width: w / 2,
                            height: h / 2,
                        }),
                    ],
                })
            };
            Ok(VideoFrame {
                index: frame,
                pts_us: frame * 40_000,
                width: w,
                height: h,
                sar_num: 1,
                sar_den: 1,
                format: PixelFormat::Yuv420p8,
                color_space: ColorSpace::Bt709,
                color_range: ColorRange::Limited,
                chroma_location: ChromaLocation::Left,
                color_primaries: ColorPrimaries::Bt709,
                color_transfer: ColorTransfer::Bt709,
                bit_depth: 8,
                storage,
            })
        }

        fn borrow_from(&mut self, lender: Arc<dyn PictureLender>) {
            self.lender = Some(lender);
        }

        fn decode_bgra(
            &mut self,
            _frame: i64,
            _out: &mut Vec<u8>,
        ) -> Result<(u32, u32, usize), VideoDecodeError> {
            Err(VideoDecodeError::UnsupportedFormat(
                "bgra unused".to_owned(),
            ))
        }
    }

    const FAKE_UPLOADS: usize = 4;

    #[derive(Debug, Default)]
    struct FakeUploads {
        out: Arc<AtomicUsize>,
        cleared: AtomicBool,
    }

    #[derive(Debug)]
    struct FakeUpload {
        luma: Vec<u8>,
        chroma: [Vec<u8>; 2],
        width: u32,
        out: Arc<AtomicUsize>,
    }

    impl VideoUploads for FakeUploads {
        fn take(
            &self,
            format: VideoPixelFormat,
            width: u32,
            height: u32,
        ) -> Option<Box<dyn VideoUpload>> {
            assert_eq!(format, VideoPixelFormat::Yuv420p8);
            if self.out.load(Ordering::SeqCst) == FAKE_UPLOADS {
                return None;
            }
            self.out.fetch_add(1, Ordering::SeqCst);
            let luma = vec![0; (width * height) as usize];
            let chroma = vec![0; luma.len() / 4];
            Some(Box::new(FakeUpload {
                luma,
                chroma: [chroma.clone(), chroma],
                width,
                out: Arc::clone(&self.out),
            }))
        }

        fn clear(&self) {
            self.cleared.store(true, Ordering::SeqCst);
        }
    }

    impl VideoUpload for FakeUpload {
        fn planes_mut(&mut self) -> [Option<(&mut [u8], u32)>; 3] {
            let [u, v] = &mut self.chroma;
            [
                Some((&mut self.luma, self.width)),
                Some((u, self.width / 2)),
                Some((v, self.width / 2)),
            ]
        }

        fn read(&self) -> Option<[Option<VideoPlane>; 3]> {
            let plane = |bytes: &Vec<u8>, stride| {
                Some(VideoPlane {
                    bytes: bytes.clone(),
                    stride,
                })
            };
            let [u, v] = &self.chroma;
            Some([
                plane(&self.luma, self.width),
                plane(u, self.width / 2),
                plane(v, self.width / 2),
            ])
        }
    }

    impl Drop for FakeUpload {
        fn drop(&mut self) {
            self.out.fetch_sub(1, Ordering::SeqCst);
        }
    }

    struct UnusedDecoderFactory;

    impl VideoDecoderFactory for UnusedDecoderFactory {
        fn open(&self, _path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            Err(VideoDecodeError::NotOpen)
        }
    }

    const REFUSED_SCRIPT: &[u8] = b"1\n00:00:00,000 --> 00:00:01,000\nSRT\n";

    struct FakeSubtitleRenderer {
        script_loaded: bool,
        renders: Arc<AtomicUsize>,
    }

    impl SubtitleRenderer for FakeSubtitleRenderer {
        fn configure(&mut self, _cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
            Ok(())
        }

        fn add_memory_font(&mut self, _name: &str, _bytes: &Arc<[u8]>) {}

        fn clear_memory_fonts(&mut self) {}

        fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError> {
            if ass_bytes == REFUSED_SCRIPT {
                return Err(ServiceError::unsupported("refused"));
            }
            self.script_loaded = !ass_bytes.is_empty();
            Ok(())
        }

        fn render_into(
            &mut self,
            pts_ms: i64,
            _prev_dirty: Option<SubtitleDirtyRect>,
            surface: &mut SubtitleSurface<'_>,
        ) -> Result<SubtitleRenderStatus, ServiceError> {
            let render = self.renders.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(last) = surface.rgba8_premul.last_mut() {
                *last = render as u8;
            }
            if !self.script_loaded || pts_ms >= 200 {
                return Ok(SubtitleRenderStatus::Empty { cleared_rect: None });
            }
            if pts_ms == 40 {
                return Ok(SubtitleRenderStatus::Unchanged);
            }
            if surface.rgba8_premul.len() >= 4 {
                surface.rgba8_premul[0] = 0xff;
                surface.rgba8_premul[1] = 0x80;
                surface.rgba8_premul[2] = 0x20;
                surface.rgba8_premul[3] = 0xff;
            }
            let rect = SubtitleDirtyRect {
                x: 2,
                y: 1,
                width: 6,
                height: 4,
            };
            Ok(SubtitleRenderStatus::Rendered {
                drawn_bounds: rect,
                upload_rect: rect,
                image_count: 1,
                cost: Some(SubtitleRenderCost::default()),
            })
        }

        fn render_atlas_into(
            &mut self,
            _pts_ms: i64,
            _atlas: &mut SubtitleAtlas,
        ) -> Result<SubtitleAtlasStatus, ServiceError> {
            Err(ServiceError::unsupported("unused"))
        }

        fn font_diagnostics(&self, _out: &mut Vec<FontDiagnostic>) {}
    }

    struct FakeSubtitleFactory {
        renders: Arc<AtomicUsize>,
    }

    impl SubtitleRendererFactory for FakeSubtitleFactory {
        fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
            Ok(Box::new(FakeSubtitleRenderer {
                script_loaded: false,
                renders: Arc::clone(&self.renders),
            }))
        }
    }

    #[test]
    fn live_source_bridges_planar_video_subtitles_matrix_and_empty_skip() {
        let renders = Arc::new(AtomicUsize::new(0));
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::clone(&renders),
            }),
        );
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(20, false)), "sample.mkv", t0)
            .expect("open decoder");

        let meta = source.metadata().expect("metadata");
        assert_eq!((meta.width, meta.height, meta.frame_count), (16, 8, 20));
        assert_eq!(meta.matrix, VideoColorMatrix::Bt709);
        assert_eq!(meta.range, VideoColorRange::Limited);
        assert_eq!(meta.path_label, "sample.mkv");

        let v0 = source.current_video_frame().expect("frame 0");
        assert_eq!(v0.format, VideoPixelFormat::Yuv420p8);
        assert_eq!(v0.planes[0].as_ref().expect("y").bytes[0], 20);
        assert!(source.current_subtitle_overlay().is_none());

        source.set_subtitles(b"[Events]\n".to_vec()).expect("subs");
        let sub0 = source.current_subtitle_overlay().expect("rendered overlay");
        assert_eq!(sub0.format, VideoPixelFormat::Rgba8Premul);
        assert_eq!(
            sub0.dirty_rect, None,
            "the whole picture replaces the last one"
        );
        assert_eq!(
            &sub0.planes[0].as_ref().expect("rgba").bytes[..4],
            &[0xff, 0x80, 0x20, 0xff]
        );

        // Unchanged subtitle keeps its generation stable across frame 1 (pts 40ms).
        let sub0_gen = sub0.generation;
        source.on_step_frame(1);
        let sub1 = source
            .current_subtitle_overlay()
            .expect("unchanged overlay");
        assert_eq!(sub1.generation, sub0_gen);
        assert_eq!(source.current_frame_index(), 1);

        // Empty subtitle at pts >= 200ms (frame 5) returns None so SUBTITLE_SURFACE_ID skips.
        source.seek_at(5, t0 + Duration::from_millis(100));
        assert!(source.current_subtitle_overlay().is_none());
        assert_eq!(source.current_frame_index(), 5);

        // Colour matrix override updates metadata and bumps video generation.
        let before_gen = source.current_video_frame().expect("v").generation;
        source.on_color_matrix_changed(VideoMatrixChoice::Pc2020);
        let after = source.current_video_frame().expect("v after matrix");
        assert!(after.generation > before_gen);
        assert_eq!(after.color_matrix, VideoColorMatrix::Bt2020);
        assert_eq!(after.color_range, VideoColorRange::Full);
    }

    #[test]
    fn choosing_another_renderer_redraws_the_subtitles_of_the_frame_shown() {
        let [libass, other] = [0, 0].map(|n| Arc::new(AtomicUsize::new(n)));
        let factory = |renders: &Arc<AtomicUsize>| {
            Arc::new(FakeSubtitleFactory {
                renders: Arc::clone(renders),
            })
        };
        let source = LiveVideoFrameSource::new(Arc::new(UnusedDecoderFactory), factory(&libass));
        source
            .open_decoder(
                Box::new(FakeDecoder::new(20, false)),
                "paused.mkv",
                Instant::now(),
            )
            .expect("open");
        source.set_subtitles(b"[Events]\n".to_vec()).expect("subs");
        source.add_subtitle_provider("other", factory(&other));
        let drawn = || {
            source
                .current_subtitle_overlay()
                .expect("overlay")
                .generation
        };

        for (name, renders) in [("other", &other), (LIBASS_PROVIDER, &libass)] {
            let (picture, rendered) = (drawn(), renders.load(Ordering::Relaxed));
            assert!(source.select_subtitle_provider(name));
            assert_eq!(renders.load(Ordering::Relaxed), rendered + 1, "{name}");
            assert!(drawn() > picture, "{name}");
        }
    }

    #[test]
    fn a_paused_video_shows_what_the_renderer_chosen_last_drew_on_its_thread() {
        let [libass, other] = [0, 100].map(|n| Arc::new(AtomicUsize::new(n)));
        let factory = |renders: &Arc<AtomicUsize>| {
            Arc::new(FakeSubtitleFactory {
                renders: Arc::clone(renders),
            })
        };
        let source = LiveVideoFrameSource::new(Arc::new(UnusedDecoderFactory), factory(&libass));
        let now = Instant::now();
        source
            .show_opened(
                Path::new("paused.mkv"),
                Box::new(FakeDecoder::new(20, false)),
                now,
            )
            .expect("open");
        source.set_subtitles(b"[Events]\n".to_vec()).expect("subs");
        source.add_subtitle_provider("other", factory(&other));
        let settle = || {
            while source.is_seeking() || source.is_drawing_subtitles() {
                source.poll_vsync(now, 0, false);
                std::thread::yield_now();
            }
            source.poll_vsync(now, 0, false);
        };
        settle();

        for (name, renders) in [
            ("other", &other),
            (LIBASS_PROVIDER, &libass),
            ("other", &other),
        ] {
            assert!(source.select_subtitle_provider(name));
            settle();
            let overlay = source.current_subtitle_overlay().expect("overlay");
            let shown = overlay.planes[0].as_ref().and_then(|p| p.bytes.last());
            assert_eq!(
                shown,
                Some(&(renders.load(Ordering::Relaxed) as u8)),
                "{name}"
            );
        }
    }

    #[test]
    fn typing_during_playback_draws_new_subtitles_without_decoding_frames_again() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::default(),
            }),
        );
        let t0 = Instant::now();
        let decoder = FakeDecoder::new(20, false);
        let decoded = Arc::clone(&decoder.decoded);
        source
            .open_decoder(Box::new(decoder), "typed.mkv", t0)
            .expect("open");
        for frame in 0..8 {
            source.set_subtitles(b"[Events]\n".to_vec()).unwrap();
            source.poll_vsync(t0 + Duration::from_millis(frame * 40 + 5), 0, true);
        }
        assert_eq!(source.presented_frame(), Some(7));
        let decoded = decoded.lock().unwrap();
        assert!(decoded.is_sorted(), "went back: {decoded:?}");
    }

    #[derive(Default)]
    struct FakeSound {
        plays: Mutex<Vec<i64>>,
        ranges: Mutex<Vec<(i64, i64)>>,
        position_ms: Mutex<Option<i64>>,
        heard_us: Mutex<Option<Option<i64>>>,
    }

    impl AudioOutputControl for FakeSound {
        fn play(&self, start_sample: i64, count: i64, _volume: f64, _speed: f64) -> u64 {
            let mut plays = self.plays.lock().unwrap();
            plays.push(start_sample);
            self.ranges.lock().unwrap().push((start_sample, count));
            plays.len() as u64
        }
        fn play_clip(&self, _clip: Arc<DisplayAudio>, _volume: f64) -> u64 {
            0
        }
        fn stop(&self) {}
        fn set_end(&self, _end_sample: i64) {}
        fn set_volume(&self, _volume: f64) {}
        fn set_speed(&self, _speed: f64) {}
        fn current_play(&self) -> Option<u64> {
            Some(self.plays.lock().unwrap().len() as u64)
        }
        fn position_ms(&self) -> Option<i64> {
            *self.position_ms.lock().unwrap()
        }
        fn heard_position_us(&self) -> Option<i64> {
            match *self.heard_us.lock().unwrap() {
                Some(explicit) => explicit,
                None => self.position_ms().map(|ms| ms.saturating_mul(1_000)),
            }
        }
    }

    #[test]
    fn the_sound_joins_a_playing_video_after_a_lost_device_a_jump_and_for_newly_opened_audio() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::default(),
            }),
        );
        let sound = Arc::new(FakeSound::default());
        let shown = Arc::new(Mutex::new(Some(Arc::new(DisplayAudio::new(
            1_000, 4_000, None,
        )))));
        source.attach_audio_output(Arc::clone(&sound) as _, Arc::clone(&shown));
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(100, false)), "unplugged.mkv", t0)
            .expect("open");
        source.on_play_pause_requested();
        assert_eq!(*sound.plays.lock().unwrap(), [0]);
        let poll = |ms, heard| {
            *sound.position_ms.lock().unwrap() = heard;
            source.poll_vsync(t0 + Duration::from_millis(ms), 0, true);
            source.presented_frame()
        };

        assert_eq!(poll(1_000, Some(1_020)), Some(25));
        assert_eq!(poll(2_000, None), Some(50));
        assert_eq!(poll(2_090, Some(1_050)), Some(52));
        assert_eq!(*sound.plays.lock().unwrap(), [0, 2_110]);

        *shown.lock().unwrap() = None;
        poll(2_200, None);
        *shown.lock().unwrap() = Some(Arc::new(DisplayAudio::new(1_000, 4_000, None)));
        poll(2_290, None);
        poll(2_310, None);
        assert_eq!(*sound.plays.lock().unwrap(), [0, 2_110, 2_310]);

        source.on_seek_requested(50);
        source.on_seek_requested(75);
        assert_eq!(poll(2_400, None), Some(75));
        assert_eq!(
            *sound.plays.lock().unwrap(),
            [0, 2_110, 2_310, 2_000, 3_000]
        );
    }

    #[test]
    fn bounded_span_audio_stops_at_end_ms_and_small_drift_slews_smoothly() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::default(),
            }),
        );
        let sound = Arc::new(FakeSound::default());
        let shown = Arc::new(Mutex::new(Some(Arc::new(DisplayAudio::new(
            48_000,
            48_000 * 10,
            None,
        )))));
        source.attach_audio_output(Arc::clone(&sound) as _, Arc::clone(&shown));
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(250, false)), "span.mkv", t0)
            .expect("open");

        source.seek_at(25, t0);
        source.set_play_end_ms(Some(2_500));
        source.on_play_pause_requested();
        assert_eq!(
            *sound.ranges.lock().unwrap(),
            [(48_000, 72_000)],
            "span 1000..2500ms must bound audio count to 1500ms"
        );

        let before = source
            .playback_position_us(t0 + Duration::from_millis(500))
            .expect("playing");
        *sound.heard_us.lock().unwrap() = Some(Some(before + 8_000));
        source.poll_vsync(t0 + Duration::from_millis(500), 0, true);
        let after = source
            .playback_position_us(t0 + Duration::from_millis(500))
            .expect("playing");
        assert_eq!(
            after - before,
            1_500,
            "8ms drift should slew smoothly by max step instead of hard snapping"
        );

        source.on_play_pause_requested();
        source.set_play_end_ms(None);
        source.on_play_pause_requested();
        let last = *sound.ranges.lock().unwrap().last().expect("unbounded play");
        assert!(
            last.1 > 300_000,
            "clearing play_end_ms must restore playback to end of file: {last:?}"
        );
    }

    #[test]
    fn playback_names_the_frame_it_cannot_decode_until_play_is_pressed_again() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::default(),
            }),
        );
        let t0 = Instant::now();
        let mut decoder = FakeDecoder::new(20, false);
        decoder.bad_frame = Some(5);
        source
            .open_decoder(Box::new(decoder), "damaged.mkv", t0)
            .expect("open");
        let at = |ms| t0 + Duration::from_millis(ms);

        source.poll_vsync(at(0), 0, true);
        source.poll_vsync(at(170), 170_000, true);
        assert_eq!(
            (source.presented_frame(), source.failed_frame()),
            (Some(4), None)
        );
        source.poll_vsync(at(210), 210_000, true);
        assert_eq!(
            (source.presented_frame(), source.failed_frame()),
            (Some(4), Some(5))
        );

        source.on_play_pause_requested();
        assert!(!source.is_playing());
        source.on_play_pause_requested();
        assert_eq!(source.failed_frame(), None);
    }

    #[test]
    fn playback_stays_ended_at_the_last_frame_until_a_seek() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::default(),
            }),
        );
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(20, false)), "short.mkv", t0)
            .expect("open");
        let at = |ms| t0 + Duration::from_millis(ms);

        source.poll_vsync(at(0), 0, true);
        source.poll_vsync(at(400), 0, true);
        assert!(source.is_playing() && !source.ended());
        for ms in [900, 916, 932] {
            source.poll_vsync(at(ms), 0, true);
            assert_eq!(source.presented_frame(), Some(19));
            assert!(!source.is_playing() && source.ended());
        }

        source.seek_at(3, at(1_000));
        assert!(!source.ended());
    }

    #[test]
    fn snapshots_keep_the_colours_of_the_video_and_of_the_subtitles() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::default(),
            }),
        );
        let video = DummyVideoDecoder::from_spec("?dummy:25.000000:50:320:240:47:163:254:")
            .expect("dummy video");
        source
            .open_decoder(Box::new(video), "?dummy", Instant::now())
            .expect("open");
        source.set_subtitles(b"[Events]\n".to_vec()).expect("subs");
        let pixels = |mode| {
            let snapshot = source.snapshot(mode).expect("snapshot");
            match snapshot.draw().expect("picture").pixels {
                SnapshotPixels::Rgb(pixels) | SnapshotPixels::Rgba(pixels) => pixels,
            }
        };

        assert_eq!(pixels(VideoSnapshotMode::RawVideo)[..3], [47, 163, 254]);
        assert_eq!(
            pixels(VideoSnapshotMode::SubbedVideo)[..6],
            [0xff, 0x80, 0x20, 47, 163, 254]
        );
        let alone = pixels(VideoSnapshotMode::SubtitlesOnly);
        assert_eq!(alone[..8], [0xff, 0x80, 0x20, 0xff, 0, 0, 0, 0]);
        assert_eq!(alone.len(), 320 * 240 * 4);

        source.on_play_pause_requested();
        assert!(source.snapshot(VideoSnapshotMode::RawVideo).is_none());
    }

    #[test]
    fn live_source_throttles_seeks_and_downloads_gpu_frame_fallback() {
        let renders = Arc::new(AtomicUsize::new(0));
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory { renders }),
        );
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(20, true)), "gpu.mkv", t0)
            .expect("open gpu decoder");

        let v0 = source.current_video_frame().expect("gpu fallback frame");
        assert_eq!(v0.planes[0].as_ref().expect("y").bytes[0], 20);

        // First move seeks immediately; rapid move within 50 ms is deferred until poll_vsync.
        source.seek_at(3, t0);
        assert_eq!(source.current_frame_index(), 3);
        source.seek_at(9, t0 + Duration::from_millis(10));
        assert_eq!(source.current_frame_index(), 3);
        let _ = source.poll_vsync(t0 + Duration::from_millis(20), 0, false);
        assert_eq!(source.current_frame_index(), 3);
        assert!(source.poll_vsync(t0 + Duration::from_millis(60), 0, false));
        assert_eq!(source.current_frame_index(), 9);

        source.on_play_pause_requested();
        assert!(source.is_playing());
        source.on_stop_requested();
        assert!(!source.is_playing());
        assert_eq!(source.current_frame_index(), 0);
    }

    #[test]
    fn playback_metrics_caps_samples_counts_drops_and_poll_vsync_advances_without_pts_rewind() {
        let mut metrics = PlaybackMetrics::default();
        let t0 = Instant::now();
        let mut now = t0;
        let total = MAX_INTERVAL_SAMPLES + 128;
        let mut frame_idx = 0_i64;
        for i in 0..total {
            if i == 10 {
                frame_idx += 3;
            } else {
                frame_idx += 1;
            }
            let step_ms = if i % 20 == 0 { 42 } else { 16 };
            now += Duration::from_millis(step_ms);
            metrics.record_presented(frame_idx, now);
        }
        let snap = metrics.snapshot(true, frame_idx);
        assert_eq!(snap.presented_frames, total as u64);
        assert_eq!(snap.dropped_frames, 2);
        assert_eq!(snap.sample_count, MAX_INTERVAL_SAMPLES);
        assert!(snap.p50_ms.is_finite() && snap.p95_ms.is_finite() && snap.p99_ms.is_finite());
        assert!(snap.p50_ms <= snap.p95_ms && snap.p95_ms <= snap.p99_ms);

        let renders = Arc::new(AtomicUsize::new(0));
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory { renders }),
        );
        source
            .open_decoder(Box::new(FakeDecoder::new(20, false)), "play.mkv", t0)
            .expect("open decoder");
        let _ = source.poll_vsync(t0, 0, true);
        let _ = source.poll_vsync(t0 + Duration::from_millis(45), 0, true);
        assert!(source.current_frame_index() >= 1);
        let advanced = source.current_frame_index();
        let _ = source.poll_vsync(t0 + Duration::from_millis(50), 0, true);
        assert!(source.current_frame_index() >= advanced);
        let live_snap = source.metrics_snapshot();
        assert!(live_snap.presented_frames >= 1);
        assert!(live_snap.p95_ms.is_finite());
    }

    #[test]
    fn pools_recycle_video_and_subtitle_buffers_with_size_matching_and_release_on_close() {
        let mut gpui_pool = GpuiPlanePool::default();
        let big_rgba = vec![7u8; 256 * 1024];
        let big_ptr = big_rgba.as_ptr();
        let uv_small = vec![3u8; 32 * 1024];
        let uv_ptr = uv_small.as_ptr();
        gpui_pool.recycle_vec(big_rgba);
        gpui_pool.recycle_vec(uv_small);

        let uv_out = gpui_pool.take_copy(&vec![9u8; 32 * 1024]);
        assert_eq!(uv_out.as_ptr(), uv_ptr);
        assert_eq!(uv_out[0], 9);

        let uv_miss = gpui_pool.take_copy(&vec![5u8; 32 * 1024]);
        assert_ne!(uv_miss.as_ptr(), big_ptr);
        assert!(uv_miss.capacity() <= 64 * 1024);

        let rgba_out = gpui_pool.take_copy(&vec![4u8; 256 * 1024]);
        assert_eq!(rgba_out.as_ptr(), big_ptr);
        assert_eq!(rgba_out[0], 4);

        let sub_pool_arc = Arc::new(Mutex::new(SubtitlePoolState::default()));
        let mut port = SeamSubtitlePort::new(
            Box::new(FakeSubtitleRenderer {
                script_loaded: true,
                renders: Arc::new(AtomicUsize::new(0)),
            }),
            Arc::clone(&sub_pool_arc),
        );
        let f0 = port.render(0, 16, 8).expect("render 0");
        assert!(!f0.empty);
        let ptr0 = f0.pixels.as_ptr();
        let f_unchanged = port.render(40_000, 16, 8).expect("render unchanged");
        assert_eq!(f_unchanged.pixels.as_ptr(), ptr0);
        let f_empty = port.render(200_000, 16, 8).expect("render empty");
        assert!(f_empty.empty);
        assert!(
            sub_pool_arc
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_overlay
                .is_none()
        );
        drop((f0, f_unchanged));
        let f_reused = port.render(80_000, 16, 8).expect("render after empty");
        assert!(!f_reused.empty);
        assert_eq!(f_reused.pixels.as_ptr(), ptr0);
        drop(f_reused);
        let f_reused2 = port.render(120_000, 16, 8).expect("render 120");
        let ptr1 = f_reused2.pixels.as_ptr();
        drop(f_reused2);
        let f_reused3 = port.render(160_000, 16, 8).expect("render 160");
        assert_eq!(f_reused3.pixels.as_ptr(), ptr0);
        assert_ne!(ptr1, ptr0);
        assert_eq!(
            sub_pool_arc
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .in_flight
                .len(),
            2
        );
        drop(f_reused3);

        let renders = Arc::new(AtomicUsize::new(0));
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory { renders }),
        );
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(24, false)), "recycle.mkv", t0)
            .expect("open decoder");
        source
            .set_subtitles(b"[Script Info]\n".to_vec())
            .expect("set subtitles");

        let mut seen_video_ptrs = std::collections::HashSet::new();
        let mut seen_sub_ptrs = std::collections::HashSet::new();
        let mut video_reused = false;
        let mut sub_reused = false;
        for step in 0..12_i64 {
            let target = if step % 2 == 0 { 0 } else { 2 };
            source.seek_at(target, t0 + Duration::from_millis((step as u64) * 80));
            if let Some(v) = source.current_video_frame()
                && let Some(p) = &v.planes[0]
                && !seen_video_ptrs.insert(p.bytes.as_ptr())
            {
                video_reused = true;
            }
            if let Some(s) = source.current_subtitle_overlay()
                && let Some(p) = &s.planes[0]
                && !seen_sub_ptrs.insert(p.bytes.as_ptr())
            {
                sub_reused = true;
            }
        }
        assert!(
            video_reused,
            "expected steady-state video plane buffer reuse"
        );
        assert!(
            sub_reused,
            "expected steady-state subtitle plane buffer reuse"
        );

        source.close(t0 + Duration::from_secs(2));
        let guard = source.inner.lock().unwrap_or_else(|e| e.into_inner());
        assert!(guard.gpui_pool.free.is_empty());
        assert!(guard.gpui_pool.retiring.is_empty());
        assert!(guard.shown_pictures.retiring.is_empty());
        let sub_pool = guard
            .subtitle_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        assert!(sub_pool.in_flight.is_empty());
        assert!(sub_pool.last_overlay.is_none());
        assert!(sub_pool.last_drawn_bounds.is_none());
    }

    #[test]
    fn a_script_the_renderer_refuses_takes_the_subtitles_before_it_off_the_video() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::default(),
            }),
        );
        source
            .open_decoder(
                Box::new(FakeDecoder::new(20, false)),
                "tabs.mkv",
                Instant::now(),
            )
            .expect("open");
        source.set_subtitles(b"[Events]\n".to_vec()).unwrap();
        assert!(source.current_subtitle_overlay().is_some());

        assert!(source.set_subtitles(REFUSED_SCRIPT.to_vec()).is_err());
        assert!(source.current_subtitle_overlay().is_none());
        source.on_step_frame(2);
        assert!(source.current_subtitle_overlay().is_none());

        source.set_subtitles(b"[Events]\n".to_vec()).unwrap();
        assert!(source.current_subtitle_overlay().is_some());
    }

    #[test]
    fn a_picture_goes_back_to_the_decoder_only_when_no_window_draws_it() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::new(AtomicUsize::new(0)),
            }),
        );
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let luma = |picture: &VideoFrameData| picture.planes[0].as_ref().unwrap().bytes.clone();
        let open = |now| {
            source
                .open_decoder(Box::new(FakeDecoder::new(240, false)), "windows.mkv", now)
                .expect("open decoder");
        };

        open(t0);
        let first_window = source.current_video_frame().expect("frame 0");
        let second_window = Arc::clone(&first_window);
        let shown = Arc::downgrade(&first_window);
        let drawn = luma(&first_window);
        for step in 1..12_u64 {
            source.seek_at(step as i64 * 3, at(step * 80));
            assert_ne!(luma(&source.current_video_frame().unwrap()), drawn);
            assert_eq!(luma(&second_window), drawn, "drawn over by seek {step}");
        }
        drop(first_window);
        source.seek_at(50, at(1_000));
        assert_eq!(luma(&second_window), drawn);
        drop(second_window);
        source.seek_at(60, at(1_100));
        source.seek_at(70, at(1_200));
        assert!(shown.upgrade().is_none(), "kept after the last window");

        let mut unseen = Vec::new();
        for tick in 0..100_u64 {
            source.poll_vsync(at(2_000 + tick * 40), 0, true);
            unseen.push(Arc::downgrade(&source.current_video_frame().unwrap()));
        }
        unseen.dedup_by(|a, b| a.ptr_eq(b));
        assert!(unseen.len() > 50, "only {} pictures played", unseen.len());
        let kept = unseen.iter().filter(|p| p.strong_count() > 0).count();
        assert!(kept <= 2, "{kept} pictures kept while no window draws");

        for ending in ["another file", "close"] {
            let window = source.current_video_frame().expect("a picture");
            let shown = Arc::downgrade(&window);
            let drawn = luma(&window);
            if ending == "close" {
                source.close(at(8_000));
            } else {
                open(at(7_000));
            }
            assert_eq!(luma(&window), drawn, "{ending}");
            drop(window);
            assert!(shown.upgrade().is_none(), "kept after {ending}");
        }
    }

    #[test]
    fn playing_borrows_the_window_s_memory_and_a_pause_keeps_the_picture() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::new(AtomicUsize::new(0)),
            }),
        );
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        source
            .open_decoder(Box::new(FakeDecoder::new(240, false)), "lent.mkv", t0)
            .expect("open decoder");
        let uploads = Arc::new(FakeUploads::default());
        let mut paused_at = 0;
        for round in 0..2_u64 {
            let start = round * 5_000;
            source.use_window_memory(
                Some(gpui::WindowId::from(1)),
                Some(Arc::clone(&uploads) as Arc<dyn VideoUploads>),
            );
            let mut borrowed = 0;
            for tick in 0..20 {
                source.poll_vsync(at(start + tick * 40), 0, true);
                let shown = source.current_video_frame().expect("a picture");
                assert!(shown.upload.is_some() != shown.planes[0].is_some());
                borrowed += usize::from(shown.upload.is_some());
            }
            assert!(
                borrowed > 10,
                "only {borrowed} pictures in the window's memory"
            );

            if round == 0 {
                assert!(source.poll_vsync(at(start + 800), 0, false), "drawn again");
            } else {
                source.on_play_pause_requested();
                source.rest();
            }
            let kept = source.current_video_frame().expect("a picture");
            let frame = source.presented_frame().expect("a frame");
            assert!(frame > paused_at);
            paused_at = frame;
            assert!(kept.upload.is_none());
            let luma = &kept.planes[0].as_ref().expect("luma").bytes;
            assert!(luma.iter().all(|&y| i64::from(y) == frame + 20));

            source.rest();
            assert_eq!(uploads.out.load(Ordering::SeqCst), 0);
            assert!(uploads.cleared.swap(false, Ordering::SeqCst));
        }

        let after_device_loss = Arc::new(FakeUploads::default());
        for (start, memory) in [(20_000, &uploads), (25_000, &after_device_loss)] {
            source.use_window_memory(
                Some(gpui::WindowId::from(1)),
                Some(Arc::clone(memory) as Arc<dyn VideoUploads>),
            );
            for tick in 0..20 {
                source.poll_vsync(at(start + tick * 40), 0, true);
            }
            let shown = source.current_video_frame().expect("a picture");
            assert!(shown.upload.is_some());
        }
        assert_eq!(
            uploads.out.load(Ordering::SeqCst),
            0,
            "kept from the old device"
        );
        let being_written = source.window_memory.lend(PixelFormat::Yuv420p8, 16, 8);
        source.close(at(26_000));
        assert!(after_device_loss.cleared.load(Ordering::SeqCst));
        let Loan::Memory(mut being_written) = being_written else {
            panic!("{being_written:?}");
        };
        assert!(being_written.planes_mut()[0].is_some());
        drop(being_written);
        assert_eq!(after_device_loss.out.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_tv_601_script_changes_the_video_s_matrix_and_others_keep_its_own() {
        let unspecified = ColorSpace::Unspecified.to_ffms();
        let bt709 = ColorSpace::Bt709.to_ffms();
        for (own, height, script, shown) in [
            (bt709, 720, "", VideoColorMatrix::Bt709),
            (bt709, 720, "TV.601", VideoColorMatrix::Bt601),
            (unspecified, 480, "None", VideoColorMatrix::Bt601),
            (unspecified, 720, "None", VideoColorMatrix::Bt709),
            (unspecified, 480, "TV.709", VideoColorMatrix::Bt601),
        ] {
            let source = LiveVideoFrameSource::new(
                Arc::new(UnusedDecoderFactory),
                Arc::new(FakeSubtitleFactory {
                    renders: Arc::new(AtomicUsize::new(0)),
                }),
            );
            let mut decoder = FakeDecoder::new(4, false);
            decoder.meta.color_space = own;
            decoder.meta.height = height;
            source
                .open_decoder(Box::new(decoder), "sample.mkv", Instant::now())
                .expect("open decoder");
            source.set_document_matrix(script);
            let matrix = source.metadata().map(|meta| meta.matrix);
            assert_eq!(matrix, Some(shown), "{own} {height} {script}");
        }
    }

    #[test]
    fn the_last_of_quick_seeks_is_shown_and_can_be_repeated_after_stepping() {
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(FakeSubtitleFactory {
                renders: Arc::new(AtomicUsize::new(0)),
            }),
        );
        source
            .open_decoder(
                Box::new(FakeDecoder::new(20, false)),
                "sample.mkv",
                Instant::now(),
            )
            .expect("open decoder");
        source.on_seek_requested(5);
        source.on_seek_requested(9);
        source.on_seek_settled();
        assert_eq!(source.presented_frame(), Some(9));
        source.on_step_frame(1);
        assert_eq!(source.presented_frame(), Some(10));
        source.on_seek_requested(9);
        source.on_seek_settled();
        assert_eq!(source.presented_frame(), Some(9));
    }

    #[test]
    fn timeline_keeps_the_video_s_own_frame_times() {
        let cases = [
            (
                Timecodes::vfr(vec![20, 62, 103, 145], 1000.0 / 24.0),
                [(0, 20), (1, 62), (3, 145)],
            ),
            (
                Timecodes::vfr(vec![0, 40, 100, 120], 40.0),
                [(0, 0), (2, 100), (3, 120)],
            ),
            (Timecodes::None, [(0, 0), (2, 80), (3, 120)]),
        ];
        for (own, frames) in cases {
            let source = LiveVideoFrameSource::new(
                Arc::new(UnusedDecoderFactory),
                Arc::new(FakeSubtitleFactory {
                    renders: Arc::new(AtomicUsize::new(0)),
                }),
            );
            let mut decoder = FakeDecoder::new(4, false);
            decoder.timecodes = own.clone();
            source
                .open_decoder(Box::new(decoder), "sample.mkv", Instant::now())
                .expect("open decoder");
            let (_, _, timeline, _) = source.timeline_snapshot().expect("timeline");
            for (frame, ms) in frames {
                assert_eq!(
                    timeline.ms_at_frame(frame),
                    Some(ms),
                    "{own:?} frame {frame}"
                );
                assert_eq!(timeline.frame_at_ms(ms), Some(frame), "{own:?} at {ms} ms");
                if !matches!(own, Timecodes::None) {
                    assert_eq!(
                        source.frame_time_ms(frame),
                        Some(ms),
                        "{own:?} source {frame}"
                    );
                }
            }
        }
    }

    #[test]
    fn subtitle_dirty_rect_tracks_drops_empty_gaps_resizes_and_zero_copy_handoff() {
        let mut tracker = SubtitleDirtyTracker::default();
        let b0 = PixelRect::new(10, 20, 30, 15);
        let b1 = PixelRect::new(100, 40, 20, 10);
        let b2 = PixelRect::new(50, 80, 25, 20);

        assert_eq!(tracker.next_dirty_rect(1, 200, 120, Some(b0)), None);
        assert_eq!(tracker.next_dirty_rect(2, 200, 120, Some(b1)), None);
        assert!(!tracker.mark_painted(2));

        assert_eq!(
            tracker.next_dirty_rect(3, 200, 120, Some(b2)),
            Some([50, 40, 70, 60])
        );
        assert_eq!(
            tracker.next_dirty_rect(4, 200, 120, Some(b0)),
            Some([10, 20, 110, 30])
        );
        assert!(!tracker.mark_painted(4));

        tracker.on_empty();
        assert_eq!(
            tracker.next_dirty_rect(5, 200, 120, Some(b2)),
            Some([10, 20, 65, 80])
        );
        assert!(!tracker.mark_painted(5));

        assert_eq!(tracker.next_dirty_rect(6, 320, 180, Some(b0)), None);

        struct MovingSubtitleRenderer {
            script_loaded: bool,
        }
        impl SubtitleRenderer for MovingSubtitleRenderer {
            fn configure(&mut self, _cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
                Ok(())
            }
            fn add_memory_font(&mut self, _name: &str, _bytes: &Arc<[u8]>) {}
            fn clear_memory_fonts(&mut self) {}
            fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError> {
                self.script_loaded = !ass_bytes.is_empty();
                Ok(())
            }
            fn render_into(
                &mut self,
                pts_ms: i64,
                _prev_dirty: Option<SubtitleDirtyRect>,
                surface: &mut SubtitleSurface<'_>,
            ) -> Result<SubtitleRenderStatus, ServiceError> {
                if !self.script_loaded {
                    return Ok(SubtitleRenderStatus::Empty { cleared_rect: None });
                }
                surface.rgba8_premul.fill(0);
                let rect = match pts_ms {
                    0 => SubtitleDirtyRect {
                        x: 1,
                        y: 1,
                        width: 4,
                        height: 2,
                    },
                    80 => SubtitleDirtyRect {
                        x: 8,
                        y: 1,
                        width: 4,
                        height: 2,
                    },
                    _ => SubtitleDirtyRect {
                        x: 10,
                        y: 4,
                        width: 4,
                        height: 2,
                    },
                };
                surface.rgba8_premul[0] = (pts_ms as u8).wrapping_add(1);
                Ok(SubtitleRenderStatus::Rendered {
                    drawn_bounds: rect,
                    upload_rect: rect,
                    image_count: 1,
                    cost: None,
                })
            }
            fn font_diagnostics(&self, _out: &mut Vec<FontDiagnostic>) {}
        }
        struct MovingFactory;
        impl SubtitleRendererFactory for MovingFactory {
            fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
                Ok(Box::new(MovingSubtitleRenderer {
                    script_loaded: false,
                }))
            }
        }

        let source =
            LiveVideoFrameSource::new(Arc::new(UnusedDecoderFactory), Arc::new(MovingFactory));
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(20, false)), "dirty.mkv", t0)
            .expect("open");
        source.set_subtitles(b"[Events]\n".to_vec()).expect("subs");

        let f0 = source.current_subtitle_overlay().expect("f0");
        assert_eq!(f0.dirty_rect, None);

        source.seek_at(2, t0 + Duration::from_millis(80));
        let f2_unpainted = source.current_subtitle_overlay().expect("f2 unpainted");
        assert_eq!(
            f2_unpainted.dirty_rect, None,
            "fetching during render without paint must not advance gpu_bounds"
        );

        source.seek_at(0, t0 + Duration::from_millis(160));
        let f0_again = source.current_subtitle_overlay().expect("f0 again");
        assert_eq!(f0_again.dirty_rect, None);
        source.on_subtitle_overlay_painted(f0_again.generation);

        source.seek_at(2, t0 + Duration::from_millis(240));
        let f2 = source.current_subtitle_overlay().expect("f2");
        assert_eq!(f2.dirty_rect, Some([1, 1, 11, 2]));

        source.seek_at(4, t0 + Duration::from_millis(320));
        let f4 = source.current_subtitle_overlay().expect("f4");
        assert_eq!(
            f4.dirty_rect,
            Some([1, 1, 13, 5]),
            "skipped paint on f2 must retain f0 on GPU for f4 dirty union"
        );

        source.on_subtitle_overlay_painted(f2.generation);
        let f4_after_stale_paint = source.current_subtitle_overlay().expect("f4 after stale");
        assert_eq!(
            f4_after_stale_paint.dirty_rect, None,
            "late paint of an older generation must force full upload on newer cached overlay"
        );
        source.on_subtitle_overlay_painted(f4_after_stale_paint.generation);

        let win1 = gpui::WindowId::from(1);
        let win2 = gpui::WindowId::from(2);
        source.use_window_memory(Some(win1), None);

        source.seek_at(2, t0 + Duration::from_millis(400));
        let f2_partial = source.current_subtitle_overlay().expect("f2 partial");
        assert_eq!(f2_partial.dirty_rect, Some([8, 1, 6, 5]));
        source.use_window_memory(Some(win1), None);
        let f2_same_window = source.current_subtitle_overlay().expect("f2 same window");
        assert_eq!(
            f2_same_window.dirty_rect,
            Some([8, 1, 6, 5]),
            "repeated use_window_memory with the same WindowId must preserve dirty_rect"
        );
        assert_eq!(
            f2_same_window.generation, f2_partial.generation,
            "repeated use_window_memory with the same WindowId must not bump subtitle_generation"
        );

        source.use_window_memory(Some(win2), None);
        let f2_after_window_reset = source.current_subtitle_overlay().expect("f2 reset");
        assert_eq!(f2_after_window_reset.dirty_rect, None);
        assert!(f2_after_window_reset.generation > f2_partial.generation);
        source.on_subtitle_overlay_painted(f2_after_window_reset.generation);

        source.seek_at(4, t0 + Duration::from_millis(480));
        let f4_after_window_reset = source.current_subtitle_overlay().expect("f4 after reset");
        assert_eq!(f4_after_window_reset.dirty_rect, Some([8, 1, 6, 5]));

        let guard = source.inner.lock().unwrap_or_else(|e| e.into_inner());
        assert!(guard.gpui_pool.free.is_empty());
        assert!(guard.gpui_pool.retiring.is_empty());
    }

    #[test]
    fn subtitle_handoff_preserves_out_of_order_lookahead_and_repeated_screen_size_snapshots() {
        let mut pool = SubtitlePoolState::new_handoff();
        let bounds_ahead = SubtitleDirtyRect {
            x: 2,
            y: 2,
            width: 4,
            height: 2,
        };
        let bounds_shown = SubtitleDirtyRect {
            x: 8,
            y: 3,
            width: 4,
            height: 2,
        };
        pool.push_ready(ReadyOverlaySurface {
            generation: 1,
            width: 16,
            height: 8,
            stride: 64,
            bytes: vec![0x11; 16 * 8 * 4],
            drawn_bounds: bounds_ahead,
        });
        pool.push_ready(ReadyOverlaySurface {
            generation: 2,
            width: 16,
            height: 8,
            stride: 64,
            bytes: vec![0x22; 16 * 8 * 4],
            drawn_bounds: bounds_shown,
        });

        assert_eq!(pool.copy_ready_bytes(2).expect("copy gen 2")[0], 0x22);
        let shown = pool.take_ready(2).expect("take shown gen 2");
        assert_eq!(shown.bytes[0], 0x22);
        let ahead = pool
            .take_ready(1)
            .expect("earlier-generation lookahead frame must not be evicted");
        assert_eq!(ahead.bytes[0], 0x11);
        assert_eq!(ahead.drawn_bounds, bounds_ahead);

        let retired_frame = overlay_plane_to_gpui(16, 8, 64, shown.bytes, 10, None);
        pool.retire(2, Some(retired_frame), Some(bounds_shown));
        let recovered = pool
            .take_ready(2)
            .expect("retired overlay generation remains recoverable for out-of-order Unchanged");
        assert_eq!(recovered.bytes[0], 0x22);

        struct CachingSubtitleRenderer {
            script_loaded: bool,
            last_render: Option<(i64, u32, u32)>,
            renders: Arc<AtomicUsize>,
        }
        impl SubtitleRenderer for CachingSubtitleRenderer {
            fn configure(&mut self, _cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
                self.last_render = None;
                Ok(())
            }
            fn add_memory_font(&mut self, _name: &str, _bytes: &Arc<[u8]>) {}
            fn clear_memory_fonts(&mut self) {}
            fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError> {
                self.script_loaded = !ass_bytes.is_empty();
                self.last_render = None;
                Ok(())
            }
            fn render_into(
                &mut self,
                pts_ms: i64,
                _prev_dirty: Option<SubtitleDirtyRect>,
                surface: &mut SubtitleSurface<'_>,
            ) -> Result<SubtitleRenderStatus, ServiceError> {
                if !self.script_loaded {
                    return Ok(SubtitleRenderStatus::Empty { cleared_rect: None });
                }
                let key = (pts_ms, surface.width, surface.height);
                if self.last_render == Some(key) {
                    return Ok(SubtitleRenderStatus::Unchanged);
                }
                self.last_render = Some(key);
                self.renders.fetch_add(1, Ordering::Relaxed);
                surface.rgba8_premul.fill(0);
                surface.rgba8_premul[0] = 0xaa;
                surface.rgba8_premul[1] = 0xbb;
                surface.rgba8_premul[2] = 0xcc;
                surface.rgba8_premul[3] = 0xff;
                let rect = SubtitleDirtyRect {
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 2,
                };
                Ok(SubtitleRenderStatus::Rendered {
                    drawn_bounds: rect,
                    upload_rect: rect,
                    image_count: 1,
                    cost: None,
                })
            }
            fn font_diagnostics(&self, _out: &mut Vec<FontDiagnostic>) {}
        }
        struct CachingFactory(Arc<AtomicUsize>);
        impl SubtitleRendererFactory for CachingFactory {
            fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
                Ok(Box::new(CachingSubtitleRenderer {
                    script_loaded: false,
                    last_render: None,
                    renders: Arc::clone(&self.0),
                }))
            }
        }

        let renders = Arc::new(AtomicUsize::new(0));
        let source = LiveVideoFrameSource::new(
            Arc::new(UnusedDecoderFactory),
            Arc::new(CachingFactory(Arc::clone(&renders))),
        );
        let t0 = Instant::now();
        source
            .open_decoder(Box::new(FakeDecoder::new(20, false)), "snap.mkv", t0)
            .expect("open");
        source.set_subtitle_drawing(SubtitleDrawing {
            at_screen_size: true,
            count_cost: false,
        });
        source.on_viewport_changed(&VideoViewport {
            image_rect: hikari_seams::Rect2D::new(0.0, 0.0, 32.0, 16.0),
            ..VideoViewport::default()
        });
        source.set_subtitles(b"[Events]\n".to_vec()).expect("subs");

        let screen_overlay = source.current_subtitle_overlay().expect("screen overlay");
        assert_eq!((screen_overlay.width, screen_overlay.height), (32, 16));

        let snap1 = source
            .snapshot(VideoSnapshotMode::SubtitlesOnly)
            .expect("snap1")
            .draw()
            .expect("draw snap1");
        let SnapshotPixels::Rgba(rgba1) = snap1.pixels else {
            panic!("expected RGBA snapshot");
        };
        assert_eq!((snap1.width, snap1.height), (16, 8));
        assert_eq!(&rgba1[..4], &[0xaa, 0xbb, 0xcc, 0xff]);
        let renders_after_snap1 = renders.load(Ordering::Relaxed);

        let snap2 = source
            .snapshot(VideoSnapshotMode::SubtitlesOnly)
            .expect("snap2")
            .draw()
            .expect("draw snap2");
        let SnapshotPixels::Rgba(rgba2) = snap2.pixels else {
            panic!("expected RGBA snapshot");
        };
        assert_eq!(
            renders.load(Ordering::Relaxed),
            renders_after_snap1,
            "second paused snapshot should hit SubtitleRenderStatus::Unchanged"
        );
        assert_eq!(rgba2, rgba1);

        let screen_after = source
            .current_subtitle_overlay()
            .expect("screen overlay preserved");
        assert_eq!((screen_after.width, screen_after.height), (32, 16));

        let mut s = source.inner.lock().unwrap_or_else(|e| e.into_inner());
        let gen_before_miss = s.subtitle_generation;
        s.subtitle_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        s.last_overlay_gen = 0;
        s.sync_cached_frames(false);
        assert!(s.cached_subtitle.is_none());
        assert!(
            s.subtitle_generation > gen_before_miss,
            "clearing cached_subtitle on ready-queue miss must bump subtitle_generation"
        );
    }
}
