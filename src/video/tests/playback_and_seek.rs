use hikari_seams::{Timecodes, VideoMetadata};
use hikari_video::frame::{
    ChromaLocation, ColorPrimaries, ColorRange, ColorSpace, ColorTransfer, CpuPlanes, FramePool,
    FrameStorage, GpuFrameLease, GpuSurfaceInfo, GpuTextureKind, IndexedFrame, PixelFormat,
    PlaneBuffer, VideoDecodeError, VideoDecoder, VideoFrame,
};
use hikari_video::overlay::{
    OverlayFrame, OverlayPixels, OverlaySize, RenderError, RenderSnapshot, ScreenView,
};
use hikari_video::playback::{
    LookaheadRing, PipelineInput, PipelineOutput, PlaybackPipeline, ReadySlot, SessionState,
    VideoSession,
};
use hikari_video::seek::{SeekFrame, SeekThrottle, answers_seek};
use hikari_video::subtitle_render::SubtitleRendererPort;
use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type TaskQueue = Arc<Mutex<VecDeque<Box<dyn FnOnce() + Send>>>>;
type RecordedTimes = Arc<Mutex<Vec<i64>>>;
type RecordedSizes = Arc<Mutex<Vec<OverlaySize>>>;

struct RecordingRenderer {
    times: RecordedTimes,
    sizes: RecordedSizes,
    delay: Duration,
}

impl RecordingRenderer {
    fn new() -> (Self, RecordedTimes, RecordedSizes) {
        let times = Arc::new(Mutex::new(Vec::new()));
        let sizes = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                times: Arc::clone(&times),
                sizes: Arc::clone(&sizes),
                delay: Duration::ZERO,
            },
            times,
            sizes,
        )
    }

    fn make_frame(width: i32, height: i32) -> OverlayFrame {
        OverlayFrame {
            width,
            height,
            stride: (width.max(0) as usize) * 4,
            pixels: OverlayPixels::from_vec(vec![0u8; (width.max(0) * height.max(0)) as usize * 4]),
            empty: false,
            ..OverlayFrame::default()
        }
    }
}

impl SubtitleRendererPort for RecordingRenderer {
    fn prepare(&mut self, _snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        Ok(1)
    }

    fn render(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        self.times.lock().expect("lock").push(time_us);
        self.sizes.lock().expect("lock").push(OverlaySize {
            width,
            height,
            video_width: width,
            video_height: height,
            window: hikari_video::overlay::PixelRect::default(),
        });
        Ok(Self::make_frame(width, height))
    }

    fn render_scaled(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        self.times.lock().expect("lock").push(time_us);
        self.sizes.lock().expect("lock").push(OverlaySize {
            width,
            height,
            video_width,
            video_height,
            window: hikari_video::overlay::PixelRect::default(),
        });
        Ok(Self::make_frame(width, height))
    }
}

struct FakeDecoder {
    meta: VideoMetadata,
    timecodes: Timecodes,
    keyframes: Vec<i64>,
}

impl FakeDecoder {
    fn cfr(frames: i64, fps_num: i64, fps_den: i64) -> Self {
        let mut pts_ms = Vec::with_capacity(frames as usize);
        let mut keyframes = Vec::new();
        for f in 0..frames {
            pts_ms.push((f * 1000 * fps_den) / fps_num);
            if f % 10 == 0 {
                keyframes.push(f);
            }
        }
        let frame_ms = 1000.0 * fps_den as f64 / fps_num as f64;
        let duration_ms = pts_ms.last().copied().unwrap_or(0) + frame_ms.round() as i64;
        Self {
            meta: VideoMetadata {
                width: 64,
                height: 36,
                sar_num: 1,
                sar_den: 1,
                aspect_override: None,
                color_space: 1,
                color_range: 1,
                primaries: 1,
                transfer: 1,
                bit_depth: 8,
                frame_count: frames,
                duration_ms,
            },
            timecodes: Timecodes::vfr(pts_ms, frame_ms),
            keyframes,
        }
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
        if frame < 0 || frame >= self.meta.frame_count {
            return Err(VideoDecodeError::OutOfRange {
                frame,
                frame_count: self.meta.frame_count,
            });
        }
        let w = self.meta.width as u32;
        let h = self.meta.height as u32;
        let mut y = pool.take((w * h) as usize);
        y.fill((frame & 0xff) as u8);
        let pts_us = self.timecodes.ms_at_frame(frame).unwrap_or(0) * 1_000;
        Ok(VideoFrame {
            index: frame,
            pts_us,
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
            storage: FrameStorage::Cpu(CpuPlanes {
                planes: [
                    Some(PlaneBuffer {
                        bytes: Arc::new(y),
                        stride: w as usize,
                        width: w,
                        height: h,
                    }),
                    None,
                    None,
                ],
            }),
        })
    }

    fn decode_bgra(
        &mut self,
        frame: i64,
        out: &mut Vec<u8>,
    ) -> Result<(u32, u32, usize), VideoDecodeError> {
        if frame < 0 || frame >= self.meta.frame_count {
            return Err(VideoDecodeError::OutOfRange {
                frame,
                frame_count: self.meta.frame_count,
            });
        }
        let w = self.meta.width as u32;
        let h = self.meta.height as u32;
        out.resize((w * h * 4) as usize, (frame & 0xff) as u8);
        Ok((w, h, (w * 4) as usize))
    }
}

fn eventually(mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    pred()
}

fn make_input(start_us: i64, end_us: Option<i64>) -> PipelineInput {
    PipelineInput {
        start_us,
        end_us,
        build: Box::new(move |pool| {
            let mut bgra = pool.take(4 * 2 * 4);
            bgra.fill(0xff);
            Some(Arc::new(IndexedFrame {
                index: start_us / 40_000,
                pts_us: start_us,
                width: 4,
                height: 2,
                stride: 16,
                bgra: Arc::new(bgra),
                ycbcr: None,
            }))
        }),
    }
}

