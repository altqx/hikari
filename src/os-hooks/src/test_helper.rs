#![forbid(unsafe_code)]

use hikari_helper_endpoint::{Handler, Request, Responder, run};
use hikari_helper_framing::Outcome;
use std::io::{self, Write};
use std::process;

struct NoisyHandler;

impl Handler for NoisyHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let command = String::from_utf8_lossy(request.payload);
        if let Some(rest) = command.strip_prefix("echo:") {
            responder.reply(rest.as_bytes());
            responder.finish(Outcome::Ok, &[]);
        } else if command == "noisy" {
            println!("HKRI junk on stdout");
            let _ = io::stdout().flush();
            eprintln!("junk on stderr");
            let _ = io::stderr().flush();
            responder.finish(Outcome::Ok, &[]);
        } else {
            responder.finish(Outcome::Unsupported, &[]);
        }
    }
}

fn main() {
    let protocol =
        hikari_os_hooks::protect_protocol_channel().expect("protect HKRI protocol channel");
    let mut handler = NoisyHandler;
    let exit = run(
        b"os-hooks-test-helper",
        1,
        io::stdin(),
        protocol,
        &mut handler,
    );
    process::exit(exit.code().unwrap_or(1));
}
