use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use hikari_helper_framing::{Decoder, Header, Outcome, encode, kind};
use hikari_helper_messages::Reader;
use hikari_media_protocol::{EOF, HELPER_NAME, NOT_OPEN, PROTOCOL_VERSION, Request};

use crate::port::{
    AudioBlock, AudioFailure, AudioInfo, AudioStage, AudioTrack, BlockRead, DisplayAudioOpened,
    DisplayAudioPort, IndexRequest, MediaProbe, OpenedCallback, PcmChunk, PcmStream,
    ProbedCallback, ProgressCallback, ReadCallback, SampleFormat, SourceError, SourceTimeline,
};

#[derive(Debug)]
pub struct IndexedFrame {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pts: i64,
    pub bgra: Vec<u8>,
}

pub type TimelineCallback = Box<dyn FnOnce(Result<SourceTimeline, SourceError>) + Send>;
pub type AudioInfoCallback = Box<dyn FnOnce(Result<AudioInfo, SourceError>) + Send>;
pub type AudioBlockCallback = Box<dyn FnOnce(Result<AudioBlock, SourceError>) + Send>;
pub type FrameCallback = Box<dyn FnOnce(Result<IndexedFrame, SourceError>) + Send>;
pub type PcmStreamCallback = Box<dyn FnOnce(Result<PcmStream, SourceError>) + Send>;
pub type PcmChunkCallback = Box<dyn FnOnce(Result<PcmChunk, SourceError>) + Send>;

enum PendingKind {
    Open {
        handoff_candidate: String,
        progress: Option<ProgressCallback>,
        done: TimelineCallback,
    },
    Frame {
        bgra: Vec<u8>,
        done: FrameCallback,
    },
    OpenAudio {
        done: AudioInfoCallback,
    },
    Audio {
        channels: i32,
        done: AudioBlockCallback,
    },
    PcmBegin {
        out_rate: i32,
        out_channels: i32,
        done: PcmStreamCallback,
    },
    PcmNext {
        frame_cursor: i64,
        done: PcmChunkCallback,
    },
    Probe {
        done: ProbedCallback,
    },
    OpenDisplayAudio {
        progress: Option<ProgressCallback>,
        done: OpenedCallback,
    },
    DisplayRead {
        channels: i32,
        done: ReadCallback,
    },
    Close,
}

impl PendingKind {
    fn is_media_read(&self) -> bool {
        matches!(
            self,
            Self::Frame { .. } | Self::Audio { .. } | Self::PcmBegin { .. } | Self::PcmNext { .. }
        )
    }

    fn is_display(&self) -> bool {
        matches!(
            self,
            Self::Probe { .. } | Self::OpenDisplayAudio { .. } | Self::DisplayRead { .. }
        )
    }

    fn fail_with(self, err: SourceError) {
        match self {
            Self::Open { done, .. } => done(Err(err)),
            Self::Frame { done, .. } => done(Err(err)),
            Self::OpenAudio { done } => done(Err(err)),
            Self::Audio { done, .. } => done(Err(err)),
            Self::PcmBegin { done, .. } => done(Err(err)),
            Self::PcmNext { done, .. } => done(Err(err)),
            Self::Probe { done } => done(Err(AudioFailure {
                error: err,
                stage: AudioStage::Host,
                message: String::new(),
                samples: Vec::new(),
            })),
            Self::OpenDisplayAudio { done, .. } => done(Err(AudioFailure {
                error: err,
                stage: AudioStage::Host,
                message: String::new(),
                samples: Vec::new(),
            })),
            Self::DisplayRead { done, .. } => done(Err(AudioFailure {
                error: err,
                stage: AudioStage::Host,
                message: String::new(),
                samples: Vec::new(),
            })),
            Self::Close => {}
        }
    }
}

struct PendingRequest {
    generation: u64,
    kind: PendingKind,
}

struct RunningHelper {
    child: Child,
    stdin: ChildStdin,
    session: u64,
}

