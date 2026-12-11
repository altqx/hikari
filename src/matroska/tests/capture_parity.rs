use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use hikari_ass::{SaveOptions, encode_ass};
use hikari_matroska::{
    AttachmentReadLimits, AttachmentReader, EbmlAttachmentReader, EbmlMatroskaPort,
    MatroskaFailure, MatroskaLoadHooks, MatroskaLoaded, MatroskaPort, MatroskaSubtitleLoad,
    encode_srt,
};
use hikari_subtitle::SubtitleFormat;
use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn observations() -> Vec<Value> {
    let path = repo_root()
        .join("tests/fixtures/legacy-observations/local-y9-demux-20261013/observations.jsonl");
    let text = std::fs::read_to_string(&path).expect("read observations.jsonl");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid jsonl"))
        .collect()
}

fn ops_of<'a>(case: &'a Value, kind: &str) -> Vec<&'a Value> {
    case["ops"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|v| v["op"].as_str() == Some(kind))
                .collect()
        })
        .unwrap_or_default()
}

fn fnv1a64(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn attachment_display_name(
    track: i32,
    has_filename: bool,
    filename: &[u8],
    mimetype: &[u8],
) -> String {
    let mut name = if has_filename && !filename.is_empty() {
        match std::str::from_utf8(filename) {
            Ok(s) => s.to_owned(),
            Err(_) => filename.iter().map(|&b| char::from(b)).collect(),
        }
    } else {
        String::new()
    };
    name = name.replace('\\', "/");
    if let Some(slash) = name.rfind('/') {
        name = name[slash + 1..].to_owned();
    }
    if name == "." || name == ".." {
        name.clear();
    }
    if name.is_empty() {
        let opentype = mimetype == b"font/otf" || mimetype == b"application/vnd.ms-opentype";
        name = format!(
            "attachment_{track}{}",
            if opentype { ".otf" } else { ".ttf" }
        );
    }
    name
}

fn is_legacy_font_mime(mime: &[u8]) -> bool {
    matches!(
        mime,
        b"font/ttf" | b"font/otf" | b"application/x-truetype-font" | b"application/vnd.ms-opentype"
    )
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

// parity: MatroskaCapture.ReplaysTheLegacyDemuxProbe
#[test]
fn replays_the_legacy_demux_probe() {
    let cases = observations();
    assert_eq!(cases.len(), 12);
    let mut compared = 0usize;

    for case in &cases {
        if case["kind"].as_str() != Some("subs") {
            continue;
        }
        let case_name = case["case"].as_str().unwrap();
        let file_name = case["file"].as_str().unwrap();
        let file = repo_root()
            .join("tests/fixtures/matroska-muxed")
            .join(file_name);
        let file_str = file.to_string_lossy().into_owned();

        let chooser = ops_of(case, "chooser");
        let items = ops_of(case, "chooser-item");
        let read_track = ops_of(case, "read-track");
        let cancelled_read = case["result"].as_bool() == Some(false) && !read_track.is_empty();
        let legacy_progress = ops_of(case, "progress");

        let port = Rc::new(EbmlMatroskaPort::new());
        let state = Rc::new(RefCell::new(CaptureState::default()));
        let runner_slot: Rc<RefCell<Option<MatroskaSubtitleLoad<EbmlMatroskaPort>>>> =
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
        let items_text: Vec<String> = items
            .iter()
            .map(|v| v["text"].as_str().unwrap().to_owned())
            .collect();
        let wanted_track = read_track.first().and_then(|v| v["n"].as_i64());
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
                let mut row: isize = -1;
                if let Some(target) = wanted_track {
                    let prefix = format!("{target} ");
                    for (i, text) in items_text.iter().enumerate() {
                        if text.starts_with(&prefix) {
                            row = i as isize;
                            break;
                        }
                    }
                }
                let runner = r_choose.borrow().as_ref().unwrap().clone();
                if row < 0 {
                    runner.cancel();
                } else {
                    runner.choose(row);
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
        if loaded.document.parts().format == SubtitleFormat::Srt {
            let srt = String::from_utf8(encode_srt(&loaded.document)).unwrap();
            for op in &expected_lines {
                let parsed = op["parsed"].as_str().unwrap();
                assert!(
                    srt.contains(parsed),
                    "{case_name}: missing {parsed:?} in {srt:?}"
                );
            }
        } else {
            let ass =
                String::from_utf8(encode_ass(loaded.document.parts(), SaveOptions::default()))
                    .unwrap();
            for op in &expected_lines {
                let parsed = op["parsed"].as_str().unwrap();
                assert!(
                    ass.contains(parsed),
                    "{case_name}: missing {parsed:?} in {ass:?}"
                );
            }
            for sinfo in case["sinfo"].as_array().unwrap() {
                let pair = sinfo.as_array().unwrap();
                let k = pair[0].as_str().unwrap().as_bytes();
                let v = pair[1].as_str().unwrap().as_bytes();
                assert_eq!(loaded.document.script_info(k), Some(v), "{case_name}");
            }
            for op in ops_of(case, "style") {
                let parsed = op["parsed"].as_str().unwrap();
                assert!(
                    ass.contains(parsed),
                    "{case_name}: missing style {parsed:?} in {ass:?}"
                );
            }
        }
        compared += 1;
    }
    assert_eq!(compared, 9);
}

// parity: MatroskaCapture.ReplaysTheLegacyFontList
#[test]
fn replays_the_legacy_font_list() {
    let cases = observations();
    let mut compared = 0usize;
    let port = EbmlMatroskaPort::new();

    for case in &cases {
        if case["kind"].as_str() != Some("fonts") {
            continue;
        }
        let case_name = case["case"].as_str().unwrap();
        let file = repo_root()
            .join("tests/fixtures/matroska-muxed")
            .join(case["file"].as_str().unwrap());
        let file_str = file.to_string_lossy().into_owned();

        let result_cell = Rc::new(RefCell::new(None));
        let out_cell = Rc::clone(&result_cell);
        port.attachments(
            &file_str,
            AttachmentReadLimits::default(),
            Box::new(move |r| {
                *out_cell.borrow_mut() = Some(r);
            }),
        );
        let result = result_cell.borrow_mut().take().unwrap();
        if case["open"].as_bool() != Some(true) {
            assert_eq!(
                result.unwrap_err().failure,
                MatroskaFailure::CannotOpen,
                "{case_name}"
            );
            compared += 1;
            continue;
        }
        let attachments = result.expect(case_name);
        let fonts: Vec<_> = attachments
            .into_iter()
            .filter(|a| is_legacy_font_mime(&a.mimetype))
            .collect();
        let expected = case["fonts"].as_array().unwrap();
        assert_eq!(fonts.len(), expected.len(), "{case_name}");
        for (actual, exp) in fonts.iter().zip(expected.iter()) {
            let name = attachment_display_name(
                actual.track,
                actual.has_filename,
                &actual.filename,
                &actual.mimetype,
            );
            assert_eq!(name, exp["name"].as_str().unwrap(), "{case_name}");
            assert_eq!(
                actual.data.len() as u64,
                exp["size"].as_u64().unwrap(),
                "{case_name}"
            );
            assert_eq!(
                fnv1a64(&actual.data),
                exp["fnv1a64"].as_str().unwrap(),
                "{case_name}"
            );
        }
        compared += 1;
    }
    assert_eq!(compared, 3);
}

#[test]
fn ebml_attachment_reader_lists_reads_and_enforces_limits() {
    let reader = EbmlAttachmentReader;
    let multi = repo_root().join("tests/fixtures/matroska-muxed/multi.mkv");
    let listed = reader.list(&multi).expect("list multi.mkv attachments");
    assert_eq!(listed.len(), 5);
    assert_eq!(listed[0].filename, b"a.ttf");
    assert_eq!(listed[0].mimetype, b"font/ttf");
    assert_eq!(listed[0].size, 21);

    let uid = listed[0].uid.expect("mkvmerge assigns FileUID");
    let blob = reader
        .read_attachment(&multi, uid, AttachmentReadLimits::default())
        .expect("read attachment by uid");
    assert_eq!(blob.meta, listed[0]);
    assert_eq!(fnv1a64(&blob.data), "74f55900669a80a8");

    let tiny_limits = AttachmentReadLimits {
        max_attachment_bytes: 4,
        max_total_bytes: 4,
        max_attachments: 10,
    };
    assert_eq!(
        reader
            .read_attachment(&multi, uid, tiny_limits)
            .unwrap_err()
            .failure,
        MatroskaFailure::LimitExceeded
    );
    assert_eq!(
        reader
            .read_attachment(&multi, 0xDEAD_BEEF, AttachmentReadLimits::default())
            .unwrap_err()
            .failure,
        MatroskaFailure::NotFound
    );
}

#[test]
fn ebml_reads_zlib_compressed_subtitles() {
    let zlib_mkv = repo_root().join("tests/fixtures/matroska-muxed/zlib.mkv");
    let zlib_str = zlib_mkv.to_string_lossy().into_owned();
    let port = EbmlMatroskaPort::new();

    let tracks_cell = Rc::new(RefCell::new(None));
    let tc = Rc::clone(&tracks_cell);
    port.subtitle_tracks(&zlib_str, Box::new(move |r| *tc.borrow_mut() = Some(r)));
    let tracks = tracks_cell.borrow_mut().take().unwrap().expect("tracks");
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].codec, b"ass");
    assert_eq!(tracks[1].codec, b"srt");

    let subs_cell = Rc::new(RefCell::new(None));
    let sc = Rc::clone(&subs_cell);
    port.subtitles(
        &zlib_str,
        tracks[0].track,
        Box::new(|_, _| {}),
        Box::new(move |r| *sc.borrow_mut() = Some(r)),
    );
    let subs = subs_cell
        .borrow_mut()
        .take()
        .unwrap()
        .expect("zlib ass subs");
    assert_eq!(subs.packets.len(), 6);
    assert!(
        std::str::from_utf8(&subs.packets[0].line)
            .unwrap()
            .contains("Earlier sign")
    );
}
