use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription, Task, WeakEntity,
};
use hikari_automation::{
    AutomationExportFilterRunner, AutomationManager, BUILTIN_KARAOKE_TEMPLATER, BehindDrive,
    DialogHandler, DialogReply, MacroRef, RecommendedScriptSpec, Resolution, RunLineLevel,
    RunOutcome, ScriptHostEvent, ServiceHandler, ServiceReply, automation_folders,
    choose_autoload_scripts, export_scripts_info, is_builtin_script, macro_snapshot_of,
    script_file_name,
};
use hikari_document::{DocumentId, SessionSerial};
use hikari_helper_framing::MAX_PAYLOAD;
use hikari_lua_protocol::{
    DialogRequest, DialogResult, HostServiceRequest, MacroCheck, MacroCheckVerdict, MacroSnapshot,
    ScriptState, ScriptStatus,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandCaller, DocumentSessionEntity, I18nEntity, I18nHandle, LocaleChanged, SettingsChanged,
    SettingsHandle, SharedSessionHandle, WorkspaceHandle, active_settings_window, document_project,
};

use crate::dialog_memory::{
    ScriptDialogMemory, cancel_answer, dialog_memory_key, last_dialog_answer, safe_prefill,
};
use crate::packages::ScriptPackages;
use crate::progress::AutomationProgressController;
use crate::repeat::{
    AutomationRepeatController, DialogReplayDecision, GivenAnswers, RecordedDialogAnswer,
};
use crate::resolution_ui::ResolutionDialogHandle;
use crate::script_dialog::{
    DialogShownOptions, ScriptDialogController, ScriptDialogHandle, ScriptDialogViewEvent,
    open_script_dialog, sync_active_i18n,
};

mod approved_script;
mod editor;
mod listed;
mod media;
mod packages;
mod requested;
mod runs;
mod services;

use approved_script::ApprovedRun;
pub use approved_script::{ApprovedScript, ApprovedScriptEnd, ScriptNotStarted};
pub use editor::edit_script;
pub(crate) use editor::{edit_in_set_editor, show_unapproved};
use listed::Listed;
pub use listed::{AskedAbout, ScriptAnswer, ScriptQuestion};
pub use media::{FrameReply, MacroMediaHandle, MacroMediaSource, MediaPlace};
use packages::ActiveTask;
use requested::add_to_log;
pub use requested::{FinishedRun, MacroOutcome, MacroRequest, NotStarted};
pub use services::MediaAnswers;
use services::{ServiceMemory, is_measuring};

const CARD_TICK: Duration = Duration::from_millis(250);
const MACRO_CHECK_BUDGET: Duration = Duration::from_millis(500);

#[derive(Clone, PartialEq, Eq)]
struct CheckKey {
    serial: SessionSerial,
    revision: u64,
    generation: u64,
    selected: Vec<i32>,
    active: i32,
}

#[derive(Default)]
struct MacroChecks {
    key: Option<CheckKey>,
    pending: bool,
    done: bool,
    rerun: bool,
    refused_size: Option<usize>,
    by_ordinal: BTreeMap<usize, MacroCheck>,
}

/// What a macro's check says for the Automation menu: why it can't run, a note, help, a check mark.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroCheckView {
    pub reason: Option<String>,
    pub note: Option<String>,
    pub help: Option<String>,
    pub active: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct AutomationRuntimeConfig {
    pub helper_path: PathBuf,
    pub shipped_dir: PathBuf,
    pub user_dir: Option<PathBuf>,
    pub behind_drive: Option<BehindDrive>,
}

impl AutomationRuntimeConfig {
    /// `include_dir` is `<shipped>/automation/Include`, so the shipped root is two levels up.
    pub fn from_include_dir(
        helper_path: PathBuf,
        include_dir: &Path,
        user_dir: Option<PathBuf>,
    ) -> Self {
        let include_dir = std::path::absolute(include_dir).unwrap_or_else(|_| include_dir.into());
        let shipped_dir = include_dir
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Self {
            helper_path,
            shipped_dir,
            user_dir,
            behind_drive: None,
        }
    }

    fn folders(&self) -> hikari_automation::AutomationFolders {
        let user = self
            .user_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        automation_folders(&self.shipped_dir.to_string_lossy(), &user, cfg!(windows))
    }

    fn compile_cache(&self) -> Option<String> {
        let user = self.user_dir.as_ref()?;
        let cache = user.join("cache").join("lua");
        Some(cache.to_string_lossy().into_owned())
    }

