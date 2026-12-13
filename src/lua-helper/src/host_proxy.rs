use hikari_helper_endpoint::{Exit, OVER_FRAME_LIMIT, PANICKED, RETURNED_WITHOUT_RESULT};
use hikari_helper_framing::{Decoder, Header, Outcome, encode_header, kind};
use hikari_helper_messages::Writer;
use hikari_lua_protocol::{
    HostService, HostServiceReply, HostServiceRequest, HostServiceStatus, Service,
    decode_host_reply, encode_host_request_into,
};
use hikari_luajit::ClipboardBackend;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::io::{ErrorKind, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const READ_CHUNK: usize = 1 << 16;
const CLOCK_TICK_INTERVAL: Duration = Duration::from_millis(10);

pub(crate) struct ReplySlot {
    value: Mutex<Option<Result<Vec<u8>, Outcome>>>,
    ready: Condvar,
}

impl ReplySlot {
    fn new() -> Self {
        Self {
            value: Mutex::new(None),
            ready: Condvar::new(),
        }
    }

    pub(crate) fn complete(&self, res: Result<Vec<u8>, Outcome>) {
        let mut slot = self.value.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = Some(res);
        self.ready.notify_one();
    }

    fn take(&self) -> Result<Vec<u8>, Outcome> {
        let mut slot = self.value.lock().unwrap_or_else(PoisonError::into_inner);
        while slot.is_none() {
            slot = self
                .ready
                .wait(slot)
                .unwrap_or_else(PoisonError::into_inner);
        }
        slot.take().unwrap()
    }
}

pub(crate) enum HostOp {
    Progress(Vec<u8>),
    ServiceCall {
        payload: Vec<u8>,
        reply: Arc<ReplySlot>,
    },
    Finish {
        outcome: Outcome,
        payload: Vec<u8>,
    },
}

struct DirectFrame {
    header: Header,
    payload: Vec<u8>,
}

#[derive(Default)]
struct DirectInboxState {
    frames: VecDeque<DirectFrame>,
    service_replies: BTreeMap<u64, DirectFrame>,
    closed: bool,
    active_request: u64,
    cancelled_request: u64,
}

struct DirectInbox {
    state: Mutex<DirectInboxState>,
    ready: Condvar,
    cancelled: Arc<AtomicBool>,
}

impl DirectInbox {
    fn new(cancelled: Arc<AtomicBool>) -> Self {
        Self {
            state: Mutex::new(DirectInboxState::default()),
            ready: Condvar::new(),
            cancelled,
        }
    }

    fn lock(&self) -> MutexGuard<'_, DirectInboxState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self) -> Option<DirectFrame> {
        let mut state = self
            .ready
            .wait_while(self.lock(), |state| {
                state.frames.is_empty() && !state.closed
            })
            .unwrap_or_else(PoisonError::into_inner);
        state.frames.pop_front()
    }

    fn read_from(&self, mut input: impl Read) {
        let mut decoder = Decoder::new();
        let mut buffer = vec![0; READ_CHUNK];
        loop {
            let read = match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            decoder.feed(&buffer[..read]);
            let mut state = self.lock();
            let mut arrived = false;
            while let Some(frame) = decoder.take_frame() {
                arrived = true;
                match frame.header.kind {
                    kind::CANCEL => {
                        state.cancelled_request = frame.header.request;
                        if state.active_request == frame.header.request {
                            self.cancelled.store(true, Ordering::Relaxed);
                        }
                    }
                    kind::SERVICE_REPLY => {
                        let payload = decoder.payload(&frame);
                        if let Some(call_bytes) = payload.get(..8) {
                            let call =
                                u64::from_le_bytes(call_bytes.try_into().expect("8-byte call id"));
                            state.service_replies.insert(
                                call,
                                DirectFrame {
                                    header: frame.header,
                                    payload: payload.to_vec(),
                                },
                            );
                        }
                    }
                    _ => state.frames.push_back(DirectFrame {
                        header: frame.header,
                        payload: decoder.payload(&frame).to_vec(),
                    }),
                }
            }
            drop(state);
            if arrived {
                self.ready.notify_all();
            }
            if decoder.failed() {
                break;
            }
        }
        self.lock().closed = true;
        self.cancelled.store(true, Ordering::Relaxed);
        self.ready.notify_all();
    }
}

