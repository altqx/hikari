use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use hikari_helper_framing::{Outcome, kind};
use hikari_helper_host::{Event, HelperHandle, HelperHost, HostError, HostEvent, Limits, State};
use hikari_helper_messages::Reader;
use hikari_media_protocol::{PROTOCOL_VERSION, Request};

use crate::port::{
    AttachmentReadLimits, AttachmentsCallback, MatroskaAttachment, MatroskaError, MatroskaFailure,
    MatroskaPacket, MatroskaPort, MatroskaSubtitles, MatroskaTrack, ProgressCallback,
    SubtitlesCallback, TracksCallback,
};

struct Mailbox {
    queue: Mutex<VecDeque<Incoming>>,
    ready: Condvar,
}

impl Mailbox {
    fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
        }
    }

    fn push(&self, item: Incoming) {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.push_back(item);
        self.ready.notify_all();
    }

    fn drain_all(&self) -> Vec<Incoming> {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.drain(..).collect()
    }

    fn wait_for_event(&self, timeout: Duration) {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.is_empty() {
            let _ = self
                .ready
                .wait_timeout(queue, timeout)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

enum Incoming {
    Lifecycle {
        host_gen: u64,
        event: HostEvent,
    },
    Event {
        token: u64,
        result: Result<Event, HostError>,
    },
}

enum OpKind {
    SubtitleTracks {
        done: Option<TracksCallback>,
    },
    Subtitles {
        progress: Option<ProgressCallback>,
        packets: Vec<MatroskaPacket>,
        total_bytes: usize,
        failed: Option<MatroskaError>,
        done: Option<SubtitlesCallback>,
    },
    Attachments {
        limits: AttachmentReadLimits,
        list: Vec<MatroskaAttachment>,
        total_bytes: usize,
        failed: Option<MatroskaError>,
        done: Option<AttachmentsCallback>,
    },
}

struct ActiveOp {
    host_request_id: Option<u64>,
    queued_payload: Option<Vec<u8>>,
    kind: OpKind,
}

enum PendingCall {
    Tracks(TracksCallback, Result<Vec<MatroskaTrack>, MatroskaError>),
    Subtitles(SubtitlesCallback, Result<MatroskaSubtitles, MatroskaError>),
    Attachments(
        AttachmentsCallback,
        Result<Vec<MatroskaAttachment>, MatroskaError>,
    ),
}

impl PendingCall {
    fn run(self) {
        match self {
            Self::Tracks(cb, res) => cb(res),
            Self::Subtitles(cb, res) => cb(res),
            Self::Attachments(cb, res) => cb(res),
        }
    }
}

struct PortState {
    host: Option<HelperHost>,
    host_gen: u64,
    next_token: u64,
    current_token: Option<u64>,
    ops: BTreeMap<u64, ActiveOp>,
    ready_hooks: Vec<Box<dyn FnOnce()>>,
}

/// [`MatroskaPort`] backed by a persistent `hikari-media-helper` child process over HKRI framing.
pub struct HelperMatroskaPort {
    program: OsString,
    args: Vec<OsString>,
    limits: Limits,
    mailbox: Arc<Mailbox>,
    state: RefCell<PortState>,
}

impl HelperMatroskaPort {
    pub fn new(program: impl Into<OsString>) -> Self {
        Self::with_args(program, std::iter::empty::<OsString>())
    }

    pub fn with_args(
        program: impl Into<OsString>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            limits: Limits::default(),
            mailbox: Arc::new(Mailbox::new()),
            state: RefCell::new(PortState {
                host: None,
                host_gen: 0,
                next_token: 1,
                current_token: None,
                ops: BTreeMap::new(),
                ready_hooks: Vec::new(),
            }),
        }
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Returns a handle to the current underlying [`HelperHost`], if one has been started.
    pub fn helper_handle(&self) -> Option<HelperHandle> {
        self.state.borrow().host.as_ref().map(HelperHost::handle)
    }

    /// Registers a one-shot callback invoked on the next `poll()` after the helper reports `Ready`.
    pub fn on_ready(&self, hook: impl FnOnce() + 'static) {
        self.state.borrow_mut().ready_hooks.push(Box::new(hook));
    }

    /// Drains queued helper events and invokes callbacks on the caller's thread.
    pub fn poll(&self) {
        loop {
            let items = self.mailbox.drain_all();
            if items.is_empty() {
                break;
            }
            for item in items {
                match item {
                    Incoming::Lifecycle { host_gen, event } => {
                        self.handle_lifecycle(host_gen, event);
                    }
                    Incoming::Event { token, result } => {
                        self.handle_event(token, result);
                    }
                }
            }
        }
    }

    /// Pumps [`Self::poll`] until `done` returns `true` or `timeout` elapses.
    pub fn wait_until(&self, timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            self.poll();
            if done() {
                return true;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                self.poll();
                return done();
            };
            self.mailbox
                .wait_for_event(remaining.min(Duration::from_millis(20)));
        }
    }

    fn ensure_host_locked(&self, state: &mut PortState) -> State {
        let needs_new = match state.host.as_ref() {
            None => true,
            Some(host) => matches!(host.state(), State::Lost | State::Refused),
        };
        if needs_new {
            if let Some(old) = state.host.take() {
                old.stop();
            }
            state.host_gen = state.host_gen.wrapping_add(1);
            let host_gen = state.host_gen;
            let mailbox = Arc::clone(&self.mailbox);
            let host = HelperHost::new(
                self.program.clone(),
                self.args.iter().cloned(),
                PROTOCOL_VERSION,
                self.limits,
            )
            .with_lifecycle(move |event| {
                mailbox.push(Incoming::Lifecycle { host_gen, event });
            });
            host.start();
            let current = host.state();
            state.host = Some(host);
            current
        } else {
            state.host.as_ref().map_or(State::Idle, HelperHost::state)
        }
    }

    fn submit(&self, payload: Vec<u8>, kind: OpKind) {
        let immediate_fail = {
            let mut state = self.state.borrow_mut();
            let token = state.next_token;
            state.next_token = state.next_token.wrapping_add(1);
            let host_state = self.ensure_host_locked(&mut state);
            if host_state == State::Ready {
                let mailbox = Arc::clone(&self.mailbox);
                let req = state.host.as_ref().map(|h| {
                    h.request(0, &payload, move |result| {
                        mailbox.push(Incoming::Event { token, result });
                    })
                });
                match req {
                    Some(Ok(req_id)) => {
                        state.ops.insert(
                            token,
                            ActiveOp {
                                host_request_id: Some(req_id),
                                queued_payload: None,
                                kind,
                            },
                        );
                        state.current_token = Some(token);
                        None
                    }
                    _ => take_done_call(kind, Err(helper_lost())),
                }
            } else if matches!(host_state, State::Starting | State::Idle) {
                state.ops.insert(
                    token,
                    ActiveOp {
                        host_request_id: None,
                        queued_payload: Some(payload),
                        kind,
                    },
                );
                state.current_token = Some(token);
                None
            } else {
                take_done_call(kind, Err(helper_lost()))
            }
        };
        if let Some(call) = immediate_fail {
            call.run();
        }
    }

    fn handle_lifecycle(&self, host_gen: u64, event: HostEvent) {
        let (calls, hooks) = {
            let mut state = self.state.borrow_mut();
            if host_gen != state.host_gen {
                return;
            }
            let mut calls = Vec::new();
            let mut hooks = Vec::new();
            match event {
                HostEvent::Ready => {
                    let tokens: Vec<u64> = state
                        .ops
                        .iter()
                        .filter_map(|(&tok, op)| op.queued_payload.is_some().then_some(tok))
                        .collect();
                    for tok in tokens {
                        let payload = state
                            .ops
                            .get_mut(&tok)
                            .and_then(|op| op.queued_payload.take());
                        let Some(payload) = payload else {
                            continue;
                        };
                        let mailbox = Arc::clone(&self.mailbox);
                        let req = state.host.as_ref().map(|h| {
                            h.request(0, &payload, move |result| {
                                mailbox.push(Incoming::Event { token: tok, result });
                            })
                        });
                        match req {
                            Some(Ok(req_id)) => {
                                if let Some(op) = state.ops.get_mut(&tok) {
                                    op.host_request_id = Some(req_id);
                                }
                            }
                            _ => {
                                if state.current_token == Some(tok) {
                                    state.current_token = None;
                                }
                                if let Some(op) = state.ops.remove(&tok)
                                    && let Some(call) = take_done_call(op.kind, Err(helper_lost()))
                                {
                                    calls.push(call);
                                }
                            }
                        }
                    }
                    hooks = std::mem::take(&mut state.ready_hooks);
                }
                HostEvent::Lost | HostEvent::Refused(_) => {
                    let queued_tokens: Vec<u64> = state
                        .ops
                        .iter()
                        .filter_map(|(&tok, op)| op.host_request_id.is_none().then_some(tok))
                        .collect();
                    for tok in queued_tokens {
                        if state.current_token == Some(tok) {
                            state.current_token = None;
                        }
                        if let Some(op) = state.ops.remove(&tok)
                            && let Some(call) = take_done_call(op.kind, Err(helper_lost()))
                        {
                            calls.push(call);
                        }
                    }
                }
            }
            (calls, hooks)
        };
        for call in calls {
            call.run();
        }
        for hook in hooks {
            hook();
        }
    }

    fn handle_event(&self, token: u64, result: Result<Event, HostError>) {
        match result {
            Err(_) => {
                let call = {
                    let mut state = self.state.borrow_mut();
                    if state.current_token == Some(token) {
                        state.current_token = None;
                    }
                    state
                        .ops
                        .remove(&token)
                        .and_then(|op| take_done_call(op.kind, Err(helper_lost())))
                };
                if let Some(call) = call {
                    call.run();
                }
            }
            Ok(ev) if ev.kind == kind::PROGRESS => {
                let mut reader = Reader::new(&ev.payload);
                let start = reader.i64();
                let total = reader.i64();
                if !reader.ok() {
                    return;
                }
                let progress = {
                    let mut state = self.state.borrow_mut();
                    match state.ops.get_mut(&token).map(|op| &mut op.kind) {
                        Some(OpKind::Subtitles { progress, .. }) => progress.take(),
                        _ => None,
                    }
                };
                if let Some(mut cb) = progress {
                    cb(start, total);
                    let mut state = self.state.borrow_mut();
                    if let Some(OpKind::Subtitles { progress, .. }) =
                        state.ops.get_mut(&token).map(|op| &mut op.kind)
                    {
                        *progress = Some(cb);
                    }
                }
            }
            Ok(ev) if ev.kind == kind::REPLY => {
                let early_call = {
                    let mut state = self.state.borrow_mut();
                    let (cancel_req, call) = match state.ops.get_mut(&token) {
                        Some(op) => match &mut op.kind {
                            OpKind::Subtitles {
                                packets,
                                total_bytes,
                                failed,
                                done,
                                ..
                            } => {
                                if failed.is_some() || done.is_none() {
                                    (None, None)
                                } else {
                                    match decode_subtitle_packets_chunk(
                                        &ev.payload,
                                        packets,
                                        *total_bytes,
                                        MAX_SUBTITLE_TOTAL_BYTES,
                                    ) {
                                        Ok(next_total) => {
                                            *total_bytes = next_total;
                                            (None, None)
                                        }
                                        Err(err) => {
                                            let is_limit =
                                                err.failure == MatroskaFailure::LimitExceeded;
                                            *packets = Vec::new();
                                            *failed = Some(err.clone());
                                            if is_limit {
                                                let req_id = op.host_request_id;
                                                let call = done
                                                    .take()
                                                    .map(|cb| PendingCall::Subtitles(cb, Err(err)));
                                                (req_id, call)
                                            } else {
                                                (None, None)
                                            }
                                        }
                                    }
                                }
                            }
                            OpKind::Attachments {
                                limits,
                                list,
                                total_bytes,
                                failed,
                                done,
                            } => {
                                if failed.is_some() {
                                    (None, None)
                                } else {
                                    match decode_attachment_reply(
                                        &ev.payload,
                                        *limits,
                                        list.len(),
                                        *total_bytes,
                                    ) {
                                        Ok((attachment, next_total)) => {
                                            *total_bytes = next_total;
                                            list.push(attachment);
                                            (None, None)
                                        }
                                        Err(err) => {
                                            let is_limit =
                                                err.failure == MatroskaFailure::LimitExceeded;
                                            *failed = Some(err.clone());
                                            if is_limit {
                                                let req_id = op.host_request_id;
                                                let call = done.take().map(|cb| {
                                                    PendingCall::Attachments(cb, Err(err))
                                                });
                                                (req_id, call)
                                            } else {
                                                (None, None)
                                            }
                                        }
                                    }
                                }
                            }
                            _ => (None, None),
                        },
                        None => (None, None),
                    };
                    if let Some(req_id) = cancel_req
                        && let Some(host) = state.host.as_ref()
                    {
                        host.cancel(req_id);
                    }
                    call
                };
                if let Some(call) = early_call {
                    call.run();
                }
            }
            Ok(ev) if ev.kind == kind::TERMINAL => {
                let call = {
                    let mut state = self.state.borrow_mut();
                    if state.current_token == Some(token) {
                        state.current_token = None;
                    }
                    state
                        .ops
                        .remove(&token)
                        .and_then(|op| finish_terminal(op.kind, ev.outcome, &ev.payload))
                };
                if let Some(call) = call {
                    call.run();
                }
            }
            Ok(_) => {}
        }
    }
}

impl Drop for HelperMatroskaPort {
    fn drop(&mut self) {
        if let Some(host) = self.state.get_mut().host.take() {
            host.stop();
        }
    }
}

impl MatroskaPort for HelperMatroskaPort {
    fn subtitle_tracks(&self, path: &str, done: TracksCallback) {
        let payload = Request::SubtitleTracks {
            path: path.as_bytes(),
        }
        .encode();
        self.submit(payload, OpKind::SubtitleTracks { done: Some(done) });
    }

    fn subtitles(
        &self,
        path: &str,
        track: i32,
        progress: ProgressCallback,
        done: SubtitlesCallback,
    ) {
        let payload = Request::Subtitles {
            path: path.as_bytes(),
            track,
        }
        .encode();
        self.submit(
            payload,
            OpKind::Subtitles {
                progress: Some(progress),
                packets: Vec::new(),
                total_bytes: 0,
                failed: None,
                done: Some(done),
            },
        );
    }

    fn attachments(&self, path: &str, limits: AttachmentReadLimits, done: AttachmentsCallback) {
        let payload = Request::Attachments {
            path: path.as_bytes(),
        }
        .encode();
        self.submit(
            payload,
            OpKind::Attachments {
                limits,
                list: Vec::new(),
                total_bytes: 0,
                failed: None,
                done: Some(done),
            },
        );
    }

    fn cancel(&self) {
        let call = {
            let mut state = self.state.borrow_mut();
            let Some(token) = state.current_token.take() else {
                return;
            };
            let req_id = state.ops.get(&token).and_then(|op| op.host_request_id);
            if let Some(req_id) = req_id {
                if let Some(host) = state.host.as_ref() {
                    host.cancel(req_id);
                }
                state
                    .ops
                    .get_mut(&token)
                    .and_then(|op| take_done_call_mut(&mut op.kind, Err(cancelled())))
            } else {
                state
                    .ops
                    .remove(&token)
                    .and_then(|op| take_done_call(op.kind, Err(cancelled())))
            }
        };
        if let Some(call) = call {
            call.run();
        }
    }
}

fn helper_lost() -> MatroskaError {
    MatroskaError::new(MatroskaFailure::HelperLost, "")
}

fn cancelled() -> MatroskaError {
    MatroskaError::new(MatroskaFailure::Cancelled, "")
}

fn error_of(outcome: Outcome, payload: &[u8]) -> MatroskaError {
    let text = String::from_utf8_lossy(payload).into_owned();
    match outcome {
        Outcome::Cancelled => cancelled(),
        Outcome::Failed => MatroskaError::new(MatroskaFailure::CannotOpen, text),
        _ => MatroskaError::new(MatroskaFailure::Failed, text),
    }
}

fn take_done_call(kind: OpKind, err: Result<(), MatroskaError>) -> Option<PendingCall> {
    let Err(err) = err else {
        return None;
    };
    match kind {
        OpKind::SubtitleTracks { done } => done.map(|cb| PendingCall::Tracks(cb, Err(err))),
        OpKind::Subtitles { done, .. } => done.map(|cb| PendingCall::Subtitles(cb, Err(err))),
        OpKind::Attachments { done, .. } => done.map(|cb| PendingCall::Attachments(cb, Err(err))),
    }
}

fn take_done_call_mut(kind: &mut OpKind, err: Result<(), MatroskaError>) -> Option<PendingCall> {
    let Err(err) = err else {
        return None;
    };
    match kind {
        OpKind::SubtitleTracks { done } => done.take().map(|cb| PendingCall::Tracks(cb, Err(err))),
        OpKind::Subtitles { packets, done, .. } => {
            *packets = Vec::new();
            done.take().map(|cb| PendingCall::Subtitles(cb, Err(err)))
        }
        OpKind::Attachments { done, .. } => {
            done.take().map(|cb| PendingCall::Attachments(cb, Err(err)))
        }
    }
}

fn finish_terminal(kind: OpKind, outcome: Outcome, payload: &[u8]) -> Option<PendingCall> {
    match kind {
        OpKind::SubtitleTracks { done } => {
            let cb = done?;
            if outcome != Outcome::Ok {
                return Some(PendingCall::Tracks(cb, Err(error_of(outcome, payload))));
            }
            Some(PendingCall::Tracks(cb, decode_subtitle_tracks(payload)))
        }
        OpKind::Subtitles {
            packets,
            total_bytes,
            failed,
            done,
            ..
        } => {
            let cb = done?;
            if outcome != Outcome::Ok {
                return Some(PendingCall::Subtitles(cb, Err(error_of(outcome, payload))));
            }
            if let Some(err) = failed {
                return Some(PendingCall::Subtitles(cb, Err(err)));
            }
            Some(PendingCall::Subtitles(
                cb,
                decode_subtitles_into(payload, packets, total_bytes, MAX_SUBTITLE_TOTAL_BYTES),
            ))
        }
        OpKind::Attachments {
            list, failed, done, ..
        } => {
            let cb = done?;
            if outcome != Outcome::Ok {
                return Some(PendingCall::Attachments(
                    cb,
                    Err(error_of(outcome, payload)),
                ));
            }
            if let Some(err) = failed {
                return Some(PendingCall::Attachments(cb, Err(err)));
            }
            let mut reader = Reader::new(payload);
            let count = reader.i32();
            if !reader.ok() || !reader.at_end() || count != i32::try_from(list.len()).unwrap_or(-1)
            {
                return Some(PendingCall::Attachments(
                    cb,
                    Err(MatroskaError::new(
                        MatroskaFailure::Failed,
                        "malformed reply",
                    )),
                ));
            }
            Some(PendingCall::Attachments(cb, Ok(list)))
        }
    }
}

pub(crate) fn decode_subtitle_tracks(payload: &[u8]) -> Result<Vec<MatroskaTrack>, MatroskaError> {
    let mut reader = Reader::new(payload);
    let count = reader.i32();
    if !reader.ok() || count < 0 {
        return Err(MatroskaError::new(
            MatroskaFailure::Failed,
            "malformed reply",
        ));
    }
    let count = count as usize;
    let mut tracks = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let track = reader.i32();
        let name = reader.str();
        let language = reader.str();
        let codec = reader.str();
        if !reader.ok() {
            return Err(MatroskaError::new(
                MatroskaFailure::Failed,
                "malformed reply",
            ));
        }
        tracks.push(MatroskaTrack {
            track,
            name: name.to_vec(),
            language: language.to_vec(),
            codec: codec.to_vec(),
        });
    }
    if !reader.ok() || !reader.at_end() {
        return Err(MatroskaError::new(
            MatroskaFailure::Failed,
            "malformed reply",
        ));
    }
    Ok(tracks)
}

