#![forbid(unsafe_code)]

#[path = "../../media-protocol/tests/media_fixtures/mod.rs"]
#[allow(dead_code)]
mod media_fixtures;

use std::cell::RefCell;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hikari_ass::{SaveOptions, encode_ass};
use hikari_helper_framing::{Outcome, kind};
use hikari_helper_host::{Event, HelperHost, Limits, State};
use hikari_matroska::{
    AttachmentReadLimits, HelperMatroskaPort, MatroskaAttachment, MatroskaCodec, MatroskaError,
    MatroskaFailure, MatroskaPacket, MatroskaPort, MatroskaSubtitles, MatroskaTrack,
    matroska_document, matroska_line,
};
use hikari_media_protocol::{PROTOCOL_VERSION, Request};
use hikari_video::overlay::{FontLease, RenderSnapshot};

const TIMEOUT: Duration = Duration::from_secs(30);

fn helper_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-media-helper"))
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn muxed_dir() -> PathBuf {
    repo_root().join("tests/fixtures/matroska-muxed")
}

struct GeneratedFixtures {
    dir: PathBuf,
    has_ffmpeg_subs: bool,
}

fn generated_fixtures() -> &'static GeneratedFixtures {
    static FIXTURES: OnceLock<GeneratedFixtures> = OnceLock::new();
    FIXTURES.get_or_init(|| {
        let dir = env::temp_dir().join(format!(
            "hikari-ffms2-matroska-tests-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create fixture temp dir");
        for kind in media_fixtures::ebml::MKV_KINDS {
            media_fixtures::ebml::write_mkv(kind, &dir.join(format!("mkv-{kind}.mkv")));
        }
        media_fixtures::mpegts::write_subs_ts(&dir.join("subs-ts.ts"));

        let mut has_ffmpeg_subs = false;
        let require_ffmpeg = env::var_os("HIKARI_REQUIRE_PINNED_FFMPEG").is_some()
            || env::var_os("HIKARI_REQUIRE_BITEXACT_FIXTURES").is_some();
        if let Some(ffmpeg) = media_fixtures::ffmpeg_binary() {
            let scratch = dir.join("scratch");
            fs::create_dir_all(&scratch).expect("create scratch dir");
            for name in ["subs-mp4.mp4", "subs-mov.mov"] {
                media_fixtures::ffmpeg::generate_ffmpeg_fixture(
                    &ffmpeg,
                    name,
                    &dir.join(name),
                    &scratch,
                );
            }
            let _ = fs::remove_dir_all(&scratch);
            has_ffmpeg_subs = true;
        } else if require_ffmpeg {
            panic!("ffmpeg binary required by HIKARI_REQUIRE_PINNED_FFMPEG / HIKARI_REQUIRE_BITEXACT_FIXTURES");
        }
        GeneratedFixtures {
            dir,
            has_ffmpeg_subs,
        }
    })
}

fn fixture(kind: &str) -> String {
    generated_fixtures()
        .dir
        .join(format!("mkv-{kind}.mkv"))
        .to_string_lossy()
        .into_owned()
}