struct ClientState {
    binary: PathBuf,
    helper: Option<RunningHelper>,
    reader: Option<JoinHandle<()>>,
    lost: bool,
    session_seq: u64,
    next_request: u64,
    read_generation: u64,
    read_supersede_error: SourceError,
    display_generation: u64,
    display_supersede_error: SourceError,
    pending: HashMap<u64, PendingRequest>,
    audio_channels: i32,
    display_channels: i32,
    pcm_cursor: i64,
    owned_handoff: Option<PathBuf>,
}

pub struct HelperAudioClient {
    state: Arc<Mutex<ClientState>>,
}

static HANDOFF_SEQ: AtomicU64 = AtomicU64::new(1);

impl HelperAudioClient {
    pub fn new(helper_binary: impl Into<PathBuf>) -> Self {
        Self {
            state: Arc::new(Mutex::new(ClientState {
                binary: helper_binary.into(),
                helper: None,
                reader: None,
                lost: false,
                session_seq: 0,
                next_request: 1,
                read_generation: 0,
                read_supersede_error: SourceError::Cancelled,
                display_generation: 0,
                display_supersede_error: SourceError::Cancelled,
                pending: HashMap::new(),
                audio_channels: 0,
                display_channels: 0,
                pcm_cursor: 0,
                owned_handoff: None,
            })),
        }
    }

