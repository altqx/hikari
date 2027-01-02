use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use futures::future::join_all;
use gpui::{App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, SharedString};
use hikari_dock::DockWorkspace;
use hikari_fonts::{FontAttachment, FontServicePort};
use hikari_matroska::mux::queue::{
    Confined, LoadedQueue, MuxJob, MuxJobState, MuxQueue, NewMuxJob, QueuedOutput, keep_files,
};
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome};
use hikari_matroska::mux::{
    MayReplace, MkvToolNixTools, MuxError, MuxPlan, output_place, read_source,
};
use hikari_mkv_panel::{
    BatchNews, MUX_ALL_COMMAND, MUX_CHANGED_COMMAND, MuxQueueAction, MuxQueueHandle,
    MuxQueuePanelRegistration, PANEL_MUX_QUEUE,
};
use hikari_panel_explorer::ProjectFileSearch;
use hikari_settings::{FolderLock, WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandRegistry, HotkeyWindow, LogSeverity, MenuItem,
    PanelRegistrationStore, SettingsChanged, SettingsHandle, WorkspaceHandle, active_project,
    active_settings_window, command_window, log_notice, register_panel_menu, window_project,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::batch::{Batch, Episodes, Looked, NotQueued, is_cancelled, is_hss};
use super::fonts::{FontInputs, FontProof};
use super::hashes::input_hash;
use super::hss::FromHss;
use super::presets::PresetList;
use super::subset;
use super::window::{MUX_WINDOW, MuxWindow, Start};
use super::{
    ASS_FILE, CountedMux, Script, chosen_folder, find_tools, fonts_in_folders, not_writable,
    on_own_thread, text, unreadable, window::font_service,
};
use crate::lifecycle::dialog_window::{self, tr, tr_args, tr_count};
use crate::line_generators::SavedFileGenerators;
use crate::panels;

const CLEAR_FINISHED: &str = "muxQueue.clearFinished";
const MOST_AT_ONCE: i64 = 4;
const QUEUE_ELSEWHERE: &str = "matroska-mux-error-queue-elsewhere";
const LOOK_AGAIN_FOR_THE_QUEUE: Duration = Duration::from_secs(5);

struct Runner {
    folder: PathBuf,
    /// Another running HikariSub that holds it runs the queue, and this one only shows it.
    lock: QueueLock,
    running: HashMap<u64, Running>,
    batch: Option<Arc<AtomicBool>>,
    quitting: bool,
}

struct Running {
    cancel: Arc<AtomicBool>,
    ended: oneshot::Receiver<()>,
}

impl Global for Runner {}

enum QueueLock {
    Held(#[expect(dead_code, reason = "held until the app quits")] FolderLock),
    /// The folder is on a drive without locks.
    NoLocks,
    Elsewhere,
}

impl QueueLock {
    fn take(folder: &Path) -> Self {
        match FolderLock::try_lock(folder) {
            Ok(Some(lock)) => Self::Held(lock),
            Ok(None) => Self::Elsewhere,
            Err(_) => Self::NoLocks,
        }
    }
}

impl Runner {
    fn new(folder: PathBuf, lock: QueueLock) -> Self {
        Self {
            folder,
            lock,
            running: HashMap::new(),
            batch: None,
            quitting: false,
        }
    }

    fn is_elsewhere(&self) -> bool {
        matches!(self.lock, QueueLock::Elsewhere)
    }

    fn load(&self) -> (MuxQueue, Option<Unread>) {
        let file = self.queue_file();
        let loaded = MuxQueue::load(&file);
        if self.is_elsewhere() {
            let shown = loaded.map(|loaded| loaded.queue);
            return (shown.unwrap_or_default(), None);
        }
        let beside = file.with_extension("json.unreadable");
        let LoadedQueue {
            mut queue,
            unreadable_jobs,
        } = match loaded {
            Ok(loaded) => loaded,
            Err(why) => {
                let _ = fs::rename(&file, beside);
                return (MuxQueue::default(), Some(Unread::All(why)));
            }
        };
        queue.go_on();
        if unreadable_jobs > 0 {
            let _ = fs::copy(&file, beside);
            return (queue, Some(Unread::Jobs(unreadable_jobs)));
        }
        if matches!(self.lock, QueueLock::Held(_)) {
            self.forget_all_but(&queue);
        }
        (queue, None)
    }

    fn forget_all_but(&self, queue: &MuxQueue) {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let id = name.strip_suffix(".log").unwrap_or(&name).parse();
            if let Ok(id) = id
                && queue.job(id).is_none()
            {
                self.forget(id);
            }
        }
    }

    fn queue_file(&self) -> PathBuf {
        self.folder.join("queue.json")
    }

    fn job_folder(&self, job: u64) -> PathBuf {
        self.folder.join(job.to_string())
    }

    fn log_file(&self, job: u64) -> PathBuf {
        self.folder.join(format!("{job}.log"))
    }

    fn forget(&self, job: u64) {
        let _ = fs::remove_dir_all(self.job_folder(job));
        let _ = fs::remove_file(self.log_file(job));
    }
}

enum Unread {
    All(MuxError),
    Jobs(usize),
}

fn tell_unread(why: Option<Unread>, cx: &mut App) {
    let text = match why {
        None => return,
        Some(Unread::All(why)) => text::error(&why, cx),
        Some(Unread::Jobs(count)) => {
            tr_count(cx, "matroska-mux-queue-jobs-unreadable", count as i64, &[])
        }
    };
    log_notice(cx, LogSeverity::Warning, text, "");
}

pub(crate) fn install(folder: PathBuf, cx: &mut App) {
    let lock = QueueLock::take(&folder);
    let runner = Runner::new(folder, lock);
    let (kept, unread) = runner.load();
    let is_elsewhere = runner.is_elsewhere();
    cx.set_global(runner);
    let queue = cx.new(|_| kept);
    let batch = cx.new(|_| BatchNews::default());
    cx.set_global(MuxQueueHandle {
        queue: queue.clone(),
        act,
        log: read_log,
        batch,
        stop_batch,
    });
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(MuxQueuePanelRegistration);
    });
    register_clear_finished(cx);
    register_batches(cx);
    cx.observe(&queue, |_, cx| {
        for window in panels::windows(cx) {
            if let Some(dock) = panels::dock(window, cx) {
                dock.update(cx, show_count);
            }
        }
    })
    .detach();
    cx.observe_new(|dock: &mut DockWorkspace, _, cx| show_count(dock, cx))
        .detach();
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
        cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
            if event.full_reload || event.changed_ids.contains(&ids::MUX_JOBS_AT_ONCE) {
                start_more(cx);
            }
        })
        .detach();
    }
    cx.on_app_quit(|cx| {
        let runner = cx.global_mut::<Runner>();
        runner.quitting = true;
        if let Some(batch) = &runner.batch {
            batch.store(true, Ordering::SeqCst);
        }
        let running = runner.running.drain().map(|(_, job)| {
            job.cancel.store(true, Ordering::SeqCst);
            job.ended
        });
        let ended = join_all(running.collect::<Vec<_>>());
        async move {
            ended.await;
        }
    })
    .detach();
    cx.defer(move |cx| {
        tell_unread(unread, cx);
        queue.update(cx, |_, cx| cx.notify());
        start_more(cx);
    });
    if is_elsewhere {
        take_over_later(cx);
    }
}

