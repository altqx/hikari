#![forbid(unsafe_code)]

use hikari_ffms2::Ffms2VideoDecoder;
use hikari_ffms2::checks::{CHECKS, Fixtures};
use hikari_video::frame::{FramePool, VideoDecoder, VideoFrame};
use hikari_video::playback::{SessionState, VideoSession};
use hikari_video::sources::{AudioStreamInfo, VideoChapter, VideoChaptersAndStreams};
use std::path::{Path, PathBuf};
use std::time::Instant;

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

// parity: Ffms2Bridge.PassesOnTheFixtures
#[test]
fn ffms2_bridge_passes_on_the_fixtures() {
    let webm = repo_root().join("tests/fixtures/webm");
    let fixtures = Fixtures {
        generated: &webm,
        webm: &webm,
    };
    let (_, webm_check) = CHECKS
        .iter()
        .find(|(name, _)| *name == "EveryWebmFileDecodesItsFirstFrame")
        .expect("webm check exists");
    webm_check(&fixtures).expect("webm check passes");
}

// parity: WebmVideo.FramesKeyframesAndSeeksAreExact
// parity: Fixture.WebmVariableRateTimelineAndFramesAreExact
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

// parity: ShrunkFrames.MatchFramesShrunkOneByOne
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

// parity: VideoSessionMedia.SeeksAndStepsShowTheNamedFrames
// parity: VideoSessionMedia.AnUnreadableFileFails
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

// parity: GeneralPlayerTests::opensWithDurationTracksAndSeekability
// parity: GeneralPlayerTests::tracksAreListedAndSelectable
// parity: GeneralPlayerTests::seekReportsRequestedAndDeliveredFrames
// parity: GeneralPlayerTests::webmPlaysFromASeekedTime
// parity: GeneralPlayerTests::aSeekRightAfterTheLoadIsWherePlaybackStarts
// parity: GeneralPlayerTests::replacedRequestsResolveStale
// parity: GeneralPlayerTests::missingFilesFailExplicitly
// parity: GeneralPlayerTests::chaptersComeFromTheMediaHelper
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
        let delivered = session.seek_frame(24, t0).expect("seek 24");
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

fn ebml_vint_size(len: usize) -> Vec<u8> {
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

fn ebml_elem(id: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(id.len() + 4 + payload.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&ebml_vint_size(payload.len()));
    out.extend_from_slice(payload);
    out
}

fn ebml_uint(id: &[u8], v: u64) -> Vec<u8> {
    let bytes = v.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_elem(id, &bytes[start..])
}

fn ebml_float64(id: &[u8], v: f64) -> Vec<u8> {
    ebml_elem(id, &v.to_be_bytes())
}

fn ebml_read_vint(bytes: &[u8], pos: usize, mask_leading: bool) -> Option<(u64, usize, bool)> {
    let first = *bytes.get(pos)?;
    let width = first.leading_zeros() as usize + 1;
    if width > 8 || pos + width > bytes.len() {
        return None;
    }
    let mut val = if mask_leading {
        if width == 8 {
            0
        } else {
            u64::from(first & (0xff >> width))
        }
    } else {
        u64::from(first)
    };
    for &b in &bytes[pos + 1..pos + width] {
        val = (val << 8) | u64::from(b);
    }
    let unknown = mask_leading && val == (1u64 << (7 * width)) - 1;
    Some((val, pos + width, unknown))
}

fn ebml_children(bytes: &[u8]) -> Vec<(u64, &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let Some((id, next, _)) = ebml_read_vint(bytes, pos, false) else {
            break;
        };
        let Some((size, start, unknown)) = ebml_read_vint(bytes, next, true) else {
            break;
        };
        let end = if unknown {
            bytes.len()
        } else {
            start.saturating_add(size as usize).min(bytes.len())
        };
        out.push((id, &bytes[start..end]));
        pos = end;
    }
    out
}