const MAX_SUBTITLE_TOTAL_BYTES: usize = 512 << 20;

fn decode_packet_records(
    reader: &mut Reader<'_>,
    packets: &mut Vec<MatroskaPacket>,
    mut total_bytes: usize,
    max_total_bytes: usize,
) -> Result<usize, MatroskaError> {
    let count = reader.i32();
    if !reader.ok() || count < 0 {
        return Err(MatroskaError::new(
            MatroskaFailure::Failed,
            "malformed reply",
        ));
    }
    let count = count as usize;
    packets.reserve(count.min(4096));
    for _ in 0..count {
        let start = reader.i64();
        let duration = reader.i64();
        let line = reader.str();
        if !reader.ok() {
            return Err(MatroskaError::new(
                MatroskaFailure::Failed,
                "malformed reply",
            ));
        }
        let Some(packet_bytes) = std::mem::size_of::<MatroskaPacket>().checked_add(line.len())
        else {
            return Err(MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "subtitle payload exceeds 512 MiB limit",
            ));
        };
        let Some(next_total) = total_bytes.checked_add(packet_bytes) else {
            return Err(MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "subtitle payload exceeds 512 MiB limit",
            ));
        };
        if next_total > max_total_bytes {
            return Err(MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "subtitle payload exceeds 512 MiB limit",
            ));
        }
        total_bytes = next_total;
        packets.push(MatroskaPacket {
            start,
            duration,
            line: line.to_vec(),
        });
    }
    if !reader.ok() || !reader.at_end() {
        return Err(MatroskaError::new(
            MatroskaFailure::Failed,
            "malformed reply",
        ));
    }
    Ok(total_bytes)
}