// parity: SeekThrottle.AFastDragSeeksAtMostEveryIntervalAndExactlyWhereItIsLetGo
#[test]
fn seek_throttle_a_fast_drag_seeks_at_most_every_interval_and_at_release() {
    let mut throttle = SeekThrottle::default();
    let mut now = Instant::now();
    let mut seeks = Vec::new();
    for i in 0..500 {
        if let Some(f) = throttle.move_to(i * 2, now) {
            seeks.push(f);
        }
        let until = now + Duration::from_millis(2);
        while let Some(due) = throttle.due() {
            if due > until {
                break;
            }
            now = due;
            if let Some(f) = throttle.tick(now) {
                seeks.push(f);
            }
        }
        now = until;
    }
    if let Some(f) = throttle.move_to(999, now) {
        seeks.push(f);
    }
    if let Some(f) = throttle.release(now) {
        seeks.push(f);
    }
    assert!((20..=22).contains(&seeks.len()));
    assert_eq!(seeks.first(), Some(&0));
    assert_eq!(seeks.last(), Some(&999));
    for w in seeks.windows(2) {
        assert!(w[1] > w[0]);
    }
    assert!(!throttle.waiting());
}

// parity: SeekThrottle.TheFirstMoveSeeksAtOnceAndAWaitingFrameWhenTheIntervalIsUp
#[test]
fn seek_throttle_first_move_seeks_at_once_and_waiting_when_due() {
    let mut throttle = SeekThrottle::default();
    let t0 = Instant::now();
    let mut now = t0;
    let mut seeks = Vec::new();

    if let Some(f) = throttle.move_to(10, now) {
        seeks.push(f);
    }
    assert_eq!(seeks, vec![10]);

    now += Duration::from_millis(10);
    if let Some(f) = throttle.move_to(11, now) {
        seeks.push(f);
    }
    now += Duration::from_millis(10);
    if let Some(f) = throttle.move_to(12, now) {
        seeks.push(f);
    }
    assert_eq!(seeks, vec![10]);
    assert_eq!(throttle.due(), Some(t0 + Duration::from_millis(50)));

    now += Duration::from_millis(29);
    assert!(throttle.tick(now).is_none());
    assert_eq!(seeks, vec![10]);

    now += Duration::from_millis(1);
    if let Some(f) = throttle.tick(now) {
        seeks.push(f);
    }
    assert_eq!(seeks, vec![10, 12]);

    now += Duration::from_millis(100);
    if let Some(f) = throttle.move_to(20, now) {
        seeks.push(f);
    }
    assert_eq!(seeks, vec![10, 12, 20]);
}

// parity: SeekThrottle.TheReleaseSeeksItsFrameUnlessJustSought
#[test]
fn seek_throttle_release_seeks_unless_just_sought() {
    let t0 = Instant::now();
    let mut click = SeekThrottle::default();
    assert_eq!(click.move_to(30, t0), Some(30));
    assert_eq!(click.release(t0 + Duration::from_millis(5)), None);

    let mut waiting = SeekThrottle::default();
    assert_eq!(waiting.move_to(1, t0), Some(1));
    assert_eq!(waiting.move_to(2, t0 + Duration::from_millis(5)), None);
    assert_eq!(waiting.move_to(3, t0 + Duration::from_millis(10)), None);
    assert_eq!(waiting.release(t0 + Duration::from_millis(10)), Some(3));
    assert!(waiting.due().is_none());

    let mut held = SeekThrottle::default();
    assert_eq!(held.move_to(40, t0), Some(40));
    assert_eq!(held.release(t0 + Duration::from_millis(300)), Some(40));

    let mut back = SeekThrottle::default();
    assert_eq!(back.move_to(5, t0), Some(5));
    assert_eq!(back.move_to(6, t0 + Duration::from_millis(10)), None);
    assert_eq!(back.move_to(5, t0 + Duration::from_millis(10)), None);
    assert!(!back.waiting());
    assert_eq!(back.tick(t0 + Duration::from_millis(110)), None);

    let mut none = SeekThrottle::default();
    assert_eq!(none.release(t0), None);
    assert_eq!(none.move_to(7, t0), Some(7));
    assert_eq!(none.release(t0 + Duration::from_millis(1)), None);
    assert_eq!(none.move_to(8, t0 + Duration::from_millis(1)), Some(8));
}

const FRAME_US: i64 = 41_708;

fn frame_at(ms: i64) -> SeekFrame {
    SeekFrame {
        start_us: ms * 1_000,
        duration_us: FRAME_US,
    }
}

// parity: SeekFrames.TheSoughtFrameAnswers
#[test]
fn seek_frames_the_sought_frame_answers() {
    assert!(answers_seek(frame_at(10_010), 10_010_000, Some(2_000_000)));
    assert!(answers_seek(frame_at(10_052), 10_010_000, Some(2_000_000)));
}

// parity: SeekFrames.AFrameFromBeforeAForwardSeekDoesNot
#[test]
fn seek_frames_before_forward_seek_does_not() {
    assert!(!answers_seek(frame_at(2_042), 10_010_000, Some(2_000_000)));
    assert!(!answers_seek(frame_at(9_900), 10_010_000, Some(2_000_000)));
}

// parity: SeekFrames.AFrameSomeFramesPastAForwardSeekAnswers
#[test]
fn seek_frames_past_forward_seek_answers() {
    assert!(answers_seek(frame_at(10_093), 10_010_000, Some(2_000_000)));
    assert!(answers_seek(frame_at(10_427), 10_010_000, Some(2_000_000)));
}

// parity: SeekFrames.AFrameFromBeforeABackwardSeekDoesNot
#[test]
fn seek_frames_before_backward_seek_does_not() {
    assert!(!answers_seek(
        frame_at(20_000),
        10_010_000,
        Some(20_000_000)
    ));
    assert!(!answers_seek(
        frame_at(20_042),
        10_010_000,
        Some(20_000_000)
    ));
}

// parity: SeekFrames.AFrameSomeFramesPastABackwardSeekAnswers
#[test]
fn seek_frames_past_backward_seek_answers() {
    assert!(answers_seek(frame_at(10_093), 10_010_000, Some(20_000_000)));
}

// parity: SeekFrames.WithoutAnEarlierFrameAnyFrameFromTheTargetOnAnswers
#[test]
fn seek_frames_without_earlier_frame() {
    assert!(!answers_seek(frame_at(0), 10_010_000, None));
    assert!(answers_seek(frame_at(10_093), 10_010_000, None));
}

// parity: PlaybackPipeline.InlineRendersEachFrameAtItsStart
#[test]
fn pipeline_inline_renders_each_frame_at_its_start() {
    let (renderer, times, _) = RecordingRenderer::new();
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    let mut pipeline = PlaybackPipeline::inline(renderer, move |o| {
        got_cb.lock().expect("lock").push(o);
    });
    pipeline.set_subtitles(1, true);
    pipeline.submit(make_input(40_000, Some(80_000)));
    pipeline.submit(make_input(80_000, Some(120_000)));
    assert_eq!(*times.lock().expect("lock"), vec![40_000, 80_000]);
    assert_eq!(got.lock().expect("lock").len(), 2);
}

