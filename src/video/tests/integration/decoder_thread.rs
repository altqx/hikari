use hikari_seams::{Timecodes, VideoMetadata};
use hikari_video::frame::{FramePool, VideoDecodeError, VideoDecoder, VideoFrame};
use hikari_video::overlay::{OverlayFrame, RenderError, RenderSnapshot};
use hikari_video::playback::VideoSession;
use hikari_video::sources::DummyVideoDecoder;
use hikari_video::subtitle_render::SubtitleRendererPort;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Decodes a frame only once the test allows it, and always once the test drops its [`Gate`].
struct GatedDecoder {
    inner: Box<dyn VideoDecoder>,
    started: Sender<i64>,
    allowed: Receiver<()>,
    broken_frame: Option<i64>,
}

struct Gate {
    started: Receiver<i64>,
    allow: Sender<()>,
}

impl Gate {
    fn let_through(&self) -> i64 {
        let frame = self.started.recv().expect("a decode starts");
        self.allow.send(()).expect("the decoder waits");
        frame
    }

    fn open(self) -> Receiver<i64> {
        self.started
    }
}

impl VideoDecoder for GatedDecoder {
    fn metadata(&self) -> VideoMetadata {
        self.inner.metadata()
    }

    fn timecodes(&self) -> &Timecodes {
        self.inner.timecodes()
    }

    fn keyframes(&self) -> &[i64] {
        &[0, 24]
    }

    fn decode_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        let _ = self.started.send(frame);
        let _ = self.allowed.recv();
        if self.broken_frame == Some(frame) {
            return Err(VideoDecodeError::Backend("damaged".to_owned()));
        }
        self.inner.decode_frame(frame, pool)
    }

    fn decode_bgra(
        &mut self,
        frame: i64,
        out: &mut Vec<u8>,
    ) -> Result<(u32, u32, usize), VideoDecodeError> {
        let size = self.inner.decode_bgra(frame, out)?;
        out[0] = frame as u8;
        Ok(size)
    }
}

const FRAMES: i64 = 48;

fn gated(broken_frame: Option<i64>) -> (Box<dyn VideoDecoder>, Gate) {
    let (started, starts) = channel();
    let (allow, allowed) = channel();
    let decoder = GatedDecoder {
        inner: Box::new(
            DummyVideoDecoder::from_spec("?dummy:25/1:48:64:48:0:0:0:").expect("dummy"),
        ),
        started,
        allowed,
        broken_frame,
    };
    let gate = Gate {
        started: starts,
        allow,
    };
    (Box::new(decoder), gate)
}

fn opened(broken_frame: Option<i64>, t0: Instant) -> (VideoSession, Gate) {
    let mut video = VideoSession::new(t0);
    let (decoder, gate) = gated(broken_frame);
    video.open_threaded_decoder(decoder, t0).expect("open");
    assert_eq!(gate.let_through(), 0);
    finish_seek(&mut video);
    assert_eq!(on_screen(&video), Some(0));
    (video, gate)
}

fn finish_seek(video: &mut VideoSession) {
    while video.is_seeking() {
        video.receive().expect("the frame decodes");
        std::thread::yield_now();
    }
}

fn on_screen(video: &VideoSession) -> Option<i64> {
    video.current_presented().map(|p| p.frame.index)
}

fn frame_time(frame: i64) -> Duration {
    Duration::from_millis(frame as u64 * 40 + 5)
}

fn play_until_shown(video: &mut VideoSession, frame: i64, now: Instant) {
    while on_screen(video) != Some(frame) {
        video.on_vsync(now).expect("vsync");
        std::thread::yield_now();
    }
}

