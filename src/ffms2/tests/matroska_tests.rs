#![forbid(unsafe_code)]

#[path = "../../media-protocol/tests/media_fixtures/mod.rs"]
#[allow(dead_code)]
mod media_fixtures;

use std::cell::RefCell;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hikari_ass::{SaveOptions, encode_ass, encode_srt};
use hikari_matroska::{
    HelperMatroskaPort, MatroskaCodec, MatroskaError, MatroskaFailure, MatroskaLoadHooks,
    MatroskaLoaded, MatroskaPacket, MatroskaPort, MatroskaSubtitleLoad, MatroskaSubtitles,
    MatroskaTrack, matroska_document, matroska_line,
};
use hikari_video::overlay::{FontLease, RenderSnapshot};
use serde_json::Value;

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

impl GeneratedFixtures {
    fn new() -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let dir = env::temp_dir().join(format!(
            "hikari-ffms2-matroska-tests-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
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
            panic!(
                "ffmpeg binary required by HIKARI_REQUIRE_PINNED_FFMPEG / HIKARI_REQUIRE_BITEXACT_FIXTURES"
            );
        }
        Self {
            dir,
            has_ffmpeg_subs,
        }
    }
}

impl Drop for GeneratedFixtures {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn generated_fixtures() -> Rc<GeneratedFixtures> {
    thread_local! {
        static FIXTURES: Rc<GeneratedFixtures> = Rc::new(GeneratedFixtures::new());
    }
    FIXTURES.with(Rc::clone)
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

fn observations() -> Vec<Value> {
    let path = repo_root()
        .join("tests/fixtures/legacy-observations/local-y9-demux-20261013/observations.jsonl");
    let text = fs::read_to_string(&path).expect("read observations.jsonl");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid jsonl"))
        .collect()
}

fn ops_of<'a>(case: &'a Value, kind: &str) -> Vec<&'a Value> {
    case["ops"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["op"].as_str() == Some(kind))
        .collect()
}

#[derive(Default)]
struct CaptureState {
    cannot_open: Option<String>,
    no_tracks: bool,
    labels: Option<Vec<Vec<u8>>>,
    reading: bool,
    progress: Vec<i32>,
    loaded: Option<MatroskaLoaded>,
    ended: Option<MatroskaFailure>,
}