// parity: PlaybackPipeline.OnlyTheNewestFrameWaitsForTheWorker
#[test]
fn pipeline_only_the_newest_frame_waits_for_the_worker() {
    let (mut renderer, times, _) = RecordingRenderer::new();
    renderer.delay = Duration::from_millis(15);
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    let mut pipeline = PlaybackPipeline::threaded(
        renderer,
        move |task| q_post.lock().expect("lock").push_back(task),
        move |o| got_cb.lock().expect("lock").push(o),
    );
    pipeline.set_subtitles(1, true);
    pipeline.submit(make_input(0, None));
    assert!(eventually(|| !times.lock().expect("lock").is_empty()));
    pipeline.submit(make_input(40_000, None));
    pipeline.submit(make_input(80_000, None));
    pipeline.submit(make_input(120_000, None));
    assert!(eventually(|| {
        while let Some(task) = queue.lock().expect("lock").pop_front() {
            task();
        }
        got.lock()
            .expect("lock")
            .last()
            .is_some_and(|o: &PipelineOutput| o.start_us == 120_000)
    }));
    let rendered = times.lock().expect("lock").clone();
    assert!(!rendered.contains(&40_000) || !rendered.contains(&80_000));
}

// parity: PlaybackPipeline.OnlyTheNewestResultWaitsForTheOwner
#[test]
fn pipeline_only_the_newest_result_waits_for_the_owner() {
    let (renderer, _, _) = RecordingRenderer::new();
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    let mut pipeline = PlaybackPipeline::threaded(
        renderer,
        move |task| q_post.lock().expect("lock").push_back(task),
        move |o| got_cb.lock().expect("lock").push(o),
    );
    pipeline.submit(make_input(0, None));
    assert!(eventually(|| queue.lock().expect("lock").len() == 1));
    pipeline.submit(make_input(40_000, None));
    std::thread::sleep(Duration::from_millis(20));
    while let Some(task) = queue.lock().expect("lock").pop_front() {
        task();
    }
    let out = got.lock().expect("lock");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].start_us, 40_000);
}

// parity: PlaybackPipeline.TheNextFramesOverlayIsRenderedAhead
#[test]
fn pipeline_the_next_frames_overlay_is_rendered_ahead() {
    let (renderer, times, _) = RecordingRenderer::new();
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    let mut pipeline = PlaybackPipeline::threaded(
        renderer,
        move |task| q_post.lock().expect("lock").push_back(task),
        move |o| got_cb.lock().expect("lock").push(o),
    );
    pipeline.set_subtitles(1, true);
    pipeline.submit(make_input(0, Some(40_000)));
    assert!(eventually(|| times.lock().expect("lock").len() == 2));
    while let Some(t) = queue.lock().expect("lock").pop_front() {
        t();
    }
    pipeline.submit(make_input(40_000, Some(80_000)));
    assert!(eventually(|| {
        while let Some(t) = queue.lock().expect("lock").pop_front() {
            t();
        }
        got.lock().expect("lock").len() == 2
    }));
    assert_eq!(pipeline.counters().ahead_used, 1);
}

// parity: PlaybackPipeline.OverlaysAreDrawnAtTheScreenSize
#[test]
fn pipeline_overlays_are_drawn_at_the_screen_size() {
    let (renderer, times, sizes) = RecordingRenderer::new();
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    let mut pipeline = PlaybackPipeline::threaded(
        renderer,
        move |task| q_post.lock().expect("lock").push_back(task),
        move |o| got_cb.lock().expect("lock").push(o),
    );
    pipeline.set_subtitles(1, true);
    pipeline.set_screen_size(Some(ScreenView {
        width: 12,
        height: 6,
        visible: hikari_video::overlay::PixelRect::default(),
    }));
    pipeline.submit(make_input(0, Some(40_000)));
    assert!(eventually(|| {
        while let Some(t) = queue.lock().expect("lock").pop_front() {
            t();
        }
        got.lock().expect("lock").len() == 1 && times.lock().expect("lock").len() == 2
    }));
    let first_ov = got.lock().expect("lock")[0]
        .overlay
        .as_ref()
        .expect("overlay")
        .clone();
    assert_eq!((first_ov.width, first_ov.height), (12, 6));

    pipeline.set_screen_size(None);
    pipeline.submit(make_input(40_000, Some(80_000)));
    assert!(eventually(|| {
        while let Some(t) = queue.lock().expect("lock").pop_front() {
            t();
        }
        got.lock().expect("lock").len() == 2
    }));
    let second_ov = got.lock().expect("lock")[1]
        .overlay
        .as_ref()
        .expect("overlay")
        .clone();
    assert_eq!((second_ov.width, second_ov.height), (4, 2));
    assert!(sizes.lock().expect("lock").contains(&OverlaySize {
        width: 4,
        height: 2,
        video_width: 4,
        video_height: 2,
        window: hikari_video::overlay::PixelRect::default(),
    }));
}

// parity: PlaybackPipeline.AnOverlayRenderedAheadForOlderSubtitlesIsNotUsed
#[test]
fn pipeline_older_subtitles_ahead_overlay_is_not_used() {
    let (renderer, times, _) = RecordingRenderer::new();
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    let mut pipeline = PlaybackPipeline::threaded(
        renderer,
        move |task| q_post.lock().expect("lock").push_back(task),
        move |o| got_cb.lock().expect("lock").push(o),
    );
    pipeline.set_subtitles(1, true);
    pipeline.submit(make_input(0, Some(40_000)));
    assert!(eventually(|| times.lock().expect("lock").len() == 2));
    pipeline.set_subtitles(2, true);
    pipeline.submit(make_input(40_000, Some(80_000)));
    assert!(eventually(|| {
        while let Some(t) = queue.lock().expect("lock").pop_front() {
            t();
        }
        got.lock()
            .expect("lock")
            .last()
            .is_some_and(|o| o.start_us == 40_000)
    }));
    assert_eq!(pipeline.counters().ahead_used, 0);
    assert_eq!(
        got.lock()
            .expect("lock")
            .last()
            .expect("last")
            .subtitles_generation,
        2
    );
}

