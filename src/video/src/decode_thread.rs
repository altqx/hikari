use crate::frame::{FramePool, VideoDecodeError, VideoDecoder, VideoFrame};
use hikari_seams::{Timecodes, VideoMetadata};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

pub(crate) type Decoded = Result<VideoFrame, VideoDecodeError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    Seek,
    Ahead(u64),
}

/// A whole picture in the video's own size, for whoever asked for it and not for the screen.
pub(crate) struct BgraPicture {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bgra: Vec<u8>,
}

fn decode_picture(
    decoder: &mut dyn VideoDecoder,
    frame: i64,
) -> Result<BgraPicture, VideoDecodeError> {
    let mut bgra = Vec::new();
    let (width, height, stride) = decoder.decode_bgra(frame, &mut bgra)?;
    Ok(BgraPicture {
        width,
        height,
        stride,
        bgra,
    })
}

struct PictureOrder {
    frame: i64,
    answer: Sender<Result<BgraPicture, VideoDecodeError>>,
}

enum Job {
    Decode(Order, i64),
    Picture(PictureOrder),
}

pub(crate) struct Finished {
    pub order: Order,
    pub frame: i64,
    pub decoded: Decoded,
}

#[derive(Clone, Copy)]
struct Ahead {
    run: u64,
    next: i64,
    end: i64,
}

#[derive(Default)]
struct Desk {
    seek: Option<i64>,
    pictures: VecDeque<PictureOrder>,
    ahead: Option<Ahead>,
    last_run: u64,
    room: usize,
    finished: VecDeque<Finished>,
    returned: Vec<Vec<u8>>,
    unused: Vec<VideoFrame>,
    fallback_reason: Option<String>,
    resting: bool,
    closing: bool,
}

impl Desk {
    fn next_job(&mut self) -> Option<Job> {
        if let Some(frame) = self.seek.take() {
            return Some(Job::Decode(Order::Seek, frame));
        }
        if let Some(picture) = self.pictures.pop_front() {
            return Some(Job::Picture(picture));
        }
        if self.finished.len() >= self.room {
            return None;
        }
        let ahead = self.ahead.as_mut().filter(|a| a.next < a.end)?;
        let frame = ahead.next;
        ahead.next += 1;
        Some(Job::Decode(Order::Ahead(ahead.run), frame))
    }

    fn still_wanted(&self, order: Order) -> bool {
        match order {
            Order::Seek => true,
            Order::Ahead(run) => self.ahead.is_some_and(|a| a.run == run),
        }
    }

    fn discard_finished(&mut self, outdated: impl Fn(Order) -> bool) {
        for finished in std::mem::take(&mut self.finished) {
            if !outdated(finished.order) {
                self.finished.push_back(finished);
            } else if let Ok(frame) = finished.decoded {
                self.unused.push(frame);
            }
        }
    }
}

type Shared = (Mutex<Desk>, Condvar);

fn lock(shared: &Shared) -> MutexGuard<'_, Desk> {
    shared.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// A decoder on its own thread. The newest seek replaces the one waiting; reading ahead fills the time between.
pub(crate) struct DecodeThread {
    shared: Arc<Shared>,
    metadata: VideoMetadata,
    timecodes: Timecodes,
    pts_us: Vec<i64>,
    keyframes: Vec<i64>,
}

impl DecodeThread {
    pub fn start(decoder: Box<dyn VideoDecoder>) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let started = Self {
            shared: Arc::clone(&shared),
            metadata: decoder.metadata(),
            timecodes: decoder.timecodes().clone(),
            pts_us: decoder.frame_pts_us().to_vec(),
            keyframes: decoder.keyframes().to_vec(),
        };
        std::thread::Builder::new()
            .name("video-decode".to_owned())
            .spawn(move || run(decoder, &shared))?;
        Ok(started)
    }

    pub fn keyframes(&self) -> &[i64] {
        &self.keyframes
    }

    /// Decodes `frame` after a waiting seek and before more reading ahead, also when the video closes
    /// meanwhile.
    pub fn picture(&self, frame: i64) -> Receiver<Result<BgraPicture, VideoDecodeError>> {
        let (answer, picture) = channel();
        let mut desk = lock(&self.shared);
        if !desk.closing {
            desk.pictures.push_back(PictureOrder { frame, answer });
            self.shared.1.notify_all();
        }
        picture
    }

    /// From here on [`Self::collect`] returns nothing read ahead earlier, but still the picture of a
    /// replaced seek whose decode had begun.
    pub fn seek(&self, frame: i64) {
        let mut desk = lock(&self.shared);
        desk.discard_finished(|order| order != Order::Seek);
        desk.seek = Some(frame);
        desk.ahead = None;
        self.shared.1.notify_all();
    }

    pub fn read_ahead(&self, next: i64, end: i64) {
        let mut desk = lock(&self.shared);
        desk.last_run += 1;
        let run = desk.last_run;
        desk.ahead = Some(Ahead { run, next, end });
        self.shared.1.notify_all();
    }

    pub fn stop_reading_ahead(&self) {
        let mut desk = lock(&self.shared);
        desk.ahead = None;
        desk.discard_finished(|order| order != Order::Seek);
    }

    /// Skips frames playback is already past.
    pub fn skip_to(&self, frame: i64) {
        if let Some(ahead) = &mut lock(&self.shared).ahead {
            ahead.next = ahead.next.max(frame);
        }
    }

    /// Hands over the memory of `buffers` and how many pictures the caller can still take, which [`Self::collect`] uses up.
    pub fn make_room(&self, room: usize, buffers: impl IntoIterator<Item = Vec<u8>>) {
        let mut desk = lock(&self.shared);
        desk.returned.extend(buffers);
        if desk.room != room {
            desk.room = room;
            self.shared.1.notify_all();
        }
    }

    /// Frees what playing keeps ready, until the next order.
    pub fn rest(&self) {
        self.stop_reading_ahead();
        lock(&self.shared).resting = true;
        self.shared.1.notify_all();
    }

    pub fn take_fallback_reason(&self) -> Option<String> {
        lock(&self.shared).fallback_reason.take()
    }

    /// Everything decoded since the last call, waiting up to `patience` for the first of it.
    pub fn collect(&self, patience: Duration) -> VecDeque<Finished> {
        let mut desk = lock(&self.shared);
        if !patience.is_zero() {
            desk = self
                .shared
                .1
                .wait_timeout_while(desk, patience, |desk| desk.finished.is_empty())
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        desk.room = desk.room.saturating_sub(desk.finished.len());
        std::mem::take(&mut desk.finished)
    }
}

