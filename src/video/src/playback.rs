use crate::decode_thread::{BgraPicture, DecodeThread, DecoderSeat, Finished, Order};
use crate::draw_thread::{DrawThread, Drawing, Of, Order as DrawOrder, RendererSeat};
use crate::frame::{
    CpuPlanes, FramePool, FrameStorage, IndexedFrame, VideoDecodeError, VideoDecoder, VideoFrame,
};
use crate::overlay::{
    FontLease, OverlayFrame, OverlaySize, RenderSnapshot, ScreenView, overlay_size_for,
};
use crate::properties::{LegacyColourMatrix, MatrixInput};
use crate::sources::{current_chapter, next_chapter, previous_chapter};
use crate::subtitle_render::{
    SubtitleDirtyRect, SubtitleRendererPort, dirty_rect_unite, render_overlay,
};
use crate::timing::LegacyTimebase;
use crate::view_model::SourceGeometry;
use hikari_seams::{PlaybackClock, Timecodes, VideoMetadata};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ReadySlot {
    pub frame: VideoFrame,
    pub overlay: Option<OverlayFrame>,
    pub subtitle_generation: u64,
    stage: SlotStage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum SlotStage {
    /// The overlay was drawn, or none is needed, on the caller's thread.
    #[default]
    Ready,
    AwaitsOverlay,
    Drawn(DrawnFrom),
}

/// The script and the time and size that an overlay was drawn from.
type DrawnFrom = (u64, Drawing);

/// Bounded lookahead ring (default 4 slots) holding decoded video frames and pre-rendered overlays.
#[derive(Debug)]
pub struct LookaheadRing {
    capacity: usize,
    max_gpu_frames: usize,
    gpu_frames: usize,
    slots: VecDeque<ReadySlot>,
}

impl LookaheadRing {
    pub const DEFAULT_CAPACITY: usize = 4;
    pub const DEFAULT_MAX_GPU_FRAMES: usize = 4;

    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            max_gpu_frames: Self::DEFAULT_MAX_GPU_FRAMES.min(cap),
            gpu_frames: 0,
            slots: VecDeque::with_capacity(cap),
        }
    }

    pub fn with_max_gpu_frames(mut self, max_gpu_frames: usize) -> Self {
        self.max_gpu_frames = max_gpu_frames.max(1).min(self.capacity);
        self
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn max_gpu_frames(&self) -> usize {
        self.max_gpu_frames
    }

    pub fn gpu_frame_count(&self) -> usize {
        self.gpu_frames
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.slots.len() >= self.capacity
    }

    pub fn is_gpu_budget_full(&self) -> bool {
        self.gpu_frames >= self.max_gpu_frames
    }

    pub fn push(&mut self, slot: ReadySlot, pool: &mut FramePool) {
        if slot.frame.is_gpu()
            && self.gpu_frames >= self.max_gpu_frames
            && let Some(pos) = self.slots.iter().position(|s| s.frame.is_gpu())
            && let Some(evicted) = self.slots.remove(pos)
        {
            self.gpu_frames = self.gpu_frames.saturating_sub(1);
            pool.recycle_frame(evicted.frame);
        }
        if self.slots.len() >= self.capacity
            && let Some(evicted) = self.slots.pop_front()
        {
            if evicted.frame.is_gpu() {
                self.gpu_frames = self.gpu_frames.saturating_sub(1);
            }
            pool.recycle_frame(evicted.frame);
        }
        if slot.frame.is_gpu() {
            self.gpu_frames += 1;
        }
        self.slots.push_back(slot);
    }

    pub fn last_queued_frame(&self) -> Option<i64> {
        self.slots.back().map(|s| s.frame.index)
    }

    /// Selects the latest slot at or before `target_frame` that has its overlay, recycling skipped
    /// frames into `pool`.
    pub fn take_for_frame(&mut self, target_frame: i64, pool: &mut FramePool) -> Option<ReadySlot> {
        let is_ready = |slot: &ReadySlot| {
            slot.frame.index <= target_frame && slot.stage != SlotStage::AwaitsOverlay
        };
        let newest = self.slots.iter().rposition(is_ready)?;
        let mut chosen: Option<ReadySlot> = None;
        for _ in 0..=newest {
            let popped = self.slots.pop_front().expect("non-empty");
            if popped.frame.is_gpu() {
                self.gpu_frames = self.gpu_frames.saturating_sub(1);
            }
            if let Some(prev) = chosen.replace(popped) {
                pool.recycle_frame(prev.frame);
            }
        }
        chosen
    }

    fn remove(&mut self, frame: i64, pool: &mut FramePool) {
        let at = self.slots.iter().position(|slot| slot.frame.index == frame);
        if let Some(slot) = at.and_then(|at| self.slots.remove(at)) {
            if slot.frame.is_gpu() {
                self.gpu_frames = self.gpu_frames.saturating_sub(1);
            }
            pool.recycle_frame(slot.frame);
        }
    }

    pub fn clear(&mut self, pool: &mut FramePool) {
        while let Some(slot) = self.slots.pop_front() {
            pool.recycle_frame(slot.frame);
        }
        self.gpu_frames = 0;
    }
}

impl Default for LookaheadRing {
    fn default() -> Self {
        Self::new(Self::DEFAULT_CAPACITY)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VsyncDecision {
    pub target_pts_us: i64,
    pub target_frame: i64,
    pub at_end: bool,
    pub frame_changed: bool,
}

/// Vsync-locked frame selector driven by `PlaybackClock` and `Timecodes` (no free-running sleep timer).
#[derive(Clone, Debug, Default)]
pub struct VsyncPresenter {
    last_frame: Option<i64>,
    last_uploaded_sub_bounds: Option<SubtitleDirtyRect>,
}

impl VsyncPresenter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_frame(&self) -> Option<i64> {
        self.last_frame
    }

    pub fn reset(&mut self) {
        self.last_frame = None;
        self.last_uploaded_sub_bounds = None;
    }

    pub fn tick(
        &mut self,
        clock: &PlaybackClock,
        timecodes: &Timecodes,
        now: Instant,
    ) -> Option<VsyncDecision> {
        let count = timecodes.frame_count();
        if count <= 0 {
            return None;
        }
        let pts_us = clock.position_us(now);
        let pts_ms = pts_us / 1_000;
        let last_idx = count - 1;
        let last_end_ms = timecodes
            .frame_bounds_ms(last_idx)
            .map_or(i64::MAX, |(_, end)| end);
        let at_end = pts_ms >= last_end_ms;
        let target_frame = if at_end {
            last_idx
        } else {
            timecodes
                .frame_at_ms(pts_ms)
                .unwrap_or(0)
                .clamp(0, last_idx)
        };
        let frame_changed = self.last_frame != Some(target_frame);
        self.last_frame = Some(target_frame);
        Some(VsyncDecision {
            target_pts_us: pts_us,
            target_frame,
            at_end,
            frame_changed,
        })
    }

    /// Microsecond-precision variant of [`Self::tick`] using exact per-frame PTS when available.
    pub fn tick_us(
        &mut self,
        clock: &PlaybackClock,
        timecodes: &Timecodes,
        frame_pts_us: &[i64],
        now: Instant,
    ) -> Option<VsyncDecision> {
        if frame_pts_us.is_empty() {
            return self.tick(clock, timecodes, now);
        }
        let count = frame_pts_us.len() as i64;
        let pts_us = clock.position_us(now);
        let last_idx = count - 1;
        let default_frame_us = timecodes
            .frames_per_second()
            .filter(|&fps| fps.is_finite() && fps > 0.0)
            .map_or(0, |fps| (1_000_000.0 / fps).round() as i64);
        let last_end_us = frame_pts_us[last_idx as usize].saturating_add(default_frame_us);
        let at_end = pts_us >= last_end_us;
        let lookup_us = if clock.is_playing() {
            pts_us.saturating_add(500)
        } else {
            pts_us
        };
        let target_frame = if at_end {
            last_idx
        } else if lookup_us <= frame_pts_us[0] {
            0
        } else {
            let idx = frame_pts_us.partition_point(|&t| t <= lookup_us);
            (idx.saturating_sub(1) as i64).clamp(0, last_idx)
        };
        let frame_changed = self.last_frame != Some(target_frame);
        self.last_frame = Some(target_frame);
        Some(VsyncDecision {
            target_pts_us: pts_us,
            target_frame,
            at_end,
            frame_changed,
        })
    }

    /// Computes the GPU upload dirty rect uniting the previously uploaded subtitle bounds with `next_bounds`.
    pub fn record_subtitle_upload(
        &mut self,
        next_bounds: Option<SubtitleDirtyRect>,
    ) -> Option<SubtitleDirtyRect> {
        let upload = match (self.last_uploaded_sub_bounds, next_bounds) {
            (Some(prev), Some(cur)) => Some(dirty_rect_unite(prev, cur)),
            (Some(prev), None) => Some(prev),
            (None, Some(cur)) => Some(cur),
            (None, None) => None,
        };
        self.last_uploaded_sub_bounds = next_bounds;
        upload
    }
}

pub type FrameBuildFn = Box<dyn FnOnce(&mut FramePool) -> Option<Arc<IndexedFrame>> + Send>;

pub struct PipelineInput {
    pub start_us: i64,
    pub end_us: Option<i64>,
    pub build: FrameBuildFn,
}

#[derive(Clone, Debug)]
pub struct PipelineOutput {
    pub start_us: i64,
    pub frame: Option<Arc<IndexedFrame>>,
    pub overlay: Option<OverlayFrame>,
    pub subtitles_generation: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineCounters {
    pub ahead_planned: u64,
    pub ahead_rendered: u64,
    pub ahead_used: u64,
    pub ahead_unused: u64,
    pub ahead_withheld: u64,
}

#[derive(Clone, Debug)]
struct CachedAhead {
    time_us: i64,
    size: OverlaySize,
    subtitles_generation: u64,
    overlay: OverlayFrame,
}

#[derive(Default)]
struct PacePredictor {
    last_start_us: Option<i64>,
    last_step_us: Option<i64>,
    last_guess_us: Option<i64>,
    misses: u16,
    recorded: u32,
    withhold: bool,
}

impl PacePredictor {
    fn matches(predicted: i64, actual: i64) -> bool {
        (predicted - actual).abs() <= 1_500
    }