    pub fn include_dirs(&self) -> String {
        self.folders().include.join("\n")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AutomationRuntimeEvent {
    Changed,
    /// [`AutomationRuntime::question`] has a new question for the user.
    Ask,
    RunFinished(Rc<FinishedRun>),
    ScriptFailed {
        script: String,
        failure: ScriptFailure,
    },
    Installed(&'static RecommendedScriptSpec),
    Notice(MacroNotice),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptFailure {
    NotLoaded,
    RunFailed,
    HelperLost,
    ForceStopped,
}

impl ScriptFailure {
    fn of(event: &ScriptHostEvent) -> Option<Self> {
        match event {
            ScriptHostEvent::LoadFailed(_) => Some(Self::NotLoaded),
            ScriptHostEvent::Finished { outcome, .. } => match outcome {
                RunOutcome::Failed => Some(Self::RunFailed),
                RunOutcome::HelperLost => Some(Self::HelperLost),
                RunOutcome::ForceStopped => Some(Self::ForceStopped),
                RunOutcome::Ok | RunOutcome::Cancelled | RunOutcome::NotValid => None,
            },
            _ => None,
        }
    }
}

/// Something the user is told: an error in a message box, anything else in a passing notice.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MacroNotice {
    pub error: bool,
    pub title: String,
    pub text: String,
    pub details: Option<String>,
    /// A script to open in the editor.
    pub edit: Option<String>,
}

/// How the user started a macro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunOrigin {
    Menu,
    Shortcut,
    LastScript,
}

impl RunOrigin {
    fn notice_title(self) -> &'static str {
        match self {
            Self::LastScript => LAST_SCRIPT_TITLE,
            Self::Menu | Self::Shortcut => "automation-automation",
        }
    }
}

const LAST_SCRIPT_TITLE: &str = "main-window-run-the-last-loaded-script";

struct ActiveRun {
    session: WeakEntity<DocumentSessionEntity>,
    snapshot: MacroSnapshot,
    path: String,
    ordinal: usize,
    macro_name: String,
    origin: RunOrigin,
    document: Option<DocumentId>,
    log: String,
    answers: Option<GivenAnswers>,
    project_root: Option<PathBuf>,
    dialogs: Arc<Mutex<Vec<RecordedDialogAnswer>>>,
    replaying: bool,
    replay_changed: bool,
    cancelled_at_dialog: Arc<AtomicBool>,
    serial: SessionSerial,
    /// What must agree before the macro runs, and how many of them have.
    validations: Vec<MacroRef>,
    step: usize,
    /// The script at work now: one that validates, or the macro's own.
    active: String,
    resolution: Option<Resolution>,
    declined: bool,
}

/// How a run that [`AutomationRuntime::begin_templater_run`] put in the log ended.
pub(crate) enum TemplaterRunEnd {
    Applied {
        problems: bool,
        summary: String,
        details: String,
    },
    Cancelled(String),
    Failed(String),
}

impl TemplaterRunEnd {
    pub(crate) fn applied() -> Self {
        Self::Applied {
            problems: false,
            summary: String::new(),
            details: String::new(),
        }
    }
}

enum Wake {
    Events,
    Dialog(DialogRequest, DialogReply),
    Service(HostServiceRequest, ServiceReply),
    /// From the install or uninstall with this run id.
    Task(i32, ScriptHostEvent),
}

/// How a script's helper reaches the runtime.
struct Asks {
    wakes: mpsc::UnboundedSender<Wake>,
    dialog: DialogHandler,
    service: ServiceHandler,
}

impl Asks {
    fn new(wakes: mpsc::UnboundedSender<Wake>, services: Option<ServiceHandler>) -> Self {
        let (dialog_tx, service_tx) = (wakes.clone(), wakes.clone());
        Self {
            wakes,
            dialog: Arc::new(move |request, reply| {
                let _ = dialog_tx.unbounded_send(Wake::Dialog(request, reply));
            }),
            service: Arc::new(move |request, reply| match &services {
                Some(measure) if is_measuring(request.service) => measure(request, reply),
                _ => {
                    let _ = service_tx.unbounded_send(Wake::Service(request, reply));
                }
            }),
        }
    }
}

async fn let_the_window_draw() {
    let mut waited = false;
    std::future::poll_fn(|cx| {
        if std::mem::replace(&mut waited, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// Owns the loaded Lua scripts, runs macros against the active document and shows their dialogs.
pub struct AutomationRuntime {
    config: AutomationRuntimeConfig,
    recording: Option<(String, usize)>,
    wanted_run: Option<(WindowId, i32)>,
    wanted_script: Option<String>,
    manager: AutomationManager,
    scripts: Vec<ScriptStatus>,
    listed: Listed,
    run: Option<ActiveRun>,
    approved: Option<ApprovedRun>,
    task: Option<ActiveTask>,
    packages: ScriptPackages,
    asks: Asks,
    last_macro: Option<(String, usize)>,
    repeat: AutomationRepeatController,
    last_message: String,
    progress: AutomationProgressController,
    dialog: Option<ScriptDialogHandle>,
    resolution_dialog: Option<ResolutionDialogHandle>,
    services: ServiceMemory,
    card_tick: Option<(Instant, Task<()>)>,
    checks: BTreeMap<String, MacroChecks>,
    pending_locale_reload: bool,
    _pump: Task<()>,
    _trace_setting: Option<Subscription>,
    _locale: Option<Subscription>,
}

impl EventEmitter<AutomationRuntimeEvent> for AutomationRuntime {}

#[derive(Clone)]
pub struct AutomationRuntimeHandle(pub Entity<AutomationRuntime>);

impl Global for AutomationRuntimeHandle {}

impl AutomationRuntime {
    pub fn new(
        config: AutomationRuntimeConfig,
        services: Option<ServiceHandler>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded::<Wake>();
        let mut manager = AutomationManager::new(&config.helper_path, config.include_dirs());
        let events_wait = Arc::new(AtomicBool::new(false));
        let (observer_tx, observed) = (tx.clone(), Arc::clone(&events_wait));
        manager.set_observer(Arc::new(move || {
            if !observed.swap(true, Ordering::AcqRel) {
                let _ = observer_tx.unbounded_send(Wake::Events);
            }
        }));
        let asks = Asks::new(tx, services);
        manager.set_dialog_handler(Some(Arc::clone(&asks.dialog)));
        manager.set_service_handler(Some(Arc::clone(&asks.service)));
        read_trace_level(&mut manager, cx);
        let trace_setting = cx.try_global::<SettingsHandle>().map(|s| s.0.clone());
        let trace_setting = trace_setting.map(|settings| {
            cx.subscribe(
                &settings,
                |rt: &mut Self, _, event: &SettingsChanged, cx| {
                    if event.full_reload || event.changed_ids.contains(&ids::AUTOMATION_TRACE_LEVEL)
                    {
                        read_trace_level(&mut rt.manager, cx);
                        rt.refresh(cx);
                    }
                },
            )
        });
        let locale = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| {
                follow_language(&i18n, cx);
                cx.subscribe(&i18n, |rt: &mut Self, i18n, _: &LocaleChanged, cx| {
                    follow_language(&i18n, cx);
                    rt.reload_for_locale(cx);
                })
            });
        for folder in config.folders().made {
            let _ = std::fs::create_dir_all(folder);
        }
        let listed = Listed::new(&config, &mut manager);
        if let Some(cache) = config.compile_cache() {
            manager.set_compile_cache(cache);
        }
        let pump = cx.spawn(async move |this, cx| {
            while let Some(wake) = rx.next().await {
                let alive = this.update(cx, |rt, cx| match wake {
                    Wake::Events => {
                        events_wait.swap(false, Ordering::AcqRel);
                        rt.pump(cx);
                    }
                    Wake::Dialog(request, reply) => rt.present_dialog(request, reply, cx),
                    Wake::Service(request, reply) => rt.serve(&request, reply, cx),
                    Wake::Task(run, event) => rt.task_event(run, event, cx),
                });
                if alive.is_err() {
                    break;
                }
                let_the_window_draw().await;
            }
        });
        Self {
            config,
            manager,
            scripts: Vec::new(),
            listed,
            run: None,
            approved: None,
            task: None,
            packages: ScriptPackages::default(),
            asks,
            recording: None,
            wanted_run: None,
            wanted_script: None,
            last_macro: None,
            repeat: AutomationRepeatController::new(),
            last_message: String::new(),
            progress: AutomationProgressController::new(),
            dialog: None,
            resolution_dialog: None,
            services: ServiceMemory::default(),
            card_tick: None,
            checks: BTreeMap::new(),
            pending_locale_reload: false,
            _pump: pump,
            _trace_setting: trace_setting,
            _locale: locale,
        }
    }

    /// Reloads currently loaded scripts so `aegisub.gettext` names reflect the active locale.
    pub fn reload_for_locale(&mut self, cx: &mut Context<Self>) {
        if self.running() {
            self.pending_locale_reload = true;
            return;
        }
        self.pending_locale_reload = false;
        let paths: Vec<String> = self
            .manager
            .scripts()
            .into_iter()
            .map(|script| script.path)
            .collect();
        let mut reloaded = false;
        for path in paths {
            reloaded |= self.manager.reload(&path);
        }
        if reloaded {
            self.refresh(cx);
        }
    }

    pub fn scripts(&self) -> &[ScriptStatus] {
        &self.scripts
    }

    pub fn is_document_script(&self, path: &str) -> bool {
        self.listed.document.scripts().iter().any(|p| p == path)
    }

    pub fn progress(&self) -> &AutomationProgressController {
        &self.progress
    }

    pub fn progress_mut(&mut self) -> &mut AutomationProgressController {
        &mut self.progress
    }

    /// Whether a macro, or a recommended script's install or uninstall, is at work.
    pub fn running(&self) -> bool {
        self.run.is_some() || self.task.is_some()
    }

    pub fn running_macro(&self) -> Option<(&str, usize)> {
        self.run.as_ref().map(|r| (r.path.as_str(), r.ordinal))
    }

    pub fn running_title(&self) -> Option<&str> {
        self.run.as_ref().map(|r| r.macro_name.as_str())
    }

    pub fn last_message(&self) -> &str {
        &self.last_message
    }

    pub fn can_rerun(&self) -> bool {
        !self.running()
            && self
                .last_macro
                .as_ref()
                .is_some_and(|(p, o)| self.macro_name(p, *o).is_some())
    }

    pub fn last_macro_name(&self) -> Option<String> {
        let (path, ordinal) = self.last_macro.as_ref()?;
        self.macro_name(path, *ordinal)
    }

    fn macro_name(&self, path: &str, ordinal: usize) -> Option<String> {
        self.scripts
            .iter()
            .find(|s| s.path == path)
            .and_then(|s| s.info.macros.get(ordinal))
            .map(|m| m.name.clone())
    }

    fn disabled_autoload(&self, cx: &App) -> Vec<String> {
        cx.try_global::<SettingsHandle>()
            .map(|s| {
                s.0.read(cx)
                    .list(ids::AUTOMATION_DISABLED_AUTOLOAD, WindowId(0))
            })
            .unwrap_or_default()
    }

    pub fn autoload_enabled(&self, path: &str, cx: &App) -> bool {
        let name = script_file_name(path);
        !self
            .disabled_autoload(cx)
            .iter()
            .any(|off| names_match(off, name))
    }

    /// Whether a plugin or AI agent may run `path`: it is loaded, and its file hasn't changed since.
    pub fn may_run_for_api(&self, path: &str) -> bool {
        self.manager.unchanged_since_load(path)
    }

    /// The loaded scripts' export filters, and what runs them.
    pub fn export_filters(
        &self,
    ) -> (
        Vec<hikari_tools::export_steps::ExportScriptInfo>,
        AutomationExportFilterRunner,
    ) {
        (
            export_scripts_info(&self.manager),
            AutomationExportFilterRunner::new(&self.manager),
        )
    }

    pub(crate) fn registry(&mut self) -> &hikari_automation::AutomationRegistry {
        self.manager.registry()
    }

    /// Asks the panel to record a shortcut in the row of this macro.
    pub(crate) fn ask_recording(&mut self, path: &str, ordinal: usize, cx: &mut Context<Self>) {
        self.recording = Some((path.to_owned(), ordinal));
        cx.notify();
    }

    /// Asks the panel in the main window `shell` to show a run's log.
    pub(crate) fn ask_run(&mut self, shell: WindowId, run: i32, cx: &mut Context<Self>) {
        self.wanted_run = Some((shell, run));
        cx.notify();
    }

    /// Asks the panel to show a script's macros.
    pub(crate) fn ask_script(&mut self, path: &str, cx: &mut Context<Self>) {
        self.wanted_script = Some(path.to_owned());
        cx.notify();
    }

    pub(crate) fn take_wanted_script(&mut self) -> Option<String> {
        self.wanted_script.take()
    }

    pub(crate) fn take_wanted_run(&mut self, shell: WindowId) -> Option<i32> {
        self.wanted_run
            .take_if(|(asked_in, _)| *asked_in == shell)
            .map(|(_, run)| run)
    }

    pub(crate) fn take_recording(&mut self) -> Option<(String, usize)> {
        self.recording.take()
    }

    pub fn last_macro_script(&self) -> Option<String> {
        self.last_macro.as_ref().map(|(path, _)| path.clone())
    }

    pub fn last_run_script(&self) -> Option<String> {
        self.repeat.last_run().map(|run| run.script_path.clone())
    }

    pub fn unload(&mut self, path: &str, cx: &mut Context<Self>) {
        if is_builtin_script(path) || self.running_macro().is_some_and(|(p, _)| p == path) {
            return;
        }
        self.manager.unload(path);
        self.listed.document.remove(path);
        self.refresh(cx);
    }

    pub fn set_autoload_enabled(&mut self, path: &str, enabled: bool, cx: &mut Context<Self>) {
        if self.autoload_enabled(path, cx) == enabled {
            return;
        }
        if !enabled && self.running_macro().is_some_and(|(p, _)| p == path) {
            return;
        }
        let name = script_file_name(path).to_owned();
        let mut disabled = self.disabled_autoload(cx);
        if enabled {
            disabled.retain(|off| !names_match(off, &name));
        } else {
            disabled.push(name);
        }
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(ids::AUTOMATION_DISABLED_AUTOLOAD, disabled, cx);
            });
        }
        if enabled && self.manager.host(path).is_none() {
            self.note_caller(path, CommandCaller::current(cx));
            self.manager.load(path);
        } else if !enabled && self.manager.host(path).is_some() {
            self.manager.unload(path);
        }
        self.refresh(cx);
    }

    pub fn rerun_last(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((path, ordinal)) = self.last_macro.clone() else {
            return false;
        };
        self.run(&path, ordinal, cx)
    }

    /// Starts `ordinal` of `path` on the active document; its edits apply when the helper finishes.
    pub fn run(&mut self, path: &str, ordinal: usize, cx: &mut Context<Self>) -> bool {
        self.start(path, ordinal, RunOrigin::Menu, false, cx)
    }

    /// [`run`](Self::run) for a shortcut, which can't show beforehand that the macro refuses this document.
    pub(crate) fn run_from_shortcut(
        &mut self,
        path: &str,
        ordinal: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        self.start(path, ordinal, RunOrigin::Shortcut, false, cx)
    }

    pub fn can_repeat(&self) -> bool {
        !self.running() && self.repeat.can_repeat()
    }

    pub fn repeat_text(&self) -> String {
        self.repeat.repeat_text()
    }

    pub fn repeat_macro_name(&self) -> Option<String> {
        self.repeat.last_run().map(|run| run.macro_name.clone())
    }

    /// Runs the last macro again, answering its dialogs with the last answers while they are unchanged.
    pub fn repeat_last(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(last) = self.repeat.last_run().cloned() else {
            return false;
        };
        let ordinal = self
            .scripts
            .iter()
            .find(|s| s.path == last.script_path)
            .and_then(|s| {
                let at = s.info.macros.get(last.ordinal);
                if at.is_some_and(|m| m.name == last.macro_name) {
                    Some(last.ordinal)
                } else {
                    s.info.macros.iter().position(|m| m.name == last.macro_name)
                }
            });
        let Some(ordinal) = ordinal else {
            self.repeat.clear_answers();
            self.last_message = tr(cx, "automation-the-last-run-s-macro");
            cx.emit(AutomationRuntimeEvent::Changed);
            return false;
        };
        if !self.start(&last.script_path, ordinal, RunOrigin::Menu, true, cx) {
            return false;
        }
        self.progress.log_output(
            &AutomationRepeatController::repeated_notice_line(),
            RunLineLevel::HostInfo,
        );
        true
    }

    pub fn cancel_run(&mut self, cx: &mut Context<Self>) {
        if !self.running() {
            return;
        }
        self.progress.cancel_run();
        if let Some(dialog) = self.dialog.take() {
            dialog.cancel(cx);
        }
        match &self.task {
            Some(task) => task.host().cancel(),
            None => self.manager.cancel(),
        }
        cx.emit(AutomationRuntimeEvent::Changed);
        cx.notify();
    }

    pub fn dismiss_card(&mut self, cx: &mut Context<Self>) {
        self.progress.dismiss_card();
        cx.notify();
    }

    /// Puts a run of the karaoke templater, which the template editor does itself, in the run log.
    pub(crate) fn begin_templater_run(
        &mut self,
        macro_name: &str,
        session: &Entity<DocumentSessionEntity>,
        cx: &mut Context<Self>,
    ) -> i32 {
        let document = document_title(session, cx);
        let script = script_file_name(BUILTIN_KARAOKE_TEMPLATER);
        cx.notify();
        self.progress
            .runs_mut()
            .begin(macro_name, script, &document)
    }

    pub(crate) fn finish_templater_run(
        &mut self,
        run_id: i32,
        end: &TemplaterRunEnd,
        cx: &mut Context<Self>,
    ) {
        let runs = self.progress.runs_mut();
        let (state, message, lines, level) = match end {
            TemplaterRunEnd::Applied {
                problems,
                summary,
                details,
            } => (
                if *problems { "problems" } else { "applied" },
                summary,
                details,
                RunLineLevel::HostInfo,
            ),
            TemplaterRunEnd::Cancelled(said) => ("cancelled", said, said, RunLineLevel::HostInfo),
            TemplaterRunEnd::Failed(said) => ("failed", said, said, RunLineLevel::HostError),
        };
        runs.note(run_id, lines, level);
        runs.finish(run_id, state, message);
        cx.notify();
    }

    fn start_card_clock(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CARD_TICK).await;
                let keep = this.update(cx, |rt, cx| {
                    let Some((last, _)) = rt.card_tick.as_mut() else {
                        return false;
                    };
                    let now = Instant::now();
                    let delta = now.duration_since(*last);
                    *last = now;
                    let before = rt.progress.card_state();
                    rt.progress
                        .advance_ms(u64::try_from(delta.as_millis()).unwrap_or(u64::MAX));
                    if rt.progress.card_state() != before {
                        cx.notify();
                    }
                    rt.running()
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        });
        self.card_tick = Some((Instant::now(), task));
    }

