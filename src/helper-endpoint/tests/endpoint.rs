use hikari_helper_endpoint::{
    Exit, Handler, OVER_FRAME_LIMIT, PANICKED, RETURNED_WITHOUT_RESULT, Request, Responder, run,
};
use hikari_helper_framing::{Decoder, Header, MAX_PAYLOAD, Outcome, encode, kind};
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const SESSION: u64 = 7;
const NAME: &[u8] = b"test-helper";
const VERSION: u16 = 3;

struct Input {
    chunks: Receiver<Vec<u8>>,
    pending: Vec<u8>,
}

impl Read for Input {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.pending.is_empty() {
            match self.chunks.recv() {
                Ok(chunk) => self.pending = chunk,
                Err(_) => return Ok(0),
            }
        }
        let taken = buffer.len().min(self.pending.len());
        buffer[..taken].copy_from_slice(&self.pending[..taken]);
        self.pending.drain(..taken);
        Ok(taken)
    }
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Sent {
    kind: u16,
    code: u16,
    session: u64,
    run: u64,
    request: u64,
    payload: Vec<u8>,
}

impl Output {
    fn frames(&self) -> Vec<Sent> {
        let mut decoder = Decoder::new();
        decoder.feed(&self.0.lock().unwrap());
        let mut out = Vec::new();
        while let Some(frame) = decoder.take_frame() {
            let h = frame.header;
            out.push(Sent {
                kind: h.kind,
                code: h.code,
                session: h.session,
                run: h.run,
                request: h.request,
                payload: decoder.payload(&frame).to_vec(),
            });
        }
        assert!(!decoder.failed());
        out
    }
}

struct Host {
    input: Option<Sender<Vec<u8>>>,
    output: Output,
    helper: JoinHandle<Exit>,
}

impl Host {
    fn start(handler: impl Handler + Send + 'static) -> Host {
        let (input, chunks) = channel();
        let output = Output::default();
        let sink = output.clone();
        let helper = thread::spawn(move || {
            let mut handler = handler;
            let input = Input {
                chunks,
                pending: Vec::new(),
            };
            run(NAME, VERSION, input, sink, &mut handler)
        });
        Host {
            input: Some(input),
            output,
            helper,
        }
    }

    fn send(&self, kind: u16, session: u64, request: u64, payload: &[u8]) {
        let header = Header {
            kind,
            code: 0,
            session,
            run: 100 + request,
            request,
        };
        self.send_bytes(encode(&header, payload).unwrap());
    }

    fn send_bytes(&self, bytes: Vec<u8>) {
        self.input.as_ref().unwrap().send(bytes).unwrap();
    }

    fn welcome(&self) {
        self.send(kind::WELCOME, SESSION, 0, &[]);
    }

    fn request(&self, request: u64, payload: &[u8]) {
        self.send(kind::REQUEST, SESSION, request, payload);
    }

    fn close(mut self) -> (Exit, Vec<Sent>) {
        self.input = None;
        let exit = self.helper.join().unwrap();
        (exit, self.output.frames())
    }
}

fn terminal(request: u64, outcome: Outcome, payload: &[u8]) -> Sent {
    sent(kind::TERMINAL, outcome as u16, request, payload)
}

fn sent(kind: u16, code: u16, request: u64, payload: &[u8]) -> Sent {
    Sent {
        kind,
        code,
        session: SESSION,
        run: 100 + request,
        request,
        payload: payload.to_vec(),
    }
}

fn hello() -> Sent {
    Sent {
        kind: kind::HELLO,
        code: VERSION,
        session: 0,
        run: 0,
        request: 0,
        payload: NAME.to_vec(),
    }
}

struct Script<F>(F);

impl<F: FnMut(&Request<'_>, &mut Responder<'_>)> Handler for Script<F> {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        (self.0)(request, responder)
    }
}

fn echo() -> impl Handler + Send + 'static {
    Script(|request: &Request<'_>, responder: &mut Responder<'_>| {
        responder.progress(b"half");
        responder.reply(request.payload);
        responder.finish(Outcome::Ok, b"done");
    })
}

#[test]
fn a_refused_helper_says_hello_and_stops() {
    let host = Host::start(echo());
    host.send(kind::REFUSE, 0, 0, &[]);
    host.request(1, b"ignored");
    assert_eq!(host.close(), (Exit::NotWelcomed, vec![hello()]));
}

#[test]
fn a_host_that_leaves_before_welcoming_stops_the_helper() {
    let host = Host::start(echo());
    assert_eq!(host.close(), (Exit::NotWelcomed, vec![hello()]));
}

#[test]
fn requests_are_answered_in_order_under_their_own_ids_until_the_input_closes() {
    let host = Host::start(echo());
    host.welcome();
    host.request(1, b"one");
    host.request(2, b"two");
    let (exit, frames) = host.close();
    assert_eq!(exit, Exit::InputClosed);
    assert_eq!(
        frames,
        vec![
            hello(),
            sent(kind::PROGRESS, 0, 1, b"half"),
            sent(kind::REPLY, 0, 1, b"one"),
            terminal(1, Outcome::Ok, b"done"),
            sent(kind::PROGRESS, 0, 2, b"half"),
            sent(kind::REPLY, 0, 2, b"two"),
            terminal(2, Outcome::Ok, b"done"),
        ]
    );
}