fn pcm_audio_track(num: u64, name: &str, lang: &str) -> Vec<u8> {
    let mut audio = Vec::new();
    audio.extend(ebml_float64(&[0xb5], 48_000.0));
    audio.extend(ebml_uint(&[0x9f], 1));
    audio.extend(ebml_uint(&[0x62, 0x64], 16));

    let mut t = Vec::new();
    t.extend(ebml_uint(&[0xd7], num));
    t.extend(ebml_uint(&[0x73, 0xc5], num));
    t.extend(ebml_uint(&[0x83], 2));
    t.extend(ebml_elem(&[0x86], b"A_PCM/INT/LIT"));
    t.extend(ebml_elem(&[0x53, 0x6e], name.as_bytes()));
    t.extend(ebml_elem(&[0x22, 0xb5, 0x9c], lang.as_bytes()));
    t.extend(ebml_elem(&[0xe1], &audio));
    ebml_elem(&[0xae], &t)
}

fn chapter_atom(uid: u64, start_ns: u64, end_ns: u64, title: &str) -> Vec<u8> {
    let mut disp = Vec::new();
    disp.extend(ebml_elem(&[0x85], title.as_bytes()));
    disp.extend(ebml_elem(&[0x43, 0x7c], b"eng"));
    let mut atom = Vec::new();
    atom.extend(ebml_uint(&[0x73, 0xc4], uid));
    atom.extend(ebml_uint(&[0x91], start_ns));
    atom.extend(ebml_uint(&[0x92], end_ns));
    atom.extend(ebml_elem(&[0x80], &disp));
    ebml_elem(&[0xb6], &atom)
}

fn write_tracks_mkv_from_webm(src_webm: &Path, dst_mkv: &Path) {
    let raw = std::fs::read(src_webm).expect("read vp8-vorbis.webm");
    let top = ebml_children(&raw);
    let seg_payload = top
        .into_iter()
        .find(|(id, _)| *id == 0x1853_8067)
        .expect("segment")
        .1;

    let mut info_payload = Vec::new();
    let mut video_track_entry = Vec::new();
    let mut clusters = Vec::new();

    for (id, payload) in ebml_children(seg_payload) {
        match id {
            0x1549_a966 => info_payload = payload.to_vec(),
            0x1654_ae6b => {
                for (tid, tpayload) in ebml_children(payload) {
                    if tid == 0xae {
                        let is_video = ebml_children(tpayload)
                            .iter()
                            .any(|(cid, cp)| *cid == 0x83 && *cp == [1]);
                        if is_video {
                            video_track_entry = ebml_elem(&[0xae], tpayload);
                        }
                    }
                }
            }
            0x1f43_b675 => {
                let mut kept = Vec::new();
                for (cid, cpayload) in ebml_children(payload) {
                    if cid == 0xe7 {
                        kept.extend(ebml_elem(&[0xe7], cpayload));
                    } else if cid == 0xa3 && cpayload.first().copied() == Some(0x81) {
                        kept.extend(ebml_elem(&[0xa3], cpayload));
                    }
                }
                clusters.push(kept);
            }
            _ => {}
        }
    }
    assert!(!video_track_entry.is_empty(), "video track in webm");
    assert!(!clusters.is_empty(), "clusters in webm");

    let silence = vec![0u8; 1920];
    for track_num in [2u8, 3u8] {
        let mut sb = Vec::with_capacity(4 + silence.len());
        sb.push(0x80 | track_num);
        sb.extend_from_slice(&0i16.to_be_bytes());
        sb.push(0x80);
        sb.extend_from_slice(&silence);
        clusters[0].extend(ebml_elem(&[0xa3], &sb));
    }

    let mut hdr = Vec::new();
    hdr.extend(ebml_uint(&[0x42, 0x86], 1));
    hdr.extend(ebml_uint(&[0x42, 0xf7], 1));
    hdr.extend(ebml_uint(&[0x42, 0xf2], 4));
    hdr.extend(ebml_uint(&[0x42, 0xf3], 8));
    hdr.extend(ebml_elem(&[0x42, 0x82], b"matroska"));
    hdr.extend(ebml_uint(&[0x42, 0x87], 4));
    hdr.extend(ebml_uint(&[0x42, 0x85], 2));

    let mut tracks_payload = Vec::new();
    tracks_payload.extend(video_track_entry);
    tracks_payload.extend(pcm_audio_track(2, "Main", "eng"));
    tracks_payload.extend(pcm_audio_track(3, "Commentary", "jpn"));

    let mut edition = Vec::new();
    edition.extend(ebml_uint(&[0x45, 0xbc], 1));
    edition.extend(chapter_atom(10, 0, 1_000_000_000, "Opening"));
    edition.extend(chapter_atom(11, 1_000_000_000, 2_000_000_000, "Second"));
    let chapters_elem = ebml_elem(
        &[0x10, 0x43, 0xa7, 0x70],
        &ebml_elem(&[0x45, 0xb9], &edition),
    );

    let mut seg = Vec::new();
    seg.extend(ebml_elem(&[0x15, 0x49, 0xa9, 0x66], &info_payload));
    seg.extend(ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &tracks_payload));
    seg.extend(chapters_elem);
    for c in clusters {
        seg.extend(ebml_elem(&[0x1f, 0x43, 0xb6, 0x75], &c));
    }

    let mut out = ebml_elem(&[0x1a, 0x45, 0xdf, 0xa3], &hdr);
    out.extend(ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg));
    std::fs::write(dst_mkv, out).expect("write tracks.mkv");
}

