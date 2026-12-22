use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task, WeakEntity};
use hikari_automation::{
    AutomationManager, BUILTIN_KARAOKE_TEMPLATER, DialogReply, RunLineLevel, RunOutcome,
    ScriptHostEvent, ServiceHandler, apply_macro_result, automation_folders,
    choose_autoload_scripts, is_builtin_script, macro_snapshot_of, script_file_name,
    snapshot_for_macro,
};
use hikari_document::SessionSerial;
use hikari_helper_framing::MAX_PAYLOAD;
use hikari_lua_protocol::{
    DialogRequest, DialogResult, MacroCheck, MacroCheckVerdict, MacroSnapshot, ScriptState,
    ScriptStatus,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandCaller, DocumentSessionEntity, I18nEntity, I18nHandle, SettingsHandle,
    SharedSessionHandle, WorkspaceHandle, document_project,
};

use crate::dialog_memory::{
    ScriptDialogMemory, cancel_answer, dialog_memory_key, last_dialog_answer, safe_prefill,
};
use crate::progress::{AutomationProgressController, MacroFinishKind, ProgressCardState};
use crate::repeat::{AutomationRepeatController, DialogReplayDecision, RecordedDialogAnswer};
use crate::script_dialog::{
    DialogShownOptions, ScriptDialogController, ScriptDialogHandle, ScriptDialogViewEvent,
    open_script_dialog,
};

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
}