fn take_over_later(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let wait = cx.background_executor().timer(LOOK_AGAIN_FOR_THE_QUEUE);
            wait.await;
            let folder = cx.update(|cx| cx.global::<Runner>().folder.clone());
            let looked = on_own_thread(move || {
                let lock = match QueueLock::take(&folder) {
                    QueueLock::NoLocks => QueueLock::Elsewhere,
                    lock => lock,
                };
                let runner = Runner::new(folder, lock);
                let loaded = runner.load();
                (runner.lock, loaded)
            });
            let Ok((lock, (kept, unread))) = looked.await else {
                continue;
            };
            let is_done = cx.update(|cx| {
                let runner = cx.global_mut::<Runner>();
                runner.lock = lock;
                let is_elsewhere = runner.is_elsewhere();
                let is_quitting = runner.quitting;
                if let Some(queue) = queue(cx).cloned() {
                    queue.update(cx, |queue, cx| {
                        if *queue != kept {
                            *queue = kept;
                            cx.notify();
                        }
                    });
                }
                if is_elsewhere {
                    return is_quitting;
                }
                tell_unread(unread, cx);
                start_more(cx);
                true
            });
            if is_done {
                return;
            }
        }
    })
    .detach();
}

fn show_count(dock: &mut DockWorkspace, cx: &mut Context<DockWorkspace>) {
    let count = queue(cx).map_or(0, |queue| queue.read(cx).active_count());
    dock.set_badge(PANEL_MUX_QUEUE, count, cx);
}