fn fixture_file(name: &str) -> String {
    generated_fixtures()
        .dir
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn new_port() -> HelperMatroskaPort {
    HelperMatroskaPort::new(helper_binary())
}

type Slot<T> = Rc<RefCell<Option<Result<T, MatroskaError>>>>;

fn tracks(port: &HelperMatroskaPort, path: &str) -> Result<Vec<MatroskaTrack>, MatroskaError> {
    let slot: Slot<Vec<MatroskaTrack>> = Rc::new(RefCell::new(None));
    let out = Rc::clone(&slot);
    port.subtitle_tracks(
        path,
        Box::new(move |res| {
            *out.borrow_mut() = Some(res);
        }),
    );
    assert!(port.wait_until(TIMEOUT, || slot.borrow().is_some()));
    slot.borrow_mut().take().unwrap()
}

fn subtitles(
    port: &HelperMatroskaPort,
    path: &str,
    track: i32,
    progress_log: Option<&mut Vec<(i64, i64)>>,
) -> Result<MatroskaSubtitles, MatroskaError> {
    let progress_buf: Rc<RefCell<Vec<(i64, i64)>>> = Rc::new(RefCell::new(Vec::new()));
    let p_in = Rc::clone(&progress_buf);
    let slot: Slot<MatroskaSubtitles> = Rc::new(RefCell::new(None));
    let out = Rc::clone(&slot);
    port.subtitles(
        path,
        track,
        Box::new(move |start, total| {
            p_in.borrow_mut().push((start, total));
        }),
        Box::new(move |res| {
            *out.borrow_mut() = Some(res);
        }),
    );
    assert!(port.wait_until(TIMEOUT, || slot.borrow().is_some()));
    if let Some(dest) = progress_log {
        dest.extend(progress_buf.borrow().iter().copied());
    }
    slot.borrow_mut().take().unwrap()
}

fn attachments(
    port: &HelperMatroskaPort,
    path: &str,
) -> Result<Vec<MatroskaAttachment>, MatroskaError> {
    let slot: Slot<Vec<MatroskaAttachment>> = Rc::new(RefCell::new(None));
    let out = Rc::clone(&slot);
    port.attachments(
        path,
        AttachmentReadLimits::default(),
        Box::new(move |res| {
            *out.borrow_mut() = Some(res);
        }),
    );
    assert!(port.wait_until(TIMEOUT, || slot.borrow().is_some()));
    slot.borrow_mut().take().unwrap()
}

fn outcome_of(res: &Result<MatroskaSubtitles, MatroskaError>) -> String {
    match res {
        Ok(_) => "read".to_owned(),
        Err(err) => format!("error {:?}", err.failure),
    }
}

fn c_str_prefix(bytes: &[u8]) -> Vec<u8> {
    match bytes.iter().position(|&b| b == 0) {
        Some(pos) => bytes[..pos].to_vec(),
        None => bytes.to_vec(),
    }
}

// parity: Fixture.SubtitleTracksInContainerOrder
#[test]
fn subtitle_tracks_in_container_order() {
    let port = new_port();
    let list = tracks(&port, &fixture("subs")).expect("subtitle tracks");
    let mut dump = String::new();
    for x in &list {
        dump.push_str(&format!(
            "{}|{}|{}|{}\n",
            x.track,
            String::from_utf8_lossy(&x.name),
            String::from_utf8_lossy(&x.language),
            String::from_utf8_lossy(&x.codec),
        ));
    }
    assert_eq!(
        dump,
        "0|Signs|eng|ass\n\
         1||jpn|ass\n\
         2|Full|eng|srt\n\
         3||eng|text\n\
         4|Bitmap|eng|pgssub\n\
         5|Web|fre|\n"
    );
}

// parity: Fixture.ZlibCompressedTracksReadAsTheirUncompressedText
#[test]
fn zlib_compressed_tracks_read_as_their_uncompressed_text() {
    let port = new_port();
    let zlib_path = muxed_dir().join("zlib.mkv").to_string_lossy().into_owned();
    let multi_path = muxed_dir().join("multi.mkv").to_string_lossy().into_owned();
    let list = tracks(&port, &zlib_path).expect("zlib tracks");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].codec, b"ass");
    assert_eq!(list[1].codec, b"srt");

    for (compressed, plain) in [(list[0].track, 1), (list[1].track, 3)] {
        let read = subtitles(&port, &zlib_path, compressed, None).expect("compressed subtitles");
        let expected = subtitles(&port, &multi_path, plain, None).expect("plain subtitles");
        assert_eq!(read.codec_private, expected.codec_private);
        assert_eq!(read.packets.len(), expected.packets.len());
        assert!(!read.packets.is_empty());
        for (i, (got, want)) in read.packets.iter().zip(&expected.packets).enumerate() {
            assert_eq!(got.start, want.start, "track {compressed} packet {i} start");
            assert_eq!(got.line, want.line, "track {compressed} packet {i} line");
        }
    }
}