    /// Reloads scripts changed on disk and checks which macros can run, as the Automation menu opens.
    pub fn menu_opened(&mut self, cx: &mut Context<Self>) {
        let has_document = cx
            .try_global::<SharedSessionHandle>()
            .is_some_and(|h| h.0.read(cx).active_session().is_some());
        if !has_document {
            return;
        }
        self.read_scripts_for_menu(cx);
        self.start_checks(cx);
    }

    fn start_checks(&mut self, cx: &mut Context<Self>) {
        let Some(session) = cx
            .try_global::<SharedSessionHandle>()
            .and_then(|h| h.0.read(cx).active_session())
        else {
            return;
        };
        let (snapshot, serial, revision) = {
            let s = session.read(cx).session();
            (
                macro_snapshot_of(s.document(), s.selection()),
                s.serial(),
                s.revision(),
            )
        };
        let mut changed = false;
        let scripts = self.manager.scripts();
        let before = self.checks.len();
        self.checks
            .retain(|path, _| scripts.iter().any(|s| &s.path == path));
        changed |= before != self.checks.len();
        for script in &scripts {
            let checkable = script
                .info
                .macros
                .iter()
                .any(|m| m.has_validate || m.has_is_active);
            if !checkable || script.state != ScriptState::Ready {
                changed |= self.checks.remove(&script.path).is_some();
                continue;
            }
            let key = CheckKey {
                serial,
                revision,
                generation: script.generation,
                selected: snapshot.selected.clone(),
                active: snapshot.active,
            };
            let c = self.checks.entry(script.path.clone()).or_default();
            if c.key.as_ref() == Some(&key) && (c.pending || c.done) {
                continue;
            }
            let in_flight = c.pending;
            *c = MacroChecks {
                key: Some(key),
                ..MacroChecks::default()
            };
            if in_flight {
                c.pending = true;
                c.rerun = true;
                if let Some(host) = self.manager.host(&script.path) {
                    host.stop_check();
                }
            } else {
                c.pending = self
                    .manager
                    .check(&script.path, &snapshot, MACRO_CHECK_BUDGET);
                if !c.pending
                    && let Some(size) = self
                        .manager
                        .host(&script.path)
                        .and_then(|h| h.refused_size())
                {
                    c.refused_size = Some(size);
                    c.done = true;
                }
            }
            changed = true;
        }
        if changed {
            cx.emit(AutomationRuntimeEvent::Changed);
        }
    }

