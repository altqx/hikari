use hikari_ffms2::{Ffms2DecoderFactory, Ffms2VideoDecoder};
use hikari_video::frame::{FramePool, VideoDecoder, VideoDecoderFactory, VideoFrame};
use hikari_video::playback::{SessionState, VideoSession};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn webm_fixture(name: &str) -> PathBuf {
    repo_root().join("tests/fixtures/webm").join(name)
}

fn luma_barcode(frame: &VideoFrame) -> i32 {
    let cpu = frame.as_cpu_planes().expect("cpu planes");
    let y_plane = cpu.planes[0].as_ref().expect("luma plane");
    let width = frame.width as usize;
    let height = frame.height as usize;
    let mut value = 0i32;
    for by in 0..4usize {
        for bx in 0..4usize {
            let x = (2 * bx + 1) * width / 8;
            let y = (2 * by + 1) * height / 8;
            let luma = y_plane.bytes[y * y_plane.stride + x];
            if luma > 128 {
                value |= 1 << (by * 4 + bx);
            }
        }
    }
    value
}

fn bgra_barcode(pixels: &[u8], width: usize, height: usize) -> i32 {
    let stride = width * 4;
    let mut value = 0i32;
    for by in 0..4usize {
        for bx in 0..4usize {
            let x = (2 * bx + 1) * width / 8;
            let y = (2 * by + 1) * height / 8;
            let at = y * stride + x * 4;
            let luma =
                (i32::from(pixels[at]) + i32::from(pixels[at + 1]) + i32::from(pixels[at + 2])) / 3;
            if luma > 128 {
                value |= 1 << (by * 4 + bx);
            }
        }
    }
    value
}

#[test]
fn webm_video_frames_keyframes_and_seeks_are_exact() {
    let samples: &[(&str, &[i64])] = &[
        ("vp8-vorbis.webm", &[0, 12, 24, 36]),
        ("vp9-opus.webm", &[0, 12, 24, 36]),
        ("av1-opus.webm", &[0, 12, 24, 32, 44]),
        ("vp9-alpha.webm", &[0, 12, 24, 36]),
    ];
    for &(name, want_keyframes) in samples {
        let path = webm_fixture(name);
        let mut dec =
            Ffms2VideoDecoder::open(&path, 1).unwrap_or_else(|e| panic!("open {name}: {e:?}"));
        let meta = dec.metadata();
        assert_eq!((meta.width, meta.height), (128, 96), "{name}");
        assert_eq!(meta.frame_count, 48, "{name}");
        assert_eq!(dec.keyframes(), want_keyframes, "{name}");

        let mut pool = FramePool::new(4);
        for index in [0i64, 1, 12, 23, 47, 5, 0] {
            let frame = dec
                .decode_frame(index, &mut pool)
                .unwrap_or_else(|e| panic!("{name} frame {index}: {e:?}"));
            assert_eq!(frame.index, index, "{name}");
            assert_eq!(luma_barcode(&frame), index as i32, "{name} barcode {index}");
            pool.recycle_frame(frame);
        }
    }

    let mut vfr = Ffms2VideoDecoder::open(&webm_fixture("vp9-vfr.webm"), 1).expect("open vfr");
    assert_eq!(vfr.metadata().frame_count, 48);
    for i in 1..48i64 {
        let dt = vfr.timecodes().ms_at_frame(i).expect("pts")
            - vfr.timecodes().ms_at_frame(i - 1).expect("prev pts");
        assert_eq!(dt, 30 + 20 * ((i - 1) % 3), "vfr interval {i}");
    }
    let mut pool = FramePool::new(4);
    for index in [0i64, 1, 12, 23, 47, 5, 0] {
        let frame = vfr.decode_frame(index, &mut pool).expect("vfr frame");
        assert_eq!(luma_barcode(&frame), index as i32, "vfr barcode {index}");
        pool.recycle_frame(frame);
    }
}

#[test]
fn shrunk_frames_match_dimensions_and_stride() {
    let path = webm_fixture("vp9-opus.webm");
    let mut dec = Ffms2VideoDecoder::open(&path, 1).expect("open vp9-opus.webm");
    let shrunk = dec.shrunk_frames(0, 10, 2, 64).expect("shrunk");
    assert_eq!(shrunk.len(), 6);
    for (idx, sf) in shrunk.iter().enumerate() {
        let expected_frame = (idx * 2) as i64;
        assert_eq!(sf.index, expected_frame);
        assert!(sf.width.max(sf.height) <= 64);
        assert_eq!(sf.bgra.len(), (sf.width * sf.height * 4) as usize);
        assert_eq!(
            bgra_barcode(&sf.bgra, sf.width as usize, sf.height as usize),
            expected_frame as i32
        );
    }
}

#[test]
fn video_session_media_seeks_steps_and_unreadable_file() {
    let now = Instant::now();
    assert!(Ffms2VideoDecoder::open(Path::new("/nonexistent/missing_video.mkv"), 1).is_err());

    let path = webm_fixture("vp9-opus.webm");
    let dec = Ffms2VideoDecoder::open(&path, 1).expect("open vp9-opus.webm");
    let mut session = VideoSession::new(now);
    session.open_decoder(Box::new(dec), now).expect("open");
    assert_eq!(session.state(), SessionState::Ready);
    assert_eq!(session.current_frame(), 0);
    assert_eq!(
        luma_barcode(&session.current_presented().expect("frame 0").frame),
        0
    );

    session.step_frames(1, now).expect("step 1");
    assert_eq!(session.current_frame(), 1);
    assert_eq!(
        luma_barcode(&session.current_presented().expect("frame 1").frame),
        1
    );

    let last = session.frame_count() - 1;
    session.seek_frame(last, now).expect("seek last");
    assert_eq!(session.current_frame(), last);
    assert_eq!(
        luma_barcode(&session.current_presented().expect("last frame").frame),
        last as i32
    );

    session.seek_frame(12, now).expect("seek 12");
    assert_eq!(
        luma_barcode(&session.current_presented().expect("frame 12").frame),
        12
    );
}