    fn record(&mut self, hit: bool) {
        self.misses = (self.misses << 1) | u16::from(!hit);
        self.recorded = (self.recorded + 1).min(16);
        self.withhold = self.recorded > 0 && self.misses.count_ones() * 2 >= self.recorded.max(8);
    }

    fn observe(&mut self, actual_start_us: i64, cached_pred: Option<i64>) -> bool {
        if let Some(prev) = self.last_start_us {
            if actual_start_us <= prev {
                *self = Self::default();
            } else {
                if let Some(guess) = self.last_guess_us {
                    self.record(Self::matches(guess, actual_start_us));
                }
                self.last_step_us = Some(actual_start_us - prev);
            }
        }
        self.last_start_us = Some(actual_start_us);
        cached_pred.is_some_and(|pred| Self::matches(pred, actual_start_us))
    }

    fn predict_next(&mut self, start_us: i64, end_us: Option<i64>) -> Option<i64> {
        let guess = if let Some(end) = end_us
            && end > start_us
        {
            Some(end)
        } else {
            self.last_step_us.map(|step| start_us + step)
        };
        self.last_guess_us = guess;
        if self.withhold { None } else { guess }
    }
}

struct SharedState {
    subtitles_generation: u64,
    subtitles_enabled: bool,
    screen: Option<ScreenView>,
    pending_input: Option<PipelineInput>,
    pending_output: Option<PipelineOutput>,
    output_notified: bool,
    counters: PipelineCounters,
    stopped: bool,
}

type PostCallback = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;
type DeliverCallback = Arc<dyn Fn(PipelineOutput) + Send + Sync>;

/// Asynchronous (or inline) video + subtitle presentation pipeline with latest-wins slots and 1-frame lookahead.
pub struct PlaybackPipeline {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    alive: Arc<AtomicBool>,
    inline_renderer: Option<Box<dyn SubtitleRendererPort>>,
    inline_pool: FramePool,
    deliver: Option<DeliverCallback>,
    worker: Option<JoinHandle<()>>,
}

impl PlaybackPipeline {
    /// Creates an inline pipeline that runs synchronously on the caller's thread.
    pub fn inline<R, D>(renderer: R, deliver: D) -> Self
    where
        R: SubtitleRendererPort + 'static,
        D: Fn(PipelineOutput) + Send + Sync + 'static,
    {
        Self {
            shared: Arc::new((
                Mutex::new(SharedState {
                    subtitles_generation: 0,
                    subtitles_enabled: false,
                    screen: None,
                    pending_input: None,
                    pending_output: None,
                    output_notified: false,
                    counters: PipelineCounters::default(),
                    stopped: false,
                }),
                Condvar::new(),
            )),
            alive: Arc::new(AtomicBool::new(true)),
            inline_renderer: Some(Box::new(renderer)),
            inline_pool: FramePool::default(),
            deliver: Some(Arc::new(deliver)),
            worker: None,
        }
    }

    /// Creates a worker-backed pipeline; `post` schedules delivery callbacks on the owner's thread.
    pub fn threaded<R, P, D>(mut renderer: R, post: P, deliver: D) -> Self
    where
        R: SubtitleRendererPort + 'static,
        P: Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static,
        D: Fn(PipelineOutput) + Send + Sync + 'static,
    {
        let shared = Arc::new((
            Mutex::new(SharedState {
                subtitles_generation: 0,
                subtitles_enabled: false,
                screen: None,
                pending_input: None,
                pending_output: None,
                output_notified: false,
                counters: PipelineCounters::default(),
                stopped: false,
            }),
            Condvar::new(),
        ));
        let alive = Arc::new(AtomicBool::new(true));
        let deliver_arc: DeliverCallback = Arc::new(deliver);
        let post_arc: PostCallback = Arc::new(post);

        let worker_shared = Arc::clone(&shared);
        let worker_alive = Arc::clone(&alive);
        let worker_deliver = Arc::clone(&deliver_arc);
        let worker_post = Arc::clone(&post_arc);

        let handle = thread::spawn(move || {
            let mut pool = FramePool::default();
            let mut ahead: Option<CachedAhead> = None;
            let mut predictor = PacePredictor::default();
            let mut next_ahead_job: Option<(i64, OverlaySize, u64)> = None;

            loop {
                let (input, subs_gen, subs_enabled, screen) = {
                    let (lock, cv) = &*worker_shared;
                    let mut guard = lock.lock().expect("pipeline state lock");
                    loop {
                        if guard.stopped {
                            return;
                        }
                        if let Some(inp) = guard.pending_input.take() {
                            break (
                                Some(inp),
                                guard.subtitles_generation,
                                guard.subtitles_enabled,
                                guard.screen,
                            );
                        }
                        if next_ahead_job.is_some() {
                            break (
                                None,
                                guard.subtitles_generation,
                                guard.subtitles_enabled,
                                guard.screen,
                            );
                        }
                        guard = cv.wait(guard).expect("pipeline condvar wait");
                    }
                };

                if let Some(inp) = input {
                    let frame = (inp.build)(&mut pool);
                    let mut overlay = None;
                    let mut predicted_next: Option<(i64, OverlaySize, u64)> = None;

                    if let Some(ref f) = frame
                        && subs_enabled
                    {
                        let size = overlay_size_for(f.width as i32, f.height as i32, screen);
                        let cached = ahead.take();
                        let pred_time = cached.as_ref().map(|c| c.time_us);
                        let matched_time = predictor.observe(inp.start_us, pred_time);

                        let reusable = cached.and_then(|c| {
                            if matched_time && c.size == size && c.subtitles_generation == subs_gen
                            {
                                Some(c.overlay)
                            } else {
                                let (lock, _) = &*worker_shared;
                                let mut g = lock.lock().expect("pipeline lock");
                                g.counters.ahead_unused += 1;
                                None
                            }
                        });

                        if let Some(hit) = reusable {
                            let (lock, _) = &*worker_shared;
                            let mut g = lock.lock().expect("pipeline lock");
                            g.counters.ahead_used += 1;
                            overlay = Some(hit);
                        } else if let Ok(drawn) = render_overlay(&mut renderer, inp.start_us, size)
                        {
                            overlay = Some(drawn);
                        }

                        if let Some(next_time) = predictor.predict_next(inp.start_us, inp.end_us) {
                            let (lock, _) = &*worker_shared;
                            let mut g = lock.lock().expect("pipeline lock");
                            g.counters.ahead_planned += 1;
                            predicted_next = Some((next_time, size, subs_gen));
                        } else if predictor.withhold {
                            let (lock, _) = &*worker_shared;
                            let mut g = lock.lock().expect("pipeline lock");
                            g.counters.ahead_withheld += 1;
                        }
                    } else {
                        ahead = None;
                    }

                    let out = PipelineOutput {
                        start_us: inp.start_us,
                        frame,
                        overlay,
                        subtitles_generation: subs_gen,
                    };

                    let need_notify = {
                        let (lock, _) = &*worker_shared;
                        let mut g = lock.lock().expect("pipeline lock");
                        if g.stopped {
                            return;
                        }
                        g.pending_output = Some(out);
                        if !g.output_notified {
                            g.output_notified = true;
                            true
                        } else {
                            false
                        }
                    };
                    if need_notify {
                        let sh = Arc::clone(&worker_shared);
                        let al = Arc::clone(&worker_alive);
                        let del = Arc::clone(&worker_deliver);
                        worker_post(Box::new(move || {
                            if !al.load(Ordering::Acquire) {
                                return;
                            }
                            let maybe = {
                                let (lock, _) = &*sh;
                                let mut g = lock.lock().expect("pipeline lock");
                                g.output_notified = false;
                                if g.stopped {
                                    None
                                } else {
                                    g.pending_output.take()
                                }
                            };
                            if let Some(o) = maybe
                                && al.load(Ordering::Acquire)
                            {
                                del(o);
                            }
                        }));
                    }

                    next_ahead_job = predicted_next;
                } else if let Some((next_time, size, gen_at_plan)) = next_ahead_job.take() {
                    let current_ok = {
                        let (lock, _) = &*worker_shared;
                        let g = lock.lock().expect("pipeline lock");
                        !g.stopped
                            && g.pending_input.is_none()
                            && g.subtitles_enabled
                            && g.subtitles_generation == gen_at_plan
                    };
                    if current_ok && let Ok(drawn) = render_overlay(&mut renderer, next_time, size)
                    {
                        ahead = Some(CachedAhead {
                            time_us: next_time,
                            size,
                            subtitles_generation: gen_at_plan,
                            overlay: drawn,
                        });
                        let (lock, _) = &*worker_shared;
                        let mut g = lock.lock().expect("pipeline lock");
                        g.counters.ahead_rendered += 1;
                    } else {
                        let (lock, _) = &*worker_shared;
                        let mut g = lock.lock().expect("pipeline lock");
                        g.counters.ahead_rendered += 1;
                    }
                }
            }
        });

        Self {
            shared,
            alive,
            inline_renderer: None,
            inline_pool: FramePool::default(),
            deliver: None,
            worker: Some(handle),
        }
    }