#[test]
fn the_newest_seek_wins_and_steps_count_from_it() {
    let t0 = Instant::now();
    let (mut video, gate) = opened(None, t0);

    video.seek_frame(10, t0).expect("seek");
    assert_eq!(gate.started.recv(), Ok(10));
    for frame in [20, 30] {
        video.seek_frame(frame, t0).expect("seek");
    }
    video.step_frames(1, t0).expect("step");
    video.step_frames(1, t0).expect("step");
    assert!(video.is_seeking());
    assert_eq!(video.current_frame(), 32);
    assert_eq!(on_screen(&video), Some(0));

    gate.allow.send(()).expect("the decoder waits");
    assert_eq!(
        gate.started.recv(),
        Ok(32),
        "20, 30 and 31 are never decoded"
    );
    video.receive().expect("the frame decodes");
    assert_eq!(on_screen(&video), Some(10), "a held key shows its pictures");
    assert!(video.is_seeking());
    assert_eq!(video.current_frame(), 32);

    gate.allow.send(()).expect("the decoder waits");
    finish_seek(&mut video);
    assert_eq!(on_screen(&video), Some(32));
}

#[test]
fn a_slow_decoder_skips_to_a_keyframe_and_still_shows_the_last_picture() {
    let t0 = Instant::now();
    let (mut video, gate) = opened(None, t0);
    assert!(video.play(t0));

    assert_eq!(gate.started.recv(), Ok(1));
    video.on_vsync(t0 + frame_time(9)).expect("vsync");
    assert_eq!(on_screen(&video), Some(0));
    gate.allow.send(()).expect("the decoder waits");
    play_until_shown(&mut video, 1, t0 + frame_time(9));
    assert_eq!(
        gate.started.recv(),
        Ok(2),
        "2 to 8 are decoded on the way to 9"
    );

    video.on_vsync(t0 + frame_time(30)).expect("vsync");
    gate.allow.send(()).expect("the decoder waits");
    assert_eq!(gate.started.recv(), Ok(24), "a keyframe skips 3 to 23");
    let _starts = gate.open();
    play_until_shown(&mut video, 30, t0 + frame_time(30));

    let after_the_end = t0 + frame_time(FRAMES + 10);
    while !video.ended() {
        video.on_vsync(after_the_end).expect("vsync");
        std::thread::yield_now();
    }
    assert_eq!(on_screen(&video), Some(FRAMES - 1));
}

#[test]
fn playback_that_loops_reads_ahead_from_the_start_of_the_loop() {
    let t0 = Instant::now();
    let (mut video, gate) = opened(None, t0);
    let _starts = gate.open();
    video.set_loop_range_us(Some((0, 400_000)));
    assert!(video.play(t0));

    play_until_shown(&mut video, 9, t0 + frame_time(9));
    play_until_shown(&mut video, 2, t0 + frame_time(12));
}

#[test]
fn a_picture_of_any_frame_leaves_playback_and_the_screen_alone() {
    let t0 = Instant::now();
    let (mut video, gate) = opened(None, t0);
    assert!(video.play(t0));
    let ordered = video.order_picture(20, false).expect("order");
    let _starts = gate.open();
    play_until_shown(&mut video, 2, t0 + frame_time(2));
    let taken = ordered.wait().expect("picture");
    assert_eq!((taken.width, taken.height, taken.bgra[0]), (64, 48, 20));
    assert!(video.is_playing() && !video.is_seeking());
    assert_eq!((video.current_frame(), on_screen(&video)), (2, Some(2)));
    play_until_shown(&mut video, 5, t0 + frame_time(5));
}

#[test]
fn a_damaged_frame_fails_only_once_playback_reaches_it() {
    let t0 = Instant::now();
    let (mut video, gate) = opened(Some(3), t0);
    let _starts = gate.open();
    assert!(video.play(t0));

    play_until_shown(&mut video, 2, t0 + frame_time(2));
    assert_eq!(video.failed_frame(), None);
    while video.on_vsync(t0 + frame_time(3)).is_ok() {
        std::thread::yield_now();
    }
    assert_eq!(video.failed_frame(), Some(3));
    assert_eq!(on_screen(&video), Some(2));
}