#[test]
fn general_player_ffms2_playback_contract() {
    use hikari_ffms2::media::{Indexer, chapters};
    use std::time::Duration;

    let missing_err = match Ffms2VideoDecoder::open(Path::new("/nonexistent/no-such-file.mkv"), 1) {
        Ok(_) => panic!("missing file must fail"),
        Err(e) => e,
    };
    assert!(!missing_err.to_string().is_empty());

    let path = webm_fixture("vp9-opus.webm");
    let path_bytes = path.to_string_lossy().into_owned().into_bytes();
    let indexer = Indexer::open(&path_bytes).expect("open indexer");
    let mut video_tracks = Vec::new();
    let mut audio_tracks = Vec::new();
    for track in 0..indexer.track_count() {
        match indexer.track_type(track) {
            0 => video_tracks.push(track),
            1 => audio_tracks.push(track),
            _ => {}
        }
    }
    assert_eq!(video_tracks.len(), 1);
    assert_eq!(audio_tracks.len(), 1);

    let mut found_chapters = Vec::new();
    chapters(&path_bytes, |s, e, title| {
        found_chapters.push((s, e, String::from_utf8_lossy(title).into_owned()));
        true
    })
    .expect("chapters on plain webm");
    assert!(found_chapters.is_empty());
    assert!(chapters(b"/nonexistent/no-such-file.mkv", |_, _, _| true).is_err());

    let t0 = Instant::now();
    for name in ["vp8-vorbis.webm", "vp9-opus.webm", "vp9-vfr.webm"] {
        let dec = Ffms2VideoDecoder::open(&webm_fixture(name), 1).expect("open webm");
        let meta = dec.metadata();
        assert!(meta.duration_ms > 1_500, "{name} duration");
        assert_eq!(meta.frame_count, 48, "{name}");

        let mut session = VideoSession::new(t0);
        session.set_audio_track(audio_tracks.first().copied());
        assert_eq!(session.audio_track(), Some(audio_tracks[0]));
        session.open_decoder(Box::new(dec), t0).expect("open");

        let seek_gen_old = session.seek_generation();
        session.seek_frame(24, t0).expect("seek 24");
        let delivered = session.current_presented().expect("frame 24");
        assert_eq!(delivered.frame.index, 24);
        assert_eq!(luma_barcode(&delivered.frame), 24);

        let stale_frame = delivered.frame.clone();
        assert!(!session.accept_paused_result(seek_gen_old, stale_frame, None));

        assert!(session.play(t0));
        let d = session
            .on_vsync(t0 + Duration::from_millis(250))
            .expect("vsync")
            .expect("decision");
        assert!(d.target_frame > 24 && d.target_frame < 48, "{name}: {d:?}");
        assert_eq!(
            luma_barcode(&session.current_presented().expect("playing").frame),
            d.target_frame as i32
        );
    }
}

#[test]
fn an_index_file_is_reused_only_while_it_fits_the_video() {
    let folder = std::env::temp_dir().join(format!("hikari-index-{}", std::process::id()));
    fs::create_dir_all(&folder).expect("folder");
    let video = folder.join("video.webm");
    fs::copy(webm_fixture("vp9-opus.webm"), &video).expect("copy");
    let index = folder.join("video.ffindex");
    let named = index.clone();
    let name: hikari_ffms2::IndexFileOf = Arc::new(move |_, _| named.clone());
    let set_time = |file: &Path, time: SystemTime| {
        File::options()
            .write(true)
            .open(file)
            .and_then(|f| f.set_modified(time))
            .expect("set time");
    };
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_hikari-media-helper"));
    let decoders = Ffms2DecoderFactory::new(1, Some(helper.clone()), Some(name));
    let times = || {
        let opened = decoders.open(&video).expect("open");
        assert_eq!(opened.index().expect("its index").file(), index);
        opened.timecodes().clone()
    };
    let written = || {
        fs::metadata(&index)
            .and_then(|m| m.modified())
            .expect("index")
    };
    let expected = Ffms2VideoDecoder::open(&video, 1)
        .expect("open")
        .timecodes()
        .clone();
    let (long_ago, later) = (
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000),
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_100_000_000),
    );

    set_time(&video, long_ago);
    assert_eq!(times(), expected);
    set_time(&index, later);
    assert_eq!(times(), expected);
    assert_eq!(
        written(),
        later,
        "a fitting index is read, not written again"
    );

    set_time(&video, later + Duration::from_secs(1));
    assert_eq!(times(), expected);
    assert_ne!(
        written(),
        later,
        "an index older than the video is replaced"
    );

    fs::remove_file(&index).expect("remove");
    let other = webm_fixture("vp9-vfr.webm");
    decoders.open(&other).expect("other video");
    assert_eq!(times(), expected, "another video's index is not used");

    let without_a_folder = Ffms2DecoderFactory::new(1, Some(helper), None);
    let opened = without_a_folder.open(&video).expect("open");
    assert_eq!(opened.timecodes(), &expected);
    let temporary = opened.index().expect("its index").file().to_path_buf();
    assert!(temporary.exists());
    drop(opened);
    assert!(!temporary.exists());
    fs::remove_dir_all(&folder).expect("clean up");
}
