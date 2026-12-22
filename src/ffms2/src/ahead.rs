//! Decodes ahead of playback on its own thread, so a driver that hangs costs one picture's time limit and nothing else.

use crate::media::MediaError;
use crate::playback::{Picture, Stream};
use crate::sys;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const QUEUED_PICTURES: usize = 3;
const FARTHEST_SKIP: i64 = 48;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub open: Duration,
    pub picture: Duration,
    pub catch_up: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            open: Duration::from_secs(5),
            picture: Duration::from_millis(700),
            catch_up: Duration::from_secs(8),
        }
    }
}

/// Why playback went back to FFMS2 for the rest of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Failed(String),
    NoAnswer,
    TooSlow,
    UnknownTimestamp,
    MissingPicture,
    OtherSize,
}

/// Which frame each timestamp is, from FFMS2's index.
#[derive(Debug)]
pub struct FrameStamps {
    pts: Vec<i64>,
    keyframes: Vec<i64>,
}

impl FrameStamps {
    /// `None` when two frames share a timestamp, since a picture could then be either.
    pub fn new(pts: Vec<i64>, keyframes: Vec<i64>) -> Option<Self> {
        let clear = pts.is_sorted_by(|a, b| a < b) && keyframes.first() == Some(&0);
        clear.then_some(Self { pts, keyframes })
    }

    fn frame_of(&self, pts: i64) -> Option<i64> {
        self.pts.binary_search(&pts).ok().map(|i| i as i64)
    }

    fn before_the_start(&self) -> Option<i64> {
        let (first, last) = (self.pts.first()?, self.pts.last()?);
        Some(first.saturating_sub(last - first).saturating_sub(1))
    }

    fn keyframes_up_to(&self, frame: i64) -> &[i64] {
        &self.keyframes[..self.keyframes.partition_point(|&k| k <= frame)]
    }
}

pub trait PictureSource {
    fn seek(&mut self, pts: i64) -> Result<(), MediaError>;
    fn next_picture(&mut self) -> Result<Option<Picture>, MediaError>;
    fn copy_picture(&mut self, planes: &mut [(Vec<u8>, usize)]) -> Result<(), MediaError>;
}

impl PictureSource for Stream {
    fn seek(&mut self, pts: i64) -> Result<(), MediaError> {
        Stream::seek(self, pts)
    }

    fn next_picture(&mut self) -> Result<Option<Picture>, MediaError> {
        Stream::next_picture(self)
    }

    fn copy_picture(&mut self, planes: &mut [(Vec<u8>, usize)]) -> Result<(), MediaError> {
        Stream::copy_picture(self, planes)
    }
}

#[derive(Debug)]
pub struct Decoded {
    pub picture: Picture,
    pub planes: Vec<(Vec<u8>, usize)>,
}

#[derive(Debug)]
pub enum Answer {
    Picture(Decoded),
    NotYet,
    Stopped(Stop),
}

#[derive(Default)]
struct State {
    wanted: Option<i64>,
    restart: bool,
    ready: VecDeque<(i64, Decoded)>,
    spare: Vec<Vec<u8>>,
    opened: bool,
    ended: bool,
    busy_since: Option<Instant>,
    stopped: Option<Stop>,
    closing: bool,
}

impl State {
    fn forget_pictures(&mut self) {
        for (_, decoded) in self.ready.drain(..) {
            self.spare.extend(decoded.planes.into_iter().map(|p| p.0));
        }
        self.spare.truncate(3 * QUEUED_PICTURES);
    }

    fn has_work(&self) -> bool {
        self.wanted.is_some()
            && (self.restart || (!self.ended && self.ready.len() < QUEUED_PICTURES))
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn timed<T>(&self, driver_call: impl FnOnce() -> T) -> T {
        self.lock().busy_since = Some(Instant::now());
        let result = driver_call();
        self.lock().busy_since = None;
        result
    }
}

static ACTIVE: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
static LEAVING: AtomicBool = AtomicBool::new(false);

fn count_active(change: impl FnOnce(&mut usize)) {
    change(&mut ACTIVE.0.lock().unwrap_or_else(|e| e.into_inner()));
    ACTIVE.1.notify_all();
}

/// A thread that may be inside a driver call.
struct Active;

impl Active {
    fn new() -> Self {
        count_active(|n| *n += 1);
        Self
    }

