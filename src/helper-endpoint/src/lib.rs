#![forbid(unsafe_code)]

//! The helper end of the HKRI protocol, as `helper_endpoint.cpp` runs it: Hello, then Welcome, then requests one at
//! a time. A Cancel reaches the running request through its responder.

use hikari_helper_framing::{Decoder, Header, Outcome, encode_header, kind};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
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

struct Frame {
    header: Header,
    payload: Vec<u8>,
}

#[derive(Default)]
struct State {
    frames: VecDeque<Frame>,
    closed: bool,
    cancelled: u64,
}

#[derive(Default)]
struct Inbox {
    state: Mutex<State>,
    ready: Condvar,
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self) -> Option<Frame> {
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
                    kind::CANCEL => state.cancelled = frame.header.request,
                    kind::SERVICE_REPLY => {}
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

    pub fn ended(&self) -> bool {
        self.ended
    }

    fn send(&mut self, kind: u16, payload: &[u8]) {
        if self.ended || self.write(kind, 0, payload) {
            return;
        }
        self.ended = true;
        self.write(kind::TERMINAL, Outcome::Failed as u16, OVER_FRAME_LIMIT);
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
    let inbox = Arc::new(Inbox::default());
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
        if header.kind == kind::EVENT {
            responder.finish(Outcome::Unsupported, &[]);
            continue;
        }
        let request = Request {
            run: header.run,
            request: header.request,
            payload: &frame.payload,
        };
        if catch_unwind(AssertUnwindSafe(|| {
            handler.request(&request, &mut responder)
        }))
        .is_err()
        {
            responder.finish(Outcome::Failed, PANICKED);
            return Exit::Panicked;
        }
        responder.finish(Outcome::Failed, RETURNED_WITHOUT_RESULT);
    }
    Exit::InputClosed
}