// parity: Fixture.PacketsInFileOrderWithTheirMilliseconds
#[test]
fn packets_in_file_order_with_their_milliseconds() {
    let port = new_port();
    let file = media_fixtures::ebml::subs();
    let path = fixture("subs");
    for track in [0usize, 1, 2, 3] {
        let mut progress = Vec::new();
        let read =
            subtitles(&port, &path, track as i32, Some(&mut progress)).expect("read subtitles");
        assert_eq!(
            read.codec_private,
            file.tracks[track].codec_private.as_bytes()
        );
        let expected: Vec<MatroskaPacket> = file
            .packets
            .iter()
            .filter(|(t, p)| *t == track && p.data.len() >= 2)
            .map(|(_, p)| MatroskaPacket {
                start: p.start,
                duration: p.duration,
                line: c_str_prefix(&p.data),
            })
            .collect();
        assert_eq!(read.packets.len(), expected.len(), "track {track}");
        for (i, (got, want)) in read.packets.iter().zip(&expected).enumerate() {
            assert_eq!(got.start, want.start, "track {track} packet {i} start");
            assert_eq!(
                got.duration, want.duration,
                "track {track} packet {i} duration"
            );
            assert_eq!(got.line, want.line, "track {track} packet {i} line");
        }
        assert_eq!(progress.len(), expected.len(), "track {track} progress len");
        for (i, (&(got_start, got_total), want)) in progress.iter().zip(&expected).enumerate() {
            assert_eq!(got_start, want.start, "track {track} progress {i} start");
            assert_eq!(got_total, i64::MIN, "track {track} progress {i} total");
        }
    }
}

// parity: Fixture.AttachmentsAreByteIdentical
#[test]
fn attachments_are_byte_identical() {
    let port = new_port();
    let file = media_fixtures::ebml::subs();
    let list = attachments(&port, &fixture("subs")).expect("attachments");

    let mut dump = Vec::new();
    for x in &list {
        dump.extend_from_slice(x.track.to_string().as_bytes());
        dump.push(b'|');
        dump.push(if x.has_filename { b'1' } else { b'0' });
        dump.push(b'|');
        dump.extend_from_slice(&x.filename);
        dump.push(b'|');
        dump.extend_from_slice(&x.mimetype);
        dump.push(b'|');
        dump.extend_from_slice(x.data.len().to_string().as_bytes());
        dump.push(b'\n');
    }
    let expected_dump: &[u8] = b"\
6|1|Fixture Sans.ttf|font/ttf|70000\n\
7|1|dir/sub\\Nested.otf|application/vnd.ms-opentype|5000\n\
8|1||font/otf|4000\n\
9|1|..|application/x-truetype-font|3000\n\
10|1|Za\xc5\xbc\xc3\xb3\xc5\x82\xc4\x87.ttf|font/ttf|2000\n\
11|1|Caf\xe9.ttf|font/ttf|1000\n\
13|1|dup.ttf|font/ttf|1500\n\
14|1|dup.ttf|application/x-truetype-font|1600\n";
    assert_eq!(dump, expected_dump);

    let mut matched = 0usize;
    for x in &list {
        for (idx, f) in file.attachments.iter().enumerate() {
            let expected_name: &[u8] = if idx == 5 {
                b"Caf\xe9.ttf"
            } else {
                f.filename.as_bytes()
            };
            if expected_name == x.filename.as_slice()
                && f.mimetype.as_bytes() == x.mimetype.as_slice()
            {
                assert_eq!(x.data.as_ref(), f.data.as_slice());
                matched += 1;
                break;
            }
        }
    }
    assert_eq!(matched, list.len());
}

// parity: Fixture.OneTrackAndNoTracks
#[test]
fn one_track_and_no_tracks() {
    let port = new_port();
    let one = tracks(&port, &fixture("onesub")).expect("onesub tracks");
    assert_eq!(one.len(), 2);
    assert_eq!(one[0].codec, b"pgssub");
    assert_eq!(one[1].track, 1);
    assert_eq!(one[1].name, b"Polski");
    assert_eq!(one[1].language, b"pol");

    let none = tracks(&port, &fixture("nosubs")).expect("nosubs tracks");
    assert_eq!(none.len(), 2);

    let no_attachments = attachments(&port, &fixture("onesub")).expect("onesub attachments");
    assert!(no_attachments.is_empty());
}