impl AutomationRuntimeConfig {
    /// `include_dir` is `<shipped>/automation/Include`, so the shipped root is two levels up.
    pub fn from_include_dir(
        helper_path: PathBuf,
        include_dir: &Path,
        user_dir: Option<PathBuf>,
    ) -> Self {
        let shipped_dir = include_dir
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Self {
            helper_path,
            shipped_dir,
            user_dir,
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

    pub fn include_dirs(&self) -> String {
        self.folders().include.join("\n")
    }

    pub fn autoload_scripts(&self) -> Vec<String> {
        let listings: Vec<(String, Vec<String>)> = self
            .folders()
            .autoload
            .into_iter()
            .map(|folder| {
                let mut names: Vec<String> = std::fs::read_dir(&folder)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect();
                names.sort();
                (folder, names)
            })
            .collect();
        choose_autoload_scripts(&listings, cfg!(windows))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutomationRuntimeEvent {
    Changed,
    RunFinished { ok: bool, message: String },
    Notice { error: bool, message: String },
}

struct ActiveRun {
    session: WeakEntity<DocumentSessionEntity>,
    snapshot: MacroSnapshot,
    path: String,
    ordinal: usize,
    macro_name: String,
    project_root: Option<PathBuf>,
    dialogs: Arc<Mutex<Vec<RecordedDialogAnswer>>>,
    replaying: bool,
    replay_changed: bool,
    cancelled_at_dialog: Arc<AtomicBool>,
}

enum Wake {
    Events,
    Dialog(DialogRequest, DialogReply),
}

/// Owns the loaded Lua scripts, runs macros against the active document and shows their dialogs.
pub struct AutomationRuntime {
    config: AutomationRuntimeConfig,
    manager: AutomationManager,
    scripts: Vec<ScriptStatus>,
    document_scripts: Vec<String>,
    run: Option<ActiveRun>,
    last_macro: Option<(String, usize)>,
    repeat: AutomationRepeatController,
    last_loaded: Option<String>,
    last_message: String,
    progress: AutomationProgressController,
    dialog: Option<ScriptDialogHandle>,
    card_tick: Option<(Instant, Task<()>)>,
    checks: BTreeMap<String, MacroChecks>,
    _pump: Task<()>,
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
        let observer_tx = tx.clone();
        manager.set_observer(Arc::new(move || {
            let _ = observer_tx.unbounded_send(Wake::Events);
        }));
        let dialog_tx = tx;
        manager.set_dialog_handler(Some(Arc::new(move |request, reply| {
            let _ = dialog_tx.unbounded_send(Wake::Dialog(request, reply));
        })));
        manager.set_service_handler(services);
        if let Some(user) = &config.user_dir {
            manager.set_compile_cache(user.join("cache").join("lua").to_string_lossy());
        }
        let pump = cx.spawn(async move |this, cx| {
            while let Some(wake) = rx.next().await {
                let alive = this.update(cx, |rt, cx| match wake {
                    Wake::Events => rt.pump(cx),
                    Wake::Dialog(request, reply) => rt.present_dialog(request, reply, cx),
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            config,
            manager,
            scripts: Vec::new(),
            document_scripts: Vec::new(),
            run: None,
            last_macro: None,
            repeat: AutomationRepeatController::new(),
            last_loaded: None,
            last_message: String::new(),
            progress: AutomationProgressController::new(),
            dialog: None,
            card_tick: None,
            checks: BTreeMap::new(),
            _pump: pump,
        }
    }

    pub fn scripts(&self) -> &[ScriptStatus] {
        &self.scripts
    }

    pub fn is_document_script(&self, path: &str) -> bool {
        self.document_scripts.iter().any(|p| p == path)
    }

    pub fn progress(&self) -> &AutomationProgressController {
        &self.progress
    }

    pub fn progress_mut(&mut self) -> &mut AutomationProgressController {
        &mut self.progress
    }

    pub fn running(&self) -> bool {
        self.run.is_some()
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

    pub fn autoload_paths(&self) -> Vec<String> {
        self.config.autoload_scripts()
    }

    pub fn autoload(&mut self, cx: &mut Context<Self>) {
        self.manager.load(BUILTIN_KARAOKE_TEMPLATER);
        for script in self.config.autoload_scripts() {
            if self.autoload_enabled(&script, cx) {
                self.manager.load(&script);
            }
        }
        self.refresh(cx);
    }

    /// Loads the autoload folders again. For an API caller new and changed scripts stay out, since
    /// the user hasn't let them run.
    pub fn reload_autoload(&mut self, caller: CommandCaller, cx: &mut Context<Self>) {
        if self.running() {
            return;
        }
        let mut left_out = Vec::new();
        if !self.manager.reload(BUILTIN_KARAOKE_TEMPLATER)
            && self.manager.host(BUILTIN_KARAOKE_TEMPLATER).is_none()
        {
            self.manager.load(BUILTIN_KARAOKE_TEMPLATER);
        }
        for script in self.config.autoload_scripts() {
            if !self.autoload_enabled(&script, cx) {
                continue;
            }
            if caller == CommandCaller::Api && !self.may_run_for_api(&script) {
                left_out.push(script_file_name(&script).to_owned());
            } else if self.manager.host(&script).is_some() {
                self.manager.reload(&script);
            } else {
                self.manager.load(&script);
            }
        }
        if !left_out.is_empty() {
            cx.emit(AutomationRuntimeEvent::Notice {
                error: false,
                message: tr_args(
                    cx,
                    "automation-new-or-changed-scripts-not-loaded",
                    &[("arg1", left_out.join(", "))],
                ),
            });
        }
        self.refresh(cx);
    }

    /// Whether a plugin or AI agent may run `path`: it is loaded, and its file hasn't changed since.
    pub fn may_run_for_api(&self, path: &str) -> bool {
        self.manager.unchanged_since_load(path)
    }

    pub fn last_macro_script(&self) -> Option<String> {
        self.last_macro.as_ref().map(|(path, _)| path.clone())
    }

    pub fn last_run_script(&self) -> Option<String> {
        self.repeat.last_run().map(|run| run.script_path.clone())
    }

    pub fn last_loaded_script(&self) -> Option<String> {
        self.last_loaded.clone()
    }

    /// Loads a script picked by the user; it belongs to the open document rather than autoload.
    pub fn load_script(&mut self, path: &Path, cx: &mut Context<Self>) {
        let path = path.to_string_lossy().into_owned();
        if self.manager.host(&path).is_some() {
            self.manager.reload(&path);
        } else {
            self.manager.load(&path);
        }
        if !self.config.autoload_scripts().contains(&path) && !self.is_document_script(&path) {
            self.document_scripts.push(path.clone());
        }
        self.last_loaded = Some(path.clone());
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(ids::AUTOMATION_LAST_SCRIPT, path.clone(), cx);
            });
        }
        self.refresh(cx);
    }

    pub fn reload(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let ok = self.manager.reload(path);
        self.refresh(cx);
        ok
    }

    pub fn unload(&mut self, path: &str, cx: &mut Context<Self>) {
        if is_builtin_script(path) || self.running_macro().is_some_and(|(p, _)| p == path) {
            return;
        }
        self.manager.unload(path);
        self.document_scripts.retain(|p| p != path);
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
            self.manager.load(path);
        } else if !enabled && self.manager.host(path).is_some() {
            self.manager.unload(path);
        }
        self.refresh(cx);
    }

    pub fn run_last_loaded(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.last_loaded.clone() else {
            cx.emit(AutomationRuntimeEvent::Notice {
                error: false,
                message: tr(cx, "automation-this-subtitle-file-does-not"),
            });
            return false;
        };
        let ready = self
            .scripts
            .iter()
            .find(|s| s.path == path)
            .is_some_and(|s| s.state == ScriptState::Ready && !s.info.macros.is_empty());
        ready && self.run(&path, 0, cx)
    }

    pub fn rerun_last(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((path, ordinal)) = self.last_macro.clone() else {
            return false;
        };
        self.run(&path, ordinal, cx)
    }

    /// Starts `ordinal` of `path` on the active document; its edits apply when the helper finishes.
    pub fn run(&mut self, path: &str, ordinal: usize, cx: &mut Context<Self>) -> bool {
        self.start(path, ordinal, false, cx)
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
        if !self.start(&last.script_path, ordinal, true, cx) {
            return false;
        }
        self.progress.log_output(
            &AutomationRepeatController::repeated_notice_line(),
            RunLineLevel::HostInfo,
        );
        true
    }

    fn start(
        &mut self,
        path: &str,
        ordinal: usize,
        replaying: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.running() || self.manager.busy() {
            return false;
        }
        let Some(macro_name) = self.macro_name(path, ordinal) else {
            return false;
        };
        let Some(session) = cx
            .try_global::<SharedSessionHandle>()
            .and_then(|h| h.0.read(cx).active_session())
        else {
            self.last_message = tr(cx, "automation-open-a-document-to-run");
            cx.emit(AutomationRuntimeEvent::Changed);
            return false;
        };
        let snapshot = session.update(cx, |entity, cx| {
            entity.update_session(cx, snapshot_for_macro)
        });
        let Ok(snapshot) = snapshot else {
            self.last_message = tr(cx, "automation-the-line-being-edited-can");
            cx.emit(AutomationRuntimeEvent::Changed);
            return false;
        };
        let Ok(ordinal_i32) = i32::try_from(ordinal) else {
            return false;
        };
        if !self.manager.run(path, ordinal_i32, &snapshot, true) {
            if let Some(size) = self.manager.host(path).and_then(|h| h.refused_size()) {
                self.last_message = tr_args(
                    cx,
                    "automation-can-t-run-on-this-44f0c9a8",
                    &[
                        ("arg1", macro_name),
                        ("arg2", megabytes(size)),
                        ("arg3", limit_megabytes()),
                    ],
                );
                cx.emit(AutomationRuntimeEvent::Notice {
                    error: true,
                    message: self.last_message.clone(),
                });
            }
            return false;
        }
        let document = self.document_title(cx);
        self.progress
            .begin_run(&macro_name, script_file_name(path), &document);
        self.last_message.clear();
        self.last_macro = Some((path.to_owned(), ordinal));
        self.run = Some(ActiveRun {
            session: session.downgrade(),
            snapshot,
            path: path.to_owned(),
            ordinal,
            macro_name,
            project_root: active_project_root(cx),
            dialogs: Arc::new(Mutex::new(Vec::new())),
            replaying,
            replay_changed: false,
            cancelled_at_dialog: Arc::new(AtomicBool::new(false)),
        });
        self.start_card_clock(cx);
        self.refresh(cx);
        true
    }

    pub fn cancel_run(&mut self, cx: &mut Context<Self>) {
        if self.run.is_none() {
            return;
        }
        self.progress.cancel_run();
        if let Some(dialog) = self.dialog.take() {
            dialog.cancel(cx);
        }
        self.manager.cancel();
        cx.emit(AutomationRuntimeEvent::Changed);
        cx.notify();
    }

    pub fn dismiss_card(&mut self, cx: &mut Context<Self>) {
        self.progress.dismiss_card();
        cx.notify();
    }

    fn document_title(&self, cx: &App) -> String {
        let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
            return String::new();
        };
        let ws = workspace.0.read(cx);
        ws.active_document()
            .and_then(|id| ws.destination(id))
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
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
                    rt.run.is_some()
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
        if !self.running() {
            let changed: Vec<String> = self
                .scripts
                .iter()
                .map(|s| s.path.clone())
                .filter(|p| self.manager.modified_since_load(p))
                .collect();
            for path in changed {
                self.manager.reload(&path);
            }
            self.scripts = self.manager.scripts();
        }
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
        for (path, event) in self.manager.drain_events() {
            match event {
                ScriptHostEvent::Logged { text, level } => {
                    if self.run.is_some() {
                        self.progress
                            .log_output(&text, RunLineLevel::from_raw(level));
                    }
                }
                ScriptHostEvent::Progress(p) => self.progress.set_progress(p),
                ScriptHostEvent::Task(t) => self.progress.set_task(&t),
                ScriptHostEvent::DialogWithdrawn => self.close_dialog(cx),
                ScriptHostEvent::CheckFinished => self.take_checks(&path, cx),
                ScriptHostEvent::Finished { outcome, message }
                    if self.run.as_ref().is_some_and(|r| r.path == path) =>
                {
                    finished = Some((outcome, message));
                }
                _ => {}
            }
        }
        if let Some((outcome, message)) = finished {
            self.finish(outcome, message, cx);
        }
        self.refresh(cx);
    }

    fn finish(&mut self, outcome: RunOutcome, message: String, cx: &mut Context<Self>) {
        let Some(run) = self.run.take() else {
            return;
        };
        self.card_tick = None;
        self.close_dialog(cx);
        let session = run.session.upgrade();
        let (kind, text) = match outcome {
            RunOutcome::Ok => {
                let result = self.manager.host(&run.path).and_then(|h| h.last_result());
                match (session, result) {
                    (Some(session), Some(result)) => {
                        let applied = session.update(cx, |entity, cx| {
                            entity.update_session(cx, |s| {
                                apply_macro_result(s, &run.snapshot, &result, &run.macro_name, "")
                            })
                        });
                        match applied {
                            Ok(()) => (MacroFinishKind::Applied, String::new()),
                            Err(_) => (
                                MacroFinishKind::Failed,
                                tr(cx, "automation-the-macro-s-changes-could"),
                            ),
                        }
                    }
                    (None, _) => (MacroFinishKind::DocumentClosed, String::new()),
                    (Some(_), None) => (
                        MacroFinishKind::Failed,
                        tr(cx, "automation-the-macro-s-changes-could"),
                    ),
                }
            }
            RunOutcome::Failed => (MacroFinishKind::Failed, message),
            RunOutcome::Cancelled => (MacroFinishKind::Cancelled, String::new()),
            RunOutcome::NotValid => (MacroFinishKind::ValidationRefused, String::new()),
            RunOutcome::HelperLost => (
                MacroFinishKind::Failed,
                tr(cx, "automation-the-script-s-helper-ended"),
            ),
            RunOutcome::ForceStopped => (
                MacroFinishKind::Failed,
                tr(cx, "automation-the-macro-was-force-stopped"),
            ),
        };
        let ok = kind == MacroFinishKind::Applied;
        if matches!(outcome, RunOutcome::Ok | RunOutcome::Failed)
            && !run.cancelled_at_dialog.load(Ordering::SeqCst)
        {
            let dialogs =
                std::mem::take(&mut *run.dialogs.lock().unwrap_or_else(PoisonError::into_inner));
            let alias = format!("{}:{}", script_file_name(&run.path), run.ordinal);
            self.repeat.record_completed_run(
                run.path.clone(),
                run.ordinal,
                run.macro_name.clone(),
                alias,
                dialogs,
                false,
            );
        }
        self.progress.finish_run(kind, &text);
        self.last_message = text.clone();
        cx.emit(AutomationRuntimeEvent::RunFinished { ok, message: text });
        if ok && self.progress.card_state() == ProgressCardState::Applied {
            self.schedule_card_dismiss(cx);
        }
    }

    fn schedule_card_dismiss(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |rt, cx| rt.dismiss_card(cx));
        })
        .detach();
    }

