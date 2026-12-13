//! Host-side client for the out-of-process `hikari-media-helper` indexed video source.

use hikari_helper_framing::{Outcome, kind};
use hikari_helper_host::{HelperHandle, HelperHost, HostError, HostEvent, Limits, State};
use hikari_helper_messages::{Reader, Writer};
use hikari_media_protocol::{Command, EOF, NOT_OPEN, PROTOCOL_VERSION};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Upper bound on accumulated BGRA bytes for a single decoded frame (256 MiB, covering 8K BGRA).
pub const MAX_FRAME_BYTES: usize = 256 << 20;

/// Upper bound on total frame count accepted in a single timeline reply.
pub const MAX_TIMELINE_FRAMES: usize = 10_000_000;

/// Upper bound on batch frame count accepted in a single shrunk-frames request.
pub const MAX_BATCH_FRAMES: usize = 100_000;

pub const PRIMARIES_BT709: i32 = 1;
pub const PRIMARIES_BT2020: i32 = 9;
pub const TRANSFER_BT709: i32 = 1;
pub const TRANSFER_PQ: i32 = 16;

/// Error returned by an [`IndexedSource`] request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    NotOpen,
    EndOfStream,
    InvalidInput,
    Unsupported,
    Cancelled,
    Stale,
    Busy,
    HelperLost,
    MissingDependency,
    BackendFailure,
}

/// Helper stage at which an open failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenStage {
    Indexer,
    Indexing,
    Source,
    Convert,
    Host,
}

/// Structured diagnostic for the most recent failed open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFailure {
    pub stage: OpenStage,
    pub message: String,
}

/// Encoded pixel format metadata reported for frame 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PixelFormat {
    pub name: String,
    pub rgb: bool,
    pub components: i32,
    pub chroma_shift_x: i32,
    pub chroma_shift_y: i32,
    pub bit_depth: i32,
}

/// Timeline and colour metadata returned when an indexed video opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTimeline {
    pub generation: u64,
    pub track: i32,
    pub fps_num: i64,
    pub fps_den: i64,
    pub time_base_num: i64,
    pub time_base_den: i64,
    pub pts: Vec<i64>,
    pub first_audio_track: i32,
    pub audio_tracks: Vec<i32>,
    pub keyframes: Vec<i32>,
    pub new_index: bool,
    pub handoff_index_file: Option<PathBuf>,
    pub width: i32,
    pub height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub color_space: i32,
    pub color_range: i32,
    pub color_primaries: i32,
    pub transfer: i32,
    pub pixel_format: PixelFormat,
}

/// Options controlling audio track indexing and index persistence during open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexRequest {
    pub audio_track: i32,
    pub index_file: Option<PathBuf>,
}

impl IndexRequest {
    pub const EVERY_AUDIO_TRACK: i32 = -2;
}

impl Default for IndexRequest {
    fn default() -> Self {
        Self {
            audio_track: Self::EVERY_AUDIO_TRACK,
            index_file: None,
        }
    }
}

/// Top-down BGRA frame decoded from the indexed source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedFrame {
    pub generation: u64,
    pub index: i32,
    pub pts: i64,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub bgra: Vec<u8>,
}

/// Batch of shrunk frames returned by [`IndexedSource::shrunk_frames`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShrunkFrames {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<Vec<u8>>,
}

/// Thread counts passed to FFMS2 seek and batch decoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeThreads {
    pub seek: i32,
    pub batch: i32,
}

/// Half the machine's logical core count, clamped to `[1, 2]`.
pub fn default_decode_threads() -> i32 {
    let cores = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    ((cores / 2) as i32).clamp(1, 2)
}

impl Default for DecodeThreads {
    fn default() -> Self {
        let count = default_decode_threads();
        Self {
            seek: count,
            batch: count,
        }
    }
}

/// Maps indexing progress `(done, total)` to an integer permille in `[0, 1000]`.
pub fn progress_permille(done: i64, total: i64) -> i32 {
    if total <= 0 || done <= 0 {
        return 0;
    }
    if done >= total {
        return 1000;
    }
    let scaled = i128::from(done) * 1000 / i128::from(total);
    scaled.clamp(0, 1000) as i32
}

pub type ProgressFn = Arc<dyn Fn(i64, i64) + Send + Sync + 'static>;
pub type OpenedFn = Box<dyn FnOnce(Result<SourceTimeline, SourceError>) + Send + 'static>;
pub type FrameFn = Box<dyn FnOnce(Result<IndexedFrame, SourceError>) + Send + 'static>;
pub type ShrunkFn = Box<dyn FnOnce(Result<ShrunkFrames, SourceError>) + Send + 'static>;
pub type BatchDecodersFn = Box<dyn FnOnce(Result<i32, SourceError>) + Send + 'static>;
pub type MatrixFn = Box<dyn FnOnce(Result<(), SourceError>) + Send + 'static>;
pub type HelperLostFn = Arc<dyn Fn(u64) + Send + Sync + 'static>;

struct TrackedRead {
    request_id: Option<u64>,
    resolve: Box<dyn FnOnce(SourceError) + Send + 'static>,
}

type StartReadyFn = Box<dyn FnOnce(Result<HelperHandle, SourceError>) + Send + 'static>;
type OnceSlot<T> = Mutex<Option<Box<dyn FnOnce(T) + Send + 'static>>>;

struct PendingStart {
    generation: u64,
    run: StartReadyFn,
}

