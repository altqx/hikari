use hikari_ass::load_ass;
use hikari_document::{
    BackgroundLoadOptions, DocumentId, LoadCompletion, LoadError, ReloadTarget, WakeFn,
};
use hikari_task_pool::TaskPool;
use hikari_workspace::{
    BackgroundOpenCoordinator, OpenEntryPoint, OpenJobId, PROGRESS_TOAST_DELAY,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-bgopen-{prefix}-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SAMPLE_ASS: &[u8] = b"[Script Info]\nTitle: BG\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n";

fn wake_channel() -> (WakeFn, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    let wake: WakeFn = Arc::new(move || {
        let _ = tx.send(());
    });
    (wake, rx)
}

fn wait_for_completions(
    coord: &mut BackgroundOpenCoordinator,
    wake_rx: &mpsc::Receiver<()>,
    expected: usize,
) -> Vec<(OpenJobId, OpenEntryPoint, LoadCompletion)> {
    let mut collected = coord.poll_completions();
    while collected.len() < expected {
        wake_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("wake notification before timeout");
        collected.extend(coord.poll_completions());
    }
    collected
}

#[test]
fn background_open_defers_toast_and_loads_off_thread() {
    let dir = TempDir::new("toast");
    let path = dir.path().join("script.ass");
    fs::write(&path, SAMPLE_ASS).unwrap();

    let pool = TaskPool::new(2);
    let mut coord = BackgroundOpenCoordinator::new();
    let (wake, wake_rx) = wake_channel();
    let t0 = Instant::now();
    let job = coord.start(
        &pool,
        path.clone(),
        OpenEntryPoint::FileOpen,
        None,
        Some(wake),
        t0,
    );
    assert_eq!(coord.active_count(), 1);

    let early = coord.toast_states(t0 + Duration::from_millis(100));
    if let Some(state) = early.first() {
        assert_eq!(state.job, job);
        assert!(!state.visible);
    }
    let late = coord.toast_states(t0 + PROGRESS_TOAST_DELAY);
    if let Some(state) = late.first() {
        assert!(state.visible);
    }

    let completed = wait_for_completions(&mut coord, &wake_rx, 1);
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].0, job);
    assert_eq!(completed[0].1, OpenEntryPoint::FileOpen);
    match &completed[0].2 {
        LoadCompletion::Loaded(staged) => {
            assert_eq!(staged.path, path);
            assert_eq!(staged.loaded.document.lines().count(), 1);
        }
        other => panic!("expected Loaded, got {other:?}"),
    }
    assert_eq!(coord.active_count(), 0);
}

#[test]
fn background_open_deduplicates_paths_and_cancels_on_tab_close() {
    let dir = TempDir::new("dedupe-close");
    let gated_path = dir.path().join("slow.ytt");
    fs::write(&gated_path, b"payload").unwrap();

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let first_call = std::sync::atomic::AtomicBool::new(true);

    let pool = TaskPool::new(2);
    let mut coord = BackgroundOpenCoordinator::new();
    coord.set_load_options(BackgroundLoadOptions {
        import_hook: Some(Arc::new(move |_, ext, _| {
            if ext != "ytt" {
                return None;
            }
            if first_call.swap(false, Ordering::SeqCst) {
                let _ = entered_tx.send(());
                let _ = release_rx
                    .lock()
                    .ok()
                    .and_then(|rx| rx.recv_timeout(Duration::from_secs(5)).ok());
            }
            Some(Ok(load_ass(SAMPLE_ASS)))
        })),
        ..BackgroundLoadOptions::default()
    });

    let (wake, wake_rx) = wake_channel();
    let t0 = Instant::now();
    let job_a = coord.start(
        &pool,
        gated_path.clone(),
        OpenEntryPoint::Explorer,
        None,
        Some(Arc::clone(&wake)),
        t0,
    );
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker entered gated import_hook");

    let coalesced = coord.start(
        &pool,
        gated_path.clone(),
        OpenEntryPoint::Recent,
        None,
        Some(Arc::clone(&wake)),
        t0,
    );
    assert_eq!(coalesced, job_a);
    assert_eq!(coord.job_for_path(&gated_path, None), Some(job_a));
    assert_eq!(coord.active_count(), 1);

    let reload_target = ReloadTarget {
        document: DocumentId(7),
        expected_generation: 1,
        expected_revision: 1,
    };
    let reload_job = coord.start(
        &pool,
        gated_path.clone(),
        OpenEntryPoint::ChangedOnDiskReload,
        Some(reload_target),
        Some(Arc::clone(&wake)),
        t0,
    );
    assert_ne!(reload_job, job_a);

    let tab_a = DocumentId(42);
    assert!(coord.bind_tab(job_a, tab_a));
    assert_eq!(coord.tab_for_job(job_a), Some(tab_a));
    assert_eq!(coord.job_for_tab(tab_a), Some(job_a));
    assert!(
        coord
            .toast_states(t0 + PROGRESS_TOAST_DELAY)
            .iter()
            .any(|s| s.job == job_a && s.tab == Some(tab_a) && s.visible)
    );

    assert_eq!(coord.close_tab(tab_a), Some(job_a));
    assert_eq!(coord.job_for_tab(tab_a), None);
    assert_eq!(coord.job_for_path(&gated_path, None), None);
    assert!(
        coord
            .toast_states(t0 + PROGRESS_TOAST_DELAY)
            .iter()
            .all(|s| s.job != job_a)
    );

    let reopened = coord.start(
        &pool,
        gated_path.clone(),
        OpenEntryPoint::FileOpen,
        None,
        Some(wake),
        t0,
    );
    assert_ne!(reopened, job_a);

    release_tx.send(()).unwrap();
    let completions = wait_for_completions(&mut coord, &wake_rx, 2);
    pool.wait_idle();
    assert!(coord.poll_completions().is_empty());
    assert!(completions.iter().all(|(id, _, _)| *id != job_a));
    assert!(
        completions
            .iter()
            .any(|(id, _, c)| *id == reopened && matches!(c, LoadCompletion::Loaded(_)))
    );
    assert!(
        completions
            .iter()
            .any(|(id, _, c)| *id == reload_job && matches!(c, LoadCompletion::Loaded(_)))
    );
}

