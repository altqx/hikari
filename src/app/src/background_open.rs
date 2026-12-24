use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedSender};
use futures::channel::oneshot;
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, SharedString, Task,
};
use hikari_ass::load_ass;
use hikari_document::{
    BackgroundLoadOptions, DocumentId, LoadCompletion, LoadError, ReloadTarget, StagedOpen, WakeFn,
};
use hikari_export::{ass_from_srv3, is_srv3_extension};
use hikari_i18n::{FluentArgs, I18n};
use hikari_panel_tabs::{CancelOpenCallback, OpenToastSync};
use hikari_plugins_ui::PluginFormat;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService,
    FileFilter, I18nHandle, LogSeverity, OpenFileRequest, SettingsHandle, TaskPoolGlobal,
    ToastHandle, WorkspaceChanged, WorkspaceHandle, command_window, is_shell_window_open,
    log_notice, picker_start_folder, subtitles_filters,
};
use hikari_task_pool::TaskPool;
use hikari_text_encoding::{detect_lyrics_encoding, lyrics_utf8};
use hikari_tools_ui::{OpenFoundFile, OpenedFound, lyrics_problem_text};
use hikari_workspace::{
    BackgroundOpenCoordinator, OpenEntryPoint, OpenJobId, PROGRESS_TOAST_DELAY, TabMediaPaths,
};
use serde_json::json;

use crate::automation_plugins::formats::{
    import_candidates, import_file, only_plugins_open, open_filters, plugin_extensions,
    set_file_format,
};
use crate::background_save::{Awaited, after_saves, target_of, was_written_since, writes_so_far};
use crate::lifecycle::hss::{is_hss_extension, load_hss};
use crate::lifecycle::session::select_row;
use crate::lifecycle::{Wording, after_review, review_then};
use crate::media_association::offer_associations;
use crate::media_tabs::give_tab_video;
use crate::tab_media::{carry_tab_media, tab_media, tab_media_paths};
use crate::video_wiring::{live_video, shown_script};
use crate::window_media::for_window;

/// Which tab the first opened file takes: `BySetting` is qt-final's `reviewOpen`, `ThisTab` its
/// `here` form, `UntouchedTab` its `openInTab` and `UntitledTab` its `openDropped`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OpenPlace {
    #[default]
    NewTab,
    UntouchedTab,
    UntitledTab,
    BySetting,
    ThisTab,
}