struct SharedState {
    host: Option<Arc<HelperHost>>,
    host_handle: Option<HelperHandle>,
    host_id: u64,
    host_ever_ready: bool,
    host_started_at: Option<Instant>,
    helper_session: u64,
    last_helper_startup_ms: f64,
    generation: u64,
    open: bool,
    open_pending: bool,
    open_cancelled: bool,
    lost: bool,
    path: Option<PathBuf>,
    index: IndexRequest,
    open_request: Option<u64>,
    open_failure: Option<OpenFailure>,
    handoff_file: Option<PathBuf>,
    decode_threads: DecodeThreads,
    batch_idle: Duration,
    next_ticket: u64,
    reads: BTreeMap<u64, TrackedRead>,
    ready_waiters: Vec<PendingStart>,
    on_helper_lost: Option<HelperLostFn>,
}

struct Inner {
    program: OsString,
    args: Vec<OsString>,
    state: Mutex<SharedState>,
}

impl Inner {
    fn lock_state(&self) -> MutexGuard<'_, SharedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Out-of-process indexed video source client over [`HelperHost`] and `hikari-media-protocol`.
pub struct IndexedSource {
    inner: Arc<Inner>,
}

impl IndexedSource {
    /// Creates a client that spawns `helper_program` on demand.
    pub fn new(helper_program: impl Into<OsString>) -> Self {
        Self::with_args(helper_program, std::iter::empty::<OsString>())
    }