fn register_clear_finished(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register(CommandDescriptor::custom(
            CLEAR_FINISHED,
            HotkeyWindow::Global,
        ));
        registry.register_handler(CLEAR_FINISHED, |_, _, cx| {
            let ended = change(cx, MuxQueue::clear_finished).unwrap_or_default();
            for job in ended {
                cx.global::<Runner>().forget(job);
            }
            Ok(Value::Null)
        });
        registry.set_availability(CLEAR_FINISHED, |cx| {
            if cx.global::<Runner>().is_elsewhere() {
                return CommandAvailability::Disabled(Some(QUEUE_ELSEWHERE));
            }
            let jobs = queue(cx).map(|queue| &queue.read(cx).jobs);
            if jobs.is_some_and(|jobs| jobs.iter().any(MuxJob::is_finished)) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
    });
    register_panel_menu(cx, PANEL_MUX_QUEUE, |cx| {
        let label = tr(cx, "matroska-mux-clear-finished");
        vec![
            MenuItem::literal(CLEAR_FINISHED, label)
                .icon("clear")
                .into(),
        ]
    });
}

fn register_batches(cx: &mut App) {
    let commands = [
        (MUX_ALL_COMMAND, Episodes::All),
        (MUX_CHANGED_COMMAND, Episodes::Changed),
    ];
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        for (id, episodes) in commands {
            registry.register_handler(id, move |_, window, cx| {
                let shell = command_window(window.as_deref(), cx);
                look_at_episodes(episodes, shell, cx);
                Ok(Value::Null)
            });
            registry.set_availability(id, |cx| {
                if active_project(cx).is_none() {
                    return CommandAvailability::Disabled(Some("matroska-mux-needs-project"));
                }
                match cx.try_global::<Runner>() {
                    Some(runner) if runner.is_elsewhere() => {
                        CommandAvailability::Disabled(Some(QUEUE_ELSEWHERE))
                    }
                    Some(runner) if runner.batch.is_none() => CommandAvailability::Enabled,
                    _ => CommandAvailability::Disabled(None),
                }
            });
        }
    });
}

fn stop_batch(cx: &mut App) {
    if let Some(batch) = &cx.global::<Runner>().batch {
        batch.store(true, Ordering::SeqCst);
    }
}

fn say(text: SharedString, running: bool, cx: &mut App) {
    let news = cx.global::<MuxQueueHandle>().batch.clone();
    news.update(cx, |news, cx| {
        *news = BatchNews { text, running };
        cx.notify();
    });
}

enum Step {
    LookingAt(String),
    Unsaved(String),
    Looked(String, Result<Looked, NotQueued>),
    NoTools(MuxError),
}

#[derive(Default)]
struct Tally {
    queued: usize,
    up_to_date: usize,
    never_made: usize,
    not_queued: Vec<String>,
    fonts_differ: Vec<String>,
    chapters_left_out: Vec<String>,
    unsaved: Vec<String>,
}

fn look_at_episodes(episodes: Episodes, shell: Option<WindowId>, cx: &mut App) {
    let project = shell.and_then(|shell| window_project(shell, cx));
    let (Some(project), None) = (project, &cx.global::<Runner>().batch) else {
        return;
    };
    let preset = match PresetList::for_window(shell, cx).for_batch() {
        Ok(preset) => preset,
        Err(why) => {
            let why = text::preset_unread(&why, cx);
            say(why.clone(), false, cx);
            log_notice(cx, LogSeverity::Error, why, "");
            return;
        }
    };
    let cancel = Arc::new(AtomicBool::new(false));
    cx.global_mut::<Runner>().batch = Some(Arc::clone(&cancel));
    let unsaved = unsaved_files(cx);
    let settings_window = shell.unwrap_or(WindowId(0));
    let lines = SavedFileGenerators::for_app(settings_window, Arc::clone(&cancel).into(), cx);
    let search = shell.and_then(|shell| ProjectFileSearch::new(shell, cx));
    let tools_folder = chosen_folder(cx);
    let fonts = font_service(cx).map(|service| (service, fonts_in_folders(settings_window, cx)));
    let (sender, mut steps) = mpsc::unbounded();
    let stop = Arc::clone(&cancel);
    std::thread::spawn(move || {
        let tools = match find_tools(tools_folder.as_deref()) {
            Ok(tools) => tools,
            Err(why) => {
                let _ = sender.unbounded_send(Step::NoTools(why));
                return;
            }
        };
        let mut batch = Batch {
            project,
            preset,
            tools,
            fonts,
            lines,
            force: false,
            made_twice: Vec::new(),
        };
        let files = search.map(ProjectFileSearch::run).unwrap_or_default();
        let files = files.into_iter().map(|file| file.path);
        let files: Vec<PathBuf> = files.filter(|file| is_hss(file)).collect();
        batch.compare_outputs(files.iter().cloned(), &stop);
        for file in files {
            if is_cancelled(&stop) {
                return;
            }
            let name = file.file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            let _ = sender.unbounded_send(Step::LookingAt(name.clone()));
            let looked = batch.look_at(&file, episodes, &stop);
            let has_recipe = !matches!(looked, Ok(Looked::NoRecipe));
            if has_recipe && unsaved.contains(&output_place(&file)) {
                let _ = sender.unbounded_send(Step::Unsaved(name.clone()));
            }
            let _ = sender.unbounded_send(Step::Looked(name, looked));
        }
    });
    say(tr(cx, "matroska-mux-batch-looking"), true, cx);
    cx.spawn(async move |cx| {
        let mut tally = Tally::default();
        while let Some(step) = steps.next().await {
            let job = cx.update(|cx| take_step(step, &mut tally, cx));
            if let Some((name, job)) = job {
                let added = cx.update(|cx| add(job, cx)).await;
                match added.unwrap_or(Err(MuxError::Crashed)) {
                    Ok(()) => tally.queued += 1,
                    Err(why) => {
                        let why = cx.update(|cx| text::error(&why, cx));
                        tally.not_queued.push(format!("{name}: {why}"));
                    }
                }
            }
        }
        cx.update(|cx| {
            cx.global_mut::<Runner>().batch = None;
            end_batch(episodes, &tally, cx);
        });
    })
    .detach();
}

