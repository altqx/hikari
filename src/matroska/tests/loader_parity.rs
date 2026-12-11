use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use hikari_ass::{SaveOptions, encode_ass};
use hikari_matroska::port::{
    AttachmentsCallback, ProgressCallback, SubtitlesCallback, TracksCallback,
};
use hikari_matroska::{
    AegisubFrameTimes, AttachmentReadLimits, MatroskaError, MatroskaFailure, MatroskaLoadHooks,
    MatroskaLoadState, MatroskaLoaded, MatroskaPacket, MatroskaPort, MatroskaSubtitleLoad,
    MatroskaSubtitles, MatroskaTrack, TimecodesRules, fonts_from_mkv_enabled, is_mkv_extension,
    matroska_subtitle_path, offered_tracks, parse_timecodes, subtitles_from_mkv_enabled,
};
use hikari_subtitle::SubtitleFormat;

#[derive(Default)]
struct FakePortState {
    tracks: Option<TracksCallback>,
    progress: Option<ProgressCallback>,
    read: Option<SubtitlesCallback>,
    calls: Vec<String>,
    cancels: usize,
}

#[derive(Default)]
struct FakePort {
    state: RefCell<FakePortState>,
}

impl MatroskaPort for FakePort {
    fn subtitle_tracks(&self, path: &str, done: TracksCallback) {
        let mut st = self.state.borrow_mut();
        st.calls.push(format!("tracks {path}"));
        st.tracks = Some(done);
    }

    fn subtitles(
        &self,
        path: &str,
        track: i32,
        progress: ProgressCallback,
        done: SubtitlesCallback,
    ) {
        let mut st = self.state.borrow_mut();
        st.calls.push(format!("subtitles {path} {track}"));
        st.progress = Some(progress);
        st.read = Some(done);
    }

    fn attachments(&self, path: &str, _limits: AttachmentReadLimits, _done: AttachmentsCallback) {
        self.state
            .borrow_mut()
            .calls
            .push(format!("attachments {path}"));
    }

    fn cancel(&self) {
        let (tracks, read) = {
            let mut st = self.state.borrow_mut();
            st.cancels += 1;
            (st.tracks.take(), st.read.take())
        };
        let cancelled = MatroskaError::new(MatroskaFailure::Cancelled, "");
        if let Some(t) = tracks {
            t(Err(cancelled.clone()));
        }
        if let Some(r) = read {
            r(Err(cancelled));
        }
    }
}

#[derive(Default)]
struct Recorder {
    events: Vec<String>,
    labels: Vec<Vec<u8>>,
    percents: Vec<i32>,
    loaded: Option<MatroskaLoaded>,
    ended: Option<MatroskaFailure>,
}

fn recorder_hooks(rec: &Rc<RefCell<Recorder>>) -> MatroskaLoadHooks {
    let r1 = Rc::clone(rec);
    let r2 = Rc::clone(rec);
    let r3 = Rc::clone(rec);
    let r4 = Rc::clone(rec);
    let r5 = Rc::clone(rec);
    let r6 = Rc::clone(rec);
    let r7 = Rc::clone(rec);
    MatroskaLoadHooks {
        cannot_open: Some(Box::new(move |e| {
            r1.borrow_mut().events.push(format!("cannotOpen {e}"));
        })),
        no_tracks: Some(Box::new(move || {
            r2.borrow_mut().events.push("noTracks".into());
        })),
        choose_track: Some(Box::new(move |l| {
            let mut rec = r3.borrow_mut();
            rec.labels = l.to_vec();
            rec.events.push("choose".into());
        })),
        reading: Some(Box::new(move || {
            r4.borrow_mut().events.push("reading".into());
        })),
        progress: Some(Box::new(move |p| {
            r5.borrow_mut().percents.push(p);
        })),
        loaded: Some(Box::new(move |l| {
            let mut rec = r6.borrow_mut();
            rec.events.push("loaded".into());
            rec.loaded = Some(l);
        })),
        ended: Some(Box::new(move |f| {
            let mut rec = r7.borrow_mut();
            rec.events.push(ended_tag(f));
            rec.ended = Some(f);
        })),
    }
}

fn ended_tag(f: MatroskaFailure) -> String {
    format!("ended {f:?}")
}