#[test]
fn background_open_session_batch_tracks_mixed_outcomes_and_cancel_all() {
    let dir = TempDir::new("session-batch");
    let ok_path = dir.path().join("ok.ass");
    let missing_path = dir.path().join("missing.ass");
    let slow_path = dir.path().join("slow.ytt");
    fs::write(&ok_path, SAMPLE_ASS).unwrap();
    fs::write(&slow_path, b"slow").unwrap();

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);

    let pool = TaskPool::new(3);
    let mut coord = BackgroundOpenCoordinator::new();
    coord.set_load_options(BackgroundLoadOptions {
        import_hook: Some(Arc::new(move |_, ext, _| {
            if ext != "ytt" {
                return None;
            }
            let _ = entered_tx.send(());
            let _ = release_rx
                .lock()
                .ok()
                .and_then(|rx| rx.recv_timeout(Duration::from_secs(5)).ok());
            Some(Ok(load_ass(SAMPLE_ASS)))
        })),
        ..BackgroundLoadOptions::default()
    });

    let (wake, wake_rx) = wake_channel();
    let (batch, jobs) = coord.start_session_batch(
        &pool,
        vec![
            ok_path.clone(),
            missing_path.clone(),
            slow_path.clone(),
            ok_path,
        ],
        Some(wake),
        Instant::now(),
    );
    assert_eq!(jobs.len(), 4);
    assert_eq!(jobs[0], jobs[3]);
    let initial = coord.batch_status(batch).expect("batch exists");
    assert_eq!(initial.total, 3);
    assert_eq!(initial.pending, 3);
    assert!(!initial.is_finished());

    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("slow batch item entered worker");

    let first_two = wait_for_completions(&mut coord, &wake_rx, 2);
    assert!(
        first_two
            .iter()
            .any(|(_, _, c)| matches!(c, LoadCompletion::Loaded(_)))
    );
    assert!(first_two.iter().any(|(_, _, c)| matches!(
        c,
        LoadCompletion::Failed {
            error: LoadError::NotFound,
            ..
        }
    )));
    let mid = coord.batch_status(batch).unwrap();
    assert_eq!((mid.completed, mid.failed, mid.pending), (1, 1, 1));

    coord.cancel_all();
    assert_eq!(coord.job_for_path(&slow_path, None), None);
    release_tx.send(()).unwrap();
    let last = wait_for_completions(&mut coord, &wake_rx, 1);
    assert_eq!(last.len(), 1);
    assert!(matches!(last[0].2, LoadCompletion::Cancelled { .. }));

    let done = coord.batch_status(batch).unwrap();
    assert_eq!(done.total, 3);
    assert_eq!(done.completed, 1);
    assert_eq!(done.failed, 1);
    assert_eq!(done.cancelled, 1);
    assert_eq!(done.pending, 0);
    assert!(done.is_finished());
    assert_eq!(coord.active_count(), 0);
}