fn unsaved_files(cx: &App) -> HashSet<PathBuf> {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
        return HashSet::new();
    };
    let workspace = workspace.0.read(cx);
    let is_dirty = |id| {
        workspace
            .session(id, cx)
            .is_some_and(|open| open.is_dirty())
    };
    let documents = workspace.documents().into_iter().filter(|id| is_dirty(*id));
    let files = documents.filter_map(|id| workspace.destination(id));
    files.map(output_place).collect()
}

fn take_step(step: Step, tally: &mut Tally, cx: &mut App) -> Option<(String, NewJob)> {
    match step {
        Step::LookingAt(file) => {
            let text = tr_args(cx, "matroska-mux-batch-looking-at", &[("file", file)]);
            say(text, true, cx);
        }
        Step::Unsaved(name) => tally.unsaved.push(name),
        Step::NoTools(why) => tally.not_queued.push(text::error(&why, cx).to_string()),
        Step::Looked(name, Ok(Looked::ToMux(ready))) => {
            if ready.fonts_differ() || ready.measures_with_other_fonts() {
                tally.fonts_differ.push(name.clone());
            }
            if ready.leaves_chapters_out() {
                tally.chapters_left_out.push(name.clone());
            }
            if will_write(&ready.plan, None, cx).is_empty() {
                return Some((name, (*ready).into()));
            }
            let why = tr(cx, "matroska-mux-not-queued-twice");
            tally.not_queued.push(format!("{name}: {why}"));
        }
        Step::Looked(_, Ok(Looked::UpToDate)) => tally.up_to_date += 1,
        Step::Looked(_, Ok(Looked::NeverMade)) => tally.never_made += 1,
        Step::Looked(_, Ok(Looked::NoRecipe)) => {}
        Step::Looked(_, Err(why)) if why.is_cancelled() => {}
        Step::Looked(name, Err(why)) => {
            let why = text::not_queued(&why, &name, cx);
            tally.not_queued.push(format!("{name}: {why}"));
        }
    }
    None
}

fn end_batch(episodes: Episodes, tally: &Tally, cx: &mut App) {
    let command = match episodes {
        Episodes::All => "hotkeys-mux-all-episodes",
        Episodes::Changed => "hotkeys-mux-changed-episodes",
    };
    let args = [
        ("arg1", tr(cx, command).to_string()),
        ("arg2", tally.queued.to_string()),
        ("arg3", tally.up_to_date.to_string()),
    ];
    let mut parts = vec![tr_args(cx, "matroska-mux-batch-summary", &args)];
    let counts = [
        ("matroska-mux-batch-never-made", tally.never_made),
        ("matroska-mux-batch-not-queued", tally.not_queued.len()),
    ];
    for (id, count) in counts.into_iter().filter(|(_, count)| *count > 0) {
        parts.push(tr_count(cx, id, count as i64, &[]));
    }
    say(parts.join(" · ").into(), false, cx);
    let lists = [
        ("matroska-mux-episodes-not-queued", &tally.not_queued),
        ("matroska-mux-episodes-fonts-differ", &tally.fonts_differ),
        (
            "matroska-mux-episodes-chapters-left-out",
            &tally.chapters_left_out,
        ),
        ("matroska-mux-episodes-unsaved", &tally.unsaved),
    ];
    for (id, files) in lists.into_iter().filter(|(_, files)| !files.is_empty()) {
        let title = tr(cx, id);
        log_notice(cx, LogSeverity::Warning, title, files.join("\n"));
    }
}

fn queue(cx: &App) -> Option<&Entity<MuxQueue>> {
    Some(&cx.try_global::<MuxQueueHandle>()?.queue)
}