// parity: Fixture.FilesFfms2CannotOpen
#[test]
fn files_ffms2_cannot_open() {
    let port = new_port();
    let missing_path = fixture("missing");
    let missing = tracks(&port, &missing_path).unwrap_err();
    assert_eq!(missing.failure, MatroskaFailure::CannotOpen);
    assert!(!missing.text.is_empty());

    let att_err = attachments(&port, &missing_path).unwrap_err();
    assert_eq!(att_err.failure, MatroskaFailure::CannotOpen);

    let attachment_track = subtitles(&port, &fixture("subs"), 6, None).unwrap_err();
    assert_eq!(attachment_track.failure, MatroskaFailure::Failed);

    assert!(tracks(&port, &fixture("subs")).is_ok());
}

// parity: Fixture.CancelReachesARunningReadAndTheHelperGoesOn
#[test]
fn cancel_reaches_a_running_read_and_the_helper_goes_on() {
    let port = new_port();
    let subs_path = fixture("subs");
    assert!(tracks(&port, &subs_path).is_ok());
    let host = port.helper_handle().expect("helper started");
    let session = host.session();

    let calls: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let progress: Rc<RefCell<Vec<i64>>> = Rc::new(RefCell::new(Vec::new()));
    let c_in = Rc::clone(&calls);
    let p_in = Rc::clone(&progress);
    port.subtitles(
        &subs_path,
        2,
        Box::new(move |start, _| p_in.borrow_mut().push(start)),
        Box::new(move |res| c_in.borrow_mut().push(outcome_of(&res))),
    );
    assert_eq!(host.outstanding(), 1);
    port.cancel();
    assert_eq!(
        *calls.borrow(),
        vec![format!("error {:?}", MatroskaFailure::Cancelled)]
    );
    assert!(port.wait_until(TIMEOUT, || host.outstanding() == 0));
    assert_eq!(calls.borrow().len(), 1);
    assert!(!progress.borrow().is_empty());
    assert!(progress.borrow().len() <= 4);

    let read = subtitles(&port, &subs_path, 2, None).expect("subsequent read after cancel");
    assert_eq!(read.packets.len(), 4);
    assert_eq!(port.helper_handle().expect("same host").session(), session);
    assert_eq!(calls.borrow().len(), 1);
}

