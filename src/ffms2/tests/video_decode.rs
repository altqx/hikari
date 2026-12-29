#[path = "../../media-protocol/tests/media_fixtures/mod.rs"]
#[allow(dead_code)]
mod media_fixtures;

use hikari_ffms2::{Ffms2DecoderFactory, Ffms2VideoDecoder};
use hikari_video::frame::{FramePool, VideoDecoder, VideoDecoderFactory, VideoFrame};
use hikari_video::playback::{SessionState, VideoSession};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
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
        session.open_decoder(Box::new(dec), t0).expect("open");

        session.seek_frame(24, t0).expect("seek 24");
        let delivered = session.current_presented().expect("frame 24");
        assert_eq!(delivered.frame.index, 24);
        assert_eq!(luma_barcode(&delivered.frame), 24);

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

fn limited_range_colour_error(
    bgra: &[u8],
    (width, height, stride): (u32, u32, usize),
    kr: f64,
    kb: f64,
) -> i32 {
    const PATCHES: [[i32; 3]; 4] = [[180, 60, 200], [81, 90, 240], [145, 54, 34], [41, 240, 110]];
    let (width, height) = (width as usize, height as usize);
    let mut worst = 0;
    for (quarter, [luma, cb, cr]) in PATCHES.into_iter().enumerate() {
        let y = f64::from(luma - 16) / 219.0;
        let r = y + 2.0 * (1.0 - kr) * f64::from(cr - 128) / 224.0;
        let b = y + 2.0 * (1.0 - kb) * f64::from(cb - 128) / 224.0;
        let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
        let column = (1 + 2 * (quarter % 2)) * width / 4;
        let row = (1 + 2 * (quarter / 2)) * height / 4;
        let at = row * stride + column * 4;
        for (&got, want) in bgra[at..at + 3].iter().zip([b, g, r]) {
            let want = (want.clamp(0.0, 1.0) * 255.0).round() as i32;
            worst = worst.max((i32::from(got) - want).abs());
        }
    }
    worst
}

