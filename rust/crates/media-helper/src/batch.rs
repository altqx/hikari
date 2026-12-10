//! FrameBatch decoding: worker threads, one source each, whole keyframe-to-keyframe segments at a time, reading ahead
//! of the last request.

use crate::backend::{MediaBackend, Text, Video};
use crate::shrink::{Shrunk, shrink_frame};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MOST_AHEAD_BYTES: usize = 64 << 20;
const MOST_AHEAD_FRAMES: usize = 1024;
const MOST_DECODERS: i32 = 16;
const WAIT_STEP: Duration = Duration::from_millis(100);

/// What a decoder copies from the open video, so its frames convert as Frame's do.
pub struct BatchVideo<B: MediaBackend> {
    pub path: Vec<u8>,
    pub index: Arc<B::Index>,
    pub track: i32,
    pub width: i32,
    pub height: i32,
    pub frames: i32,
    /// For each frame, the keyframe at or before it.
    pub keyframe_of: Vec<i32>,
    pub input_matrix: Option<(i32, i32)>,
    pub threads: i32,
}

impl<B: MediaBackend> Clone for BatchVideo<B> {
    fn clone(&self) -> Self {
        BatchVideo {
            path: self.path.clone(),
            index: Arc::clone(&self.index),
            track: self.track,
            width: self.width,
            height: self.height,
            frames: self.frames,
            keyframe_of: self.keyframe_of.clone(),
            input_matrix: self.input_matrix,
            threads: self.threads,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchRequest {
    pub from: i32,
    pub to: i32,
    pub stride: i32,
    pub max_edge: i32,
    pub luma: bool,
    pub decoders: i32,
    pub idle_ms: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Key {
    stride: i32,
    max_edge: i32,
    luma: bool,
}

struct Segment {
    generation: u64,
    frames: Vec<i32>,
}

struct State<B: MediaBackend> {
    video: BatchVideo<B>,
    stop: bool,
    generation: u64,
    matrix_generation: u64,
    key: Key,
    start: i32,
    kept: i32,
    next: i32,
    queue: VecDeque<Segment>,
    done: BTreeMap<i32, Shrunk>,
    failed: BTreeMap<i32, Vec<u8>>,
    idle: Duration,
    last_request: Instant,
    open: i32,
}

impl<B: MediaBackend> State<B> {
    fn window(&self) -> usize {
        let edge = self.video.width.max(self.video.height);
        let side = edge.min(self.key.max_edge).max(0) as usize;
        let bytes = (side * side * if self.key.luma { 1 } else { 4 }).max(1);
        (MOST_AHEAD_BYTES / bytes).clamp(1, MOST_AHEAD_FRAMES)
    }

    fn restart(&mut self, key: Key, from: i32) {
        self.generation += 1;
        self.key = key;
        self.start = from;
        self.kept = from;
        self.next = from;
        self.queue.clear();
        self.done.clear();
        self.failed.clear();
    }

    fn plan(&mut self, until: i32) {
        let until = until.min(self.video.frames - 1);
        while self.next <= until {
            let keyframe = self.video.keyframe_of[self.next as usize];
            let mut frames = Vec::new();
            while self.next <= until && self.video.keyframe_of[self.next as usize] == keyframe {
                frames.push(self.next);
                self.next = self.next.saturating_add(self.key.stride);
            }
            self.queue.push_back(Segment {
                generation: self.generation,
                frames,
            });
        }
    }
}

struct Shared<B: MediaBackend> {
    backend: Arc<B>,
    state: Mutex<State<B>>,
    wake: Condvar,
    ready: Condvar,
}

impl<B: MediaBackend> Shared<B> {
    fn lock(&self) -> MutexGuard<'_, State<B>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where served frames go.
pub trait Sink {
    fn frame(&mut self, frame: i32, shrunk: &Shrunk);
    fn cancelled(&self) -> bool;
}

pub struct FrameBatcher<B: MediaBackend> {
    shared: Arc<Shared<B>>,
    workers: Vec<JoinHandle<()>>,
}

impl<B: MediaBackend> FrameBatcher<B> {
    pub fn new(backend: Arc<B>, video: BatchVideo<B>) -> Self {
        let state = State {
            video,
            stop: false,
            generation: 0,
            matrix_generation: 0,
            key: Key::default(),
            start: 0,
            kept: 0,
            next: 0,
            queue: VecDeque::new(),
            done: BTreeMap::new(),
            failed: BTreeMap::new(),
            idle: Duration::from_secs(10),
            last_request: Instant::now(),
            open: 0,
        };
        FrameBatcher {
            shared: Arc::new(Shared {
                backend,
                state: Mutex::new(state),
                wake: Condvar::new(),
                ready: Condvar::new(),
            }),
            workers: Vec::new(),
        }
    }

    /// Emits each frame of the request in order. The failure's text when a frame fails or the request is cancelled.
    pub fn serve(&mut self, request: &BatchRequest, sink: &mut dyn Sink) -> Option<Vec<u8>> {
        let shared = Arc::clone(&self.shared);
        let mut state = shared.lock();
        state.last_request = Instant::now();
        state.idle = Duration::from_millis(request.idle_ms.max(0) as u64);
        let key = Key {
            stride: request.stride,
            max_edge: request.max_edge,
            luma: request.luma,
        };
        let continues = key == state.key
            && request.from >= state.kept
            && request.from <= state.next
            && (request.from - state.start) % request.stride == 0;
        if !continues {
            state.restart(key, request.from);
        }
        state.kept = request.from;
        state.done.retain(|frame, _| *frame >= request.from);
        state.failed.retain(|frame, _| *frame >= request.from);
        let ahead = i32::try_from(state.window()).unwrap_or(i32::MAX);
        state.plan(
            request
                .to
                .saturating_add(ahead.saturating_mul(request.stride)),
        );
        while (self.workers.len() as i32) < request.decoders.clamp(1, MOST_DECODERS) {
            let worker = Arc::clone(&self.shared);
            self.workers.push(thread::spawn(move || work(&worker)));
        }
        shared.wake.notify_all();

        let mut frame = request.from;
        while frame <= request.to {
            while !state.done.contains_key(&frame)
                && !state.failed.contains_key(&frame)
                && !sink.cancelled()
            {
                state = shared
                    .ready
                    .wait_timeout(state, WAIT_STEP)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            if let Some(text) = state.failed.get(&frame) {
                let mut failure = format!("frame {frame}: ").into_bytes();
                failure.extend_from_slice(text);
                return Some(failure);
            }
            let Some(shrunk) = state.done.remove(&frame) else {
                return Some(b"cancelled".to_vec());
            };
            state.kept = frame.saturating_add(request.stride);
            state.last_request = Instant::now();
            drop(state);
            sink.frame(frame, &shrunk);
            state = shared.lock();
            frame = frame.saturating_add(request.stride);
        }
        state.last_request = Instant::now();
        None
    }

    /// Later decoders decode as if the source had this matrix and range; the read-ahead starts over.
    pub fn set_input_matrix(&self, color_space: i32, color_range: i32) {
        let mut state = self.shared.lock();
        state.video.input_matrix = Some((color_space, color_range));
        state.matrix_generation += 1;
        state.restart(Key::default(), 0);
    }

    /// How many decoders hold a source now.
    pub fn open_decoders(&self) -> i32 {
        self.shared.lock().open
    }
}

impl<B: MediaBackend> Drop for FrameBatcher<B> {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn open_decoder<B: MediaBackend>(backend: &B, video: &BatchVideo<B>) -> Result<B::Video, Text> {
    let mut source = backend.video(&video.path, video.track, &video.index, video.threads)?;
    source.frame(0)?;
    source.output_bgra(video.width, video.height)?;
    if let Some((color_space, color_range)) = video.input_matrix {
        source.input_matrix(color_space, color_range)?;
    }
    Ok(source)
}

fn work<B: MediaBackend>(shared: &Shared<B>) {
    let mut source: Option<B::Video> = None;
    let mut matrix = 0;
    let mut state = shared.lock();
    while !state.stop {
        if state.queue.is_empty() {
            let waiting = |state: &mut State<B>| !state.stop && state.queue.is_empty();
            if source.is_none() {
                state = shared
                    .wake
                    .wait_while(state, waiting)
                    .unwrap_or_else(PoisonError::into_inner);
            } else {
                let deadline = state.last_request + state.idle;
                let (woken, wait) = shared
                    .wake
                    .wait_timeout_while(
                        state,
                        deadline.saturating_duration_since(Instant::now()),
                        waiting,
                    )
                    .unwrap_or_else(PoisonError::into_inner);
                state = woken;
                if wait.timed_out() && Instant::now() >= state.last_request + state.idle {
                    source = None;
                    state.open -= 1;
                }
            }
            continue;
        }
        let Some(segment) = state.queue.pop_front() else {
            continue;
        };
        let key = state.key;
        let video = state.video.clone();
        let stale = source.is_some() && matrix != state.matrix_generation;
        drop(state);
        if stale {
            source = None;
            shared.lock().open -= 1;
        }

        let mut failure = Vec::new();
        if source.is_none() {
            let opened = open_decoder(&*shared.backend, &video);
            let mut state = shared.lock();
            match opened {
                Ok(opened) => {
                    source = Some(opened);
                    matrix = state.matrix_generation;
                    state.open += 1;
                }
                Err(Text(text)) => failure = text,
            }
        }
        for frame in segment.frames {
            let decoded = source.as_mut().map(|source| {
                source.frame(frame).map(|f| {
                    shrink_frame(
                        f.pixels,
                        f.width,
                        f.height,
                        f.stride,
                        key.max_edge,
                        key.luma,
                    )
                })
            });
            let mut state = shared.lock();
            let current = segment.generation == state.generation;
            if current {
                match decoded {
                    Some(Ok(shrunk)) => {
                        state.done.entry(frame).or_insert(shrunk);
                    }
                    Some(Err(Text(text))) => {
                        state.failed.entry(frame).or_insert(text);
                    }
                    None => {
                        state.failed.entry(frame).or_insert_with(|| failure.clone());
                    }
                }
            }
            drop(state);
            shared.ready.notify_all();
            if !current {
                break;
            }
        }
        state = shared.lock();
    }
    if source.is_some() {
        state.open -= 1;
    }
}
