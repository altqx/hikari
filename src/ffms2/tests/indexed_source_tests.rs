#![forbid(unsafe_code)]

#[path = "../../media-protocol/tests/media_fixtures/mod.rs"]
#[allow(dead_code)]
mod media_fixtures;

use hikari_media_helper::shrink::shrink_frame;
use hikari_video::indexed_source::{
    DecodeThreads, IndexedFrame, IndexedSource, OpenStage, PRIMARIES_BT709, PRIMARIES_BT2020,
    ShrunkFrames, SourceError, SourceTimeline, TRANSFER_BT709, TRANSFER_PQ, progress_permille,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn helper_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-media-helper"))
}

struct FixtureDir {
    dir: PathBuf,
    scratch: PathBuf,
}

impl FixtureDir {
    fn new(tag: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "hikari-indexed-source-{tag}-{}-{id}",
            std::process::id()
        ));
        let scratch = base.join("scratch");
        fs::create_dir_all(&scratch).expect("create fixture temp dir");
        Self { dir: base, scratch }
    }

    fn fixture(&self, kind: &str) -> PathBuf {
        let name = format!("{kind}.mkv");
        let path = self.dir.join(&name);
        if !path.is_file() {
            let ffmpeg = media_fixtures::ffmpeg_binary()
                .expect("ffmpeg binary is required for indexed_source_tests");
            media_fixtures::ffmpeg::generate_ffmpeg_fixture(&ffmpeg, &name, &path, &self.scratch);
        }
        path
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn barcode(frame: &IndexedFrame) -> i32 {
    let stride = frame.stride as usize;
    let mut value = 0i32;
    for by in 0..4i32 {
        for bx in 0..4i32 {
            let x = ((2 * bx + 1) * frame.width / 8) as usize;
            let y = ((2 * by + 1) * frame.height / 8) as usize;
            let off = y * stride + x * 4;
            let luma = (i32::from(frame.bgra[off])
                + i32::from(frame.bgra[off + 1])
                + i32::from(frame.bgra[off + 2]))
                / 3;
            if luma > 128 {
                value |= 1 << (by * 4 + bx);
            }
        }
    }
    value
}

fn open_sync(
    source: &IndexedSource,
    path: &Path,
    timeout: Duration,
) -> (Result<SourceTimeline, SourceError>, Vec<(i64, i64)>) {
    let progress = Arc::new(Mutex::new(Vec::<(i64, i64)>::new()));
    let progress_cb = Arc::clone(&progress);
    let (tx, rx) = mpsc::channel();
    source.open(
        path,
        Some(Arc::new(move |done, total| {
            progress_cb.lock().expect("lock").push((done, total));
        })),
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    let res = rx.recv_timeout(timeout).expect("open timed out");
    let reports = progress.lock().expect("lock").clone();
    (res, reports)
}

fn frame_sync(source: &IndexedSource, index: i32) -> Result<IndexedFrame, SourceError> {
    let (tx, rx) = mpsc::channel();
    source.frame(
        index,
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    rx.recv_timeout(Duration::from_secs(30))
        .expect("frame timed out")
}

fn shrunk_sync(
    source: &IndexedSource,
    from: i32,
    to: i32,
    stride: i32,
    max_edge: i32,
    luma: bool,
) -> Result<ShrunkFrames, SourceError> {
    let (tx, rx) = mpsc::channel();
    source.shrunk_frames(
        from,
        to,
        stride,
        max_edge,
        luma,
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    rx.recv_timeout(Duration::from_secs(30))
        .expect("shrunk_frames timed out")
}

fn set_input_matrix_sync(
    source: &IndexedSource,
    color_space: i32,
    color_range: i32,
) -> Result<(), SourceError> {
    let (tx, rx) = mpsc::channel();
    source.set_input_matrix(
        color_space,
        color_range,
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    rx.recv_timeout(Duration::from_secs(30))
        .expect("set_input_matrix timed out")
}

fn open_batch_decoders_sync(source: &IndexedSource) -> i32 {
    let (tx, rx) = mpsc::channel();
    source.open_batch_decoders(Box::new(move |res| {
        let _ = tx.send(res);
    }));
    rx.recv_timeout(Duration::from_secs(30))
        .expect("open_batch_decoders timed out")
        .expect("open_batch_decoders ok")
}

fn shuffled_indices(count: i32) -> Vec<i32> {
    let mut order: Vec<i32> = (0..count).collect();
    let mut state: u64 = 42;
    for i in (1..order.len()).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let j = (state >> 33) as usize % (i + 1);
        order.swap(i, j);
    }
    order
}

fn expect_exact_frames(source: &IndexedSource, count: i32) {
    for i in shuffled_indices(count) {
        let f = frame_sync(source, i).unwrap_or_else(|e| panic!("frame {i} failed: {e:?}"));
        assert_eq!(barcode(&f), i, "requested frame {i}");
    }
}

fn expect_shrunk_like_frames(
    source: &IndexedSource,
    from: i32,
    to: i32,
    stride: i32,
    max_edge: i32,
    luma: bool,
) {
    let batch = shrunk_sync(source, from, to, stride, max_edge, luma)
        .unwrap_or_else(|e| panic!("shrunk_frames failed: {e:?}"));
    let expected_len = ((to - from) / stride + 1) as usize;
    assert_eq!(batch.pixels.len(), expected_len);
    for (i, got_pixels) in batch.pixels.iter().enumerate() {
        let index = from + i as i32 * stride;
        let f = frame_sync(source, index).unwrap_or_else(|e| panic!("frame {index}: {e:?}"));
        let one = shrink_frame(
            &f.bgra,
            f.width,
            f.height,
            f.stride as usize,
            max_edge,
            luma,
        );
        assert_eq!(batch.width, one.width, "frame {index} width");
        assert_eq!(batch.height, one.height, "frame {index} height");
        assert_eq!(got_pixels, &one.bytes, "frame {index} luma={luma}");
    }
}

struct ColorCase {
    kr: f64,
    kb: f64,
    full: bool,
}

fn frame_color_error(frame: &IndexedFrame, c: ColorCase) -> i32 {
    const PATCHES: [[i32; 3]; 4] = [[180, 60, 200], [81, 90, 240], [145, 54, 34], [41, 240, 110]];
    let stride = frame.stride as usize;
    let mut worst = 0i32;
    for (q, patch) in PATCHES.iter().enumerate() {
        let y = if c.full {
            f64::from(patch[0]) / 255.0
        } else {
            f64::from(patch[0] - 16) / 219.0
        };
        let pb = f64::from(patch[1] - 128) / if c.full { 255.0 } else { 224.0 };
        let pr = f64::from(patch[2] - 128) / if c.full { 255.0 } else { 224.0 };
        let r = y + 2.0 * (1.0 - c.kr) * pr;
        let b = y + 2.0 * (1.0 - c.kb) * pb;
        let g = (y - c.kr * r - c.kb * b) / (1.0 - c.kr - c.kb);
        let code = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as i32;
        let x = ((if q % 2 != 0 { 3 } else { 1 }) * frame.width / 4) as usize;
        let yy = ((if q / 2 != 0 { 3 } else { 1 }) * frame.height / 4) as usize;
        let off = yy * stride + x * 4;
        let got = [
            i32::from(frame.bgra[off + 2]),
            i32::from(frame.bgra[off + 1]),
            i32::from(frame.bgra[off]),
        ];
        let want = [code(r), code(g), code(b)];
        for (g, w) in got.into_iter().zip(want) {
            worst = worst.max((g - w).abs());
        }
    }
    worst
}

fn color_error(source: &IndexedSource, dir: &FixtureDir, kind: &str, c: ColorCase) -> i32 {
    let (res, _) = open_sync(source, &dir.fixture(kind), Duration::from_secs(30));
    if res.is_err() {
        return 1000;
    }
    let Ok(frame) = frame_sync(source, 5) else {
        return 1000;
    };
    frame_color_error(&frame, c)
}

#[cfg(target_os = "linux")]
fn helper_holds_file(pid: u32, path: &Path) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(canonical) = fs::canonicalize(path) else {
        return false;
    };
    let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    for entry in entries.flatten() {
        if let Ok(target) = fs::read_link(entry.path())
            && target == canonical
        {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn helper_holds_file(_pid: u32, path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .is_err()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn helper_holds_file(_pid: u32, _path: &Path) -> bool {
    false
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    pred()
}

// parity: Fixture.ConstantRateFramesAreExact
#[test]
fn constant_rate_frames_are_exact() {
    let dir = FixtureDir::new("cfr");
    let source = IndexedSource::new(helper_binary());
    let (res, _progress) = open_sync(&source, &dir.fixture("cfr"), Duration::from_secs(30));
    let t = res.expect("open cfr");
    assert_eq!(t.pts.len(), 48);
    assert!(!t.keyframes.is_empty());
    assert_eq!(t.keyframes[0], 0);
    assert!(t.keyframes.windows(2).all(|w| w[0] <= w[1]));
    assert!(*t.keyframes.last().expect("kf") < 48);
    assert_eq!(t.fps_num * 1001, t.fps_den * 24_000);
    assert!(t.pts.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!((t.width, t.height), (320, 240));
    assert!(t.sar_num == 0 || t.sar_num == t.sar_den);
    expect_exact_frames(&source, 48);
}

// parity: Fixture.FramesOver64MiBArriveWholeAndTheHelperKeepsWorking
#[test]
fn frames_over_64_mib_arrive_whole_and_the_helper_keeps_working() {
    let dir = FixtureDir::new("8k");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &dir.fixture("8k"), Duration::from_secs(60));
    let t = res.expect("open 8k");
    assert_eq!((t.width, t.height), (7680, 4320));
    expect_exact_frames(&source, 3);
    let f = frame_sync(&source, 1).expect("frame 1");
    assert_eq!(f.stride, 7680 * 4);
    assert_eq!(f.bgra.len(), 7680 * 4 * 4320);
}

// parity: Fixture.OpenGivesTheFramesSizeAndSampleAspect
#[test]
fn open_gives_the_frames_size_and_sample_aspect() {
    let dir = FixtureDir::new("sar");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &dir.fixture("sar"), Duration::from_secs(30));
    let t = res.expect("open sar");
    assert_eq!((t.width, t.height), (320, 240));
    assert_eq!((t.sar_num, t.sar_den), (32, 27));
}

// parity: Fixture.VariableRateTimelineAndFramesAreExact
#[test]
fn variable_rate_timeline_and_frames_are_exact() {
    let dir = FixtureDir::new("vfr");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &dir.fixture("vfr"), Duration::from_secs(30));
    let t = res.expect("open vfr");
    assert_eq!(t.pts.len(), 48);
    for i in 1..t.pts.len() {
        let ms = (t.pts[i] - t.pts[i - 1]) * 1000 * t.time_base_num / t.time_base_den;
        assert_eq!(ms, 30 + 20 * ((i as i64 - 1) % 3), "interval {i}");
    }
    expect_exact_frames(&source, 48);
}

// parity: Fixture.BFrameReorderingKeepsFramesExact
#[test]
fn b_frame_reordering_keeps_frames_exact() {
    let dir = FixtureDir::new("bframes");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &dir.fixture("bframes"), Duration::from_secs(30));
    let t = res.expect("open bframes");
    assert_eq!(t.pts.len(), 48);
    assert!(t.pts.windows(2).all(|w| w[0] <= w[1]));
    expect_exact_frames(&source, 48);
}

// parity: Fixture.LongGopSeeksAreExact
#[test]
fn long_gop_seeks_are_exact() {
    let dir = FixtureDir::new("longgop");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &dir.fixture("longgop"), Duration::from_secs(30));
    let t = res.expect("open longgop");
    assert_eq!(t.pts.len(), 300);
    assert_eq!(t.keyframes, vec![0]);
    for i in [299, 0, 150, 1, 298, 75, 200, 2] {
        let f = frame_sync(&source, i).expect("longgop frame");
        assert_eq!(barcode(&f), i, "frame {i}");
    }
}

// parity: ThreadedDecoders.KeepFramesAndBatchesExact
#[test]
fn threaded_decoders_keep_frames_and_batches_exact() {
    let dir = FixtureDir::new("threaded");
    let source = IndexedSource::new(helper_binary());
    source.set_decode_threads(DecodeThreads { seek: 4, batch: 4 });
    for kind in ["cfr", "vfr", "bframes", "longgop"] {
        let (res, _) = open_sync(&source, &dir.fixture(kind), Duration::from_secs(30));
        let t = res.unwrap_or_else(|e| panic!("open {kind}: {e:?}"));
        let count = t.pts.len() as i32;
        expect_exact_frames(&source, count);
        expect_shrunk_like_frames(&source, 0, count - 1, 1, 24, false);
    }
}

// parity: Fixture.EndOfStreamAndNotOpen
#[test]
fn end_of_stream_and_not_open() {
    let dir = FixtureDir::new("eos");
    let source = IndexedSource::new(helper_binary());
    assert_eq!(frame_sync(&source, 0), Err(SourceError::NotOpen));
    let (res, _) = open_sync(&source, &dir.fixture("cfr"), Duration::from_secs(30));
    assert!(res.is_ok());
    assert_eq!(frame_sync(&source, 48), Err(SourceError::EndOfStream));
    assert_eq!(frame_sync(&source, -1), Err(SourceError::EndOfStream));
}

// parity: Fixture.ResultsFromAReplacedSourceAreStale
#[test]
fn results_from_a_replaced_source_are_stale() {
    let dir = FixtureDir::new("stale");
    let cfr = dir.fixture("cfr");
    let bframes = dir.fixture("bframes");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &cfr, Duration::from_secs(30));
    assert!(res.is_ok());

    let (old_tx, old_rx) = mpsc::channel();
    source.frame(
        10,
        Box::new(move |r| {
            let _ = old_tx.send(r);
        }),
    );
    let (reopen_tx, reopen_rx) = mpsc::channel();
    source.open(
        &bframes,
        None,
        Box::new(move |r| {
            let _ = reopen_tx.send(r);
        }),
    );

    assert_eq!(
        old_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("old frame"),
        Err(SourceError::Stale)
    );
    let reopened = reopen_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("reopen")
        .expect("reopen ok");
    assert_eq!(reopened.generation, source.generation());
}

// parity: Fixture.IndexingReportsProgressAndCanBeCancelled
#[test]
fn indexing_reports_progress_and_can_be_cancelled() {
    let dir = FixtureDir::new("progress-cancel");
    let longgop = dir.fixture("longgop");
    let cfr = dir.fixture("cfr");
    let source = Arc::new(IndexedSource::new(helper_binary()));

    let (res, reports) = open_sync(&source, &longgop, Duration::from_secs(30));
    assert!(res.is_ok());
    assert!(!reports.is_empty());
    assert!(reports.windows(2).all(|w| w[0].0 <= w[1].0));

    let (tx, rx) = mpsc::channel();
    let cancel_source = Arc::clone(&source);
    source.open(
        &longgop,
        Some(Arc::new(move |_, _| {
            cancel_source.cancel_open();
        })),
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    source.cancel_open();
    let cancelled = rx.recv_timeout(Duration::from_secs(30)).expect("cancelled");
    assert_eq!(cancelled, Err(SourceError::Cancelled));
    assert_eq!(frame_sync(&source, 0), Err(SourceError::NotOpen));

    let (after, _) = open_sync(&source, &cfr, Duration::from_secs(30));
    assert!(after.is_ok());
}

// parity: Fixture.IndexingProgressComesOnceAThousandth
#[test]
fn indexing_progress_comes_once_a_thousandth() {
    let dir = FixtureDir::new("permille");
    let long_clip = dir.fixture("long");
    let source = IndexedSource::new(helper_binary());
    let (res, reports) = open_sync(&source, &long_clip, Duration::from_secs(60));
    let tl = res.expect("open long");
    assert_eq!(tl.pts.len(), 24_000);
    assert!(reports.len() > 10);
    assert!(reports.len() <= 1001);
    for (i, w) in reports.windows(2).enumerate() {
        assert_ne!(
            progress_permille(w[0].0, w[0].1),
            progress_permille(w[1].0, w[1].1),
            "report {}",
            i + 1
        );
    }
}

// parity: Fixture.ASupersededOpenResolvesStale
#[test]
fn a_superseded_open_resolves_stale() {
    let dir = FixtureDir::new("superseded-open");
    let longgop = dir.fixture("longgop");
    let cfr = dir.fixture("cfr");
    let source = IndexedSource::new(helper_binary());

    let (first_tx, first_rx) = mpsc::channel();
    let (second_tx, second_rx) = mpsc::channel();
    source.open(
        &longgop,
        None,
        Box::new(move |r| {
            let _ = first_tx.send(r);
        }),
    );
    source.open(
        &cfr,
        None,
        Box::new(move |r| {
            let _ = second_tx.send(r);
        }),
    );

    assert_eq!(
        first_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("first"),
        Err(SourceError::Stale)
    );
    let second = second_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("second")
        .expect("second ok");
    assert_eq!(second.pts.len(), 48);
}

// parity: Fixture.CancelledReadsResolveOnceAndLateResultsAreDropped
#[test]
fn cancelled_reads_resolve_once_and_late_results_are_dropped() {
    let dir = FixtureDir::new("cancel-reads");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &dir.fixture("cfr"), Duration::from_secs(30));
    assert!(res.is_ok());

    let results = Arc::new(Mutex::new(Vec::<Result<IndexedFrame, SourceError>>::new()));
    let r1 = Arc::clone(&results);
    let r2 = Arc::clone(&results);
    source.frame(
        3,
        Box::new(move |r| {
            r1.lock().expect("lock").push(r);
        }),
    );
    source.frame(
        4,
        Box::new(move |r| {
            r2.lock().expect("lock").push(r);
        }),
    );
    source.cancel_reads();

    {
        let guard = results.lock().expect("lock");
        assert_eq!(guard.len(), 2);
        assert_eq!(guard[0], Err(SourceError::Cancelled));
        assert_eq!(guard[1], Err(SourceError::Cancelled));
    }

    let next = frame_sync(&source, 5).expect("frame 5");
    assert_eq!(barcode(&next), 5);
    assert_eq!(results.lock().expect("lock").len(), 2);
}

// parity: Fixture.HelperLossIsReportedAndAReopenRecovers
#[test]
fn helper_loss_is_reported_and_a_reopen_recovers() {
    let dir = FixtureDir::new("helper-loss");
    let longgop = dir.fixture("longgop");
    let cfr = dir.fixture("cfr");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &longgop, Duration::from_secs(30));
    assert!(res.is_ok());

    let (tx, rx) = mpsc::channel();
    source.frame(
        299,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    source.stop_helper();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).expect("pending"),
        Err(SourceError::HelperLost)
    );

    let (reopened, _) = open_sync(&source, &cfr, Duration::from_secs(30));
    assert!(reopened.is_ok());
    let f = frame_sync(&source, 5).expect("frame 5");
    assert_eq!(barcode(&f), 5);
}

