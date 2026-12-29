use hikari_helper_endpoint::{Exit, Inbox, OVER_FRAME_LIMIT, PANICKED, RETURNED_WITHOUT_RESULT};
use hikari_helper_framing::{Header, Outcome, encode_header, kind};
use hikari_helper_messages::Writer;
use hikari_lua_protocol::{
    HostService, HostServiceReply, HostServiceRequest, HostServiceStatus, Service,
    decode_host_reply, encode_host_request_into,
};
use hikari_luajit::ClipboardBackend;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const CLOCK_TICK_INTERVAL: Duration = Duration::from_millis(10);

struct OutputGuard {
    writer: Box<dyn Write + Send>,
    scratch: Vec<u8>,
    ended: bool,
}

impl OutputGuard {
    fn write_frame(&mut self, header: Header, prefix: &[u8], payload: &[u8]) -> bool {
        let Some(head) = encode_header(&header, prefix.len() + payload.len()) else {
            return false;
        };
        self.scratch.clear();
        self.scratch.extend_from_slice(&head);
        self.scratch.extend_from_slice(prefix);
        let rest: &[u8] = if payload.len() <= 4096 {
            self.scratch.extend_from_slice(payload);
            &[]
        } else {
            payload
        };
        let _ = self
            .writer
            .write_all(&self.scratch)
            .and_then(|()| self.writer.write_all(rest))
            .and_then(|()| self.writer.flush());
        true
    }

    fn write_over_limit(&mut self, header: Header) {
        self.write_frame(
            Header {
                kind: kind::TERMINAL,
                code: Outcome::Failed as u16,
                ..header
            },
            &[],
            OVER_FRAME_LIMIT,
        );
    }
}

struct DirectProxy {
    output: Arc<Mutex<OutputGuard>>,
    inbox: Arc<Inbox>,
    header: Header,
    started: Instant,
    clock_ms: Arc<AtomicU32>,
}

impl DirectProxy {
    fn send(&self, frame_kind: u16, payload: &[u8]) {
        self.clock_ms
            .store(self.started.elapsed().as_millis() as u32, Ordering::Release);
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
            &[],
            payload,
        ) {
            out.ended = true;
            out.write_over_limit(self.header);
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
            if !out.write_frame(
                Header {
                    kind: kind::SERVICE,
                    code: 0,
                    ..self.header
                },
                &call.to_le_bytes(),
                payload,
            ) {
                out.ended = true;
                out.write_over_limit(self.header);
                return Err(Outcome::Failed);
            }
        }
        let reply = self.inbox.wait_reply(self.header.request, call);
        self.clock_ms
            .store(self.started.elapsed().as_millis() as u32, Ordering::Release);
        reply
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
            &[],
            payload,
        ) {
            out.write_over_limit(self.header);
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
                    clock.store(started.elapsed().as_millis() as u32, Ordering::Release);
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
        self.shared.2.store(0, Ordering::Release);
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
            &[],
            name,
        );
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let inbox = Arc::new(Inbox::new(Some(Arc::clone(&cancelled))));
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
        inbox.begin(header.request);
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
        let proxy = HostProxy {
            direct: Arc::clone(&direct),
            cancelled: Arc::clone(&cancelled),
        };
        let result = catch_unwind(AssertUnwindSafe(|| {
            if header.kind == kind::EVENT {
                direct.finish(Outcome::Unsupported, &[]);
            } else {
                on_request(&frame.payload, proxy);
            }
        }));
        ticker.end();
        inbox.end();
        if result.is_err() {
            direct.finish(Outcome::Failed, PANICKED);
            return Exit::Panicked;
        }
        direct.finish(Outcome::Failed, RETURNED_WITHOUT_RESULT);
    }
    Exit::InputClosed
}

#[derive(Clone)]
pub(crate) struct HostProxy {
    direct: Arc<DirectProxy>,
    cancelled: Arc<AtomicBool>,
}

impl HostProxy {
    pub(crate) fn progress(&self, payload: Vec<u8>) {
        self.direct.send(kind::PROGRESS, &payload);
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub(crate) fn clock_ptr(&self) -> *mut c_void {
        self.direct.clock_ms.as_ptr().cast::<c_void>()
    }

    pub(crate) fn call_raw(&self, payload: Vec<u8>) -> Result<Vec<u8>, Outcome> {
        let raw = self.direct.call_raw_with_prefix(&payload)?;
        Ok(raw.get(8..).unwrap_or_default().to_vec())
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
        let raw = self.direct.call_raw_with_prefix(w.as_slice())?;
        let Some(reply) = decode_host_reply(raw.get(8..).unwrap_or_default()) else {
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
        let raw = self.direct.call_raw_with_prefix(w.as_slice())?;
        let Some(reply) = decode_host_reply(raw.get(8..).unwrap_or_default()) else {
            return Err(Outcome::InvalidInput);
        };
        if reply.status == HostServiceStatus::Unavailable {
            return Ok(None);
        }
        Ok(Some(reply))
    }

    pub(crate) fn finish(&self, outcome: Outcome, payload: Vec<u8>) {
        self.direct.finish(outcome, &payload);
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