#[test]
fn closing_does_not_wait_for_a_running_decode_or_lose_an_ordered_picture() {
    let t0 = Instant::now();
    let (mut video, stuck) = opened(None, t0);
    video.seek_frame(20, t0).expect("seek");
    assert_eq!(stuck.started.recv(), Ok(20));
    let ordered = video.order_picture(5, false).expect("order");

    let (decoder, gate) = gated(None);
    let _starts = gate.open();
    video.open_threaded_decoder(decoder, t0).expect("open");
    finish_seek(&mut video);
    let released = stuck.open();
    assert!(released.recv().is_err(), "the old decoder is dropped");
    assert_eq!(ordered.wait().expect("picture").bgra[0], 5);
    video.receive().expect("nothing to show");
    assert_eq!(on_screen(&video), Some(0));
}

/// Draws a picture only once the test allows it. Its `generation` tells the frame and the script.
struct GatedRenderer {
    script: u64,
    started: Sender<u64>,
    allowed: Receiver<()>,
}

struct DrawGate {
    started: Receiver<u64>,
    allow: Sender<()>,
}

impl DrawGate {
    fn finish_one(&self) -> u64 {
        let drawing = self.started.recv().expect("a drawing starts");
        self.allow.send(()).expect("the renderer waits");
        drawing
    }
}

fn picture_of(script: u64, frame: i64) -> u64 {
    script * 1000 + frame as u64
}

impl SubtitleRendererPort for GatedRenderer {
    fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        self.script = snapshot.script.len() as u64;
        (self.script < 9)
            .then_some(self.script)
            .ok_or(RenderError::InvalidInput)
    }

    fn render(&mut self, time_us: i64, _: i32, _: i32) -> Result<OverlayFrame, RenderError> {
        let generation = picture_of(self.script, time_us / 40_000);
        let _ = self.started.send(generation);
        let _ = self.allowed.recv();
        Ok(OverlayFrame {
            generation,
            ..OverlayFrame::default()
        })
    }
}

fn opened_with_slow_subtitles(t0: Instant) -> (VideoSession, Receiver<i64>, DrawGate) {
    let (mut video, frames) = opened(None, t0);
    let decoded = frames.open();
    let (started, starts) = channel();
    let (allow, allowed) = channel();
    video.set_renderer(Box::new(GatedRenderer {
        script: 0,
        started,
        allowed,
    }));
    video.set_subtitles(b"1".to_vec()).expect("no wait for it");
    let gate = DrawGate {
        started: starts,
        allow,
    };
    assert_eq!(gate.finish_one(), picture_of(1, 0));
    finish_drawing(&mut video);
    (video, decoded, gate)
}

fn finish_drawing(video: &mut VideoSession) {
    while video.is_seeking() || video.is_drawing_subtitles() {
        video.receive().expect("no decode fails");
        std::thread::yield_now();
    }
}

fn subtitles_on_screen(video: &VideoSession) -> Option<u64> {
    let shown = video.current_presented()?;
    shown.overlay.as_ref().map(|overlay| overlay.generation)
}

#[test]
fn slow_subtitles_cost_frames_and_each_frame_keeps_its_own() {
    let t0 = Instant::now();
    let (mut video, decoded, gate) = opened_with_slow_subtitles(t0);

    assert!(video.play(t0));
    let drawing = loop {
        video.on_vsync(t0 + frame_time(1)).expect("vsync");
        if let Ok(drawing) = gate.started.try_recv() {
            break drawing;
        }
    };
    assert_eq!(drawing, picture_of(1, 1));
    let due = t0 + frame_time(20);
    while decoded.try_recv() != Ok(22) {
        video.on_vsync(due).expect("vsync");
        assert_eq!(on_screen(&video), Some(0), "nothing without its subtitles");
    }
    video.on_vsync(due).expect("vsync");
    gate.allow.send(()).unwrap();
    assert_eq!(
        gate.finish_one(),
        picture_of(1, 20),
        "late frames aren't drawn"
    );
    while on_screen(&video) != Some(20) {
        video.on_vsync(due).expect("vsync");
        let shown = on_screen(&video).unwrap();
        assert_eq!(subtitles_on_screen(&video), Some(picture_of(1, shown)));
    }

    video.set_subtitles(b"22".to_vec()).expect("no wait for it");
    video.pause(due);
    drop(gate.allow);
    finish_drawing(&mut video);
    assert_eq!(subtitles_on_screen(&video), Some(picture_of(2, 20)));
}

