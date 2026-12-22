use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedSender};
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, SharedString, Task,
};
use hikari_ass::load_ass;
use hikari_document::{BackgroundLoadOptions, LoadCompletion, LoadError, WakeFn};
use hikari_export::{ass_from_srv3, is_srv3_extension};
use hikari_i18n::{FluentArgs, I18n};
use hikari_panel_tabs::{CancelOpenCallback, OpenToastSync};
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService,
    I18nHandle, LastDirMemory, OpenFileRequest, TaskPoolGlobal, ToastHandle, ToastLevel,
    WorkspaceHandle, subtitles_filters,
};
use hikari_task_pool::TaskPool;
use hikari_text_encoding::{detect_lyrics_encoding, lyrics_utf8};
use hikari_workspace::{
    BackgroundOpenCoordinator, OpenEntryPoint, OpenJobId, PROGRESS_TOAST_DELAY, SessionBatchId,
};
use serde_json::json;

use crate::media_tabs::drop_launch_video;
use crate::video_wiring::{LiveVideoHandle, renderer_script};

const ERROR_TOAST_TTL: Duration = Duration::from_secs(6);

/// Global GPUI handle for the desktop app's background subtitle open coordinator (#1664).
pub struct BackgroundOpenHandle(pub Entity<BackgroundOpenService>);

impl Global for BackgroundOpenHandle {}

/// Coordinates off-thread subtitle loads, atomic `WorkspaceEntity` activation, and delayed progress toasts (#1664).
pub struct BackgroundOpenService {
    coordinator: BackgroundOpenCoordinator,
    toast_sync: OpenToastSync,
    i18n: I18n,
    async_launch: bool,
    pending_cancels: Arc<Mutex<Vec<OpenJobId>>>,
    wake_tx: UnboundedSender<()>,
    _wake_task: Task<()>,
    _toast_timer_task: Option<Task<()>>,
}

impl BackgroundOpenService {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (wake_tx, mut wake_rx) = mpsc::unbounded();
        let wake_task = cx.spawn(async move |this, cx| {
            while wake_rx.next().await.is_some() {
                let alive = this
                    .update(cx, |service, cx| {
                        let _ = service.poll(cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });
        let mut coordinator = BackgroundOpenCoordinator::new();
        coordinator.set_load_options(load_options());
        Self {
            coordinator,
            toast_sync: OpenToastSync::new(),
            i18n: I18n::bundled(),
            async_launch: false,
            pending_cancels: Arc::new(Mutex::new(Vec::new())),
            wake_tx,
            _wake_task: wake_task,
            _toast_timer_task: None,
        }
    }

    pub fn set_async_launch(&mut self, enabled: bool) {
        self.async_launch = enabled;
    }

    pub fn async_launch(&self) -> bool {
        self.async_launch
    }

    #[cfg(test)]
    pub fn set_load_options(&mut self, options: hikari_document::BackgroundLoadOptions) {
        self.coordinator.set_load_options(options);
    }

    #[cfg(test)]
    pub fn active_count(&self) -> usize {
        self.coordinator.active_count()
    }

    fn worker_wake(&self) -> WakeFn {
        let tx = self.wake_tx.clone();
        Arc::new(move || {
            let _ = tx.unbounded_send(());
        })
    }

    fn cancel_callback(&self) -> CancelOpenCallback {
        let pending = Arc::clone(&self.pending_cancels);
        let tx = self.wake_tx.clone();
        Arc::new(move |job| {
            if let Ok(mut guard) = pending.lock() {
                guard.push(job);
            }
            let _ = tx.unbounded_send(());
        })
    }

    fn arm_toast_timer(&mut self, cx: &mut Context<Self>) {
        if self._toast_timer_task.is_some() || self.coordinator.active_count() == 0 {
            return;
        }
        let timer_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PROGRESS_TOAST_DELAY).await;
            let _ = this.update(cx, |service, cx| {
                service._toast_timer_task = None;
                let _ = service.poll(cx);
            });
        });
        self._toast_timer_task = Some(timer_task);
    }

    /// Starts loading `path` off the UI thread on `TaskPoolGlobal`, returning immediately with its [`OpenJobId`].
    pub fn open_file(
        &mut self,
        path: PathBuf,
        entry_point: OpenEntryPoint,
        cx: &mut Context<Self>,
    ) -> OpenJobId {
        self.open_file_at(path, entry_point, Instant::now(), cx)
    }