fn change<R>(cx: &mut App, change: impl FnOnce(&mut MuxQueue) -> R) -> Option<R> {
    if cx.global::<Runner>().is_elsewhere() {
        return None;
    }
    let queue = queue(cx)?.clone();
    let (result, saved) = queue.update(cx, |queue, cx| {
        let result = change(queue);
        cx.notify();
        let runner = cx.global::<Runner>();
        let saved = fs::create_dir_all(&runner.folder)
            .map_err(|error| MuxError::NotWritable {
                file: runner.folder.clone(),
                reason: error.to_string(),
            })
            .and_then(|()| queue.save(&runner.queue_file()));
        (result, saved)
    });
    if let Err(why) = saved {
        let title = tr(cx, "matroska-mux-queue-not-saved");
        log_notice(cx, LogSeverity::Warning, title, text::error(&why, cx));
    }
    Some(result)
}

pub(super) fn is_here(cx: &App) -> bool {
    let runner = cx.try_global::<Runner>();
    runner.is_some_and(|runner| !runner.is_elsewhere())
}

pub(super) fn will_write(plan: &MuxPlan, edited: Option<u64>, cx: &App) -> Vec<QueuedOutput> {
    let outputs = queue(cx).map(|queue| queue.read(cx).will_write(plan));
    let others = outputs.into_iter().flatten();
    others.filter(|output| Some(output.job) != edited).collect()
}

pub(super) fn uses(file: &Path, cx: &App) -> bool {
    queue(cx).is_some_and(|queue| queue.read(cx).uses(file))
}

pub(super) struct NewJob {
    pub plan: MuxPlan,
    pub script: Arc<Script>,
    pub fonts: Vec<FontAttachment>,
    pub proves_fonts: bool,
    pub replaces: MayReplace,
    pub replaces_outputs_of: Vec<u64>,
    pub confined_to: Option<PathBuf>,
    pub edited: Option<u64>,
}

pub(super) struct HeldJob {
    pub id: u64,
    _let_go: oneshot::Sender<()>,
}

impl HeldJob {
    fn take(id: u64, cx: &mut App) -> Option<(Self, MuxJob)> {
        let job = change(cx, |queue| queue.hold(id).cloned()).flatten()?;
        let (let_go, dropped) = oneshot::channel();
        cx.spawn(async move |cx| {
            let _ = dropped.await;
            cx.update(|cx| {
                change(cx, |queue| queue.release(id));
                start_more(cx);
            });
        })
        .detach();
        let held = Self {
            id,
            _let_go: let_go,
        };
        Some((held, job))
    }

    pub(super) fn remove(self, cx: &mut App) {
        if change(cx, |queue| queue.take(self.id)).flatten().is_some() {
            cx.global::<Runner>().forget(self.id);
        }
    }
}

pub(super) fn add(job: NewJob, cx: &mut App) -> oneshot::Receiver<Result<(), MuxError>> {
    let (done, answer) = oneshot::channel();
    let Some(queue) = queue(cx).cloned() else {
        return answer;
    };
    if !is_here(cx) {
        let _ = done.send(Err(MuxError::QueueElsewhere));
        return answer;
    }
    let id = queue.update(cx, |queue, cx| {
        let runner = cx.global::<Runner>();
        loop {
            let id = queue.new_id();
            if !runner.job_folder(id).exists() {
                return id;
            }
        }
    });
    let folder = cx.global::<Runner>().job_folder(id);
    let NewJob {
        mut plan,
        script,
        fonts,
        proves_fonts,
        replaces,
        replaces_outputs_of,
        confined_to,
        edited,
    } = job;
    let label = script.title.clone();
    let kept = on_own_thread(move || {
        let kept = script
            .keep_in(&folder, &fonts, proves_fonts)
            .and_then(|()| keep_files(&mut plan, &script.folder, &folder));
        if kept.is_err() {
            let _ = fs::remove_dir_all(&folder);
        }
        let confined = confined_to.map(|folder| Confined::new(&plan, folder));
        kept.map(|()| NewMuxJob {
            label,
            plan,
            replaces,
            replaces_outputs_of,
            confined,
        })
    });
    cx.spawn(async move |cx| {
        let Ok(kept) = kept.await else { return };
        let added = kept.and_then(|job| {
            cx.update(|cx| {
                let mut others = will_write(&job.plan, edited, cx).into_iter();
                let agreed = &job.replaces_outputs_of;
                if let Some(other) = others.find(|other| !agreed.contains(&other.job)) {
                    cx.global::<Runner>().forget(id);
                    return Err(MuxError::OutputBusy { file: other.file });
                }
                change(cx, |queue| match edited {
                    Some(old) => queue.replace(old, id, job),
                    None => queue.add(id, job),
                });
                if let Some(old) = edited {
                    cx.global::<Runner>().forget(old);
                }
                start_more(cx);
                Ok(())
            })
        });
        let _ = done.send(added);
    })
    .detach();
    answer
}