    /// Creates a client that spawns `helper_program` with explicit command-line `args`.
    pub fn with_args(
        helper_program: impl Into<OsString>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                program: helper_program.into(),
                args: args.into_iter().map(Into::into).collect(),
                state: Mutex::new(SharedState {
                    host: None,
                    host_handle: None,
                    host_id: 0,
                    host_ever_ready: false,
                    host_started_at: None,
                    helper_session: 0,
                    last_helper_startup_ms: 0.0,
                    generation: 0,
                    open: false,
                    open_pending: false,
                    open_cancelled: false,
                    lost: false,
                    path: None,
                    index: IndexRequest::default(),
                    open_request: None,
                    open_failure: None,
                    handoff_file: None,
                    decode_threads: DecodeThreads::default(),
                    batch_idle: Duration::from_secs(30),
                    next_ticket: 0,
                    reads: BTreeMap::new(),
                    ready_waiters: Vec::new(),
                    on_helper_lost: None,
                }),
            }),
        }
    }

    pub fn set_decode_threads(&self, threads: DecodeThreads) {
        self.inner.lock_state().decode_threads = threads;
    }

    pub fn decode_threads(&self) -> DecodeThreads {
        self.inner.lock_state().decode_threads
    }

    pub fn set_batch_idle(&self, idle: Duration) {
        self.inner.lock_state().batch_idle = idle;
    }

    pub fn on_helper_lost(&self, hook: impl Fn(u64) + Send + Sync + 'static) {
        self.inner.lock_state().on_helper_lost = Some(Arc::new(hook));
    }

    pub fn generation(&self) -> u64 {
        self.inner.lock_state().generation
    }

    pub fn is_helper_lost(&self) -> bool {
        self.inner.lock_state().lost
    }

    pub fn last_helper_startup_ms(&self) -> f64 {
        self.inner.lock_state().last_helper_startup_ms
    }

    pub fn open_failure(&self) -> Option<OpenFailure> {
        self.inner.lock_state().open_failure.clone()
    }

    pub fn helper_session(&self) -> u64 {
        self.inner.lock_state().helper_session
    }

    pub fn helper_pid(&self) -> u32 {
        let handle = self.inner.lock_state().host_handle.clone();
        handle.map_or(0, |h| h.process_id())
    }

    pub fn outstanding(&self) -> usize {
        let handle = self.inner.lock_state().host_handle.clone();
        handle.map_or(0, |h| h.outstanding())
    }

    /// Stops the active helper process if one is running.
    pub fn stop_helper(&self) {
        let handle = self.inner.lock_state().host_handle.clone();
        if let Some(h) = handle {
            h.stop();
        }
    }

    /// Opens `path` with default indexing options.
    pub fn open(
        &self,
        path: impl Into<PathBuf>,
        progress: Option<ProgressFn>,
        done: OpenedFn,
    ) -> u64 {
        self.open_indexed(path, IndexRequest::default(), progress, done)
    }

    /// Opens `path` with explicit indexing options, replacing any open source.
    pub fn open_indexed(
        &self,
        path: impl Into<PathBuf>,
        index: IndexRequest,
        progress: Option<ProgressFn>,
        done: OpenedFn,
    ) -> u64 {
        let path = path.into();
        let (generation, prev_open_req, prev_handle, superseded_waiters, stale_handoff) = {
            let mut st = self.inner.lock_state();
            st.generation = st.generation.wrapping_add(1);
            let generation = st.generation;
            st.open = false;
            st.open_pending = true;
            st.open_cancelled = false;
            st.lost = false;
            st.open_failure = None;
            st.path = Some(path.clone());
            st.index = index.clone();
            let prev_open_req = st.open_request.take();
            let prev_handle = st.host_handle.clone();
            let superseded_waiters = std::mem::take(&mut st.ready_waiters);
            let stale_handoff = st.handoff_file.take();
            (
                generation,
                prev_open_req,
                prev_handle,
                superseded_waiters,
                stale_handoff,
            )
        };

        if let Some(old_handoff) = stale_handoff {
            let _ = fs::remove_file(old_handoff);
        }
        if let (Some(handle), Some(req_id)) = (prev_handle, prev_open_req) {
            handle.cancel(req_id);
        }
        for waiter in superseded_waiters {
            (waiter.run)(Err(SourceError::Stale));
        }

        let inner = Arc::clone(&self.inner);
        let done_slot: Arc<Mutex<Option<OpenedFn>>> = Arc::new(Mutex::new(Some(done)));
        let done_slot_run = Arc::clone(&done_slot);

        ensure_helper(
            &self.inner,
            generation,
            Box::new(move |ready| {
                let handle = match ready {
                    Ok(h) => h,
                    Err(err) => {
                        {
                            let mut st = inner.lock_state();
                            if st.generation == generation {
                                st.open_pending = false;
                            }
                        }
                        call_once(&done_slot_run, Err(err));
                        return;
                    }
                };
                let (current_gen, threads, was_cancelled) = {
                    let mut st = inner.lock_state();
                    if st.generation == generation && st.open_cancelled {
                        st.open_pending = false;
                    }
                    (st.generation, st.decode_threads, st.open_cancelled)
                };
                if current_gen != generation {
                    call_once(&done_slot_run, Err(SourceError::Stale));
                    return;
                }
                if was_cancelled {
                    call_once(&done_slot_run, Err(SourceError::Cancelled));
                    return;
                }

                let path_bytes = path.to_string_lossy().into_owned().into_bytes();
                let index_bytes = index
                    .index_file
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned().into_bytes())
                    .unwrap_or_default();
                let mut w = Writer::new();
                w.u8(Command::Open as u8)
                    .str(&path_bytes)
                    .i32(index.audio_track)
                    .str(&index_bytes)
                    .str(b"")
                    .i32(threads.seek)
                    .i32(threads.batch);
                let payload = w.into_vec();

                let inner_cb = Arc::clone(&inner);
                let done_cb = Arc::clone(&done_slot_run);
                let progress_cb = progress.clone();
                let req = handle.request(generation, &payload, move |event| {
                    let event = match event {
                        Ok(e) => e,
                        Err(e) => {
                            let is_current = {
                                let mut st = inner_cb.lock_state();
                                if st.generation == generation {
                                    st.open_request = None;
                                    st.open_pending = false;
                                    true
                                } else {
                                    false
                                }
                            };
                            let err = if is_current {
                                map_host_error(e)
                            } else {
                                SourceError::Stale
                            };
                            call_once(&done_cb, Err(err));
                            return;
                        }
                    };
                    if event.kind == kind::PROGRESS {
                        let mut r = Reader::new(&event.payload);
                        let done_count = r.i64();
                        let total = r.i64();
                        if r.ok() {
                            let active = {
                                let st = inner_cb.lock_state();
                                st.generation == generation && !st.open_cancelled
                            };
                            if active && let Some(ref p) = progress_cb {
                                p(done_count, total);
                            }
                        }
                        return;
                    }
                    if event.kind != kind::TERMINAL {
                        return;
                    }
                    if event.outcome != Outcome::Ok {
                        let (err, failure) = parse_open_failure(event.outcome, &event.payload);
                        let is_current = {
                            let mut st = inner_cb.lock_state();
                            if st.generation == generation {
                                st.open_request = None;
                                st.open_pending = false;
                                st.open_failure = Some(failure);
                                true
                            } else {
                                false
                            }
                        };
                        call_once(
                            &done_cb,
                            Err(if is_current { err } else { SourceError::Stale }),
                        );
                        return;
                    }
                    let decoded = decode_timeline(generation, &event.payload);
                    let outcome = {
                        let mut st = inner_cb.lock_state();
                        if st.generation != generation {
                            Err(SourceError::Stale)
                        } else {
                            st.open_request = None;
                            st.open_pending = false;
                            if st.open_cancelled {
                                Err(SourceError::Cancelled)
                            } else {
                                match decoded {
                                    Ok(timeline) => {
                                        st.open = true;
                                        st.open_failure = None;
                                        Ok(timeline)
                                    }
                                    Err(err) => Err(err),
                                }
                            }
                        }
                    };
                    call_once(&done_cb, outcome);
                });

                match req {
                    Ok(req_id) => {
                        let cancel_immediately = {
                            let mut st = inner.lock_state();
                            if st.generation == generation && st.open_pending {
                                st.open_request = Some(req_id);
                                st.open_cancelled
                            } else {
                                st.generation != generation || st.open_cancelled
                            }
                        };
                        if cancel_immediately {
                            handle.cancel(req_id);
                        }
                    }
                    Err(e) => {
                        {
                            let mut st = inner.lock_state();
                            if st.generation == generation {
                                st.open_pending = false;
                            }
                        }
                        call_once(&done_slot_run, Err(map_host_error(e)));
                    }
                }
            }),
        );

        generation
    }

    /// Reopens the last opened path and index request on a fresh helper generation.
    pub fn restart(&self, progress: Option<ProgressFn>, done: OpenedFn) -> u64 {
        let existing = {
            let st = self.inner.lock_state();
            st.path.clone().map(|p| (p, st.index.clone()))
        };
        let Some((path, index)) = existing else {
            done(Err(SourceError::NotOpen));
            return 0;
        };
        self.open_indexed(path, index, progress, done)
    }

    /// Cancels an in-flight open request, if any.
    pub fn cancel_open(&self) {
        let (handle, req_id, waiters) = {
            let mut st = self.inner.lock_state();
            if !st.open_pending {
                return;
            }
            st.open_cancelled = true;
            let waiters = std::mem::take(&mut st.ready_waiters);
            if !waiters.is_empty() {
                st.open_pending = false;
            }
            (st.host_handle.clone(), st.open_request, waiters)
        };
        if let (Some(h), Some(id)) = (handle, req_id) {
            h.cancel(id);
        }
        for waiter in waiters {
            (waiter.run)(Err(SourceError::Cancelled));
        }
    }

    /// Decodes a single indexed frame by index.
    pub fn frame(&self, index: i32, done: FrameFn) {
        let (generation, handle, ticket, slot) = {
            let mut st = self.inner.lock_state();
            if st.lost {
                drop(st);
                done(Err(SourceError::HelperLost));
                return;
            }
            if !st.open {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            }
            let Some(handle) = st.host_handle.clone() else {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            };
            let generation = st.generation;
            let (ticket, slot) = register_read(&mut st, done);
            (generation, handle, ticket, slot)
        };

        let mut w = Writer::new();
        w.u8(Command::Frame as u8).i32(index);
        let payload = w.into_vec();

        let inner = Arc::clone(&self.inner);
        let slot_cb = Arc::clone(&slot);
        let mut pixels: Vec<u8> = Vec::new();
        let mut overflowed = false;

        let req = handle.request(generation, &payload, move |event| {
            let event = match event {
                Ok(e) => e,
                Err(e) => {
                    finish_read(&inner, ticket, &slot_cb, Err(map_host_error(e)));
                    return;
                }
            };
            if event.kind == kind::REPLY {
                if !overflowed {
                    if pixels
                        .len()
                        .checked_add(event.payload.len())
                        .is_none_or(|n| n > MAX_FRAME_BYTES)
                    {
                        overflowed = true;
                        pixels.clear();
                    } else if pixels.is_empty() {
                        pixels = event.payload;
                    } else {
                        pixels.extend_from_slice(&event.payload);
                    }
                }
                return;
            }
            if event.kind != kind::TERMINAL {
                return;
            }
            let current = inner.lock_state().generation == generation;
            if !current {
                finish_read(&inner, ticket, &slot_cb, Err(SourceError::Stale));
                return;
            }
            if event.outcome != Outcome::Ok {
                let err = map_outcome(event.outcome, &event.payload);
                finish_read(&inner, ticket, &slot_cb, Err(err));
                return;
            }
            if overflowed {
                finish_read(&inner, ticket, &slot_cb, Err(SourceError::BackendFailure));
                return;
            }
            let bgra = std::mem::take(&mut pixels);
            let decoded = decode_frame(generation, index, &event.payload, bgra);
            finish_read(&inner, ticket, &slot_cb, decoded);
        });

        finalize_read_submission(&self.inner, &handle, ticket, &slot, req);
    }

    /// Decodes a range of shrunk frames using the helper's batch decoder pool.
    pub fn shrunk_frames(
        &self,
        from: i32,
        to: i32,
        stride: i32,
        max_edge: i32,
        luma: bool,
        done: ShrunkFn,
    ) {
        let (generation, handle, idle_ms, ticket, slot) = {
            let mut st = self.inner.lock_state();
            if st.lost {
                drop(st);
                done(Err(SourceError::HelperLost));
                return;
            }
            if !st.open {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            }
            let Some(handle) = st.host_handle.clone() else {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            };
            let generation = st.generation;
            let idle_ms = st.batch_idle.as_millis().min(i32::MAX as u128) as i32;
            let (ticket, slot) = register_read(&mut st, done);
            (generation, handle, idle_ms, ticket, slot)
        };

        let cores = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let decoders = ((cores / 2) as i32).clamp(1, 4);

        let mut w = Writer::new();
        w.u8(Command::FrameBatch as u8)
            .i32(from)
            .i32(to)
            .i32(stride)
            .i32(max_edge)
            .u8(u8::from(luma))
            .i32(decoders)
            .i32(idle_ms);
        let payload = w.into_vec();

        let inner = Arc::clone(&self.inner);
        let slot_cb = Arc::clone(&slot);
        let channels: usize = if luma { 1 } else { 4 };
        let mut width: i32 = 0;
        let mut height: i32 = 0;
        let mut by_slot: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut bad_reply = false;

        let req = handle.request(generation, &payload, move |event| {
            let event = match event {
                Ok(e) => e,
                Err(e) => {
                    finish_read(&inner, ticket, &slot_cb, Err(map_host_error(e)));
                    return;
                }
            };
            if inner.lock_state().generation != generation {
                if event.kind == kind::TERMINAL {
                    finish_read(&inner, ticket, &slot_cb, Err(SourceError::Stale));
                }
                return;
            }
            if event.kind == kind::REPLY {
                if !bad_reply
                    && decode_batch_reply(
                        &event.payload,
                        from,
                        stride,
                        channels,
                        &mut width,
                        &mut height,
                        &mut by_slot,
                    )
                    .is_err()
                {
                    bad_reply = true;
                }
                return;
            }
            if event.kind != kind::TERMINAL {
                return;
            }
            if event.outcome != Outcome::Ok {
                let err = map_outcome(event.outcome, &event.payload);
                finish_read(&inner, ticket, &slot_cb, Err(err));
                return;
            }
            if bad_reply {
                finish_read(&inner, ticket, &slot_cb, Err(SourceError::BackendFailure));
                return;
            }
            let mut r = Reader::new(&event.payload);
            let count = r.i32();
            if !r.ok() || !r.at_end() || count < 0 || by_slot.len() != count as usize {
                finish_read(&inner, ticket, &slot_cb, Err(SourceError::BackendFailure));
                return;
            }
            let expected = count as usize;
            let mut pixels = Vec::with_capacity(expected);
            for slot_idx in 0..expected {
                let Some(frame_bytes) = by_slot.remove(&slot_idx) else {
                    finish_read(&inner, ticket, &slot_cb, Err(SourceError::BackendFailure));
                    return;
                };
                pixels.push(frame_bytes);
            }
            finish_read(
                &inner,
                ticket,
                &slot_cb,
                Ok(ShrunkFrames {
                    width,
                    height,
                    pixels,
                }),
            );
        });

        finalize_read_submission(&self.inner, &handle, ticket, &slot, req);
    }

    /// Queries the number of currently open idle batch decoders inside the helper.
    pub fn open_batch_decoders(&self, done: BatchDecodersFn) {
        let (generation, handle, ticket, slot) = {
            let mut st = self.inner.lock_state();
            if st.lost {
                drop(st);
                done(Err(SourceError::HelperLost));
                return;
            }
            if !st.open {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            }
            let Some(handle) = st.host_handle.clone() else {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            };
            let generation = st.generation;
            let (ticket, slot) = register_read(&mut st, done);
            (generation, handle, ticket, slot)
        };

        let payload = [Command::FrameBatchDecoders as u8];
        let inner = Arc::clone(&self.inner);
        let slot_cb = Arc::clone(&slot);
        let req = handle.request(generation, &payload, move |event| {
            let event = match event {
                Ok(e) => e,
                Err(e) => {
                    finish_read(&inner, ticket, &slot_cb, Err(map_host_error(e)));
                    return;
                }
            };
            if event.kind != kind::TERMINAL {
                return;
            }
            if inner.lock_state().generation != generation {
                finish_read(&inner, ticket, &slot_cb, Err(SourceError::Stale));
                return;
            }
            if event.outcome != Outcome::Ok {
                let err = map_outcome(event.outcome, &event.payload);
                finish_read(&inner, ticket, &slot_cb, Err(err));
                return;
            }
            let mut r = Reader::new(&event.payload);
            let open = r.i32();
            if !r.ok() || !r.at_end() || open < 0 {
                finish_read(&inner, ticket, &slot_cb, Err(SourceError::BackendFailure));
                return;
            }
            finish_read(&inner, ticket, &slot_cb, Ok(open));
        });

        finalize_read_submission(&self.inner, &handle, ticket, &slot, req);
    }

    /// Overrides the YCbCr input matrix and range used for subsequent decoded frames.
    pub fn set_input_matrix(&self, color_space: i32, color_range: i32, done: MatrixFn) {
        let (generation, handle, ticket, slot) = {
            let mut st = self.inner.lock_state();
            if st.lost {
                drop(st);
                done(Err(SourceError::HelperLost));
                return;
            }
            if !st.open {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            }
            let Some(handle) = st.host_handle.clone() else {
                drop(st);
                done(Err(SourceError::NotOpen));
                return;
            };
            let generation = st.generation;
            let (ticket, slot) = register_read(&mut st, done);
            (generation, handle, ticket, slot)
        };

        let mut w = Writer::new();
        w.u8(Command::InputMatrix as u8)
            .i32(color_space)
            .i32(color_range);
        let payload = w.into_vec();

        let inner = Arc::clone(&self.inner);
        let slot_cb = Arc::clone(&slot);
        let req = handle.request(generation, &payload, move |event| {
            let event = match event {
                Ok(e) => e,
                Err(e) => {
                    finish_read(&inner, ticket, &slot_cb, Err(map_host_error(e)));
                    return;
                }
            };
            if event.kind != kind::TERMINAL {
                return;
            }
            if inner.lock_state().generation != generation {
                finish_read(&inner, ticket, &slot_cb, Err(SourceError::Stale));
                return;
            }
            if event.outcome != Outcome::Ok {
                let err = map_outcome(event.outcome, &event.payload);
                finish_read(&inner, ticket, &slot_cb, Err(err));
                return;
            }
            finish_read(&inner, ticket, &slot_cb, Ok(()));
        });

        finalize_read_submission(&self.inner, &handle, ticket, &slot, req);
    }

    /// Cancels all in-flight frame, batch, and matrix reads immediately.
    pub fn cancel_reads(&self) {
        let (handle, reads) = {
            let mut st = self.inner.lock_state();
            (st.host_handle.clone(), std::mem::take(&mut st.reads))
        };
        for (_, read) in reads {
            if let (Some(h), Some(req_id)) = (&handle, read.request_id) {
                h.cancel(req_id);
            }
            (read.resolve)(SourceError::Cancelled);
        }
    }

    /// Closes the current media file, cancels pending operations, and asks the helper to release handles.
    pub fn close(&self) {
        let (handle, open_req, reads, waiters, handoff, new_gen) = {
            let mut st = self.inner.lock_state();
            let open_req = st.open_request.take();
            let reads = std::mem::take(&mut st.reads);
            let waiters = std::mem::take(&mut st.ready_waiters);
            let handoff = st.handoff_file.take();
            st.generation = st.generation.wrapping_add(1);
            let new_gen = st.generation;
            st.open = false;
            st.open_pending = false;
            st.open_cancelled = false;
            st.path = None;
            st.open_failure = None;
            (
                st.host_handle.clone(),
                open_req,
                reads,
                waiters,
                handoff,
                new_gen,
            )
        };

        if let Some(handoff_path) = handoff {
            let _ = fs::remove_file(handoff_path);
        }
        if let (Some(h), Some(req_id)) = (&handle, open_req) {
            h.cancel(req_id);
        }
        for (_, read) in reads {
            if let (Some(h), Some(req_id)) = (&handle, read.request_id) {
                h.cancel(req_id);
            }
            (read.resolve)(SourceError::Cancelled);
        }
        for waiter in waiters {
            (waiter.run)(Err(SourceError::Cancelled));
        }
        if let Some(h) = handle
            && h.state() == State::Ready
        {
            let _ = h.request(new_gen, &[Command::Close as u8], |_| {});
        }
    }
}