    pub fn set_subtitles(&self, generation: u64, enabled: bool) {
        let (lock, cv) = &*self.shared;
        let mut g = lock.lock().expect("pipeline lock");
        g.subtitles_generation = generation;
        g.subtitles_enabled = enabled;
        cv.notify_one();
    }

    pub fn set_screen_size(&self, screen: Option<ScreenView>) {
        let (lock, cv) = &*self.shared;
        let mut g = lock.lock().expect("pipeline lock");
        g.screen = screen;
        cv.notify_one();
    }

    pub fn counters(&self) -> PipelineCounters {
        let (lock, _) = &*self.shared;
        lock.lock().expect("pipeline lock").counters
    }

    pub fn submit(&mut self, input: PipelineInput) {
        if let Some(renderer) = self.inline_renderer.as_mut() {
            let (subs_gen, subs_enabled, screen) = {
                let (lock, _) = &*self.shared;
                let g = lock.lock().expect("pipeline lock");
                (g.subtitles_generation, g.subtitles_enabled, g.screen)
            };
            let frame = (input.build)(&mut self.inline_pool);
            let overlay = if let Some(ref f) = frame
                && subs_enabled
            {
                let size = overlay_size_for(f.width as i32, f.height as i32, screen);
                render_overlay(renderer.as_mut(), input.start_us, size).ok()
            } else {
                None
            };
            if let Some(ref deliver) = self.deliver {
                deliver(PipelineOutput {
                    start_us: input.start_us,
                    frame,
                    overlay,
                    subtitles_generation: subs_gen,
                });
            }
            return;
        }
        let (lock, cv) = &*self.shared;
        let mut g = lock.lock().expect("pipeline lock");
        g.pending_input = Some(input);
        cv.notify_one();
    }
}

impl Drop for PlaybackPipeline {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        {
            let (lock, cv) = &*self.shared;
            let mut g = lock.lock().expect("pipeline lock");
            g.stopped = true;
            g.pending_input = None;
            g.pending_output = None;
            cv.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    Closed,
    Loading,
    Ready,
    Failed,
}

/// How long a seek may hold the caller, so a quick one shows its picture at once.
const SEEK_PATIENCE: Duration = Duration::from_millis(8);
/// The next frame takes one decode, any other one everything since its keyframe.
const NEXT_FRAME_PATIENCE: Duration = Duration::from_millis(25);
/// How long an edit may hold the caller, so its text and its picture come together.
const EDIT_PATIENCE: Duration = Duration::from_millis(25);
const LONGER_THAN_ANYONE_WAITS: Duration = Duration::from_secs(1);
/// How long a frame that is due may hold the caller for its subtitles.
const DUE_FRAME_PATIENCE: Duration = Duration::from_millis(2);

/// What was drawn in no longer than `wanted` last time is worth waiting for, anything slower isn't.
fn patience_for(last: Duration, wanted: Duration) -> Duration {
    if last <= wanted {
        wanted
    } else {
        Duration::ZERO
    }
}

/// Leaves the caller at least as much time to draw as seeks held it, however fast they follow each other.
#[derive(Default)]
struct SeekPauses {
    next_wait: Option<Instant>,
}

impl SeekPauses {
    fn patience(&self, wanted: Duration, now: Instant) -> Duration {
        match self.next_wait {
            Some(next_wait) if now < next_wait => Duration::ZERO,
            _ => wanted,
        }
    }

    fn waited(&mut self, waited: Duration, now: Instant) {
        self.next_wait = Some(now + 2 * waited);
    }
}

#[derive(Clone, Debug)]
pub struct PresentedFrame {
    pub generation: u64,
    pub frame: VideoFrame,
    pub overlay: Option<OverlayFrame>,
}

/// A picture in the video's own size, which the decoder may still be working on.
pub struct OrderedPicture {
    pub width: u32,
    pub height: u32,
    overlay: Option<Receiver<Option<OverlayFrame>>>,
    index: i64,
    pts_us: i64,
    answer: Receiver<Result<BgraPicture, VideoDecodeError>>,
}

impl OrderedPicture {
    /// Waits for the subtitles, which are there only once.
    pub fn overlay(&mut self) -> Option<OverlayFrame> {
        self.overlay.take()?.recv().ok()?
    }

    /// Waits for the decoder, which finishes the picture also when the video closes meanwhile.
    pub fn wait(self) -> Result<IndexedFrame, VideoDecodeError> {
        let BgraPicture {
            width,
            height,
            stride,
            bgra,
        } = self
            .answer
            .recv()
            .unwrap_or(Err(VideoDecodeError::NotOpen))?;
        Ok(IndexedFrame {
            index: self.index,
            pts_us: self.pts_us,
            width,
            height,
            stride,
            bgra: Arc::new(bgra),
            ycbcr: None,
        })
    }
}

/// Core L0 video playback session coordinating a `VideoDecoder`, `SubtitleRendererPort`, `PlaybackClock`, and `LookaheadRing`.
pub struct VideoSession {
    state: SessionState,
    last_error: Option<String>,
    decoder: Option<DecoderSeat>,
    seeking: Option<i64>,
    seek_pauses: SeekPauses,
    reading_ahead: bool,
    unreadable_ahead: Option<(i64, VideoDecodeError)>,
    renderer: Option<RendererSeat>,
    script: u64,
    script_refused: Option<String>,
    /// Sought frames that wait for their subtitles: one that is being drawn, and the newest.
    sought: Vec<VideoFrame>,
    shown_from: Option<DrawnFrom>,
    last_draw: Duration,
    last_edit: Duration,
    clock: PlaybackClock,
    presenter: VsyncPresenter,
    ring: LookaheadRing,
    pool: FramePool,
    screen: Option<ScreenView>,
    subtitles_enabled: bool,
    subtitle_generation: u64,
    seek_generation: u64,
    play_epoch: u64,
    current_frame: i64,
    current_presented: Option<PresentedFrame>,
    pending_seek_frame: Option<i64>,
    failed_frame: Option<i64>,
    ended: bool,
    indexing_done: i64,
    indexing_total: i64,
    indexing_cancelled: bool,
    replaced_timecodes: Option<Timecodes>,
    audio_track: Option<i32>,
    document_matrix: String,
    applied_matrix: LegacyColourMatrix,
    player_colour: Option<MatrixInput>,
    is_dummy: bool,
    keeps_planes: bool,
    fonts: Vec<FontLease>,
    ass_bytes: Vec<u8>,
}

impl VideoSession {
    pub fn new(now: Instant) -> Self {
        Self {
            state: SessionState::Closed,
            last_error: None,
            decoder: None,
            seeking: None,
            seek_pauses: SeekPauses::default(),
            reading_ahead: false,
            unreadable_ahead: None,
            renderer: None,
            script: 0,
            script_refused: None,
            sought: Vec::new(),
            shown_from: None,
            last_draw: Duration::ZERO,
            last_edit: Duration::ZERO,
            clock: PlaybackClock::new(now),
            presenter: VsyncPresenter::new(),
            ring: LookaheadRing::default(),
            pool: FramePool::default(),
            screen: None,
            subtitles_enabled: false,
            subtitle_generation: 0,
            seek_generation: 0,
            play_epoch: 0,
            current_frame: 0,
            current_presented: None,
            pending_seek_frame: None,
            failed_frame: None,
            ended: false,
            indexing_done: 0,
            indexing_total: 0,
            indexing_cancelled: false,
            replaced_timecodes: None,
            audio_track: None,
            document_matrix: String::new(),
            applied_matrix: LegacyColourMatrix::default(),
            player_colour: None,
            is_dummy: false,
            keeps_planes: true,
            fonts: Vec::new(),
            ass_bytes: Vec::new(),
        }
    }

    pub fn set_renderer(&mut self, renderer: Box<dyn SubtitleRendererPort>) {
        self.forget_ahead();
        self.renderer = Some(RendererSeat::Here(renderer));
        self.seat_renderer();
        if !self.ass_bytes.is_empty() {
            let _ = self.prepare_subtitles();
            self.rerender_current_overlay();
        }
    }