#[test]
fn an_edit_and_a_seek_never_wait_for_a_slow_drawing_and_the_newest_wins() {
    let t0 = Instant::now();
    let (mut video, _decoded, gate) = opened_with_slow_subtitles(t0);

    video.set_subtitles(b"22".to_vec()).expect("no wait for it");
    assert_eq!(gate.started.recv(), Ok(picture_of(2, 0)));
    for script in ["333", "4444", "55555"] {
        video.set_subtitles(script.into()).expect("no wait for it");
    }
    assert!(video.is_drawing_subtitles());
    assert_eq!(subtitles_on_screen(&video), Some(picture_of(1, 0)));
    gate.allow.send(()).unwrap();
    assert_eq!(gate.finish_one(), picture_of(5, 0));
    finish_drawing(&mut video);
    assert_eq!(subtitles_on_screen(&video), Some(picture_of(5, 0)));

    for frame in [10, 20, 30] {
        video.seek_frame(frame, t0).expect("seek");
    }
    drop(gate.allow);
    finish_drawing(&mut video);
    assert_eq!(on_screen(&video), Some(30));
    assert_eq!(subtitles_on_screen(&video), Some(picture_of(5, 30)));

    let _ = video.set_subtitles(b"refused script".to_vec());
    while subtitles_on_screen(&video).is_some() {
        video.receive().expect("nothing to decode");
    }
    video.set_subtitles(b"1".to_vec()).expect("read again");
    finish_drawing(&mut video);
    assert_eq!(subtitles_on_screen(&video), Some(picture_of(1, 30)));
}

struct CountsEvents {
    events: u64,
    reads: Sender<u64>,
}

impl SubtitleRendererPort for CountsEvents {
    fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        let script = String::from_utf8(snapshot.script).map_err(|_| RenderError::InvalidInput)?;
        self.events = script.matches("Dialogue:").count() as u64;
        let _ = self.reads.send(self.events);
        Ok(self.events)
    }

    fn render(&mut self, _: i64, _: i32, _: i32) -> Result<OverlayFrame, RenderError> {
        Ok(OverlayFrame {
            generation: self.events,
            ..OverlayFrame::default()
        })
    }
}

#[test]
fn a_still_frame_needs_only_the_events_around_it_and_playing_needs_them_all() {
    let t0 = Instant::now();
    let (mut video, frames) = opened(None, t0);
    let _decoded = frames.open();
    let (tell, reads) = channel();
    video.set_renderer(Box::new(CountsEvents {
        events: 0,
        reads: tell,
    }));
    let events = 3600 * 3;
    let script: String = (0..events)
        .map(|second| {
            let (hour, minute, second) = (second / 3600, second / 60 % 60, second % 60);
            let time = format!("{hour}:{minute:02}:{second:02}");
            format!("Dialogue: 0,{time}.00,{time}.50,Sign,,0,0,0,,text\n")
        })
        .collect();

    video.set_subtitles(script.clone().into_bytes()).unwrap();
    finish_drawing(&mut video);
    assert_eq!(subtitles_on_screen(&video), Some(4));

    assert!(video.play(t0));
    while !reads.try_iter().any(|read| read == events) {
        video.on_vsync(t0 + frame_time(1)).expect("vsync");
    }
    let mut due = 1;
    while subtitles_on_screen(&video) != Some(events) {
        due += i64::from(on_screen(&video) == Some(due));
        video.on_vsync(t0 + frame_time(due)).expect("vsync");
    }
    video.pause(t0 + frame_time(due));
    video.set_subtitles(script.into_bytes()).unwrap();
    finish_drawing(&mut video);
    assert_eq!(subtitles_on_screen(&video), Some(4));
}
