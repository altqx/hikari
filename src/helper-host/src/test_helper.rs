#![forbid(unsafe_code)]

use hikari_helper_endpoint::{Handler, Request, Responder, run};
use hikari_helper_framing::Outcome;
use std::env;
use std::io;
use std::process;
use std::thread;
use std::time::Duration;

struct TestHandler {
    events: bool,
}

impl Handler for TestHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let command = String::from_utf8_lossy(request.payload);
        if let Some(rest) = command.strip_prefix("echo:") {
            responder.reply(rest.as_bytes());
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

    let mut handler = TestHandler { events };
    let exit = run(
        b"test-helper",
        version,
        io::stdin(),
        io::stdout(),
        &mut handler,
    );
    process::exit(exit.code().unwrap_or(1));
}