    pub fn helper_pid(&self) -> Option<u32> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .helper
            .as_ref()
            .map(|h| h.child.id())
    }

    pub fn stop(&self) {
        let (helper, reader, pending) = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.lost = true;
            s.read_generation += 1;
            s.read_supersede_error = SourceError::HelperLost;
            s.display_generation += 1;
            s.display_supersede_error = SourceError::HelperLost;
            let pending: Vec<PendingKind> = s.pending.drain().map(|(_, v)| v.kind).collect();
            (s.helper.take(), s.reader.take(), pending)
        };
        if let Some(mut h) = helper {
            drop(h.stdin);
            let _ = h.child.kill();
            let _ = h.child.wait();
        }
        // MUST KILL: the reader thread can be the last owner of the client
        if let Some(handle) = reader
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
        for p in pending {
            p.fail_with(SourceError::HelperLost);
        }
    }

    pub fn release_index_handoff(&self, path: &str) {
        if path.is_empty() {
            return;
        }
        let target = Path::new(path);
        let remove = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if s.owned_handoff.as_deref() == Some(target) {
                s.owned_handoff.take()
            } else {
                None
            }
        };
        if let Some(p) = remove {
            let _ = fs::remove_file(p);
        }
    }

    pub fn open(&self, path: &str, progress: Option<ProgressCallback>, done: TimelineCallback) {
        self.open_indexed(
            path,
            IndexRequest {
                audio_track: -2,
                index_file: String::new(),
            },
            progress,
            done,
        );
    }

    pub fn open_indexed(
        &self,
        path: &str,
        req: IndexRequest,
        progress: Option<ProgressCallback>,
        done: TimelineCallback,
    ) {
        let (old_handoff, superseded) = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.lost = false;
            s.audio_channels = 0;
            let handoff = s.owned_handoff.take();
            let superseded = supersede_reads_locked(&mut s, SourceError::Stale);
            (handoff, superseded)
        };
        if let Some(p) = old_handoff {
            let _ = fs::remove_file(p);
        }
        for k in superseded {
            k.fail_with(SourceError::Stale);
        }

        let handoff_candidate = if req.index_file.is_empty() {
            String::new()
        } else {
            let id = HANDOFF_SEQ.fetch_add(1, Ordering::Relaxed);
            std::env::temp_dir()
                .join(format!(
                    "hikari-index-handoff-{}-{id}.ffindex",
                    std::process::id()
                ))
                .to_string_lossy()
                .into_owned()
        };

        let payload = Request::Open {
            path: path.as_bytes(),
            audio_track: req.audio_track,
            index_file: req.index_file.as_bytes(),
            handoff_file: handoff_candidate.as_bytes(),
            decode_threads: 1,
            batch_threads: 1,
        }
        .encode();

        self.send_request(
            &payload,
            true,
            PendingKind::Open {
                handoff_candidate,
                progress,
                done,
            },
        );
    }

    pub fn open_audio(&self, track: i32, done: AudioInfoCallback) {
        let payload = Request::OpenAudio { track }.encode();
        self.send_request(&payload, false, PendingKind::OpenAudio { done });
    }

    pub fn audio(&self, start: i64, count: i64, done: AudioBlockCallback) {
        let channels = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .audio_channels;
        let payload = Request::Audio { start, count }.encode();
        self.send_request(&payload, false, PendingKind::Audio { channels, done });
    }

    pub fn frame(&self, index: i32, done: FrameCallback) {
        let payload = Request::Frame { index }.encode();
        self.send_request(
            &payload,
            false,
            PendingKind::Frame {
                bgra: Vec::new(),
                done,
            },
        );
    }

    pub fn begin_pcm(
        &self,
        start: i64,
        count: i64,
        out_rate: i32,
        out_channels: i32,
        done: PcmStreamCallback,
    ) {
        let payload = Request::PcmBegin {
            start,
            count,
            out_rate,
            out_channels,
        }
        .encode();
        self.send_request(
            &payload,
            false,
            PendingKind::PcmBegin {
                out_rate,
                out_channels,
                done,
            },
        );
    }

    pub fn next_pcm(&self, max_frames: i64, done: PcmChunkCallback) {
        let cursor = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pcm_cursor;
        let payload = Request::PcmNext { max_frames }.encode();
        self.send_request(
            &payload,
            false,
            PendingKind::PcmNext {
                frame_cursor: cursor,
                done,
            },
        );
    }

    pub fn cancel_reads(&self) {
        self.supersede_reads(SourceError::Cancelled);
    }

    fn supersede_reads(&self, err: SourceError) {
        let cancelled = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            supersede_reads_locked(&mut s, err)
        };
        for k in cancelled {
            k.fail_with(err);
        }
    }

    fn send_request(&self, payload: &[u8], may_spawn: bool, pending_kind: PendingKind) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.lost && !may_spawn {
            drop(s);
            pending_kind.fail_with(SourceError::HelperLost);
            return;
        }
        let may_restart = may_spawn && s.helper.is_some();
        if s.helper.is_none() {
            if !may_spawn {
                drop(s);
                pending_kind.fail_with(SourceError::NotOpen);
                return;
            }
            if let Err(err) = self.spawn_locked(&mut s) {
                drop(s);
                pending_kind.fail_with(err);
                return;
            }
        }
        let req_id = s.next_request;
        s.next_request += 1;
        let session = s.helper.as_ref().expect("helper running").session;
        let write_ok = if let Some(h) = s.helper.as_mut() {
            write_frame(
                &mut h.stdin,
                Header {
                    kind: kind::REQUEST,
                    code: 0,
                    session,
                    run: 1,
                    request: req_id,
                },
                payload,
            )
        } else {
            false
        };
        if !write_ok {
            s.lost = true;
            drop(s);
            if may_restart {
                self.stop();
                self.send_request(payload, may_spawn, pending_kind);
            } else {
                pending_kind.fail_with(SourceError::HelperLost);
            }
            return;
        }
        let generation = if pending_kind.is_media_read() {
            s.read_generation
        } else if pending_kind.is_display() {
            s.display_generation
        } else {
            0
        };
        s.pending.insert(
            req_id,
            PendingRequest {
                generation,
                kind: pending_kind,
            },
        );
    }

    fn spawn_locked(&self, s: &mut ClientState) -> Result<(), SourceError> {
        if let Some(old_reader) = s.reader.take() {
            let _ = old_reader.join();
        }
        let mut program = Process::new(&s.binary);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            program.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = program
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| SourceError::MissingDependency)?;
        let mut stdin = child.stdin.take().ok_or(SourceError::BackendFailure)?;
        let mut stdout = child.stdout.take().ok_or(SourceError::BackendFailure)?;

        let mut decoder = Decoder::new();
        let mut buf = vec![0u8; 4096];
        let hello = loop {
            if let Some(frame) = decoder.take_frame() {
                break (frame.header, decoder.payload(&frame).to_vec());
            }
            let n = stdout.read(&mut buf).map_err(|_| SourceError::HelperLost)?;
            if n == 0 {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SourceError::HelperLost);
            }
            decoder.feed(&buf[..n]);
            if decoder.failed() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SourceError::BackendFailure);
            }
        };
        if hello.0.kind != kind::HELLO || hello.0.code != PROTOCOL_VERSION || hello.1 != HELPER_NAME
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SourceError::BackendFailure);
        }

        s.session_seq += 1;
        let session = s.session_seq;
        if !write_frame(
            &mut stdin,
            Header {
                kind: kind::WELCOME,
                code: 0,
                session,
                run: 1,
                request: 0,
            },
            &[],
        ) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SourceError::HelperLost);
        }

        s.helper = Some(RunningHelper {
            child,
            stdin,
            session,
        });
        s.lost = false;
        let state_ref = Arc::clone(&self.state);
        s.reader = Some(thread::spawn(move || {
            reader_loop(state_ref, session, stdout, decoder);
        }));
        Ok(())
    }
}

