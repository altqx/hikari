#![forbid(unsafe_code)]

use hikari_video::indexed_source::{
    DecodeThreads, IndexedSource, OpenFailure, OpenStage, SourceError, SourceTimeline,
    progress_permille,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

fn failing_helper_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-failing-media-helper"))
}

// parity: DecodeThreads.SeeksAndBatchesDecodeOnHalfTheCoresUpToTwo
#[test]
fn seeks_and_batches_decode_on_half_the_cores_up_to_two() {
    let threads = DecodeThreads::default();
    let cores = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1) as i32;
    let expected = (cores / 2).clamp(1, 2);
    assert_eq!(threads.seek, expected, "{cores} cores");
    assert_eq!(threads.batch, expected, "{cores} cores");
}

// parity: Fixture.RestartBeforeAnyOpenIsRefused
#[test]
fn restart_before_any_open_is_refused() {
    let source = IndexedSource::new(failing_helper_binary());
    let (tx, rx) = mpsc::channel();
    let generation = source.restart(
        None,
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    assert_eq!(generation, 0);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).expect("result"),
        Err(SourceError::NotOpen)
    );
}

// parity: Fixture.AMissingHelperFailsEveryOpenWithoutCrashing
#[test]
fn a_missing_helper_fails_every_open_without_crashing() {
    let missing_path = std::env::temp_dir().join("hikari-no-such-media-helper-definitely-missing");
    let missing = Arc::new(IndexedSource::new(missing_path));
    let errors = Arc::new(Mutex::new(Vec::<SourceError>::new()));
    let (tx, rx) = mpsc::channel();

    let missing_inner = Arc::clone(&missing);
    let errors_inner = Arc::clone(&errors);
    missing.open(
        "/clips/cfr.mkv",
        None,
        Box::new(move |first| {
            let err1 = first.err().unwrap_or(SourceError::Stale);
            errors_inner.lock().expect("lock").push(err1);
            let errors_second = Arc::clone(&errors_inner);
            missing_inner.open(
                "/clips/cfr.mkv",
                None,
                Box::new(move |second| {
                    let err2 = second.err().unwrap_or(SourceError::Stale);
                    errors_second.lock().expect("lock").push(err2);
                    let _ = tx.send(());
                }),
            );
        }),
    );

    rx.recv_timeout(Duration::from_secs(10))
        .expect("both opens resolved");
    let seen = errors.lock().expect("lock").clone();
    assert_eq!(
        seen,
        vec![
            SourceError::MissingDependency,
            SourceError::MissingDependency
        ]
    );
}

// parity: FailingHelperFixture.EachStageAndItsTextReachThePort
#[test]
fn each_stage_and_its_text_reach_the_port() {
    let failing = Arc::new(IndexedSource::new(failing_helper_binary()));
    let cases = [
        (
            "/clips/indexer.mkv",
            OpenStage::Indexer,
            SourceError::InvalidInput,
            "fake indexer error",
        ),
        (
            "/clips/indexing.mkv",
            OpenStage::Indexing,
            SourceError::BackendFailure,
            "fake indexing error",
        ),
        (
            "/clips/source.mkv",
            OpenStage::Source,
            SourceError::BackendFailure,
            "fake source error",
        ),
        (
            "/clips/convert.mkv",
            OpenStage::Convert,
            SourceError::BackendFailure,
            "fake convert error",
        ),
        (
            "/clips/other.mkv",
            OpenStage::Host,
            SourceError::BackendFailure,
            "no such stage",
        ),
    ];

    for (file, stage, error, text) in cases {
        let (tx, rx) =
            mpsc::channel::<(Result<SourceTimeline, SourceError>, Option<OpenFailure>)>();
        let failing_cb = Arc::clone(&failing);
        failing.open(
            file,
            None,
            Box::new(move |res| {
                let seen = failing_cb.open_failure();
                let _ = tx.send((res, seen));
            }),
        );
        let (res, seen) = rx.recv_timeout(Duration::from_secs(10)).expect(file);
        assert_eq!(res, Err(error), "{file}");
        let failure = seen.unwrap_or_else(|| panic!("expected open_failure for {file}"));
        assert_eq!(failure.stage, stage, "{file}");
        assert_eq!(failure.message, text, "{file}");
    }
}