fn write_long_subs_mkv(path: &Path, packet_count: usize) {
    fn vint_size(len: usize) -> Vec<u8> {
        if len < 0x7f {
            vec![0x80 | (len as u8)]
        } else if len < 0x3fff {
            vec![0x40 | ((len >> 8) as u8), (len & 0xff) as u8]
        } else if len < 0x1f_ffff {
            vec![
                0x20 | ((len >> 16) as u8),
                ((len >> 8) & 0xff) as u8,
                (len & 0xff) as u8,
            ]
        } else {
            vec![
                0x10 | ((len >> 24) as u8),
                ((len >> 16) & 0xff) as u8,
                ((len >> 8) & 0xff) as u8,
                (len & 0xff) as u8,
            ]
        }
    }
    fn elem(id: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(id.len() + 4 + payload.len());
        out.extend_from_slice(id);
        out.extend_from_slice(&vint_size(payload.len()));
        out.extend_from_slice(payload);
        out
    }
    fn uint_elem(id: &[u8], v: u64) -> Vec<u8> {
        let bytes = v.to_be_bytes();
        let start = bytes.iter().position(|&b| b != 0).unwrap_or(7);
        elem(id, &bytes[start..])
    }

    let mut hdr = Vec::new();
    hdr.extend(uint_elem(&[0x42, 0x86], 1));
    hdr.extend(uint_elem(&[0x42, 0xf7], 1));
    hdr.extend(uint_elem(&[0x42, 0xf2], 4));
    hdr.extend(uint_elem(&[0x42, 0xf3], 8));
    hdr.extend(elem(&[0x42, 0x82], b"matroska"));
    hdr.extend(uint_elem(&[0x42, 0x87], 4));
    hdr.extend(uint_elem(&[0x42, 0x85], 2));

    let duration_ms = (packet_count as f64) * 10.0;
    let mut info = uint_elem(&[0x2a, 0xd7, 0xb1], 1_000_000);
    info.extend(elem(&[0x44, 0x89], &duration_ms.to_bits().to_be_bytes()));

    let mut track = Vec::new();
    track.extend(uint_elem(&[0xd7], 1));
    track.extend(uint_elem(&[0x73, 0xc5], 1));
    track.extend(uint_elem(&[0x83], 0x11));
    track.extend(elem(&[0x86], b"S_TEXT/UTF8"));
    let tracks = elem(&[0x16, 0x54, 0xae, 0x6b], &elem(&[0xae], &track));

    let mut seg = Vec::with_capacity(packet_count * 36 + 256);
    seg.extend(elem(&[0x15, 0x49, 0xa9, 0x66], &info));
    seg.extend(tracks);

    let mut block = Vec::with_capacity(8);
    block.push(0x81);
    block.extend_from_slice(&0i16.to_be_bytes());
    block.push(0);
    block.extend_from_slice(b"line");
    let mut bg = Vec::new();
    bg.extend(elem(&[0xa1], &block));
    bg.extend(uint_elem(&[0x9b], 10));
    let bg_elem = elem(&[0xa0], &bg);

    for i in 0..packet_count {
        let mut cluster = uint_elem(&[0xe7], (i as u64) * 10);
        cluster.extend(&bg_elem);
        seg.extend(elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster));
    }

    let mut out = elem(&[0x1a, 0x45, 0xdf, 0xa3], &hdr);
    out.extend(elem(&[0x18, 0x53, 0x80, 0x67], &seg));
    fs::write(path, out).expect("write long subs mkv");
}

// parity: Fixture.TheHelperEndsACancelledReadCancelled
#[test]
fn the_helper_ends_a_cancelled_read_cancelled() {
    let long_path = generated_fixtures().dir.join("mkv-cancel-long.mkv");
    write_long_subs_mkv(&long_path, 20_000);
    let long_path_str = long_path.to_string_lossy().into_owned();

    let host = HelperHost::new(
        helper_binary(),
        std::iter::empty::<&str>(),
        PROTOCOL_VERSION,
        Limits::default(),
    );
    host.start();
    let deadline = Instant::now() + TIMEOUT;
    while host.state() != State::Ready && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(host.state(), State::Ready);

    #[derive(Default)]
    struct CancelState {
        events: Vec<Event>,
        lost: bool,
    }
    let state = Arc::new((Mutex::new(CancelState::default()), Condvar::new()));
    let state_in = Arc::clone(&state);
    let payload = Request::Subtitles {
        path: long_path_str.as_bytes(),
        track: 0,
    }
    .encode();
    let id = host
        .request(0, &payload, move |res| {
            let (lock, cv) = &*state_in;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            match res {
                Ok(ev) => guard.events.push(ev),
                Err(_) => guard.lost = true,
            }
            cv.notify_all();
        })
        .expect("request sent");

    {
        let (lock, cv) = &*state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !guard.lost && guard.events.is_empty() {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let (g, _) = cv
                .wait_timeout(guard, rem)
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
        }
    }
    host.cancel(id);

    let (snapshot, is_lost) = {
        let (lock, cv) = &*state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !guard.lost
            && !guard
                .events
                .last()
                .is_some_and(|e| e.kind == kind::TERMINAL)
        {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let (g, _) = cv
                .wait_timeout(guard, rem)
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
        }
        (guard.events.clone(), guard.lost)
    };
    let _ = fs::remove_file(&long_path);

    assert!(!is_lost);
    assert!(snapshot.len() >= 2, "events={snapshot:?}");
    assert_eq!(snapshot[0].kind, kind::PROGRESS);
    let last = snapshot.last().unwrap();
    assert_eq!(last.kind, kind::TERMINAL);
    assert_eq!(last.outcome, Outcome::Cancelled);
    host.stop();
}