struct OutputGuard {
    writer: Box<dyn Write + Send>,
    scratch: Vec<u8>,
    ended: bool,
}

impl OutputGuard {
    fn write_frame(&mut self, header: Header, payload: &[u8]) -> bool {
        let Some(head) = encode_header(&header, payload.len()) else {
            return false;
        };
        if payload.len() <= 4096 {
            self.scratch.clear();
            self.scratch.extend_from_slice(&head);
            self.scratch.extend_from_slice(payload);
            let _ = self
                .writer
                .write_all(&self.scratch)
                .and_then(|()| self.writer.flush());
        } else {
            let _ = self
                .writer
                .write_all(&head)
                .and_then(|()| self.writer.write_all(payload))
                .and_then(|()| self.writer.flush());
        }
        true
    }

    fn write_service_frame(&mut self, header: Header, call: u64, payload: &[u8]) -> bool {
        let Some(head) = encode_header(&header, 8 + payload.len()) else {
            return false;
        };
        if payload.len() <= 4096 {
            self.scratch.clear();
            self.scratch.extend_from_slice(&head);
            self.scratch.extend_from_slice(&call.to_le_bytes());
            self.scratch.extend_from_slice(payload);
            let _ = self
                .writer
                .write_all(&self.scratch)
                .and_then(|()| self.writer.flush());
        } else {
            let _ = self
                .writer
                .write_all(&head)
                .and_then(|()| self.writer.write_all(&call.to_le_bytes()))
                .and_then(|()| self.writer.write_all(payload))
                .and_then(|()| self.writer.flush());
        }
        true
    }
}

struct DirectProxy {
    output: Arc<Mutex<OutputGuard>>,
    inbox: Arc<DirectInbox>,
    header: Header,
    started: Instant,
    clock_ms: Arc<AtomicU32>,
}

impl DirectProxy {
    fn send(&self, frame_kind: u16, payload: &[u8]) {
        self.clock_ms
            .store(self.started.elapsed().as_millis() as u32, Ordering::Relaxed);
        let mut out = self.output.lock().unwrap_or_else(PoisonError::into_inner);
        if out.ended {
            return;
        }
        if !out.write_frame(
            Header {
                kind: frame_kind,
                code: 0,
                ..self.header
            },
            payload,
        ) {
            out.ended = true;
            out.write_frame(
                Header {
                    kind: kind::TERMINAL,
                    code: Outcome::Failed as u16,
                    ..self.header
                },
                OVER_FRAME_LIMIT,
            );
        }
    }

    fn call_raw_with_prefix(&self, payload: &[u8]) -> Result<Vec<u8>, Outcome> {
        static NEXT_CALL: AtomicU64 = AtomicU64::new(1);
        let call = NEXT_CALL.fetch_add(1, Ordering::Relaxed);
        {
            let mut out = self.output.lock().unwrap_or_else(PoisonError::into_inner);
            if out.ended {
                return Err(Outcome::Failed);
            }
            if !out.write_service_frame(
                Header {
                    kind: kind::SERVICE,
                    code: 0,
                    ..self.header
                },
                call,
                payload,
            ) {
                out.ended = true;
                out.write_frame(
                    Header {
                        kind: kind::TERMINAL,
                        code: Outcome::Failed as u16,
                        ..self.header
                    },
                    OVER_FRAME_LIMIT,
                );
                return Err(Outcome::Failed);
            }
        }
        let mut state = self
            .inbox
            .ready
            .wait_while(self.inbox.lock(), |state| {
                !state.service_replies.contains_key(&call)
                    && !state.closed
                    && state.cancelled_request != self.header.request
            })
            .unwrap_or_else(PoisonError::into_inner);
        self.clock_ms
            .store(self.started.elapsed().as_millis() as u32, Ordering::Relaxed);
        let Some(reply) = state.service_replies.remove(&call) else {
            return Err(Outcome::Cancelled);
        };
        let outcome = Outcome::from_u16(reply.header.code).unwrap_or(Outcome::Failed);
        if outcome != Outcome::Ok {
            return Err(outcome);
        }
        Ok(reply.payload)
    }