impl Drop for IndexedSource {
    fn drop(&mut self) {
        let (host, handoff, reads, waiters) = {
            let mut st = self.inner.lock_state();
            st.on_helper_lost = None;
            st.open = false;
            st.open_pending = false;
            st.open_cancelled = false;
            (
                st.host.take(),
                st.handoff_file.take(),
                std::mem::take(&mut st.reads),
                std::mem::take(&mut st.ready_waiters),
            )
        };
        if let Some(handoff_path) = handoff {
            let _ = fs::remove_file(handoff_path);
        }
        drop(reads);
        drop(waiters);
        if let Some(h) = host {
            h.stop();
        }
    }
}

fn ensure_helper(inner: &Arc<Inner>, generation: u64, ready: StartReadyFn) {
    let mut ready_call: Option<(HelperHandle, StartReadyFn)> = None;
    let mut old_host_to_drop: Option<Arc<HelperHost>> = None;
    let mut host_to_start: Option<Arc<HelperHost>> = None;

    {
        let mut st = inner.lock_state();
        if let Some(handle) = &st.host_handle
            && handle.state() == State::Ready
        {
            ready_call = Some((handle.clone(), ready));
        } else {
            let needs_new = match &st.host_handle {
                None => true,
                Some(h) => matches!(h.state(), State::Lost | State::Refused),
            };
            st.ready_waiters.push(PendingStart {
                generation,
                run: ready,
            });
            if needs_new {
                old_host_to_drop = st.host.take();
                st.host_handle = None;
                st.host_id = st.host_id.wrapping_add(1);
                let host_id = st.host_id;
                st.host_ever_ready = false;
                st.host_started_at = Some(Instant::now());

                let inner_cb = Arc::clone(inner);
                let host = Arc::new(
                    HelperHost::new(
                        inner.program.clone(),
                        inner.args.clone(),
                        PROTOCOL_VERSION,
                        Limits::default(),
                    )
                    .with_lifecycle(move |ev| on_host_lifecycle(&inner_cb, host_id, ev)),
                );
                let handle = host.handle();
                st.host_handle = Some(handle);
                st.host = Some(Arc::clone(&host));
                host_to_start = Some(host);
            }
        }
    }

    if let Some(old) = old_host_to_drop {
        old.stop();
    }
    if let Some(host) = host_to_start {
        host.start();
    }
    if let Some((handle, cb)) = ready_call {
        cb(Ok(handle));
    }
}