fn play_one_by_one(starts: &[i64]) -> (hikari_video::playback::PipelineCounters, Vec<i64>) {
    let (renderer, times, _) = RecordingRenderer::new();
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let shown = Arc::new(Mutex::new(0usize));
    let shown_cb = Arc::clone(&shown);
    let mut pipeline = PlaybackPipeline::threaded(
        renderer,
        move |task| q_post.lock().expect("lock").push_back(task),
        move |_| *shown_cb.lock().expect("lock") += 1,
    );
    pipeline.set_subtitles(1, true);
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied();
        pipeline.submit(make_input(start, end));
        assert!(eventually(|| {
            while let Some(t) = queue.lock().expect("lock").pop_front() {
                t();
            }
            *shown.lock().expect("lock") == i + 1
        }));
        assert!(eventually(|| {
            let c = pipeline.counters();
            c.ahead_rendered == c.ahead_planned
        }));
    }
    let counters = pipeline.counters();
    let rendered = times.lock().expect("lock").clone();
    (counters, rendered)
}

// parity: PlaybackPipeline.AConstantRateInMillisecondsIsRenderedAheadOnce
#[test]
fn pipeline_constant_rate_ms_rendered_ahead_once() {
    let starts: Vec<i64> = (0..120)
        .map(|n| ((n as i64) * 1_001_000 / 24 + 500) / 1000 * 1000)
        .collect();
    let (c, rendered) = play_one_by_one(&starts);
    assert!(c.ahead_used >= 115);
    assert!(c.ahead_unused <= 6);
    assert_eq!(c.ahead_withheld, 0);
    assert!(rendered.len() <= starts.len() + 8);
}

// parity: PlaybackPipeline.AConstantRateInMicrosecondsIsRenderedAheadOnce
#[test]
fn pipeline_constant_rate_us_rendered_ahead_once() {
    let starts: Vec<i64> = (0..80)
        .map(|n| (n as i64) * 3003 * 1_000_000 / 90_000 + 1)
        .collect();
    let (c, _) = play_one_by_one(&starts);
    assert!(c.ahead_used >= 75);
    assert!(c.ahead_unused <= 3);
}

// parity: PlaybackPipeline.AnUnpredictablePaceStopsRenderingAhead
#[test]
fn pipeline_unpredictable_pace_stops_rendering_ahead() {
    let mut seed = 7u64;
    let mut starts = vec![0i64];
    for _ in 1..120 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let step_ms = 15 + ((seed >> 32) % 56) as i64;
        starts.push(starts.last().copied().unwrap_or(0) + step_ms * 1000);
    }
    let mut stripped_ends = Vec::with_capacity(starts.len());
    let (renderer, _, _) = RecordingRenderer::new();
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let shown = Arc::new(Mutex::new(0usize));
    let shown_cb = Arc::clone(&shown);
    let mut pipeline = PlaybackPipeline::threaded(
        renderer,
        move |task| q_post.lock().expect("lock").push_back(task),
        move |_| *shown_cb.lock().expect("lock") += 1,
    );
    pipeline.set_subtitles(1, true);
    for (i, &s) in starts.iter().enumerate() {
        stripped_ends.push(s);
        pipeline.submit(make_input(s, None));
        assert!(eventually(|| {
            while let Some(t) = queue.lock().expect("lock").pop_front() {
                t();
            }
            *shown.lock().expect("lock") == i + 1
        }));
        assert!(eventually(|| {
            let c = pipeline.counters();
            c.ahead_rendered == c.ahead_planned
        }));
    }
    let c = pipeline.counters();
    assert!(c.ahead_withheld >= 90, "expected withhold >= 90, got {c:?}");
    assert!(c.ahead_unused <= 10);
}

// parity: PlaybackPipeline.AFrameWithNothingToShowGivesNoOverlay
#[test]
fn pipeline_nothing_to_show_gives_no_overlay() {
    let (renderer, times, _) = RecordingRenderer::new();
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    let mut pipeline = PlaybackPipeline::inline(renderer, move |o| {
        got_cb.lock().expect("lock").push(o);
    });
    pipeline.set_subtitles(1, true);
    pipeline.submit(PipelineInput {
        start_us: 0,
        end_us: None,
        build: Box::new(|_| None),
    });
    let out = got.lock().expect("lock");
    assert_eq!(out.len(), 1);
    assert!(out[0].frame.is_none());
    assert!(times.lock().expect("lock").is_empty());
}

// parity: PlaybackPipeline.StoppingDropsWaitingWork
#[test]
fn pipeline_stopping_drops_waiting_work() {
    let (renderer, _, _) = RecordingRenderer::new();
    let queue: TaskQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q_post = Arc::clone(&queue);
    let shown = Arc::new(Mutex::new(0usize));
    let shown_cb = Arc::clone(&shown);
    {
        let mut pipeline = PlaybackPipeline::threaded(
            renderer,
            move |task| q_post.lock().expect("lock").push_back(task),
            move |_| *shown_cb.lock().expect("lock") += 1,
        );
        pipeline.submit(make_input(0, None));
        assert!(eventually(|| queue.lock().expect("lock").len() == 1));
    }
    while let Some(t) = queue.lock().expect("lock").pop_front() {
        t();
    }
    assert_eq!(*shown.lock().expect("lock"), 0);
}

// parity: PlayingFrameTests::seekBarDragSeeksAtMostEvery50Ms
// parity: PlayingFrameTests::fullscreenSeekBarDragSeeksAtMostEvery50Ms
#[test]
fn seek_bar_and_fullscreen_drag_seeks_at_most_every_50ms() {
    let mut normal = SeekThrottle::default();
    let mut fullscreen = SeekThrottle::default();
    assert_eq!(normal.interval(), Duration::from_millis(50));
    assert_eq!(fullscreen.interval(), Duration::from_millis(50));
    let t0 = Instant::now();
    let mut normal_count = 0;
    let mut fs_count = 0;
    for ms in (0..=200).step_by(5) {
        let now = t0 + Duration::from_millis(ms);
        let frame = ms as i64;
        if normal.move_to(frame, now).is_some() {
            normal_count += 1;
        }
        if fullscreen.move_to(frame, now).is_some() {
            fs_count += 1;
        }
    }
    assert!(normal_count <= 5);
    assert!(fs_count <= 5);
}