#[test]
fn replays_the_legacy_demux_probe() {
    let cases = observations();
    assert_eq!(cases.len(), 12);
    let port = Rc::new(new_port());
    let mut compared = 0usize;

    for case in &cases {
        if case["kind"].as_str() != Some("subs") {
            continue;
        }
        let case_name = case["case"].as_str().unwrap();
        let file_name = case["file"].as_str().unwrap();
        let file_str = muxed_dir().join(file_name).to_string_lossy().into_owned();

        let chooser = ops_of(case, "chooser");
        let items = ops_of(case, "chooser-item");
        let read_track = ops_of(case, "read-track");
        let cancelled_read = case["result"].as_bool() == Some(false) && !read_track.is_empty();
        let legacy_progress = ops_of(case, "progress");

        let state = Rc::new(RefCell::new(CaptureState::default()));
        let runner_slot: Rc<RefCell<Option<MatroskaSubtitleLoad<HelperMatroskaPort>>>> =
            Rc::new(RefCell::new(None));

        let s1 = Rc::clone(&state);
        let s2 = Rc::clone(&state);
        let s3 = Rc::clone(&state);
        let s4 = Rc::clone(&state);
        let s5 = Rc::clone(&state);
        let s6 = Rc::clone(&state);
        let s7 = Rc::clone(&state);

        let r_choose = Rc::clone(&runner_slot);
        let r_prog = Rc::clone(&runner_slot);
        let wanted_row = read_track.first().and_then(|track| {
            let prefix = format!("{} ", track["n"]);
            items
                .iter()
                .position(|item| item["text"].as_str().unwrap().starts_with(&prefix))
        });
        let cancel_at = legacy_progress.len();

        let hooks = MatroskaLoadHooks {
            cannot_open: Some(Box::new(move |e| {
                s1.borrow_mut().cannot_open = Some(e.to_owned());
            })),
            no_tracks: Some(Box::new(move || {
                s2.borrow_mut().no_tracks = true;
            })),
            choose_track: Some(Box::new(move |labels| {
                s3.borrow_mut().labels = Some(labels.to_vec());
                let runner = r_choose.borrow().as_ref().unwrap().clone();
                match wanted_row {
                    Some(row) => runner.choose(row as isize),
                    None => runner.cancel(),
                }
            })),
            reading: Some(Box::new(move || {
                s4.borrow_mut().reading = true;
            })),
            progress: Some(Box::new(move |pct| {
                let len = {
                    let mut st = s5.borrow_mut();
                    st.progress.push(pct);
                    st.progress.len()
                };
                if cancelled_read && len == cancel_at {
                    let runner = r_prog.borrow().as_ref().unwrap().clone();
                    runner.cancel();
                }
            })),
            loaded: Some(Box::new(move |l| {
                s6.borrow_mut().loaded = Some(l);
            })),
            ended: Some(Box::new(move |f| {
                s7.borrow_mut().ended = Some(f);
            })),
        };

        let run = MatroskaSubtitleLoad::new(Rc::clone(&port), hooks);
        *runner_slot.borrow_mut() = Some(run.clone());
        run.start(&file_str);
        assert!(
            port.wait_until(TIMEOUT, || {
                let st = state.borrow();
                st.loaded.is_some() || st.ended.is_some()
            }),
            "{case_name}"
        );
        runner_slot.borrow_mut().take();

        let st = state.borrow();
        let logs = ops_of(case, "log");
        if case["open"].as_bool() != Some(true) {
            assert_eq!(logs.len(), 1, "{case_name}");
            let expected = logs[0]["text"]
                .as_str()
                .unwrap()
                .replace(file_name, &file_str);
            assert_eq!(
                format!(
                    "Indexing error occurred: {}",
                    st.cannot_open.as_deref().unwrap()
                ),
                expected,
                "{case_name}"
            );
            assert_eq!(st.ended, Some(MatroskaFailure::CannotOpen), "{case_name}");
            compared += 1;
            continue;
        }
        assert!(st.cannot_open.is_none(), "{case_name}");
        assert!(logs.is_empty(), "{case_name}");

        let messages = ops_of(case, "message");
        assert_eq!(st.no_tracks, !messages.is_empty(), "{case_name}");
        if !messages.is_empty() {
            assert!(st.loaded.is_none(), "{case_name}");
            compared += 1;
            continue;
        }

        assert_eq!(st.labels.is_some(), !chooser.is_empty(), "{case_name}");
        if let Some(labels) = &st.labels {
            assert_eq!(labels.len(), items.len(), "{case_name}");
            for (actual, expected) in labels.iter().zip(items.iter()) {
                assert_eq!(
                    std::str::from_utf8(actual).unwrap(),
                    expected["text"].as_str().unwrap(),
                    "{case_name}"
                );
            }
        }
        if read_track.is_empty() {
            assert_eq!(st.ended, Some(MatroskaFailure::Cancelled), "{case_name}");
            assert!(!st.reading, "{case_name}");
            compared += 1;
            continue;
        }
        assert!(st.reading, "{case_name}");
        if cancelled_read {
            assert_eq!(st.ended, Some(MatroskaFailure::Cancelled), "{case_name}");
            assert!(st.loaded.is_none(), "{case_name}");
            compared += 1;
            continue;
        }

        let loaded = st.loaded.as_ref().expect(case_name);
        assert_eq!(loaded.track as i64, read_track[0]["n"].as_i64().unwrap());
        let expected_progress: Vec<i32> = legacy_progress
            .iter()
            .map(|p| p["n"].as_i64().unwrap() as i32)
            .collect();
        assert_eq!(st.progress, expected_progress, "{case_name}");

        let expected_lines = ops_of(case, "line");
        assert_eq!(
            loaded.document.lines().count(),
            expected_lines.len(),
            "{case_name}"
        );
        let is_srt = loaded.subtitle_path.ends_with(".srt");
        let saved = String::from_utf8(if is_srt {
            encode_srt(loaded.document.parts())
        } else {
            encode_ass(loaded.document.parts(), SaveOptions::default())
        })
        .unwrap();
        for op in expected_lines.into_iter().chain(ops_of(case, "style")) {
            let parsed = op["parsed"].as_str().unwrap();
            assert!(
                saved.contains(parsed),
                "{case_name}: missing {parsed:?} in {saved:?}"
            );
        }
        for sinfo in case["sinfo"].as_array().unwrap() {
            let key = sinfo[0].as_str().unwrap().as_bytes();
            let value = sinfo[1].as_str().unwrap().as_bytes();
            assert_eq!(loaded.document.script_info(key), Some(value), "{case_name}");
        }
        compared += 1;
    }
    assert_eq!(compared, 9);
}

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
}

