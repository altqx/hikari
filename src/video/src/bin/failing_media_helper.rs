#![forbid(unsafe_code)]

use hikari_helper_endpoint::{Handler, Request, Responder, run};
use hikari_helper_framing::{MAX_PAYLOAD, Outcome};
use hikari_helper_messages::Reader;
use hikari_media_protocol::replies::{self, FrameDone, Opened, PixelFormat, ProbedTrack, Stage};
use hikari_media_protocol::{Command, EOF, HELPER_NAME, NOT_OPEN, PROTOCOL_VERSION};
use std::env;
use std::io;
use std::process::ExitCode;

struct FailingHandler;

impl Handler for FailingHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let mut r = Reader::new(request.payload);
        match Command::from_u8(r.u8()) {
            Some(Command::Open | Command::Index) => {}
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
        let (outcome, stage, text): (Outcome, Stage, &[u8]) = match file {
            "indexed" => {
                write_index(r);
                return responder.finish(Outcome::Ok, &[]);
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
            "indexer" => (Outcome::InvalidInput, Stage::Indexer, b"fake indexer error"),
            "indexing" => (Outcome::Failed, Stage::Indexing, b"fake indexing error"),
            "source" => (Outcome::Failed, Stage::Source, b"fake source error"),
            "convert" => (Outcome::Failed, Stage::Convert, b"fake convert error"),
            _ => (Outcome::Failed, Stage::Host, b"no such stage"),
        };
        responder.finish(outcome, &replies::staged(stage, text));
    }
}

struct MockHandler {
    open: bool,
    frames: i32,
    width: i32,
    height: i32,
    matrix: (i32, i32),
    batch_decoders: i32,
}

impl Handler for MockHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let mut r = Reader::new(request.payload);
        let Some(cmd) = Command::from_u8(r.u8()) else {
            responder.finish(Outcome::Unsupported, b"unknown");
            return;
        };
        match cmd {
            Command::Open => {
                let raw_path = String::from_utf8_lossy(r.str()).into_owned();
                responder.progress(&replies::indexing(50, 100));
                responder.progress(&replies::indexing(100, 100));
                if raw_path.ends_with("huge.mkv") {
                    self.width = 4096;
                    self.height = 4200;
                    self.frames = 2;
                } else {
                    self.width = 32;
                    self.height = 32;
                    self.frames = 8;
                }
                self.open = true;
                self.matrix = (1, 1);
                let opened = Opened {
                    track: 0,
                    fps_num: 24_000,
                    fps_den: 1001,
                    time_base_num: 1,
                    time_base_den: 1000,
                    pts: (0..i64::from(self.frames)).map(|i| i * 42).collect(),
                    first_audio_track: -1,
                    audio_tracks: Vec::new(),
                    keyframes: vec![0],
                    new_index: true,
                    handed_off: false,
                    width: self.width,
                    height: self.height,
                    sar_num: 1,
                    sar_den: 1,
                    color_space: self.matrix.0,
                    color_range: self.matrix.1,
                    primaries: 1,
                    transfer: 1,
                    pixel_format: PixelFormat {
                        name: b"yuv420p".to_vec(),
                        rgb: false,
                        components: 3,
                        chroma_shift_x: 1,
                        chroma_shift_y: 1,
                        bit_depth: 8,
                    },
                };
                responder.finish(Outcome::Ok, &opened.encode());
            }
            Command::Frame => {
                let index = r.i32();
                if !self.open {
                    responder.finish(Outcome::InvalidInput, NOT_OPEN);
                    return;
                }
                if index < 0 || index >= self.frames {
                    responder.finish(Outcome::InvalidInput, EOF);
                    return;
                }
                let row = self.width as usize * 4;
                let total = row * self.height as usize;
                let fill = (index as u8).wrapping_add(self.matrix.0 as u8);
                let mut sent = 0usize;
                while sent < total {
                    let chunk_len = (total - sent).min(MAX_PAYLOAD);
                    responder.reply(&vec![fill; chunk_len]);
                    sent += chunk_len;
                }
                let done = FrameDone {
                    width: self.width,
                    height: self.height,
                    stride: self.width * 4,
                    pts: i64::from(index) * 42,
                };
                responder.finish(Outcome::Ok, &done.encode());
            }
            Command::InputMatrix => {
                if !self.open {
                    responder.finish(Outcome::InvalidInput, NOT_OPEN);
                    return;
                }
                let cs = r.i32();
                let cr = r.i32();
                self.matrix = (cs, cr);
                responder.finish(Outcome::Ok, &[]);
            }
            Command::FrameBatch => {
                if !self.open {
                    responder.finish(Outcome::InvalidInput, NOT_OPEN);
                    return;
                }
                let from = r.i32();
                let to = r.i32();
                let stride = r.i32();
                let max_edge = r.i32();
                let luma = r.u8() != 0;
                if from < 0 || to < from || to >= self.frames || stride < 1 || max_edge < 1 {
                    responder.finish(Outcome::InvalidInput, EOF);
                    return;
                }
                self.batch_decoders = 1;
                let side = max_edge.min(self.width);
                let channels = if luma { 1usize } else { 4usize };
                let mut count = 0i32;
                let mut idx = from;
                while idx <= to {
                    let bytes = vec![idx as u8; side as usize * side as usize * channels];
                    responder.reply(&replies::batch_frame(idx, side, side, &bytes));
                    count += 1;
                    idx += stride;
                }
                responder.finish(Outcome::Ok, &replies::count(count));
            }
            Command::FrameBatchDecoders => {
                if !self.open {
                    responder.finish(Outcome::InvalidInput, NOT_OPEN);
                    return;
                }
                responder.finish(Outcome::Ok, &replies::decoders(self.batch_decoders));
            }
            Command::Close => {
                self.open = false;
                self.batch_decoders = 0;
                responder.finish(Outcome::Ok, &[]);
            }
            _ => {
                responder.finish(Outcome::Unsupported, b"unsupported");
            }
        }
    }
}

fn main() -> ExitCode {
    let mock = env::args().any(|a| a == "--mock");
    let exit = if mock {
        let mut handler = MockHandler {
            open: false,
            frames: 0,
            width: 0,
            height: 0,
            matrix: (1, 1),
            batch_decoders: 0,
        };
        run(
            HELPER_NAME,
            PROTOCOL_VERSION,
            io::stdin(),
            io::stdout(),
            &mut handler,
        )
    } else {
        let mut handler = FailingHandler;
        run(
            HELPER_NAME,
            PROTOCOL_VERSION,
            io::stdin(),
            io::stdout(),
            &mut handler,
        )
    };
    ExitCode::from(exit.code().unwrap_or(0) as u8)
}
