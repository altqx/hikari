use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, AppContext as _, Entity, EventEmitter, Global, Subscription, Task};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::ServiceReply;
use hikari_plugin_runtime::process::{
    Ask, HostLaunchConfig, HostLauncher, HostMessage, HostMessageSink, Notice, PendingCall,
    PluginProcess, ProcessState, RunRefusal, StopReason, Via, Work,
};
use hikari_plugin_runtime::programs::ProgramEvent;
use hikari_settings::WindowId;
use hikari_shell::{I18nHandle, LogSeverity, ToastLevel, active_settings_window, log_line};
use serde_json::{Map, Value};

use crate::dialogs::close_dialogs_of;
use crate::events::PluginEvents;
use crate::files::forget_files;
use crate::jobs::{job_began, job_ended, job_progressed, work_changed};
use crate::market::tell_plugin_idle;
use crate::panels::announce_shown_panels;
use crate::quick_input::forget_popups;
use crate::runtime::PluginRuntimeGlobal;
use crate::status_items::{hide_status_items, show_status_items};
use crate::wiring::{PluginApiFallback, notice, plugin_name, report_sandbox_refusal, serve, tr};

const LOCK_WAIT: Duration = Duration::from_secs(5);

pub type CommandDone = Box<dyn FnOnce(Result<Value, String>, &mut App)>;

type OnceStarted = Box<dyn FnOnce(&mut App)>;

/// A plugin's service call that waits for its answer. Every call must be answered once.
#[derive(Clone, Debug)]
pub struct PluginCall {
    plugin: String,
    call: PendingCall,
}

impl PluginCall {
    pub fn plugin(&self) -> &str {
        &self.plugin
    }
}

/// Which plugins are installed, on or running changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginsChanged;

/// A plugin rendered one of its panels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelDrawn {
    pub dock: String,
}

pub struct PluginsWatch;

impl EventEmitter<PluginsChanged> for PluginsWatch {}
impl EventEmitter<PanelDrawn> for PluginsWatch {}

struct LockWaiter {
    call: PluginCall,
    until: Instant,
}

/// Lets one plugin at a time apply a group of edits.
#[derive(Default)]
struct EditTurn {
    holder: Option<String>,
    waiters: VecDeque<LockWaiter>,
}

struct QueuedCommand {
    /// The main window it was started in.
    window: WindowId,
    done: Option<CommandDone>,
}

struct PluginProcesses {
    launcher: Arc<dyn HostLauncher>,
    sink: HostMessageSink,
    watch: Entity<PluginsWatch>,
    processes: BTreeMap<String, PluginProcess>,
    commands: HashMap<(String, u64), QueuedCommand>,
    turn: EditTurn,
    pumping: bool,
    wake: Option<Task<()>>,
    waiting_for_start: Vec<OnceStarted>,
}

impl Global for PluginProcesses {}

/// Runs the plugin host processes and brings their messages to the UI thread.
pub fn install_plugin_processes(launcher: Arc<dyn HostLauncher>, cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded::<HostMessage>();
    let watch = cx.new(|_| PluginsWatch);
    cx.set_global(PluginProcesses {
        launcher,
        sink: Arc::new(move |message| {
            let _ = tx.unbounded_send(message);
        }),
        watch,
        processes: BTreeMap::new(),
        commands: HashMap::new(),
        turn: EditTurn::default(),
        pumping: false,
        wake: None,
        waiting_for_start: Vec::new(),
    });
    cx.spawn(async move |cx| {
        while let Some(message) = rx.next().await {
            cx.update(|cx| {
                let plugin = message.plugin.clone();
                with_process(&plugin, cx, |process, now| process.handle(message, now));
            });
        }
    })
    .detach();
}

/// Calls `f` whenever the set of plugins, or which of them run, changes.
pub fn on_plugins_changed(
    cx: &mut App,
    mut f: impl FnMut(&mut App) + 'static,
) -> Option<Subscription> {
    let watch = plugins_watch(cx)?;
    Some(cx.subscribe(&watch, move |_, _: &PluginsChanged, cx| f(cx)))
}

pub(crate) fn plugins_watch(cx: &App) -> Option<Entity<PluginsWatch>> {
    cx.try_global::<PluginProcesses>().map(|p| p.watch.clone())
}

pub(crate) fn tell_plugins_changed(cx: &mut App) {
    if let Some(watch) = plugins_watch(cx) {
        watch.update(cx, |_, cx| cx.emit(PluginsChanged));
    }
}

pub(crate) fn tell_panel_drawn(dock: String, cx: &mut App) {
    if let Some(watch) = plugins_watch(cx) {
        watch.update(cx, |_, cx| cx.emit(PanelDrawn { dock }));
    }
}