    fn finish(&self, outcome: Outcome, payload: &[u8]) {
        let mut out = self.output.lock().unwrap_or_else(PoisonError::into_inner);
        if out.ended {
            return;
        }
        out.ended = true;
        if !out.write_frame(
            Header {
                kind: kind::TERMINAL,
                code: outcome as u16,
                ..self.header
            },
            payload,
        ) {
            out.write_frame(
                Header {
                    kind: kind::TERMINAL,
                    code: Outcome::Failed as u16,
                    ..self.header
                },
                OVER_FRAME_LIMIT,
            );
        }
    }
}

struct TickerState {
    active: bool,
    shutdown: bool,
    started: Instant,
}

struct ClockTicker {
    shared: Arc<(Mutex<TickerState>, Condvar, Arc<AtomicU32>)>,
    thread: Option<JoinHandle<()>>,
}

impl ClockTicker {
    fn new() -> Self {
        let clock_ms = Arc::new(AtomicU32::new(0));
        let shared = Arc::new((
            Mutex::new(TickerState {
                active: false,
                shutdown: false,
                started: Instant::now(),
            }),
            Condvar::new(),
            clock_ms,
        ));
        let bg = Arc::clone(&shared);
        let thread = thread::spawn(move || {
            let (lock, cv, clock) = &*bg;
            let mut st = lock.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                while !st.active && !st.shutdown {
                    st = cv.wait(st).unwrap_or_else(PoisonError::into_inner);
                }
                if st.shutdown {
                    break;
                }
                let started = st.started;
                let (next, _) = cv
                    .wait_timeout(st, CLOCK_TICK_INTERVAL)
                    .unwrap_or_else(PoisonError::into_inner);
                st = next;
                if st.active {
                    clock.store(started.elapsed().as_millis() as u32, Ordering::Relaxed);
                }
            }
        });
        Self {
            shared,
            thread: Some(thread),
        }
    }

    fn clock(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.shared.2)
    }

    fn begin(&self, started: Instant) {
        self.shared.2.store(0, Ordering::Relaxed);
        let mut st = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        st.started = started;
        st.active = true;
        self.shared.1.notify_one();
    }

    fn end(&self) {
        let mut st = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        st.active = false;
    }
}