impl OpenPlace {
    /// The `tab` argument of `GLOBAL_OPEN_SUBS`: `this`, `new`, or none to follow the setting.
    fn from_args(args: &serde_json::Value) -> Self {
        match args.get("tab").and_then(serde_json::Value::as_str) {
            Some("this") => Self::ThisTab,
            Some("new") => Self::UntouchedTab,
            _ => Self::BySetting,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoToOpen {
    pub path: PathBuf,
    pub full_screen: bool,
}

/// Where opened files go; no `window` means the active one when they have loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenTarget {
    pub window: Option<WindowId>,
    pub place: OpenPlace,
    /// Opened once the subtitles are shown.
    pub video: Option<VideoToOpen>,
    /// The videos that go with the files, in order; one more than there are files gets its own tab.
    pub tab_videos: Vec<PathBuf>,
    /// The row of the last file to select.
    pub row: Option<i64>,
}

#[derive(Clone)]
pub(crate) enum LoadedFile {
    Staged(Box<StagedOpen>),
    /// Says why.
    Failed(String),
    Cancelled,
}

impl From<Result<StagedOpen, String>> for LoadedFile {
    fn from(file: Result<StagedOpen, String>) -> Self {
        match file {
            Ok(staged) => Self::Staged(Box::new(staged)),
            Err(problem) => Self::Failed(problem),
        }
    }
}

type FileForTab = Box<dyn FnOnce(LoadedFile, &mut App)>;

/// Gets the last document that opened; dropped when nothing did.
type OpenedSender = Option<oneshot::Sender<DocumentId>>;

/// The tab that waits for a file, until the file is shown in it.
#[derive(Clone, Copy)]
struct LoadingTab {
    document: DocumentId,
    /// It took the place of an untouched tab, which comes back when the file doesn't open.
    replaced_untouched: bool,
}

struct OpenRequest {
    jobs: Vec<OpenJobId>,
    /// Of each job.
    paths: Vec<PathBuf>,
    tabs: HashMap<OpenJobId, LoadingTab>,
    done: HashMap<OpenJobId, LoadedFile>,
    target: OpenTarget,
    opened: OpenedSender,
    /// What saves had written when the files began to load.
    writes: u64,
}

struct FileToShow {
    staged: StagedOpen,
    tab: Option<LoadingTab>,
}

struct StagedFiles {
    files: Vec<FileToShow>,
    window: WindowId,
    replaces: Option<DocumentId>,
    target: OpenTarget,
    opened: OpenedSender,
    writes: u64,
}

/// Global GPUI handle for the desktop app's background subtitle open coordinator (#1664).
pub struct BackgroundOpenHandle(pub Entity<BackgroundOpenService>);

impl Global for BackgroundOpenHandle {}

/// Coordinates off-thread subtitle loads, atomic `WorkspaceEntity` activation, and delayed progress toasts (#1664).
pub struct BackgroundOpenService {
    coordinator: BackgroundOpenCoordinator,
    toast_sync: OpenToastSync,
    i18n: I18n,
    async_launch: bool,
    requests: Vec<OpenRequest>,
    for_tabs: HashMap<OpenJobId, FileForTab>,
    /// Jobs whose tab closed before a plugin or the loader was done.
    dropped: HashSet<OpenJobId>,
    pending_cancels: Arc<Mutex<Vec<OpenJobId>>>,
    left_to_plugins: Vec<String>,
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
            requests: Vec::new(),
            for_tabs: HashMap::new(),
            dropped: HashSet::new(),
            pending_cancels: Arc::new(Mutex::new(Vec::new())),
            left_to_plugins: Vec::new(),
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
        self.start(path, entry_point, None, now, cx)
    }

    fn start(
        &mut self,
        path: PathBuf,
        entry_point: OpenEntryPoint,
        replaces: Option<ReloadTarget>,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> OpenJobId {
        let left_to_plugins = plugin_extensions(cx);
        if left_to_plugins != self.left_to_plugins {
            self.left_to_plugins.clone_from(&left_to_plugins);
            self.coordinator
                .set_load_options(load_options_without(left_to_plugins));
        }
        let pool = task_pool(cx);
        let wake = self.worker_wake();
        let job = self
            .coordinator
            .start(&pool, path, entry_point, replaces, Some(wake), now);
        self.arm_toast_timer(cx);
        self.sync_toasts(now, cx);
        job
    }

    fn tab_closed(&mut self, document: DocumentId, cx: &mut Context<Self>) {
        if let Some(job) = self.coordinator.close_tab(document) {
            self.for_tabs.remove(&job);
            self.sync_toasts(Instant::now(), cx);
        }
        let waits_in = |request: &OpenRequest| {
            let mut tabs = request.tabs.iter();
            let (&job, _) = tabs.find(|(_, tab)| tab.document == document)?;
            Some(job)
        };
        let closed = self.requests.iter_mut().find_map(|request| {
            let job = waits_in(request)?;
            request.tabs.remove(&job);
            request.done.insert(job, LoadedFile::Cancelled);
            Some(job)
        });
        let Some(job) = closed else {
            return;
        };
        let still_wanted =
            |request: &OpenRequest| request.jobs.contains(&job) && !request.done.contains_key(&job);
        if !self.requests.iter().any(still_wanted) {
            self.coordinator.cancel(job);
            self.dropped.insert(job);
        }
        self.show_complete_requests(cx);
        self.sync_toasts(Instant::now(), cx);
    }

    fn give_to_tab(&self, completion: LoadCompletion, done: FileForTab, cx: &mut Context<Self>) {
        let file = match completion {
            LoadCompletion::Loaded(staged) => {
                set_file_format(&staged.path, None, cx);
                LoadedFile::Staged(Box::new(staged))
            }
            LoadCompletion::Failed { path, error } => match plugins_for(&path, &error, cx) {
                Ok((candidates, problem)) => {
                    let done = move |file: Result<_, _>, cx: &mut App| done(file.into(), cx);
                    import_file(path, candidates, problem, Box::new(done), cx);
                    return;
                }
                Err(problem) => LoadedFile::Failed(problem),
            },
            LoadCompletion::Cancelled { .. } => LoadedFile::Cancelled,
        };
        cx.defer(move |cx| done(file, cx));
    }

    /// Loads `paths` off the UI thread and shows them together, in order, once all have loaded.
    pub fn open_files(
        &mut self,
        paths: Vec<PathBuf>,
        entry_point: OpenEntryPoint,
        target: OpenTarget,
        cx: &mut Context<Self>,
    ) -> Vec<OpenJobId> {
        let writes = writes_so_far(cx);
        let mut jobs = Vec::with_capacity(paths.len());
        let mut loading = Vec::with_capacity(paths.len());
        for path in paths {
            let job = self.open_file(path.clone(), entry_point, cx);
            if !jobs.contains(&job) {
                jobs.push(job);
                loading.push(path);
            }
        }
        if !jobs.is_empty() {
            show_loading_tabs_soon(jobs.clone(), cx);
            self.requests.push(OpenRequest {
                jobs: jobs.clone(),
                paths: loading,
                tabs: HashMap::new(),
                done: HashMap::new(),
                target,
                opened: None,
                writes,
            });
        }
        jobs
    }

    /// Cancels every in-flight background load and clears loading toasts (e.g. on app quit).
    pub fn cancel_all(&mut self, cx: &mut Context<Self>) {
        self.coordinator.cancel_all();
        self.requests.clear();
        self.for_tabs.clear();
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

        let mut completions = self.coordinator.poll_completions();
        let for_tabs = completions.extract_if(.., |(job, ..)| self.for_tabs.contains_key(job));
        for (job, _, completion) in for_tabs.collect::<Vec<_>>() {
            if let Some(done) = self.for_tabs.remove(&job) {
                self.give_to_tab(completion, done, cx);
            }
        }
        for (job, entry_point, completion) in &completions {
            let file = match completion {
                LoadCompletion::Loaded(staged) => {
                    set_file_format(&staged.path, None, cx);
                    LoadedFile::Staged(Box::new(staged.clone()))
                }
                LoadCompletion::Failed { path, error } => match plugins_for(path, error, cx) {
                    Ok((candidates, problem)) => {
                        ask_plugins(*job, *entry_point, path.clone(), candidates, problem, cx);
                        continue;
                    }
                    Err(problem) => LoadedFile::Failed(problem),
                },
                LoadCompletion::Cancelled { .. } => LoadedFile::Cancelled,
            };
            self.loaded(*job, *entry_point, file, cx);
        }
        self.show_complete_requests(cx);

        if self.coordinator.active_count() == 0 {
            self._toast_timer_task = None;
        }
        self.sync_toasts(now, cx);
        completions
    }

    fn loaded(
        &mut self,
        job: OpenJobId,
        entry_point: OpenEntryPoint,
        file: LoadedFile,
        cx: &mut Context<Self>,
    ) {
        if entry_point == OpenEntryPoint::OpenReference
            && let LoadedFile::Staged(staged) = file
        {
            open_reference(*staged, cx);
            return;
        }
        if self.dropped.remove(&job) {
            return;
        }
        let mut asked = false;
        for request in &mut self.requests {
            if request.jobs.contains(&job) {
                request.done.entry(job).or_insert_with(|| file.clone());
                asked = true;
            }
        }
        if !asked {
            self.requests.push(OpenRequest {
                jobs: vec![job],
                paths: Vec::new(),
                tabs: HashMap::new(),
                done: HashMap::from([(job, file)]),
                target: OpenTarget::default(),
                opened: None,
                writes: writes_so_far(cx),
            });
        }
    }

    fn show_complete_requests(&mut self, cx: &mut Context<Self>) {
        let complete = |request: &mut OpenRequest| request.done.len() == request.jobs.len();
        let requests: Vec<_> = self.requests.extract_if(.., complete).collect();
        for request in requests {
            show_loaded(request, cx);
            cx.defer(crate::launch_handover::kept_files_opened);
        }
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

/// The plugins that may read a file that didn't load, with what to say when none of them can.
/// Gives why it didn't load when there is no such plugin.
fn plugins_for(
    path: &std::path::Path,
    error: &LoadError,
    cx: &App,
) -> Result<(Vec<PluginFormat>, Option<String>), String> {
    let candidates = import_candidates(path, cx);
    let problem = load_error_message(path, error, cx);
    if candidates.is_empty() {
        return Err(problem);
    }
    Ok((
        candidates,
        (!only_plugins_open(path, cx)).then_some(problem),
    ))
}

/// Loads `path` for the tab of `replaces` as an opened file loads. That tab may have closed when `done` runs.
pub(crate) fn load_for_tab(
    path: PathBuf,
    entry_point: OpenEntryPoint,
    replaces: ReloadTarget,
    done: impl FnOnce(LoadedFile, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) else {
        return;
    };
    handle.update(cx, |service, cx| {
        let job = service.start(path, entry_point, Some(replaces), Instant::now(), cx);
        service.coordinator.bind_tab(job, replaces.document);
        service.for_tabs.insert(job, Box::new(done));
    });
}

fn ask_plugins(
    job: OpenJobId,
    entry_point: OpenEntryPoint,
    path: PathBuf,
    candidates: Vec<PluginFormat>,
    problem: Option<String>,
    cx: &mut Context<BackgroundOpenService>,
) {
    let service = cx.weak_entity();
    let done = move |file: Result<StagedOpen, String>, cx: &mut App| {
        let _ = service.update(cx, |service, cx| {
            service.loaded(job, entry_point, file.into(), cx);
            service.show_complete_requests(cx);
        });
    };
    import_file(path, candidates, problem, Box::new(done), cx);
}

/// Whether subtitles that were asked for are still loading.
pub(crate) fn is_loading(cx: &App) -> bool {
    cx.try_global::<BackgroundOpenHandle>()
        .is_some_and(|handle| !handle.0.read(cx).requests.is_empty())
}

fn task_pool(cx: &App) -> Arc<TaskPool> {
    cx.try_global::<TaskPoolGlobal>()
        .map(|g| Arc::clone(&g.0))
        .unwrap_or_else(|| Arc::new(TaskPool::new(2)))
}

/// How the app reads every file it opens as a subtitle document.
pub(crate) fn load_options() -> BackgroundLoadOptions {
    load_options_without(Vec::new())
}

/// Files with an extension in `left_to_plugins` aren't read as text.
fn load_options_without(left_to_plugins: Vec<String>) -> BackgroundLoadOptions {
    BackgroundLoadOptions {
        lyrics_decoder: Some(Arc::new(|bytes| {
            lyrics_utf8(bytes, detect_lyrics_encoding(bytes))
        })),
        import_hook: Some(Arc::new(move |bytes, extension, path| {
            if is_hss_extension(extension) {
                return Some(Ok(load_hss(bytes, path)));
            }
            if left_to_plugins.iter().any(|left| left == extension) {
                return Some(Err(LoadError::InvalidFormat));
            }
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

fn load_error_message(path: &std::path::Path, error: &LoadError, cx: &App) -> String {
    if let LoadError::MalformedLyrics(problem) = error {
        let name = path.file_name().unwrap_or(path.as_os_str());
        return lyrics_problem_text(&name.to_string_lossy(), problem, cx);
    }
    match cx.try_global::<I18nHandle>() {
        Some(h) => format_load_error_message(h.0.read(cx).runtime(), path, error),
        None => format_load_error_message(&I18n::bundled(), path, error),
    }
}

fn report_failed_open(message: String, cx: &mut App) {
    let id = "video-open-subtitles-32f2f043";
    let title = match cx.try_global::<I18nHandle>() {
        Some(h) => h.0.read(cx).get(id).into_owned(),
        None => I18n::bundled().get(id).into_owned(),
    };
    log_notice(cx, LogSeverity::Error, title, message);
}

fn open_reference(staged: StagedOpen, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let path = staged.path.clone();
    if let Err(err) = ws.update(cx, |w, cx| w.activate_staged_as_reference(staged, cx)) {
        report_failed_open(load_error_message(&path, &err, cx), cx);
    }
}

fn has_no_media(document: DocumentId, cx: &App) -> bool {
    tab_media(document, cx).is_none_or(|media| media.opened_audio.is_empty())
        && tab_media_paths(document, cx) == TabMediaPaths::default()
}

/// Whether `window` shows an untitled tab nobody has used, which an opened file takes over.
pub(crate) fn shows_untouched_tab(window: WindowId, cx: &App) -> bool {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return false;
    };
    ws.active_in(window).is_some_and(|id| {
        ws.destination(id).is_none()
            && !ws.is_loading(id)
            && has_no_media(id, cx)
            && ws
                .session(id, cx)
                .is_some_and(|s| !s.is_dirty() && s.history_size() == 1)
    })
}

fn replaced_tab(place: OpenPlace, window: WindowId, cx: &App) -> Option<DocumentId> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let shown = ws.active_in(window)?;
    let untitled = ws.destination(shown).is_none() && !ws.is_loading(shown);
    let replaces = match place {
        OpenPlace::NewTab => false,
        OpenPlace::UntouchedTab => shows_untouched_tab(window, cx),
        OpenPlace::UntitledTab => untitled,
        OpenPlace::BySetting => {
            untitled
                || !cx
                    .try_global::<SettingsHandle>()
                    .is_some_and(|h| h.0.read(cx).boolean(ids::SUBTITLES_OPEN_IN_NEW_TAB, window))
        }
        OpenPlace::ThisTab => true,
    };
    replaces.then_some(shown)
}

/// Files that load faster open without a loading tab, which would only flash.
const LOADING_TAB_DELAY: Duration = Duration::from_millis(100);

fn show_loading_tabs_soon(jobs: Vec<OpenJobId>, cx: &mut Context<BackgroundOpenService>) {
    cx.spawn(async move |service, cx| {
        cx.background_executor().timer(LOADING_TAB_DELAY).await;
        cx.update(|cx| {
            let show = move |cx: &mut App| {
                if let Some(service) = service.upgrade() {
                    show_loading_tabs(&service, &jobs, cx);
                }
            };
            after_review(show, cx);
        });
    })
    .detach();
}

/// Gives each file that still loads its tab, unless the files go into a tab that is in use.
fn show_loading_tabs(service: &Entity<BackgroundOpenService>, jobs: &[OpenJobId], cx: &mut App) {
    let asked = |request: &OpenRequest| request.jobs == jobs && request.tabs.is_empty();
    let Some(request) = service.read(cx).requests.iter().find(|r| asked(r)) else {
        return;
    };
    let has_failed = |file: &LoadedFile| matches!(file, LoadedFile::Failed(_));
    if request.done.values().any(has_failed) {
        return;
    }
    let is_cancelled =
        |job: &OpenJobId| matches!(request.done.get(job), Some(LoadedFile::Cancelled));
    let files = request.jobs.iter().copied().zip(request.paths.clone());
    let files: Vec<_> = files.filter(|(job, _)| !is_cancelled(job)).collect();
    let target = request.target.clone();
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let window = window_for(&target, cx);
    let mut replaces = replaced_tab(target.place, window, cx);
    if replaces.is_some() && !shows_untouched_tab(window, cx) {
        return;
    }
    let mut tabs = HashMap::new();
    let mut last = None;
    for (job, path) in files {
        let document = ws.update(cx, |ws, cx| ws.open_loading_in(window, &path, cx));
        let untouched = replaces.take();
        if let Some(old) = untouched {
            ws.update(cx, |ws, cx| ws.replace_tab(old, document, cx));
            carry_tab_media(old, document, cx);
        }
        let tab = LoadingTab {
            document,
            replaced_untouched: untouched.is_some(),
        };
        tabs.insert(job, tab);
        last = Some(document);
    }
    if let Some(last) = last {
        ws.update(cx, |ws, cx| ws.set_active(last, cx));
    }
    service.update(cx, |service, _| {
        if let Some(request) = service.requests.iter_mut().find(|r| asked(r)) {
            request.tabs = tabs;
        }
    });
}

fn give_up_loading_tab(tab: LoadingTab, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    ws.update(cx, |ws, cx| {
        if tab.replaced_untouched {
            ws.stop_loading(tab.document, cx);
        } else if ws.is_loading(tab.document) {
            ws.close(tab.document, cx);
        }
    });
}

/// Shows a finished request's files, first asking about unsaved work in the tab they replace.
/// Like qt-final, files after one that failed to load aren't opened.
fn show_loaded(mut request: OpenRequest, cx: &mut App) {
    let mut target = request.target;
    let mut files = Vec::with_capacity(request.jobs.len());
    for job in &request.jobs {
        match request.done.remove(job) {
            Some(LoadedFile::Staged(staged)) => files.push(FileToShow {
                staged: *staged,
                tab: request.tabs.remove(job),
            }),
            Some(LoadedFile::Failed(message)) => {
                report_failed_open(message, cx);
                target.tab_videos.truncate(files.len());
                break;
            }
            Some(LoadedFile::Cancelled) | None => {
                if files.len() < target.tab_videos.len() {
                    target.tab_videos.remove(files.len());
                }
            }
        }
    }
    for tab in request.tabs.into_values() {
        give_up_loading_tab(tab, cx);
    }
    if files.is_empty() && target.tab_videos.is_empty() {
        return;
    }
    let (opened, writes) = (request.opened, request.writes);
    after_review(move |cx| place_files(files, target, opened, writes, cx), cx);
}

/// The window opened files go to.
fn window_for(target: &OpenTarget, cx: &App) -> WindowId {
    let open = target.window.filter(|&w| is_shell_window_open(w, cx));
    open.unwrap_or_else(|| {
        cx.try_global::<WorkspaceHandle>()
            .map_or(WindowId(0), |ws| ws.0.read(cx).active_window())
    })
}

fn place_files(
    files: Vec<FileToShow>,
    target: OpenTarget,
    opened: OpenedSender,
    writes: u64,
    cx: &mut App,
) {
    let window = window_for(&target, cx);
    let has_own_tabs = files.iter().any(|file| file.tab.is_some());
    let replaces = (!has_own_tabs)
        .then(|| replaced_tab(target.place, window, cx))
        .flatten();
    let wording = if files.len() == 1 && target.tab_videos.is_empty() {
        Wording::Open
    } else {
        Wording::Files
    };
    let staged = StagedFiles {
        files,
        window,
        replaces,
        target,
        opened,
        writes,
    };
    match replaces {
        Some(document) => {
            let listed = move |_: &App| vec![document];
            review_then(listed, wording, |cx| show_staged(staged, cx), cx);
        }
        None => show_staged(staged, cx),
    }
}

/// Shows `file` in the tab that waits for it, or in a new one. Gives `None` when that tab has closed.
fn show_file(
    file: FileToShow,
    window: WindowId,
    cx: &mut App,
) -> Option<Result<DocumentId, String>> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.clone();
    let path = file.staged.path.clone();
    let shown = match file.tab {
        Some(tab) if !ws.read(cx).is_loading(tab.document) => return None,
        Some(tab) => ws
            .update(cx, |ws, cx| {
                ws.finish_loading(tab.document, file.staged, cx)
            })
            .map(|()| tab.document),
        None => ws.update(cx, |ws, cx| ws.activate_staged_in(window, file.staged, cx)),
    };
    if let (Err(_), Some(tab)) = (&shown, file.tab) {
        give_up_loading_tab(tab, cx);
    }
    Some(shown.map_err(|err| load_error_message(&path, &err, cx)))
}

fn show_staged(staged: StagedFiles, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let mut paths = staged.files.iter().map(|file| file.staged.path.clone());
    if paths.any(|path| was_written_since(&path, staged.writes, cx)) {
        load_again(staged, cx);
        return;
    }
    let (video, tab_videos) = (staged.target.video, staged.target.tab_videos);
    let mut replaces = staged
        .replaces
        .filter(|&id| ws.read(cx).session(id, cx).is_some());
    let mut last = None;
    let mut videos = tab_videos.into_iter();
    let several = staged.files.len() > 1;
    let mut had_loading_tab = false;
    let mut files = staged.files.into_iter();
    for _ in 0..files.len().max(videos.len()) {
        let opened = match files.next() {
            Some(file) => {
                let tab = file.tab;
                let Some(opened) = show_file(file, staged.window, cx) else {
                    videos.next();
                    continue;
                };
                had_loading_tab = tab.is_some();
                opened
            }
            None => Ok(ws.update(cx, |w, cx| w.create_new_in(staged.window, cx))),
        };
        let id = match opened {
            Ok(id) => id,
            Err(problem) => {
                report_failed_open(problem, cx);
                break;
            }
        };
        let replaced = replaces.take();
        if let Some(old) = replaced {
            ws.update(cx, |w, cx| w.replace_tab(old, id, cx));
            carry_tab_media(old, id, cx);
        }
        if let Some(video) = videos.next() {
            give_tab_video(id, video, cx);
        } else if (replaced.is_some() || had_loading_tab || several) && video.is_none() {
            offer_associations(id, cx);
        }
        last = Some(id);
    }
    for tab in files.filter_map(|file| file.tab) {
        give_up_loading_tab(tab, cx);
    }
    if let Some(id) = last {
        if !had_loading_tab {
            ws.update(cx, |w, cx| w.set_active(id, cx));
        }
        if let Some(row) = staged.target.row {
            select_row(id, row, cx);
        }
    }
    let shown = last.filter(|&id| ws.read(cx).active_in(staged.window) == Some(id));
    if let Some(live) = for_window(staged.window, cx, |cx| live_video(cx)).flatten()
        && let Some(id) = shown
        && let Some(session) = ws.read(cx).session(id, cx)
    {
        let _ = live.set_subtitles(shown_script(id, session, cx));
    }
    match (video, last) {
        (Some(video), Some(id)) if shown.is_none() => {
            crate::file_io::give_tab_video_or_audio(id, video.path, cx);
        }
        (Some(video), Some(_)) => {
            crate::file_io::open_video(video.path, video.full_screen, staged.window, cx);
        }
        _ => {}
    }
    if let (Some(opened), Some(id)) = (staged.opened, last) {
        let _ = opened.send(id);
    }
}

/// Loads the files again once no save writes them, as they were read before one did.
fn load_again(staged: StagedFiles, cx: &mut App) {
    let files = staged.files.into_iter();
    let (paths, tabs): (Vec<_>, Vec<_>) = files.map(|file| (file.staged.path, file.tab)).unzip();
    let targets = paths.iter().map(|path| target_of(path, cx)).collect();
    let target = OpenTarget {
        window: Some(staged.window),
        ..staged.target
    };
    let opened = staged.opened;
    let load = move |cx: &mut App| {
        let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) else {
            return;
        };
        handle.update(cx, |service, cx| {
            let jobs = service.open_files(paths, OpenEntryPoint::FileOpen, target, cx);
            if let Some(request) = service.requests.last_mut() {
                request.opened = opened;
                let tabs = jobs.into_iter().zip(tabs);
                request.tabs = tabs.filter_map(|(job, tab)| Some((job, tab?))).collect();
            }
        });
    };
    cx.defer(move |cx| after_saves(Awaited::Files(targets), load, cx));
}

/// Opens a file Find found something in, as qt-final's `FindHost::openFile`: in the untitled tab
/// `window` shows, or else in a new one.
fn open_found_file(path: PathBuf, window: WindowId, then: OpenedFound, cx: &mut App) {
    let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) else {
        then(None, cx);
        return;
    };
    let (sender, opened) = oneshot::channel();
    handle.update(cx, |service, cx| {
        let target = OpenTarget {
            window: Some(window),
            place: OpenPlace::UntitledTab,
            ..OpenTarget::default()
        };
        let jobs = service.open_files(vec![path], OpenEntryPoint::FileOpen, target, cx);
        if !jobs.is_empty()
            && let Some(request) = service.requests.last_mut()
        {
            request.opened = Some(sender);
        }
    });
    cx.spawn(async move |cx| {
        let document = opened.await.ok();
        cx.update(|cx| then(document, cx));
    })
    .detach();
}

/// The file kinds Open subtitles offers, with those of plugins before "All files".
pub(crate) fn open_subtitles_filters(cx: &App) -> Vec<FileFilter> {
    let mut filters = subtitles_filters();
    let plugins_at = filters.len().saturating_sub(1);
    filters.splice(plugins_at..plugins_at, open_filters(cx));
    filters
}

/// Installs [`BackgroundOpenHandle`], registers `GLOBAL_OPEN_SUBS`, and cancels in-flight opens on app quit.
pub fn install_background_open(cx: &mut App) {
    if !cx.has_global::<BackgroundOpenHandle>() {
        let entity = cx.new(BackgroundOpenService::new);
        cx.set_global(BackgroundOpenHandle(entity));
    }
    cx.set_global(OpenFoundFile(open_found_file));
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&ws, |_, change: &WorkspaceChanged, cx| {
            let handle = cx.global::<BackgroundOpenHandle>().0.clone();
            if let WorkspaceChanged::Closed(document) = *change {
                handle.update(cx, |service, cx| service.tab_closed(document, cx));
            }
        })
        .detach();
    }

    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler("GLOBAL_OPEN_SUBS", |args, window, cx| {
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
                    let target = OpenTarget {
                        window: command_window(window.as_deref(), cx),
                        place: OpenPlace::from_args(args),
                        row: args.get("row").and_then(serde_json::Value::as_i64),
                        ..OpenTarget::default()
                    };
                    let jobs = handle.update(cx, |svc, cx| {
                        svc.open_files(vec![file.into()], OpenEntryPoint::FileOpen, target, cx)
                    });
                    return Ok(json!({
                        "job": jobs.first().map(|job| job.0),
                        "path": file,
                    }));
                }

                let backend = cx
                    .try_global::<FileDialogService>()
                    .map(|s| Arc::clone(s.backend()))
                    .ok_or_else(|| {
                        CommandError::Execution("FileDialogService is not installed".into())
                    })?;
                let initial_dir =
                    picker_start_folder(FileDialogRole::Subtitles, None, cx).unwrap_or_default();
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
                    filters: open_subtitles_filters(cx),
                    multiple: false,
                    initial_dir: None,
                };
                let Some(shell) = command_window(window.as_deref(), cx) else {
                    return Ok(serde_json::Value::Null);
                };
                backend.open_files(
                    request,
                    initial_dir,
                    prompt,
                    cx,
                    Box::new(move |outcome, cx| {
                        let FileDialogOutcome::Selected(paths) = outcome else {
                            return;
                        };
                        if let Some(path) = paths.into_iter().next() {
                            crate::file_io::open_chosen_subtitles(path, shell, cx);
                        }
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

/// Opens subtitle files for `target`, loading them on this thread when a harness turned async launch off.
pub fn open_subtitles(
    paths: Vec<PathBuf>,
    entry_point: OpenEntryPoint,
    target: OpenTarget,
    cx: &mut App,
) {
    let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) else {
        return;
    };
    if paths.is_empty() && target.tab_videos.is_empty() {
        return;
    }
    if paths.is_empty() {
        after_review(move |cx| place_files(Vec::new(), target, None, 0, cx), cx);
        return;
    }
    if entry_point != OpenEntryPoint::CommandLine
        || !target.tab_videos.is_empty()
        || handle.read(cx).async_launch()
    {
        handle.update(cx, |svc, cx| {
            svc.open_files(paths, entry_point, target, cx);
        });
        return;
    }
    for path in paths {
        if let Err(err) = crate::video_wiring::open_subtitle_file(&path, cx) {
            eprintln!("launch subtitle open skipped: {err}");
        }
    }
    if let (Some(video), Some(window)) = (target.video, target.window) {
        crate::file_io::open_video(video.path, video.full_screen, window, cx);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tab_media::update_tab_media;
    use hikari_ass::load_ass;
    use hikari_document::BackgroundLoadOptions;
    use hikari_shell::{I18nEntity, LogPost, ToastHost, WorkspaceEntity, set_app_log_sink};
    use std::cell::RefCell;
    use std::fs;
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    pub(crate) fn load_in_background(threads: usize, cx: &mut App) {
        cx.background_executor().allow_parking();
        cx.set_global(TaskPoolGlobal(Arc::new(TaskPool::new(threads))));
        install_background_open(cx);
    }

    pub(crate) fn take_loaded_files(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let service = cx.global::<BackgroundOpenHandle>().0.clone();
            service.update(cx, |service, cx| service.poll(cx));
        });
        cx.run_until_parked();
    }

    pub(crate) fn wait_for_files(cx: &mut gpui::TestAppContext) {
        cx.run_until_parked();
        let pool = cx.update(|cx| Arc::clone(&cx.global::<TaskPoolGlobal>().0));
        pool.wait_idle();
        take_loaded_files(cx);
    }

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
            });
            (ws, toasts, svc)
        });