    /// Subtitles are drawn on a thread of their own when the video is decoded on one. Returns
    /// whether the renderer moved there now, which has to read its script again.
    fn seat_renderer(&mut self) -> bool {
        let is_here = matches!(self.renderer, Some(RendererSeat::Here(_)));
        if !is_here || !matches!(self.decoder, Some(DecoderSeat::Thread(_))) {
            return false;
        }
        self.renderer = self.renderer.take().and_then(RendererSeat::on_a_thread);
        self.tell_whether_it_plays();
        self.draw_thread().is_some()
    }

    fn draw_thread(&self) -> Option<&DrawThread> {
        self.renderer.as_ref()?.thread()
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn metadata(&self) -> Option<VideoMetadata> {
        self.decoder.as_ref().map(|d| d.metadata())
    }

    pub fn frame_count(&self) -> i64 {
        self.decoder
            .as_ref()
            .map_or(0, |d| d.metadata().frame_count)
    }

    pub fn keyframes(&self) -> &[i64] {
        self.decoder.as_ref().map_or(&[], |d| d.keyframes())
    }

    pub fn clock(&self) -> &PlaybackClock {
        &self.clock
    }

    pub fn is_playing(&self) -> bool {
        self.clock.is_playing()
    }

    /// The frame on screen, or the one a running seek asked for.
    pub fn current_frame(&self) -> i64 {
        self.seeking.unwrap_or(self.current_frame)
    }

    pub fn shown_frame(&self) -> i64 {
        self.current_frame
    }

    /// Whether a seek still waits for its picture.
    pub fn is_seeking(&self) -> bool {
        self.seeking.is_some()
    }

    /// Whether the picture that stands still waits for its newest subtitles.
    pub fn is_drawing_subtitles(&self) -> bool {
        !self.is_playing() && !self.is_seeking() && self.redraw_order().is_some()
    }

    /// What the shown frame's subtitles should be drawn from, when they are from something else.
    fn redraw_order(&self) -> Option<DrawOrder> {
        self.draw_thread()?;
        let shown = self.current_presented.as_ref()?;
        let order = self.draw_order(Of::Shown(shown.frame.index), &shown.frame)?;
        (self.shown_from != Some((order.script, order.drawing))).then_some(order)
    }

    fn draw_order(&self, of: Of, frame: &VideoFrame) -> Option<DrawOrder> {
        self.subtitles_enabled.then(|| DrawOrder {
            of,
            drawing: self.drawing_of(frame),
            script: self.script,
        })
    }

    fn drawing_of(&self, frame: &VideoFrame) -> Drawing {
        Drawing {
            time_us: self.subtitle_time_us(frame.index).unwrap_or(frame.pts_us),
            size: overlay_size_for(frame.width as i32, frame.height as i32, self.screen),
        }
    }

    pub fn current_presented(&self) -> Option<&PresentedFrame> {
        self.current_presented.as_ref()
    }

    pub fn seek_generation(&self) -> u64 {
        self.seek_generation
    }

    pub fn play_epoch(&self) -> u64 {
        self.play_epoch
    }

    /// Whether playback reached the end of the video, until the next seek or Play.
    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn failed_frame(&self) -> Option<i64> {
        self.failed_frame
    }

    pub fn set_keeps_planes(&mut self, keeps: bool) {
        self.keeps_planes = keeps;
    }

    pub fn keeps_planes(&self) -> bool {
        self.keeps_planes
    }

    pub fn set_dummy(&mut self, is_dummy: bool) {
        self.is_dummy = is_dummy;
    }

    pub fn is_dummy(&self) -> bool {
        self.is_dummy
    }

    pub fn begin_loading(&mut self) {
        self.state = SessionState::Loading;
        self.indexing_done = 0;
        self.indexing_total = 0;
        self.indexing_cancelled = false;
    }

    pub fn report_indexing_progress(&mut self, done: i64, total: i64) -> bool {
        self.indexing_done = done;
        self.indexing_total = total;
        !self.indexing_cancelled
    }

    pub fn cancel_indexing(&mut self) {
        self.indexing_cancelled = true;
    }

    pub fn indexing_progress(&self) -> (i64, i64) {
        (self.indexing_done, self.indexing_total)
    }

    pub fn set_audio_track(&mut self, track: Option<i32>) {
        self.audio_track = track;
    }

    pub fn audio_track(&self) -> Option<i32> {
        self.audio_track
    }

    pub fn set_document_matrix(&mut self, matrix: &str) -> Option<MatrixInput> {
        self.document_matrix = matrix.to_owned();
        if self.decoder.is_some()
            && let Some(change) = self.applied_matrix.set(matrix)
        {
            self.player_colour = Some(change.input);
            return Some(change.input);
        }
        None
    }

    pub fn applied_matrix(&self) -> &LegacyColourMatrix {
        &self.applied_matrix
    }

    pub fn player_colour(&self) -> Option<MatrixInput> {
        self.player_colour
    }

    pub fn source_geometry(&self) -> Option<SourceGeometry> {
        if let Some(meta) = self.metadata()
            && meta.width > 0
            && meta.height > 0
        {
            return Some(SourceGeometry {
                width: meta.width,
                height: meta.height,
                sar_num: meta.sar_num,
                sar_den: meta.sar_den,
            });
        }
        self.current_presented.as_ref().map(|p| SourceGeometry {
            width: p.frame.width as i32,
            height: p.frame.height as i32,
            sar_num: p.frame.sar_num,
            sar_den: p.frame.sar_den,
        })
    }

    pub fn set_replaced_timecodes(&mut self, timecodes: Option<Timecodes>) {
        self.replaced_timecodes = timecodes;
    }

    pub fn replaced_timecodes(&self) -> Option<&Timecodes> {
        self.replaced_timecodes.as_ref()
    }

    /// The frame times in effect: replaced timecodes if any, else the video's own (first frame's PTS kept).
    pub fn timecodes(&self) -> Option<&Timecodes> {
        self.replaced_timecodes
            .as_ref()
            .or_else(|| self.decoder.as_ref().map(|d| d.timecodes()))
    }

    fn timecode_ms_for(tc: &Timecodes, frame: i64) -> Option<i64> {
        if frame < 0 {
            return None;
        }
        if let Some(ms) = tc.ms_at_frame(frame) {
            return Some(ms);
        }
        match tc {
            Timecodes::None => None,
            Timecodes::Cfr {
                fps_num, fps_den, ..
            } if *fps_num > 0 && *fps_den > 0 => Some(
                ((i128::from(frame) * i128::from(*fps_den) * 1000) / i128::from(*fps_num)) as i64,
            ),
            Timecodes::Vfr {
                pts_ms,
                default_frame_ms,
            } if !pts_ms.is_empty() => {
                let extra = frame - (pts_ms.len() as i64 - 1);
                let step = if pts_ms.len() >= 2 {
                    let tail = pts_ms[pts_ms.len() - 1] - pts_ms[pts_ms.len() - 2];
                    if tail > 0 {
                        tail as f64
                    } else {
                        *default_frame_ms
                    }
                } else {
                    *default_frame_ms
                };
                Some(pts_ms[pts_ms.len() - 1] + (extra as f64 * step).round() as i64)
            }
            _ => None,
        }
    }

    /// Presentation timestamp for subtitles (honors replaced timecodes when installed).
    pub fn subtitle_time_us(&self, frame: i64) -> Option<i64> {
        if let Some(ref tc) = self.replaced_timecodes {
            return Self::timecode_ms_for(tc, frame).map(|ms| ms * 1_000);
        }
        self.video_frame_start_us(frame)
    }

    /// Video stream's own timestamp in microseconds (ignoring replaced timecodes).
    pub fn video_frame_start_us(&self, frame: i64) -> Option<i64> {
        let dec = self.decoder.as_ref()?;
        if let Ok(idx) = usize::try_from(frame)
            && let Some(&us) = dec.frame_pts_us().get(idx)
        {
            return Some(us);
        }
        Self::timecode_ms_for(dec.timecodes(), frame).map(|ms| ms * 1_000)
    }

    pub fn frame_start_us(&self, frame: i64) -> Option<i64> {
        self.subtitle_time_us(frame)
    }

    pub fn frame_at_us(&self, time_us: i64) -> Option<i64> {
        if let Some(ref tc) = self.replaced_timecodes {
            return tc.frame_at_ms(time_us / 1_000);
        }
        let dec = self.decoder.as_ref()?;
        let pts = dec.frame_pts_us();
        if !pts.is_empty() {
            if time_us <= pts[0] {
                return Some(0);
            }
            let idx = pts.partition_point(|&t| t <= time_us);
            return Some(idx.saturating_sub(1).min(pts.len() - 1) as i64);
        }
        dec.timecodes().frame_at_ms(time_us / 1_000)
    }

    pub fn set_screen_view(&mut self, screen: Option<ScreenView>) {
        if self.screen == screen {
            return;
        }
        self.screen = screen;
        self.rerender_current_overlay();
        if !self.wait_for_redraw(patience_for(self.last_draw, SEEK_PATIENCE)) {
            self.last_draw = self.last_draw.max(LONGER_THAN_ANYONE_WAITS);
        }
    }

    /// The fonts handed to the subtitle renderer besides the installed ones.
    pub fn fonts(&self) -> &[FontLease] {
        &self.fonts
    }

    pub fn set_fonts(&mut self, fonts: Vec<FontLease>) {
        self.fonts = fonts;
        if !self.ass_bytes.is_empty() {
            let _ = self.prepare_subtitles();
            self.draw_waiting_again();
        }
    }

    /// Shows these subtitles, at once or when [`Self::receive`] or [`Self::on_vsync`] finds them
    /// drawn. A script that the renderer refuses only later takes the subtitles away then.
    pub fn set_subtitles(&mut self, ass_bytes: Vec<u8>) -> Result<u64, String> {
        self.ass_bytes = ass_bytes;
        self.script_refused = None;
        let prepared = self.prepare_subtitles();
        self.rerender_current_overlay();
        if !self.wait_for_redraw(patience_for(self.last_edit, EDIT_PATIENCE)) {
            self.last_edit = self.last_edit.max(LONGER_THAN_ANYONE_WAITS);
        }
        self.script_refused.take().map_or(prepared, Err)
    }

    /// Whether the newest subtitles are on screen now. While they aren't, nobody waits for others.
    fn wait_for_redraw(&mut self, patience: Duration) -> bool {
        let until = Instant::now() + patience;
        while self.is_drawing_subtitles() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            self.take_drawn(left);
        }
        true
    }