fn on_host_lifecycle(inner: &Arc<Inner>, host_id: u64, event: HostEvent) {
    match event {
        HostEvent::Ready => {
            let (handle, waiters) = {
                let mut st = inner.lock_state();
                if st.host_id != host_id {
                    return;
                }
                st.host_ever_ready = true;
                st.helper_session = st.helper_session.wrapping_add(1);
                if let Some(started) = st.host_started_at.take() {
                    st.last_helper_startup_ms =
                        (started.elapsed().as_secs_f64() * 1000.0).max(0.001);
                }
                let handle = st.host_handle.clone();
                let waiters = std::mem::take(&mut st.ready_waiters);
                (handle, waiters)
            };
            let current_gen = inner.lock_state().generation;
            for waiter in waiters {
                if waiter.generation != current_gen {
                    (waiter.run)(Err(SourceError::Stale));
                } else if let Some(ref h) = handle {
                    (waiter.run)(Ok(h.clone()));
                } else {
                    (waiter.run)(Err(SourceError::HelperLost));
                }
            }
        }
        HostEvent::Lost | HostEvent::Refused(_) => {
            let (waiters, reads, lost_hook, generation, startup_failed) = {
                let mut st = inner.lock_state();
                if st.host_id != host_id {
                    return;
                }
                let startup_failed = !st.host_ever_ready;
                if !startup_failed {
                    st.lost = true;
                }
                st.open = false;
                st.open_pending = false;
                st.open_cancelled = false;
                st.open_request = None;
                let waiters = std::mem::take(&mut st.ready_waiters);
                let reads = std::mem::take(&mut st.reads);
                let hook = if startup_failed {
                    None
                } else {
                    st.on_helper_lost.clone()
                };
                let generation = st.generation;
                (waiters, reads, hook, generation, startup_failed)
            };
            let waiter_err = if startup_failed {
                SourceError::MissingDependency
            } else {
                SourceError::HelperLost
            };
            for waiter in waiters {
                (waiter.run)(Err(waiter_err));
            }
            for (_, read) in reads {
                (read.resolve)(SourceError::HelperLost);
            }
            if let Some(hook) = lost_hook {
                hook(generation);
            }
        }
    }
}