    pub fn open_file_at(
        &mut self,
        path: PathBuf,
        entry_point: OpenEntryPoint,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> OpenJobId {
        let pool = task_pool(cx);
        let wake = self.worker_wake();
        let job = self
            .coordinator
            .start(&pool, path, entry_point, None, Some(wake), now);
        self.arm_toast_timer(cx);
        self.sync_toasts(now, cx);
        job
    }

    /// Starts a coordinated multi-file batch off the UI thread.
    pub fn open_session_batch(
        &mut self,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> (SessionBatchId, Vec<OpenJobId>) {
        let pool = task_pool(cx);
        let wake = self.worker_wake();
        let now = Instant::now();
        let result = self
            .coordinator
            .start_session_batch(&pool, paths, Some(wake), now);
        self.arm_toast_timer(cx);
        self.sync_toasts(now, cx);
        result
    }

    /// Cancels every in-flight background load and clears loading toasts (e.g. on app quit).
    pub fn cancel_all(&mut self, cx: &mut Context<Self>) {
        self.coordinator.cancel_all();
        self._toast_timer_task = None;
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            self.toast_sync.clear(&toasts, cx);
        }
    }

    pub fn poll(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Vec<(OpenJobId, OpenEntryPoint, LoadCompletion)> {
        self.poll_at(Instant::now(), cx)
    }

    /// Drains queued cancel requests and completed worker loads, activating loaded documents atomically and syncing toasts at `now`.
    pub fn poll_at(
        &mut self,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Vec<(OpenJobId, OpenEntryPoint, LoadCompletion)> {
        let cancel_jobs = self
            .pending_cancels
            .lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default();
        for job in cancel_jobs {
            self.coordinator.cancel(job);
        }

        let completions = self.coordinator.poll_completions();
        for (_, entry_point, completion) in &completions {
            match completion {
                LoadCompletion::Loaded(staged) if *entry_point == OpenEntryPoint::OpenReference => {
                    let activated =
                        cx.try_global::<WorkspaceHandle>()
                            .map(|h| h.0.clone())
                            .map(|ws| {
                                ws.update(cx, |w, cx| {
                                    w.activate_staged_as_reference(staged.clone(), cx)
                                })
                            });
                    if let Some(Err(err)) = activated {
                        push_load_error_toast(&staged.path, &err, cx);
                    }
                }
                LoadCompletion::Loaded(staged) => {
                    let encoded = renderer_script(&staged.loaded.document, cx);
                    let activated = cx
                        .try_global::<WorkspaceHandle>()
                        .map(|h| h.0.clone())
                        .map(|ws| ws.update(cx, |w, cx| w.activate_staged(staged.clone(), cx)));
                    if let Some(Err(err)) = activated {
                        push_load_error_toast(&staged.path, &err, cx);
                    } else if let Some(live) =
                        cx.try_global::<LiveVideoHandle>().map(|h| Arc::clone(&h.0))
                    {
                        let _ = live.set_subtitles(encoded);
                    }
                }
                LoadCompletion::Failed { path, error } => {
                    drop_launch_video(path, cx);
                    push_load_error_toast(path, error, cx);
                }
                LoadCompletion::Cancelled { path } => drop_launch_video(path, cx),
            }
        }

        if self.coordinator.active_count() == 0 {
            self._toast_timer_task = None;
        }
        self.sync_toasts(now, cx);
        completions
    }

    fn sync_toasts(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
            return;
        };
        if let Some(active_locale) = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).locale().to_owned())
            && self.i18n.locale() != active_locale
        {
            self.i18n.set_language(&active_locale);
        }
        let states = self.coordinator.toast_states(now);
        let on_cancel = self.cancel_callback();
        self.toast_sync
            .sync(&states, &self.i18n, &toasts, &on_cancel, cx);
    }
}

fn task_pool(cx: &App) -> Arc<TaskPool> {
    cx.try_global::<TaskPoolGlobal>()
        .map(|g| Arc::clone(&g.0))
        .unwrap_or_else(|| Arc::new(TaskPool::new(2)))
}

