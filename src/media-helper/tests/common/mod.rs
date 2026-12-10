pub mod fake;

use hikari_helper_framing::{Decoder, Header, Outcome, encode, kind};
use hikari_media_protocol::Request;
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const SESSION: u64 = 1;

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

/// One request's frames, in order.
#[derive(Debug)]
pub struct Answer {
    pub replies: Vec<Vec<u8>>,
    pub progress: Vec<Vec<u8>>,
    pub outcome: Outcome,
    pub terminal: Vec<u8>,
}

pub struct Host {
    input: Sender<Vec<u8>>,
    output: Output,
    next: u64,
}

impl Host {
    pub fn start(fake: fake::Fake) -> Host {
        let (input, chunks) = channel();
        let output = Output::default();
        let sink = output.clone();
        thread::spawn(move || {
            hikari_media_helper::run(
                fake,
                Input {
                    chunks,
                    pending: Vec::new(),
                },
                sink,
            );
        });
        let host = Host {
            input,
            output,
            next: 0,
        };
        host.send(kind::WELCOME, 0, &[]);
        host
    }

    fn send(&self, kind: u16, request: u64, payload: &[u8]) {
        self.input.send(frame(kind, request, payload)).unwrap();
    }

    pub fn ask(&mut self, request: &Request<'_>) -> Answer {
        self.ask_raw(&request.encode())
    }

    pub fn ask_raw(&mut self, payload: &[u8]) -> Answer {
        self.next += 1;
        self.send(kind::REQUEST, self.next, payload);
        self.wait(self.next)
    }

    /// Sends the request with its Cancel in the same read, so the helper sees it cancelled from the start.
    pub fn ask_cancelled(&mut self, request: &Request<'_>) -> Answer {
        self.next += 1;
        let mut both = frame(kind::REQUEST, self.next, &request.encode());
        both.extend(frame(kind::CANCEL, self.next, &[]));
        self.input.send(both).unwrap();
        self.wait(self.next)
    }

    fn wait(&self, request: u64) -> Answer {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(answer) = self.answer_of(request) {
                return answer;
            }
            assert!(
                Instant::now() < deadline,
                "no terminal for request {request}"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn answer_of(&self, request: u64) -> Option<Answer> {
        let mut decoder = Decoder::new();
        decoder.feed(&self.output.0.lock().unwrap());
        let (mut replies, mut progress) = (Vec::new(), Vec::new());
        while let Some(frame) = decoder.take_frame() {
            if frame.header.request != request {
                continue;
            }
            let payload = decoder.payload(&frame).to_vec();
            match frame.header.kind {
                kind::REPLY => replies.push(payload),
                kind::PROGRESS => progress.push(payload),
                kind::TERMINAL => {
                    return Some(Answer {
                        replies,
                        progress,
                        outcome: Outcome::from_u16(frame.header.code).unwrap(),
                        terminal: payload,
                    });
                }
                other => panic!("unexpected frame kind {other}"),
            }
        }
        None
    }
}

fn frame(kind: u16, request: u64, payload: &[u8]) -> Vec<u8> {
    let header = Header {
        kind,
        code: 0,
        session: SESSION,
        run: request,
        request,
    };
    encode(&header, payload).unwrap()
}