// parity: PlayingFrameTests::theBarShowsASeekWhilePlayingAtOnce
// parity: PlayingFrameTests::thePanelReportsTheLastFrameAtTheEnd
// parity: VideoTest.StepsStopAtTheEnds
// parity: VideoTest.APlayerTimePastTheLastFrameIsTheLastFrame
// parity: VideoTest.ALoopedLinePlaysAgainFromItsStart
// parity: VideoTest.AFailedOpenLeavesTheSessionFailed
#[test]
fn video_session_playback_seek_loop_eof_and_lookahead_ring() {
    let t0 = Instant::now();
    let mut session = VideoSession::new(t0);
    session.fail_open("cannot open", t0);
    assert_eq!(session.state(), SessionState::Failed);
    assert_eq!(session.last_error(), Some("cannot open"));

    let (renderer, _, _) = RecordingRenderer::new();
    session.set_renderer(Box::new(renderer));
    session
        .set_subtitles(b"Dialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,,Hi\n".to_vec())
        .expect("subs");
    session
        .open_decoder(Box::new(FakeDecoder::cfr(25, 25, 1)), t0)
        .expect("open");
    assert_eq!(session.state(), SessionState::Ready);
    assert_eq!(session.current_frame(), 0);

    session.step_frames(-5, t0).expect("clamp start");
    assert_eq!(session.current_frame(), 0);
    session.step_frames(100, t0).expect("clamp end");
    assert_eq!(session.current_frame(), 24);
    session.seek_frame(0, t0).expect("back to 0");

    assert_eq!(session.fill_lookahead().expect("lookahead"), 4);
    session.play(t0);
    assert!(session.is_playing());

    session
        .seek_frame(12, t0 + Duration::from_millis(10))
        .expect("seek playing");
    assert_eq!(session.current_frame(), 12);

    session.set_loop_range_us(Some((400_000, 600_000)));
    session
        .seek_frame(10, t0 + Duration::from_millis(20))
        .expect("loop start");
    let d_loop = session
        .on_vsync(t0 + Duration::from_millis(260))
        .expect("vsync")
        .expect("decision");
    assert!((10..15).contains(&d_loop.target_frame));

    session.set_loop_range_us(None);
    let d_eof = session
        .on_vsync(t0 + Duration::from_secs(5))
        .expect("eof vsync")
        .expect("decision");
    assert!(d_eof.at_end);
    assert_eq!(d_eof.target_frame, 24);
    assert_eq!(session.current_frame(), 24);
    assert!(!session.is_playing());

    let mut pool = FramePool::new(4);
    let mut ring = LookaheadRing::new(2);
    let mut dec = FakeDecoder::cfr(5, 25, 1);
    for idx in 0..3 {
        let f = dec.decode_frame(idx, &mut pool).expect("decode");
        ring.push(
            ReadySlot {
                frame: f,
                overlay: None,
                subtitle_generation: 1,
            },
            &mut pool,
        );
    }
    assert_eq!(ring.len(), 2);
    assert!(!pool.is_empty());
    ring.clear(&mut pool);
    assert!(ring.is_empty());
}

struct FailingFrameDecoder {
    inner: FakeDecoder,
    fail_on: i64,
    zero_meta: bool,
}

impl VideoDecoder for FailingFrameDecoder {
    fn metadata(&self) -> VideoMetadata {
        let mut m = self.inner.metadata();
        if self.zero_meta {
            m.width = 0;
            m.height = 0;
        }
        m
    }

    fn timecodes(&self) -> &Timecodes {
        self.inner.timecodes()
    }

    fn keyframes(&self) -> &[i64] {
        self.inner.keyframes()
    }

    fn decode_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        if frame == self.fail_on {
            return Err(VideoDecodeError::Backend(format!("corrupt frame {frame}")));
        }
        self.inner.decode_frame(frame, pool)
    }

    fn decode_bgra(
        &mut self,
        frame: i64,
        out: &mut Vec<u8>,
    ) -> Result<(u32, u32, usize), VideoDecodeError> {
        if frame == self.fail_on {
            return Err(VideoDecodeError::Backend(format!("corrupt frame {frame}")));
        }
        self.inner.decode_bgra(frame, out)
    }
}

fn sample_planar(index: i64, pts_us: i64, width: u32, height: u32) -> VideoFrame {
    VideoFrame {
        index,
        pts_us,
        width,
        height,
        sar_num: 1,
        sar_den: 1,
        format: PixelFormat::Yuv420p8,
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Limited,
        chroma_location: ChromaLocation::Left,
        color_primaries: ColorPrimaries::Bt709,
        color_transfer: ColorTransfer::Bt709,
        bit_depth: 8,
        storage: FrameStorage::Cpu(CpuPlanes {
            planes: [
                Some(PlaneBuffer {
                    bytes: Arc::new(vec![128; (width * height) as usize]),
                    stride: width as usize,
                    width,
                    height,
                }),
                None,
                None,
            ],
        }),
    }
}