#[test]
fn mock_helper_round_trips_open_chunked_frame_matrix_batch_loss_and_close() {
    let source = Arc::new(IndexedSource::with_args(
        failing_helper_binary(),
        ["--mock"],
    ));
    let progress = Arc::new(Mutex::new(Vec::<(i64, i64)>::new()));
    let progress_cb = Arc::clone(&progress);
    let (tx, rx) = mpsc::channel();
    source.open(
        "/clips/cfr.mkv",
        Some(Arc::new(move |done, total| {
            progress_cb.lock().expect("lock").push((done, total));
        })),
        Box::new(move |res| {
            let _ = tx.send(res);
        }),
    );
    let tl = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("open")
        .expect("ok");
    assert_eq!(tl.pts.len(), 8);
    assert_eq!(progress.lock().expect("lock").len(), 2);
    assert_eq!(progress_permille(50, 100), 500);
    assert!(source.last_helper_startup_ms() > 0.0);

    let (ftx, frx) = mpsc::channel();
    source.frame(
        3,
        Box::new(move |res| {
            let _ = ftx.send(res);
        }),
    );
    let f = frx
        .recv_timeout(Duration::from_secs(10))
        .expect("frame")
        .expect("ok");
    assert_eq!(f.bgra.len(), 32 * 32 * 4);
    assert_eq!(f.bgra[0], 4);

    let (mtx, mrx) = mpsc::channel();
    source.set_input_matrix(
        5,
        1,
        Box::new(move |res| {
            let _ = mtx.send(res);
        }),
    );
    mrx.recv_timeout(Duration::from_secs(10))
        .expect("matrix")
        .expect("ok");

    let (ftx2, frx2) = mpsc::channel();
    source.frame(
        3,
        Box::new(move |res| {
            let _ = ftx2.send(res);
        }),
    );
    let f2 = frx2
        .recv_timeout(Duration::from_secs(10))
        .expect("frame2")
        .expect("ok");
    assert_eq!(f2.bgra[0], 8);

    let (btx, brx) = mpsc::channel();
    source.shrunk_frames(
        0,
        6,
        2,
        16,
        true,
        Box::new(move |res| {
            let _ = btx.send(res);
        }),
    );
    let batch = brx
        .recv_timeout(Duration::from_secs(10))
        .expect("batch")
        .expect("ok");
    assert_eq!(batch.pixels.len(), 4);
    assert_eq!((batch.width, batch.height), (16, 16));

    let (dtx, drx) = mpsc::channel();
    source.open_batch_decoders(Box::new(move |res| {
        let _ = dtx.send(res);
    }));
    assert_eq!(
        drx.recv_timeout(Duration::from_secs(10))
            .expect("decoders")
            .expect("ok"),
        1
    );

    let (htx, hrx) = mpsc::channel();
    source.open(
        "/clips/huge.mkv",
        None,
        Box::new(move |res| {
            let _ = htx.send(res);
        }),
    );
    hrx.recv_timeout(Duration::from_secs(10))
        .expect("open huge")
        .expect("ok");
    let (hftx, hfrx) = mpsc::channel();
    source.frame(
        1,
        Box::new(move |res| {
            let _ = hftx.send(res);
        }),
    );
    let huge = hfrx
        .recv_timeout(Duration::from_secs(15))
        .expect("huge frame")
        .expect("ok");
    assert_eq!(huge.bgra.len(), 4096 * 4200 * 4);

    let lost_gens = Arc::new(Mutex::new(Vec::<u64>::new()));
    let lost_cb = Arc::clone(&lost_gens);
    source.on_helper_lost(move |g| lost_cb.lock().expect("lock").push(g));
    let prev_session = source.helper_session();
    let prev_gen = source.generation();
    source.stop_helper();
    assert!(source.is_helper_lost());
    assert_eq!(*lost_gens.lock().expect("lock"), vec![prev_gen]);

    let (rtx, rrx) = mpsc::channel();
    source.restart(
        None,
        Box::new(move |res| {
            let _ = rtx.send(res);
        }),
    );
    rrx.recv_timeout(Duration::from_secs(10))
        .expect("restart")
        .expect("ok");
    assert!(!source.is_helper_lost());
    assert!(source.helper_session() > prev_session);

    source.close();
    let (ctx, crx) = mpsc::channel();
    source.frame(
        0,
        Box::new(move |res| {
            let _ = ctx.send(res);
        }),
    );
    assert_eq!(
        crx.recv_timeout(Duration::from_secs(5)).expect("closed"),
        Err(SourceError::NotOpen)
    );

    let cancel_source = Arc::clone(&source);
    let cancel_progress_calls = Arc::new(AtomicUsize::new(0));
    let cancel_progress_cb = Arc::clone(&cancel_progress_calls);
    let (cancel_tx, cancel_rx) = mpsc::channel();
    source.open(
        "/clips/cfr.mkv",
        Some(Arc::new(move |_, _| {
            cancel_progress_cb.fetch_add(1, Ordering::AcqRel);
            cancel_source.cancel_open();
        })),
        Box::new(move |res| {
            let _ = cancel_tx.send(res);
        }),
    );
    assert_eq!(
        cancel_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("cancelled open"),
        Err(SourceError::Cancelled)
    );
    assert_eq!(cancel_progress_calls.load(Ordering::Acquire), 1);

    let (after_cancel_ftx, after_cancel_frx) = mpsc::channel();
    source.frame(
        0,
        Box::new(move |res| {
            let _ = after_cancel_ftx.send(res);
        }),
    );
    assert_eq!(
        after_cancel_frx
            .recv_timeout(Duration::from_secs(5))
            .expect("not open after cancel"),
        Err(SourceError::NotOpen)
    );

    let (reopen_tx, reopen_rx) = mpsc::channel();
    source.open(
        "/clips/cfr.mkv",
        None,
        Box::new(move |res| {
            let _ = reopen_tx.send(res);
        }),
    );
    assert_eq!(
        reopen_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("reopen after cancel")
            .expect("ok")
            .pts
            .len(),
        8
    );
}