#[test]
fn input_matrix_converts_the_frames_decoded_in_this_process() {
    const BT601: (f64, f64) = (0.299, 0.114);
    const BT709: (f64, f64) = (0.2126, 0.0722);
    let folder = std::env::temp_dir().join(format!("hikari-input-matrix-{}", std::process::id()));
    fs::create_dir_all(&folder).expect("folder");
    let name = "color709.mkv";
    let video = folder.join(name);
    let ffmpeg = media_fixtures::ffmpeg_binary().expect("ffmpeg binary");
    media_fixtures::ffmpeg::generate_ffmpeg_fixture(&ffmpeg, name, &video, &folder);

    let mut decoder = Ffms2VideoDecoder::open(&video, 1).expect("open");
    for (input, (kr, kb)) in [(None, BT709), (Some(5), BT601), (Some(1), BT709)] {
        if let Some(color_space) = input {
            decoder.set_input_matrix(color_space, 1).expect("matrix");
        }
        let mut bgra = Vec::new();
        let layout = decoder.decode_bgra(5, &mut bgra).expect("frame");
        let error = limited_range_colour_error(&bgra, layout, kr, kb);
        assert!(error <= 3, "{input:?}: {error}");
    }
    drop(decoder);
    fs::remove_dir_all(&folder).expect("clean up");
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
    decoders.hardware_switch().store(true, Ordering::Relaxed);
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

mod playing {
    use super::*;
    use hikari_ffms2::ahead::{
        Answer, DecodeAhead, FrameStamps, Limits, PictureMemory, PictureSource, Stop,
    };
    use hikari_ffms2::media::MediaError;
    use hikari_ffms2::playback::{Device, Picture, Stream};
    use hikari_ffms2::playing::{Ahead, PlayingDecoder, hardware_devices};
    use hikari_video::frame::{FrameStorage, LentMemory, Loan, PictureLender, PixelFormat};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    const PATIENT: Limits = Limits {
        open: Duration::from_secs(60),
        picture: Duration::from_secs(60),
        catch_up: Duration::from_secs(60),
    };

    fn fixture(name: &str) -> PathBuf {
        repo_root().join("tests/fixtures/playback").join(name)
    }

    fn devices() -> Vec<Device> {
        match std::env::var("HIKARI_TEST_PLAYBACK").as_deref() {
            Ok("hardware") => hardware_devices(),
            _ => vec![Device::Software],
        }
    }

    #[derive(Debug)]
    struct HeapPicture(Vec<(Vec<u8>, usize)>);

    impl LentMemory for HeapPicture {
        fn planes_mut(&mut self) -> [Option<(&mut [u8], usize)>; 3] {
            let mut planes = self.0.iter_mut();
            std::array::from_fn(|_| {
                let (bytes, stride) = planes.next()?;
                Some((&mut bytes[..], *stride))
            })
        }

        fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
            self
        }
    }

    #[derive(Default)]
    struct HeapLender(AtomicUsize);

    impl PictureLender for HeapLender {
        fn lend(&self, format: PixelFormat, width: u32, height: u32) -> Loan {
            match self.0.fetch_add(1, Ordering::Relaxed) % 3 {
                0 => return Loan::None,
                1 => return Loan::Soon,
                _ => {}
            }
            let (width, height) = (width as usize, height as usize);
            let (chroma, rows) = (width.div_ceil(2), height.div_ceil(2));
            let layout = match format {
                PixelFormat::Yuv420p8 => vec![(width, height), (chroma, rows), (chroma, rows)],
                PixelFormat::Nv12 => vec![(width, height), (chroma * 2, rows)],
                PixelFormat::Yuv420p10 => {
                    vec![(width * 2, height), (chroma * 2, rows), (chroma * 2, rows)]
                }
                PixelFormat::P010 => vec![(width * 2, height), (chroma * 4, rows)],
                _ => return Loan::None,
            };
            let whole_strides = devices() != [Device::Software];
            let planes = layout.into_iter().map(|(row, rows)| {
                let stride = row.next_multiple_of(256) + 256;
                let last_row = if whole_strides { stride } else { row };
                (vec![0; stride * (rows - 1) + last_row], stride)
            });
            Loan::Memory(Box::new(HeapPicture(planes.collect())))
        }
    }

    fn open_ahead(
        path: &Path,
        exact: &Ffms2VideoDecoder,
        device: Device,
        lender: &Arc<HeapLender>,
    ) -> DecodeAhead {
        let stamps = FrameStamps::new(exact.raw_pts().to_vec(), exact.keyframes().to_vec())
            .expect("distinct timestamps");
        let bytes = path.as_os_str().as_encoded_bytes().to_vec();
        let (track, metadata) = (exact.track(), exact.metadata());
        DecodeAhead::start(
            Arc::new(stamps),
            (metadata.width, metadata.height),
            PATIENT,
            Some(Arc::clone(lender) as Arc<dyn PictureLender>),
            move || Stream::open(&bytes, track, &device),
        )
    }

    fn row_samples(bytes: &[u8], wide: bool, shift: u32) -> Vec<u16> {
        if wide {
            let pairs = bytes.as_chunks::<2>().0;
            pairs
                .iter()
                .map(|&b| u16::from_le_bytes(b) >> shift)
                .collect()
        } else {
            bytes.iter().map(|&b| u16::from(b)).collect()
        }
    }

    fn samples(frame: &VideoFrame) -> [Vec<u16>; 3] {
        let (wide, shift, interleaved) = match frame.format {
            PixelFormat::Yuv420p8 => (false, 0, false),
            PixelFormat::Nv12 => (false, 0, true),
            PixelFormat::Yuv420p10 => (true, 0, false),
            PixelFormat::P010 => (true, 6, true),
            other => panic!("unexpected layout {other:?}"),
        };
        let memory = |plane: usize| match &frame.storage {
            FrameStorage::Lent(lent) => {
                let picture: &HeapPicture = lent.as_any().downcast_ref().expect("our memory");
                let (bytes, stride) = &picture.0[plane];
                (&bytes[..], *stride)
            }
            _ => {
                let cpu = frame.as_cpu_planes().expect("cpu planes");
                let plane = cpu.planes[plane].as_ref().expect("plane");
                (&plane.bytes[..], plane.stride)
            }
        };
        let (width, height) = (frame.width as usize, frame.height as usize);
        let read = |plane: usize, row: usize, rows: usize| -> Vec<u16> {
            let (bytes, stride) = memory(plane);
            let row_bytes = row * if wide { 2 } else { 1 };
            (0..rows)
                .flat_map(|y| {
                    let start = y * stride;
                    row_samples(&bytes[start..start + row_bytes], wide, shift)
                })
                .collect()
        };
        let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
        let luma = read(0, width, height);
        if interleaved {
            let both = read(1, half_width * 2, half_height);
            let pick = |first: usize| both.iter().skip(first).step_by(2).copied().collect();
            [luma, pick(0), pick(1)]
        } else {
            [
                luma,
                read(1, half_width, half_height),
                read(2, half_width, half_height),
            ]
        }
    }

    #[test]
    fn playback_shows_the_same_picture_as_ffms2_for_every_frame_number() {
        let clips = [
            "h264-open-gop.mkv",
            "h264-edit-list.mp4",
            "h264.ts",
            "h264-late-start.mkv",
            "h264-variable-rate.mkv",
            "hevc-8bit.mkv",
            "hevc-10bit.mkv",
            "vp9.webm",
            "av1.mkv",
        ];
        let (mut checked, mut lent) = (0, 0);
        for clip in clips {
            let path = fixture(clip);
            let mut exact = Ffms2VideoDecoder::open(&path, 1).expect("exact decoder");
            let count = exact.metadata().frame_count;
            assert!(count >= 30, "{clip}: {count} frames");
            let lender = Arc::new(HeapLender::default());
            let mut playing_exact = Ffms2VideoDecoder::open(&path, 1).expect("exact decoder");
            playing_exact.borrow_from(Arc::clone(&lender) as Arc<dyn PictureLender>);
            let mut pool = FramePool::default();
            for frame in 0..4 {
                let shown = playing_exact.decode_playing_frame(frame, &mut pool, &mut |_| true);
                let expected = exact.decode_frame(frame, &mut pool).expect("exact frame");
                assert!(
                    samples(&shown.expect("a picture")) == samples(&expected),
                    "{clip}: frame {frame} changed on its way into lent memory"
                );
            }
            for device in devices() {
                let mut pool = FramePool::default();
                let playing = PlayingDecoder::new(
                    Ffms2VideoDecoder::open(&path, 1).expect("exact decoder"),
                    &path,
                    vec![device.clone()],
                    PATIENT,
                );
                let mut ahead = open_ahead(&path, &exact, device.clone(), &lender);
                let starts = [0, 21, count - 5, 5];
                let order = starts
                    .into_iter()
                    .flat_map(|start| start..count.min(start + 24));
                for frame in order {
                    let decoded = match ahead.take_waiting(frame, |bytes| pool.take(bytes)) {
                        Answer::Picture(decoded) => decoded,
                        Answer::Stopped(Stop::Failed(reason)) if device != Device::Software => {
                            eprintln!("{clip} on {device:?}: {reason}");
                            break;
                        }
                        other => panic!("{clip} on {device:?}, frame {frame}: {other:?}"),
                    };
                    let shown = playing.video_frame(frame, decoded).expect("known layout");
                    let expected = exact.decode_frame(frame, &mut pool).expect("exact frame");
                    assert_eq!(shown.pts_us, expected.pts_us, "{clip} frame {frame}");
                    assert!(
                        samples(&shown) == samples(&expected),
                        "{clip} on {device:?}: frame {frame} is another picture"
                    );
                    checked += 1;
                    lent += usize::from(matches!(shown.storage, FrameStorage::Lent(_)));
                }
            }
        }
        assert!(checked > 0);
        assert!(lent * 4 > checked, "{lent} of {checked} in lent memory");
    }

    struct PlaneDiffStats {
        max_abs_diff: u16,
        sum_abs_diff: u64,
        sum_sq_diff: u64,
        samples: u64,
        min_frame_psnr: f64,
    }

    impl PlaneDiffStats {
        fn new() -> Self {
            Self {
                max_abs_diff: 0,
                sum_abs_diff: 0,
                sum_sq_diff: 0,
                samples: 0,
                min_frame_psnr: f64::INFINITY,
            }
        }

        fn record_rows<'a>(
            &mut self,
            actual: impl Iterator<Item = &'a [u8]>,
            expected: impl Iterator<Item = &'a [u8]>,
            step: usize,
            offset: usize,
        ) {
            let mut frame_sq = 0u64;
            let mut count = 0u64;
            for (a_row, e_row) in actual.zip(expected) {
                if step == 1 {
                    assert_eq!(a_row.len(), e_row.len());
                    for (&a, &b) in a_row.iter().zip(e_row) {
                        let d = a.abs_diff(b);
                        self.max_abs_diff = self.max_abs_diff.max(u16::from(d));
                        self.sum_abs_diff += u64::from(d);
                        let sq = u64::from(d) * u64::from(d);
                        self.sum_sq_diff += sq;
                        frame_sq += sq;
                    }
                    count += a_row.len() as u64;
                } else {
                    assert_eq!(a_row.len(), e_row.len() * step);
                    for (&a, &b) in a_row.iter().skip(offset).step_by(step).zip(e_row) {
                        let d = a.abs_diff(b);
                        self.max_abs_diff = self.max_abs_diff.max(u16::from(d));
                        self.sum_abs_diff += u64::from(d);
                        let sq = u64::from(d) * u64::from(d);
                        self.sum_sq_diff += sq;
                        frame_sq += sq;
                    }
                    count += e_row.len() as u64;
                }
            }
            self.samples += count;
            let psnr = if frame_sq == 0 {
                f64::INFINITY
            } else {
                let mse = frame_sq as f64 / count as f64;
                10.0 * ((255.0_f64 * 255.0_f64) / mse).log10()
            };
            self.min_frame_psnr = self.min_frame_psnr.min(psnr);
        }

        fn mean_abs_diff(&self) -> f64 {
            self.sum_abs_diff as f64 / self.samples.max(1) as f64
        }

        fn overall_psnr(&self) -> f64 {
            if self.sum_sq_diff == 0 {
                f64::INFINITY
            } else {
                let mse = self.sum_sq_diff as f64 / self.samples.max(1) as f64;
                10.0 * ((255.0_f64 * 255.0_f64) / mse).log10()
            }
        }
    }

    struct TempClipDir(PathBuf);

    impl TempClipDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("hikari-ffms2-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp clip dir");
            Self(dir)
        }
    }

    impl Drop for TempClipDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn plane_slice(frame: &VideoFrame, plane: usize) -> (&[u8], usize) {
        match &frame.storage {
            FrameStorage::Lent(lent) => {
                let picture: &HeapPicture = lent.as_any().downcast_ref().expect("our memory");
                let (bytes, stride) = &picture.0[plane];
                (&bytes[..], *stride)
            }
            _ => {
                let cpu = frame.as_cpu_planes().expect("cpu planes");
                let plane = cpu.planes[plane].as_ref().expect("plane");
                (&plane.bytes[..], plane.stride)
            }
        }
    }

    fn record_8bit_yuv_diff(
        actual: &VideoFrame,
        expected: &VideoFrame,
        stats: &mut [PlaneDiffStats; 3],
    ) {
        assert_eq!(actual.format, PixelFormat::Nv12);
        assert_eq!(expected.format, PixelFormat::Yuv420p8);
        let (width, height) = (actual.width as usize, actual.height as usize);
        let (half_w, half_h) = (width.div_ceil(2), height.div_ceil(2));
        let (ay, ay_stride) = plane_slice(actual, 0);
        let (ey, ey_stride) = plane_slice(expected, 0);
        stats[0].record_rows(
            (0..height).map(|y| &ay[y * ay_stride..y * ay_stride + width]),
            (0..height).map(|y| &ey[y * ey_stride..y * ey_stride + width]),
            1,
            0,
        );
        let (auv, auv_stride) = plane_slice(actual, 1);
        let (eu, eu_stride) = plane_slice(expected, 1);
        let (ev, ev_stride) = plane_slice(expected, 2);
        stats[1].record_rows(
            (0..half_h).map(|y| &auv[y * auv_stride..y * auv_stride + half_w * 2]),
            (0..half_h).map(|y| &eu[y * eu_stride..y * eu_stride + half_w]),
            2,
            0,
        );
        stats[2].record_rows(
            (0..half_h).map(|y| &auv[y * auv_stride..y * auv_stride + half_w * 2]),
            (0..half_h).map(|y| &ev[y * ev_stride..y * ev_stride + half_w]),
            2,
            1,
        );
    }

    fn verify_mpeg4_nvdec_clip(label: &str, path: &Path, full_sequential: bool) {
        let mut exact = Ffms2VideoDecoder::open(path, 1).expect("exact mpeg4 decoder");
        let count = exact.metadata().frame_count;
        assert!(count >= 30, "{label}: {count} frames");

        let lender = Arc::new(HeapLender::default());
        let playing = PlayingDecoder::new(
            Ffms2VideoDecoder::open(path, 1).expect("playing exact decoder"),
            path,
            vec![Device::Nvdec],
            PATIENT,
        );
        let mut ahead = open_ahead(path, &exact, Device::Nvdec, &lender);
        let mut pool = FramePool::default();

        let mut order: Vec<i64> = [0, 21, count - 5, 5]
            .into_iter()
            .flat_map(|start| start..count.min(start + 24))
            .collect();
        if full_sequential {
            order.extend(0..count);
        }

        let mut stats = [
            PlaneDiffStats::new(),
            PlaneDiffStats::new(),
            PlaneDiffStats::new(),
        ];
        let (mut checked, mut lent) = (0usize, 0usize);

        for frame in order {
            let decoded = match ahead.take_waiting(frame, |bytes| pool.take(bytes)) {
                Answer::Picture(decoded) => decoded,
                other => panic!("{label} on Nvdec, frame {frame}: {other:?}"),
            };
            let shown = playing.video_frame(frame, decoded).expect("known layout");
            let expected = exact.decode_frame(frame, &mut pool).expect("exact frame");
            assert_eq!(shown.index, frame, "{label} frame index");
            assert_eq!(shown.pts_us, expected.pts_us, "{label} frame {frame} pts");
            record_8bit_yuv_diff(&shown, &expected, &mut stats);
            checked += 1;
            lent += usize::from(matches!(shown.storage, FrameStorage::Lent(_)));
            pool.recycle_frame(expected);
        }

        assert!(checked > 0, "{label}: no frames checked");
        assert!(
            lent * 4 > checked,
            "{label}: {lent} of {checked} in lent memory"
        );

        let names = ["Y", "U", "V"];
        for (i, plane) in names.iter().enumerate() {
            let s = &stats[i];
            eprintln!(
                "MPEG4_NVDEC_STATS clip={label} frames={checked} lent={lent} plane={plane} max_abs_diff={} mean_abs_diff={:.6} overall_psnr={:.2} min_frame_psnr={:.2}",
                s.max_abs_diff,
                s.mean_abs_diff(),
                s.overall_psnr(),
                s.min_frame_psnr,
            );
        }
        for (i, plane) in names.iter().enumerate() {
            let s = &stats[i];
            let max_allowed = if i == 0 || !full_sequential { 8 } else { 20 };
            let mean_allowed = if i == 0 { 0.05 } else { 0.25 };
            let min_psnr_allowed = if i == 0 { 55.0 } else { 50.0 };
            assert!(
                s.max_abs_diff <= max_allowed,
                "{label} plane {plane}: max_abs_diff {} > {max_allowed}",
                s.max_abs_diff
            );
            assert!(
                s.mean_abs_diff() <= mean_allowed,
                "{label} plane {plane}: mean_abs_diff {:.6} > {mean_allowed}",
                s.mean_abs_diff()
            );
            assert!(
                s.min_frame_psnr >= min_psnr_allowed,
                "{label} plane {plane}: min_frame_psnr {:.2} < {min_psnr_allowed} dB",
                s.min_frame_psnr
            );
        }
    }

    #[test]
    fn mpeg4_nvdec_matches_ffms2_frame_by_frame() {
        let simple_path = fixture("mpeg4-simple.mkv");
        let simple_bytes = simple_path.as_os_str().as_encoded_bytes();
        let exact = Ffms2VideoDecoder::open(&simple_path, 1).expect("open mpeg4-simple.mkv");
        let sw_err = Stream::open(simple_bytes, exact.track(), &Device::Software)
            .err()
            .expect("software playback must reject mpeg4");
        assert!(
            String::from_utf8_lossy(&sw_err.0).contains("exact picture"),
            "unexpected software rejection: {sw_err:?}"
        );

        let mut playing_paused = PlayingDecoder::new(
            Ffms2VideoDecoder::open(&simple_path, 1).expect("open exact"),
            &simple_path,
            devices(),
            PATIENT,
        );
        let mut exact_ref = Ffms2VideoDecoder::open(&simple_path, 1).expect("open ref");
        let mut pool = FramePool::default();
        let paused = playing_paused
            .decode_frame(10, &mut pool)
            .expect("paused decode");
        let ref_frame = exact_ref.decode_frame(10, &mut pool).expect("ref decode");
        assert!(
            samples(&paused) == samples(&ref_frame),
            "paused MPEG-4 decode must stay bit-exact FFMS2"
        );

        if !devices().contains(&Device::Nvdec) {
            return;
        }

        for clip in ["mpeg4-simple.mkv", "mpeg4-bframes.mkv", "mpeg4-qpel.mkv"] {
            verify_mpeg4_nvdec_clip(clip, &fixture(clip), false);
        }

        let tmp = TempClipDir::new("mpeg4-1080p");
        let clip_1080p = tmp.0.join("mpeg4-1080p-gop250.mkv");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1920x1080:rate=24:duration=10.5",
                "-frames:v",
                "250",
                "-an",
                "-c:v",
                "mpeg4",
                "-bf",
                "2",
                "-g",
                "250",
                "-q:v",
                "8",
                "-pix_fmt",
                "yuv420p",
                "-fflags",
                "+bitexact",
                "-flags:v",
                "+bitexact",
            ])
            .arg(&clip_1080p)
            .status()
            .expect("spawn ffmpeg for 1080p MPEG-4 clip");
        assert!(status.success(), "ffmpeg failed generating 1080p MPEG-4");
        verify_mpeg4_nvdec_clip("mpeg4-1080p-gop250.mkv", &clip_1080p, true);
    }

    #[derive(Clone, Copy)]
    struct Mpeg4HeaderSpec {
        vos_profile_level: u8,
        width: u16,
        height: u16,
        chroma_format: u8,
        sprite_enable: u8,
        bits_per_pixel: u8,
    }

    fn synthetic_mpeg4_stream(spec: Mpeg4HeaderSpec) -> Vec<u8> {
        let mut out = vec![
            0x00,
            0x00,
            0x01,
            0xB0,
            spec.vos_profile_level,
            0x00,
            0x00,
            0x01,
            0xB5,
            0x09,
            0x00,
            0x00,
            0x01,
            0x00,
            0x00,
            0x00,
            0x01,
            0x20,
        ];
        let mut bits = Vec::new();
        let mut push = |value: u32, count: usize| {
            for shift in (0..count).rev() {
                bits.push(((value >> shift) & 1) as u8);
            }
        };
        push(0, 1);
        push(17, 8);
        push(1, 1);
        push(2, 4);
        push(1, 3);
        push(1, 4);
        push(1, 1);
        push(u32::from(spec.chroma_format), 2);
        push(1, 1);
        push(0, 1);
        push(0, 2);
        push(1, 1);
        push(24, 16);
        push(1, 1);
        push(0, 1);
        push(1, 1);
        push(u32::from(spec.width), 13);
        push(1, 1);
        push(u32::from(spec.height), 13);
        push(1, 1);
        push(0, 1);
        push(1, 1);
        push(u32::from(spec.sprite_enable), 2);
        if spec.bits_per_pixel == 8 {
            push(0, 1);
        } else {
            push(1, 1);
            push(5, 4);
            push(u32::from(spec.bits_per_pixel), 4);
        }
        push(0, 1);
        push(0, 1);
        push(1, 1);
        push(0, 1);
        push(0, 1);
        while !bits.len().is_multiple_of(8) {
            bits.push(0);
        }
        for byte in bits.chunks(8) {
            out.push(byte.iter().fold(0u8, |acc, &b| (acc << 1) | b));
        }
        out.extend_from_slice(&[0x00, 0x00, 0x01, 0xB6, 0x00, 0x00, 0x00, 0x00]);
        out
    }

    #[test]
    fn mpeg4_unsupported_features_fall_back_to_ffms2() {
        for (clip, expected_err) in [
            ("mpeg4-data-partitioned.mkv", "data partitioning"),
            ("mpeg4-gmc.mkv", "GMC"),
        ] {
            let path = fixture(clip);
            let mut exact = Ffms2VideoDecoder::open(&path, 1).expect("exact decoder");
            let bytes = path.as_os_str().as_encoded_bytes();
            let err = Stream::open(bytes, exact.track(), &Device::Nvdec)
                .err()
                .unwrap_or_else(|| panic!("{clip} must be rejected for NVDEC"));
            let reason = String::from_utf8_lossy(&err.0);
            assert!(
                reason.contains(expected_err),
                "{clip}: expected '{expected_err}' in '{reason}'"
            );

            let lender = Arc::new(HeapLender::default());
            let mut ahead = open_ahead(&path, &exact, Device::Nvdec, &lender);
            let mut pool = FramePool::default();
            let answer = ahead.take_waiting(0, |bytes| pool.take(bytes));
            assert!(
                matches!(&answer, Answer::Stopped(Stop::Failed(msg)) if msg.contains(expected_err)),
                "{clip}: unexpected decode-ahead stop state {answer:?}"
            );

            let mut playing = PlayingDecoder::new(
                Ffms2VideoDecoder::open(&path, 1).expect("playing exact decoder"),
                &path,
                vec![Device::Nvdec],
                PATIENT,
            );
            let count = exact.metadata().frame_count;
            for frame in [0i64, 1, 10, 23, 35, count - 1] {
                let shown = playing
                    .decode_playing_frame(frame, &mut pool, &mut |_| false)
                    .expect("fallback frame");
                let expected = exact.decode_frame(frame, &mut pool).expect("exact frame");
                assert_eq!(shown.pts_us, expected.pts_us, "{clip} frame {frame}");
                assert!(
                    samples(&shown) == samples(&expected),
                    "{clip} frame {frame}: fallback picture diverged from FFMS2"
                );
            }
        }

        let tmp = TempClipDir::new("mpeg4-guards");
        let base = Mpeg4HeaderSpec {
            vos_profile_level: 0xF1,
            width: 320,
            height: 180,
            chroma_format: 1,
            sprite_enable: 0,
            bits_per_pixel: 8,
        };
        let header_cases: [(&str, Mpeg4HeaderSpec, &str); 5] = [
            (
                "studio.m4v",
                Mpeg4HeaderSpec {
                    vos_profile_level: 0xE1,
                    ..base
                },
                "Studio profile",
            ),
            (
                "chroma422.m4v",
                Mpeg4HeaderSpec {
                    chroma_format: 2,
                    ..base
                },
                "4:2:0",
            ),
            (
                "ten-bit.m4v",
                Mpeg4HeaderSpec {
                    bits_per_pixel: 10,
                    ..base
                },
                "8-bit",
            ),
            (
                "static-sprite.m4v",
                Mpeg4HeaderSpec {
                    sprite_enable: 1,
                    ..base
                },
                "sprite",
            ),
            (
                "oversized-mb.m4v",
                Mpeg4HeaderSpec {
                    width: 2048,
                    height: 1088,
                    ..base
                },
                "limit",
            ),
        ];
        for (name, spec, expected_err) in header_cases {
            let file = tmp.0.join(name);
            fs::write(&file, synthetic_mpeg4_stream(spec)).expect("write synthetic m4v");
            let err = Stream::open(file.as_os_str().as_encoded_bytes(), 0, &Device::Nvdec)
                .err()
                .unwrap_or_else(|| panic!("{name} must be rejected for NVDEC"));
            let reason = String::from_utf8_lossy(&err.0);
            assert!(
                reason.contains(expected_err),
                "{name}: expected '{expected_err}' in '{reason}'"
            );
        }
    }

    /// FFmpeg hides the damage, and what it draws there depends on its thread count.
    #[test]
    fn damage_changes_no_picture_outside_its_group() {
        const DAMAGED: std::ops::Range<i64> = 21..32;
        let path = fixture("h264-damaged.mkv");
        let mut exact = Ffms2VideoDecoder::open(&path, 1).expect("exact decoder");
        let mut playing = PlayingDecoder::new(
            Ffms2VideoDecoder::open(&path, 1).expect("exact decoder"),
            &path,
            devices(),
            PATIENT,
        );
        let mut pool = FramePool::default();
        for frame in 0..exact.metadata().frame_count {
            if frame == 12 {
                playing.rest();
            }
            let shown = playing
                .decode_playing_frame(frame, &mut pool, &mut |_| false)
                .expect("a picture");
            let expected = exact.decode_frame(frame, &mut pool).expect("exact frame");
            assert_eq!(shown.pts_us, expected.pts_us, "frame {frame}");
            assert!(
                DAMAGED.contains(&frame) || samples(&shown) == samples(&expected),
                "frame {frame} is another picture"
            );
        }
    }

    struct HungDriver(mpsc::Receiver<()>);

    impl PictureSource for HungDriver {
        fn seek(&mut self, _pts: i64) -> Result<(), MediaError> {
            Ok(())
        }

        fn next_picture(&mut self) -> Result<Option<Picture>, MediaError> {
            let _ = self.0.recv();
            Ok(None)
        }

        fn copy_picture(&mut self, _planes: &mut [(&mut [u8], usize)]) -> Result<(), MediaError> {
            Ok(())
        }
    }

    #[test]
    fn a_driver_that_never_answers_is_given_up() {
        let (_release, hung) = mpsc::channel();
        let stamps = FrameStamps::new((0..100).collect(), vec![0]).expect("distinct timestamps");
        let limits = Limits {
            open: Duration::from_secs(60),
            picture: Duration::from_millis(20),
            catch_up: Duration::from_secs(60),
        };
        let mut ahead = DecodeAhead::start(Arc::new(stamps), (320, 180), limits, None, move || {
            Ok(HungDriver(hung))
        });
        let answer = ahead.take_waiting(0, |bytes| vec![0; bytes]);
        assert!(
            matches!(answer, Answer::Stopped(Stop::NoAnswer)),
            "{answer:?}"
        );
    }

    struct MemoryDriver {
        next_pts: i64,
        width: i32,
        height: i32,
        end: i64,
    }

    impl PictureSource for MemoryDriver {
        fn seek(&mut self, pts: i64) -> Result<(), MediaError> {
            self.next_pts = pts.max(0);
            Ok(())
        }

        fn next_picture(&mut self) -> Result<Option<Picture>, MediaError> {
            if self.next_pts >= self.end {
                return Ok(None);
            }
            let pts = self.next_pts;
            self.next_pts += 1;
            Ok(Some(Picture::new(
                pts,
                self.width,
                self.height,
                Picture::NV12,
            )))
        }

        fn copy_picture(&mut self, planes: &mut [(&mut [u8], usize)]) -> Result<(), MediaError> {
            let luma = ((self.next_pts - 1) as u8).wrapping_add(17);
            planes[0].0.fill(luma);
            planes[1].0.fill(128);
            Ok(())
        }
    }

    enum DriverOutcome {
        Hang(mpsc::Receiver<()>),
        Work(MemoryDriver),
        Picture(Option<Picture>),
    }

    impl PictureSource for DriverOutcome {
        fn seek(&mut self, pts: i64) -> Result<(), MediaError> {
            match self {
                Self::Hang(_) | Self::Picture(_) => Ok(()),
                Self::Work(driver) => driver.seek(pts),
            }
        }

        fn next_picture(&mut self) -> Result<Option<Picture>, MediaError> {
            match self {
                Self::Hang(rx) => {
                    let _ = rx.recv();
                    Ok(None)
                }
                Self::Work(driver) => driver.next_picture(),
                Self::Picture(picture) => Ok(*picture),
            }
        }

        fn copy_picture(&mut self, planes: &mut [(&mut [u8], usize)]) -> Result<(), MediaError> {
            match self {
                Self::Work(driver) => driver.copy_picture(planes),
                Self::Hang(_) | Self::Picture(_) => Ok(()),
            }
        }
    }

    fn test_stamps() -> Arc<FrameStamps> {
        Arc::new(FrameStamps::new((0..100).collect(), vec![0]).expect("distinct timestamps"))
    }

    fn fast_no_answer_limits() -> Limits {
        Limits {
            open: Duration::from_secs(60),
            picture: Duration::from_millis(50),
            catch_up: Duration::from_secs(60),
        }
    }

    #[test]
    fn a_driver_that_does_not_answer_once_is_tried_again_after_pause() {
        let stamps = test_stamps();
        let limits = fast_no_answer_limits();
        let opens = Arc::new(AtomicUsize::new(0));
        let mut releases = Vec::new();
        let mut ahead = Ahead::new();

        let mut open_attempt = || {
            let attempt = opens.fetch_add(1, Ordering::SeqCst);
            let stamps = Arc::clone(&stamps);
            let outcome = match attempt {
                0 | 2 => {
                    let (tx, rx) = mpsc::channel();
                    releases.push(tx);
                    DriverOutcome::Hang(rx)
                }
                _ => DriverOutcome::Work(MemoryDriver {
                    next_pts: 0,
                    width: 16,
                    height: 16,
                    end: 100,
                }),
            };
            Ok(DecodeAhead::start(
                stamps,
                (16, 16),
                limits,
                None,
                move || Ok(outcome),
            ))
        };

        assert!(
            ahead
                .take_waiting(0, &mut open_attempt, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 1);
        assert_eq!(ahead.stopped(), None);
        assert_eq!(ahead.take_fallback_reason(), None);

        assert!(
            ahead
                .take_waiting(1, &mut open_attempt, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 1);

        ahead.pause();
        let decoded = ahead
            .take_waiting(2, &mut open_attempt, |n| vec![0; n])
            .expect("card decoder should be used again after pause");
        assert_eq!(opens.load(Ordering::SeqCst), 2);
        assert_eq!(decoded.picture.pts, 2);
        let PictureMemory::Own(planes) = decoded.memory else {
            panic!("expected owned planes");
        };
        assert!(planes[0].0.iter().all(|&b| b == 19));
        assert_eq!(ahead.stopped(), None);

        ahead.rest();
        assert!(
            ahead
                .take_waiting(3, &mut open_attempt, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 3);
        assert_eq!(ahead.stopped(), Some(&Stop::NoAnswer));
        assert_eq!(
            ahead.take_fallback_reason().as_deref(),
            Some("the driver does not answer")
        );
        assert_eq!(ahead.take_fallback_reason(), None);

        ahead.pause();
        ahead.rest();
        assert!(
            ahead
                .take_waiting(4, &mut open_attempt, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 3);

        let mut after_rest = Ahead::new();
        let rest_opens = Arc::new(AtomicUsize::new(0));
        let mut open_after_rest = || {
            let attempt = rest_opens.fetch_add(1, Ordering::SeqCst);
            let stamps = Arc::clone(&stamps);
            let outcome = if attempt == 0 {
                let (tx, rx) = mpsc::channel();
                releases.push(tx);
                DriverOutcome::Hang(rx)
            } else {
                DriverOutcome::Work(MemoryDriver {
                    next_pts: 0,
                    width: 16,
                    height: 16,
                    end: 100,
                })
            };
            Ok(DecodeAhead::start(
                stamps,
                (16, 16),
                limits,
                None,
                move || Ok(outcome),
            ))
        };
        assert!(
            after_rest
                .take_waiting(0, &mut open_after_rest, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(rest_opens.load(Ordering::SeqCst), 1);
        after_rest.rest();
        let recovered = after_rest
            .take_waiting(1, &mut open_after_rest, |n| vec![0; n])
            .expect("card decoder should be tried again after rest");
        assert_eq!(rest_opens.load(Ordering::SeqCst), 2);
        assert_eq!(recovered.picture.pts, 1);
    }

    #[test]
    fn a_driver_that_never_answers_is_tried_exactly_twice() {
        let stamps = test_stamps();
        let limits = fast_no_answer_limits();
        let opens = Arc::new(AtomicUsize::new(0));
        let mut releases = Vec::new();
        let mut ahead = Ahead::new();

        let mut open_hung = || {
            opens.fetch_add(1, Ordering::SeqCst);
            let (tx, rx) = mpsc::channel();
            releases.push(tx);
            let stamps = Arc::clone(&stamps);
            Ok(DecodeAhead::start(
                stamps,
                (16, 16),
                limits,
                None,
                move || Ok(HungDriver(rx)),
            ))
        };

        assert!(
            ahead
                .take_waiting(0, &mut open_hung, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 1);
        assert_eq!(ahead.stopped(), None);
        assert_eq!(ahead.take_fallback_reason(), None);

        assert!(
            ahead
                .take_waiting(1, &mut open_hung, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 1);

        ahead.pause();
        assert!(
            ahead
                .take_waiting(2, &mut open_hung, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 2);
        assert_eq!(ahead.stopped(), Some(&Stop::NoAnswer));
        assert_eq!(
            ahead.take_fallback_reason().as_deref(),
            Some("the driver does not answer")
        );
        assert_eq!(ahead.take_fallback_reason(), None);

        ahead.pause();
        ahead.rest();
        assert!(
            ahead
                .take_waiting(3, &mut open_hung, |n| vec![0; n])
                .is_none()
        );
        assert_eq!(opens.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn other_stop_reasons_stay_final_after_pause() {
        let stamps = test_stamps();
        let mut releases = Vec::new();

        let cases: [(&str, Stop); 5] = [
            ("failed", Stop::Failed("broken".to_owned())),
            ("unknown_timestamp", Stop::UnknownTimestamp),
            ("missing_picture", Stop::MissingPicture),
            ("other_size", Stop::OtherSize),
            ("too_slow", Stop::TooSlow),
        ];

        for (label, expected) in cases {
            let opens = Arc::new(AtomicUsize::new(0));
            let mut ahead = Ahead::new();
            let limits = if expected == Stop::TooSlow {
                Limits {
                    open: Duration::from_secs(60),
                    picture: Duration::from_secs(60),
                    catch_up: Duration::ZERO,
                }
            } else {
                PATIENT
            };

            let mut open_case =
                || {
                    opens.fetch_add(1, Ordering::SeqCst);
                    let stamps = Arc::clone(&stamps);
                    let expected = expected.clone();
                    let (tx, rx) = mpsc::channel();
                    releases.push(tx);
                    Ok(DecodeAhead::start(
                        stamps,
                        (16, 16),
                        limits,
                        None,
                        move || match expected {
                            Stop::Failed(reason) => Err(MediaError(reason.into_bytes())),
                            Stop::UnknownTimestamp => Ok(DriverOutcome::Picture(Some(
                                Picture::new(999, 16, 16, Picture::NV12),
                            ))),
                            Stop::MissingPicture => Ok(DriverOutcome::Picture(None)),
                            Stop::OtherSize => Ok(DriverOutcome::Picture(Some(Picture::new(
                                0,
                                32,
                                32,
                                Picture::NV12,
                            )))),
                            Stop::TooSlow => Ok(DriverOutcome::Hang(rx)),
                            Stop::NoAnswer => unreachable!(),
                        },
                    ))
                };

            assert!(
                ahead
                    .take_waiting(0, &mut open_case, |n| vec![0; n])
                    .is_none(),
                "{label}"
            );
            assert_eq!(opens.load(Ordering::SeqCst), 1, "{label}");
            assert_eq!(ahead.stopped(), Some(&expected), "{label}");
            assert_eq!(
                ahead.take_fallback_reason().as_deref(),
                Some(expected.to_string().as_str()),
                "{label}"
            );

            ahead.pause();
            ahead.rest();
            assert!(
                ahead
                    .take_waiting(1, &mut open_case, |n| vec![0; n])
                    .is_none(),
                "{label}"
            );
            assert_eq!(opens.load(Ordering::SeqCst), 1, "{label}");
        }
    }
}
