#![forbid(unsafe_code)]

//! The helper end of the HKRI protocol, as `helper_endpoint.cpp` runs it: Hello, then Welcome, then requests one at
//! a time. A Cancel reaches the running request through its responder.

use hikari_helper_framing::{Decoder, Header, Outcome, encode_header, kind};
use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

/// The Failed text for a request whose handler returned without ending it.
pub const RETURNED_WITHOUT_RESULT: &[u8] = b"handler returned without a result";
/// The Failed text for a request that tried to send a payload over the frame limit.
pub const OVER_FRAME_LIMIT: &[u8] = b"the payload is over the 64 MiB frame limit";
/// The Failed text for a request whose handler panicked.
pub const PANICKED: &[u8] = b"the request panicked";

const READ_CHUNK: usize = 1 << 16;

/// A request as the handler sees it.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub run: u64,
    pub request: u64,
    pub payload: &'a [u8],
}

pub trait Handler {
    /// Answers one request through `responder`. Ending without `finish` ends the request Failed.
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>);

    /// Answers one Event frame through `responder`. Default ends Unsupported.
    fn event(&mut self, _event: &Request<'_>, responder: &mut Responder<'_>) {
        responder.finish(Outcome::Unsupported, &[]);
    }
}

/// Why `run` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// The input closed or turned malformed after the Welcome.
    InputClosed,
    /// The host refused the helper, or left before welcoming it.
    NotWelcomed,
    /// A handler panicked. Its request ended Failed; the helper's state may be half-updated, so it must stop.
    Panicked,
}

impl Exit {
    /// The helper's exit code, as the C++ endpoint returns it. A panic has none: the caller aborts.
    pub fn code(self) -> Option<i32> {
        match self {
            Exit::InputClosed => Some(0),
            Exit::NotWelcomed => Some(3),
            Exit::Panicked => None,
        }
    }
}

pub struct Frame {
    pub header: Header,
    pub payload: Vec<u8>,
}

#[derive(Default)]
struct State {
    frames: VecDeque<Frame>,
    service_replies: BTreeMap<u64, Frame>,
    closed: bool,
    active: u64,
    cancelled: u64,
}

pub struct Inbox {
    state: Mutex<State>,
    ready: Condvar,
    cancel_flag: Option<Arc<AtomicBool>>,
}

impl Inbox {
    pub fn new(cancel_flag: Option<Arc<AtomicBool>>) -> Self {
        Self {
            state: Mutex::default(),
            ready: Condvar::new(),
            cancel_flag,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_cancel_flag(&self, cancelled: bool) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(cancelled, Ordering::Release);
        }
    }

    pub fn begin(&self, request: u64) {
        let mut state = self.lock();
        state.active = request;
        self.set_cancel_flag(state.cancelled == request || state.closed);
    }

    pub fn end(&self) {
        let mut state = self.lock();
        state.active = 0;
        state.service_replies.clear();
    }

    pub fn wait_reply(&self, request: u64, call: u64) -> Result<Vec<u8>, Outcome> {
        let mut state = self
            .ready
            .wait_while(self.lock(), |state| {
                !state.service_replies.contains_key(&call)
                    && !state.closed
                    && state.cancelled != request
            })
            .unwrap_or_else(PoisonError::into_inner);
        let Some(reply) = state.service_replies.remove(&call) else {
            return Err(Outcome::Cancelled);
        };
        match Outcome::from_u16(reply.header.code).unwrap_or(Outcome::Failed) {
            Outcome::Ok => Ok(reply.payload),
            outcome => Err(outcome),
        }
    }

    pub fn take(&self) -> Option<Frame> {
        let mut state = self
            .ready
            .wait_while(self.lock(), |state| {
                state.frames.is_empty() && !state.closed
            })
            .unwrap_or_else(PoisonError::into_inner);
        state.frames.pop_front()
    }

    pub fn read_from(&self, mut input: impl Read) {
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
                        state.cancelled = frame.header.request;
                        if state.active == frame.header.request {
                            self.set_cancel_flag(true);
                        }
                    }
                    kind::SERVICE_REPLY => {
                        let payload = decoder.payload(&frame);
                        if let Some(call_bytes) = payload.get(..8) {
                            let call =
                                u64::from_le_bytes(call_bytes.try_into().expect("8-byte call id"));
                            state.service_replies.insert(
                                call,
                                Frame {
                                    header: frame.header,
                                    payload: payload.to_vec(),
                                },
                            );
                        }
                    }
                    _ => state.frames.push_back(Frame {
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
        self.set_cancel_flag(true);
        self.ready.notify_all();
    }
}

/// Sends one request's frames. After the request ends, every call is ignored.
pub struct Responder<'a> {
    output: &'a mut dyn Write,
    inbox: &'a Inbox,
    header: Header,
    ended: bool,
}