pub(crate) fn decode_subtitle_packets_chunk(
    payload: &[u8],
    packets: &mut Vec<MatroskaPacket>,
    total_bytes: usize,
    max_total_bytes: usize,
) -> Result<usize, MatroskaError> {
    let mut reader = Reader::new(payload);
    decode_packet_records(&mut reader, packets, total_bytes, max_total_bytes)
}

pub(crate) fn decode_subtitles_into(
    payload: &[u8],
    mut packets: Vec<MatroskaPacket>,
    total_bytes: usize,
    max_total_bytes: usize,
) -> Result<MatroskaSubtitles, MatroskaError> {
    let mut reader = Reader::new(payload);
    let codec_private = reader.str();
    if !reader.ok() {
        return Err(MatroskaError::new(
            MatroskaFailure::Failed,
            "malformed reply",
        ));
    }
    let Some(next_total) = total_bytes.checked_add(codec_private.len()) else {
        return Err(MatroskaError::new(
            MatroskaFailure::LimitExceeded,
            "subtitle payload exceeds 512 MiB limit",
        ));
    };
    if next_total > max_total_bytes {
        return Err(MatroskaError::new(
            MatroskaFailure::LimitExceeded,
            "subtitle payload exceeds 512 MiB limit",
        ));
    }
    decode_packet_records(&mut reader, &mut packets, next_total, max_total_bytes)?;
    Ok(MatroskaSubtitles {
        codec_private: codec_private.to_vec(),
        packets,
    })
}