/// Ends the processes of plugins that are gone, off or replaced, and prepares those of new ones.
pub(crate) fn sync_processes(wanted: &BTreeMap<String, HostLaunchConfig>, cx: &mut App) {
    let Some(processes) = cx.try_global::<PluginProcesses>() else {
        return;
    };
    let gone: Vec<String> = processes
        .processes
        .iter()
        .filter(|(id, process)| wanted.get(*id) != Some(process.config()))
        .map(|(id, _)| id.clone())
        .collect();
    for plugin in gone {
        end_process(&plugin, cx);
    }
    let processes = cx.global_mut::<PluginProcesses>();
    for (id, config) in wanted {
        if !processes.processes.contains_key(id) {
            let process = PluginProcess::new(
                config.clone(),
                Arc::clone(&processes.launcher),
                Arc::clone(&processes.sink),
            );
            processes.processes.insert(id.clone(), process);
        }
    }
}

fn end_process(plugin: &str, cx: &mut App) {
    let processes = cx.global_mut::<PluginProcesses>();
    if let Some(mut process) = processes.processes.remove(plugin) {
        process.end();
    }
    let waiting: Vec<(String, u64)> = processes
        .commands
        .keys()
        .filter(|(owner, _)| owner == plugin)
        .cloned()
        .collect();
    let dropped: Vec<CommandDone> = waiting
        .iter()
        .filter_map(|key| processes.commands.remove(key)?.done)
        .collect();
    forget_running(plugin, cx);
    for done in dropped {
        done(Err("The plugin was stopped.".to_owned()), cx);
    }
}

pub fn end_all_processes(cx: &mut App) {
    sync_processes(&BTreeMap::new(), cx);
}

fn forget_running(plugin: &str, cx: &mut App) {
    if let Some(events) = cx.try_global::<PluginEvents>() {
        events.forget(plugin);
    }
    release_edit_turn(plugin, cx);
    if let Some(api) = PluginApiFallback::of(cx) {
        api.stopped(plugin, cx);
    }
    forget_popups(plugin, cx);
    close_dialogs_of(plugin, cx);
    forget_files(plugin, cx);
    hide_status_items(plugin, cx);
    job_ended(plugin, cx);
    work_changed(cx);
    if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
        rt.with_state_mut(|st, _| st.forget_running(plugin));
    }
    cx.refresh_windows();
}

fn with_process<R>(
    plugin: &str,
    cx: &mut App,
    f: impl FnOnce(&mut PluginProcess, Instant) -> R,
) -> Option<R> {
    if !cx.has_global::<PluginProcesses>() {
        return None;
    }
    let process = cx
        .global_mut::<PluginProcesses>()
        .processes
        .get_mut(plugin)?;
    let out = f(process, Instant::now());
    pump(cx);
    Some(out)
}

fn read_process<R>(plugin: &str, cx: &App, f: impl FnOnce(&PluginProcess) -> R) -> Option<R> {
    let processes = cx.try_global::<PluginProcesses>()?;
    processes.processes.get(plugin).map(f)
}

fn may_start(cx: &App) -> bool {
    cx.try_global::<PluginRuntimeGlobal>()
        .is_some_and(PluginRuntimeGlobal::is_first_frame_ready)
}

/// Lets plugins start from now on, once the first frame is drawn, and runs what waited for that.
pub fn let_plugins_start(cx: &mut App) {
    if let Some(runtime) = cx.try_global::<PluginRuntimeGlobal>() {
        runtime.mark_first_frame_ready();
    }
    if cx.has_global::<PluginProcesses>() {
        for then in std::mem::take(&mut cx.global_mut::<PluginProcesses>().waiting_for_start) {
            then(cx);
        }
    }
}

/// Runs `then` as soon as plugins may start, or at once where there are none.
pub fn once_plugins_may_start(then: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    if may_start(cx) || !cx.has_global::<PluginProcesses>() {
        then(cx);
    } else {
        let processes = cx.global_mut::<PluginProcesses>();
        processes.waiting_for_start.push(Box::new(then));
    }
}

/// Starts a plugin that doesn't run, also after a failed load. Does nothing before the first frame.
pub fn start_plugin(plugin: &str, cx: &mut App) {
    if !may_start(cx) {
        return;
    }
    let locale = cx
        .try_global::<I18nHandle>()
        .map(|i18n| i18n.0.read(cx).locale().to_owned())
        .unwrap_or_default();
    with_process(plugin, cx, |process, now| {
        process.set_locale(&locale);
        process.start(now);
    });
}

/// Sets the settings `plugin` gets when it next starts.
pub fn set_start_settings(plugin: &str, settings: &Map<String, Value>, cx: &mut App) {
    let settings = serde_json::to_string(settings).unwrap_or_default();
    with_process(plugin, cx, |process, _| process.set_settings(settings));
}

pub(crate) struct PluginWork {
    pub work: Work,
    pub in_background: bool,
    pub in_job: bool,
    pub still_working: bool,
}

