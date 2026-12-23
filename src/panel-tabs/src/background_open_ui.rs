use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Entity};
use hikari_document::{DocumentId, LoadError, LoadPhase, LoadProgress};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{ToastHost, ToastLevel};
use hikari_workspace::{OpenJobId, OpenToastState};

/// Callback invoked when the user clicks Cancel on a loading progress toast.
pub type CancelOpenCallback = Arc<dyn Fn(OpenJobId) + Send + Sync>;

/// Result of polling a background document open or in-place reload on the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundOpenOutcome {
    Loaded {
        job: OpenJobId,
        tab: DocumentId,
        path: PathBuf,
        reloaded: bool,
    },
    Cancelled {
        job: OpenJobId,
        tab: Option<DocumentId>,
        path: PathBuf,
    },
    Failed {
        job: OpenJobId,
        tab: Option<DocumentId>,
        path: PathBuf,
        error: LoadError,
    },
}

/// Formats a non-zero byte count as a compact human-readable file size.
pub fn format_open_file_size(bytes: u64) -> Option<String> {
    if bytes == 0 {
        return None;
    }
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        Some(format!("{:.1} GiB", b / GIB))
    } else if b >= MIB {
        Some(format!("{:.1} MiB", b / MIB))
    } else if b >= KIB {
        Some(format!("{:.1} KiB", b / KIB))
    } else {
        Some(format!("{bytes} B"))
    }
}

/// Formats a localized loading progress toast label with file name, known size, and stage.
pub fn format_open_toast_message(i18n: &I18n, state: &OpenToastState) -> String {
    let name = state
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| state.path.to_string_lossy().into_owned());
    let size = format_open_file_size(state.progress.total_bytes);
    let parsing = matches!(state.progress.phase, LoadPhase::Parsing);
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    match (parsing, size) {
        (true, Some(size)) => {
            args.set("arg2", size);
            i18n.format("documents-opening-file-parsing-size", &args)
        }
        (true, None) => i18n.format("documents-opening-file-parsing", &args),
        (false, Some(size)) => {
            args.set("arg2", size);
            i18n.format("documents-opening-file-reading-size", &args)
        }
        (false, None) => i18n.format("documents-opening-file-reading", &args),
    }
}

/// Converts [`LoadProgress`] into an optional `0.0..=1.0` progress bar fraction (`None` when size is unknown).
pub fn open_progress_fraction(progress: LoadProgress) -> Option<f32> {
    if progress.total_bytes == 0 && !matches!(progress.phase, LoadPhase::Done) {
        None
    } else {
        let frac = progress.fraction();
        frac.is_finite().then(|| frac.clamp(0.0, 1.0))
    }
}

/// Synchronizes delayed [`OpenToastState`] snapshots from `BackgroundOpenCoordinator` into [`ToastHost`].
#[derive(Default)]
pub struct OpenToastSync {
    active: BTreeMap<OpenJobId, u64>,
}

impl OpenToastSync {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn toast_id(&self, job: OpenJobId) -> Option<u64> {
        self.active.get(&job).copied().filter(|&id| id != 0)
    }

    pub fn active_count(&self) -> usize {
        self.active.values().filter(|&&id| id != 0).count()
    }