// parity: ShellTest::chaptersAndStreamsOfTheVideo
#[test]
fn chapters_and_streams_of_the_video() {
    use hikari_ffms2::media::{Indexer, TrackText, chapters};

    let tmp_dir =
        std::env::temp_dir().join(format!("hikari-tracks-chapters-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("create tmp dir");
    let path = tmp_dir.join("tracks.mkv");
    write_tracks_mkv_from_webm(&webm_fixture("vp8-vorbis.webm"), &path);
    let path_bytes = path.to_string_lossy().as_bytes().to_vec();

    let indexer = Indexer::open(&path_bytes).expect("open tracks.mkv indexer");
    let mut audio_streams = Vec::new();
    for track in 0..indexer.track_count() {
        if indexer.track_type(track) == 1 {
            let name = indexer
                .text(track, TrackText::Name)
                .map(|b| String::from_utf8_lossy(&b).into_owned());
            let language = indexer
                .text(track, TrackText::Language)
                .map(|b| String::from_utf8_lossy(&b).into_owned());
            let codec = indexer
                .text(track, TrackText::Codec)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            audio_streams.push((
                track,
                AudioStreamInfo {
                    has_name: name.as_ref().is_some_and(|s| !s.is_empty()),
                    name: name.unwrap_or_default(),
                    has_language: language.as_ref().is_some_and(|s| !s.is_empty()),
                    language: language.unwrap_or_default(),
                    codec,
                },
            ));
        }
    }

    let mut found_chapters = Vec::new();
    chapters(&path_bytes, |start_us, end_us, title| {
        found_chapters.push(VideoChapter {
            start_ms: (start_us / 1_000) as i32,
            end_ms: (end_us / 1_000) as i32,
            title: String::from_utf8_lossy(title).into_owned(),
        });
        true
    })
    .expect("read chapters from tracks.mkv");

    let mut menu = VideoChaptersAndStreams::from_metadata(found_chapters, audio_streams, "eng");
    assert_eq!(menu.chapter_count(), 2);
    assert!(menu.chapters_enabled());
    assert_eq!(menu.stream_count(), 2);
    assert!(menu.streams_enabled());

    let t0 = Instant::now();
    let dec = Ffms2VideoDecoder::open(&path, 1).expect("open tracks.mkv decoder");
    let mut session = VideoSession::new(t0);
    session.set_audio_track(menu.active_audio_track_index());
    session.open_decoder(Box::new(dec), t0).expect("open video");

    let at_zero = session.seek_frame(0, t0).expect("seek frame 0");
    assert_eq!(at_zero.frame.index, 0);
    let now_ms = (session.frame_start_us(0).unwrap_or(0) / 1_000) as i32;
    let rows = menu.chapters_at_ms(now_ms);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].label, "Opening");
    assert_eq!(rows[0].time, "0:00:00.00");
    assert!(rows[0].checked);
    assert_eq!(rows[1].label, "Second");
    assert_eq!(rows[1].time, "0:00:01.00");
    assert!(!rows[1].checked);

    let chap1_ms = menu.select_chapter(1).expect("chapter 1");
    let target_frame = session
        .frame_at_us(i64::from(chap1_ms) * 1_000)
        .expect("frame at chapter 1");
    let chap1_idx = session
        .seek_frame(target_frame, t0)
        .expect("seek chap 1")
        .frame
        .index;
    assert_eq!(chap1_idx, 24);
    let rows_at_24 =
        menu.chapters_at_ms((session.frame_start_us(chap1_idx).unwrap_or(0) / 1_000) as i32);
    assert!(!rows_at_24[0].checked);
    assert!(rows_at_24[1].checked);

    let starts_ms = menu.chapter_starts_ms();
    let cur_ms_24 = (session.frame_start_us(chap1_idx).unwrap_or(0) / 1_000) as i32;
    let prev_ms = menu
        .step_chapter(cur_ms_24, false)
        .expect("M seeks to previous chapter");
    let prev_frame = session
        .frame_at_us(i64::from(prev_ms) * 1_000)
        .expect("frame at prev chapter");
    let prev_idx = session
        .seek_frame(prev_frame, t0)
        .expect("seek prev")
        .frame
        .index;
    assert_eq!(prev_idx, 0);
    assert_eq!(session.current_chapter_index(&starts_ms), Some(0));

    let cur_ms_0 = (session.frame_start_us(prev_idx).unwrap_or(0) / 1_000) as i32;
    let next_ms = menu
        .step_chapter(cur_ms_0, true)
        .expect("N seeks to next chapter");
    let next_frame = session
        .frame_at_us(i64::from(next_ms) * 1_000)
        .expect("frame at next chapter");
    let next_idx = session
        .seek_frame(next_frame, t0)
        .expect("seek next")
        .frame
        .index;
    assert_eq!(next_idx, 24);
    assert_eq!(session.current_chapter_index(&starts_ms), Some(1));

    let streams = menu.streams();
    assert_eq!(streams[0].label, "A: Main [eng] (pcm_s16le)");
    assert!(streams[0].checked);
    assert_eq!(streams[1].label, "A: Commentary [jpn] (pcm_s16le)");
    assert!(!streams[1].checked);

    assert!(menu.select_stream(1));
    assert_eq!(menu.active_audio(), 1);
    session.set_audio_track(menu.active_audio_track_index());
    assert!(menu.streams()[1].checked);
    assert!(!menu.streams()[0].checked);
    assert_eq!(session.audio_track(), Some(streams[1].track_index));

    assert!(session.play(t0));
    assert!(menu.select_stream(0));
    assert_eq!(menu.active_audio(), 0);
    session.set_audio_track(menu.active_audio_track_index());
    assert_eq!(session.audio_track(), Some(streams[0].track_index));
    session.pause(t0);
    assert!(!session.is_playing());

    let back_to_zero = session.seek_frame(0, t0).expect("seek frame 0 again");
    assert_eq!(back_to_zero.frame.index, 0);
    let context_streams = menu.streams();
    let context_chapters = menu.chapters_at_ms(0);
    assert_eq!(context_streams[0].label, "A: Main [eng] (pcm_s16le)");
    assert_eq!(context_streams[1].label, "A: Commentary [jpn] (pcm_s16le)");
    assert!(context_streams[0].checked);
    assert!(!context_streams[1].checked);
    assert_eq!(context_chapters[1].label, "Second");
    assert_eq!(context_chapters[1].time, "0:00:01.00");
    assert!(context_chapters[0].checked);
    assert!(!context_chapters[1].checked);
    drop(session);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