fn at_once(cx: &App) -> usize {
    let set = cx.try_global::<SettingsHandle>().map(|settings| {
        let settings = settings.0.read(cx);
        settings.integer(ids::MUX_JOBS_AT_ONCE, WindowId(0))
    });
    usize::try_from(set.unwrap_or(1).clamp(1, MOST_AT_ONCE)).unwrap_or(1)
}

fn start_more(cx: &mut App) {
    if cx
        .try_global::<Runner>()
        .is_none_or(|runner| runner.quitting || runner.is_elsewhere())
    {
        return;
    }
    let most = at_once(cx);
    while let Some(id) = queue(cx).and_then(|queue| queue.read(cx).next_to_start(most)) {
        start(id, cx);
    }
}

fn start(id: u64, cx: &mut App) {
    let started = change(cx, |queue| {
        let job = queue.job_mut(id)?;
        job.state = MuxJobState::Running;
        Some(job.clone())
    });
    let Some(job) = started.flatten() else {
        return;
    };
    let MuxJob {
        mut plan,
        replaces,
        confined,
        ..
    } = job;
    let cancel = Arc::new(AtomicBool::new(false));
    let (ending, ended) = oneshot::channel();
    let runner = cx.global_mut::<Runner>();
    let folder = runner.job_folder(id);
    let running = Running {
        cancel: Arc::clone(&cancel),
        ended,
    };
    runner.running.insert(id, running);
    let tools_folder = chosen_folder(cx);
    let in_folders = fonts_in_folders(active_settings_window(cx), cx);
    let fonts = font_service(cx).map(|service| (service, in_folders));
    let (sender, mut progress) = mpsc::unbounded();
    let outcome = on_own_thread(move || {
        let _counted = (ending, CountedMux::new());
        let mut last = None;
        let report = |message: &GuiMessage| {
            if let GuiMessage::Progress(percent) = message
                && last.replace(*percent) != Some(*percent)
            {
                let _ = sender.unbounded_send(*percent);
            }
        };
        if let Some(confined) = confined {
            confined.check()?;
        }
        let tools = find_tools(tools_folder.as_deref())?;
        replaces.refuse_others(&tools, plan.existing_outputs(), Some(&cancel))?;
        plan.input_hash = Some(input_hash(&plan, &cancel)?);
        let place = folder.join("check");
        let proof = match fonts {
            Some((service, in_folders)) => {
                font_proof(&tools, service, in_folders, &plan, &folder, &place, &cancel)
            }
            None => Ok(None),
        };
        let outcome =
            proof.and_then(|proof| subset::run(&tools, plan, proof, &replaces, &cancel, report));
        let _ = fs::remove_dir_all(&place);
        outcome
    });
    cx.spawn(async move |cx| {
        while let Some(percent) = progress.next().await {
            cx.update(|cx| {
                if let Some(queue) = queue(cx).cloned() {
                    queue.update(cx, |queue, cx| {
                        if let Some(job) = queue.job_mut(id) {
                            job.progress = Some(percent);
                        }
                        cx.notify();
                    });
                }
            });
        }
        let outcome = outcome.await.unwrap_or(Err(MuxError::Crashed));
        cx.update(|cx| finish(id, outcome, cx));
    })
    .detach();
}

fn font_proof(
    tools: &MkvToolNixTools,
    service: Arc<dyn FontServicePort>,
    in_folders: Vec<FontAttachment>,
    plan: &MuxPlan,
    folder: &Path,
    place: &Path,
    cancel: &AtomicBool,
) -> Result<Option<FontProof>, MuxError> {
    let kept = KeptScript::read(folder)?;
    let Some(video) = plan.video_file().filter(|_| kept.proves_fonts) else {
        return Ok(None);
    };
    let source = read_source(tools, video, Some(cancel))?;
    let fonts = kept.fonts_in(folder)?;
    let inputs = FontInputs::read(tools, &source, plan, &fonts, place, in_folders, cancel)?;
    Ok(Some(FontProof {
        service,
        inputs: Arc::new(inputs),
        plan: plan.clone(),
        renamed: Vec::new(),
    }))
}