impl Drop for DecodeThread {
    fn drop(&mut self) {
        lock(&self.shared).closing = true;
        self.shared.1.notify_all();
    }
}

struct ClosesDesk<'a>(&'a Shared);

impl Drop for ClosesDesk<'_> {
    fn drop(&mut self) {
        let mut desk = lock(self.0);
        desk.closing = true;
        desk.pictures.clear();
    }
}

fn run(mut decoder: Box<dyn VideoDecoder>, shared: &Shared) {
    let _closes = ClosesDesk(shared);
    let mut pool = FramePool::default();
    let mut playing = false;
    loop {
        let job = {
            let mut desk = lock(shared);
            loop {
                if desk.closing {
                    let Some(picture) = desk.pictures.pop_front() else {
                        return;
                    };
                    break Job::Picture(picture);
                }
                for buffer in desk.returned.drain(..) {
                    pool.recycle_vec(buffer);
                }
                for frame in desk.unused.drain(..) {
                    pool.recycle_frame(frame);
                }
                if let Some(next) = desk.next_job() {
                    desk.resting &= matches!(next, Job::Picture(_));
                    break next;
                }
                if std::mem::take(&mut desk.resting) {
                    decoder.rest();
                    playing = false;
                    pool.clear();
                }
                desk = shared.1.wait(desk).unwrap_or_else(|e| e.into_inner());
            }
        };
        let (order, frame) = match job {
            Job::Decode(order, frame) => (order, frame),
            Job::Picture(PictureOrder { frame, answer }) => {
                let _ = answer.send(decode_picture(decoder.as_mut(), frame));
                continue;
            }
        };
        let was_playing = std::mem::replace(&mut playing, matches!(order, Order::Ahead(_)));
        if was_playing && !playing {
            decoder.playback_paused();
        }
        let decoded = if playing {
            decoder.decode_playing_frame(frame, &mut pool, &mut |time| {
                let desk = lock(shared);
                let waited = shared.1.wait_timeout_while(desk, time, |desk| {
                    desk.still_wanted(order) && desk.seek.is_none() && !desk.closing
                });
                waited.unwrap_or_else(|e| e.into_inner()).1.timed_out()
            })
        } else {
            decoder.decode_frame(frame, &mut pool)
        };
        let fallback_reason = decoder.take_fallback_reason();
        let mut desk = lock(shared);
        desk.fallback_reason = fallback_reason.or(desk.fallback_reason.take());
        if desk.still_wanted(order) {
            if decoded.is_err() && matches!(order, Order::Ahead(_)) {
                desk.ahead = None;
            }
            if order == Order::Seek {
                desk.discard_finished(|order| order == Order::Seek);
            }
            desk.finished.push_back(Finished {
                order,
                frame,
                decoded,
            });
            shared.1.notify_all();
        } else if let Ok(frame) = decoded {
            pool.recycle_frame(frame);
        }
    }
}

/// Where a session's decoder runs: on the caller's thread, or on its own.
pub(crate) enum DecoderSeat {
    Here(Box<dyn VideoDecoder>),
    Thread(DecodeThread),
}

impl DecoderSeat {
    pub fn metadata(&self) -> VideoMetadata {
        match self {
            Self::Here(decoder) => decoder.metadata(),
            Self::Thread(thread) => thread.metadata,
        }
    }

    pub fn timecodes(&self) -> &Timecodes {
        match self {
            Self::Here(decoder) => decoder.timecodes(),
            Self::Thread(thread) => &thread.timecodes,
        }
    }

    pub fn frame_pts_us(&self) -> &[i64] {
        match self {
            Self::Here(decoder) => decoder.frame_pts_us(),
            Self::Thread(thread) => &thread.pts_us,
        }
    }

    pub fn picture(&mut self, frame: i64) -> Receiver<Result<BgraPicture, VideoDecodeError>> {
        match self {
            Self::Here(decoder) => {
                let (answer, picture) = channel();
                let _ = answer.send(decode_picture(decoder.as_mut(), frame));
                picture
            }
            Self::Thread(thread) => thread.picture(frame),
        }
    }

    pub fn keyframes(&self) -> &[i64] {
        match self {
            Self::Here(decoder) => decoder.keyframes(),
            Self::Thread(thread) => thread.keyframes(),
        }
    }
}