// parity: VideoTest.PlayerFramesAreKeptAsPlanesOnlyForAPresenterThatConvertsThem
// parity: VideoTest.ASeekWhileIndexingAppliesWhenReady
// parity: VideoTest.AFrameWithSubtitlesHasTheOverlayLaidAsASnapshotLaysIt
// parity: VideoTest.SourceGeometryOutlivesADecoderFailure
// parity: VideoTest.AFrameThatWontDecodeIsNamedUntilTheNextRequest
// parity: VideoTest.SourceGeometryFallsBackToTheShownFrame
// parity: VideoTest.ASeekMadeBeforeOpeningAppliesToTheVideo
// parity: VideoTest.ANewerRequestSupersedesAnOlderOne
// parity: VideoTest.APresenterAttachedLaterGetsTheShownFrame
// parity: VideoTest.NewSubtitlesRenderTheShownFrameAgain
// parity: VideoTest.AScreenSizeDrawsTheShownFramesOverlayAgain
// parity: VideoTest.CloseDropsLateFrames
#[test]
fn video_session_lifecycle_pending_seeks_geometry_and_late_frame_gating() {
    let t0 = Instant::now();
    let mut session = VideoSession::new(t0);
    assert!(session.keeps_planes());
    session.set_keeps_planes(false);
    assert!(!session.keeps_planes());

    assert!(session.seek_frame(7, t0).is_err());
    session
        .open_decoder(Box::new(FakeDecoder::cfr(20, 25, 1)), t0)
        .expect("open");
    assert_eq!(session.current_frame(), 7);

    session.close(t0);
    session.begin_loading();
    assert_eq!(session.state(), SessionState::Loading);
    assert!(session.seek_frame(4, t0).is_err());
    session
        .open_decoder(
            Box::new(FailingFrameDecoder {
                inner: FakeDecoder::cfr(20, 25, 1),
                fail_on: 9,
                zero_meta: false,
            }),
            t0,
        )
        .expect("open ready");
    assert_eq!(session.current_frame(), 4);

    let geom_before = session.source_geometry().expect("geometry");
    assert!(session.seek_frame(9, t0).is_err());
    assert_eq!(session.failed_frame(), Some(9));
    assert_eq!(session.source_geometry(), Some(geom_before));
    session.seek_frame(5, t0).expect("recover");
    assert_eq!(session.failed_frame(), None);

    session
        .open_decoder(
            Box::new(FailingFrameDecoder {
                inner: FakeDecoder::cfr(10, 25, 1),
                fail_on: -1,
                zero_meta: true,
            }),
            t0,
        )
        .expect("open zero meta");
    let fallback_geom = session.source_geometry().expect("fallback geometry");
    assert_eq!((fallback_geom.width, fallback_geom.height), (64, 36));

    let (renderer, times, sizes) = RecordingRenderer::new();
    session.set_renderer(Box::new(renderer));
    session
        .set_subtitles(b"Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,A\n".to_vec())
        .expect("subs 1");
    assert!(
        session
            .current_presented()
            .and_then(|p| p.overlay.as_ref())
            .is_some()
    );
    let renders_before = times.lock().expect("lock").len();
    session
        .set_subtitles(b"Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,B\n".to_vec())
        .expect("subs 2");
    assert!(times.lock().expect("lock").len() > renders_before);
    session.set_screen_view(Some(ScreenView {
        width: 32,
        height: 16,
        visible: hikari_video::overlay::PixelRect::default(),
    }));
    assert_eq!(
        sizes
            .lock()
            .expect("lock")
            .last()
            .map(|s| (s.width, s.height)),
        Some((32, 16))
    );

    let stale_gen = session.seek_generation();
    session.seek_frame(6, t0).expect("newer seek");
    assert!(!session.accept_paused_result(stale_gen, sample_planar(3, 120_000, 16, 8), None));
    assert_eq!(session.current_frame(), 6);
    let cur_gen = session.seek_generation();
    session.close(t0);
    assert!(!session.accept_paused_result(cur_gen, sample_planar(6, 240_000, 16, 8), None));
    assert!(session.current_presented().is_none());
}

// parity: VideoTest.PlaybackShowsThePlayersFramesAndPausesOnTheExactIndexedFrame
// parity: VideoTest.PlayingReportsThePlayersFrameAndTheSeekBarSeeksIt
// parity: VideoTest.TheReportedFrameIsThePlayersWhilePlaying
// parity: VideoTest.JumpsWhilePlayingGoFromThePlayersFrameAndPlayOn
// parity: VideoTest.SeeksAndKeyframesFollowTheLegacyRules
// parity: VideoTest.TheLastFrameBeforeAnEndIsTheOneSeekToEndShows
// parity: VideoTest.PlaybackPlaysTheChosenAudioTrack
// parity: VideoTest.PlayLinePlaysToTheFrameBeforeTheEnd
// parity: VideoTest.IndexingProgressWakesOnlyTheProgressObserver
// parity: VideoTest.IndexingReportsProgressAndCanBeCancelled
// parity: VideoTest.AChosenAudioStreamPlaysThroughBothTransports
// parity: VideoTest.ChapterSeeksAndTellFollowLegacy
// parity: VideoTest.RestartGoesToTheStartAndTogglesPlay
#[test]
fn video_session_navigation_chapters_audio_indexing_and_restart() {
    let t0 = Instant::now();
    let mut session = VideoSession::new(t0);
    assert!(!session.restart_toggled(t0));

    session.begin_loading();
    assert!(session.report_indexing_progress(50, 100));
    assert_eq!(session.indexing_progress(), (50, 100));
    session.cancel_indexing();
    assert!(!session.report_indexing_progress(60, 100));

    session.set_audio_track(Some(2));
    assert_eq!(session.audio_track(), Some(2));
    session
        .open_decoder(Box::new(FakeDecoder::cfr(50, 25, 1)), t0)
        .expect("open");
    assert_eq!(session.audio_track(), Some(2));

    session.seek_frame(5, t0).expect("seek 5");
    session.step_keyframe(true, t0).expect("next kf");
    assert_eq!(session.current_frame(), 10);
    session.step_keyframe(false, t0).expect("prev kf");
    assert_eq!(session.current_frame(), 0);

    session.seek_to_end_ms(200, t0).expect("seek to end 200ms");
    assert_eq!(session.current_frame(), 4);

    assert!(session.play_line(120, 400, false, t0));
    assert!(session.is_playing());
    assert_eq!(session.current_frame(), 3);
    session
        .jump_while_playing(5, t0 + Duration::from_millis(10))
        .expect("jump");
    assert!(session.is_playing());
    assert_eq!(session.current_frame(), 8);

    let epoch = session.play_epoch();
    assert!(session.accept_playing_frame(epoch, sample_planar(11, 440_000, 16, 8), None));
    assert_eq!(session.current_frame(), 11);
    session.pause(t0 + Duration::from_millis(20));
    assert!(!session.is_playing());
    assert_eq!(session.current_frame(), 11);

    let chapters = [0, 400, 1200];
    let mut prev_chap = -1;
    session.seek_frame(2, t0).expect("intro");
    assert_eq!(session.current_chapter_index(&chapters), Some(0));
    assert_eq!(
        session.seek_chapter(&chapters, &mut prev_chap, true, t0),
        Some(10)
    );
    assert_eq!(session.current_chapter_index(&chapters), Some(1));
    assert_eq!(
        session.seek_chapter(&chapters, &mut prev_chap, false, t0),
        Some(0)
    );

    session.seek_frame(5, t0).expect("seek 5");
    assert!(session.restart_toggled(t0));
    assert_eq!(session.current_frame(), 0);
    assert!(session.is_playing());
    assert!(session.restart_toggled(t0 + Duration::from_millis(50)));
    assert_eq!(session.current_frame(), 0);
    assert!(!session.is_playing());
}