        let bad_err = cx.update(|cx| {
            CommandRegistry::dispatch_global("GLOBAL_OPEN_SUBS", &json!({ "file": "" }), None, cx)
        });
        assert!(matches!(bad_err, Err(CommandError::Execution(_))));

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
    fn a_slow_file_has_its_tab_at_once_and_closing_that_stops_only_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = TempDir::new("loading-tabs");
        let paths = ["closed.ass", "kept.ass"].map(|name| dir.path().join(name));
        for path in &paths {
            fs::write(path, SAMPLE_ASS).unwrap();
        }
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Mutex::new(released);
        let (workspace, service) = cx.update(|cx| {
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            load_in_background(1, cx);
            crate::tab_media::install(cx);
            let service = cx.global::<BackgroundOpenHandle>().0.clone();
            service.update(cx, |service, cx| {
                service.set_load_options(BackgroundLoadOptions {
                    import_hook: Some(Arc::new(move |_, _, _| {
                        let _ = released.lock().map(|released| released.recv());
                        None
                    })),
                    ..BackgroundLoadOptions::default()
                });
                let video = VideoToOpen {
                    path: dir.path().join("kept.mkv"),
                    full_screen: false,
                };
                let target = OpenTarget {
                    video: Some(video),
                    ..OpenTarget::default()
                };
                service.open_files(paths.to_vec(), OpenEntryPoint::FileOpen, target, cx);
            });
            (ws, service)
        });
        cx.executor().advance_clock(LOADING_TAB_DELAY);
        cx.run_until_parked();

