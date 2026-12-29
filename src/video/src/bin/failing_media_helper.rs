#![forbid(unsafe_code)]

use hikari_helper_endpoint::{Handler, Request, Responder, run};
use hikari_helper_framing::Outcome;
use hikari_helper_messages::Reader;
use hikari_media_protocol::replies::{self, ProbedTrack, Stage};
use hikari_media_protocol::{Command, HELPER_NAME, PROTOCOL_VERSION};
use std::io;
use std::process::ExitCode;

struct FailingHandler;

impl Handler for FailingHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let mut r = Reader::new(request.payload);
        match Command::from_u8(r.u8()) {
            Some(Command::Index) => {}
            Some(Command::Probe) => {
                let track = ProbedTrack {
                    track: 1,
                    name: None,
                    language: None,
                    codec: b"",
                };
                return responder.finish(Outcome::Ok, &replies::probed(true, &[track]));
            }
            _ => return responder.finish(Outcome::Unsupported, b"unsupported"),
        }
        let raw_path = String::from_utf8_lossy(r.str()).into_owned();
        let file = raw_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .split('.')
            .next()
            .unwrap_or("");
        let write_index = |mut r: Reader<'_>| {
            let _audio_track = r.i32();
            let index_file = String::from_utf8_lossy(r.str()).into_owned();
            std::fs::write(index_file, b"index").expect("index file");
        };
        match file {
            "indexed" => {
                write_index(r);
                responder.finish(Outcome::Ok, &[]);
            }
            "ends" => {
                write_index(r);
                std::process::exit(3);
            }
            "waits" => {
                write_index(r);
                responder.progress(&replies::indexing(1, 2));
                loop {
                    std::thread::park();
                }
            }
            _ => responder.finish(
                Outcome::Failed,
                &replies::staged(Stage::Host, b"no such stage"),
            ),
        }
    }
}

fn main() -> ExitCode {
    let exit = run(
        HELPER_NAME,
        PROTOCOL_VERSION,
        io::stdin(),
        io::stdout(),
        &mut FailingHandler,
    );
    ExitCode::from(exit.code().unwrap_or(0) as u8)
}