#[test]
fn frames_of_another_session_and_stray_kinds_are_skipped() {
    let host = Host::start(echo());
    host.welcome();
    host.send(kind::REQUEST, SESSION + 1, 1, b"old session");
    host.send(kind::REPLY, SESSION, 2, b"not a request");
    host.send(kind::SERVICE_REPLY, SESSION, 3, &[0; 8]);
    host.request(4, b"four");
    let (_, frames) = host.close();
    assert_eq!(
        frames.iter().filter(|f| f.kind == kind::TERMINAL).count(),
        1
    );
    assert_eq!(frames.last(), Some(&terminal(4, Outcome::Ok, b"done")));
}

#[test]
fn an_event_ends_unsupported() {
    let host = Host::start(echo());
    host.welcome();
    host.send(kind::EVENT, SESSION, 1, b"event");
    let (_, frames) = host.close();
    assert_eq!(
        frames,
        vec![hello(), terminal(1, Outcome::Unsupported, b"")]
    );
}

#[test]
fn a_handler_that_returns_without_a_result_fails_its_request() {
    let host = Host::start(Script(|_: &Request<'_>, r: &mut Responder<'_>| {
        r.reply(b"partial")
    }));
    host.welcome();
    host.request(1, b"");
    let (_, frames) = host.close();
    assert_eq!(
        frames,
        vec![
            hello(),
            sent(kind::REPLY, 0, 1, b"partial"),
            terminal(1, Outcome::Failed, RETURNED_WITHOUT_RESULT),
        ]
    );
}

#[test]
fn nothing_is_sent_after_a_request_ends() {
    let host = Host::start(Script(|_: &Request<'_>, r: &mut Responder<'_>| {
        r.finish(Outcome::InvalidInput, b"bad");
        assert!(r.ended());
        r.reply(b"late");
        r.progress(b"late");
        r.finish(Outcome::Ok, b"late");
    }));
    host.welcome();
    host.request(1, b"");
    let (_, frames) = host.close();
    assert_eq!(
        frames,
        vec![hello(), terminal(1, Outcome::InvalidInput, b"bad")]
    );
}

#[test]
fn a_payload_over_the_frame_limit_fails_the_request_and_the_stream_stays_usable() {
    let host = Host::start(Script(|request: &Request<'_>, r: &mut Responder<'_>| {
        if request.request == 1 {
            r.reply(&vec![0; MAX_PAYLOAD + 1]);
            assert!(r.ended());
            r.finish(Outcome::Ok, b"late");
        } else {
            r.finish(Outcome::Ok, &vec![1; MAX_PAYLOAD + 1]);
        }
    }));
    host.welcome();
    host.request(1, b"");
    host.request(2, b"");
    host.request(3, b"");
    let (_, frames) = host.close();
    assert_eq!(
        frames,
        vec![
            hello(),
            terminal(1, Outcome::Failed, OVER_FRAME_LIMIT),
            terminal(2, Outcome::Failed, OVER_FRAME_LIMIT),
            terminal(3, Outcome::Failed, OVER_FRAME_LIMIT),
        ]
    );
}

#[test]
fn a_cancel_reaches_only_its_own_request() {
    let (started, wait_start) = channel();
    let host = Host::start(Script(
        move |request: &Request<'_>, r: &mut Responder<'_>| {
            if request.request == 2 {
                assert!(!r.cancelled());
                return r.finish(Outcome::Ok, b"");
            }
            started.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while !r.cancelled() {
                assert!(Instant::now() < deadline, "the cancel never arrived");
                thread::sleep(Duration::from_millis(1));
            }
            r.finish(Outcome::Cancelled, b"");
        },
    ));
    host.welcome();
    host.request(1, b"");
    host.request(2, b"");
    wait_start.recv().unwrap();
    host.send(kind::CANCEL, SESSION, 99, &[]);
    host.send(kind::CANCEL, SESSION, 1, &[]);
    let (_, frames) = host.close();
    assert_eq!(
        frames,
        vec![
            hello(),
            terminal(1, Outcome::Cancelled, b""),
            terminal(2, Outcome::Ok, b"")
        ]
    );
}

#[test]
fn a_cancel_read_with_its_request_reaches_it() {
    let host = Host::start(Script(|_: &Request<'_>, r: &mut Responder<'_>| {
        let outcome = if r.cancelled() {
            Outcome::Cancelled
        } else {
            Outcome::Ok
        };
        r.finish(outcome, b"");
    }));
    host.welcome();
    let mut both = encode(
        &Header {
            kind: kind::REQUEST,
            code: 0,
            session: SESSION,
            run: 101,
            request: 1,
        },
        b"",
    )
    .unwrap();
    both.extend(
        encode(
            &Header {
                kind: kind::CANCEL,
                code: 0,
                session: SESSION,
                run: 101,
                request: 1,
            },
            b"",
        )
        .unwrap(),
    );
    host.send_bytes(both);
    let (_, frames) = host.close();
    assert_eq!(frames, vec![hello(), terminal(1, Outcome::Cancelled, b"")]);
}