fn call_once<T>(slot: &OnceSlot<T>, value: T) {
    let cb = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(cb) = cb {
        cb(value);
    }
}

fn register_read<T: Send + 'static>(
    st: &mut SharedState,
    done: Box<dyn FnOnce(Result<T, SourceError>) + Send + 'static>,
) -> (u64, Arc<OnceSlot<Result<T, SourceError>>>) {
    st.next_ticket = st.next_ticket.wrapping_add(1);
    let ticket = st.next_ticket;
    let slot = Arc::new(Mutex::new(Some(done)));
    let slot_cancel = Arc::clone(&slot);
    st.reads.insert(
        ticket,
        TrackedRead {
            request_id: None,
            resolve: Box::new(move |err| call_once(&slot_cancel, Err(err))),
        },
    );
    (ticket, slot)
}

fn finish_read<T: Send + 'static>(
    inner: &Arc<Inner>,
    ticket: u64,
    slot: &OnceSlot<Result<T, SourceError>>,
    value: Result<T, SourceError>,
) {
    {
        let mut st = inner.lock_state();
        st.reads.remove(&ticket);
    }
    call_once(slot, value);
}

fn finalize_read_submission<T: Send + 'static>(
    inner: &Arc<Inner>,
    handle: &HelperHandle,
    ticket: u64,
    slot: &OnceSlot<Result<T, SourceError>>,
    req: Result<u64, HostError>,
) {
    match req {
        Ok(req_id) => {
            let still_tracked = {
                let mut st = inner.lock_state();
                if let Some(entry) = st.reads.get_mut(&ticket) {
                    entry.request_id = Some(req_id);
                    true
                } else {
                    false
                }
            };
            if !still_tracked {
                handle.cancel(req_id);
            }
        }
        Err(e) => {
            finish_read(inner, ticket, slot, Err(map_host_error(e)));
        }
    }
}