    /// Reconciles visible background-open jobs against `toasts`, pushing new toasts after `PROGRESS_TOAST_DELAY`,
    /// updating progress in place, and dismissing completed or cancelled jobs immediately.
    pub fn sync(
        &mut self,
        states: &[OpenToastState],
        i18n: &I18n,
        toasts: &Entity<ToastHost>,
        on_cancel: &CancelOpenCallback,
        cx: &mut App,
    ) {
        let visible_jobs: BTreeSet<OpenJobId> =
            states.iter().filter(|s| s.visible).map(|s| s.job).collect();

        let gone: Vec<OpenJobId> = self
            .active
            .keys()
            .copied()
            .filter(|job| !visible_jobs.contains(job))
            .collect();
        for job in gone {
            if let Some(toast_id) = self.active.remove(&job)
                && toast_id != 0
            {
                toasts.update(cx, |host, cx| {
                    host.dismiss(toast_id, cx);
                });
            }
        }

        for state in states.iter().filter(|s| s.visible) {
            let message = format_open_toast_message(i18n, state);
            let fraction = open_progress_fraction(state.progress);
            if let Some(&toast_id) = self.active.get(&state.job) {
                if toast_id != 0 {
                    let updated = toasts.update(cx, |host, cx| {
                        host.update_progress(toast_id, message, fraction, cx)
                    });
                    if !updated {
                        self.active.insert(state.job, 0);
                    }
                }
                continue;
            }
            let job = state.job;
            let cancel_cb = Arc::clone(on_cancel);
            let toast_id = toasts.update(cx, |host, cx| {
                host.push_progress(
                    ToastLevel::Info,
                    message,
                    fraction,
                    Some(Cow::Borrowed("documents-cancel")),
                    Some(Arc::new(move |_| cancel_cb(job))),
                    cx,
                )
            });
            self.active.insert(job, toast_id);
        }
    }

