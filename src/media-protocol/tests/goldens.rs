//! Drives a media helper through every command on the test fixtures and compares each frame it sends with
//! `goldens/`. `HIKARI_RECORD_GOLDENS=1` rewrites them.
//!
//! Needs `HIKARI_MEDIA_HELPER`; `HIKARI_MEDIA_FIXTURES` and `HIKARI_WEBM_FIXTURES` are optional (when omitted,
//! fixtures are generated with the bit-exact Rust generator and `tests/fixtures/webm` is used). Without
//! `HIKARI_MEDIA_HELPER` the test passes unless `HIKARI_REQUIRE_MEDIA_GOLDENS=1`.

mod media_fixtures;

use hikari_helper_framing::{Decoder, Header};
use hikari_media_protocol::digest::{Fnv1a, fnv1a};
use hikari_media_protocol::reply::{self, Answer, Field, Outcome, Value};
use hikari_media_protocol::{Command, PROTOCOL_VERSION, Request};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command as Process, Stdio};
use std::{env, fs};

const HELLO: u16 = 1;
const WELCOME: u16 = 2;
const REQUEST: u16 = 10;
const REPLY: u16 = 11;
const PROGRESS: u16 = 12;
const TERMINAL: u16 = 14;
const SESSION: u64 = 1;

const INLINE_ITEMS: usize = 8;
const INLINE_BYTES: usize = 64;
const INLINE_TEXT: usize = 256;
const PCM_CHUNKS: usize = 8;
const BATCH_IDLE_MS: i32 = 60_000;
const FFMS_CS_BT709: i32 = 1;
const FFMS_CR_MPEG: i32 = 1;

struct Helper {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    decoder: Decoder,
    request: u64,
}

impl Helper {
    fn start(binary: &Path) -> Helper {
        let mut child = Process::new(binary)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {}: {error}", binary.display()));
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let mut helper = Helper {
            child,
            stdin,
            stdout,
            decoder: Decoder::new(),
            request: 0,
        };
        let (hello, name) = helper.next_frame();
        assert_eq!((hello.kind, hello.code), (HELLO, PROTOCOL_VERSION));
        assert_eq!(name, hikari_media_protocol::HELPER_NAME);
        helper.send(WELCOME, 0, &[]);
        helper
    }

    fn send(&mut self, kind: u16, request: u64, payload: &[u8]) {
        let header = Header {
            kind,
            code: 0,
            session: SESSION,
            run: 1,
            request,
        };
        let frame = hikari_helper_framing::encode(&header, payload)
            .expect("a request under the payload limit");
        self.stdin
            .write_all(&frame)
            .expect("the helper takes requests");
    }

    fn next_frame(&mut self) -> (Header, Vec<u8>) {
        let mut buffer = vec![0; 1 << 20];
        loop {
            if let Some(frame) = self.decoder.take_frame() {
                return (frame.header, self.decoder.payload(&frame).to_vec());
            }
            assert!(!self.decoder.failed(), "the helper sent a malformed frame");
            let read = self.stdout.read(&mut buffer).expect("the helper's output");
            assert!(read > 0, "the helper closed its output mid-request");
            self.decoder.feed(&buffer[..read]);
        }
    }