#[test]
fn files_ffms2_cannot_open() {
    let port = new_port();
    let missing = tracks(&port, &fixture("missing")).unwrap_err();
    assert_eq!(missing.failure, MatroskaFailure::CannotOpen);
    assert!(!missing.text.is_empty());

    let attachment_track = subtitles(&port, &fixture("subs"), 6, None).unwrap_err();
    assert_eq!(attachment_track.failure, MatroskaFailure::Failed);

    assert!(tracks(&port, &fixture("subs")).is_ok());
}

#[test]
fn cancel_reaches_a_running_read_and_the_helper_goes_on() {
    let port = HelperMatroskaPort::new(env!("CARGO_BIN_EXE_hikari-media-helper-held"));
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
    assert!(port.wait_until(TIMEOUT, || !progress.borrow().is_empty()));
    assert_eq!(host.outstanding(), 1);
    assert!(calls.borrow().is_empty());
    port.cancel();
    assert_eq!(
        *calls.borrow(),
        vec![format!("error {:?}", MatroskaFailure::Cancelled)]
    );
    assert!(port.wait_until(TIMEOUT, || host.outstanding() == 0));
    assert_eq!(calls.borrow().len(), 1);

    let read = subtitles(&port, &subs_path, 2, None).expect("subsequent read after cancel");
    assert_eq!(read.packets.len(), 4);
    assert_eq!(port.helper_handle().expect("same host").session(), session);
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(progress.borrow().len(), 1);
}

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

#[test]
fn helper_loss_resolves_the_request_and_the_next_starts_a_helper() {
    let port = HelperMatroskaPort::new(env!("CARGO_BIN_EXE_hikari-media-helper-held"));
    let subs_path = fixture("subs");
    assert!(tracks(&port, &subs_path).is_ok());
    let host = port.helper_handle().expect("helper ready");
    let session = host.session();

    let pending: Slot<MatroskaSubtitles> = Rc::new(RefCell::new(None));
    let p_in = Rc::clone(&pending);
    let is_running = Rc::new(RefCell::new(false));
    let r_in = Rc::clone(&is_running);
    port.subtitles(
        &subs_path,
        2,
        Box::new(move |_, _| *r_in.borrow_mut() = true),
        Box::new(move |res| {
            *p_in.borrow_mut() = Some(res);
        }),
    );
    assert!(port.wait_until(TIMEOUT, || *is_running.borrow()));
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

    let again = tracks(&port, &subs_path).expect("tracks after restart");
    assert_eq!(again.len(), 6);
    assert!(port.helper_handle().expect("restarted host").session() > session);
}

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
    let font_bytes: Arc<[u8]> = fs::read(&font_path).expect("read test font").into();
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