/// What each plugin that isn't idle does now.
pub(crate) fn plugins_at_work(cx: &App) -> Vec<(String, PluginWork)> {
    let Some(processes) = cx.try_global::<PluginProcesses>() else {
        return Vec::new();
    };
    let at_work = |process: &PluginProcess| {
        Some(PluginWork {
            work: process.work()?,
            in_background: process.config().background,
            in_job: process.in_job(),
            still_working: process.still_working(),
        })
    };
    let all = processes.processes.iter();
    all.filter_map(|(id, process)| Some((id.clone(), at_work(process)?)))
        .collect()
}

pub fn plugin_process_state(plugin: &str, cx: &App) -> Option<ProcessState> {
    read_process(plugin, cx, PluginProcess::state)
}

pub(crate) fn plugin_load_error(plugin: &str, cx: &App) -> String {
    read_process(plugin, cx, |process| process.load_error().to_owned()).unwrap_or_default()
}

/// Whether the plugin works on something, or has work waiting.
pub(crate) fn plugin_is_busy(plugin: &str, cx: &App) -> bool {
    read_process(plugin, cx, PluginProcess::is_busy).unwrap_or(false)
}

/// Whether the plugin is answering something the user just did, and so may open a popup.
pub fn plugin_answers_user(plugin: &str, cx: &App) -> bool {
    read_process(plugin, cx, PluginProcess::answers_user).unwrap_or(false)
}

/// Queues a plugin command. `done` gets its result, or why it didn't end.
pub fn queue_plugin_command(
    plugin: &str,
    command: &str,
    args: Value,
    via: Via,
    done: Option<CommandDone>,
    cx: &mut App,
) -> Result<(), RunRefusal> {
    queue_work(plugin, done, cx, |process, now| {
        process.run(command, args, via, now)
    })
}

/// Queues a command as an AI tool that only reads, see [`PluginProcess::run_read_tool`].
pub(crate) fn queue_read_tool(
    plugin: &str,
    command: &str,
    args: Value,
    done: CommandDone,
    cx: &mut App,
) -> Result<(), RunRefusal> {
    queue_work(plugin, Some(done), cx, |process, now| {
        process.run_read_tool(command, args, now)
    })
}

fn queue_work(
    plugin: &str,
    done: Option<CommandDone>,
    cx: &mut App,
    queue: impl FnOnce(&mut PluginProcess, Instant) -> Result<u64, RunRefusal>,
) -> Result<(), RunRefusal> {
    if !may_start(cx) || !cx.has_global::<PluginProcesses>() {
        return Err(RunRefusal::NotRunning);
    }
    let window = active_settings_window(cx);
    let processes = cx.global_mut::<PluginProcesses>();
    let process = processes
        .processes
        .get_mut(plugin)
        .ok_or(RunRefusal::NotRunning)?;
    let ticket = queue(process, Instant::now())?;
    let queued = QueuedCommand { window, done };
    processes
        .commands
        .insert((plugin.to_owned(), ticket), queued);
    pump(cx);
    Ok(())
}

/// The main window a plugin works in: the one its running command or request was started in, else the one used last.
pub(crate) fn window_of_work(plugin: &str, cx: &App) -> WindowId {
    let started_in = cx.try_global::<PluginProcesses>().and_then(|processes| {
        let ticket = processes.processes.get(plugin)?.running_ticket()?;
        let command = processes.commands.get(&(plugin.to_owned(), ticket))?;
        Some(command.window)
    });
    started_in.unwrap_or_else(|| active_settings_window(cx))
}

/// Asks a plugin for suggestions or for a file. `done` gets the answer, or why there is none.
pub(crate) fn ask_plugin(
    plugin: &str,
    ask: Ask,
    done: CommandDone,
    cx: &mut App,
) -> Result<(), RunRefusal> {
    queue_work(plugin, Some(done), cx, |process, now| process.ask(ask, now))
}

pub(crate) fn takes_commands(plugin: &str, cx: &App) -> bool {
    may_start(cx) && read_process(plugin, cx, |p| p.takes_commands().is_ok()).unwrap_or(false)
}

/// Queues an event for a running plugin. One that waits with the same `coalesce` key takes the newer data.
pub fn deliver_to_plugin(
    plugin: &str,
    event: &str,
    data: Value,
    coalesce: Option<String>,
    cx: &mut App,
) -> bool {
    with_process(plugin, cx, |process, now| {
        process.deliver(event, data, coalesce, now)
    })
    .unwrap_or(false)
}

/// Queues an event of a program the plugin started, see [`PluginProcess::deliver_program_event`].
pub(crate) fn deliver_program_event(event: ProgramEvent, cx: &mut App) {
    let plugin = event.plugin_id().to_owned();
    with_process(&plugin, cx, |process, now| {
        process.deliver_program_event(event, now);
    });
}

pub fn answer_plugin(call: &PluginCall, reply: &ServiceReply, cx: &mut App) {
    with_process(&call.plugin, cx, |process, now| {
        process.answer(call.call, reply, now);
    });
}

