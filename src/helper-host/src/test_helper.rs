#![forbid(unsafe_code)]

use hikari_helper_endpoint::{Handler, Request, Responder, run};
use hikari_helper_framing::{Header, MAX_PAYLOAD, Outcome, encode, kind};
use std::env;
use std::io::{self, Write};
use std::process;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone)]
struct SharedOut(Arc<Mutex<io::Stdout>>);

impl Write for SharedOut {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

struct TestHandler {
    events: bool,
    out: SharedOut,
    session: u64,
}

impl Handler for TestHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let command = String::from_utf8_lossy(request.payload);
        if let Some(rest) = command.strip_prefix("echo:") {
            responder.reply(rest.as_bytes());
            responder.finish(Outcome::Ok, &[]);
        } else if command == "progress" {
            for i in 1..=3 {
                responder.progress(i.to_string().as_bytes());
            }
            responder.finish(Outcome::Ok, &[]);
        } else if command == "crash" {
            process::exit(42);
        } else if command == "crash-after-service" {
            let _ = responder.call(b"ready");
            process::exit(42);
        } else if command == "wait" {
            while !responder.cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            responder.finish(Outcome::Cancelled, &[]);
        } else if command == "duplicate" {
            responder.finish(Outcome::Ok, &[]);
            let raw = encode(
                &Header {
                    kind: kind::TERMINAL,
                    code: Outcome::Ok as u16,
                    session: self.session,
                    run: request.run,
                    request: request.request,
                },
                &[],
            )
            .expect("terminal frame");
            let mut out = self.out.clone();
            let _ = out.write_all(&raw).and_then(|()| out.flush());
        } else if let Some(rest) = command.strip_prefix("service:") {
            match responder.call(rest.as_bytes()) {
                Ok(answer) => {
                    responder.reply(&answer);
                    responder.finish(Outcome::Ok, &[]);
                }
                Err(outcome) => {
                    responder.finish(outcome, &[]);
                }
            }
        } else if command.starts_with("huge-") {
            let huge = vec![1u8; MAX_PAYLOAD + 1];
            match command.as_ref() {
                "huge-reply" => responder.reply(&huge),
                "huge-call" => {
                    let _ = responder.call(&huge);
                }
                _ => responder.finish(Outcome::Ok, &huge),
            }
            responder.finish(Outcome::Ok, &[]);
        } else if command == "noisy" {
            let _ = writeln!(io::stderr(), "prefix noise before stderr");
            let _ = writeln!(io::stderr(), "junk on stderr");
            let _ = io::stderr().flush();
            responder.finish(Outcome::Ok, &[]);
        } else {
            responder.finish(Outcome::Unsupported, &[]);
        }
    }

    fn event(&mut self, event: &Request<'_>, responder: &mut Responder<'_>) {
        if !self.events {
            responder.finish(Outcome::Unsupported, &[]);
            return;
        }
        let mut body = b"event:".to_vec();
        body.extend_from_slice(event.payload);
        responder.reply(&body);
        responder.finish(Outcome::Ok, &[]);
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut version: u16 = 1;
    let mut events = false;
    let mut silent = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--version" if i + 1 < args.len() => {
                version = args[i + 1].parse().unwrap_or(1);
                i += 2;
            }
            "--events" => {
                events = true;
                i += 1;
            }
            "--silent" => {
                silent = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if silent {
        let mut sink = Vec::new();
        let _ = io::Read::read_to_end(&mut io::stdin(), &mut sink);
        return;
    }

    let out = SharedOut(Arc::new(Mutex::new(io::stdout())));
    let handler = TestHandler {
        events,
        out: out.clone(),
        session: 0,
    };

    struct SessionCapture<H> {
        inner: H,
    }
    impl Handler for SessionCapture<TestHandler> {
        fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
            self.inner.session = responder.session();
            self.inner.request(request, responder);
        }
        fn event(&mut self, event: &Request<'_>, responder: &mut Responder<'_>) {
            self.inner.session = responder.session();
            self.inner.event(event, responder);
        }
    }

    let mut wrapped = SessionCapture { inner: handler };
    let exit = run(b"test-helper", version, io::stdin(), out, &mut wrapped);
    process::exit(exit.code().unwrap_or(1));
}