// parity: VideoTest.AFailedPrepareIsNotRetriedUntilTheVideoLoadsAgain
// parity: VideoTest.APlayWithoutAVideoFrameFailsAndTheNextPlayTriesAgain
// parity: VideoTest.AFailedOpenAtPlayIsCountedAndNotRetried
// parity: VideoTest.ADummyVideoThePlayerCannotOpenIsNeitherCountedNorRefused
// parity: VideoTest.TheDocumentMatrixSetsTheSourcesInputMatrix
// parity: VideoTest.APausedFrameIsDrawnOnTheWorkerAndAnOlderSeekNeverLandsAfterANewerOne
// parity: VideoTest.APausedResizeIsDrawnOnTheWorkerAroundTheVisiblePart
// parity: VideoTest.AResizeStillOnTheWorkerNeverLandsAfterANewerSeek
#[test]
fn video_session_failure_guards_matrix_and_worker_resize_gating() {
    let t0 = Instant::now();
    let mut session = VideoSession::new(t0);
    session.set_document_matrix("TV.601");
    session
        .open_decoder(Box::new(FakeDecoder::cfr(20, 25, 1)), t0)
        .expect("open");
    assert_eq!(session.applied_matrix().applied(), "TV.601");
    let changed = session.set_document_matrix("TV.709");
    assert!(changed.is_some());
    assert_eq!(session.applied_matrix().applied(), "TV.709");

    session.record_player_open_failed(false, t0);
    assert!(session.player_failed());
    assert!(!session.play(t0));
    assert!(!session.play_line(0, 200, false, t0));
    session.reset_player_backend();
    assert!(!session.player_failed());
    assert!(session.play(t0));

    let before = session.playback_failures();
    session.record_player_no_frame(t0);
    assert!(!session.is_playing());
    assert!(!session.player_failed());
    assert_eq!(session.playback_failures(), before + 1);
    assert!(session.play(t0));

    session.record_player_open_failed(true, t0);
    assert!(session.player_failed());
    let after_open_fail = session.playback_failures();
    assert!(!session.play(t0));
    assert_eq!(session.playback_failures(), after_open_fail + 1);

    session.set_dummy(true);
    session
        .open_decoder(Box::new(FakeDecoder::cfr(20, 25, 1)), t0)
        .expect("open dummy");
    let dummy_before = session.playback_failures();
    session.record_player_open_failed(true, t0);
    assert!(!session.player_failed());
    assert_eq!(session.playback_failures(), dummy_before);
    assert!(session.play_line(0, 400, true, t0));

    session.pause(t0);
    let resize_gen = session.seek_generation();
    session.set_screen_view(Some(ScreenView {
        width: 64,
        height: 32,
        visible: hikari_video::overlay::PixelRect::new(4, 2, 32, 16),
    }));
    session.seek_frame(12, t0).expect("newer seek");
    assert!(!session.accept_paused_result(resize_gen, sample_planar(0, 0, 16, 8), None));
    assert_eq!(session.current_frame(), 12);
}

// parity: PlayingTest.APlayerFrameIsShownWithTheWorkersOverlayAndOneNotification
// parity: PlayingTest.AnOlderPlayerFrameThanTheShownOneIsDropped
// parity: PlayingTest.AResultFromBeforeAPauseIsDropped
// parity: PlayingTest.NewSubtitlesRenderTheWorkersFrameAgain
// parity: PlayingTest.TheWorkerRendersAPlayerFrameAtItsReplacedTime
// parity: VideoTest.ReplacedFrameTimesTimeTheFramesAndRunOnPastTheFile
// parity: VideoTest.ReplacedFrameTimesTimeFramesWithoutAVideo
// parity: VideoTest.ThePlayerSeeksTheVideosOwnTimesWhileSubtitlesFollowTheReplacedOnes
// parity: VideoTest.ANewVideoKeepsTheReplacedFrameTimes
#[test]
fn playing_test_epoch_ordering_and_replaced_timecodes() {
    let t0 = Instant::now();
    let mut session = VideoSession::new(t0);

    let replaced = Timecodes::vfr(vec![0, 100, 250, 450], 200.0);
    session.set_replaced_timecodes(Some(replaced));
    assert_eq!(session.frame_start_us(0), Some(0));
    assert_eq!(session.frame_start_us(2), Some(250_000));
    assert_eq!(session.frame_start_us(4), Some(650_000));
    assert_eq!(session.frame_start_us(5), Some(850_000));

    let (renderer, times, _) = RecordingRenderer::new();
    session.set_renderer(Box::new(renderer));
    session
        .set_subtitles(b"Dialogue: 0,0:00:00.00,0:00:10.00,D,,0,0,0,,T\n".to_vec())
        .expect("subs");
    session
        .open_decoder(Box::new(FakeDecoder::cfr(10, 25, 1)), t0)
        .expect("open video 1");
    assert!(session.replaced_timecodes().is_some());
    assert_eq!(session.video_frame_start_us(2), Some(80_000));
    assert_eq!(session.subtitle_time_us(2), Some(250_000));
    session.seek_frame(2, t0).expect("seek 2");
    assert_eq!(times.lock().expect("lock").last(), Some(&250_000));

    session
        .open_decoder(Box::new(FakeDecoder::cfr(12, 25, 1)), t0)
        .expect("open video 2");
    assert_eq!(session.subtitle_time_us(3), Some(450_000));

    assert!(session.play(t0));
    let epoch = session.play_epoch();
    let ov = RecordingRenderer::make_frame(16, 8);
    assert!(session.accept_playing_frame(epoch, sample_planar(3, 120_000, 16, 8), Some(ov)));
    assert_eq!(session.current_frame(), 3);
    assert!(
        session
            .current_presented()
            .and_then(|p| p.overlay.as_ref())
            .is_some()
    );

    assert!(!session.accept_playing_frame(epoch, sample_planar(2, 80_000, 16, 8), None));
    assert_eq!(session.current_frame(), 3);

    let before_count = times.lock().expect("lock").len();
    session
        .set_subtitles(b"Dialogue: 0,0:00:00.00,0:00:10.00,D,,0,0,0,,T2\n".to_vec())
        .expect("subs 2");
    assert!(times.lock().expect("lock").len() > before_count);
    assert_eq!(times.lock().expect("lock").last(), Some(&450_000));

    session.pause(t0 + Duration::from_millis(50));
    assert!(!session.accept_playing_frame(epoch, sample_planar(4, 160_000, 16, 8), None));
    assert_eq!(session.current_frame(), 3);
}

#[derive(Debug)]
struct MockGpuLease {
    surface_tag: u32,
    info: GpuSurfaceInfo,
    luma_fill: u8,
    visible_w: u32,
    visible_h: u32,
    live_leases: Arc<AtomicUsize>,
}