impl Drop for HelperAudioClient {
    fn drop(&mut self) {
        self.stop();
        let handoff = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .owned_handoff
            .take();
        if let Some(p) = handoff {
            let _ = fs::remove_file(p);
        }
    }
}

impl DisplayAudioPort for HelperAudioClient {
    fn probe(&self, path: &str, done: ProbedCallback) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).lost = false;
        let payload = Request::Probe {
            path: path.as_bytes(),
        }
        .encode();
        self.send_request(&payload, true, PendingKind::Probe { done });
    }

    fn open_display_audio(
        &self,
        path: &str,
        track: i32,
        index_file: &str,
        progress: ProgressCallback,
        done: OpenedCallback,
    ) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).lost = false;
        let payload = Request::OpenDisplayAudio {
            path: path.as_bytes(),
            track,
            index_file: index_file.as_bytes(),
        }
        .encode();
        self.send_request(
            &payload,
            true,
            PendingKind::OpenDisplayAudio {
                progress: Some(progress),
                done,
            },
        );
    }

    fn display_audio(&self, read: BlockRead, done: ReadCallback) {
        let channels = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .display_channels;
        let payload = Request::DisplayRead {
            start: read.start,
            frames: read.frames,
            decode: read.decode,
            fresh: read.fresh,
        }
        .encode();
        self.send_request(&payload, false, PendingKind::DisplayRead { channels, done });
    }

    fn cancel_display(&self) {
        let cancelled: Vec<PendingKind> = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.display_generation += 1;
            s.display_supersede_error = SourceError::Cancelled;
            let ids: Vec<u64> = s
                .pending
                .iter()
                .filter_map(|(&id, r)| r.kind.is_display().then_some(id))
                .collect();
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(h) = s.helper.as_mut() {
                    let _ = write_frame(
                        &mut h.stdin,
                        Header {
                            kind: kind::CANCEL,
                            code: 0,
                            session: h.session,
                            run: 1,
                            request: id,
                        },
                        &[],
                    );
                }
                if let Some(r) = s.pending.remove(&id) {
                    out.push(r.kind);
                }
            }
            out
        };
        for k in cancelled {
            k.fail_with(SourceError::Cancelled);
        }
    }

    fn close_display(&self) {
        self.cancel_display();
        let has_helper = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .helper
            .is_some();
        if has_helper {
            let payload = Request::Close.encode();
            self.send_request(&payload, false, PendingKind::Close);
        }
    }
}

fn supersede_reads_locked(s: &mut ClientState, err: SourceError) -> Vec<PendingKind> {
    s.read_generation += 1;
    s.read_supersede_error = err;
    let ids: Vec<u64> = s
        .pending
        .iter()
        .filter_map(|(&id, r)| r.kind.is_media_read().then_some(id))
        .collect();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(h) = s.helper.as_mut() {
            let _ = write_frame(
                &mut h.stdin,
                Header {
                    kind: kind::CANCEL,
                    code: 0,
                    session: h.session,
                    run: 1,
                    request: id,
                },
                &[],
            );
        }
        if let Some(r) = s.pending.remove(&id) {
            out.push(r.kind);
        }
    }
    out
}