fn fixture_tracks() -> Vec<MatroskaTrack> {
    vec![
        MatroskaTrack {
            track: 0,
            name: b"Signs".to_vec(),
            language: b"eng".to_vec(),
            codec: b"ass".to_vec(),
        },
        MatroskaTrack {
            track: 1,
            name: Vec::new(),
            language: b"jpn".to_vec(),
            codec: b"ass".to_vec(),
        },
        MatroskaTrack {
            track: 2,
            name: b"Full".to_vec(),
            language: b"eng".to_vec(),
            codec: b"srt".to_vec(),
        },
        MatroskaTrack {
            track: 3,
            name: Vec::new(),
            language: b"eng".to_vec(),
            codec: b"text".to_vec(),
        },
        MatroskaTrack {
            track: 4,
            name: b"Bitmap".to_vec(),
            language: b"eng".to_vec(),
            codec: b"pgssub".to_vec(),
        },
        MatroskaTrack {
            track: 5,
            name: b"Web".to_vec(),
            language: b"fre".to_vec(),
            codec: Vec::new(),
        },
    ]
}

// parity: MatroskaTracks.OfferedTracksAndTheirLabels
#[test]
fn offered_tracks_and_their_labels() {
    let mut tracks = fixture_tracks();
    tracks.push(MatroskaTrack {
        track: 7,
        name: b"Sub".to_vec(),
        language: b"pol".to_vec(),
        codec: b"subrip".to_vec(),
    });
    tracks.push(MatroskaTrack {
        track: 8,
        name: b"X".to_vec(),
        language: b"eng".to_vec(),
        codec: b"ssa".to_vec(),
    });
    tracks.push(MatroskaTrack {
        track: 9,
        name: vec![0xFF],
        language: vec![0xFE],
        codec: b"text".to_vec(),
    });
    let offered = offered_tracks(&tracks);
    let labels: Vec<&[u8]> = offered.iter().map(|o| o.label.as_slice()).collect();
    assert_eq!(
        labels,
        vec![
            &b"0 Signs (eng, ass)"[..],
            &b"1  (jpn, ass)"[..],
            &b"2 Full (eng, srt)"[..],
            &b"3  (eng, text)"[..],
            &b"7 Sub (pol, subrip)"[..],
            &b"8 X (eng, ssa)"[..],
            &b"9  (, text)"[..],
        ]
    );
    assert_eq!(offered[2].track, 2);
    assert_eq!(offered[2].codec, b"srt");
}

// parity: MatroskaChecks.MenuAndCollectorChecks
#[test]
fn menu_and_collector_checks() {
    assert!(subtitles_from_mkv_enabled("a.mkv"));
    assert!(subtitles_from_mkv_enabled("a.ogm"));
    assert!(subtitles_from_mkv_enabled("a.MKV"));
    assert!(subtitles_from_mkv_enabled("a.Ogm"));
    assert!(!subtitles_from_mkv_enabled("a.mkv.mp4"));
    assert!(!subtitles_from_mkv_enabled("a.mp4"));
    assert!(!subtitles_from_mkv_enabled(""));
    assert!(fonts_from_mkv_enabled("/v/A.MKV"));
    assert!(!fonts_from_mkv_enabled("/v/a.ogm"));
    assert!(is_mkv_extension("/v/a.Mkv"));
    assert!(is_mkv_extension("mkv"));
    assert!(!is_mkv_extension(""));
    assert!(!is_mkv_extension("/v/a.mkv.mp4"));
}

// parity: MatroskaChecks.SubtitlePathBesideTheVideo
#[test]
fn subtitle_path_beside_the_video() {
    assert_eq!(
        matroska_subtitle_path("/v/ep 01.mkv", SubtitleFormat::Ass),
        "/v/ep 01.ass"
    );
    assert_eq!(
        matroska_subtitle_path("/v/ep.01.mkv", SubtitleFormat::Srt),
        "/v/ep.01.srt"
    );
    assert_eq!(matroska_subtitle_path("noext", SubtitleFormat::Ass), ".ass");
}