    fn refresh_applied_matrix(&mut self) {
        if let Some(meta) = self.metadata() {
            self.player_colour = self.applied_matrix.open(
                meta.color_space,
                meta.color_range,
                meta.width,
                meta.height,
                &self.document_matrix,
            );
        }
    }

    /// Draws the shown frame's subtitles again.
    pub fn rerender_current_overlay(&mut self) {
        if self.draw_thread().is_some() {
            return self.draw_waiting_again();
        }
        if !self.subtitles_enabled {
            if let Some(ref mut p) = self.current_presented {
                p.overlay = None;
            }
            return;
        }
        let Some((w, h, frame_idx, pts_us)) = self.current_presented.as_ref().map(|p| {
            (
                p.frame.width as i32,
                p.frame.height as i32,
                p.frame.index,
                p.frame.pts_us,
            )
        }) else {
            return;
        };
        let sub_us = self.subtitle_time_us(frame_idx).unwrap_or(pts_us);
        if let Some(RendererSeat::Here(renderer)) = &mut self.renderer {
            let size = overlay_size_for(w, h, self.screen);
            if let Ok(ov) = render_overlay(renderer.as_mut(), sub_us, size)
                && let Some(ref mut p) = self.current_presented
            {
                p.overlay = Some(ov);
            }
        }
    }

    /// Every frame that isn't shown yet gets its subtitles from the script and size of now, and so
    /// does the shown one when it stands still.
    fn draw_waiting_again(&mut self) {
        let Some(RendererSeat::Thread(thread)) = &self.renderer else {
            return;
        };
        if !self.subtitles_enabled {
            thread.forget(|_| true);
            for slot in &mut self.ring.slots {
                slot.overlay = None;
                slot.stage = SlotStage::Ready;
            }
            if let Some(shown) = &mut self.current_presented {
                shown.overlay = None;
            }
            self.shown_from = None;
            let newest = self.sought.pop();
            for older in std::mem::take(&mut self.sought) {
                self.pool.recycle_frame(older);
            }
            if let Some(newest) = newest {
                self.show_sought(newest);
            }
            return;
        }
        for slot in &self.ring.slots {
            if let Some(order) = self.draw_order(Of::Ahead(slot.frame.index), &slot.frame) {
                thread.order(order);
            }
        }
        for slot in &mut self.ring.slots {
            slot.stage = SlotStage::AwaitsOverlay;
        }
        if let Some(newest) = self.sought.last()
            && let Some(order) = self.draw_order(Of::Sought(newest.index), newest)
        {
            thread.order(order);
        }
        self.redraw_shown();
    }

    fn redraw_shown(&self) {
        if !self.is_playing()
            && !self.is_seeking()
            && let Some(order) = self.redraw_order()
            && let Some(thread) = self.draw_thread()
        {
            thread.order(order);
        }
    }

    /// Takes in what the drawing thread finished, waiting up to `patience` for the first of it.
    fn take_drawn(&mut self, patience: Duration) {
        let Some(finished) = self.draw_thread().map(|thread| thread.collect(patience)) else {
            return;
        };
        if let Some((script, why)) = finished.refused_script
            && script == self.script
        {
            self.script_refused = Some(why);
            self.subtitles_enabled = false;
            self.draw_waiting_again();
            return;
        }
        for drawn in finished.drawn {
            let last = match drawn.read_script_first {
                true => &mut self.last_edit,
                false => &mut self.last_draw,
            };
            *last = drawn.took;
            let from = (drawn.order.script, drawn.order.drawing);
            let overlay = drawn.overlay.filter(|_| self.subtitles_enabled);
            match drawn.order.of {
                Of::Sought(frame) => {
                    let Some(at) = self.sought.iter().position(|f| f.index == frame) else {
                        continue;
                    };
                    let mut reached: Vec<VideoFrame> = self.sought.drain(..=at).collect();
                    if let Some(frame) = reached.pop() {
                        self.show_sought_with(frame, overlay, Some(from));
                    }
                    for older in reached {
                        self.pool.recycle_frame(older);
                    }
                }
                Of::Shown(frame) => {
                    if let Some(shown) = &mut self.current_presented
                        && shown.frame.index == frame
                    {
                        shown.overlay = overlay.or(shown.overlay.take());
                        self.shown_from = Some(from);
                    }
                }
                Of::Ahead(frame) => self.take_drawn_ahead(frame, overlay, from),
            }
        }
        self.redraw_shown();
    }

    /// A frame that is late already is shown as it was drawn; the next ones have the newest text.
    fn take_drawn_ahead(&mut self, frame: i64, overlay: Option<OverlayFrame>, from: DrawnFrom) {
        let is_late = self.presenter.last_frame().is_some_and(|due| frame <= due);
        let mut slots = self.ring.slots.iter();
        let Some(at) = slots.position(|slot| slot.frame.index == frame) else {
            return;
        };
        let wanted = self.draw_order(Of::Ahead(frame), &self.ring.slots[at].frame);
        let is_wanted = wanted.is_some_and(|order| (order.script, order.drawing) == from);
        if is_wanted || is_late {
            let slot = &mut self.ring.slots[at];
            slot.overlay = overlay;
            slot.stage = SlotStage::Drawn(from);
        } else if let Some((order, thread)) = wanted.zip(self.draw_thread()) {
            thread.order(order);
        }
    }

    fn show_sought(&mut self, frame: VideoFrame) {
        let order = self.draw_order(Of::Sought(frame.index), &frame);
        let Some((order, thread)) = order.zip(self.draw_thread()) else {
            let overlay = self.frame_overlay(&frame);
            return self.show_sought_with(frame, overlay, None);
        };
        let replaced = thread.order(order);
        let known = [replaced, Some(frame.index)];
        let sought = std::mem::take(&mut self.sought);
        for older in sought {
            if known.contains(&Some(older.index)) {
                self.pool.recycle_frame(older);
            } else {
                self.sought.push(older);
            }
        }
        self.sought.push(frame);
    }

    fn show_sought_with(
        &mut self,
        frame: VideoFrame,
        overlay: Option<OverlayFrame>,
        from: Option<DrawnFrom>,
    ) {
        self.seeking.take_if(|target| *target == frame.index);
        self.install_presented(frame, overlay);
        self.shown_from = from;
    }

    fn prepare_subtitles(&mut self) -> Result<u64, String> {
        let prepared = self.prepare_script();
        self.subtitles_enabled = prepared.is_ok() && !self.ass_bytes.is_empty();
        prepared
    }

    fn prepare_script(&mut self) -> Result<u64, String> {
        let snap = RenderSnapshot {
            script: self.ass_bytes.clone(),
            fonts: self.fonts.clone(),
            default_family: String::new(),
            system_fonts: true,
        };
        self.subtitle_generation = match &mut self.renderer {
            Some(RendererSeat::Here(renderer)) => {
                renderer.prepare(snap).map_err(|e| format!("{e:?}"))?
            }
            Some(RendererSeat::Thread(thread)) => {
                self.script += 1;
                thread.read_script(self.script, snap);
                self.script
            }
            None => self.subtitle_generation.wrapping_add(1),
        };
        Ok(self.subtitle_generation)
    }

    pub fn open_decoder(
        &mut self,
        decoder: Box<dyn VideoDecoder>,
        now: Instant,
    ) -> Result<(), VideoDecodeError> {
        self.open_seat(DecoderSeat::Here(decoder), now)
    }

    /// Opens `decoder` on a thread of its own. Pictures then arrive through [`Self::receive`] and [`Self::on_vsync`].
    pub fn open_threaded_decoder(
        &mut self,
        decoder: Box<dyn VideoDecoder>,
        now: Instant,
    ) -> Result<(), VideoDecodeError> {
        let thread =
            DecodeThread::start(decoder).map_err(|e| VideoDecodeError::Backend(e.to_string()))?;
        self.open_seat(DecoderSeat::Thread(thread), now)
    }