    /// Sends one request and returns every frame of its answer, the terminal last.
    fn ask(&mut self, payload: &[u8]) -> Vec<(Answer, Vec<u8>)> {
        self.request += 1;
        self.send(REQUEST, self.request, payload);
        let mut answer = Vec::new();
        loop {
            let (header, payload) = self.next_frame();
            assert_eq!((header.session, header.request), (SESSION, self.request));
            let kind = match header.kind {
                REPLY => Answer::Reply,
                PROGRESS => Answer::Progress,
                TERMINAL => {
                    Answer::Terminal(Outcome::from_u16(header.code).expect("a known outcome"))
                }
                other => panic!("unexpected frame kind {other}"),
            };
            answer.push((kind, payload));
            if matches!(kind, Answer::Terminal(_)) {
                return answer;
            }
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One fixture's session: what was asked and what came back, as golden text.
struct Session<'a> {
    helper: Helper,
    text: String,
    replace: Vec<(&'a [u8], &'static str)>,
}

impl<'a> Session<'a> {
    fn ask(&mut self, request: Request) -> Vec<(Answer, Vec<u8>)> {
        let line = self.request_text(&request);
        self.ask_raw(&request.encode(), line)
    }

    /// Sends any payload; an unknown command's answer reads as a text.
    fn ask_raw(&mut self, payload: &[u8], line: String) -> Vec<(Answer, Vec<u8>)> {
        let answer = self.helper.ask(payload);
        let command = payload.first().copied().and_then(Command::from_u8);
        let _ = writeln!(self.text, "> {line}");
        let mut progress: Option<(usize, Fnv1a, Vec<u8>)> = None;
        for (kind, payload) in &answer {
            if *kind == Answer::Progress {
                let (count, digest, last) =
                    progress.get_or_insert_with(|| (0, Fnv1a::new(), Vec::new()));
                *count += 1;
                digest.update(payload);
                last.clone_from(payload);
                continue;
            }
            if let Some((count, digest, last)) = progress.take() {
                let fields = self.frame_text(command, Answer::Progress, &last);
                let _ = writeln!(
                    self.text,
                    "< Progress x{count} {} last{fields}",
                    hex(digest.value())
                );
            }
            let fields = self.frame_text(command, *kind, payload);
            let name = match kind {
                Answer::Terminal(outcome) => format!("Terminal {outcome:?}"),
                other => format!("{other:?}"),
            };
            let _ = writeln!(self.text, "< {name}{fields}");
        }
        answer
    }

    fn request_text(&self, request: &Request) -> String {
        let command = request.command();
        let payload = request.encode();
        let fields = reply::read(reply::request_layout(command), &payload[1..])
            .expect("a request reads as its layout");
        format!("{command:?}{}", self.fields_text(&fields, 1))
    }

    fn frame_text(&self, command: Option<Command>, answer: Answer, payload: &[u8]) -> String {
        let layout = match (command, answer) {
            (Some(command), answer) => reply::layout(command, answer),
            (None, Answer::Terminal(_)) => Some(reply::TEXT),
            (None, _) => None,
        };
        match layout.and_then(|shapes| reply::read(shapes, payload)) {
            Some(fields) => self.fields_text(&fields, 1),
            None => format!(" unread={}", blob(payload)),
        }
    }

    fn fields_text(&self, fields: &[Field], depth: usize) -> String {
        let mut out = String::new();
        for field in fields {
            let _ = write!(out, " {}=", field.name);
            match &field.value {
                Value::U8(value) => out.push_str(&value.to_string()),
                Value::I32(value) => out.push_str(&value.to_string()),
                Value::I64(value) => out.push_str(&value.to_string()),
                Value::Str(bytes) if bytes.len() <= INLINE_TEXT => {
                    let _ = write!(out, "\"{}\"", self.scrub(bytes));
                }
                Value::Str(bytes) | Value::Bytes(bytes) => out.push_str(&self.bytes_text(bytes)),
                Value::I32s(items) => {
                    out.push_str(&list(items, |item| item.to_le_bytes().to_vec()))
                }
                Value::I64s(items) => {
                    out.push_str(&list(items, |item| item.to_le_bytes().to_vec()))
                }
                Value::Records(records) => {
                    let _ = write!(out, "[{}]", records.len());
                    for record in records {
                        out.push('\n');
                        out.push_str(&"    ".repeat(depth));
                        out.push_str(self.fields_text(record, depth + 1).trim_start());
                    }
                }
            }
        }
        out
    }

    fn bytes_text(&self, bytes: &[u8]) -> String {
        let printable = bytes
            .iter()
            .all(|byte| (b' '..=b'~').contains(byte) && *byte != b'"');
        if printable && bytes.len() <= INLINE_BYTES || self.replaces(bytes) {
            format!("\"{}\"", self.scrub(bytes))
        } else {
            blob(bytes)
        }
    }

    fn replaces(&self, bytes: &[u8]) -> bool {
        self.replace
            .iter()
            .any(|(from, _)| bytes.windows(from.len()).any(|window| window == *from))
    }

    fn scrub(&self, bytes: &[u8]) -> String {
        let mut text = String::from_utf8_lossy(bytes).into_owned();
        for (from, to) in &self.replace {
            text = text.replace(&*String::from_utf8_lossy(from), to);
        }
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '"' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                c if c.is_control() => out.extend(c.escape_default()),
                c => out.push(c),
            }
        }
        out
    }
}