fn map_host_error(err: HostError) -> SourceError {
    match err {
        HostError::Busy => SourceError::Busy,
        HostError::HelperLost | HostError::NotReady => SourceError::HelperLost,
    }
}

fn map_outcome(outcome: Outcome, payload: &[u8]) -> SourceError {
    match outcome {
        Outcome::Cancelled => SourceError::Cancelled,
        Outcome::Unsupported => SourceError::Unsupported,
        Outcome::InvalidInput => {
            if payload == EOF {
                SourceError::EndOfStream
            } else if payload == NOT_OPEN {
                SourceError::NotOpen
            } else {
                SourceError::InvalidInput
            }
        }
        _ => SourceError::BackendFailure,
    }
}

fn parse_open_failure(outcome: Outcome, payload: &[u8]) -> (SourceError, OpenFailure) {
    let mut r = Reader::new(payload);
    let raw_stage = r.u8();
    let raw_text = r.str();
    let (stage, text_bytes) = if r.ok() && raw_stage <= 5 {
        let stage = match raw_stage {
            0 => OpenStage::Indexer,
            1 => OpenStage::Indexing,
            2 => OpenStage::Source,
            3 => OpenStage::Convert,
            _ => OpenStage::Host,
        };
        (stage, raw_text)
    } else {
        (OpenStage::Host, payload)
    };
    let error = map_outcome(outcome, text_bytes);
    let message = String::from_utf8_lossy(text_bytes).into_owned();
    (error, OpenFailure { stage, message })
}

fn decode_timeline(generation: u64, payload: &[u8]) -> Result<SourceTimeline, SourceError> {
    let mut r = Reader::new(payload);
    let track = r.i32();
    let fps_num = r.i64();
    let fps_den = r.i64();
    let time_base_num = r.i64();
    let raw_time_base_den = r.i64();
    let time_base_den = raw_time_base_den
        .checked_mul(1000)
        .ok_or(SourceError::BackendFailure)?;

    let pts_count = usize::try_from(r.i32()).map_err(|_| SourceError::BackendFailure)?;
    if pts_count > MAX_TIMELINE_FRAMES {
        return Err(SourceError::BackendFailure);
    }
    let mut pts = Vec::with_capacity(pts_count);
    for _ in 0..pts_count {
        pts.push(r.i64());
        if !r.ok() {
            return Err(SourceError::BackendFailure);
        }
    }

    let first_audio_track = r.i32();
    let audio_count = usize::try_from(r.i32()).map_err(|_| SourceError::BackendFailure)?;
    if audio_count > 1024 {
        return Err(SourceError::BackendFailure);
    }
    let mut audio_tracks = Vec::with_capacity(audio_count);
    for _ in 0..audio_count {
        audio_tracks.push(r.i32());
        if !r.ok() {
            return Err(SourceError::BackendFailure);
        }
    }

    let keyframe_count = usize::try_from(r.i32()).map_err(|_| SourceError::BackendFailure)?;
    if keyframe_count > pts_count {
        return Err(SourceError::BackendFailure);
    }
    let mut keyframes = Vec::with_capacity(keyframe_count);
    for _ in 0..keyframe_count {
        keyframes.push(r.i32());
        if !r.ok() {
            return Err(SourceError::BackendFailure);
        }
    }

    let new_index = r.u8() != 0;
    let _handed_off = r.u8() != 0;
    let width = r.i32();
    let height = r.i32();
    let sar_num = r.i32();
    let sar_den = r.i32();
    let color_space = r.i32();
    let color_range = r.i32();
    let color_primaries = r.i32();
    let transfer = r.i32();

    let pf_name = String::from_utf8_lossy(r.str()).into_owned();
    let pf_rgb = r.u8() != 0;
    let pf_components = r.i32();
    let pf_shift_x = r.i32();
    let pf_shift_y = r.i32();
    let pf_bit_depth = r.i32();

    if !r.ok() || !r.at_end() {
        return Err(SourceError::BackendFailure);
    }

    Ok(SourceTimeline {
        generation,
        track,
        fps_num,
        fps_den,
        time_base_num,
        time_base_den,
        pts,
        first_audio_track,
        audio_tracks,
        keyframes,
        new_index,
        handoff_index_file: None,
        width,
        height,
        sar_num,
        sar_den,
        color_space,
        color_range,
        color_primaries,
        transfer,
        pixel_format: PixelFormat {
            name: pf_name,
            rgb: pf_rgb,
            components: pf_components,
            chroma_shift_x: pf_shift_x,
            chroma_shift_y: pf_shift_y,
            bit_depth: pf_bit_depth,
        },
    })
}