    fn open_seat(&mut self, seat: DecoderSeat, now: Instant) -> Result<(), VideoDecodeError> {
        let pending = self.pending_seek_frame.take();
        self.close(now);
        self.decoder = Some(seat);
        if self.seat_renderer() {
            let _ = self.prepare_subtitles();
        }
        self.state = SessionState::Ready;
        self.last_error = None;
        self.failed_frame = None;
        self.ended = false;
        self.refresh_applied_matrix();
        let initial = pending.unwrap_or(0);
        self.seek_frame(initial, now)
    }

    pub fn fail_open(&mut self, message: impl Into<String>, now: Instant) {
        self.close(now);
        self.state = SessionState::Failed;
        self.last_error = Some(message.into());
    }

    pub fn close(&mut self, now: Instant) {
        self.stop_clock(now);
        self.clock.seek_us(0, now);
        self.play_epoch = self.play_epoch.wrapping_add(1);
        self.seek_generation = self.seek_generation.wrapping_add(1);
        self.presenter.reset();
        self.seeking = None;
        self.forget_ahead();
        self.sought.clear();
        self.shown_from = None;
        if let Some(thread) = self.draw_thread() {
            thread.forget(|_| true);
        }
        if let Some(prev) = self.current_presented.take() {
            self.pool.recycle_frame(prev.frame);
        }
        self.pool.clear();
        self.decoder = None;
        self.current_frame = 0;
        self.failed_frame = None;
        self.ended = false;
        self.state = SessionState::Closed;
    }

    fn run_clock(&mut self, now: Instant) {
        self.clock.resume(now);
        self.tell_whether_it_plays();
    }

    fn stop_clock(&mut self, now: Instant) {
        self.clock.pause(now);
        self.tell_whether_it_plays();
    }

    fn tell_whether_it_plays(&self) {
        if let Some(thread) = self.draw_thread() {
            thread.set_playing(self.is_playing());
        }
    }

    pub fn play(&mut self, now: Instant) -> bool {
        if self.state != SessionState::Ready {
            return false;
        }
        self.failed_frame = None;
        self.ended = false;
        self.run_clock(now);
        self.start_reading_ahead();
        true
    }

    pub fn pause(&mut self, now: Instant) {
        self.stop_clock(now);
        self.play_epoch = self.play_epoch.wrapping_add(1);
    }

    pub fn set_rate(&mut self, rate: f64, now: Instant) {
        self.clock.set_rate(rate, now);
    }

    /// Re-anchors playback on the audio output's position, so video follows the sound.
    pub fn sync_audio_master_us(&mut self, audio_pts_us: i64, now: Instant) {
        if self.clock.is_playing() {
            self.clock.sync_audio_master_us(audio_pts_us, now);
        }
    }

    pub fn set_loop_range_us(&mut self, range: Option<(i64, i64)>) {
        self.clock
            .set_loop_range_us(range.map(|(s, e)| hikari_seams::PlaybackRangeUs::new(s, e)));
    }

    /// Plays from `start_ms` to the last frame before `end_ms` (optionally looping).
    pub fn play_line(&mut self, start_ms: i64, end_ms: i64, looped: bool, now: Instant) -> bool {
        if self.state != SessionState::Ready {
            return false;
        }
        let start_frame = self.frame_at_us(start_ms * 1_000).unwrap_or(0);
        let end_frame = self.frame_before_end_ms(end_ms).unwrap_or(start_frame);
        let start_us = self
            .video_frame_start_us(start_frame)
            .unwrap_or(start_ms * 1_000);
        let end_us = self
            .video_frame_start_us(end_frame)
            .unwrap_or(end_ms * 1_000)
            .max(start_us);
        let _ = self.seek_frame(start_frame, now);
        self.set_loop_range_us(if looped {
            Some((start_us, end_us))
        } else {
            None
        });
        self.play(now)
    }

    /// First frame shown at or after `start_ms` (a line's first frame).
    pub fn frame_at_or_after_ms(&self, start_ms: i64) -> Option<i64> {
        let start_us = start_ms.saturating_mul(1_000);
        let near = self.frame_at_us(start_us.saturating_sub(1))?;
        (near..self.frame_count()).find(|&frame| {
            self.subtitle_time_us(frame)
                .is_some_and(|us| us >= start_us)
        })
    }

    /// Frame starts as the legacy whole-millisecond timebase the timing commands use.
    pub fn legacy_timebase(&self) -> LegacyTimebase {
        let (starts, fps) = self.legacy_timebase_parts();
        LegacyTimebase::new(starts, fps)
    }

    /// Frame start times (ms) and the nominal frame rate behind [`Self::legacy_timebase`].
    pub fn legacy_timebase_parts(&self) -> (Vec<i32>, f64) {
        let starts = (0..self.frame_count())
            .filter_map(|frame| self.subtitle_time_us(frame))
            .map(|us| i32::try_from(us / 1_000).unwrap_or(i32::MAX))
            .collect();
        let fps = self.metadata().map_or(0.0, |m| {
            if m.duration_ms > 0 {
                m.frame_count as f64 * 1_000.0 / m.duration_ms as f64
            } else {
                0.0
            }
        });
        (starts, fps)
    }

    pub fn frame_before_end_ms(&self, end_ms: i64) -> Option<i64> {
        let tc = self
            .replaced_timecodes
            .as_ref()
            .or_else(|| self.decoder.as_ref().map(|d| d.timecodes()))?;
        tc.frame_at_ms_for(end_ms, true)
    }

    pub fn seek_to_end_ms(&mut self, end_ms: i64, now: Instant) -> Result<(), VideoDecodeError> {
        let target = self
            .frame_before_end_ms(end_ms)
            .ok_or(VideoDecodeError::NotOpen)?;
        self.seek_frame(target, now)
    }

    /// Restarts from frame 0 and toggles play state (paused -> play from 0; playing -> pause at 0).
    pub fn restart_toggled(&mut self, now: Instant) -> bool {
        if self.state != SessionState::Ready {
            return false;
        }
        let was_playing = self.is_playing();
        if was_playing {
            self.pause(now);
            let _ = self.seek_frame(0, now);
        } else {
            let _ = self.seek_frame(0, now);
            let _ = self.play(now);
        }
        true
    }

    /// Jumps by `delta` frames from the current playing frame while continuing playback.
    pub fn jump_while_playing(&mut self, delta: i64, now: Instant) -> Result<(), VideoDecodeError> {
        let was_playing = self.is_playing();
        let target = self.current_frame().saturating_add(delta);
        self.seek_frame(target, now)?;
        if was_playing {
            self.run_clock(now);
        }
        Ok(())
    }

    pub fn seek_chapter(
        &mut self,
        chapters_ms: &[i32],
        prev_chap: &mut i32,
        forward: bool,
        now: Instant,
    ) -> Option<i64> {
        let cur_ms = (self.frame_start_us(self.current_frame())? / 1_000) as i32;
        let next_idx = if forward {
            next_chapter(chapters_ms, cur_ms, prev_chap)
        } else {
            previous_chapter(chapters_ms, cur_ms, prev_chap)
        }?;
        let next_ms = *chapters_ms.get(usize::try_from(next_idx).ok()?)?;
        let target = self.frame_at_us(i64::from(next_ms) * 1_000)?;
        self.seek_frame(target, now).ok()?;
        Some(target)
    }

    pub fn current_chapter_index(&self, chapters_ms: &[i32]) -> Option<usize> {
        let cur_ms = (self.frame_start_us(self.current_frame())? / 1_000) as i32;
        let idx = current_chapter(chapters_ms, cur_ms);
        usize::try_from(idx).ok()
    }

    /// Accepts an asynchronously rendered paused frame/overlay only if its `seek_generation` is still current.
    pub fn accept_paused_result(
        &mut self,
        generation: u64,
        frame: VideoFrame,
        overlay: Option<OverlayFrame>,
    ) -> bool {
        if self.state != SessionState::Ready || generation != self.seek_generation {
            self.pool.recycle_frame(frame);
            return false;
        }
        self.current_frame = frame.index;
        self.failed_frame = None;
        self.ended = false;
        if let Some(prev) = self.current_presented.replace(PresentedFrame {
            generation,
            frame,
            overlay,
        }) {
            self.pool.recycle_frame(prev.frame);
        }
        true
    }

    /// Accepts an asynchronously rendered playing frame, dropping frames from before a pause/close or older than shown.
    pub fn accept_playing_frame(
        &mut self,
        epoch: u64,
        frame: VideoFrame,
        overlay: Option<OverlayFrame>,
    ) -> bool {
        if self.state != SessionState::Ready || !self.is_playing() || epoch != self.play_epoch {
            self.pool.recycle_frame(frame);
            return false;
        }
        if let Some(ref cur) = self.current_presented
            && frame.index < cur.frame.index
        {
            self.pool.recycle_frame(frame);
            return false;
        }
        self.install_presented(frame, overlay);
        true
    }

    /// Seeks to `frame` (clamped to `[0, frame_count - 1]`), or queues it while closed/loading.
    /// On a decoder thread the picture may come later; the newest seek replaces the ones before it.
    pub fn seek_frame(&mut self, frame: i64, now: Instant) -> Result<(), VideoDecodeError> {
        self.seek_frame_within(SEEK_PATIENCE, frame, now)
    }