fn finish(id: u64, outcome: Result<MuxRunOutcome, MuxError>, cx: &mut App) {
    let runner = cx.global_mut::<Runner>();
    runner.running.remove(&id);
    if runner.quitting {
        return;
    }
    let mut said = Vec::new();
    let mut written = None;
    let mut made = Vec::new();
    let (state, notes) = match outcome {
        Ok(outcome) => {
            let mut notes = text::notes_of(&outcome, cx);
            let state = outcome.state();
            if state != MuxJobState::Failed {
                notes.splice(0..0, text::parts_made(&outcome, cx));
                made = outcome.outputs;
            }
            said = outcome.log_lines;
            written = match state {
                MuxJobState::Failed => outcome.partial_output,
                _ => Some(outcome.final_output),
            };
            (state, notes)
        }
        Err(MuxError::Cancelled) => (MuxJobState::Cancelled, Vec::new()),
        Err(why) => (MuxJobState::Failed, vec![text::error(&why, cx)]),
    };
    let notes: Vec<String> = notes.iter().map(SharedString::to_string).collect();
    said.splice(0..0, notes.iter().cloned());
    let runner = cx.global::<Runner>();
    let _ = fs::write(runner.log_file(id), said.join("\n"));
    if matches!(state, MuxJobState::Done | MuxJobState::DoneWithWarnings) {
        let _ = fs::remove_dir_all(runner.job_folder(id));
    }
    let output = change(cx, |queue| {
        queue.made(id, &made);
        let job = queue.job_mut(id)?;
        job.end(state, &notes, written);
        Some(job.plan.output_path.clone())
    });
    if state == MuxJobState::Failed
        && let Some(output) = output.flatten()
    {
        let file = output.file_name().unwrap_or_default();
        let args = [("file", file.to_string_lossy().into_owned())];
        let title = tr_args(cx, "matroska-mux-failed", &args);
        let why = notes.into_iter().next().unwrap_or_default();
        log_notice(cx, LogSeverity::Error, title, why);
    }
    start_more(cx);
}

fn act(action: MuxQueueAction, id: u64, cx: &mut App) {
    if !is_here(cx) && action != MuxQueueAction::ShowInFolder {
        log_notice(cx, LogSeverity::Info, tr(cx, QUEUE_ELSEWHERE), "");
        return;
    }
    match action {
        MuxQueueAction::Cancel => {
            let running = cx.global::<Runner>().running.get(&id);
            if let Some(running) = running {
                running.cancel.store(true, Ordering::SeqCst);
                return;
            }
            change(cx, |queue| {
                let waiting = queue.job_mut(id);
                if let Some(job) = waiting.filter(|job| job.state == MuxJobState::Pending) {
                    job.state = MuxJobState::Cancelled;
                }
            });
        }
        MuxQueueAction::Retry => {
            change(cx, |queue| queue.retry(id));
            start_more(cx);
        }
        MuxQueueAction::Edit => edit(id, cx),
        MuxQueueAction::ShowInFolder => {
            let job = queue(cx).and_then(|queue| queue.read(cx).job(id));
            if let Some(file) = job.and_then(|job| job.written.clone()) {
                cx.reveal_path(&file);
            }
        }
    }
}

pub(super) fn is_window_open(cx: &mut App) -> bool {
    let Some(open) = dialog_window::handle(MUX_WINDOW, cx) else {
        return false;
    };
    let _ = open.update(cx, |_, window, _| window.activate_window());
    let title = tr(cx, "matroska-mux-close-the-window-first");
    log_notice(cx, LogSeverity::Info, title, "");
    true
}

fn edit(id: u64, cx: &mut App) {
    let is_held = queue(cx)
        .and_then(|queue| queue.read(cx).job(id))
        .is_some_and(|job| job.held);
    if is_held {
        if let Some(open) = dialog_window::handle(MUX_WINDOW, cx) {
            let _ = open.update(cx, |_, window, _| window.activate_window());
        }
        return;
    }
    if is_window_open(cx) {
        return;
    }
    let folder = cx.global::<Runner>().job_folder(id);
    let Some((held, job)) = HeldJob::take(id, cx) else {
        return;
    };
    let MuxJob {
        mut plan, confined, ..
    } = job;
    let (script, plan) = match Script::copy_of_kept(&folder, &mut plan) {
        Ok(script) => (script, plan),
        Err(why) => {
            let title = tr(cx, "matroska-mux-job-not-opened");
            log_notice(cx, LogSeverity::Error, title, text::error(&why, cx));
            return;
        }
    };
    let shell = command_window(None, cx);
    let presets = PresetList::for_window(shell, cx);
    MuxWindow::open(
        script,
        presets,
        Start::Job {
            held,
            plan: Box::new(plan),
            confined_to: confined.map(|confined| confined.folder().to_path_buf()),
        },
        cx,
    );
}

fn read_log(job: u64, cx: &App) -> String {
    let runner = cx.try_global::<Runner>();
    runner
        .and_then(|runner| fs::read_to_string(runner.log_file(job)).ok())
        .unwrap_or_default()
}

#[derive(Serialize, Deserialize)]
struct KeptScript {
    title: String,
    document: Option<PathBuf>,
    hss: Option<FromHss>,
    fonts: Vec<String>,
    proves_fonts: bool,
}