/// Whether the plugin that made `call` still runs and can take its answer.
pub(crate) fn is_waiting(call: &PluginCall, cx: &App) -> bool {
    read_process(&call.plugin, cx, |process| process.is_waiting(call.call)).unwrap_or(false)
}

pub fn force_stop_plugin(plugin: &str, cx: &mut App) {
    with_process(plugin, cx, |process, _| process.force_stop());
}

pub fn cancel_plugin_job(plugin: &str, cx: &mut App) {
    with_process(plugin, cx, |process, _| process.cancel_job());
}

fn pump(cx: &mut App) {
    if std::mem::replace(&mut cx.global_mut::<PluginProcesses>().pumping, true) {
        return;
    }
    loop {
        let next = cx
            .global_mut::<PluginProcesses>()
            .processes
            .iter_mut()
            .find_map(|(id, process)| Some((id.clone(), process.take_notice()?)));
        let Some((plugin, notice)) = next else {
            break;
        };
        on_notice(&plugin, notice, cx);
    }
    cx.global_mut::<PluginProcesses>().pumping = false;
    arm_wake(cx);
}

fn arm_wake(cx: &mut App) {
    let processes = cx.global::<PluginProcesses>();
    let next = processes
        .processes
        .values()
        .filter_map(PluginProcess::next_deadline)
        .chain(processes.turn.waiters.iter().map(|w| w.until))
        .min();
    let task = next.map(|due| {
        let wait = due.saturating_duration_since(Instant::now());
        cx.spawn(async move |cx| {
            cx.background_executor().timer(wait).await;
            cx.update(on_time);
        })
    });
    cx.global_mut::<PluginProcesses>().wake = task;
}

fn on_time(cx: &mut App) {
    let now = Instant::now();
    let processes = cx.global_mut::<PluginProcesses>();
    for process in processes.processes.values_mut() {
        if process.next_deadline().is_some_and(|due| due <= now) {
            process.on_time(now);
        }
    }
    let waiters = &mut processes.turn.waiters;
    let late: Vec<LockWaiter> = {
        let (late, waiting) = std::mem::take(waiters)
            .into_iter()
            .partition::<Vec<_>, _>(|w| w.until <= now);
        waiters.extend(waiting);
        late
    };
    for waiter in late {
        let error = PluginRpcError::refused(
            "busy",
            "another plugin is applying edits; try again when it is done",
        );
        answer_plugin(&waiter.call, &ServiceReply::refused(error), cx);
    }
    pump(cx);
}

fn on_notice(plugin: &str, event: Notice, cx: &mut App) {
    match event {
        Notice::Service { call, request } => {
            let call = PluginCall {
                plugin: plugin.to_owned(),
                call,
            };
            serve(call, request, cx);
        }
        Notice::Loaded => {
            show_status_items(plugin, cx);
            set_run_state(plugin, None, cx);
            announce_shown_panels(plugin, cx);
        }
        Notice::LoadFailed(message) => {
            forget_running(plugin, cx);
            let title = tr(cx, "plugins-the-plugin-didn-t-start", &[]);
            notice(plugin, ToastLevel::Error, &title, &message, cx);
            set_run_state(plugin, Some(message), cx);
        }
        Notice::Unconfined(why) => {
            forget_running(plugin, cx);
            report_sandbox_refusal(plugin, &why, cx);
            tell_plugins_changed(cx);
        }
        Notice::Stopped {
            reason,
            diagnostics,
        } => {
            forget_running(plugin, cx);
            let error = match reason {
                StopReason::ForceStopped => tr(cx, "plugins-it-was-force-stopped", &[]),
                StopReason::Crashed => {
                    let title = tr(cx, "plugins-the-plugin-stopped-unexpectedly-its", &[]);
                    notice(plugin, ToastLevel::Error, &title, &diagnostics, cx);
                    tr(cx, "plugins-it-stopped-unexpectedly", &[])
                }
            };
            set_run_state(plugin, Some(error), cx);
            tell_plugin_idle(plugin, cx);
        }
        Notice::CommandEnded {
            ticket,
            command,
            result,
        } => {
            if let Err(message) = &result {
                let title = command_title(plugin, &command, cx);
                let title = tr(cx, "plugins-failed", &[("arg1", title)]);
                notice(plugin, ToastLevel::Error, &title, message, cx);
            }
            command_ended(plugin, ticket, result, cx);
        }
        Notice::Answered { ticket, result } => command_ended(plugin, ticket, result, cx),
        Notice::CommandDropped { ticket, message } => {
            command_ended(plugin, ticket, Err(message), cx);
        }
        Notice::EventFailed { event, message } => {
            let args = [("arg1", event), ("arg2", message)];
            let text = tr(cx, "plugins-its-handler-failed", &args);
            log_line(cx, LogSeverity::Error, plugin_name(plugin, cx), text);
        }
        Notice::UnitEnded => {
            release_edit_turn(plugin, cx);
            if let Some(api) = PluginApiFallback::of(cx) {
                api.unit_ended(plugin, cx);
            }
            tell_plugin_idle(plugin, cx);
        }
        Notice::JobBegan { work, title, .. } => {
            job_began(plugin, &work, title, cx);
        }
        Notice::JobProgress { fraction, text } => job_progressed(plugin, fraction, text, cx),
        Notice::JobEnded => job_ended(plugin, cx),
        Notice::WorkChanged => work_changed(cx),
    }
}