#[test]
fn a_panicking_handler_fails_its_request_and_stops_the_helper() {
    let host = Host::start(Script(|_: &Request<'_>, r: &mut Responder<'_>| {
        r.reply(b"before");
        panic!("on purpose");
    }));
    host.welcome();
    host.request(1, b"");
    host.request(2, b"never run");
    let (exit, frames) = host.close();
    assert_eq!(exit, Exit::Panicked);
    assert_eq!(exit.code(), None);
    assert_eq!(
        frames,
        vec![
            hello(),
            sent(kind::REPLY, 0, 1, b"before"),
            terminal(1, Outcome::Failed, PANICKED)
        ]
    );
}

#[test]
fn a_malformed_stream_closes_the_input() {
    let host = Host::start(echo());
    host.welcome();
    host.request(1, b"one");
    host.send_bytes(b"XXXX not a frame at all, and long enough for a header".to_vec());
    host.request(2, b"after the garbage");
    let (exit, frames) = host.close();
    assert_eq!(exit, Exit::InputClosed);
    assert_eq!(frames.last(), Some(&terminal(1, Outcome::Ok, b"done")));
}

#[test]
fn exit_codes_match_the_cpp_endpoint() {
    assert_eq!(Exit::InputClosed.code(), Some(0));
    assert_eq!(Exit::NotWelcomed.code(), Some(3));
}

#[test]
fn a_handler_can_answer_event_frames() {
    struct EventEcho;
    impl Handler for EventEcho {
        fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
            responder.reply(request.payload);
            responder.finish(Outcome::Ok, b"");
        }
        fn event(&mut self, event: &Request<'_>, responder: &mut Responder<'_>) {
            let mut out = b"ev:".to_vec();
            out.extend_from_slice(event.payload);
            responder.reply(&out);
            responder.finish(Outcome::Ok, b"");
        }
    }
    let host = Host::start(EventEcho);
    host.welcome();
    host.send(kind::EVENT, SESSION, 1, b"saved");
    let (exit, frames) = host.close();
    assert_eq!(exit, Exit::InputClosed);
    assert_eq!(
        frames,
        vec![
            hello(),
            sent(kind::REPLY, 0, 1, b"ev:saved"),
            terminal(1, Outcome::Ok, b""),
        ]
    );
}

#[test]
fn a_service_call_round_trips_and_propagates_errors() {
    let host = Host::start(Script(
        |request: &Request<'_>, r: &mut Responder<'_>| match r.call(request.payload) {
            Ok(answer) => {
                r.reply(&answer);
                r.finish(Outcome::Ok, b"");
            }
            Err(outcome) => r.finish(outcome, b""),
        },
    ));
    host.welcome();
    host.request(1, b"ask");
    let deadline = Instant::now() + Duration::from_secs(5);
    let call_id = loop {
        if let Some(frame) = host
            .output
            .frames()
            .into_iter()
            .find(|f| f.kind == kind::SERVICE && f.request == 1)
        {
            assert_eq!(&frame.payload[8..], b"ask");
            break u64::from_le_bytes(frame.payload[..8].try_into().unwrap());
        }
        assert!(Instant::now() < deadline, "service frame never arrived");
        thread::sleep(Duration::from_millis(5));
    };
    let mut reply_payload = call_id.to_le_bytes().to_vec();
    reply_payload.extend_from_slice(b"ans");
    host.send_bytes(
        encode(
            &Header {
                kind: kind::SERVICE_REPLY,
                code: Outcome::Ok as u16,
                session: SESSION,
                run: 0,
                request: 1,
            },
            &reply_payload,
        )
        .unwrap(),
    );

    host.request(2, b"fail");
    let call_id_2 = loop {
        if let Some(frame) = host
            .output
            .frames()
            .into_iter()
            .find(|f| f.kind == kind::SERVICE && f.request == 2)
        {
            break u64::from_le_bytes(frame.payload[..8].try_into().unwrap());
        }
        assert!(
            Instant::now() < deadline,
            "second service frame never arrived"
        );
        thread::sleep(Duration::from_millis(5));
    };
    host.send_bytes(
        encode(
            &Header {
                kind: kind::SERVICE_REPLY,
                code: Outcome::Unsupported as u16,
                session: SESSION,
                run: 0,
                request: 2,
            },
            &call_id_2.to_le_bytes(),
        )
        .unwrap(),
    );

    let (exit, frames) = host.close();
    assert_eq!(exit, Exit::InputClosed);
    assert!(frames.contains(&sent(kind::REPLY, 0, 1, b"ans")));
    assert!(frames.contains(&terminal(1, Outcome::Ok, b"")));
    assert!(frames.contains(&terminal(2, Outcome::Unsupported, b"")));
}