    fn take_checks(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(c) = self.checks.get_mut(path) else {
            return;
        };
        c.pending = false;
        if c.rerun {
            c.rerun = false;
            self.start_checks(cx);
            return;
        }
        if let Some(checks) = self.manager.host(path).and_then(|h| h.last_checks()) {
            c.done = true;
            for check in checks {
                if let Ok(index) = usize::try_from(check.index) {
                    c.by_ordinal.insert(index, check);
                }
            }
        }
        cx.emit(AutomationRuntimeEvent::Changed);
    }

    pub fn macro_check(&self, path: &str, ordinal: usize, cx: &App) -> MacroCheckView {
        let Some(c) = self.checks.get(path) else {
            return MacroCheckView::default();
        };
        let Some(script) = self.scripts.iter().find(|s| s.path == path) else {
            return MacroCheckView::default();
        };
        let Some(m) = script.info.macros.get(ordinal) else {
            return MacroCheckView::default();
        };
        if !m.has_validate && !m.has_is_active {
            return MacroCheckView::default();
        }
        if c.pending {
            return MacroCheckView {
                note: Some(tr(cx, "automation-checking")),
                ..MacroCheckView::default()
            };
        }
        if let Some(size) = c.refused_size {
            return MacroCheckView {
                reason: Some(tr_args(
                    cx,
                    "automation-can-t-run-on-this-b614b0d4",
                    &[("arg1", megabytes(size)), ("arg2", limit_megabytes())],
                )),
                ..MacroCheckView::default()
            };
        }
        let Some(check) = c.by_ordinal.get(&ordinal) else {
            return MacroCheckView::default();
        };
        let mut out = MacroCheckView {
            active: check.active,
            ..MacroCheckView::default()
        };
        match check.verdict {
            MacroCheckVerdict::Invalid => {
                out.reason = Some(if check.help.is_empty() {
                    tr(cx, "automation-can-t-run-on-this-538ef0eb")
                } else {
                    check.help.clone()
                });
            }
            MacroCheckVerdict::Failed => {
                out.reason = Some(tr(cx, "automation-its-validation-function-stopped-with"));
            }
            MacroCheckVerdict::Valid if !check.help.is_empty() => {
                out.help = Some(check.help.clone());
            }
            _ => {}
        }
        out
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.scripts = self.manager.scripts();
        self.manager.rebuild_registry();
        cx.emit(AutomationRuntimeEvent::Changed);
        cx.notify();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        let mut finished = None;
        let events = self.manager.drain_events();
        let only_said = events.iter().all(|(_, event)| {
            matches!(
                event,
                ScriptHostEvent::Logged { .. }
                    | ScriptHostEvent::Progress(_)
                    | ScriptHostEvent::Task(_)
                    | ScriptHostEvent::Title(_)
            )
        });
        for (path, event) in events {
            if let Some(failure) = ScriptFailure::of(&event) {
                let script = path.clone();
                cx.emit(AutomationRuntimeEvent::ScriptFailed { script, failure });
            }
            match event {
                ScriptHostEvent::Logged { text, level } => {
                    if let Some(run) = self.run.as_mut() {
                        add_to_log(&mut run.log, &text);
                        self.progress
                            .log_output(&text, RunLineLevel::from_raw(level));
                    }
                }
                ScriptHostEvent::Progress(p) => self.progress.set_progress(p),
                ScriptHostEvent::Task(t) => self.progress.set_task(&t),
                ScriptHostEvent::Title(title) => self.progress.set_title(&title),
                ScriptHostEvent::MacroStarted => {
                    if self
                        .run
                        .as_ref()
                        .is_some_and(|run| run.active == run.path && run.path == path)
                    {
                        self.progress.macro_started();
                    }
                }
                ScriptHostEvent::DialogWithdrawn => self.close_dialog(cx),
                ScriptHostEvent::FileRefused(file) => self.file_refused(&path, file),
                ScriptHostEvent::ForceStopOffered => self.force_stop_offered_for(&path),
                ScriptHostEvent::Loaded => self.ended(&path, false, cx),
                ScriptHostEvent::LoadFailed(_) => self.ended(&path, true, cx),
                ScriptHostEvent::ServicesWithdrawn => self.withdraw_services(cx),
                ScriptHostEvent::CheckFinished => self.take_checks(&path, cx),
                ScriptHostEvent::Finished { outcome, message }
                    if self.run.as_ref().is_some_and(|r| r.active == path) =>
                {
                    self.ended(&path, outcome == RunOutcome::Failed, cx);
                    finished = Some((outcome, message));
                }
                _ => {}
            }
        }
        if only_said {
            cx.notify();
            return;
        }
        if let Some((outcome, message)) = finished {
            self.step_finished(outcome, message, cx);
        }
        self.scripts = self.manager.scripts();
        self.drop_builtin_clashes(cx);
        self.continue_run_last(cx);
        self.continue_approved_script(cx);
        self.start_next_package(cx);
        self.refresh(cx);
    }