impl Responder<'_> {
    pub fn progress(&mut self, payload: &[u8]) {
        self.send(kind::PROGRESS, payload);
    }

    pub fn reply(&mut self, payload: &[u8]) {
        self.send(kind::REPLY, payload);
    }

    /// Ends the request with a Terminal frame.
    pub fn finish(&mut self, outcome: Outcome, payload: &[u8]) {
        if self.ended {
            return;
        }
        self.ended = true;
        if !self.write(kind::TERMINAL, outcome as u16, payload) {
            self.write(kind::TERMINAL, Outcome::Failed as u16, OVER_FRAME_LIMIT);
        }
    }

    /// Whether the host has cancelled this request.
    pub fn cancelled(&self) -> bool {
        self.inbox.lock().cancelled == self.header.request
    }

    /// Calls a host service for the running request and waits for its ServiceReply, cancel, or close.
    pub fn call(&mut self, payload: &[u8]) -> Result<Vec<u8>, Outcome> {
        if self.ended {
            return Err(Outcome::Failed);
        }
        static NEXT_CALL: AtomicU64 = AtomicU64::new(1);
        let call = NEXT_CALL.fetch_add(1, Ordering::Relaxed);
        let mut body = Vec::with_capacity(8 + payload.len());
        body.extend_from_slice(&call.to_le_bytes());
        body.extend_from_slice(payload);
        if !self.send_checked(kind::SERVICE, 0, &body) {
            return Err(Outcome::Failed);
        }
        let reply = self.inbox.wait_reply(self.header.request, call)?;
        Ok(reply.get(8..).unwrap_or_default().to_vec())
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    fn send(&mut self, kind: u16, payload: &[u8]) {
        let _ = self.send_checked(kind, 0, payload);
    }

    fn send_checked(&mut self, kind: u16, code: u16, payload: &[u8]) -> bool {
        if self.ended {
            return false;
        }
        if self.write(kind, code, payload) {
            return true;
        }
        self.ended = true;
        self.write(kind::TERMINAL, Outcome::Failed as u16, OVER_FRAME_LIMIT);
        false
    }

    fn write(&mut self, kind: u16, code: u16, payload: &[u8]) -> bool {
        write_frame(
            self.output,
            Header {
                kind,
                code,
                ..self.header
            },
            payload,
        )
    }
}

/// Writes one frame and flushes it. False when the payload is over the frame limit; a failed write is ignored, as
/// the host has gone and the input will close.
fn write_frame(output: &mut dyn Write, header: Header, payload: &[u8]) -> bool {
    let Some(head) = encode_header(&header, payload.len()) else {
        return false;
    };
    let _ = output
        .write_all(&head)
        .and_then(|()| output.write_all(payload))
        .and_then(|()| output.flush());
    true
}

/// Says Hello with `name` and `version`, waits for the Welcome, then hands each Request of that session to `handler`,
/// one at a time, until `input` closes. An Event ends Unsupported.
///
/// `input` is read on a thread of its own, which is left running when this returns: the helper exits right after.
pub fn run<H: Handler + ?Sized>(
    name: &[u8],
    version: u16,
    input: impl Read + Send + 'static,
    mut output: impl Write,
    handler: &mut H,
) -> Exit {
    let hello = Header {
        kind: kind::HELLO,
        code: version,
        ..Header::default()
    };
    write_frame(&mut output, hello, name);
    let inbox = Arc::new(Inbox::new(None));
    let reader = Arc::clone(&inbox);
    thread::spawn(move || reader.read_from(input));

    let Some(welcome) = inbox
        .take()
        .filter(|frame| frame.header.kind == kind::WELCOME)
    else {
        return Exit::NotWelcomed;
    };
    let session = welcome.header.session;
    while let Some(frame) = inbox.take() {
        let header = frame.header;
        if !matches!(header.kind, kind::REQUEST | kind::EVENT) || header.session != session {
            continue;
        }
        let mut responder = Responder {
            output: &mut output,
            inbox: &inbox,
            header: Header {
                kind: 0,
                code: 0,
                session,
                run: header.run,
                request: header.request,
            },
            ended: false,
        };
        let request = Request {
            run: header.run,
            request: header.request,
            payload: &frame.payload,
        };
        let result = catch_unwind(AssertUnwindSafe(|| {
            if header.kind == kind::EVENT {
                handler.event(&request, &mut responder);
            } else {
                handler.request(&request, &mut responder);
            }
        }));
        inbox.end();
        if result.is_err() {
            responder.finish(Outcome::Failed, PANICKED);
            return Exit::Panicked;
        }
        responder.finish(Outcome::Failed, RETURNED_WITHOUT_RESULT);
    }
    Exit::InputClosed
}