fn decode_frame(
    generation: u64,
    index: i32,
    payload: &[u8],
    bgra: Vec<u8>,
) -> Result<IndexedFrame, SourceError> {
    let mut r = Reader::new(payload);
    let width = r.i32();
    let height = r.i32();
    let stride = r.i32();
    let pts = r.i64();
    if !r.ok() || !r.at_end() || width <= 0 || height <= 0 {
        return Err(SourceError::BackendFailure);
    }
    let min_stride = width.checked_mul(4).ok_or(SourceError::BackendFailure)?;
    if stride < min_stride {
        return Err(SourceError::BackendFailure);
    }
    let expected_len = (stride as usize)
        .checked_mul(height as usize)
        .ok_or(SourceError::BackendFailure)?;
    if expected_len > MAX_FRAME_BYTES || bgra.len() != expected_len {
        return Err(SourceError::BackendFailure);
    }
    Ok(IndexedFrame {
        generation,
        index,
        pts,
        width,
        height,
        stride,
        bgra,
    })
}

fn decode_batch_reply(
    payload: &[u8],
    from: i32,
    stride: i32,
    channels: usize,
    width: &mut i32,
    height: &mut i32,
    by_slot: &mut BTreeMap<usize, Vec<u8>>,
) -> Result<(), SourceError> {
    if stride <= 0 {
        return Err(SourceError::BackendFailure);
    }
    let mut r = Reader::new(payload);
    let frame_idx = r.i32();
    let w = r.i32();
    let h = r.i32();
    let bytes = r.bytes();
    if !r.ok() || !r.at_end() || w <= 0 || h <= 0 || frame_idx < from {
        return Err(SourceError::BackendFailure);
    }
    let delta = frame_idx
        .checked_sub(from)
        .ok_or(SourceError::BackendFailure)?;
    if delta % stride != 0 {
        return Err(SourceError::BackendFailure);
    }
    let slot = (delta / stride) as usize;
    if slot >= MAX_BATCH_FRAMES {
        return Err(SourceError::BackendFailure);
    }
    let expected_len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(channels))
        .ok_or(SourceError::BackendFailure)?;
    if expected_len > MAX_FRAME_BYTES || bytes.len() != expected_len {
        return Err(SourceError::BackendFailure);
    }
    if *width == 0 && *height == 0 {
        *width = w;
        *height = h;
    } else if *width != w || *height != h {
        return Err(SourceError::BackendFailure);
    }
    by_slot.insert(slot, bytes.to_vec());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_media_protocol::replies::{self, FrameDone, Opened, Stage};

    #[test]
    fn decode_frame_validates_checked_bounds() {
        let ok_payload = FrameDone {
            width: 4,
            height: 2,
            stride: 16,
            pts: 42,
        }
        .encode();
        let frame = decode_frame(1, 3, &ok_payload, vec![7u8; 32]).expect("valid frame");
        assert_eq!(frame.width, 4);
        assert_eq!(frame.height, 2);
        assert_eq!(frame.stride, 16);
        assert_eq!(frame.pts, 42);

        let bad_stride = FrameDone {
            width: 4,
            height: 2,
            stride: 8,
            pts: 0,
        }
        .encode();
        assert_eq!(
            decode_frame(1, 0, &bad_stride, vec![0u8; 16]),
            Err(SourceError::BackendFailure)
        );

        let overflow_dims = FrameDone {
            width: i32::MAX,
            height: 2,
            stride: i32::MAX,
            pts: 0,
        }
        .encode();
        assert_eq!(
            decode_frame(1, 0, &overflow_dims, Vec::new()),
            Err(SourceError::BackendFailure)
        );
    }

    #[test]
    fn decode_timeline_scales_time_base_to_seconds_and_rejects_huge_counts() {
        let opened = Opened {
            track: 0,
            fps_num: 24000,
            fps_den: 1001,
            time_base_num: 1,
            time_base_den: 1000,
            pts: vec![0, 42, 83],
            first_audio_track: 1,
            audio_tracks: vec![1],
            keyframes: vec![0],
            new_index: true,
            handed_off: false,
            width: 320,
            height: 240,
            sar_num: 1,
            sar_den: 1,
            color_space: 1,
            color_range: 1,
            primaries: PRIMARIES_BT709,
            transfer: TRANSFER_BT709,
            pixel_format: replies::PixelFormat {
                name: b"yuv420p".to_vec(),
                rgb: false,
                components: 3,
                chroma_shift_x: 1,
                chroma_shift_y: 1,
                bit_depth: 8,
            },
        };
        let tl = decode_timeline(7, &opened.encode()).expect("valid timeline");
        assert_eq!(tl.generation, 7);
        assert_eq!(tl.time_base_num, 1);
        assert_eq!(tl.time_base_den, 1_000_000);
        assert_eq!(tl.pts, vec![0, 42, 83]);
        assert_eq!(tl.pixel_format.name, "yuv420p");

        let (err, fail) = parse_open_failure(
            Outcome::InvalidInput,
            &replies::staged(Stage::Indexer, b"bad"),
        );
        assert_eq!(err, SourceError::InvalidInput);
        assert_eq!(fail.stage, OpenStage::Indexer);
        assert_eq!(fail.message, "bad");
    }
}