    fn present_dialog(
        &mut self,
        request: DialogRequest,
        reply: DialogReply,
        cx: &mut Context<Self>,
    ) {
        self.close_dialog(cx);
        if self.task.is_some() {
            return self.present_task_dialog(request, reply, cx);
        }
        let Some(run) = self.run.as_mut() else {
            reply(hikari_lua_protocol::initial_dialog_result(&request));
            return;
        };
        let title = run.macro_name.clone();
        let source = run.path.clone();
        let script = run.active.clone();
        let dialogs = Arc::clone(&run.dialogs);
        let step = dialogs.lock().unwrap_or_else(PoisonError::into_inner).len();
        let cancelled = Arc::clone(&run.cancelled_at_dialog);
        let asked = request.clone();
        let record = move |result: DialogResult| {
            if cancel_answer(&asked, result.pressed) {
                cancelled.store(true, Ordering::SeqCst);
            }
            let answer = RecordedDialogAnswer::from_answer(&script, asked, result);
            let mut dialogs = dialogs.lock().unwrap_or_else(PoisonError::into_inner);
            dialogs.push(answer);
        };
        let key = dialog_memory_key(&run.active, &request);
        let memory = ScriptDialogMemory::from_live(run.project_root.as_deref(), cx);
        let last = memory.as_ref().and_then(|m| m.last_answer(&key));
        let mut shown = DialogShownOptions {
            memory_key: key.clone(),
            ..DialogShownOptions::default()
        };
        if let Some(answers) = &run.answers {
            match answers.answer(step, &key, &request) {
                DialogReplayDecision::AutoReply(result) => {
                    record(result.clone());
                    reply(result);
                    return;
                }
                DialogReplayDecision::ShowDialog {
                    prefill, notice, ..
                } => {
                    shown.values = Some(prefill);
                    shown.notice = notice;
                }
            }
        } else if run.replaying {
            match self
                .repeat
                .replay_step(step, run.replay_changed, last.as_ref(), &request)
            {
                DialogReplayDecision::AutoReply(result) => {
                    remember_answer(&key, &request, &result, cx);
                    record(result.clone());
                    reply(result);
                    return;
                }
                DialogReplayDecision::ShowDialog {
                    prefill,
                    notice,
                    changed,
                } => {
                    run.replay_changed |= changed;
                    shown.values = Some(prefill);
                    shown.notice = notice;
                }
            }
        } else if memory.as_ref().is_some_and(|m| m.fill_last_answers()) {
            shown.values = last.map(|last| safe_prefill(&request, &last));
        }
        let reply: DialogReply = Box::new(move |result| {
            record(result.clone());
            reply(result);
        });
        let mut controller = ScriptDialogController::new();
        let geometry_source = format!("{source}\n{title}");
        controller.set_memory(memory);
        controller.present(title, request.clone(), reply, geometry_source, shown);
        let remember =
            move |result: &DialogResult, cx: &mut App| remember_answer(&key, &request, result, cx);
        self.open_dialog(controller, remember, cx);
    }

