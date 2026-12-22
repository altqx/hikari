#![forbid(unsafe_code)]

//! The media helper for cancel tests: its first progress frame holds the running read until a Cancel has arrived.

use hikari_ffms2::{Ffms2, media};
use hikari_helper_framing::{Decoder, kind};
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    opened: Condvar,
}

impl Gate {
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }

    fn wait(&self) {
        let open = self.open.lock().unwrap();
        drop(self.opened.wait_while(open, |open| !*open).unwrap());
    }
}

struct Input {
    frames: Decoder,
    cancel_arrived: bool,
    gate: Arc<Gate>,
}

impl Read for Input {
    /// The endpoint reads again only after it has handled the frames it got, so the Cancel is in force by then.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel_arrived {
            self.gate.open();
        }
        let read = io::stdin().read(buffer)?;
        if read == 0 {
            self.gate.open();
        }
        self.frames.feed(&buffer[..read]);
        while let Some(frame) = self.frames.take_frame() {
            self.cancel_arrived |= frame.header.kind == kind::CANCEL;
        }
        Ok(read)
    }
}

struct Output<W> {
    pipe: W,
    frames: Decoder,
    gate: Arc<Gate>,
}

impl<W: Write> Write for Output<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.pipe.write(bytes)?;
        self.frames.feed(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pipe.flush()?;
        while let Some(frame) = self.frames.take_frame() {
            if frame.header.kind == kind::PROGRESS {
                self.gate.wait();
            }
        }
        Ok(())
    }
}

fn main() -> ExitCode {
    media::init();
    let Some(pipe) = media::protect_protocol_stdout() else {
        return ExitCode::FAILURE;
    };
    let gate = Arc::new(Gate::default());
    let input = Input {
        frames: Decoder::new(),
        cancel_arrived: false,
        gate: Arc::clone(&gate),
    };
    let output = Output {
        pipe,
        frames: Decoder::new(),
        gate,
    };
    match hikari_media_helper::run(Ffms2, input, output).code() {
        Some(0) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