    fn seek_frame_within(
        &mut self,
        patience: Duration,
        frame: i64,
        now: Instant,
    ) -> Result<(), VideoDecodeError> {
        let count = self.frame_count();
        if count <= 0 {
            self.pending_seek_frame = Some(frame.max(0));
            return Err(VideoDecodeError::NotOpen);
        }
        let target = frame.clamp(0, count - 1);
        let target_us = self.video_frame_start_us(target).unwrap_or(0);
        self.clock.seek_us(target_us, now);
        self.forget_ahead();
        self.seek_generation = self.seek_generation.wrapping_add(1);
        if let Some(DecoderSeat::Thread(thread)) = &self.decoder {
            thread.seek(target);
            if let Some(drawing) = self.draw_thread() {
                drawing.forget(|of| matches!(of, Of::Shown(_)));
            }
            self.seeking = Some(target);
            self.failed_frame = None;
            self.ended = false;
            let patience = self.seek_pauses.patience(patience, now);
            let started = Instant::now();
            let received = self.receive_within(patience);
            if !patience.is_zero() {
                self.seek_pauses.waited(started.elapsed(), now);
            }
            return received;
        }
        match self.decode_and_render(target) {
            Ok((frame, overlay)) => {
                self.failed_frame = None;
                self.ended = false;
                self.install_presented(frame, overlay);
                Ok(())
            }
            Err(e) => {
                self.failed_frame = Some(target);
                Err(e)
            }
        }
    }

    /// Hands over the memory of the presented picture, which the session then no longer has.
    /// Bring it back with [`Self::give_back`].
    pub fn take_picture(&mut self) -> Option<CpuPlanes> {
        match &mut self.current_presented.as_mut()?.frame.storage {
            FrameStorage::Cpu(picture) if picture.planes[0].is_some() => {
                Some(std::mem::take(picture))
            }
            FrameStorage::Cpu(_) | FrameStorage::Gpu(_) | FrameStorage::Lent(_) => None,
        }
    }

    /// The caller has its own copy of the presented picture now.
    pub fn forget_presented_memory(&mut self) {
        if let Some(presented) = &mut self.current_presented {
            presented.frame.storage = FrameStorage::Cpu(CpuPlanes::default());
        }
    }

    pub fn give_back(&mut self, buffers: impl IntoIterator<Item = Vec<u8>>) {
        for buffer in buffers {
            self.pool.recycle_vec(buffer);
        }
    }

    /// Frees the pictures decoded ahead. Playing on decodes them again.
    pub fn rest(&mut self) {
        if self.is_playing() || self.is_seeking() {
            return;
        }
        self.forget_ahead();
        self.pool.clear();
        if let Some(DecoderSeat::Thread(thread)) = &self.decoder {
            thread.rest();
        }
    }

    /// Why playing went back to the slower decoder, told once.
    pub fn take_fallback_reason(&self) -> Option<String> {
        match &self.decoder {
            Some(DecoderSeat::Thread(thread)) => thread.take_fallback_reason(),
            _ => None,
        }
    }

    /// Takes in what the decoder thread finished. Fails when it could not decode the frame a seek asked for.
    pub fn receive(&mut self) -> Result<(), VideoDecodeError> {
        self.receive_within(Duration::ZERO)
    }

    fn receive_within(&mut self, patience: Duration) -> Result<(), VideoDecodeError> {
        let until = Instant::now() + patience;
        let Some(DecoderSeat::Thread(thread)) = &self.decoder else {
            return Ok(());
        };
        let mut result = Ok(());
        for finished in thread.collect(patience) {
            let Finished {
                order,
                frame: index,
                decoded,
            } = finished;
            match (order, decoded) {
                (Order::Seek, Ok(frame)) => self.show_sought(frame),
                (Order::Seek, Err(_)) if self.seeking != Some(index) => {}
                (Order::Seek, Err(error)) => {
                    self.seeking = None;
                    self.failed_frame = Some(index);
                    result = Err(error);
                }
                (Order::Ahead(_), Ok(frame)) => self.queue_ahead(frame),
                (Order::Ahead(_), Err(error)) => self.unreadable_ahead = Some((index, error)),
            }
        }
        let left = until.saturating_duration_since(Instant::now());
        self.take_drawn(match self.sought.is_empty() {
            true => Duration::ZERO,
            false => patience_for(self.last_draw, left),
        });
        self.return_buffers();
        result
    }

    fn queue_ahead(&mut self, frame: VideoFrame) {
        let order = self.draw_order(Of::Ahead(frame.index), &frame);
        let (overlay, stage) = match order.zip(self.draw_thread()) {
            Some((order, thread)) => {
                thread.order(order);
                (None, SlotStage::AwaitsOverlay)
            }
            None => (self.frame_overlay(&frame), SlotStage::Ready),
        };
        let slot = ReadySlot {
            frame,
            overlay,
            subtitle_generation: self.subtitle_generation,
            stage,
        };
        self.ring.push(slot, &mut self.pool);
    }

    /// The decoder thread fills the memory of pictures that are no longer shown.
    fn return_buffers(&mut self) {
        if let Some(DecoderSeat::Thread(thread)) = &self.decoder {
            let room = self.ring.capacity().saturating_sub(self.ring.len());
            thread.make_room(room, self.pool.take_all());
        }
    }

    fn forget_ahead(&mut self) {
        self.ring.clear(&mut self.pool);
        self.reading_ahead = false;
        self.unreadable_ahead = None;
        if let Some(DecoderSeat::Thread(thread)) = &self.decoder {
            thread.stop_reading_ahead();
        }
        if let Some(thread) = self.draw_thread() {
            thread.forget(|of| matches!(of, Of::Ahead(_)));
        }
        self.return_buffers();
    }

    fn start_reading_ahead(&mut self) {
        if self.seeking.is_none() && !self.reading_ahead {
            self.read_ahead_from(self.current_frame + 1);
        }
    }

    fn read_ahead_from(&mut self, frame: i64) {
        let count = self.frame_count();
        if let Some(DecoderSeat::Thread(thread)) = &self.decoder {
            thread.read_ahead(frame, count);
            self.reading_ahead = true;
        }
    }

    /// Whether playback went back to an earlier part, not just a frame or two to meet the sound.
    fn jumped_back(&self, previous_target: Option<i64>, target: i64) -> bool {
        let back = previous_target.map_or(0, |previous| previous - target);
        if back <= 0 {
            return false;
        }
        if self.clock.loop_range_us().is_some() {
            return true;
        }
        if let (Some(prev_us), Some(target_us)) = (
            previous_target.and_then(|f| self.video_frame_start_us(f)),
            self.video_frame_start_us(target),
        ) {
            return prev_us.saturating_sub(target_us) > 250_000;
        }
        back > self.ring.capacity() as i64
    }

    pub fn seek_us(&mut self, time_us: i64, now: Instant) -> Result<(), VideoDecodeError> {
        let target = self.frame_at_us(time_us).ok_or(VideoDecodeError::NotOpen)?;
        self.seek_frame(target, now)
    }

    pub fn step_frames(&mut self, delta: i64, now: Instant) -> Result<(), VideoDecodeError> {
        self.stop_clock(now);
        let target = self.current_frame().saturating_add(delta);
        let patience = if delta == 1 {
            NEXT_FRAME_PATIENCE
        } else {
            SEEK_PATIENCE
        };
        self.seek_frame_within(patience, target, now)
    }

    /// Steps to the next or previous keyframe relative to `current_frame`.
    pub fn step_keyframe(&mut self, forward: bool, now: Instant) -> Result<(), VideoDecodeError> {
        let kfs = self.keyframes();
        if kfs.is_empty() {
            return self.step_frames(if forward { 1 } else { -1 }, now);
        }
        let cur = self.current_frame();
        let target = if forward {
            kfs.iter()
                .copied()
                .find(|&k| k > cur)
                .unwrap_or_else(|| self.frame_count().saturating_sub(1))
        } else {
            kfs.iter().rev().copied().find(|&k| k < cur).unwrap_or(0)
        };
        self.stop_clock(now);
        self.seek_frame(target, now)
    }

    /// Pre-decodes up to `ring.capacity()` frames ahead of `current_frame`.
    pub fn fill_lookahead(&mut self) -> Result<usize, VideoDecodeError> {
        let count = self.frame_count();
        if count <= 0 {
            return Ok(0);
        }
        if matches!(self.decoder, Some(DecoderSeat::Thread(_))) {
            self.start_reading_ahead();
            return Ok(0);
        }
        let mut added = 0;
        while !self.ring.is_full() {
            let next_frame = self
                .ring
                .last_queued_frame()
                .map_or(self.current_frame + 1, |f| f + 1);
            if next_frame >= count {
                break;
            }
            let (frame, overlay) = self.decode_and_render(next_frame)?;
            self.ring.push(
                ReadySlot {
                    frame,
                    overlay,
                    subtitle_generation: self.subtitle_generation,
                    stage: SlotStage::Ready,
                },
                &mut self.pool,
            );
            added += 1;
        }
        Ok(added)
    }