// parity: Fixture.CancelWhileTheHelperStartsSendsNothing
#[test]
fn cancel_while_the_helper_starts_sends_nothing() {
    let port = new_port();
    let subs_path = fixture("subs");
    let calls: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let c_in = Rc::clone(&calls);
    port.subtitles(
        &subs_path,
        0,
        Box::new(|_, _| {}),
        Box::new(move |res| c_in.borrow_mut().push(outcome_of(&res))),
    );
    let host = port.helper_handle().expect("helper starting");
    assert_ne!(host.state(), State::Ready);
    port.cancel();
    assert_eq!(
        *calls.borrow(),
        vec![format!("error {:?}", MatroskaFailure::Cancelled)]
    );

    let outstanding_when_ready: Rc<RefCell<Option<usize>>> = Rc::new(RefCell::new(None));
    let o_in = Rc::clone(&outstanding_when_ready);
    let host_clone = host.clone();
    port.on_ready(move || {
        *o_in.borrow_mut() = Some(host_clone.outstanding());
    });
    assert!(port.wait_until(TIMEOUT, || outstanding_when_ready.borrow().is_some()));
    assert_eq!(*outstanding_when_ready.borrow(), Some(0));

    let read = subtitles(&port, &subs_path, 2, None).expect("read after starting cancel");
    assert_eq!(read.packets.len(), 4);
    assert_eq!(calls.borrow().len(), 1);
}

// parity: Fixture.HelperLossResolvesTheRequestAndTheNextStartsAHelper
#[test]
fn helper_loss_resolves_the_request_and_the_next_starts_a_helper() {
    let port = new_port();
    let subs_path = fixture("subs");
    assert!(tracks(&port, &subs_path).is_ok());
    let host = port.helper_handle().expect("helper ready");
    let session = host.session();

    let pending: Slot<Vec<MatroskaAttachment>> = Rc::new(RefCell::new(None));
    let p_in = Rc::clone(&pending);
    port.attachments(
        &subs_path,
        AttachmentReadLimits::default(),
        Box::new(move |res| {
            *p_in.borrow_mut() = Some(res);
        }),
    );
    host.stop();
    assert!(port.wait_until(TIMEOUT, || pending.borrow().is_some()));
    assert_eq!(
        pending
            .borrow()
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap_err()
            .failure,
        MatroskaFailure::HelperLost
    );

    let again = attachments(&port, &subs_path).expect("attachments after restart");
    assert_eq!(again.len(), 8);
    assert!(port.helper_handle().expect("restarted host").session() > session);
}

// parity: Fixture.BlocksBeforeTheCuedClusterArriveAndTheirLineDraws
#[test]
fn blocks_before_the_cued_cluster_arrive_and_their_line_draws() {
    let port = new_port();
    let file = media_fixtures::ebml::scanline();
    let read = subtitles(&port, &fixture("scanline"), 0, None).expect("scanline subtitles");
    assert_eq!(read.packets.len(), file.packets.len());
    for (i, (got, (_, want))) in read.packets.iter().zip(&file.packets).enumerate() {
        assert_eq!(got.start, want.start, "packet {i} start");
        assert_eq!(got.duration, want.duration, "packet {i} duration");
        assert_eq!(got.line, want.data, "packet {i} line");
    }

    let lines: Vec<Vec<u8>> = read
        .packets
        .iter()
        .map(|p| matroska_line(p.start, p.duration, &p.line, MatroskaCodec::Ass))
        .collect();
    let document = matroska_document(&read.codec_private, &lines, MatroskaCodec::Ass);
    let script = encode_ass(
        document.parts(),
        SaveOptions {
            renderer: true,
            ..SaveOptions::default()
        },
    );

    let font_path = repo_root().join("tests/fixtures/libass-fork/forktest-sym0020.ttf");
    let font_bytes = Arc::new(fs::read(&font_path).expect("read test font"));
    let mut renderer = hikari_libass::try_new_renderer().expect("libass vcpkg feature enabled");
    renderer
        .prepare(RenderSnapshot {
            script,
            fonts: vec![FontLease {
                family: "ForkTest Sym0020".to_owned(),
                bytes: font_bytes,
            }],
            default_family: "ForkTest Sym0020".to_owned(),
            system_fonts: false,
        })
        .expect("prepare libass");
    let frame = renderer
        .render(2_000_000, 1920, 1080)
        .expect("render scanline frame");
    assert!(!frame.empty);

    let bytes = frame.pixels.as_slice();
    let mut inside = 0usize;
    let mut outside = 0usize;
    for ly in 0..frame.height {
        let wy = frame.y + ly;
        if wy < 200 {
            continue;
        }
        for lx in 0..frame.width {
            let wx = frame.x + lx;
            if bytes[ly as usize * frame.stride + lx as usize * 4 + 3] == 0 {
                continue;
            }
            if (720..1200).contains(&wx) && (975..1045).contains(&wy) {
                inside += 1;
            } else {
                outside += 1;
            }
        }
    }
    assert!(inside > 5000, "inside={inside}");
    assert_eq!(outside, 0, "outside={outside}");
}