    /// Dismisses all loading progress toasts (for example on window close or app quit).
    pub fn clear(&mut self, toasts: &Entity<ToastHost>, cx: &mut App) {
        let ids: Vec<u64> = self
            .active
            .values()
            .copied()
            .filter(|&id| id != 0)
            .collect();
        self.active.clear();
        if !ids.is_empty() {
            toasts.update(cx, |host, cx| {
                for id in ids {
                    host.dismiss(id, cx);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab_bar::TabWorkspaceController;
    use gpui::AppContext as _;
    use hikari_ass::load_ass;
    use hikari_document::{BackgroundLoadOptions, LoadError, WakeFn};
    use hikari_settings::{MemoryStorage, Settings};
    use hikari_shell::I18nEntity;
    use hikari_task_pool::TaskPool;
    use hikari_test_support::run_headless_no_gpu;
    use hikari_workspace::{OpenEntryPoint, PROGRESS_TOAST_DELAY, SessionTab};
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Mutex, mpsc};
    use std::time::{Duration, Instant};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "hikari-panel-tabs-bg-{prefix}-{}-{seq}",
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

    const SAMPLE_ASS: &[u8] = b"[Script Info]\nTitle: Async\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Loaded off-thread\n";

    fn wake_channel() -> (WakeFn, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        let wake: WakeFn = Arc::new(move || {
            let _ = tx.send(());
        });
        (wake, rx)
    }

    fn wait_outcomes(
        ctrl: &mut TabWorkspaceController,
        wake_rx: &mpsc::Receiver<()>,
        expected: usize,
    ) -> Vec<BackgroundOpenOutcome> {
        let mut out = ctrl.poll_background_opens();
        while out.len() < expected {
            wake_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("worker wake before timeout");
            out.extend(ctrl.poll_background_opens());
        }
        out
    }

    #[test]
    fn tab_controller_background_open_lifecycle_reload_close_and_session_batch() {
        let dir = TempDir::new("lifecycle");
        let slow_path = dir.path().join("episode.ytt");
        let fast_path = dir.path().join("ok.ass");
        let missing_path = dir.path().join("missing.ass");
        fs::write(&slow_path, b"slow-v1").unwrap();
        fs::write(&fast_path, SAMPLE_ASS).unwrap();

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let gate_next = Arc::new(AtomicBool::new(true));
        let gate_flag = Arc::clone(&gate_next);

        let pool = TaskPool::new(3);
        let mut ctrl = TabWorkspaceController::new(
            dir.path(),
            Settings::new(MemoryStorage::default()),
            I18n::bundled(),
        );
        ctrl.set_background_load_options(BackgroundLoadOptions {
            import_hook: Some(Arc::new(move |_, ext, _| {
                if ext != "ytt" {
                    return None;
                }
                if gate_flag.swap(false, Ordering::SeqCst) {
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
        let (job1, tab1) = ctrl.start_open_file(
            &pool,
            &slow_path,
            OpenEntryPoint::FileOpen,
            Some(Arc::clone(&wake)),
            t0,
        );
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker entered gated hook");

        assert!(ctrl.is_document_loading(tab1));
        assert!(ctrl.is_tab_loading(0));
        assert!(!ctrl.can_save_tab(0));
        assert!(!ctrl.can_autosave_document(tab1));
        assert!(ctrl.save_as(&dir.path().join("blocked.ass")).is_err());
        assert!(ctrl.last_session_subtitles().is_empty());

        let (dedup_job, dedup_tab) = ctrl.start_open_file(
            &pool,
            &slow_path,
            OpenEntryPoint::Recent,
            Some(Arc::clone(&wake)),
            t0,
        );
        assert_eq!((dedup_job, dedup_tab), (job1, tab1));
        assert_eq!(ctrl.tab_ids().len(), 1);

        let early = ctrl.visible_open_toasts(t0 + Duration::from_millis(100));
        assert_eq!(early.len(), 1);
        assert!(!early[0].visible);
        let late = ctrl.visible_open_toasts(t0 + PROGRESS_TOAST_DELAY);
        assert!(late[0].visible);

        assert!(ctrl.close_tab(tab1));
        assert!(ctrl.tab_ids().is_empty());
        assert!(ctrl.home_visible());
        assert!(
            ctrl.visible_open_toasts(t0 + PROGRESS_TOAST_DELAY)
                .is_empty()
        );

        let (job2, tab2) = ctrl.start_open_file(
            &pool,
            &slow_path,
            OpenEntryPoint::Explorer,
            Some(Arc::clone(&wake)),
            t0,
        );
        assert_ne!(job2, job1);
        release_tx.send(()).unwrap();
        let outcomes = wait_outcomes(&mut ctrl, &wake_rx, 1);
        pool.wait_idle();
        assert!(ctrl.poll_background_opens().is_empty());
        assert_eq!(outcomes.len(), 1);
        assert!(matches!(
            outcomes[0],
            BackgroundOpenOutcome::Loaded {
                job,
                tab,
                reloaded: false,
                ..
            } if job == job2 && tab == tab2
        ));
        assert!(!ctrl.is_document_loading(tab2));
        assert!(ctrl.can_save_tab(0));
        assert!(ctrl.can_autosave_document(tab2));
        assert_eq!(ctrl.last_session_subtitles(), vec!["episode.ytt"]);

        gate_next.store(true, Ordering::SeqCst);
        let reload_job = ctrl
            .start_reload_file(&pool, tab2, Some(Arc::clone(&wake)), t0)
            .expect("reload starts in place");
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("reload entered gated hook");
        assert_eq!(ctrl.tab_ids().len(), 1);
        assert!(ctrl.is_document_loading(tab2));
        assert!(!ctrl.can_save_tab(0));
        assert!(ctrl.cancel_background_open(reload_job));
        release_tx.send(()).unwrap();
        let reload_out = wait_outcomes(&mut ctrl, &wake_rx, 1);
        assert!(matches!(
            reload_out[0],
            BackgroundOpenOutcome::Cancelled { job, tab: Some(t), .. } if job == reload_job && t == tab2
        ));
        assert_eq!(ctrl.tab_ids(), vec![tab2]);
        assert!(!ctrl.is_document_loading(tab2));

        gate_next.store(true, Ordering::SeqCst);
        let (batch, pairs) = ctrl.start_session_batch(
            &pool,
            &[
                SessionTab {
                    subtitles: fast_path.to_string_lossy().into_owned(),
                    video: "ep01.mkv".to_owned(),
                    ..SessionTab::default()
                },
                SessionTab {
                    subtitles: missing_path.to_string_lossy().into_owned(),
                    ..SessionTab::default()
                },
                SessionTab {
                    subtitles: slow_path.to_string_lossy().into_owned(),
                    ..SessionTab::default()
                },
            ],
            Some(wake),
            t0,
        );
        assert_eq!(pairs.len(), 3);
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("batch slow item entered worker");
        let first_two = wait_outcomes(&mut ctrl, &wake_rx, 2);
        assert!(
            first_two
                .iter()
                .any(|o| matches!(o, BackgroundOpenOutcome::Loaded { .. }))
        );
        assert!(first_two.iter().any(|o| matches!(
            o,
            BackgroundOpenOutcome::Failed {
                error: LoadError::NotFound,
                ..
            }
        )));

        ctrl.cancel_all_background_opens();
        release_tx.send(()).unwrap();
        pool.wait_idle();
        let _ = ctrl.poll_background_opens();
        let status = ctrl.background_batch_status(batch).expect("batch tracked");
        assert_eq!((status.total, status.completed, status.failed), (3, 1, 1));
    }

    #[test]
    fn open_toast_sync_delays_until_threshold_updates_and_dismisses_on_cancel() {
        run_headless_no_gpu(|session| async move {
            let cancelled = session.update(|cx| {
                let i18n_entity = cx.new(|_| I18nEntity::bundled());
                let toasts = cx.new(|_| ToastHost::new(i18n_entity));
                let i18n = I18n::bundled();
                let cancelled = Arc::new(Mutex::new(Vec::<OpenJobId>::new()));
                let cancel_log = Arc::clone(&cancelled);
                let on_cancel: CancelOpenCallback = Arc::new(move |job| {
                    if let Ok(mut guard) = cancel_log.lock() {
                        guard.push(job);
                    }
                });

                let mut sync = OpenToastSync::new();
                let job = OpenJobId(9);
                let early = vec![OpenToastState {
                    job,
                    path: PathBuf::from("/tmp/movie.ass"),
                    entry_point: OpenEntryPoint::FileOpen,
                    tab: Some(DocumentId(3)),
                    progress: LoadProgress {
                        phase: LoadPhase::Reading,
                        bytes_processed: 512 * 1024,
                        total_bytes: 2 * 1024 * 1024,
                    },
                    visible: false,
                }];
                sync.sync(&early, &i18n, &toasts, &on_cancel, cx);
                assert_eq!(sync.active_count(), 0);
                assert!(toasts.read(cx).is_empty());

                let reading = vec![OpenToastState {
                    visible: true,
                    ..early[0].clone()
                }];
                sync.sync(&reading, &i18n, &toasts, &on_cancel, cx);
                let tid = sync.toast_id(job).expect("toast shown once visible");
                {
                    let host = toasts.read(cx);
                    let item = host.toast(tid).expect("toast present");
                    assert!(item.message.contains("movie.ass"));
                    assert!(item.message.contains("2.0 MiB"));
                    assert_eq!(item.progress, Some(0.25));
                }

                let parsing = vec![OpenToastState {
                    progress: LoadProgress {
                        phase: LoadPhase::Parsing,
                        bytes_processed: 1024 * 1024,
                        total_bytes: 2 * 1024 * 1024,
                    },
                    ..reading[0].clone()
                }];
                sync.sync(&parsing, &i18n, &toasts, &on_cancel, cx);
                assert_eq!(sync.toast_id(job), Some(tid));
                {
                    let host = toasts.read(cx);
                    let item = host.toast(tid).expect("updated in place");
                    assert!(item.message.contains("Parsing"));
                    assert_eq!(item.progress, Some(0.5));
                }

                assert!(toasts.update(cx, |host, cx| host.trigger_action(tid, cx)));
                sync.sync(&[], &i18n, &toasts, &on_cancel, cx);
                assert_eq!(sync.active_count(), 0);
                cancelled
            });
            assert_eq!(cancelled.lock().unwrap().as_slice(), &[OpenJobId(9)]);
            Ok(())
        })
        .expect("headless gpui sync test");
    }
}
