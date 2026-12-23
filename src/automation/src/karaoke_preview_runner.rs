use crate::runs::RunLineLevel;
use crate::script_host::{
    LuaScriptHost, RunOutcome, ScriptHostEvent, ScriptHostState, ServiceHandler, ServiceReply,
};
use crate::template_preview::{PreviewRun, is_preview_service};
use hikari_lua_protocol::{HostServiceReply, HostServiceRequest, MacroResult, MacroSnapshot};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const ALL_LINES_MACRO: usize = 0;
const SELECTED_LINES_MACRO: usize = 1;

/// How a run started with [`KaraokePreviewRunner::apply`] ended.
#[derive(Debug, Clone)]
pub struct TemplaterRun {
    pub outcome: RunOutcome,
    pub macro_name: String,
    pub result: Option<MacroResult>,
    pub message: String,
}

pub type TemplaterDone = Box<dyn FnOnce(TemplaterRun) + Send + 'static>;
pub type ProgressHandler = Arc<dyn Fn(f64) + Send + Sync + 'static>;
pub type LogHandler = Arc<dyn Fn(String, RunLineLevel) + Send + Sync + 'static>;
pub type PreviewDone = Box<dyn FnOnce(PreviewRun) + Send + 'static>;
pub type ReadyChangedHandler = Arc<dyn Fn() + Send + Sync + 'static>;

struct Pending {
    macro_index: usize,
    snapshot: MacroSnapshot,
    done: TemplaterDone,
}

struct RunnerState {
    helper_path: PathBuf,
    shared_include: String,
    script: String,
    grace_ms: u64,
    services: Option<ServiceHandler>,
    on_ready_changed: Option<ReadyChangedHandler>,
    host: Option<Arc<LuaScriptHost>>,
    host_generation: u64,
    on_progress: Option<ProgressHandler>,
    on_logged: Option<LogHandler>,
    pending: Option<Pending>,
    running: Option<(String, TemplaterDone)>,
    busy: bool,
    stop_requested: bool,
}

impl RunnerState {
    fn stop_current_run(&mut self) {
        if !self.busy {
            return;
        }
        self.stop_requested = true;
        if let Some(host) = &self.host {
            host.cancel();
        }
    }
}

struct RunnerShared {
    state: Mutex<RunnerState>,
    changed: Condvar,
}

impl RunnerShared {
    fn lock(&self) -> std::sync::MutexGuard<'_, RunnerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit_ready_changed(&self) {
        let cb = self.lock().on_ready_changed.clone();
        self.changed.notify_all();
        if let Some(cb) = cb {
            cb();
        }
    }

    fn start_next(self: &Arc<Self>) {
        let to_start = {
            let mut st = self.lock();
            if st.busy || st.pending.is_none() {
                return;
            }
            let Some(host) = st.host.clone() else {
                return;
            };
            if host.state() != ScriptHostState::Ready
                || host.info().macros.len() <= SELECTED_LINES_MACRO
            {
                return;
            }
            let next = st.pending.take().unwrap();
            let macro_name = host.info().macros[next.macro_index].name.clone();
            st.busy = true;
            st.stop_requested = false;
            st.running = Some((macro_name, next.done));
            (host, st.host_generation, next.macro_index, next.snapshot)
        };

        let (host, generation, macro_index, snapshot) = to_start;
        if !host.run(macro_index as i32, &snapshot, true) {
            self.on_finished(generation, RunOutcome::Failed, host.last_error());
            return;
        }
        let mut st = self.lock();
        if st.stop_requested {
            st.stop_current_run();
        }
    }

    fn on_unavailable(&self, message: String) {
        let pending = self.lock().pending.take();
        if let Some(pending) = pending {
            (pending.done)(TemplaterRun {
                outcome: RunOutcome::HelperLost,
                macro_name: String::new(),
                result: None,
                message,
            });
        }
    }

    fn on_finished(self: &Arc<Self>, generation: u64, outcome: RunOutcome, message: String) {
        let (outcome, message, done, host_for_result, lost_host) = {
            let mut st = self.lock();
            if st.host_generation != generation {
                return;
            }
            st.busy = false;
            let stopped = std::mem::take(&mut st.stop_requested);
            let done = st.running.take();
            let host = st.host.clone();
            let lost = matches!(outcome, RunOutcome::ForceStopped | RunOutcome::HelperLost);
            let (outcome, message) = if stopped && !lost {
                (RunOutcome::Cancelled, String::new())
            } else {
                (outcome, message)
            };
            let lost_host = host.clone().filter(|_| lost);
            (outcome, message, done, host, lost_host)
        };
        self.changed.notify_all();

        if let Some(host) = lost_host {
            let weak = Arc::downgrade(self);
            let _ = thread::Builder::new()
                .name("hk-preview-restart".to_owned())
                .spawn(move || {
                    if let Some(shared) = weak.upgrade() {
                        let same = shared.lock().host_generation == generation;
                        if same {
                            host.restart();
                        }
                    }
                });
            if let Some((macro_name, done)) = done {
                done(TemplaterRun {
                    outcome,
                    macro_name,
                    result: None,
                    message,
                });
            }
            return;
        }

        if let Some((macro_name, done)) = done {
            let result = (outcome == RunOutcome::Ok)
                .then(|| host_for_result.and_then(|h| h.last_result()))
                .flatten();
            done(TemplaterRun {
                outcome,
                macro_name,
                result,
                message,
            });
        }

        self.start_next();
    }
}