    fn open_dialog(
        &mut self,
        controller: ScriptDialogController,
        answered: impl Fn(&DialogResult, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.progress.enter_dialog();
        let i18n = match cx.try_global::<I18nHandle>() {
            Some(handle) => handle.0.clone(),
            None => cx.new(|_| I18nEntity::bundled()),
        };
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let opened = open_script_dialog(controller, i18n, cx);
            this.update(cx, |rt, cx| {
                let Some(handle) = opened else {
                    rt.progress.leave_dialog();
                    cx.notify();
                    return;
                };
                cx.subscribe(&handle.view, move |rt, _, event, cx| {
                    let ScriptDialogViewEvent::Finished(result) = event;
                    answered(result, cx);
                    rt.dialog = None;
                    rt.progress.leave_dialog();
                    cx.notify();
                })
                .detach();
                if rt.running() {
                    rt.dialog = Some(handle);
                } else {
                    handle.withdraw(cx);
                }
            })
            .ok();
        });
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        self.progress.leave_dialog();
        dialog.withdraw(cx);
    }

    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.drop_task();
        let _ = self.manager.shutdown(2_000);
        self.release_document(cx);
    }
}

fn document_title(session: &Entity<DocumentSessionEntity>, cx: &App) -> String {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
        return String::new();
    };
    let ws = workspace.0.read(cx);
    ws.document_of(session)
        .and_then(|id| ws.destination(id))
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn active_session(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    cx.try_global::<SharedSessionHandle>()?
        .0
        .read(cx)
        .active_session()
}