fn load_options() -> BackgroundLoadOptions {
    BackgroundLoadOptions {
        lyrics_decoder: Some(Arc::new(|bytes| {
            lyrics_utf8(bytes, detect_lyrics_encoding(bytes))
        })),
        import_hook: Some(Arc::new(|bytes, extension| {
            is_srv3_extension(extension).then(|| {
                ass_from_srv3(bytes)
                    .map(|ass| load_ass(&ass))
                    .map_err(|problem| LoadError::ImportFailed(problem.into()))
            })
        })),
        ..BackgroundLoadOptions::default()
    }
}

fn format_load_error_message(i18n: &I18n, path: &std::path::Path, error: &LoadError) -> String {
    match error {
        LoadError::TooLarge { max_bytes } => {
            let mb = (*max_bytes / (1024 * 1024)).max(1) as i64;
            let mut args = FluentArgs::new();
            args.set("count", mb);
            i18n.format("documents-the-file-is-larger-than", &args)
        }
        _ => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            let mut args = FluentArgs::new();
            args.set("arg1", name);
            if let LoadError::ImportFailed(problem) = error {
                args.set("arg2", format!("{}.", problem.trim_end_matches('.')));
                return i18n.format("documents-could-not-import-as-youtube", &args);
            }
            i18n.format("documents-could-not-open-nothing-was", &args)
        }
    }
}

fn push_load_error_toast(path: &std::path::Path, error: &LoadError, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let message = match cx.try_global::<I18nHandle>() {
        Some(h) => format_load_error_message(h.0.read(cx).runtime(), path, error),
        None => {
            let bundled = I18n::bundled();
            format_load_error_message(&bundled, path, error)
        }
    };
    toasts.update(cx, |host, cx| {
        host.push(ToastLevel::Error, message, Some(ERROR_TOAST_TTL), cx);
    });
}

/// Installs [`BackgroundOpenHandle`], registers `GLOBAL_OPEN_SUBS`, and cancels in-flight opens on app quit.
pub fn install_background_open(cx: &mut App) {
    if !cx.has_global::<BackgroundOpenHandle>() {
        let entity = cx.new(BackgroundOpenService::new);
        cx.set_global(BackgroundOpenHandle(entity));
    }

    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler("GLOBAL_OPEN_SUBS", |args, _window, cx| {
                if let Some(raw_file) = args.get("file") {
                    let file = raw_file.as_str().filter(|s| !s.is_empty()).ok_or_else(|| {
                        CommandError::Execution(
                            "GLOBAL_OPEN_SUBS requires non-empty string `file`".into(),
                        )
                    })?;
                    let handle = cx
                        .try_global::<BackgroundOpenHandle>()
                        .map(|h| h.0.clone())
                        .ok_or_else(|| {
                            CommandError::Execution("BackgroundOpenHandle is not installed".into())
                        })?;
                    let job = handle.update(cx, |svc, cx| {
                        svc.open_file(PathBuf::from(file), OpenEntryPoint::FileOpen, cx)
                    });
                    return Ok(json!({
                        "job": job.0,
                        "path": file,
                    }));
                }

                let backend = cx
                    .try_global::<FileDialogService>()
                    .map(|s| Arc::clone(s.backend()))
                    .ok_or_else(|| {
                        CommandError::Execution("FileDialogService is not installed".into())
                    })?;
                let initial_dir = cx
                    .try_global::<LastDirMemory>()
                    .and_then(|mem| mem.directory_for(FileDialogRole::Subtitles))
                    .map(PathBuf::from)
                    .unwrap_or_default();
                let prompt: SharedString = cx
                    .try_global::<I18nHandle>()
                    .map(|h| SharedString::from(h.0.read(cx).get("documents-open-subtitles")))
                    .unwrap_or_else(|| {
                        SharedString::from(
                            I18n::bundled().get("documents-open-subtitles").into_owned(),
                        )
                    });
                let request = OpenFileRequest {
                    role: FileDialogRole::Subtitles,
                    prompt_ftl: Cow::Borrowed("documents-open-subtitles"),
                    filters: subtitles_filters(),
                    multiple: true,
                    initial_dir: None,
                };
                backend.open_files(
                    request,
                    initial_dir,
                    prompt,
                    cx,
                    Box::new(|outcome, cx| {
                        let FileDialogOutcome::Selected(paths) = outcome else {
                            return;
                        };
                        let Some(handle) =
                            cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone())
                        else {
                            return;
                        };
                        handle.update(cx, |svc, cx| {
                            for path in paths {
                                svc.open_file(path, OpenEntryPoint::FileOpen, cx);
                            }
                        });
                    }),
                );
                Ok(json!({ "picker": true }))
            });
        });
    }

    cx.on_app_quit(|cx| {
        if let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) {
            handle.update(cx, |svc, cx| svc.cancel_all(cx));
        }
        async {}
    })
    .detach();
}