pub struct KaraokePreviewRunner {
    shared: Arc<RunnerShared>,
}

impl KaraokePreviewRunner {
    pub fn new(helper_path: impl Into<PathBuf>, shared_include: impl Into<String>) -> Self {
        Self {
            shared: Arc::new(RunnerShared {
                state: Mutex::new(RunnerState {
                    helper_path: helper_path.into(),
                    shared_include: shared_include.into(),
                    script: String::new(),
                    grace_ms: 3000,
                    services: None,
                    on_ready_changed: None,
                    on_progress: None,
                    on_logged: None,
                    host: None,
                    host_generation: 0,
                    pending: None,
                    running: None,
                    busy: false,
                    stop_requested: false,
                }),
                changed: Condvar::new(),
            }),
        }
    }

    pub fn set_service_handler(&self, handler: ServiceHandler) {
        self.shared.lock().services = Some(handler);
    }

    pub fn on_ready_changed(&self, handler: ReadyChangedHandler) {
        self.shared.lock().on_ready_changed = Some(handler);
    }

    pub fn on_progress(&self, handler: ProgressHandler) {
        self.shared.lock().on_progress = Some(handler);
    }

    /// Told what the script writes to its log while it runs, in order.
    pub fn on_logged(&self, handler: LogHandler) {
        self.shared.lock().on_logged = Some(handler);
    }

    pub fn set_grace_period(&self, ms: u64) {
        let host = {
            let mut st = self.shared.lock();
            st.grace_ms = ms;
            st.host.clone()
        };
        if let Some(host) = host {
            host.set_grace_period(ms);
        }
    }

    pub fn set_script(&self, path: impl Into<String>) {
        let path = path.into();
        let (old_host, new_host) = {
            let mut st = self.shared.lock();
            if path == st.script && (st.host.is_some() || path.is_empty()) {
                return;
            }
            st.script = path.clone();
            st.running = None;
            st.busy = false;
            st.stop_requested = false;
            st.host_generation = st.host_generation.wrapping_add(1);
            let generation = st.host_generation;
            let old = st.host.take();
            let created = if path.is_empty() {
                None
            } else {
                let host = Arc::new(LuaScriptHost::new(
                    st.helper_path.clone(),
                    path,
                    st.shared_include.clone(),
                    3,
                ));
                host.set_grace_period(st.grace_ms);
                let weak_svc = Arc::downgrade(&self.shared);
                host.set_service_handler(Some(Arc::new(
                    move |request: HostServiceRequest, reply: ServiceReply| {
                        if !is_preview_service(request.service) {
                            reply(HostServiceReply::unavailable());
                            return;
                        }
                        let handler = weak_svc.upgrade().and_then(|s| s.lock().services.clone());
                        if let Some(handler) = handler {
                            handler(request, reply);
                        } else {
                            reply(HostServiceReply::unavailable());
                        }
                    },
                )));
                let weak_ev = Arc::downgrade(&self.shared);
                host.set_listener(Arc::new(move |event| {
                    let Some(shared) = weak_ev.upgrade() else {
                        return;
                    };
                    match event {
                        ScriptHostEvent::Loaded => {
                            if shared.lock().host_generation != generation {
                                return;
                            }
                            shared.emit_ready_changed();
                            shared.start_next();
                        }
                        ScriptHostEvent::LoadFailed(message)
                        | ScriptHostEvent::Unavailable(message) => {
                            if shared.lock().host_generation != generation {
                                return;
                            }
                            shared.emit_ready_changed();
                            shared.on_unavailable(message);
                        }
                        ScriptHostEvent::Progress(percent) => {
                            let handler = {
                                let st = shared.lock();
                                if st.host_generation != generation {
                                    return;
                                }
                                st.on_progress.clone()
                            };
                            if let Some(handler) = handler {
                                handler(percent);
                            }
                        }
                        ScriptHostEvent::Logged { text, level } => {
                            let handler = {
                                let st = shared.lock();
                                if st.host_generation != generation {
                                    return;
                                }
                                st.on_logged.clone()
                            };
                            if let Some(handler) = handler {
                                handler(text, RunLineLevel::from_raw(level));
                            }
                        }
                        ScriptHostEvent::Finished { outcome, message } => {
                            shared.on_finished(generation, outcome, message);
                        }
                        ScriptHostEvent::ForceStopOffered => {
                            let host = {
                                let st = shared.lock();
                                if st.host_generation != generation {
                                    return;
                                }
                                st.host.clone()
                            };
                            if let Some(host) = host {
                                let _ = thread::Builder::new()
                                    .name("hk-preview-force-stop".to_owned())
                                    .spawn(move || {
                                        host.force_stop();
                                    });
                            }
                        }
                        _ => {}
                    }
                }));
                st.host = Some(host.clone());
                Some(host)
            };
            (old, created)
        };

        if let Some(old) = old_host {
            old.terminate();
        }
        if let Some(host) = new_host {
            host.load();
        }
        self.shared.emit_ready_changed();
    }