    fn present_dialog(
        &mut self,
        request: DialogRequest,
        reply: DialogReply,
        cx: &mut Context<Self>,
    ) {
        self.close_dialog(cx);
        let Some(run) = self.run.as_mut() else {
            reply(hikari_lua_protocol::initial_dialog_result(&request));
            return;
        };
        let title = run.macro_name.clone();
        let source = run.path.clone();
        let step = run
            .dialogs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        let key = dialog_memory_key(&source, &request);
        let memory = ScriptDialogMemory::from_live(run.project_root.as_deref(), cx);
        let last = memory.as_ref().and_then(|m| m.last_answer(&key));
        let mut shown = DialogShownOptions {
            memory_key: key.clone(),
            ..DialogShownOptions::default()
        };
        if run.replaying {
            match self
                .repeat
                .replay_step(step, run.replay_changed, last.as_ref(), &request)
            {
                DialogReplayDecision::AutoReply(result) => {
                    remember_answer(&key, &request, &result, cx);
                    run.dialogs
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(RecordedDialogAnswer::from_answer(
                            &source,
                            request,
                            result.clone(),
                        ));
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
        let dialogs = Arc::clone(&run.dialogs);
        let cancelled = Arc::clone(&run.cancelled_at_dialog);
        let recorded_request = request.clone();
        let recorded_source = source.clone();
        let reply: DialogReply = Box::new(move |result| {
            if cancel_answer(&recorded_request, result.pressed) {
                cancelled.store(true, Ordering::SeqCst);
            }
            dialogs.lock().unwrap_or_else(PoisonError::into_inner).push(
                RecordedDialogAnswer::from_answer(
                    &recorded_source,
                    recorded_request,
                    result.clone(),
                ),
            );
            reply(result);
        });
        let mut controller = ScriptDialogController::new();
        let geometry_source = format!("{source}\n{title}");
        controller.set_memory(memory);
        controller.present(title, request.clone(), reply, geometry_source, shown);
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
                    remember_answer(&key, &request, result, cx);
                    rt.dialog = None;
                    rt.progress.leave_dialog();
                    cx.notify();
                })
                .detach();
                if rt.run.is_some() {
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

    pub fn shutdown(&mut self) {
        let _ = self.manager.shutdown(2_000);
    }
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

/// Opens `path` in the editor named by `automation.scriptEditor`, or the system's default app.
pub fn edit_script(path: &str, cx: &mut App) {
    let editor = cx
        .try_global::<SettingsHandle>()
        .map(|s| {
            s.0.read(cx)
                .text(ids::AUTOMATION_SCRIPT_EDITOR, WindowId(0))
        })
        .unwrap_or_default();
    if editor.trim().is_empty() {
        cx.open_with_system(Path::new(path));
    } else {
        let _ = std::process::Command::new(editor.trim()).arg(path).spawn();
    }
}
