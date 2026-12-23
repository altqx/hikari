use hikari_seams::{Timecodes, VideoMetadata};
use hikari_video::frame::{FramePool, VideoDecodeError, VideoDecoder, VideoFrame};
use hikari_video::playback::VideoSession;
use hikari_video::sources::DummyVideoDecoder;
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