// parity: Fixture.SubtitleTimesAreMillisecondsInEveryTimeBase
#[test]
fn subtitle_times_are_milliseconds_in_every_time_base() {
    let port = new_port();
    let mut cases: Vec<(String, &[(i64, i64)])> = vec![
        (fixture("scale100us"), &[(1235, 500), (2469, 1000)]),
        (fixture("scale10ms"), &[(1230, 500), (60_000, 10)]),
        (
            fixture_file("subs-ts.ts"),
            &[(1235, 0), (2469, 0), (90_001, 0)],
        ),
    ];
    if generated_fixtures().has_ffmpeg_subs {
        cases.push((
            fixture_file("subs-mp4.mp4"),
            &[(0, 1668), (1668, 12), (1680, 3320), (5000, 1502)],
        ));
        cases.push((
            fixture_file("subs-mov.mov"),
            &[(0, 1235), (1235, 500), (1735, 734), (2469, 1000)],
        ));
    }

    for (path, expected) in cases {
        let list = tracks(&port, &path).unwrap_or_else(|e| panic!("tracks {path}: {e:?}"));
        assert_eq!(list.len(), 1, "{path}");
        let mut progress = Vec::new();
        let read = subtitles(&port, &path, list[0].track, Some(&mut progress))
            .unwrap_or_else(|e| panic!("subtitles {path}: {e:?}"));
        assert_eq!(read.packets.len(), expected.len(), "{path}");
        for (i, (got, &(want_start, want_dur))) in read.packets.iter().zip(expected).enumerate() {
            assert_eq!(got.start, want_start, "{path} packet {i} start");
            assert_eq!(got.duration, want_dur, "{path} packet {i} duration");
        }
        assert_eq!(progress.len(), expected.len(), "{path} progress len");
        for (i, (&(got_start, _), &(want_start, _))) in progress.iter().zip(expected).enumerate() {
            assert_eq!(got_start, want_start, "{path} progress {i} start");
        }
    }
}

// parity: Fixture.SubtitleTimesAtATenthOfAMillisecondMakeTheirLines
#[test]
fn subtitle_times_at_a_tenth_of_a_millisecond_make_their_lines() {
    let port = new_port();
    let read = subtitles(&port, &fixture("scale100us"), 0, None).expect("scale100us subtitles");
    assert_eq!(read.packets.len(), 2);
    assert_eq!(read.packets[0].line, b"0,0,Default,,0,0,0,,one");
    assert_eq!(
        matroska_line(
            read.packets[0].start,
            read.packets[0].duration,
            &read.packets[0].line,
            MatroskaCodec::Ass
        ),
        b"Dialogue: 0,0:00:01.24,0:00:01.74,Default,,0,0,0,,one"
    );
    assert_eq!(
        matroska_line(
            read.packets[1].start,
            read.packets[1].duration,
            &read.packets[1].line,
            MatroskaCodec::Ass
        ),
        b"Dialogue: 2,0:00:02.47,0:00:03.47,Default,,0,0,0,,two"
    );
}