// parity: Fixture.HelperLossClosesTheGenerationUntilAnExplicitRestart
#[test]
fn helper_loss_closes_the_generation_until_an_explicit_restart() {
    let dir = FixtureDir::new("helper-loss-restart");
    let longgop = dir.fixture("longgop");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &longgop, Duration::from_secs(30));
    assert!(res.is_ok());
    assert!(source.last_helper_startup_ms() > 0.0);

    let session = source.helper_session();
    let gen_before = source.generation();
    let lost = Arc::new(Mutex::new(Vec::<u64>::new()));
    let lost_cb = Arc::clone(&lost);
    source.on_helper_lost(move |g| lost_cb.lock().expect("lock").push(g));

    let (tx, rx) = mpsc::channel();
    source.frame(
        299,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    source.stop_helper();

    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).expect("pending"),
        Err(SourceError::HelperLost)
    );
    assert!(source.is_helper_lost());
    assert_eq!(*lost.lock().expect("lock"), vec![gen_before]);
    assert_eq!(frame_sync(&source, 6), Err(SourceError::HelperLost));
    assert_eq!(source.helper_session(), session);

    let (rtx, rrx) = mpsc::channel();
    source.restart(
        None,
        Box::new(move |r| {
            let _ = rtx.send(r);
        }),
    );
    let restarted = rrx
        .recv_timeout(Duration::from_secs(30))
        .expect("restarted");
    assert!(restarted.is_ok());
    assert!(!source.is_helper_lost());
    assert!(source.helper_session() > session);
    let f = frame_sync(&source, 6).expect("frame 6");
    assert_eq!(barcode(&f), 6);
}