fn read_superseded(state: &Arc<Mutex<ClientState>>, generation: u64) -> Option<SourceError> {
    let s = state.lock().unwrap_or_else(|e| e.into_inner());
    (s.read_generation != generation).then_some(s.read_supersede_error)
}

fn display_superseded(state: &Arc<Mutex<ClientState>>, generation: u64) -> Option<SourceError> {
    let s = state.lock().unwrap_or_else(|e| e.into_inner());
    (s.display_generation != generation).then_some(s.display_supersede_error)
}

fn write_frame(stdin: &mut ChildStdin, header: Header, payload: &[u8]) -> bool {
    let Some(bytes) = encode(&header, payload) else {
        return false;
    };
    stdin.write_all(&bytes).and_then(|()| stdin.flush()).is_ok()
}

fn reader_loop(
    state: Arc<Mutex<ClientState>>,
    session: u64,
    mut stdout: std::process::ChildStdout,
    mut decoder: Decoder,
) {
    let mut buf = vec![0u8; 1 << 16];
    loop {
        while let Some(frame) = decoder.take_frame() {
            let header = frame.header;
            let payload = decoder.payload(&frame).to_vec();
            if header.session != session {
                continue;
            }
            dispatch_frame(&state, header, payload);
        }
        if decoder.failed() {
            break;
        }
        match stdout.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => decoder.feed(&buf[..n]),
        }
    }

    let (ended, pending): (_, Vec<PendingKind>) = {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if s.helper.as_ref().is_some_and(|h| h.session == session) {
            s.lost = true;
            let ended = s.helper.take();
            s.read_generation += 1;
            s.read_supersede_error = SourceError::HelperLost;
            s.display_generation += 1;
            s.display_supersede_error = SourceError::HelperLost;
            (ended, s.pending.drain().map(|(_, v)| v.kind).collect())
        } else {
            (None, Vec::new())
        }
    };
    if let Some(mut helper) = ended {
        let _ = helper.child.kill();
        let _ = helper.child.wait();
    }
    for p in pending {
        p.fail_with(SourceError::HelperLost);
    }
}

fn dispatch_frame(state: &Arc<Mutex<ClientState>>, header: Header, payload: Vec<u8>) {
    match header.kind {
        kind::PROGRESS => {
            let mut r = Reader::new(&payload);
            let done = r.i64();
            let total = r.i64();
            if !r.ok() {
                return;
            }
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(PendingRequest {
                kind:
                    PendingKind::Open {
                        progress: Some(cb), ..
                    }
                    | PendingKind::OpenDisplayAudio {
                        progress: Some(cb), ..
                    },
                ..
            }) = s.pending.get_mut(&header.request)
            {
                cb(done, total);
            }
        }
        kind::REPLY => {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(PendingRequest {
                kind: PendingKind::Frame { bgra, .. },
                ..
            }) = s.pending.get_mut(&header.request)
            {
                bgra.extend_from_slice(&payload);
            }
        }
        kind::TERMINAL => {
            let item = state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pending
                .remove(&header.request);
            let Some(item) = item else {
                return;
            };
            let outcome = Outcome::from_u16(header.code).unwrap_or(Outcome::Failed);
            finish_pending(state, item, outcome, &payload);
        }
        _ => {}
    }
}

fn map_error(outcome: Outcome, text: &[u8]) -> SourceError {
    match outcome {
        Outcome::Cancelled => SourceError::Cancelled,
        Outcome::Unsupported => SourceError::Unsupported,
        Outcome::InvalidInput => {
            if text == EOF {
                SourceError::EndOfStream
            } else if text == NOT_OPEN {
                SourceError::NotOpen
            } else {
                SourceError::InvalidInput
            }
        }
        _ => SourceError::BackendFailure,
    }
}