    fn idle<T>(wait: impl FnOnce() -> T) -> T {
        count_active(|n| *n -= 1);
        let result = wait();
        count_active(|n| *n += 1);
        result
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        count_active(|n| *n -= 1);
    }
}

/// Ends all decoding for good. False when a driver call has not returned within `limit`; exit handlers could then hang.
pub fn leave_drivers(limit: Duration) -> bool {
    LEAVING.store(true, Ordering::Release);
    let count = ACTIVE.0.lock().unwrap_or_else(|e| e.into_inner());
    let (count, _) = ACTIVE
        .1
        .wait_timeout_while(count, limit, |n| *n > 0)
        .unwrap_or_else(|e| e.into_inner());
    *count == 0
}

pub struct DecodeAhead {
    shared: Arc<Shared>,
    limits: Limits,
    started: Instant,
    next: Option<i64>,
    caught_up: bool,
}

impl DecodeAhead {
    pub fn start<S, O>(stamps: Arc<FrameStamps>, size: (i32, i32), limits: Limits, open: O) -> Self
    where
        S: PictureSource,
        O: FnOnce() -> Result<S, MediaError> + Send + 'static,
    {
        let shared = Arc::new(Shared::default());
        shared.lock().busy_since = Some(Instant::now());
        let worker = Arc::clone(&shared);
        let active = Active::new();
        let spawned = std::thread::Builder::new()
            .name("video-ahead".to_owned())
            .spawn(move || {
                let _active = active;
                if let Err(stop) = run(&worker, &stamps, size, open) {
                    worker.lock().stopped.get_or_insert(stop);
                }
                worker.changed.notify_all();
            });
        if let Err(error) = spawned {
            shared.lock().stopped = Some(Stop::Failed(error.to_string()));
        }
        Self {
            shared,
            limits,
            started: Instant::now(),
            next: None,
            caught_up: false,
        }
    }

    /// The picture of `frame`. Waits only when playback already runs on this decoder, and never past the time limit.
    pub fn take(&mut self, frame: i64, buffer: impl FnMut(usize) -> Vec<u8>) -> Answer {
        self.answer(frame, buffer, false)
    }

    /// [`Self::take`], waiting for the first picture too.
    pub fn take_waiting(&mut self, frame: i64, buffer: impl FnMut(usize) -> Vec<u8>) -> Answer {
        self.answer(frame, buffer, true)
    }