// parity: MatroskaSubtitleLoad.SeveralTracksAskThenReadTheChosenOne
#[test]
fn several_tracks_ask_then_read_the_chosen_one() {
    let port = Rc::new(FakePort::default());
    let rec = Rc::new(RefCell::new(Recorder::default()));
    let load = MatroskaSubtitleLoad::new(Rc::clone(&port), recorder_hooks(&rec));

    load.start("/v/ep.mkv");
    assert_eq!(load.state(), MatroskaLoadState::Listing);
    let cb = port.state.borrow_mut().tracks.take().unwrap();
    cb(Ok(fixture_tracks()));

    assert_eq!(load.state(), MatroskaLoadState::Choosing);
    assert_eq!(
        rec.borrow().labels,
        vec![
            b"0 Signs (eng, ass)".to_vec(),
            b"1  (jpn, ass)".to_vec(),
            b"2 Full (eng, srt)".to_vec(),
            b"3  (eng, text)".to_vec(),
        ]
    );

    load.choose(2);
    assert_eq!(
        port.state.borrow().calls.last().unwrap(),
        "subtitles /v/ep.mkv 2"
    );

    {
        let mut p = port.state.borrow_mut();
        let prog = p.progress.as_mut().unwrap();
        prog(500, 2000);
        prog(1999, 2000);
        prog(1001, i64::MIN);
        prog(5, 0);
    }
    assert_eq!(rec.borrow().percents, vec![25, 99, 0, 0]);

    let done = port.state.borrow_mut().read.take().unwrap();
    done(Ok(MatroskaSubtitles {
        codec_private: Vec::new(),
        packets: vec![
            MatroskaPacket {
                start: 1001,
                duration: 1499,
                line: b"Line one\nLine two".to_vec(),
            },
            MatroskaPacket {
                start: 0,
                duration: 0,
                line: b"At zero".to_vec(),
            },
        ],
    }));

    assert_eq!(rec.borrow().events, vec!["choose", "reading", "loaded"]);
    let loaded = rec.borrow().loaded.clone().unwrap();
    assert_eq!(loaded.track, 2);
    assert_eq!(loaded.label, b"2 Full (eng, srt)");
    assert_eq!(loaded.document.parts().format, SubtitleFormat::Srt);
    assert_eq!(loaded.subtitle_path, "/v/ep.srt");
    let lines: Vec<_> = loaded.document.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"Line one\\NLine two");
    assert_eq!(load.state(), MatroskaLoadState::Idle);
}

// parity: MatroskaSubtitleLoad.OneTrackIsReadWithoutAsking
#[test]
fn one_track_is_read_without_asking() {
    let port = Rc::new(FakePort::default());
    let rec = Rc::new(RefCell::new(Recorder::default()));
    let load = MatroskaSubtitleLoad::new(Rc::clone(&port), recorder_hooks(&rec));

    load.start("/v/one.mkv");
    let cb = port.state.borrow_mut().tracks.take().unwrap();
    cb(Ok(vec![
        MatroskaTrack {
            track: 0,
            name: Vec::new(),
            language: b"eng".to_vec(),
            codec: b"pgssub".to_vec(),
        },
        MatroskaTrack {
            track: 1,
            name: b"Signs".to_vec(),
            language: b"eng".to_vec(),
            codec: b"ass".to_vec(),
        },
    ]));
    assert_eq!(
        port.state.borrow().calls.last().unwrap(),
        "subtitles /v/one.mkv 1"
    );

    let done = port.state.borrow_mut().read.take().unwrap();
    done(Ok(MatroskaSubtitles {
        codec_private: b"[Script Info]\r\nTitle: t\r\n".to_vec(),
        packets: vec![MatroskaPacket {
            start: 1234,
            duration: 2000,
            line: b"0,0,Default,,0,0,0,,Hello".to_vec(),
        }],
    }));

    assert_eq!(rec.borrow().events, vec!["reading", "loaded"]);
    let loaded = rec.borrow().loaded.clone().unwrap();
    assert_eq!(loaded.subtitle_path, "/v/one.ass");
    let out =
        String::from_utf8(encode_ass(loaded.document.parts(), SaveOptions::default())).unwrap();
    assert!(
        out.contains("Title: t\r\nYCbCr Matrix: TV.601\r\n"),
        "{out}"
    );
    assert!(
        out.contains("Dialogue: 0,0:00:01.23,0:00:03.23,Default,,0,0,0,,Hello\r\n"),
        "{out}"
    );
}

// parity: MatroskaSubtitleLoad.NoTracksAndFilesThatCannotBeOpened
#[test]
fn no_tracks_and_files_that_cannot_be_opened() {
    let port = Rc::new(FakePort::default());
    let rec = Rc::new(RefCell::new(Recorder::default()));
    let load = MatroskaSubtitleLoad::new(Rc::clone(&port), recorder_hooks(&rec));

    load.start("/v/none.mkv");
    port.state.borrow_mut().tracks.take().unwrap()(Ok(vec![
        MatroskaTrack {
            track: 0,
            name: Vec::new(),
            language: b"eng".to_vec(),
            codec: b"pgssub".to_vec(),
        },
        MatroskaTrack {
            track: 1,
            name: Vec::new(),
            language: b"eng".to_vec(),
            codec: Vec::new(),
        },
    ]));
    assert_eq!(
        rec.borrow().events,
        vec!["noTracks".into(), ended_tag(MatroskaFailure::Failed)]
    );

    rec.borrow_mut().events.clear();
    load.start("/v/bad.mkv");
    port.state.borrow_mut().tracks.take().unwrap()(Err(MatroskaError::new(
        MatroskaFailure::CannotOpen,
        "Can't open '/v/bad.mkv'",
    )));
    assert_eq!(
        rec.borrow().events,
        vec![
            "cannotOpen Can't open '/v/bad.mkv'".into(),
            ended_tag(MatroskaFailure::CannotOpen)
        ]
    );

    rec.borrow_mut().events.clear();
    load.start("/v/lost.mkv");
    port.state.borrow_mut().tracks.take().unwrap()(Err(MatroskaError::new(
        MatroskaFailure::HelperLost,
        "",
    )));
    assert_eq!(
        rec.borrow().events,
        vec![ended_tag(MatroskaFailure::HelperLost)]
    );
    assert!(rec.borrow().loaded.is_none());
}