        let (kept, other) = cx.update(|cx| {
            let ws = workspace.read(cx);
            let [closed, kept] = ws.open_documents()[..] else {
                panic!("two tabs");
            };
            assert!(ws.is_loading(closed) && ws.is_loading(kept));
            assert_eq!(ws.active_document(), Some(kept));
            assert!(!shows_untouched_tab(ws.active_window(), cx));
            workspace.update(cx, |ws, cx| {
                ws.close(closed, cx);
                (kept, ws.create_new(cx))
            })
        });
        release.send(()).unwrap();
        release.send(()).unwrap();
        wait_for_files(cx);

        workspace.read_with(cx, |ws, cx| {
            assert_eq!(ws.open_documents(), [kept, other]);
            assert_eq!(ws.active_document(), Some(other));
            let has_video = |id| tab_media(id, cx).is_some_and(|media| !media.video.is_empty());
            assert!(has_video(kept) && !has_video(other));
            assert_eq!(ws.destination(kept), Some(paths[1].as_path()));
            let session = ws.session(kept, cx).expect("session");
            assert_eq!(session.document().lines().count(), 2);
            assert!(!session.is_read_only() && !session.is_dirty());
        });
        assert!(service.read_with(cx, |service, _| service.requests.is_empty()));
    }

    #[gpui::test]
    fn a_slow_file_opened_from_home_offers_the_video_beside_it(cx: &mut gpui::TestAppContext) {
        let dir = TempDir::new("slow-offer");
        let subtitles = dir.path().join("a.ass");
        fs::write(&subtitles, SAMPLE_ASS).unwrap();
        fs::write(dir.path().join("a.mkv"), b"").unwrap();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Mutex::new(released);
        let workspace = cx.update(|cx| {
            cx.background_executor().allow_parking();
            let (workspace, service) = install_with_media(&Arc::new(TaskPool::new(1)), cx);
            crate::media_tabs::install_media_tabs(cx);
            service.update(cx, |service, cx| {
                service.set_load_options(BackgroundLoadOptions {
                    import_hook: Some(Arc::new(move |_, _, _| {
                        let _ = released.lock().map(|released| released.recv());
                        None
                    })),
                    ..BackgroundLoadOptions::default()
                });
                let target = OpenTarget::default();
                service.open_files(vec![subtitles], OpenEntryPoint::FileOpen, target, cx);
            });
            workspace
        });
        cx.executor().advance_clock(LOADING_TAB_DELAY);
        cx.run_until_parked();
        let document = workspace
            .read_with(cx, |ws, _| {
                ws.active_document().filter(|&id| ws.is_loading(id))
            })
            .expect("a loading tab");
        release.send(()).unwrap();
        wait_for_files(cx);

        assert!(cx.update(|cx| crate::media_association::is_offered_media(document, cx)));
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
        let logged = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&logged);
        let (workspace, service) = cx.update(|cx| {
            set_app_log_sink(cx, move |post, _| log.borrow_mut().push(post));
            hikari_shell::install_shell_globals(cx);
            cx.set_global(TaskPoolGlobal(Arc::clone(&pool)));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            install_background_open(cx);
            (ws, cx.global::<BackgroundOpenHandle>().0.clone())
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
        let logged = logged.borrow();
        let [LogPost::Notice(notice)] = logged.as_slice() else {
            panic!("{logged:?}");
        };
        assert_eq!(notice.severity, LogSeverity::Error);
        let problem = "Could not import bad.srv3 as YouTube timed text.";
        assert!(notice.text.contains(problem), "{notice:?}");
    }

    fn install_with_media(
        pool: &Arc<TaskPool>,
        cx: &mut App,
    ) -> (Entity<WorkspaceEntity>, Entity<BackgroundOpenService>) {
        cx.set_global(TaskPoolGlobal(Arc::clone(pool)));
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(ws.clone()));
        cx.set_global(CommandRegistry::with_builtin_actions());
        install_background_open(cx);
        crate::tab_media::install(cx);
        crate::media_association::install_media_association(cx);
        (ws, cx.global::<BackgroundOpenHandle>().0.clone())
    }

    #[gpui::test]
    fn files_opened_together_each_offer_the_video_beside_them(cx: &mut gpui::TestAppContext) {
        let dir = TempDir::new("offers");
        let pool = Arc::new(TaskPool::new(1));
        let workspace = cx.update(|cx| {
            let (workspace, _) = install_with_media(&pool, cx);
            crate::media_tabs::install_media_tabs(cx);
            workspace
        });
        cx.update(|cx| {
            for name in ["a", "b"] {
                fs::write(dir.path().join(name).with_extension("mkv"), b"").unwrap();
                let subtitles = dir.path().join(name).with_extension("ass");
                fs::write(&subtitles, SAMPLE_ASS).unwrap();
                workspace.update(cx, |ws, cx| {
                    let document = ws.create_new(cx);
                    ws.set_destination(document, Some(subtitles), cx);
                });
            }
        });
        let offered = cx.update(|cx| {
            let documents = workspace.read(cx).open_documents().to_vec();
            documents
                .into_iter()
                .map(|document| crate::media_association::is_offered_media(document, cx))
                .collect::<Vec<_>>()
        });
        assert_eq!(offered, [true, true]);
    }

    #[gpui::test]
    fn files_get_their_videos_and_the_video_beside_them_is_offered(cx: &mut gpui::TestAppContext) {
        let dir = TempDir::new("videos");
        let subtitles = dir.path().join("a.ass");
        fs::write(&subtitles, SAMPLE_ASS).unwrap();
        fs::write(dir.path().join("a.mkv"), b"").unwrap();
        let pool = Arc::new(TaskPool::new(2));
        let (workspace, service) = cx.update(|cx| install_with_media(&pool, cx));
        let open = |place, tab_videos: &[&str], cx: &mut gpui::TestAppContext| {
            let target = OpenTarget {
                place,
                tab_videos: tab_videos.iter().map(PathBuf::from).collect(),
                ..OpenTarget::default()
            };
            cx.update(|cx| {
                open_subtitles(
                    vec![subtitles.clone()],
                    OpenEntryPoint::DragDrop,
                    target,
                    cx,
                );
            });
            pool.wait_idle();
            service.update(cx, |s, cx| s.poll(cx));
        };

        cx.update(|cx| {
            let untitled = workspace.update(cx, |ws, cx| ws.create_new(cx));
            update_tab_media(untitled, cx, |media| media.keyframes = "kept.txt".into());
        });
        open(OpenPlace::UntitledTab, &[], cx);
        let answered = cx.update(|cx| {
            let replacement = workspace.read(cx).active_document().expect("shown");
            assert_eq!(tab_media_paths(replacement, cx).keyframes, "kept.txt");
            let from_folder = json!({ "answer": 1 });
            CommandRegistry::dispatch_global("VIDEO_ANSWER_ASSOCIATION", &from_folder, None, cx)
        });
        assert_eq!(answered.expect("answer")["loaded"], true);

        open(OpenPlace::NewTab, &["/v/1.mkv", "/v/2.mkv"], cx);
        cx.update(|cx| {
            let tabs = workspace.read(cx).open_documents().to_vec();
            let videos: Vec<_> = tabs[1..]
                .iter()
                .map(|&tab| PathBuf::from(tab_media_paths(tab, cx).video))
                .collect();
            let expected = ["/v/1.mkv", "/v/2.mkv"].map(|v| std::path::absolute(v).unwrap());
            assert_eq!(videos, expected);
            assert_eq!(workspace.read(cx).active_document(), tabs.last().copied());
        });

        let second = dir.path().join("b.ass");
        fs::write(&second, SAMPLE_ASS).unwrap();
        service.update(cx, |s, cx| {
            let target = OpenTarget {
                tab_videos: vec!["/v/a.mkv".into(), "/v/b.mkv".into()],
                ..OpenTarget::default()
            };
            let files = vec![subtitles.clone(), second.clone()];
            let jobs = s.open_files(files, OpenEntryPoint::DragDrop, target, cx);
            s.coordinator.cancel(jobs[0]);
        });
        pool.wait_idle();
        service.update(cx, |s, cx| s.poll(cx));
        cx.update(|cx| {
            let shown = workspace.read(cx).active_document().expect("shown");
            let video = PathBuf::from(tab_media_paths(shown, cx).video);
            assert_eq!(workspace.read(cx).destination(shown), Some(&*second));
            assert_eq!(video, std::path::absolute("/v/b.mkv").unwrap());
        });

        for (song, opens_another) in [("one", false), ("two", true)] {
            let lyrics = dir.path().join(song).with_extension("lrc");
            fs::write(&lyrics, "[00:01.00]la\n").unwrap();
            fs::write(lyrics.with_extension("mkv"), b"").unwrap();
            service.update(cx, |s, cx| {
                s.open_file(lyrics, OpenEntryPoint::FileOpen, cx)
            });
            pool.wait_idle();
            service.update(cx, |s, cx| s.poll(cx));
            let from_folder = json!({ "answer": 1 });
            let answered = cx.update(|cx| {
                if opens_another {
                    crate::video_open::open_video("/v/other.mkv".into(), cx);
                }
                CommandRegistry::dispatch_global("VIDEO_ANSWER_ASSOCIATION", &from_folder, None, cx)
            });
            assert_eq!(answered.expect("answer")["loaded"], !opens_another);
        }
    }

    #[gpui::test]
    fn each_of_several_files_opened_at_once_offers_its_own_video(cx: &mut gpui::TestAppContext) {
        let dir = TempDir::new("several");
        let names = ["a", "b"];
        for name in names {
            fs::write(dir.path().join(name).with_extension("ass"), SAMPLE_ASS).unwrap();
            fs::write(dir.path().join(name).with_extension("mkv"), b"").unwrap();
        }
        let pool = Arc::new(TaskPool::new(2));
        let (workspace, service) = cx.update(|cx| install_with_media(&pool, cx));
        cx.update(crate::media_tabs::install_media_tabs);
        service.update(cx, |s, cx| {
            let files = names.map(|name| dir.path().join(name).with_extension("ass"));
            let target = OpenTarget::default();
            s.open_files(files.to_vec(), OpenEntryPoint::DragDrop, target, cx);
        });
        pool.wait_idle();
        service.update(cx, |s, cx| s.poll(cx));

        let tabs = workspace.read_with(cx, |ws, _| ws.open_documents().to_vec());
        assert_eq!(tabs.len(), 2);
        for tab in tabs.into_iter().rev() {
            workspace.update(cx, |ws, cx| ws.set_active(tab, cx));
            let from_folder = json!({ "answer": 1 });
            let answered = cx.update(|cx| {
                CommandRegistry::dispatch_global("VIDEO_ANSWER_ASSOCIATION", &from_folder, None, cx)
            });
            assert_eq!(answered.expect("answer")["loaded"], true);
        }
    }

    #[gpui::test]
    fn opened_files_keep_their_order_and_never_replace_unsaved_work(cx: &mut gpui::TestAppContext) {
        let dir = TempDir::new("targets");
        let file = |name: &str| dir.path().join(name);
        for name in ["a.ass", "b.ass", "c.ass", "d.ass"] {
            fs::write(file(name), SAMPLE_ASS).unwrap();
        }
        let pool = Arc::new(TaskPool::new(2));
        let (workspace, service) = cx.update(|cx| install_with_media(&pool, cx));
        let open = |names: &[&str], place, cx: &mut gpui::TestAppContext| {
            let paths = names.iter().map(|n| file(n)).collect();
            let target = OpenTarget {
                place,
                ..OpenTarget::default()
            };
            service.update(cx, |s, cx| {
                s.open_files(paths, OpenEntryPoint::DragDrop, target, cx);
            });
            pool.wait_idle();
            service.update(cx, |s, cx| s.poll(cx));
            workspace.read_with(cx, |ws, _| {
                ws.open_documents()
                    .iter()
                    .map(|&id| {
                        ws.destination(id)
                            .and_then(Path::file_name)
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
            })
        };

        workspace.update(cx, |ws, cx| ws.create_new(cx));
        let tabs = open(&["b.ass", "a.ass"], OpenPlace::UntouchedTab, cx);
        assert_eq!(tabs, ["b.ass", "a.ass"]);
        let tabs = open(&["c.ass"], OpenPlace::UntouchedTab, cx);
        assert_eq!(tabs, ["b.ass", "a.ass", "c.ass"]);
        let tabs = open(&["d.ass", "missing.ass", "a.ass"], OpenPlace::NewTab, cx);
        assert_eq!(tabs, ["b.ass", "a.ass", "c.ass", "d.ass"]);

        let unsaved = workspace.update(cx, |ws, cx| {
            let document = ws.active_session(cx).expect("open").document().clone();
            ws.create_unsaved(document, cx)
        });
        cx.update(|cx| {
            update_tab_media(unsaved, cx, |media| {
                media.video = "old.mkv".into();
                media.keyframes = "old_keyframes.txt".into();
            });
        });
        let tabs = open(&["a.ass"], OpenPlace::BySetting, cx);
        assert_eq!(tabs, ["b.ass", "a.ass", "c.ass", "d.ass", ""]);
        let tabs = open(&["c.ass"], OpenPlace::NewTab, cx);
        assert_eq!(tabs, ["b.ass", "a.ass", "c.ass", "d.ass", ""]);
        workspace.read_with(cx, |ws, cx| {
            assert!(ws.session(unsaved, cx).is_some_and(|s| s.is_dirty()));
        });
        cx.update(|cx| crate::lifecycle::answer_review(true, cx));
        let tabs = open(&["missing.ass"], OpenPlace::NewTab, cx);
        assert_eq!(tabs, ["b.ass", "a.ass", "c.ass", "d.ass", "a.ass", "c.ass"]);
        cx.update(|cx| {
            let replacement = workspace.read(cx).open_documents()[4];
            let media = tab_media_paths(replacement, cx);
            assert_eq!(
                (&*media.video, &*media.keyframes),
                ("", "old_keyframes.txt")
            );
        });
    }
}
