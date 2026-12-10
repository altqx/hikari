//! What any helper endpoint does, checked on the media helper named by `HIKARI_MEDIA_HELPER`: Hello, Welcome or
//! Refuse, one request at a time, Cancel, the frame limit, Events, stale sessions and the end of stdin. CTest runs it
//! on the C++ helper and on the Rust one.
//!
//! Needs `HIKARI_MEDIA_HELPER` and `HIKARI_MEDIA_FIXTURES`; without them the test passes unless
//! `HIKARI_REQUIRE_MEDIA_GOLDENS=1`.

mod media_fixtures;

use hikari_helper_framing::{Decoder, Header, MAX_PAYLOAD, Outcome, encode, kind};
use hikari_media_protocol::reply::{self, Answer, Value, layout};
use hikari_media_protocol::{Command, HELPER_NAME, PROTOCOL_VERSION, Request};
use std::env;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command as Process, Stdio};
use std::time::{Duration, Instant};

const SESSION: u64 = 5;
const OVER_FRAME_LIMIT: &[u8] = b"the payload is over the 64 MiB frame limit";

#[derive(Debug)]
struct Sent {
    kind: u16,
    code: u16,
    session: u64,
    request: u64,
    payload: Vec<u8>,
}

struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    decoder: Decoder,
}

impl Helper {
    fn start(program: &PathBuf) -> Helper {
        let mut child = Process::new(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the helper starts");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        Helper {
            child,
            stdin,
            stdout,
            decoder: Decoder::new(),
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        self.stdin.as_mut().unwrap().write_all(bytes).unwrap();
        self.stdin.as_mut().unwrap().flush().unwrap();
    }

    fn next(&mut self) -> Option<Sent> {
        loop {
            if let Some(frame) = self.decoder.take_frame() {
                let h = frame.header;
                return Some(Sent {
                    kind: h.kind,
                    code: h.code,
                    session: h.session,
                    request: h.request,
                    payload: self.decoder.payload(&frame).to_vec(),
                });
            }
            assert!(!self.decoder.failed(), "the helper's stream is malformed");
            let mut buffer = vec![0; 1 << 16];
            let read = self.stdout.read(&mut buffer).unwrap();
            if read == 0 {
                return None;
            }
            self.decoder.feed(&buffer[..read]);
        }
    }

    /// Every frame up to and including request's terminal; frames of other requests fail the test.
    fn answer(&mut self, request: u64) -> Vec<Sent> {
        let mut frames = Vec::new();
        loop {
            let frame = self.next().expect("the helper answers");
            assert_eq!(
                (frame.session, frame.request),
                (SESSION, request),
                "{frame:?}"
            );
            let terminal = frame.kind == kind::TERMINAL;
            frames.push(frame);
            if terminal {
                return frames;
            }
        }
    }

    fn close(mut self) -> (Vec<Sent>, Option<i32>) {
        self.stdin = None;
        let mut rest = Vec::new();
        while let Some(frame) = self.next() {
            rest.push(frame);
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "the helper didn't exit");
            std::thread::sleep(Duration::from_millis(10));
        };
        (rest, status.code())
    }
}

fn frame(kind: u16, session: u64, request: u64, payload: &[u8]) -> Vec<u8> {
    encode(
        &Header {
            kind,
            code: 0,
            session,
            run: request,
            request,
        },
        payload,
    )
    .unwrap()
}

fn request(id: u64, request: &Request<'_>) -> Vec<u8> {
    frame(kind::REQUEST, SESSION, id, &request.encode())
}

fn welcomed(program: &PathBuf) -> Helper {
    let mut helper = Helper::start(program);
    let hello = helper.next().expect("a Hello");
    assert_eq!(
        (hello.kind, hello.code, hello.payload.as_slice()),
        (kind::HELLO, PROTOCOL_VERSION, HELPER_NAME)
    );
    helper.write(&frame(kind::WELCOME, SESSION, 0, &[]));
    helper
}

fn terminal(frames: &[Sent]) -> (Outcome, &[u8]) {
    let last = frames.last().unwrap();
    (Outcome::from_u16(last.code).unwrap(), &last.payload)
}