// parity: MatroskaSubtitleLoad.CancelAndLossLoadNothing
#[test]
fn cancel_and_loss_load_nothing() {
    let port = Rc::new(FakePort::default());
    let rec = Rc::new(RefCell::new(Recorder::default()));
    let load = MatroskaSubtitleLoad::new(Rc::clone(&port), recorder_hooks(&rec));

    load.start("/v/ep.mkv");
    port.state.borrow_mut().tracks.take().unwrap()(Ok(fixture_tracks()));
    load.cancel();
    assert_eq!(port.state.borrow().cancels, 0);
    assert_eq!(
        rec.borrow().events,
        vec!["choose".into(), ended_tag(MatroskaFailure::Cancelled)]
    );
    load.choose(0);
    assert_eq!(port.state.borrow().calls.len(), 1);

    rec.borrow_mut().events.clear();
    load.start("/v/ep.mkv");
    port.state.borrow_mut().tracks.take().unwrap()(Ok(fixture_tracks()));
    load.choose(0);
    let late = port.state.borrow_mut().read.take().unwrap();
    load.cancel();
    assert_eq!(port.state.borrow().cancels, 1);
    assert_eq!(
        rec.borrow().events,
        vec![
            "choose".into(),
            "reading".into(),
            ended_tag(MatroskaFailure::Cancelled)
        ]
    );
    late(Ok(MatroskaSubtitles::default()));
    assert!(rec.borrow().loaded.is_none());

    rec.borrow_mut().events.clear();
    load.start("/v/ep.mkv");
    load.cancel();
    assert_eq!(
        rec.borrow().events,
        vec![ended_tag(MatroskaFailure::Cancelled)]
    );

    rec.borrow_mut().events.clear();
    load.start("/v/ep.mkv");
    let tracks_cb = port.state.borrow_mut().tracks.take().unwrap();
    tracks_cb(Ok(vec![MatroskaTrack {
        track: 2,
        name: Vec::new(),
        language: b"eng".to_vec(),
        codec: b"srt".to_vec(),
    }]));
    let read_cb = port.state.borrow_mut().read.take().unwrap();
    read_cb(Err(MatroskaError::new(MatroskaFailure::HelperLost, "")));
    assert_eq!(
        rec.borrow().events,
        vec!["reading".into(), ended_tag(MatroskaFailure::HelperLost)]
    );
    assert!(rec.borrow().loaded.is_none());

    rec.borrow_mut().events.clear();
    load.start("/v/a.mkv");
    let first = port.state.borrow_mut().tracks.take().unwrap();
    load.start("/v/b.mkv");
    first(Ok(fixture_tracks()));
    assert!(rec.borrow().events.is_empty());
}

fn timecodes_fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/timecodes")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {path:?}: {e}"))
}

// parity: MuxedByMkvmerge.FramesStartWhereMkvmergePutThem
#[test]
fn frames_start_where_mkvmerge_put_them() {
    let cases = [
        ("v1-gaps", 40usize),
        ("v1-aegisub", 40usize),
        ("v2-fractions", 8usize),
        ("v4-unsorted", 8usize),
    ];
    for (name, frames) in cases {
        let muxed_text = timecodes_fixture(&format!("{name}.mkvmerge.txt"));
        let muxed = parse_timecodes(&muxed_text, TimecodesRules::default()).unwrap();
        assert!(muxed.starts_ms.len() > frames, "{name}");

        let input_text = timecodes_fixture(&format!("{name}.txt"));
        let parsed = parse_timecodes(&input_text, TimecodesRules::default()).unwrap();
        let times = AegisubFrameTimes::from_timecodes(&parsed);
        let ours: Vec<i64> = (0..frames).map(|f| times.start_of(f as i64)).collect();
        assert_eq!(ours, muxed.starts_ms[..frames], "mismatch for {name}");
    }
}