// parity: Fixture.CloseLetsGoOfTheFile
#[test]
fn close_lets_go_of_the_file() {
    let dir = FixtureDir::new("close-file");
    let cfr = dir.fixture("cfr");
    let clip = dir.dir.join("clip.mkv");
    fs::copy(&cfr, &clip).expect("copy clip");

    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &clip, Duration::from_secs(30));
    assert!(res.is_ok());
    assert_eq!(barcode(&frame_sync(&source, 3).expect("frame 3")), 3);
    if cfg!(any(target_os = "linux", windows)) {
        assert!(helper_holds_file(source.helper_pid(), &clip));
    }

    let (ptx, prx) = mpsc::channel();
    source.frame(
        7,
        Box::new(move |r| {
            let _ = ptx.send(r);
        }),
    );
    source.close();
    assert_eq!(
        prx.recv_timeout(Duration::from_secs(5)).expect("cancelled"),
        Err(SourceError::Cancelled)
    );
    assert!(wait_until(Duration::from_secs(5), || {
        !helper_holds_file(source.helper_pid(), &clip)
    }));
    assert_eq!(frame_sync(&source, 0), Err(SourceError::NotOpen));

    let (rtx, rrx) = mpsc::channel();
    assert_eq!(
        source.restart(
            None,
            Box::new(move |r| {
                let _ = rtx.send(r);
            }),
        ),
        0
    );
    assert_eq!(
        rrx.recv_timeout(Duration::from_secs(5)).expect("restart"),
        Err(SourceError::NotOpen)
    );

    let (reopened, _) = open_sync(&source, &clip, Duration::from_secs(30));
    assert!(reopened.is_ok());
    assert_eq!(barcode(&frame_sync(&source, 5).expect("frame 5")), 5);
}