fn hex(value: u64) -> String {
    format!("fnv1a:{value:016x}")
}

fn blob(bytes: &[u8]) -> String {
    format!("<{} {}>", bytes.len(), hex(fnv1a(bytes)))
}

fn list<T: ToString>(items: &[T], bytes: impl Fn(&T) -> Vec<u8>) -> String {
    if items.len() <= INLINE_ITEMS {
        let items: Vec<String> = items.iter().map(ToString::to_string).collect();
        return format!("[{}]", items.join(", "));
    }
    let mut digest = Fnv1a::new();
    for item in items {
        digest.update(&bytes(item));
    }
    format!("[{} items {}]", items.len(), hex(digest.value()))
}

fn field<'a>(fields: &'a [Field<'a>], name: &str) -> &'a Value<'a> {
    &fields
        .iter()
        .find(|field| field.name == name)
        .unwrap_or_else(|| panic!("no field {name}"))
        .value
}

fn int(value: &Value) -> i64 {
    match value {
        Value::U8(value) => i64::from(*value),
        Value::I32(value) => i64::from(*value),
        Value::I64(value) => *value,
        other => panic!("{other:?} is not an integer"),
    }
}

/// The terminal's fields when it is Ok.
fn ok(command: Command, answer: &[(Answer, Vec<u8>)]) -> Option<Vec<Field<'_>>> {
    let (kind, payload) = answer.last()?;
    if *kind != Answer::Terminal(Outcome::Ok) {
        return None;
    }
    reply::read(reply::layout(command, *kind)?, payload)
}