impl Drop for ClockTicker {
    fn drop(&mut self) {
        {
            let mut st = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            st.active = false;
            st.shutdown = true;
            self.shared.1.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

pub(crate) fn run_direct_endpoint(
    name: &[u8],
    version: u16,
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
    mut on_request: impl FnMut(&[u8], HostProxy),
) -> Exit {
    let output = Arc::new(Mutex::new(OutputGuard {
        writer: Box::new(output),
        scratch: Vec::with_capacity(512),
        ended: false,
    }));
    {
        let mut out = output.lock().unwrap_or_else(PoisonError::into_inner);
        out.write_frame(
            Header {
                kind: kind::HELLO,
                code: version,
                ..Header::default()
            },
            name,
        );
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let inbox = Arc::new(DirectInbox::new(Arc::clone(&cancelled)));
    let reader = Arc::clone(&inbox);
    thread::spawn(move || reader.read_from(input));

    let Some(welcome) = inbox
        .take()
        .filter(|frame| frame.header.kind == kind::WELCOME)
    else {
        return Exit::NotWelcomed;
    };
    let session = welcome.header.session;
    let ticker = ClockTicker::new();

    while let Some(frame) = inbox.take() {
        let header = frame.header;
        if !matches!(header.kind, kind::REQUEST | kind::EVENT) || header.session != session {
            continue;
        }
        {
            let mut st = inbox.lock();
            st.active_request = header.request;
            let is_cancelled = st.cancelled_request == header.request;
            cancelled.store(is_cancelled, Ordering::Relaxed);
        }
        {
            output.lock().unwrap_or_else(PoisonError::into_inner).ended = false;
        }
        let started = Instant::now();
        ticker.begin(started);
        let direct = Arc::new(DirectProxy {
            output: Arc::clone(&output),
            inbox: Arc::clone(&inbox),
            header: Header {
                kind: 0,
                code: 0,
                session,
                run: header.run,
                request: header.request,
            },
            started,
            clock_ms: ticker.clock(),
        });
        let proxy = HostProxy::direct(Arc::clone(&direct), Arc::clone(&cancelled));
        let result = catch_unwind(AssertUnwindSafe(|| {
            if header.kind == kind::EVENT {
                direct.finish(Outcome::Unsupported, &[]);
            } else {
                on_request(&frame.payload, proxy);
            }
        }));
        ticker.end();
        {
            let mut st = inbox.lock();
            st.active_request = 0;
            st.service_replies.clear();
        }
        if result.is_err() {
            direct.finish(Outcome::Failed, PANICKED);
            return Exit::Panicked;
        }
        direct.finish(Outcome::Failed, RETURNED_WITHOUT_RESULT);
    }
    Exit::InputClosed
}

#[derive(Clone)]
struct ChannelProxy {
    tx: Sender<HostOp>,
    reply_slot: Arc<ReplySlot>,
}

#[derive(Clone)]
enum ProxyTransport {
    Channel(ChannelProxy),
    Direct(Arc<DirectProxy>),
}

#[derive(Clone)]
pub(crate) struct HostProxy {
    transport: ProxyTransport,
    cancelled: Arc<AtomicBool>,
    clock_ms: Arc<AtomicU32>,
}

impl HostProxy {
    pub(crate) fn new(
        tx: Sender<HostOp>,
        cancelled: Arc<AtomicBool>,
        clock_ms: Arc<AtomicU32>,
    ) -> Self {
        Self {
            transport: ProxyTransport::Channel(ChannelProxy {
                tx,
                reply_slot: Arc::new(ReplySlot::new()),
            }),
            cancelled,
            clock_ms,
        }
    }

    fn direct(direct: Arc<DirectProxy>, cancelled: Arc<AtomicBool>) -> Self {
        let clock_ms = Arc::clone(&direct.clock_ms);
        Self {
            transport: ProxyTransport::Direct(direct),
            cancelled,
            clock_ms,
        }
    }

    pub(crate) fn progress(&self, payload: Vec<u8>) {
        match &self.transport {
            ProxyTransport::Channel(ch) => {
                let _ = ch.tx.send(HostOp::Progress(payload));
            }
            ProxyTransport::Direct(d) => d.send(kind::PROGRESS, &payload),
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub(crate) fn cancelled_ptr(&self) -> *mut c_void {
        self.cancelled.as_ptr().cast::<c_void>()
    }

    pub(crate) fn clock_ptr(&self) -> *mut c_void {
        self.clock_ms.as_ptr().cast::<c_void>()
    }

    pub(crate) fn call_raw(&self, payload: Vec<u8>) -> Result<Vec<u8>, Outcome> {
        match &self.transport {
            ProxyTransport::Channel(ch) => {
                ch.tx
                    .send(HostOp::ServiceCall {
                        payload,
                        reply: Arc::clone(&ch.reply_slot),
                    })
                    .map_err(|_| Outcome::Cancelled)?;
                ch.reply_slot.take()
            }
            ProxyTransport::Direct(d) => {
                let raw = d.call_raw_with_prefix(&payload)?;
                Ok(raw.get(8..).unwrap_or_default().to_vec())
            }
        }
    }

    pub(crate) fn ask_host_text_extents(
        &self,
        style: &[String],
        text: &str,
    ) -> Result<Option<hikari_seams::TextExtents>, Outcome> {
        let mut w = Writer::new();
        w.i32(Service::Host as i32)
            .i32(HostService::TextExtents as i32)
            .i32(0)
            .i32(1)
            .str(text.as_bytes())
            .i32(style.len() as i32);
        for field in style {
            w.str(field.as_bytes());
        }
        let raw_buf;
        let body: &[u8] = match &self.transport {
            ProxyTransport::Channel(_) => {
                raw_buf = self.call_raw(w.into_vec())?;
                &raw_buf
            }
            ProxyTransport::Direct(d) => {
                raw_buf = d.call_raw_with_prefix(w.as_slice())?;
                raw_buf.get(8..).unwrap_or_default()
            }
        };
        let Some(reply) = decode_host_reply(body) else {
            return Err(Outcome::InvalidInput);
        };
        if reply.status == HostServiceStatus::Unavailable || reply.numbers.len() != 4 {
            return Ok(None);
        }
        Ok(Some(hikari_seams::TextExtents {
            width: reply.numbers[0],
            height: reply.numbers[1],
            descent: reply.numbers[2],
            ext_lead: reply.numbers[3],
        }))
    }

    pub(crate) fn ask_host(
        &self,
        request: HostServiceRequest,
    ) -> Result<Option<HostServiceReply>, Outcome> {
        let mut w = Writer::new();
        w.i32(Service::Host as i32);
        encode_host_request_into(&mut w, &request);
        let raw_buf;
        let body: &[u8] = match &self.transport {
            ProxyTransport::Channel(_) => {
                raw_buf = self.call_raw(w.into_vec())?;
                &raw_buf
            }
            ProxyTransport::Direct(d) => {
                raw_buf = d.call_raw_with_prefix(w.as_slice())?;
                raw_buf.get(8..).unwrap_or_default()
            }
        };
        let Some(reply) = decode_host_reply(body) else {
            return Err(Outcome::InvalidInput);
        };
        if reply.status == HostServiceStatus::Unavailable {
            return Ok(None);
        }
        Ok(Some(reply))
    }

    pub(crate) fn finish(&self, outcome: Outcome, payload: Vec<u8>) {
        match &self.transport {
            ProxyTransport::Channel(ch) => {
                let _ = ch.tx.send(HostOp::Finish { outcome, payload });
            }
            ProxyTransport::Direct(d) => d.finish(outcome, &payload),
        }
    }
}

pub(crate) struct ProxyClipboard {
    proxy: HostProxy,
}

impl ProxyClipboard {
    pub(crate) fn new(proxy: HostProxy) -> Self {
        Self { proxy }
    }
}

impl ClipboardBackend for ProxyClipboard {
    fn get(&self) -> Option<String> {
        let reply = self
            .proxy
            .ask_host(HostServiceRequest {
                service: HostService::ClipboardGet,
                ..HostServiceRequest::default()
            })
            .ok()??;
        if reply.status != HostServiceStatus::Ok {
            return None;
        }
        reply.strings.into_iter().next().filter(|s| !s.is_empty())
    }

    fn set(&self, text: &str) -> bool {
        let Ok(Some(reply)) = self.proxy.ask_host(HostServiceRequest {
            service: HostService::ClipboardSet,
            strings: vec![text.to_owned()],
            ..HostServiceRequest::default()
        }) else {
            return false;
        };
        reply.status == HostServiceStatus::Ok && reply.integers.first().copied().unwrap_or(0) != 0
    }
}