// parity: Fixture.CloseDuringAnOpenLetsGoOfTheFile
#[test]
fn close_during_an_open_lets_go_of_the_file() {
    let dir = FixtureDir::new("close-during-open");
    let longgop = dir.fixture("longgop");
    let clip = dir.dir.join("clip.mkv");
    fs::copy(&longgop, &clip).expect("copy clip");

    let source = IndexedSource::new(helper_binary());
    let (tx, rx) = mpsc::channel();
    source.open(
        &clip,
        None,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    source.close();
    let res = rx.recv_timeout(Duration::from_secs(30)).expect("open");
    assert!(res.is_err());
    assert!(wait_until(Duration::from_secs(5), || {
        !helper_holds_file(source.helper_pid(), &clip)
    }));
    assert_eq!(frame_sync(&source, 0), Err(SourceError::NotOpen));
}

// parity: Fixture.FrameTransferObservation
#[test]
fn frame_transfer_observation() {
    let dir = FixtureDir::new("transfer");
    let source = IndexedSource::new(helper_binary());
    let (res, _) = open_sync(&source, &dir.fixture("cfr"), Duration::from_secs(30));
    assert!(res.is_ok());
    let mut bytes = 0usize;
    for i in 0..48 {
        let f = frame_sync(&source, i).expect("frame");
        bytes += f.bgra.len();
    }
    assert_eq!(bytes, 48 * 320 * 240 * 4);
}

// parity: Fixture.Bt601LimitedRangeIsConvertedWithItsTags
#[test]
fn bt601_limited_range_is_converted_with_its_tags() {
    let dir = FixtureDir::new("bt601");
    let source = IndexedSource::new(helper_binary());
    assert!(
        color_error(
            &source,
            &dir,
            "color601",
            ColorCase {
                kr: 0.299,
                kb: 0.114,
                full: false,
            },
        ) <= 3
    );
}

// parity: Fixture.Bt709LimitedRangeIsConvertedWithItsTags
#[test]
fn bt709_limited_range_is_converted_with_its_tags() {
    let dir = FixtureDir::new("bt709");
    let source = IndexedSource::new(helper_binary());
    assert!(
        color_error(
            &source,
            &dir,
            "color709",
            ColorCase {
                kr: 0.2126,
                kb: 0.0722,
                full: false,
            },
        ) <= 3
    );
}

// parity: Fixture.Bt709FullRangeIsConvertedWithItsTags
#[test]
fn bt709_full_range_is_converted_with_its_tags() {
    let dir = FixtureDir::new("bt709full");
    let source = IndexedSource::new(helper_binary());
    assert!(
        color_error(
            &source,
            &dir,
            "color709full",
            ColorCase {
                kr: 0.2126,
                kb: 0.0722,
                full: true,
            },
        ) <= 3
    );
}

// parity: Fixture.ColorControlsDetectAWrongMatrixOrRange
#[test]
fn color_controls_detect_a_wrong_matrix_or_range() {
    let dir = FixtureDir::new("color-controls");
    let source = IndexedSource::new(helper_binary());
    assert!(
        color_error(
            &source,
            &dir,
            "color709",
            ColorCase {
                kr: 0.299,
                kb: 0.114,
                full: false,
            },
        ) > 20
    );
    assert!(
        color_error(
            &source,
            &dir,
            "color709full",
            ColorCase {
                kr: 0.2126,
                kb: 0.0722,
                full: false,
            },
        ) > 10
    );
}

// parity: Fixture.OpenReportsTheFramesMatrixAndRange
#[test]
fn open_reports_the_frames_matrix_and_range() {
    let dir = FixtureDir::new("matrix-range");
    let source = IndexedSource::new(helper_binary());

    let t = open_sync(&source, &dir.fixture("color709"), Duration::from_secs(30))
        .0
        .expect("color709");
    assert_eq!(t.color_space, 1);
    assert_eq!(t.color_range, 1);

    let t = open_sync(
        &source,
        &dir.fixture("color709full"),
        Duration::from_secs(30),
    )
    .0
    .expect("color709full");
    assert_eq!(t.color_range, 2);

    let t = open_sync(&source, &dir.fixture("color601"), Duration::from_secs(30))
        .0
        .expect("color601");
    assert_eq!(t.color_space, 6);

    let t = open_sync(&source, &dir.fixture("colorhd"), Duration::from_secs(30))
        .0
        .expect("colorhd");
    assert_eq!(t.color_space, 2);
    assert_eq!(t.width, 1280);
}

// parity: Fixture.OpenReportsTheFramesPrimariesAndTransfer
#[test]
fn open_reports_the_frames_primaries_and_transfer() {
    let dir = FixtureDir::new("primaries-transfer");
    let source = IndexedSource::new(helper_binary());

    let t = open_sync(&source, &dir.fixture("color709"), Duration::from_secs(30))
        .0
        .expect("color709");
    assert_eq!(t.color_primaries, PRIMARIES_BT709);
    assert_eq!(t.transfer, TRANSFER_BT709);

    let t = open_sync(&source, &dir.fixture("colorhdr"), Duration::from_secs(30))
        .0
        .expect("colorhdr");
    assert_eq!(t.color_primaries, PRIMARIES_BT2020);
    assert_eq!(t.transfer, TRANSFER_PQ);
}

// parity: Fixture.InputMatrixConvertsTheFollowingFrames
#[test]
fn input_matrix_converts_the_following_frames() {
    let dir = FixtureDir::new("input-matrix");
    let source = IndexedSource::new(helper_binary());
    open_sync(&source, &dir.fixture("color709"), Duration::from_secs(30))
        .0
        .expect("open");

    let before = frame_sync(&source, 5).expect("before");
    assert!(
        frame_color_error(
            &before,
            ColorCase {
                kr: 0.2126,
                kb: 0.0722,
                full: false,
            },
        ) <= 3
    );

    set_input_matrix_sync(&source, 5, 1).expect("set 601");
    let as_601 = frame_sync(&source, 5).expect("as 601");
    assert!(
        frame_color_error(
            &as_601,
            ColorCase {
                kr: 0.299,
                kb: 0.114,
                full: false,
            },
        ) <= 3
    );
    assert!(
        frame_color_error(
            &as_601,
            ColorCase {
                kr: 0.2126,
                kb: 0.0722,
                full: false,
            },
        ) > 20
    );

    set_input_matrix_sync(&source, 1, 1).expect("set 709");
    let again = frame_sync(&source, 5).expect("again");
    assert!(
        frame_color_error(
            &again,
            ColorCase {
                kr: 0.2126,
                kb: 0.0722,
                full: false,
            },
        ) <= 3
    );
}

// parity: Fixture.UntaggedHdTakesTheGuessedMatrixOnlyWhenSet
#[test]
fn untagged_hd_takes_the_guessed_matrix_only_when_set() {
    let dir = FixtureDir::new("untagged-hd");
    let source = IndexedSource::new(helper_binary());
    open_sync(&source, &dir.fixture("colorhd"), Duration::from_secs(30))
        .0
        .expect("open");

    let plain = frame_sync(&source, 5).expect("plain");
    assert!(
        frame_color_error(
            &plain,
            ColorCase {
                kr: 0.299,
                kb: 0.114,
                full: false,
            },
        ) <= 3
    );

    set_input_matrix_sync(&source, 1, 0).expect("set 709");
    let as_709 = frame_sync(&source, 5).expect("as 709");
    assert!(
        frame_color_error(
            &as_709,
            ColorCase {
                kr: 0.2126,
                kb: 0.0722,
                full: false,
            },
        ) <= 3
    );
}

// parity: Fixture.ShrunkFramesContinueAcrossRequestsAndFollowTheInputMatrix
#[test]
fn shrunk_frames_continue_across_requests_and_follow_the_input_matrix() {
    let dir = FixtureDir::new("shrunk-matrix");
    let source = IndexedSource::new(helper_binary());
    let t = open_sync(&source, &dir.fixture("color709"), Duration::from_secs(30))
        .0
        .expect("open");
    let last = t.pts.len() as i32 - 1;
    let mut from = 0;
    while from + 3 <= last {
        expect_shrunk_like_frames(&source, from, from + 3, 1, 32, false);
        from += 4;
    }
    set_input_matrix_sync(&source, 5, 1).expect("set matrix");
    expect_shrunk_like_frames(&source, 0, last, 2, 32, false);
}

// parity: Fixture.ShrunkFramesOutsideTheVideoFail
#[test]
fn shrunk_frames_outside_the_video_fail() {
    let dir = FixtureDir::new("shrunk-oos");
    let source = IndexedSource::new(helper_binary());
    let t = open_sync(&source, &dir.fixture("cfr"), Duration::from_secs(30))
        .0
        .expect("open");
    assert_eq!(
        shrunk_sync(&source, 0, t.pts.len() as i32, 1, 16, true),
        Err(SourceError::EndOfStream)
    );
    assert_eq!(
        shrunk_sync(&source, 5, 4, 1, 16, true),
        Err(SourceError::EndOfStream)
    );
}

// parity: Fixture.IdleBatchDecodersClose
#[test]
fn idle_batch_decoders_close() {
    let dir = FixtureDir::new("idle-batch");
    let source = IndexedSource::new(helper_binary());
    source.set_batch_idle(Duration::from_millis(3000));
    let t = open_sync(&source, &dir.fixture("longgop"), Duration::from_secs(30))
        .0
        .expect("open");
    assert_eq!(open_batch_decoders_sync(&source), 0);
    shrunk_sync(&source, 0, t.pts.len() as i32 - 1, 1, 16, true).expect("batch");
    let open = open_batch_decoders_sync(&source);
    assert!((1..=4).contains(&open), "open decoders: {open}");
    assert!(wait_until(Duration::from_secs(15), || {
        open_batch_decoders_sync(&source) == 0
    }));
    expect_shrunk_like_frames(&source, 0, 7, 1, 16, true);
    expect_shrunk_like_frames(&source, 0, 7, 1, 16, true);
}

// parity: Fixture.UnreadableFilesFailExplicitly
#[test]
fn unreadable_files_fail_explicitly() {
    let dir = FixtureDir::new("unreadable");
    let source = IndexedSource::new(helper_binary());
    let missing = dir.dir.join("missing.mkv");
    let (res, _) = open_sync(&source, &missing, Duration::from_secs(30));
    assert_eq!(res, Err(SourceError::InvalidInput));
    let failure = source.open_failure().expect("open failure");
    assert_eq!(failure.stage, OpenStage::Indexer);
    assert!(!failure.message.is_empty());

    let (ok, _) = open_sync(&source, &dir.fixture("cfr"), Duration::from_secs(30));
    assert!(ok.is_ok());
    assert_eq!(source.open_failure(), None);
}