fn records<'a>(fields: &'a [Field<'a>], name: &str) -> &'a [Vec<Field<'a>>] {
    match field(fields, name) {
        Value::Records(records) => records,
        other => panic!("{other:?} is not records"),
    }
}

fn exercise(session: &mut Session, path: &[u8], scratch: &Path, with_index_file: bool) {
    let probe = session.ask(Request::Probe { path });
    let probed_audio = ok(Command::Probe, &probe).and_then(|fields| {
        records(&fields, "tracks")
            .first()
            .map(|track| int(field(track, "track")))
    });
    session.ask(Request::Chapters { path });
    let tracks = session.ask(Request::SubtitleTracks { path });
    let subtitle_tracks: Vec<i32> = ok(Command::SubtitleTracks, &tracks)
        .map(|fields| {
            records(&fields, "tracks")
                .iter()
                .map(|track| int(field(track, "track")) as i32)
                .collect()
        })
        .unwrap_or_default();
    session.ask(Request::Attachments { path });
    session.ask(Request::Frame { index: 0 });

    let open = session.ask(open_request(path, b""));
    let opened = ok(Command::Open, &open);
    let mut display_track = probed_audio;
    if let Some(fields) = opened {
        let frames = match field(&fields, "pts") {
            Value::I64s(pts) => pts.len() as i32,
            other => panic!("{other:?}"),
        };
        let color = (
            int(field(&fields, "colorSpace")) as i32,
            int(field(&fields, "colorRange")) as i32,
        );
        let first_audio = int(field(&fields, "firstAudioTrack")) as i32;
        for index in [0, frames / 2, frames - 1, frames, -1] {
            session.ask(Request::Frame { index });
        }
        session.ask(Request::InputMatrix {
            color_space: FFMS_CS_BT709,
            color_range: FFMS_CR_MPEG,
        });
        session.ask(Request::Frame { index: 0 });
        session.ask(Request::InputMatrix {
            color_space: color.0,
            color_range: color.1,
        });
        session.ask(Request::FrameBatch {
            from: 0,
            to: frames - 1,
            stride: (frames / 4).max(1),
            max_edge: 160,
            luma: false,
            decoders: 1,
            idle_ms: BATCH_IDLE_MS,
        });
        session.ask(Request::FrameBatch {
            from: 0,
            to: (frames - 1).min(3),
            stride: 1,
            max_edge: 96,
            luma: true,
            decoders: 1,
            idle_ms: BATCH_IDLE_MS,
        });
        session.ask(Request::FrameBatchDecoders);
        session.ask(Request::FrameBatch {
            from: frames,
            to: frames,
            stride: 1,
            max_edge: 96,
            luma: false,
            decoders: 1,
            idle_ms: BATCH_IDLE_MS,
        });
        if first_audio >= 0 {
            display_track = Some(i64::from(first_audio));
            exercise_audio(session, first_audio);
        }
    }
    if let Some(track) = display_track {
        exercise_display(session, path, track as i32);
    }
    for track in subtitle_tracks {
        session.ask(Request::Subtitles { path, track });
    }
    session.ask(Request::Subtitles { path, track: 0 });
    session.ask(Request::Close);
    session.ask(Request::Frame { index: 0 });
    session.ask(Request::Audio { start: 0, count: 1 });
    session.ask(Request::PcmNext { max_frames: 1 });
    session.ask(Request::DisplayRead {
        start: 0,
        frames: 1,
        decode: 1,
        fresh: true,
    });

    if with_index_file {
        let index = scratch.join("index.ffindex");
        let index = index
            .to_str()
            .expect("a UTF-8 scratch path")
            .as_bytes()
            .to_vec();
        session.ask(open_request(path, &index));
        session.ask(Request::Close);
        session.ask(open_request(path, &index));
        session.ask(Request::Close);
    }
}

fn open_request<'a>(path: &'a [u8], index_file: &'a [u8]) -> Request<'a> {
    Request::Open {
        path,
        audio_track: -2,
        index_file,
        handoff_file: b"",
        decode_threads: 1,
        batch_threads: 1,
    }
}

fn exercise_audio(session: &mut Session, track: i32) {
    let opened = session.ask(Request::OpenAudio { track });
    let Some(samples) =
        ok(Command::OpenAudio, &opened).map(|fields| int(field(&fields, "sampleCount")))
    else {
        return;
    };
    for (start, count) in [(0, 1024), (samples - 512, 1024), (samples, 1)] {
        session.ask(Request::Audio { start, count });
    }
    let begun = session.ask(Request::PcmBegin {
        start: 0,
        count: samples.min(48_000),
        out_rate: 48_000,
        out_channels: 2,
    });
    if ok(Command::PcmBegin, &begun).is_some() {
        for _ in 0..PCM_CHUNKS {
            let next = session.ask(Request::PcmNext { max_frames: 16_384 });
            if ok(Command::PcmNext, &next).is_none_or(|fields| int(field(&fields, "end")) != 0) {
                break;
            }
        }
    }
    session.ask(Request::PcmBegin {
        start: samples,
        count: 1,
        out_rate: 48_000,
        out_channels: 2,
    });
}

fn exercise_display(session: &mut Session, path: &[u8], track: i32) {
    let opened = session.ask(Request::OpenDisplayAudio {
        path,
        track,
        index_file: b"",
    });
    let Some(samples) =
        ok(Command::OpenDisplayAudio, &opened).map(|fields| int(field(&fields, "sampleCount")))
    else {
        return;
    };
    for (start, frames, decode, fresh) in [
        (0, 2048, 2048, true),
        (0, 2048, 1024, false),
        (samples, 16, 16, true),
    ] {
        session.ask(Request::DisplayRead {
            start,
            frames,
            decode,
            fresh,
        });
    }
}

fn exercise_protocol(session: &mut Session, missing: &[u8]) {
    for payload in [&[][..], &[10], &[200], &[Command::Open as u8, 5, 0]] {
        let bytes: Vec<String> = payload.iter().map(|byte| format!("{byte:02x}")).collect();
        session.ask_raw(payload, format!("raw [{}]", bytes.join(" ")));
    }
    session.ask(Request::Open {
        path: missing,
        audio_track: -1,
        index_file: b"",
        handoff_file: b"",
        decode_threads: 0,
        batch_threads: 1,
    });
    session.ask(open_request(missing, b""));
    for request in [
        Request::Probe { path: b"" },
        Request::Probe { path: missing },
        Request::Chapters { path: b"" },
        Request::Chapters { path: missing },
        Request::SubtitleTracks { path: b"" },
        Request::SubtitleTracks { path: missing },
        Request::Subtitles {
            path: b"",
            track: 0,
        },
        Request::Subtitles {
            path: missing,
            track: 0,
        },
        Request::Attachments { path: b"" },
        Request::OpenDisplayAudio {
            path: b"",
            track: 0,
            index_file: b"",
        },
        Request::Frame { index: 0 },
        Request::InputMatrix {
            color_space: 1,
            color_range: 1,
        },
        Request::FrameBatch {
            from: 0,
            to: 0,
            stride: 1,
            max_edge: 96,
            luma: false,
            decoders: 1,
            idle_ms: BATCH_IDLE_MS,
        },
        Request::FrameBatchDecoders,
        Request::OpenAudio { track: 0 },
        Request::Audio { start: 0, count: 1 },
        Request::PcmBegin {
            start: 0,
            count: 1,
            out_rate: 48_000,
            out_channels: 2,
        },
        Request::PcmNext { max_frames: 1 },
        Request::DisplayRead {
            start: 0,
            frames: 1,
            decode: 1,
            fresh: true,
        },
        Request::Close,
    ] {
        session.ask(request);
    }
}

struct Paths {
    helper: PathBuf,
    fixtures: Vec<PathBuf>,
    generated: PathBuf,
    generated_temp: Option<PathBuf>,
    goldens: PathBuf,
}

impl Drop for Paths {
    fn drop(&mut self) {
        if let Some(dir) = &self.generated_temp {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn paths() -> Option<Paths> {
    let Some(helper) = env::var_os("HIKARI_MEDIA_HELPER").map(PathBuf::from) else {
        assert!(
            env::var_os("HIKARI_REQUIRE_MEDIA_GOLDENS").is_none(),
            "HIKARI_REQUIRE_MEDIA_GOLDENS is set, but HIKARI_MEDIA_HELPER is not"
        );
        eprintln!("media goldens skipped: HIKARI_MEDIA_HELPER is not set");
        return None;
    };
    let (generated, generated_temp) = match env::var_os("HIKARI_MEDIA_FIXTURES").map(PathBuf::from)
    {
        Some(dir) => (dir, None),
        None => {
            let ffmpeg = media_fixtures::ffmpeg_binary()
                .expect("HIKARI_MEDIA_FIXTURES is unset and `ffmpeg` was not found");
            media_fixtures::require_pinned_ffmpeg(&ffmpeg);
            let temp = env::temp_dir().join(format!(
                "hikari-media-goldens-fixtures-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&temp);
            let out = temp.join("fixtures");
            let scratch = temp.join("scratch");
            media_fixtures::generate_all(&ffmpeg, &out, &scratch);
            (out, Some(temp))
        }
    };
    let webm = env::var_os("HIKARI_WEBM_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .expect("repo root")
                .join("tests/fixtures/webm")
        });
    let mut fixtures = Vec::new();
    for dir in [&generated, &webm] {
        for entry in fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        {
            let path = entry.expect("a fixture entry").path();
            if path.extension().is_some_and(|extension| extension != "sh") {
                fixtures.push(path);
            }
        }
    }
    fixtures.sort_by_key(|path| path.file_name().map(ToOwned::to_owned));
    Some(Paths {
        helper,
        fixtures,
        generated,
        generated_temp,
        goldens: Path::new(env!("CARGO_MANIFEST_DIR")).join("goldens"),
    })
}

fn header() -> String {
    let tree = env::var("HIKARI_VCPKG_TREE").unwrap_or_else(|_| "ee6a47dac03".to_owned());
    format!(
        "# Recorded from hikari-media-helper by `HIKARI_RECORD_GOLDENS=1 cargo nextest run -p hikari-media-protocol --test goldens`.\n\
         # FFmpeg {} and FFMS2 from vcpkg tree {tree}.\n",
        media_fixtures::PINNED_FFMPEG_VERSION
    )
}

fn body(text: &str) -> String {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect()
}

#[test]
fn the_media_helper_answers_every_command_as_the_goldens_say() {
    let Some(paths) = paths() else {
        return;
    };
    let record = env::var_os("HIKARI_RECORD_GOLDENS").is_some_and(|value| value == "1");
    let scratch_root = env::temp_dir().join(format!("hikari-media-goldens-{}", std::process::id()));
    let generated = paths
        .generated
        .to_str()
        .expect("a UTF-8 fixture path")
        .as_bytes()
        .to_vec();
    let scratch_bytes = scratch_root
        .to_str()
        .expect("a UTF-8 scratch path")
        .as_bytes()
        .to_vec();
    let missing = [generated.as_slice(), b"/missing.mkv"].concat();
    let mut sessions: Vec<(String, String)> = Vec::new();

    let mut protocol = Session {
        helper: Helper::start(&paths.helper),
        text: String::new(),
        replace: vec![(&generated, "$FIXTURES")],
    };
    exercise_protocol(&mut protocol, &missing);
    sessions.push(("protocol".to_owned(), protocol.text));

    for fixture in &paths.fixtures {
        let name = fixture
            .file_name()
            .expect("a file name")
            .to_string_lossy()
            .into_owned();
        let scratch = scratch_root.join(&name);
        fs::create_dir_all(&scratch).expect("a scratch folder");
        let path = fixture
            .to_str()
            .expect("a UTF-8 fixture path")
            .as_bytes()
            .to_vec();
        let bytes = fs::read(fixture).expect("the fixture");
        let mut session = Session {
            helper: Helper::start(&paths.helper),
            text: format!("fixture {name} {}\n", blob(&bytes)),
            replace: vec![
                (&path, "$FIXTURE"),
                (&scratch_bytes, "$SCRATCH"),
                (&generated, "$FIXTURES"),
            ],
        };
        exercise(&mut session, &path, &scratch, name == "cfr.mkv");
        sessions.push((name, session.text));
    }
    let _ = fs::remove_dir_all(&scratch_root);

    let mut changed = Vec::new();
    for (name, text) in &sessions {
        let golden = paths.goldens.join(format!("{name}.txt"));
        if record {
            fs::create_dir_all(&paths.goldens).expect("the goldens folder");
            fs::write(&golden, format!("{}{text}", header())).expect("a golden");
            continue;
        }
        let expected = fs::read_to_string(&golden).unwrap_or_default();
        if body(&expected) != *text {
            let actual = env::temp_dir().join(format!("hikari-media-golden-{name}.txt"));
            let _ = fs::write(&actual, text);
            let first = body(&expected)
                .lines()
                .zip(text.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| body(&expected).lines().count().min(text.lines().count()));
            changed.push(format!(
                "{name} (line {}, actual in {})",
                first + 1,
                actual.display()
            ));
        }
    }
    assert!(
        changed.is_empty(),
        "the media helper's answers changed:\n  {}",
        changed.join("\n  ")
    );
}