fn set_run_state(plugin: &str, error: Option<String>, cx: &mut App) {
    if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>() {
        rt.with_state_mut(|st, _| {
            if let Some(known) = st.plugins.get_mut(plugin) {
                known.last_error = error;
            }
        });
    }
    tell_plugins_changed(cx);
}

fn command_ended(plugin: &str, ticket: u64, result: Result<Value, String>, cx: &mut App) {
    let done = cx
        .global_mut::<PluginProcesses>()
        .commands
        .remove(&(plugin.to_owned(), ticket))
        .and_then(|command| command.done);
    if let Some(done) = done {
        done(result, cx);
    }
}

pub(crate) fn command_title(plugin: &str, command: &str, cx: &App) -> String {
    cx.try_global::<PluginRuntimeGlobal>()
        .and_then(|rt| {
            rt.with_state(|st| {
                let commands = &st.plugins.get(plugin)?.manifest.commands;
                let known = commands.iter().find(|c| c.id == command)?;
                Some(known.title.clone())
            })
        })
        .unwrap_or_else(|| command.to_owned())
}

pub(crate) fn take_edit_turn(call: PluginCall, cx: &mut App) {
    let turn = &mut cx.global_mut::<PluginProcesses>().turn;
    if turn.holder.as_ref().is_some_and(|h| *h != call.plugin) {
        turn.waiters.push_back(LockWaiter {
            call,
            until: Instant::now() + LOCK_WAIT,
        });
        return;
    }
    turn.holder = Some(call.plugin.clone());
    answer_plugin(&call, &ServiceReply::done(), cx);
}