/// Enables or disables async dispatch for CLI/forwarded launch subtitle files (disabled for headless perf harnesses).
pub fn set_async_launch(enabled: bool, cx: &mut App) {
    if let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) {
        handle.update(cx, |svc, _| svc.set_async_launch(enabled));
    }
}

/// Dispatches launch subtitle paths asynchronously when interactive async launch is enabled.
pub fn try_open_launch_subtitles(paths: &[PathBuf], cx: &mut App) -> bool {
    if paths.is_empty() {
        return false;
    }
    let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    if !handle.read(cx).async_launch() {
        return false;
    }
    handle.update(cx, |svc, cx| {
        if paths.len() == 1 {
            svc.open_file(paths[0].clone(), OpenEntryPoint::CommandLine, cx);
        } else {
            let _ = svc.open_session_batch(paths.to_vec(), cx);
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;
    use hikari_document::BackgroundLoadOptions;
    use hikari_shell::{I18nEntity, ToastHost, WorkspaceEntity};
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "hikari-app-bgopen-{prefix}-{}-{seq}",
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

    const SAMPLE_ASS: &[u8] = b"[Script Info]\nTitle: AppBG\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line 1\nDialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Line 2\n";

    #[gpui::test]
    fn background_open_service_handles_command_activation_delayed_toast_cancel_and_quit(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = TempDir::new("app-service");
        let fast_path = dir.path().join("fast.ass");
        let slow_path = dir.path().join("slow.ytt");
        fs::write(&fast_path, SAMPLE_ASS).unwrap();
        fs::write(&slow_path, b"slow").unwrap();

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let gate_active = Arc::new(AtomicBool::new(true));
        let gate_flag = Arc::clone(&gate_active);

        let pool = Arc::new(TaskPool::new(2));
        let (workspace, toasts, service) = cx.update(|cx| {
            cx.set_global(TaskPoolGlobal(Arc::clone(&pool)));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            let toasts = cx.new(|_| ToastHost::new(i18n));
            cx.set_global(ToastHandle(toasts.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            install_background_open(cx);
            let svc = cx.global::<BackgroundOpenHandle>().0.clone();
            svc.update(cx, |s, _| {
                s.set_load_options(BackgroundLoadOptions {
                    import_hook: Some(Arc::new(move |_, ext| {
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
            });
            (ws, toasts, svc)
        });

        let bad_err = cx.update(|cx| {
            CommandRegistry::dispatch_global("GLOBAL_OPEN_SUBS", &json!({ "file": "" }), None, cx)
        });
        assert!(matches!(bad_err, Err(CommandError::Execution(_))));

        assert!(!cx.update(|cx| try_open_launch_subtitles(std::slice::from_ref(&fast_path), cx)));

        let dispatched = cx
            .update(|cx| {
                CommandRegistry::dispatch_global(
                    "GLOBAL_OPEN_SUBS",
                    &json!({ "file": fast_path.to_string_lossy() }),
                    None,
                    cx,
                )
            })
            .expect("GLOBAL_OPEN_SUBS dispatches asynchronously");
        assert!(dispatched.get("job").and_then(|v| v.as_u64()).is_some());

        pool.wait_idle();
        let finished = service.update(cx, |s, cx| s.poll(cx));
        assert_eq!(finished.len(), 1);
        workspace.read_with(cx, |ws, cx| {
            let active = ws.active_document().expect("document activated");
            assert_eq!(ws.destination(active), Some(fast_path.as_path()));
            let session = ws.session(active, cx).expect("session");
            assert_eq!(session.document().lines().count(), 2);
        });
        toasts.read_with(cx, |h, _| assert!(h.is_empty()));

        let t0 = Instant::now();
        let slow_job = service.update(cx, |s, cx| {
            s.open_file_at(slow_path.clone(), OpenEntryPoint::Explorer, t0, cx)
        });
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("slow load entered hook");

        let _ = service.update(cx, |s, cx| s.poll_at(t0 + Duration::from_millis(100), cx));
        toasts.read_with(cx, |h, _| assert!(h.is_empty()));

        let _ = service.update(cx, |s, cx| s.poll_at(t0 + PROGRESS_TOAST_DELAY, cx));
        let toast_id = service.read_with(cx, |s, _| {
            s.toast_sync
                .toast_id(slow_job)
                .expect("toast surfaced after 300ms")
        });
        toasts.read_with(cx, |h, _| {
            let item = h.toast(toast_id).expect("progress toast visible");
            assert!(item.message.contains("slow.ytt"));
        });

        assert!(toasts.update(cx, |h, cx| h.trigger_action(toast_id, cx)));
        let _ = service.update(cx, |s, cx| s.poll_at(t0 + PROGRESS_TOAST_DELAY, cx));
        release_tx.send(()).unwrap();
        pool.wait_idle();
        let after_cancel = service.update(cx, |s, cx| s.poll(cx));
        assert_eq!(after_cancel.len(), 1);
        assert!(matches!(
            after_cancel[0].2,
            LoadCompletion::Cancelled { .. }
        ));
        workspace.read_with(cx, |ws, _| {
            assert_eq!(ws.open_documents().len(), 1);
        });

        service.update(cx, |s, cx| s.cancel_all(cx));
        assert_eq!(service.read_with(cx, |s, _| s.active_count()), 0);
        toasts.read_with(cx, |h, _| assert!(h.is_empty()));
    }

    #[gpui::test]
    fn timed_text_and_encoded_lyrics_open_unsaved_and_a_broken_file_says_why(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = TempDir::new("imports");
        let files: [(&str, &[u8]); 3] = [
            (
                "clip.ytt",
                br#"<timedtext format="3"><body><p t="1000" d="2000">Hello</p></body></timedtext>"#,
            ),
            (
                "song.lrc",
                b"[00:01.00]\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x90\xa2\x8a\x45\n",
            ),
            ("bad.srv3", b"<timedtext><body><p>x</s></body></timedtext>"),
        ];
        let paths = files.map(|(name, bytes)| {
            let path = dir.path().join(name);
            fs::write(&path, bytes).unwrap();
            path
        });
        let pool = Arc::new(TaskPool::new(2));
        let (workspace, toasts, service) = cx.update(|cx| {
            hikari_shell::install_shell_globals(cx);
            cx.set_global(TaskPoolGlobal(Arc::clone(&pool)));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let toasts = cx.new(|_| ToastHost::new(i18n));
            cx.set_global(ToastHandle(toasts.clone()));
            install_background_open(cx);
            (ws, toasts, cx.global::<BackgroundOpenHandle>().0.clone())
        });

        for (path, text) in paths.iter().zip(["Hello", "こんにちは世界"]) {
            service.update(cx, |s, cx| {
                s.open_file(path.clone(), OpenEntryPoint::FileOpen, cx)
            });
            pool.wait_idle();
            service.update(cx, |s, cx| s.poll(cx));
            workspace.read_with(cx, |ws, cx| {
                let id = ws.active_document().expect("opened");
                let session = ws.session(id, cx).expect("session");
                let line = session.document().lines().next().expect("line");
                assert!(String::from_utf8_lossy(&line.text).contains(text));
                assert!(ws.destination(id).is_none() && session.is_dirty());
            });
        }

        service.update(cx, |s, cx| {
            s.open_file(paths[2].clone(), OpenEntryPoint::FileOpen, cx)
        });
        pool.wait_idle();
        service.update(cx, |s, cx| s.poll(cx));
        toasts.read_with(cx, |h, _| {
            let shown: Vec<_> = (0..8)
                .filter_map(|id| h.toast(id))
                .map(|toast| toast.message.to_string())
                .collect();
            assert!(
                shown
                    .iter()
                    .any(|m| m.contains("Could not import bad.srv3 as YouTube timed text.")),
                "{shown:?}"
            );
        });
    }
}