fn active_project_root(cx: &App) -> Option<PathBuf> {
    let document = cx
        .try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_document()?;
    document_project(document, cx).map(|project| project.root)
}

fn remember_answer(key: &str, request: &DialogRequest, result: &DialogResult, cx: &mut App) {
    let last = last_dialog_answer(request, result);
    if cancel_answer(request, result.pressed) || last.answered.is_empty() {
        return;
    }
    if let Some(mut memory) = ScriptDialogMemory::from_live(None, cx) {
        memory.update_live(cx, |memory| memory.remember(key, &last));
    }
}

fn megabytes(bytes: usize) -> String {
    format!("{:.1}", bytes as f64 / f64::from(1u32 << 20))
}

fn limit_megabytes() -> String {
    (MAX_PAYLOAD >> 20).to_string()
}

fn tr_args(cx: &App, id: &str, args: &[(&str, String)]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned();
    };
    let mut fluent = hikari_i18n::FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    i18n.0.read(cx).runtime().format(id, &fluent)
}

fn names_match(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn tr(cx: &App, id: &str) -> String {
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).get(id).into_owned())
        .unwrap_or_else(|| hikari_i18n::I18n::bundled().get(id).into_owned())
}

fn follow_language(i18n: &Entity<I18nEntity>, cx: &App) {
    let i18n = i18n.read(cx).runtime();
    sync_active_i18n(i18n.language(), i18n.pseudo());
}

fn read_trace_level(manager: &mut AutomationManager, cx: &App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        let level = settings
            .0
            .read(cx)
            .integer(ids::AUTOMATION_TRACE_LEVEL, WindowId(0));
        manager.set_trace_level(i32::try_from(level).unwrap_or(i32::MAX));
    }
}