    fn answer(
        &mut self,
        frame: i64,
        mut buffer: impl FnMut(usize) -> Vec<u8>,
        wait_for_first: bool,
    ) -> Answer {
        let mut state = self.shared.lock();
        let continues = self
            .next
            .is_some_and(|next| (next..=next + FARTHEST_SKIP).contains(&frame));
        if !continues {
            state.forget_pictures();
            state.restart = true;
            state.ended = false;
            self.started = Instant::now();
            self.caught_up = false;
        }
        state.wanted = Some(frame);
        self.next = Some(frame + 1);
        self.shared.changed.notify_all();
        let asked = Instant::now();
        loop {
            if let Some(stop) = &state.stopped {
                return Answer::Stopped(stop.clone());
            }
            while state.ready.front().is_some_and(|(f, _)| *f < frame) {
                if let Some((_, old)) = state.ready.pop_front() {
                    state.spare.extend(old.planes.into_iter().map(|p| p.0));
                }
            }
            if state.ready.front().is_some_and(|(f, _)| *f == frame)
                && let Some((_, decoded)) = state.ready.pop_front()
            {
                for (bytes, _) in &decoded.planes {
                    state.spare.push(buffer(bytes.len()));
                }
                state.wanted = Some(frame + 1);
                self.caught_up = true;
                self.shared.changed.notify_all();
                return Answer::Picture(decoded);
            }
            let limit = if state.opened {
                self.limits.picture
            } else {
                self.limits.open
            };
            let stop = if state
                .busy_since
                .is_some_and(|since| since.elapsed() > limit)
            {
                Some(Stop::NoAnswer)
            } else if !self.caught_up
                && !state.ended
                && self.started.elapsed() > self.limits.catch_up
            {
                Some(Stop::TooSlow)
            } else if self.caught_up && !state.ended && asked.elapsed() > limit {
                Some(Stop::NoAnswer)
            } else {
                None
            };
            if let Some(stop) = stop {
                state.stopped = Some(stop);
                continue;
            }
            if !(self.caught_up || wait_for_first) || state.ended || !state.ready.is_empty() {
                state.wanted = Some(frame + 1);
                return Answer::NotYet;
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, limit / 8)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Stops decoding and gives the queued pictures' memory back until the next [`Self::take`].
    pub fn pause(&mut self) {
        let mut state = self.shared.lock();
        state.wanted = None;
        state.ready.clear();
        state.spare.clear();
        self.next = None;
    }
}

impl Drop for DecodeAhead {
    fn drop(&mut self) {
        self.shared.lock().closing = true;
        self.shared.changed.notify_all();
    }
}

fn failed(error: MediaError) -> Stop {
    Stop::Failed(String::from_utf8_lossy(&error.0).into_owned())
}

fn run<S: PictureSource>(
    shared: &Shared,
    stamps: &FrameStamps,
    size: (i32, i32),
    open: impl FnOnce() -> Result<S, MediaError>,
) -> Result<(), Stop> {
    let mut source = open().map_err(failed)?;
    {
        let mut state = shared.lock();
        state.busy_since = None;
        state.opened = true;
    }
    let mut previous = None;
    while let Some(wanted) = next_work(shared, &mut previous) {
        let found = match previous {
            Some(last) => match shared.timed(|| source.next_picture()).map_err(failed)? {
                Some(picture) => {
                    let frame = stamps.frame_of(picture.pts).ok_or(Stop::UnknownTimestamp)?;
                    if frame != last + 1 {
                        return Err(Stop::MissingPicture);
                    }
                    Some((frame, picture))
                }
                None if last + 1 == stamps.pts.len() as i64 => None,
                None => return Err(Stop::MissingPicture),
            },
            None => Some(land_before(shared, &mut source, stamps, wanted)?),
        };
        let Some((frame, picture)) = found else {
            shared.lock().ended = true;
            shared.changed.notify_all();
            continue;
        };
        previous = Some(frame);
        if (picture.width, picture.height) != size {
            return Err(Stop::OtherSize);
        }
        let still_useful = |state: &State| {
            !state.restart && !state.closing && state.wanted.is_some_and(|wanted| wanted <= frame)
        };
        let spare = {
            let mut state = shared.lock();
            if !still_useful(&state) {
                continue;
            }
            std::mem::take(&mut state.spare)
        };
        let (mut planes, unused) = picture_buffers(&picture, spare)?;
        shared
            .timed(|| source.copy_picture(&mut planes))
            .map_err(failed)?;
        let mut state = shared.lock();
        state.spare.extend(unused);
        if still_useful(&state) {
            state.ready.push_back((frame, Decoded { picture, planes }));
        } else if state.wanted.is_some() {
            state.spare.extend(planes.into_iter().map(|p| p.0));
        }
        shared.changed.notify_all();
    }
    if LEAVING.load(Ordering::Acquire) {
        // Closing would enter the driver while exit handlers may run; the process frees it anyway.
        std::mem::forget(source);
    }
    Ok(())
}

fn next_work(shared: &Shared, previous: &mut Option<i64>) -> Option<i64> {
    let mut state = shared.lock();
    loop {
        if state.closing || state.stopped.is_some() || LEAVING.load(Ordering::Acquire) {
            return None;
        }
        if state.has_work() {
            if std::mem::take(&mut state.restart) {
                *previous = None;
            }
            return state.wanted;
        }
        state = Active::idle(|| {
            shared
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner())
        });
    }
}

/// Containers that search by decoding time can land behind the frame, so earlier keyframes are tried in turn.
fn land_before<S: PictureSource>(
    shared: &Shared,
    source: &mut S,
    stamps: &FrameStamps,
    wanted: i64,
) -> Result<(i64, Picture), Stop> {
    let keyframes = stamps.keyframes_up_to(wanted);
    let nearest = keyframes
        .iter()
        .rev()
        .take(3)
        .map(|&k| stamps.pts[k as usize]);
    for pts in nearest.chain(stamps.before_the_start()) {
        let picture = shared
            .timed(|| {
                source.seek(pts)?;
                source.next_picture()
            })
            .map_err(failed)?;
        let Some(picture) = picture else { continue };
        let frame = stamps.frame_of(picture.pts).ok_or(Stop::UnknownTimestamp)?;
        if frame <= wanted {
            return Ok((frame, picture));
        }
    }
    Err(Stop::MissingPicture)
}

type Planes = Vec<(Vec<u8>, usize)>;

fn picture_buffers(
    picture: &Picture,
    mut spare: Vec<Vec<u8>>,
) -> Result<(Planes, Vec<Vec<u8>>), Stop> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
    let layout: &[(usize, usize)] = match picture.format_kind {
        sys::PIX_NV12 => &[(width, height), (half_width * 2, half_height)],
        sys::PIX_P010 => &[(width * 2, height), (half_width * 4, half_height)],
        sys::PIX_YUV420P8 => &[
            (width, height),
            (half_width, half_height),
            (half_width, half_height),
        ],
        sys::PIX_YUV420P10 => &[
            (width * 2, height),
            (half_width * 2, half_height),
            (half_width * 2, half_height),
        ],
        _ => return Err(Stop::Failed("the picture has an unknown layout".to_owned())),
    };
    let planes = layout
        .iter()
        .map(|&(row, rows)| {
            let stride = row.next_multiple_of(64);
            let bytes = stride * rows;
            let reused = spare
                .iter()
                .position(|b| (bytes..=bytes * 2).contains(&b.capacity()))
                .map(|i| spare.swap_remove(i));
            let mut buffer = reused.unwrap_or_default();
            buffer.resize(bytes, 0);
            (buffer, stride)
        })
        .collect();
    Ok((planes, spare))
}