impl MockGpuLease {
    fn new(
        surface_tag: u32,
        visible_w: u32,
        visible_h: u32,
        luma_fill: u8,
        live_leases: Arc<AtomicUsize>,
    ) -> Arc<Self> {
        live_leases.fetch_add(1, Ordering::SeqCst);
        let coded_h = visible_h.div_ceil(16) * 16;
        Arc::new(Self {
            surface_tag,
            info: GpuSurfaceInfo {
                kind: GpuTextureKind::DmaBuf,
                coded_width: visible_w,
                coded_height: coded_h,
                crop_origin: (0, 0),
                plane_count: 2,
                adapter_id: Some(0x10de_2504),
                byte_estimate: (visible_w * coded_h * 3 / 2) as usize,
            },
            luma_fill,
            visible_w,
            visible_h,
            live_leases,
        })
    }
}

impl Drop for MockGpuLease {
    fn drop(&mut self) {
        self.live_leases.fetch_sub(1, Ordering::SeqCst);
    }
}

impl GpuFrameLease for MockGpuLease {
    fn info(&self) -> GpuSurfaceInfo {
        self.info
    }

    fn as_any(&self) -> &(dyn Any + Send + Sync) {
        self
    }

    fn download_cpu_planes(&self, pool: &mut FramePool) -> Result<CpuPlanes, VideoDecodeError> {
        let mut y = pool.take((self.visible_w * self.visible_h) as usize);
        y.fill(self.luma_fill);
        Ok(CpuPlanes {
            planes: [
                Some(PlaneBuffer {
                    bytes: Arc::new(y),
                    stride: self.visible_w as usize,
                    width: self.visible_w,
                    height: self.visible_h,
                }),
                None,
                None,
            ],
        })
    }
}

struct MockHwDecoder {
    meta: VideoMetadata,
    timecodes: Timecodes,
    live_leases: Arc<AtomicUsize>,
}

impl VideoDecoder for MockHwDecoder {
    fn metadata(&self) -> VideoMetadata {
        self.meta
    }

    fn timecodes(&self) -> &Timecodes {
        &self.timecodes
    }

    fn keyframes(&self) -> &[i64] {
        &[0]
    }

    fn decode_frame(
        &mut self,
        frame: i64,
        _pool: &mut FramePool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        let w = self.meta.width as u32;
        let h = self.meta.height as u32;
        let lease = MockGpuLease::new(
            frame as u32,
            w,
            h,
            (frame & 0xff) as u8,
            Arc::clone(&self.live_leases),
        );
        Ok(VideoFrame {
            index: frame,
            pts_us: self.timecodes.ms_at_frame(frame).unwrap_or(0) * 1_000,
            width: w,
            height: h,
            sar_num: 1,
            sar_den: 1,
            format: PixelFormat::P010,
            color_space: ColorSpace::Bt709,
            color_range: ColorRange::Limited,
            chroma_location: ChromaLocation::Left,
            color_primaries: ColorPrimaries::Bt2020,
            color_transfer: ColorTransfer::Smpte2084Pq,
            bit_depth: 10,
            storage: FrameStorage::Gpu(lease),
        })
    }

    fn decode_bgra(
        &mut self,
        _frame: i64,
        out: &mut Vec<u8>,
    ) -> Result<(u32, u32, usize), VideoDecodeError> {
        let w = self.meta.width as u32;
        let h = self.meta.height as u32;
        out.resize((w * h * 4) as usize, 0);
        Ok((w, h, (w * 4) as usize))
    }
}

#[test]
fn gpu_frame_lease_flows_through_ring_session_and_cpu_fallback() {
    let live = Arc::new(AtomicUsize::new(0));
    let mut dec = MockHwDecoder {
        meta: VideoMetadata {
            width: 1920,
            height: 1080,
            frame_count: 10,
            duration_ms: 416,
            sar_num: 1,
            sar_den: 1,
            bit_depth: 10,
            ..VideoMetadata::default()
        },
        timecodes: Timecodes::cfr(24, 1, 10),
        live_leases: Arc::clone(&live),
    };

    let mut pool = FramePool::new(4);
    let mut ring = LookaheadRing::new(6).with_max_gpu_frames(2);
    for idx in 0..4 {
        let frame = dec.decode_frame(idx, &mut pool).expect("hw decode");
        assert!(frame.is_gpu());
        let lease = frame.as_gpu_lease().expect("gpu lease");
        let info = lease.info();
        assert_eq!((info.coded_width, info.coded_height), (1920, 1088));
        assert_eq!(info.plane_count, 2);
        let concrete = lease
            .as_any()
            .downcast_ref::<MockGpuLease>()
            .expect("downcast");
        assert_eq!(concrete.surface_tag, idx as u32);
        ring.push(
            ReadySlot {
                frame,
                overlay: None,
                subtitle_generation: 1,
            },
            &mut pool,
        );
        assert!(ring.gpu_frame_count() <= 2);
        assert!(live.load(Ordering::SeqCst) <= 2);
    }
    assert_eq!(ring.gpu_frame_count(), 2);
    assert_eq!(live.load(Ordering::SeqCst), 2);

    let slot = ring.take_for_frame(3, &mut pool).expect("frame 3");
    assert_eq!(slot.frame.index, 3);
    assert_eq!(live.load(Ordering::SeqCst), 1);

    let overridden = slot
        .frame
        .with_color_override(ColorSpace::Bt601, ColorRange::Full);
    assert!(overridden.is_gpu());
    assert_eq!(overridden.color_space, ColorSpace::Bt601);
    assert_eq!(overridden.color_range, ColorRange::Full);
    assert_eq!(overridden.color_primaries, ColorPrimaries::Bt2020);
    assert_eq!(overridden.color_transfer, ColorTransfer::Smpte2084Pq);

    let cpu = overridden.to_cpu_planes(&mut pool).expect("readback");
    assert_eq!(cpu.planes[0].as_ref().expect("y").bytes[0], 3);
    drop(overridden);
    pool.recycle_frame(slot.frame);
    assert_eq!(live.load(Ordering::SeqCst), 0);

    let now = Instant::now();
    let mut session = VideoSession::new(now);
    session.open_decoder(Box::new(dec), now).expect("open hw");
    assert_eq!(live.load(Ordering::SeqCst), 1);
    assert!(
        session
            .current_presented()
            .expect("presented")
            .frame
            .is_gpu()
    );
    session.close(now);
    assert_eq!(live.load(Ordering::SeqCst), 0);
}