    /// Vsync tick: advances presentation from `PlaybackClock` at `now`, pausing cleanly at EOF on the last frame.
    pub fn on_vsync(&mut self, now: Instant) -> Result<Option<VsyncDecision>, VideoDecodeError> {
        if self.state != SessionState::Ready {
            return Ok(None);
        }
        let previous_target = self.presenter.last_frame();
        let decision = {
            let dec = self.decoder.as_ref().ok_or(VideoDecodeError::NotOpen)?;
            self.presenter
                .tick_us(&self.clock, dec.timecodes(), dec.frame_pts_us(), now)
        };
        let Some(decision) = decision else {
            return Ok(None);
        };
        if matches!(self.decoder, Some(DecoderSeat::Thread(_))) {
            return self.present_from_thread(decision, previous_target, now);
        }
        let shown = self.current_presented.as_ref().map(|p| p.frame.index);
        if shown.is_none() || (decision.frame_changed && shown != Some(decision.target_frame)) {
            if let Some(slot) = self
                .ring
                .take_for_frame(decision.target_frame, &mut self.pool)
                && slot.frame.index == decision.target_frame
            {
                self.install_slot(slot);
            } else if let Err(error) = self.present_frame(decision.target_frame) {
                self.failed_frame = Some(decision.target_frame);
                return Err(error);
            }
        }
        if decision.at_end && self.clock.is_playing() && self.clock.loop_range_us().is_none() {
            self.stop_clock(now);
            self.ended = true;
        }
        Ok(Some(decision))
    }

    /// Shows the newest finished picture that is due. A late one leaves the picture before it on screen.
    fn present_from_thread(
        &mut self,
        decision: VsyncDecision,
        previous_target: Option<i64>,
        now: Instant,
    ) -> Result<Option<VsyncDecision>, VideoDecodeError> {
        self.receive()?;
        if self.is_seeking() {
            return Ok(Some(decision));
        }
        let target = decision.target_frame;
        if target != self.current_frame && self.jumped_back(previous_target, target) {
            self.forget_ahead();
            self.read_ahead_from(target);
        }
        self.start_reading_ahead();
        self.wait_for_due(target);
        if let Some(slot) = self.ring.take_for_frame(target, &mut self.pool) {
            self.install_slot(slot);
        }
        self.leave_out_late(target);
        if let Some((frame, error)) = self.unreadable_ahead.take_if(|(frame, _)| *frame <= target) {
            self.reading_ahead = false;
            self.failed_frame = Some(frame);
            return Err(error);
        }
        self.catch_up_with(target);
        self.return_buffers();
        if decision.at_end
            && self.current_frame == target
            && self.clock.is_playing()
            && self.clock.loop_range_us().is_none()
        {
            self.stop_clock(now);
            self.ended = true;
        }
        Ok(Some(decision))
    }

    fn wait_for_due(&mut self, target: i64) {
        let mut slots = self.ring.slots.iter();
        let due = slots.rfind(|slot| slot.frame.index <= target);
        if due.is_some_and(|slot| slot.stage == SlotStage::AwaitsOverlay) {
            self.take_drawn(patience_for(self.last_draw, DUE_FRAME_PATIENCE));
        }
    }

    /// Slow subtitles cost frames: the one being drawn is still shown, and then the newest that is due.
    fn leave_out_late(&mut self, target: i64) {
        let shown = self.current_frame;
        let Some(thread) = self.draw_thread() else {
            return;
        };
        thread.forget(|of| matches!(of, Of::Ahead(frame) if frame <= shown));
        for frame in thread.leave_out_late(target) {
            self.ring.remove(frame, &mut self.pool);
        }
    }

    /// Only a keyframe saves work: every other picture that is late has to be decoded anyway, so it is shown.
    fn catch_up_with(&self, target: i64) {
        let Some(DecoderSeat::Thread(thread)) = &self.decoder else {
            return;
        };
        let keyframes = thread.keyframes();
        let reached = keyframes.partition_point(|&k| k <= target);
        if let Some(&keyframe) = keyframes[..reached].last()
            && keyframe > self.current_frame
        {
            thread.skip_to(keyframe);
        }
    }

    fn install_slot(&mut self, slot: ReadySlot) {
        if let SlotStage::Drawn(from) = slot.stage {
            self.install_presented(slot.frame, slot.overlay);
            self.shown_from = Some(from);
            return;
        }
        let overlay =
            if self.subtitles_enabled && slot.subtitle_generation == self.subtitle_generation {
                slot.overlay
            } else {
                self.frame_overlay(&slot.frame)
            };
        self.install_presented(slot.frame, overlay);
    }

    fn decode_and_render(
        &mut self,
        frame_index: i64,
    ) -> Result<(VideoFrame, Option<OverlayFrame>), VideoDecodeError> {
        let Some(DecoderSeat::Here(decoder)) = &mut self.decoder else {
            return Err(VideoDecodeError::NotOpen);
        };
        let frame = decoder.decode_frame(frame_index, &mut self.pool)?;
        let overlay = self.frame_overlay(&frame);
        Ok((frame, overlay))
    }

    /// Orders the picture of `index` with its whole subtitle picture and leaves the shown frame alone.
    pub fn order_picture(
        &mut self,
        index: i64,
        with_subtitles: bool,
    ) -> Result<OrderedPicture, VideoDecodeError> {
        let decoder = self.decoder.as_mut().ok_or(VideoDecodeError::NotOpen)?;
        let VideoMetadata { width, height, .. } = decoder.metadata();
        let answer = decoder.picture(index);
        let pts_us = self.subtitle_time_us(index).unwrap_or_default();
        let size = overlay_size_for(width, height, None);
        let drawing = Drawing {
            time_us: pts_us,
            size,
        };
        let renderer = self.renderer.as_mut();
        let overlay = renderer
            .filter(|_| with_subtitles && self.subtitles_enabled)
            .map(|renderer| renderer.picture(drawing));
        Ok(OrderedPicture {
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            overlay,
            index,
            pts_us,
            answer,
        })
    }

    fn frame_overlay(&mut self, frame: &VideoFrame) -> Option<OverlayFrame> {
        if !self.subtitles_enabled {
            return None;
        }
        let drawing = self.drawing_of(frame);
        self.renderer.as_mut()?.picture(drawing).recv().ok()?
    }

    fn present_frame(&mut self, frame_index: i64) -> Result<(), VideoDecodeError> {
        let (frame, overlay) = self.decode_and_render(frame_index)?;
        self.install_presented(frame, overlay);
        Ok(())
    }

    fn install_presented(&mut self, frame: VideoFrame, overlay: Option<OverlayFrame>) {
        self.seek_generation = self.seek_generation.wrapping_add(1);
        self.current_frame = frame.index;
        self.shown_from = None;
        if let Some(prev) = self.current_presented.replace(PresentedFrame {
            generation: self.seek_generation,
            frame,
            overlay,
        }) {
            self.pool.recycle_frame(prev.frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_that_repeats_faster_than_frames_decode_leaves_half_the_time_to_draw() {
        let (repeat, decode) = (Duration::from_millis(20), Duration::from_millis(22));
        let start = Instant::now();
        let mut pauses = SeekPauses::default();
        let (mut free, mut waited) = (start, Duration::ZERO);
        for key in 0..100 {
            let now = free.max(start + key * repeat);
            let wait = pauses.patience(NEXT_FRAME_PATIENCE, now).min(decode);
            if !wait.is_zero() {
                pauses.waited(wait, now);
            }
            free = now + wait;
            waited += wait;
        }
        assert!(waited * 2 <= free - start, "{waited:?}");
    }

    #[test]
    fn tick_us_tracks_120fps_exact_cadence_without_millisecond_drops() {
        let t0 = Instant::now();
        let frame_count = 240usize;
        let pts_us: Vec<i64> = (0..frame_count)
            .map(|i| (((i + 1) as i128 * 1_000_000 + 60) / 120) as i64)
            .collect();
        let pts_ms: Vec<i64> = pts_us.iter().map(|&us| us / 1_000).collect();
        let timecodes = Timecodes::vfr(pts_ms, 1_000.0 / 120.0);

        let mut clock = PlaybackClock::new(t0);
        clock.play_us(pts_us[0], t0);
        let mut presenter = VsyncPresenter::new();

        for i in 0..frame_count {
            let elapsed_us = (((i as i128) * 1_000_000 + 60) / 120) as u64;
            let decision = presenter
                .tick_us(
                    &clock,
                    &timecodes,
                    &pts_us,
                    t0 + Duration::from_micros(elapsed_us),
                )
                .expect("vsync decision");
            assert_eq!(
                decision.target_frame, i as i64,
                "frame {i} missed at elapsed {elapsed_us}us"
            );
            assert!(decision.frame_changed);
            assert!(!decision.at_end);
        }
    }

    #[test]
    fn high_fps_small_audio_pullback_does_not_flush_lookahead() {
        use crate::sources::DummyVideoDecoder;

        let t0 = Instant::now();
        let decoder =
            DummyVideoDecoder::from_spec("?dummy:120.000000:1200:64:36:0:0:0:").expect("dummy");
        let mut session = VideoSession::new(t0);
        session.open_decoder(Box::new(decoder), t0).expect("open");

        assert!(!session.jumped_back(Some(120), 115));
        assert!(!session.jumped_back(Some(120), 96));
        assert!(session.jumped_back(Some(120), 60));

        session.set_loop_range_us(Some((0, 500_000)));
        assert!(session.jumped_back(Some(60), 59));
    }
}