    pub fn script(&self) -> String {
        self.shared.lock().script.clone()
    }

    pub fn ready(&self) -> bool {
        let host = self.shared.lock().host.clone();
        let Some(host) = host else {
            return false;
        };
        matches!(
            host.state(),
            ScriptHostState::Ready | ScriptHostState::Running
        ) && host.info().macros.len() > SELECTED_LINES_MACRO
    }

    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut st = self.shared.lock();
        loop {
            if let Some(host) = &st.host
                && matches!(
                    host.state(),
                    ScriptHostState::Ready | ScriptHostState::Running
                )
                && host.info().macros.len() > SELECTED_LINES_MACRO
            {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (g, _) = self
                .shared
                .changed
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            st = g;
        }
    }

    pub fn run(&self, snapshot: MacroSnapshot, done: PreviewDone) {
        let done: TemplaterDone = Box::new(move |run| {
            let ran = run.result.is_some();
            done(PreviewRun {
                result: run.result,
                error: if ran { String::new() } else { run.message },
            });
        });
        self.start(SELECTED_LINES_MACRO, snapshot, done);
    }

    /// Runs the templater for the whole document or its selected lines. `done` also hears of a run
    /// that [`Self::stop`] ended.
    pub fn apply(&self, selected_only: bool, snapshot: MacroSnapshot, done: TemplaterDone) {
        let macro_index = if selected_only {
            SELECTED_LINES_MACRO
        } else {
            ALL_LINES_MACRO
        };
        self.start(macro_index, snapshot, done);
    }

    /// The name the built-in templater gives the macro that [`Self::apply`] runs.
    pub fn applied_macro(selected_only: bool) -> &'static str {
        if selected_only {
            "Apply karaoke template to selected lines"
        } else {
            "Apply karaoke template"
        }
    }

    pub fn stop(&self) {
        let pending = {
            let mut st = self.shared.lock();
            st.stop_current_run();
            st.pending.take()
        };
        if let Some(pending) = pending {
            (pending.done)(TemplaterRun {
                outcome: RunOutcome::Cancelled,
                macro_name: String::new(),
                result: None,
                message: String::new(),
            });
        }
    }

    fn start(&self, macro_index: usize, snapshot: MacroSnapshot, done: TemplaterDone) {
        {
            let mut st = self.shared.lock();
            st.pending = Some(Pending {
                macro_index,
                snapshot,
                done,
            });
            if st.busy {
                st.running = None;
                st.stop_current_run();
                return;
            }
        }
        self.shared.start_next();
    }

    pub fn cancel(&self) {
        let mut st = self.shared.lock();
        st.pending = None;
        st.running = None;
        st.stop_current_run();
    }
}

impl Drop for KaraokePreviewRunner {
    fn drop(&mut self) {
        let host = {
            let mut st = self.shared.lock();
            st.host_generation = st.host_generation.wrapping_add(1);
            st.pending = None;
            st.running = None;
            st.host.take()
        };
        if let Some(host) = host {
            host.terminate();
        }
    }
}