#[cfg(test)]
pub(crate) fn decode_subtitles(payload: &[u8]) -> Result<MatroskaSubtitles, MatroskaError> {
    decode_subtitles_into(payload, Vec::new(), 0, MAX_SUBTITLE_TOTAL_BYTES)
}

pub(crate) fn decode_attachment_reply(
    payload: &[u8],
    limits: AttachmentReadLimits,
    current_count: usize,
    current_total: usize,
) -> Result<(MatroskaAttachment, usize), MatroskaError> {
    let mut reader = Reader::new(payload);
    let track = reader.i32();
    let has_filename = reader.u8() != 0;
    let filename = reader.str();
    let mimetype = reader.str();
    let data = reader.bytes();
    if !reader.ok() || !reader.at_end() {
        return Err(MatroskaError::new(
            MatroskaFailure::Failed,
            "malformed reply",
        ));
    }
    if current_count >= limits.max_attachments {
        return Err(MatroskaError::new(
            MatroskaFailure::LimitExceeded,
            "attachment count limit exceeded",
        ));
    }
    if data.len() > limits.max_attachment_bytes {
        return Err(MatroskaError::new(
            MatroskaFailure::LimitExceeded,
            "attachment size limit exceeded",
        ));
    }
    let Some(next_total) = current_total.checked_add(data.len()) else {
        return Err(MatroskaError::new(
            MatroskaFailure::LimitExceeded,
            "total attachment bytes limit exceeded",
        ));
    };
    if next_total > limits.max_total_bytes {
        return Err(MatroskaError::new(
            MatroskaFailure::LimitExceeded,
            "total attachment bytes limit exceeded",
        ));
    }
    Ok((
        MatroskaAttachment {
            track,
            uid: None,
            has_filename,
            filename: filename.to_vec(),
            mimetype: mimetype.to_vec(),
            description: None,
            data: Arc::from(data),
        },
        next_total,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_media_protocol::replies::{self, Packets, SubtitleTrack};

    #[test]
    fn decode_tracks_subtitles_and_attachments_round_trip() {
        let raw_tracks = replies::subtitle_tracks(&[
            SubtitleTrack {
                track: 0,
                name: b"Signs",
                language: b"eng",
                codec: b"ass",
            },
            SubtitleTrack {
                track: 2,
                name: b"",
                language: b"jpn",
                codec: b"srt",
            },
        ]);
        let decoded = decode_subtitle_tracks(&raw_tracks).expect("valid tracks");
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].track, 0);
        assert_eq!(decoded[0].name, b"Signs");
        assert_eq!(decoded[1].codec, b"srt");

        let mut packets = Packets::default();
        packets.push(1234, 2000, b"0,0,Default,,0,0,0,,Hello");
        let raw_subs = packets.encode(b"[Script Info]\n");
        let subs = decode_subtitles(&raw_subs).expect("valid subtitles");
        assert_eq!(subs.codec_private, b"[Script Info]\n");
        assert_eq!(subs.packets.len(), 1);
        assert_eq!(subs.packets[0].start, 1234);

        let raw_att = replies::attachment(6, Some(b"Font.ttf"), b"font/ttf", b"TTFDATA");
        let (att, total) = decode_attachment_reply(&raw_att, AttachmentReadLimits::default(), 0, 0)
            .expect("valid attachment");
        assert_eq!(att.track, 6);
        assert!(att.has_filename);
        assert_eq!(att.filename, b"Font.ttf");
        assert_eq!(total, 7);
    }

    #[test]
    fn attachment_limits_reject_count_size_and_total_before_copy() {
        let raw_att = replies::attachment(6, Some(b"Big.ttf"), b"font/ttf", &[1u8; 32]);
        let small_single = AttachmentReadLimits {
            max_attachment_bytes: 16,
            ..AttachmentReadLimits::default()
        };
        assert_eq!(
            decode_attachment_reply(&raw_att, small_single, 0, 0)
                .unwrap_err()
                .failure,
            MatroskaFailure::LimitExceeded
        );
        let small_total = AttachmentReadLimits {
            max_total_bytes: 40,
            ..AttachmentReadLimits::default()
        };
        assert_eq!(
            decode_attachment_reply(&raw_att, small_total, 0, 16)
                .unwrap_err()
                .failure,
            MatroskaFailure::LimitExceeded
        );
        let small_count = AttachmentReadLimits {
            max_attachments: 1,
            ..AttachmentReadLimits::default()
        };
        assert_eq!(
            decode_attachment_reply(&raw_att, small_count, 1, 0)
                .unwrap_err()
                .failure,
            MatroskaFailure::LimitExceeded
        );
    }

    #[test]
    fn error_mapping_and_malformed_replies() {
        assert_eq!(
            error_of(Outcome::Failed, b"cannot open").failure,
            MatroskaFailure::CannotOpen
        );
        assert_eq!(
            error_of(Outcome::Cancelled, b"").failure,
            MatroskaFailure::Cancelled
        );
        assert_eq!(
            error_of(Outcome::InvalidInput, b"not a subtitle track").failure,
            MatroskaFailure::Failed
        );
        assert_eq!(
            decode_subtitle_tracks(&[0xFF, 0xFF, 0xFF, 0xFF])
                .unwrap_err()
                .failure,
            MatroskaFailure::Failed
        );
        assert_eq!(
            decode_subtitles(&[1, 0, 0, 0]).unwrap_err().failure,
            MatroskaFailure::Failed
        );
    }

    #[test]
    fn missing_helper_program_resolves_helper_lost_cleanly() {
        let port = HelperMatroskaPort::new("/nonexistent/hikari-media-helper-missing");
        let done = std::rc::Rc::new(RefCell::new(None));
        let slot = std::rc::Rc::clone(&done);
        port.subtitle_tracks(
            "any.mkv",
            Box::new(move |res| {
                *slot.borrow_mut() = Some(res);
            }),
        );
        assert!(port.wait_until(Duration::from_secs(5), || done.borrow().is_some()));
        assert_eq!(
            done.borrow()
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap_err()
                .failure,
            MatroskaFailure::HelperLost
        );
    }

    #[test]
    fn chunked_subtitles_reassemble_in_order_and_enforce_total_limit() {
        let mut writer = replies::Packets::default();
        writer.push(100, 50, b"first");
        writer.push(200, 60, b"second");
        let chunk_one = writer.take_chunk();
        writer.push(300, 70, b"third");
        let chunk_two = writer.take_chunk();
        writer.push(400, 80, b"fourth");
        let terminal = writer.encode(b"[Script Info]");

        let mut packets = Vec::new();
        let total = decode_subtitle_packets_chunk(&chunk_one, &mut packets, 0, 1024).unwrap();
        let total = decode_subtitle_packets_chunk(&chunk_two, &mut packets, total, 1024).unwrap();
        let subs = decode_subtitles_into(&terminal, packets, total, 1024).unwrap();
        assert_eq!(subs.codec_private, b"[Script Info]");
        assert_eq!(
            subs.packets,
            vec![
                MatroskaPacket {
                    start: 100,
                    duration: 50,
                    line: b"first".to_vec(),
                },
                MatroskaPacket {
                    start: 200,
                    duration: 60,
                    line: b"second".to_vec(),
                },
                MatroskaPacket {
                    start: 300,
                    duration: 70,
                    line: b"third".to_vec(),
                },
                MatroskaPacket {
                    start: 400,
                    duration: 80,
                    line: b"fourth".to_vec(),
                },
            ]
        );

        let mut capped = Vec::new();
        let err = decode_subtitle_packets_chunk(&chunk_one, &mut capped, 0, 8).unwrap_err();
        assert_eq!(err.failure, MatroskaFailure::LimitExceeded);

        let mut empty_writer = replies::Packets::default();
        for i in 0..8 {
            empty_writer.push(i, 0, b"");
        }
        let empty_chunk = empty_writer.take_chunk();
        let empty_limit = std::mem::size_of::<MatroskaPacket>() * 4;
        let err = decode_subtitle_packets_chunk(&empty_chunk, &mut Vec::new(), 0, empty_limit)
            .unwrap_err();
        assert_eq!(err.failure, MatroskaFailure::LimitExceeded);

        let err = decode_subtitles_into(&terminal, Vec::new(), 0, 10).unwrap_err();
        assert_eq!(err.failure, MatroskaFailure::LimitExceeded);

        let err =
            decode_subtitle_packets_chunk(&[0xFF, 0xFF, 0xFF, 0xFF], &mut Vec::new(), 0, 1024)
                .unwrap_err();
        assert_eq!(err.failure, MatroskaFailure::Failed);
    }
}