const SCRIPT_FILE: &str = "script.json";

fn font_file(folder: &Path, index: usize) -> PathBuf {
    folder.join(format!("attached-{index}"))
}

impl KeptScript {
    fn read(folder: &Path) -> Result<Self, MuxError> {
        let file = folder.join(SCRIPT_FILE);
        let unreadable = |reason: String| MuxError::Unreadable {
            file: file.clone(),
            reason,
        };
        let json = fs::read(&file).map_err(|error| unreadable(error.to_string()))?;
        serde_json::from_slice(&json).map_err(|error| unreadable(error.to_string()))
    }

    fn fonts_in(&self, folder: &Path) -> Result<Vec<FontAttachment>, MuxError> {
        let read = |(index, name): (usize, &String)| {
            let file = font_file(folder, index);
            let bytes = fs::read(&file).map_err(unreadable(&file))?;
            Ok(FontAttachment {
                name: name.clone(),
                bytes: bytes.into(),
            })
        };
        self.fonts.iter().enumerate().map(read).collect()
    }
}

impl Script {
    fn keep_in(
        &self,
        folder: &Path,
        fonts: &[FontAttachment],
        proves_fonts: bool,
    ) -> Result<(), MuxError> {
        fs::create_dir_all(folder).map_err(not_writable(folder))?;
        for (index, font) in fonts.iter().enumerate() {
            let file = font_file(folder, index);
            fs::write(&file, &font.bytes).map_err(not_writable(&file))?;
        }
        let ass = folder.join(ASS_FILE);
        fs::copy(&self.ass, &ass).map_err(not_writable(&ass))?;
        let kept = KeptScript {
            title: self.title.clone(),
            document: self.document.clone(),
            hss: self.hss.clone(),
            fonts: fonts.iter().map(|font| font.name.clone()).collect(),
            proves_fonts,
        };
        let file = folder.join(SCRIPT_FILE);
        serde_json::to_vec(&kept)
            .map_err(std::io::Error::other)
            .and_then(|json| fs::write(&file, json))
            .map_err(not_writable(&file))
    }

    fn copy_of_kept(job_folder: &Path, plan: &mut MuxPlan) -> Result<Self, MuxError> {
        let kept = KeptScript::read(job_folder)?;
        let kept_ass = job_folder.join(ASS_FILE);
        let fonts = kept.fonts_in(job_folder)?;
        let ass = fs::read(&kept_ass).map_err(unreadable(&kept_ass))?;
        let mut script = Self::write_bytes(&ass, fonts, kept.title, kept.document)
            .map_err(not_writable(&std::env::temp_dir()))?;
        script.hss = kept.hss;
        keep_files(plan, job_folder, &script.folder)?;
        Ok(script)
    }
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_subtitle::Document;

    use super::*;

    #[test]
    fn an_edited_job_has_a_copy_of_its_script_with_its_fonts_and_chapters() {
        let folder = std::env::temp_dir().join(format!("hikari-mux-job-{}", std::process::id()));
        let ass = b"[Script Info]\nTitle: a\n\n[Fonts]\nfontname: a_0.ttf\n!!!!\n";
        let subtitles = Document::new(load_ass(ass).document);
        let document = Some(PathBuf::from("/subs/ep04.hss"));
        let mut script = Script::write(subtitles, "ep04.hss".into(), document).unwrap();
        script.hss = Some(FromHss {
            language: "pl".into(),
            seed: Some("q4m7d2xa".into()),
            ..FromHss::default()
        });
        script.keep_in(&folder, &script.fonts, true).unwrap();
        let ass = fs::read(&script.ass).unwrap();
        let hss = script.hss.clone();
        drop(script);

        assert!(KeptScript::read(&folder).unwrap().proves_fonts);
        let mut plan = MuxPlan {
            chapters_file: Some(folder.join(ASS_FILE)),
            ..MuxPlan::default()
        };
        let again = Script::copy_of_kept(&folder, &mut plan).unwrap();
        assert_eq!(plan.chapters_file.as_ref(), Some(&again.ass));
        assert_eq!(again.title, "ep04.hss");
        assert_eq!(again.document.as_deref(), Some(Path::new("/subs/ep04.hss")));
        assert_eq!(again.hss, hss);
        assert_eq!(fs::read(&again.ass).unwrap(), ass);
        assert_eq!(again.fonts[0].name, "a_0.ttf");
        assert_eq!(*again.fonts[0].bytes, [0, 0, 0]);
        let copy = again.folder.clone();
        drop(again);
        assert!(!copy.exists());
        assert_eq!(fs::read(folder.join(ASS_FILE)).unwrap(), ass);
        fs::remove_dir_all(folder).unwrap();
    }
}