fn decode_staged_failure(outcome: Outcome, payload: &[u8]) -> AudioFailure {
    let mut r = Reader::new(payload);
    let stage = AudioStage::from_protocol(r.u8());
    let text = r.str();
    if r.ok() {
        AudioFailure {
            error: map_error(outcome, text),
            stage,
            message: String::from_utf8_lossy(text).into_owned(),
            samples: Vec::new(),
        }
    } else {
        AudioFailure {
            error: map_error(outcome, payload),
            stage: AudioStage::Host,
            message: String::from_utf8_lossy(payload).into_owned(),
            samples: Vec::new(),
        }
    }
}

fn decode_audio_info(r: &mut Reader<'_>) -> Option<AudioInfo> {
    let info = AudioInfo {
        track: r.i32(),
        format: SampleFormat::from_protocol(r.i32()),
        sample_rate: r.i32(),
        bits_per_sample: r.i32(),
        channels: r.i32(),
        channel_layout: r.i64(),
        sample_count: r.i64(),
        origin_microseconds: r.i64(),
    };
    r.ok().then_some(info)
}

fn finish_pending(
    state: &Arc<Mutex<ClientState>>,
    item: PendingRequest,
    outcome: Outcome,
    payload: &[u8],
) {
    let generation = item.generation;
    match item.kind {
        PendingKind::Open {
            handoff_candidate,
            done,
            ..
        } => {
            if outcome != Outcome::Ok {
                let f = decode_staged_failure(outcome, payload);
                done(Err(f.error));
                return;
            }
            let mut r = Reader::new(payload);
            let track = r.i32();
            let fps_numerator = r.i64();
            let fps_denominator = r.i64();
            let time_base_numerator = r.i64();
            let time_base_denominator = r.i64();
            let pts_len = r.i32().max(0) as usize;
            let mut pts = Vec::with_capacity(pts_len);
            for _ in 0..pts_len {
                pts.push(r.i64());
            }
            let first_audio_track = r.i32();
            let tracks_len = r.i32().max(0) as usize;
            let mut audio_tracks = Vec::with_capacity(tracks_len);
            for _ in 0..tracks_len {
                audio_tracks.push(r.i32());
            }
            let kf_len = r.i32().max(0) as usize;
            let mut keyframes = Vec::with_capacity(kf_len);
            for _ in 0..kf_len {
                keyframes.push(r.i32());
            }
            let new_index = r.u8() != 0;
            let handed_off = r.u8() != 0;
            let width = r.i32();
            let height = r.i32();
            if !r.ok() {
                done(Err(SourceError::BackendFailure));
                return;
            }
            let handoff_index_file = if handed_off && !handoff_candidate.is_empty() {
                state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .owned_handoff = Some(PathBuf::from(&handoff_candidate));
                handoff_candidate
            } else {
                String::new()
            };
            done(Ok(SourceTimeline {
                track,
                fps_numerator,
                fps_denominator,
                time_base_numerator,
                time_base_denominator,
                pts,
                first_audio_track,
                audio_tracks,
                keyframes,
                new_index,
                handoff_index_file,
                width,
                height,
            }));
        }
        PendingKind::Frame { mut bgra, done } => {
            if outcome != Outcome::Ok {
                done(Err(map_error(outcome, payload)));
                return;
            }
            let mut r = Reader::new(payload);
            let width = r.i32();
            let height = r.i32();
            let stride = r.i32();
            let pts = r.i64();
            if bgra.is_empty() && payload.len() > 20 {
                bgra = r.bytes().to_vec();
            }
            if !r.ok() {
                done(Err(SourceError::BackendFailure));
                return;
            }
            if let Some(err) = read_superseded(state, generation) {
                done(Err(err));
                return;
            }
            done(Ok(IndexedFrame {
                width,
                height,
                stride,
                pts,
                bgra,
            }));
        }
        PendingKind::OpenAudio { done } => {
            if outcome != Outcome::Ok {
                done(Err(map_error(outcome, payload)));
                return;
            }
            let mut r = Reader::new(payload);
            let Some(info) = decode_audio_info(&mut r) else {
                done(Err(SourceError::BackendFailure));
                return;
            };
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .audio_channels = info.channels;
            done(Ok(info));
        }
        PendingKind::Audio { channels, done } => {
            if outcome != Outcome::Ok {
                done(Err(map_error(outcome, payload)));
                return;
            }
            let mut r = Reader::new(payload);
            let start = r.i64();
            let count = r.i64();
            let samples = r.bytes();
            if !r.ok() {
                done(Err(SourceError::BackendFailure));
                return;
            }
            if let Some(err) = read_superseded(state, generation) {
                done(Err(err));
                return;
            }
            done(Ok(AudioBlock {
                start,
                count,
                channels,
                samples: samples.to_vec(),
            }));
        }
        PendingKind::PcmBegin {
            out_rate,
            out_channels,
            done,
        } => {
            if outcome != Outcome::Ok {
                done(Err(map_error(outcome, payload)));
                return;
            }
            let mut r = Reader::new(payload);
            let start = r.i64();
            let count = r.i64();
            let total_frames = r.i64();
            if !r.ok() {
                done(Err(SourceError::BackendFailure));
                return;
            }
            {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                if s.read_generation != generation {
                    let err = s.read_supersede_error;
                    drop(s);
                    done(Err(err));
                    return;
                }
                s.pcm_cursor = 0;
            }
            done(Ok(PcmStream {
                start,
                count,
                sample_rate: out_rate,
                channels: out_channels,
                total_frames,
            }));
        }
        PendingKind::PcmNext { frame_cursor, done } => {
            if outcome != Outcome::Ok {
                done(Err(map_error(outcome, payload)));
                return;
            }
            let mut r = Reader::new(payload);
            let frames = r.i64();
            let end = r.u8() != 0;
            let bytes = r.bytes();
            if !r.ok() {
                done(Err(SourceError::BackendFailure));
                return;
            }
            let samples: Vec<f32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| f32::from_le_bytes(c))
                .collect();
            {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                if s.read_generation != generation {
                    let err = s.read_supersede_error;
                    drop(s);
                    done(Err(err));
                    return;
                }
                s.pcm_cursor = frame_cursor + frames;
            }
            done(Ok(PcmChunk {
                frame: frame_cursor,
                count: frames,
                end,
                samples,
            }));
        }
        PendingKind::Probe { done } => {
            if outcome != Outcome::Ok {
                done(Err(decode_staged_failure(outcome, payload)));
                return;
            }
            let mut r = Reader::new(payload);
            let has_video = r.u8() != 0;
            let count = r.i32().max(0) as usize;
            let mut audio = Vec::with_capacity(count);
            for _ in 0..count {
                let index = r.i32();
                let has_name = r.u8() != 0;
                let name = String::from_utf8_lossy(r.str()).into_owned();
                let has_language = r.u8() != 0;
                let language = String::from_utf8_lossy(r.str()).into_owned();
                let codec = String::from_utf8_lossy(r.str()).into_owned();
                audio.push(AudioTrack {
                    index,
                    has_name,
                    has_language,
                    name,
                    language,
                    codec,
                });
            }
            if !r.ok() {
                done(Err(AudioFailure::default()));
                return;
            }
            if let Some(err) = display_superseded(state, generation) {
                done(Err(AudioFailure {
                    error: err,
                    stage: AudioStage::Host,
                    message: String::new(),
                    samples: Vec::new(),
                }));
                return;
            }
            done(Ok(MediaProbe { has_video, audio }));
        }
        PendingKind::OpenDisplayAudio { done, .. } => {
            if outcome != Outcome::Ok {
                done(Err(decode_staged_failure(outcome, payload)));
                return;
            }
            let mut r = Reader::new(payload);
            let Some(info) = decode_audio_info(&mut r) else {
                done(Err(AudioFailure::default()));
                return;
            };
            let new_index = r.u8() != 0;
            if !r.ok() {
                done(Err(AudioFailure::default()));
                return;
            }
            {
                let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                if s.display_generation != generation {
                    let err = s.display_supersede_error;
                    drop(s);
                    done(Err(AudioFailure {
                        error: err,
                        stage: AudioStage::Host,
                        message: String::new(),
                        samples: Vec::new(),
                    }));
                    return;
                }
                s.display_channels = info.channels;
            }
            done(Ok(DisplayAudioOpened { info, new_index }));
        }
        PendingKind::DisplayRead { channels, done } => {
            if outcome == Outcome::Ok {
                let mut r = Reader::new(payload);
                let start = r.i64();
                let count = r.i64();
                let samples = r.bytes();
                if !r.ok() {
                    done(Err(AudioFailure::default()));
                    return;
                }
                if let Some(err) = display_superseded(state, generation) {
                    done(Err(AudioFailure {
                        error: err,
                        stage: AudioStage::Host,
                        message: String::new(),
                        samples: Vec::new(),
                    }));
                    return;
                }
                done(Ok(AudioBlock {
                    start,
                    count,
                    channels,
                    samples: samples.to_vec(),
                }));
            } else if outcome == Outcome::Failed {
                let mut r = Reader::new(payload);
                let stage = AudioStage::from_protocol(r.u8());
                let text = r.str();
                let samples = r.bytes();
                if r.ok() {
                    done(Err(AudioFailure {
                        error: map_error(outcome, text),
                        stage,
                        message: String::from_utf8_lossy(text).into_owned(),
                        samples: samples.to_vec(),
                    }));
                } else {
                    done(Err(decode_staged_failure(outcome, payload)));
                }
            } else {
                done(Err(decode_staged_failure(outcome, payload)));
            }
        }
        PendingKind::Close => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use hikari_helper_messages::Writer;

    use super::*;

    fn audio_payload(start: i64, count: i64, samples: &[u8]) -> Vec<u8> {
        let mut w = Writer::new();
        w.i64(start);
        w.i64(count);
        w.bytes(samples);
        w.into_vec()
    }

    #[test]
    fn late_terminal_after_cancel_or_supersede_never_delivers_samples() {
        let client = HelperAudioClient::new("unused-helper");
        let payload = audio_payload(0, 2, &[1, 2, 3, 4, 5, 6, 7, 8]);

        let gen0 = client.state.lock().unwrap().read_generation;
        client.cancel_reads();
        let (tx, rx) = mpsc::channel();
        finish_pending(
            &client.state,
            PendingRequest {
                generation: gen0,
                kind: PendingKind::Audio {
                    channels: 2,
                    done: Box::new(move |r| {
                        let _ = tx.send(r);
                    }),
                },
            },
            Outcome::Ok,
            &payload,
        );
        assert_eq!(rx.recv().unwrap().unwrap_err(), SourceError::Cancelled);

        let gen1 = client.state.lock().unwrap().read_generation;
        {
            let mut s = client.state.lock().unwrap();
            let _ = supersede_reads_locked(&mut s, SourceError::Stale);
        }
        let (tx, rx) = mpsc::channel();
        finish_pending(
            &client.state,
            PendingRequest {
                generation: gen1,
                kind: PendingKind::Audio {
                    channels: 2,
                    done: Box::new(move |r| {
                        let _ = tx.send(r);
                    }),
                },
            },
            Outcome::Ok,
            &payload,
        );
        assert_eq!(rx.recv().unwrap().unwrap_err(), SourceError::Stale);

        let dgen = client.state.lock().unwrap().display_generation;
        client.cancel_display();
        let (tx, rx) = mpsc::channel();
        finish_pending(
            &client.state,
            PendingRequest {
                generation: dgen,
                kind: PendingKind::DisplayRead {
                    channels: 2,
                    done: Box::new(move |r| {
                        let _ = tx.send(r);
                    }),
                },
            },
            Outcome::Ok,
            &payload,
        );
        assert_eq!(
            rx.recv().unwrap().unwrap_err().error,
            SourceError::Cancelled
        );
    }
}