pub(crate) fn release_edit_turn(plugin: &str, cx: &mut App) {
    if !cx.has_global::<PluginProcesses>() {
        return;
    }
    let turn = &mut cx.global_mut::<PluginProcesses>().turn;
    turn.waiters.retain(|w| w.call.plugin != plugin);
    if turn.holder.as_deref() != Some(plugin) {
        return;
    }
    turn.holder = None;
    if let Some(next) = turn.waiters.pop_front() {
        take_edit_turn(next.call, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{SharedString, TestAppContext};
    use hikari_helper_framing::{Decoder, Header, kind};
    use hikari_plugin_protocol::manifest::{FileGrantRequest, Manifest};
    use hikari_plugin_protocol::wire::{HostReply, ServiceCall};
    use hikari_plugin_runtime::process::{HostLink, HostMessageBody};
    use hikari_shell::{
        FileDialogBackend, FileDialogCallback, FileDialogOutcome, FileDialogService,
        OpenFileRequest, OpenFolderRequest, SaveFileRequest, WorkspaceEntity, WorkspaceHandle,
    };
    use serde_json::json;
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::Mutex;

    use crate::files::{PluginFileAccess, PluginFileAccessHandle, forget_plugin_folder};
    use crate::runtime::PluginRuntimeState;
    use crate::wiring::plugins_changed;

    type Frames = Arc<Mutex<Vec<(String, Header, Value)>>>;

    #[derive(Clone, Default)]
    struct FakeHosts {
        sent: Frames,
        ended: Arc<Mutex<Vec<String>>>,
    }

    struct FakeLink {
        plugin: String,
        hosts: FakeHosts,
    }

    impl HostLink for FakeLink {
        fn send(&self, frame: Vec<u8>) {
            let mut decoder = Decoder::new();
            decoder.feed(&frame);
            let frame = decoder.take_frame().unwrap();
            let body = serde_json::from_slice(decoder.payload(&frame)).unwrap();
            let sent = (self.plugin.clone(), frame.header, body);
            self.hosts.sent.lock().unwrap().push(sent);
        }

        fn kill(&self) {}
    }

    impl Drop for FakeLink {
        fn drop(&mut self) {
            self.hosts.ended.lock().unwrap().push(self.plugin.clone());
        }
    }

    impl HostLauncher for FakeHosts {
        fn launch(
            &self,
            config: &HostLaunchConfig,
            _start: u64,
            _sink: HostMessageSink,
        ) -> Box<dyn HostLink> {
            Box::new(FakeLink {
                plugin: config.plugin_id.clone(),
                hosts: self.clone(),
            })
        }
    }

    impl FakeHosts {
        fn last(&self, plugin: &str) -> (Header, Value) {
            let sent = self.sent.lock().unwrap();
            let (_, header, body) = sent.iter().rfind(|(p, ..)| p == plugin).unwrap();
            (*header, body.clone())
        }

        fn say(&self, plugin: &str, header: Header, body: &impl serde::Serialize, cx: &mut App) {
            let message = HostMessage {
                plugin: plugin.to_owned(),
                start: header.session,
                body: HostMessageBody::Frame(header, serde_json::to_vec(body).unwrap()),
            };
            with_process(plugin, cx, |process, now| process.handle(message, now));
        }

        fn finish(&self, plugin: &str, cx: &mut App) {
            let (header, _) = self.last(plugin);
            let header = Header {
                kind: kind::TERMINAL,
                ..header
            };
            self.say(plugin, header, &HostReply::ok(json!({})), cx);
        }

        fn call(&self, plugin: &str, call: &ServiceCall, cx: &mut App) {
            let header = Header {
                kind: kind::REQUEST,
                session: self.last(plugin).0.session,
                request: 99,
                ..Header::default()
            };
            self.say(plugin, header, call, cx);
        }

        fn ended(&self) -> Vec<String> {
            self.ended.lock().unwrap().clone()
        }
    }

    fn launch(id: &str) -> HostLaunchConfig {
        HostLaunchConfig {
            host_binary: "hikari-plugin-host".into(),
            plugin_id: id.to_owned(),
            version: "1.0.0".to_owned(),
            tier: Default::default(),
            plugin_root: "/p".into(),
            wasm_path: "/p/main.wasm".into(),
            compiled_dir: "/compiled".into(),
            background: false,
        }
    }

    fn with_plugins(ids: &[&str], cx: &mut App) -> FakeHosts {
        let hosts = FakeHosts::default();
        let rt = PluginRuntimeGlobal::new(None);
        for id in ids {
            let manifest = Manifest {
                id: (*id).to_owned(),
                ..Default::default()
            };
            let installed = hikari_plugin_protocol::registry::InstalledPlugin {
                enabled: true,
                ..Default::default()
            };
            let snapshot = PluginRuntimeState::snapshot_from_installed(
                id,
                &installed,
                manifest,
                "/data".into(),
            );
            rt.with_state_mut(|st, bridge| {
                st.register_plugin(bridge, snapshot, "/p".into(), Some(launch(id)));
            });
        }
        cx.set_global(rt.clone());
        install_plugin_processes(Arc::new(hosts.clone()), cx);
        plugins_changed(cx);
        rt.mark_first_frame_ready();
        for id in ids {
            start_plugin(id, cx);
            hosts.finish(id, cx);
        }
        hosts
    }

    type Ended = Rc<RefCell<Vec<Result<Value, String>>>>;

    fn run(plugin: &str, ended: &Ended, cx: &mut App) {
        let ended = Rc::clone(ended);
        let done: CommandDone = Box::new(move |result, _| ended.borrow_mut().push(result));
        queue_plugin_command(plugin, "go", json!({}), "menu", Some(done), cx).unwrap();
    }

    #[gpui::test]
    fn a_plugin_that_never_answers_holds_up_nothing_but_itself(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let hosts = with_plugins(&["stuck", "fine"], cx);
            let (stuck, fine) = (Ended::default(), Ended::default());
            run("stuck", &stuck, cx);
            hosts.call("stuck", &ServiceCall::EditLock, cx);
            run("fine", &fine, cx);
            hosts.call("fine", &ServiceCall::EditLock, cx);
            assert_eq!(hosts.last("fine").1["op"], "run_command");

            force_stop_plugin("stuck", cx);
            assert_eq!(hosts.ended(), ["stuck"]);
            assert!(stuck.borrow()[0].is_err());
            assert_eq!(hosts.last("fine").1["ok"], true);

            run("stuck", &stuck, cx);
            let rt = cx.global::<PluginRuntimeGlobal>().clone();
            rt.with_state_mut(|st, bridge| st.set_plugin_enabled(bridge, "stuck", false));
            plugins_changed(cx);
            assert_eq!(hosts.ended(), ["stuck", "stuck"]);
            assert_eq!(stuck.borrow().len(), 2);

            end_all_processes(cx);
            assert_eq!(hosts.ended(), ["stuck", "stuck", "fine"]);
            assert!(fine.borrow()[0].is_err());
        });
    }

    #[gpui::test]
    fn a_refused_setting_is_refused_at_once(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let hosts = with_plugins(&["p"], cx);
            run("p", &Ended::default(), cx);
            let set = ServiceCall::SettingSet {
                id: "undeclared".to_owned(),
                value_json: "1".to_owned(),
            };
            hosts.call("p", &set, cx);
            let (header, reply) = hosts.last("p");
            assert_eq!((header.kind, header.request), (kind::TERMINAL, 99));
            assert_eq!(reply["ok"], false);
        });
    }

    fn answered(hosts: &FakeHosts, plugin: &str) -> Value {
        let (_, reply) = hosts.last(plugin);
        let payload = reply["payload_json"].as_str();
        payload.map_or(reply["error"].clone(), |text| {
            serde_json::from_str(text).unwrap()
        })
    }

    fn ask(operation: &str, params: Value) -> ServiceCall {
        ServiceCall::ApiCall {
            operation: operation.to_owned(),
            params_json: params.to_string(),
        }
    }

    #[gpui::test]
    fn a_plugins_questions_show_and_each_gets_the_users_answer(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
        });
        let window = cx.add_window(|window, cx| {
            let shell = hikari_shell::register_shell_window(window, cx);
            crate::PluginQuickInput::new(shell, |_, _| 0.0, window, cx)
        });
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let items = json!([{"id": "ja", "label": "Japanese"}, {"id": "en", "label": "English"}]);
        let pick = ask("quick_pick.ask", json!({ "items": items }));

        let hosts = cx.update(|_, cx| {
            let hosts = with_plugins(&["p", "other"], cx);
            hosts.call("p", &pick, cx);
            assert_eq!(
                answered(&hosts, "p")["data"]["reason"],
                "not_user_initiated"
            );
            run("p", &Ended::default(), cx);
            run("other", &Ended::default(), cx);
            hosts.call("p", &pick, cx);
            hosts
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_eq!(
            answered(&hosts, "p"),
            json!({ "cancelled": false, "items": ["en"] })
        );

        let named = json!({
            "value": "a\u{1F600}b", "selection": { "from": 3, "to": 4 },
            "validation": { "pattern": ".*[xy]", "message": "End with x or y" },
        });
        let input = ServiceCall::InputBox {
            spec_json: named.to_string(),
        };
        cx.update(|_, cx| hosts.call("p", &input, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("z enter backspace x enter");
        cx.run_until_parked();
        assert_eq!(
            answered(&hosts, "p"),
            json!({ "cancelled": false, "value": "a\u{1F600}x" })
        );

        cx.update(|_, cx| hosts.call("p", &pick, cx));
        cx.run_until_parked();
        cx.update(|_, cx| hosts.call("other", &pick, cx));
        cx.run_until_parked();
        assert_eq!(answered(&hosts, "p"), json!({ "cancelled": true }));

        cx.update(|_, cx| force_stop_plugin("other", cx));
        cx.run_until_parked();
        let open = cx.update(|_, cx| {
            let rt = cx.global::<PluginRuntimeGlobal>().clone();
            rt.with_state(|st| st.popups.shown().is_some())
        });
        assert!(!open);
    }

    struct ChooseFolder(PathBuf);

    impl FileDialogBackend for ChooseFolder {
        fn open_files(
            &self,
            _: OpenFileRequest,
            _: PathBuf,
            _: SharedString,
            cx: &mut App,
            done: FileDialogCallback,
        ) {
            done(FileDialogOutcome::Cancelled, cx);
        }

        fn open_folders(
            &self,
            _: OpenFolderRequest,
            _: PathBuf,
            _: SharedString,
            cx: &mut App,
            done: FileDialogCallback,
        ) {
            done(FileDialogOutcome::Selected(vec![self.0.clone()]), cx);
        }

        fn save_file(
            &self,
            _: SaveFileRequest,
            _: PathBuf,
            _: SharedString,
            cx: &mut App,
            done: FileDialogCallback,
        ) {
            done(FileDialogOutcome::Cancelled, cx);
        }
    }

    type Granted = Rc<RefCell<Vec<(PathBuf, bool)>>>;

    /// Refuses writes to anything named `kept`.
    struct KeptFiles {
        files: Granted,
        folders: Granted,
    }

    impl PluginFileAccess for KeptFiles {
        fn grant(&self, _: &str, path: &Path, writable: bool, _: &mut App) -> Option<String> {
            let mut granted = self.files.borrow_mut();
            granted.push((path.to_owned(), writable));
            Some(format!("f{}", granted.len()))
        }

        fn grant_folder(&self, _: &str, path: &Path, writable: bool, _: &mut App) {
            self.folders.borrow_mut().push((path.to_owned(), writable));
        }

        fn check_write(
            &self,
            _: &str,
            path: &Path,
            _: &str,
            _: &mut App,
        ) -> Result<(), PluginRpcError> {
            if path.components().any(|part| part.as_os_str() == "kept") {
                let refused = PluginRpcError::refused("refused", "only the user");
                return Err(refused.with_reason("user_only"));
            }
            Ok(())
        }

        fn project_folder(&self, _: WindowId, _: &App) -> Option<PathBuf> {
            None
        }

        fn revoke(&self, _: &str, _: &mut App) {
            self.files.borrow_mut().clear();
            self.folders.borrow_mut().clear();
        }
    }

    fn ask_for_fonts(hosts: &FakeHosts, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| {
            run("p", &Ended::default(), cx);
            hosts.call("p", &ask("files.folder", json!({ "folder": "fonts" })), cx);
        });
        cx.run_until_parked();
    }

    fn asking(host: &Entity<crate::PluginQuickInput>, cx: &mut gpui::VisualTestContext) -> bool {
        let question = host.read_with(cx, |host, _| host.question.clone());
        question.read_with(cx, |question, _| question.spec().is_some())
    }

    #[gpui::test]
    fn a_command_works_in_the_window_it_was_started_in(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let hosts = with_plugins(&["p"], cx);
            let started_in = active_settings_window(cx);
            run("p", &Ended::default(), cx);

            let other = WindowId(started_in.0 + 1);
            workspace.update(cx, |workspace, cx| workspace.activate_window(other, cx));
            assert_eq!(window_of_work("p", cx), started_in);
            hosts.finish("p", cx);
            assert_eq!(window_of_work("p", cx), other);
        });
    }

    #[gpui::test]
    fn a_plugin_reaches_only_the_folder_the_user_chose(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("hikari-plugin-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chosen = dir.join("chosen");
        std::fs::create_dir_all(chosen.join("sub")).unwrap();
        std::fs::write(chosen.join("kept"), "x").unwrap();
        std::fs::write(dir.join("secret.txt"), "x").unwrap();
        let chosen = std::fs::canonicalize(chosen).unwrap();
        let (granted, folders) = (Granted::default(), Granted::default());

        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
            let dialogs = ChooseFolder(chosen.clone());
            cx.set_global(FileDialogService::new(Arc::new(dialogs)));
            let access = KeptFiles {
                files: Rc::clone(&granted),
                folders: Rc::clone(&folders),
            };
            cx.set_global(PluginFileAccessHandle(Rc::new(access)));
        });
        let window = cx.add_window(|window, cx| {
            let shell = hikari_shell::register_shell_window(window, cx);
            crate::PluginQuickInput::new(shell, |_, _| 0.0, window, cx)
        });
        let host = window.root(cx).unwrap();
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let hosts = cx.update(|_, cx| {
            let hosts = with_plugins(&["p"], cx);
            let rt = cx.global::<PluginRuntimeGlobal>().clone();
            rt.with_state_mut(|st, _| {
                let known = st.plugins.get_mut("p").unwrap();
                known.manifest.permissions.files = vec![FileGrantRequest {
                    id: "fonts".to_owned(),
                    title: "Fonts".to_owned(),
                    writable: true,
                    reason: String::new(),
                }];
            });
            hosts
        });
        let mut call = |operation: &str, params: Value, choice: Option<&str>| {
            cx.update(|_, cx| {
                run("p", &Ended::default(), cx);
                hosts.call("p", &ask(operation, params), cx);
            });
            cx.run_until_parked();
            assert_eq!(asking(&host, cx), choice.is_some(), "{operation}");
            if let Some(choice) = choice {
                let question = host.read_with(cx, |host, _| host.question.clone());
                question.update(cx, |question, cx| question.choose(choice, cx));
                cx.run_until_parked();
            }
            answered(&hosts, "p")
        };
        let at = |path: &str| json!({ "place": "fonts", "path": path });

        let other = json!({ "folder": "other" });
        assert_eq!(call("files.folder", other, None)["kind"], "not_granted");
        let declined = call("files.open", at("a.txt"), Some("cancel"));
        assert_eq!(declined["data"]["reason"], "declined");
        let opened = call("files.open", at("new/a.txt"), Some("choose"));
        assert_eq!(
            opened,
            json!({ "file": "f1", "name": "new/a.txt", "access": "write" })
        );
        assert_eq!(*granted.borrow(), [(chosen.join("new/a.txt"), true)]);
        assert!(chosen.join("new").is_dir());
        call("files.list", json!({}), None);
        assert_eq!(*folders.borrow(), [(chosen.clone(), true)]);

        let outside = call("files.open", at("../secret.txt"), None);
        assert_eq!(outside["kind"], "not_granted");
        let kept = call("files.open", at("kept"), None);
        assert_eq!(kept["access"], "read");
        let listed = call("files.entries", at(""), None);
        assert_eq!(
            listed["entries"],
            json!([
                { "name": "kept", "folder": false },
                { "name": "new", "folder": true },
                { "name": "sub", "folder": true },
            ])
        );
        std::fs::remove_file(chosen.join("kept")).unwrap();
        let guarded = call("files.open", at("kept/b.txt"), None);
        assert_eq!(guarded["data"]["reason"], "user_only");
        assert!(!chosen.join("kept").exists());

        cx.update(|_, cx| forget_plugin_folder("p", "fonts", cx))
            .unwrap();
        assert!(granted.borrow().is_empty());
        ask_for_fonts(&hosts, cx);
        assert!(asking(&host, cx));
        cx.update(|_, cx| force_stop_plugin("p", cx));
        cx.run_until_parked();
        assert!(!asking(&host, cx));
        cx.update(|_, cx| {
            start_plugin("p", cx);
            hosts.finish("p", cx);
        });
        ask_for_fonts(&hosts, cx);
        assert!(asking(&host, cx));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