struct Setup {
    helper: PathBuf,
    audio: Vec<u8>,
    video: Vec<u8>,
    generated_temp: Option<PathBuf>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(dir) = &self.generated_temp {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn setup() -> Option<Setup> {
    let required = env::var("HIKARI_REQUIRE_MEDIA_GOLDENS").is_ok_and(|v| v == "1");
    let Some(helper) = env::var_os("HIKARI_MEDIA_HELPER").map(PathBuf::from) else {
        assert!(!required, "HIKARI_MEDIA_HELPER is required");
        return None;
    };
    let (fixtures, generated_temp) = match env::var_os("HIKARI_MEDIA_FIXTURES").map(PathBuf::from) {
        Some(dir) => (dir, None),
        None => {
            let ffmpeg = media_fixtures::ffmpeg_binary()
                .expect("HIKARI_MEDIA_FIXTURES is unset and `ffmpeg` was not found on PATH");
            let temp = env::temp_dir().join(format!(
                "hikari-media-conformance-fixtures-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&temp);
            let out = temp.join("fixtures");
            let scratch = temp.join("scratch");
            std::fs::create_dir_all(&out).expect("create conformance fixtures dir");
            std::fs::create_dir_all(&scratch).expect("create conformance scratch dir");
            media_fixtures::ffmpeg::generate_ffmpeg_fixture(
                &ffmpeg,
                "audio.mkv",
                &out.join("audio.mkv"),
                &scratch,
            );
            media_fixtures::ffmpeg::generate_ffmpeg_fixture(
                &ffmpeg,
                "cfr.mkv",
                &out.join("cfr.mkv"),
                &scratch,
            );
            (out, Some(temp))
        }
    };
    let fixture = |name: &str| fixtures.join(name).to_str().unwrap().as_bytes().to_vec();
    Some(Setup {
        helper,
        audio: fixture("audio.mkv"),
        video: fixture("cfr.mkv"),
        generated_temp,
    })
}

fn first_audio_track(helper: &mut Helper, id: u64, path: &[u8]) -> i32 {
    helper.write(&request(id, &Request::Probe { path }));
    let answer = helper.answer(id);
    let (_, payload) = terminal(&answer);
    let fields = reply::read(
        layout(Command::Probe, Answer::Terminal(Outcome::Ok)).unwrap(),
        payload,
    )
    .unwrap();
    let Value::Records(tracks) = &fields[1].value else {
        panic!("tracks")
    };
    let Value::I32(track) = tracks[0][0].value else {
        panic!("a track")
    };
    track
}

#[test]
fn a_helper_endpoint_behaves_as_the_protocol_says() {
    let Some(setup) = setup() else { return };

    let mut refused = Helper::start(&setup.helper);
    assert_eq!(refused.next().map(|f| f.kind), Some(kind::HELLO));
    refused.write(&frame(kind::REFUSE, 0, 0, &[]));
    assert!(
        matches!(refused.close(), (rest, Some(3)) if rest.is_empty()),
        "a refused helper exits 3"
    );

    let mut left = Helper::start(&setup.helper);
    assert_eq!(left.next().map(|f| f.kind), Some(kind::HELLO));
    assert!(
        matches!(left.close(), (rest, Some(3)) if rest.is_empty()),
        "a host that leaves first: exit 3"
    );

    let mut helper = welcomed(&setup.helper);
    let probe_audio = Request::Probe { path: &setup.audio };
    let probe_video = Request::Probe { path: &setup.video };
    let both = [request(1, &probe_audio), request(2, &probe_video)].concat();
    helper.write(&both);
    assert_eq!(
        terminal(&helper.answer(1)).0,
        Outcome::Ok,
        "one request at a time, in order"
    );
    assert_eq!(terminal(&helper.answer(2)).0, Outcome::Ok);

    helper.write(&frame(kind::EVENT, SESSION, 3, b"event"));
    assert_eq!(
        terminal(&helper.answer(3)),
        (Outcome::Unsupported, b"".as_slice())
    );

    helper.write(&frame(kind::REQUEST, SESSION + 1, 4, &probe_audio.encode()));
    helper.write(&frame(kind::CANCEL, SESSION, 99, &[]));
    helper.write(&request(5, &probe_audio));
    assert_eq!(
        terminal(&helper.answer(5)).0,
        Outcome::Ok,
        "another session's request is skipped"
    );

    let open = Request::Open {
        path: &setup.audio,
        audio_track: -1,
        index_file: b"",
        handoff_file: b"",
        decode_threads: 1,
        batch_threads: 1,
    };
    helper.write(&[request(6, &open), frame(kind::CANCEL, SESSION, 6, &[])].concat());
    let cancelled = helper.answer(6);
    assert_eq!(
        terminal(&cancelled).0,
        Outcome::Cancelled,
        "a Cancel read with its request reaches it"
    );
    assert_eq!(terminal(&cancelled).1[0], 1, "at the indexing stage");

    let track = first_audio_track(&mut helper, 7, &setup.audio);
    helper.write(&request(
        8,
        &Request::OpenDisplayAudio {
            path: &setup.audio,
            track,
            index_file: b"",
        },
    ));
    let opened = helper.answer(8);
    assert_eq!(terminal(&opened).0, Outcome::Ok);
    let fields = reply::read(
        layout(Command::OpenDisplayAudio, Answer::Terminal(Outcome::Ok)).unwrap(),
        terminal(&opened).1,
    )
    .unwrap();
    let Value::I32(channels) = fields[4].value else {
        panic!("channels")
    };
    let frames = (MAX_PAYLOAD / (2 * channels as usize)) as i64 + 1;
    helper.write(&request(
        9,
        &Request::DisplayRead {
            start: 0,
            frames,
            decode: 0,
            fresh: true,
        },
    ));
    assert_eq!(
        terminal(&helper.answer(9)),
        (Outcome::Failed, OVER_FRAME_LIMIT),
        "the frame limit fails the request"
    );
    helper.write(&request(10, &probe_video));
    assert_eq!(
        terminal(&helper.answer(10)).0,
        Outcome::Ok,
        "and the stream stays usable"
    );

    let (rest, code) = helper.close();
    assert!(rest.is_empty());
    assert_eq!(code, Some(0), "the end of stdin ends the helper");

    let mut garbled = welcomed(&setup.helper);
    garbled.write(b"XXXX this is not a frame, and it is long enough for a header");
    assert!(
        matches!(garbled.close(), (rest, Some(0)) if rest.is_empty()),
        "a malformed stream ends the input"
    );
}
