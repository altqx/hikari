use crate::script_host::{
    LuaScriptHost, RunOutcome, ScriptHostEvent, ScriptHostState, ServiceHandler, ServiceReply,
};
use crate::template_preview::{PreviewRun, is_preview_service};
use hikari_lua_protocol::{HostServiceReply, HostServiceRequest, MacroSnapshot};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const SELECTED_LINES_MACRO: usize = 1;

pub type PreviewDone = Box<dyn FnOnce(PreviewRun) + Send + 'static>;
pub type ReadyChangedHandler = Arc<dyn Fn() + Send + Sync + 'static>;

struct Pending {
    snapshot: MacroSnapshot,
    done: PreviewDone,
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
    pending: Option<Pending>,
    running: Option<PreviewDone>,
    busy: bool,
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

    fn start_next(&self) {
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
            st.busy = true;
            st.running = Some(next.done);
            (host, next.snapshot)
        };

        let (host, snapshot) = to_start;
        if !host.run(SELECTED_LINES_MACRO as i32, &snapshot, true) {
            let err = host.last_error();
            let done = {
                let mut st = self.lock();
                st.busy = false;
                st.running.take()
            };
            self.changed.notify_all();
            if let Some(done) = done {
                done(PreviewRun {
                    result: None,
                    error: err,
                });
            }
        }
    }

    fn on_finished(self: &Arc<Self>, generation: u64, outcome: RunOutcome, message: String) {
        let (done, host_for_result, lost_host) = {
            let mut st = self.lock();
            if st.host_generation != generation {
                return;
            }
            st.busy = false;
            let done = st.running.take();
            let host = st.host.clone();
            let lost = matches!(outcome, RunOutcome::ForceStopped | RunOutcome::HelperLost);
            (done, host.clone(), if lost { host } else { None })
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
            if let Some(done) = done {
                done(PreviewRun {
                    result: None,
                    error: message,
                });
            }
            return;
        }

        if let Some(done) = done {
            let preview = if outcome == RunOutcome::Ok {
                let result = host_for_result.and_then(|h| h.last_result());
                if result.is_some() {
                    PreviewRun {
                        result,
                        error: String::new(),
                    }
                } else {
                    PreviewRun {
                        result: None,
                        error: message,
                    }
                }
            } else {
                PreviewRun {
                    result: None,
                    error: message,
                }
            };
            done(preview);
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
                    host: None,
                    host_generation: 0,
                    pending: None,
                    running: None,
                    busy: false,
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
                        ScriptHostEvent::LoadFailed(_) | ScriptHostEvent::Unavailable(_) => {
                            if shared.lock().host_generation != generation {
                                return;
                            }
                            shared.emit_ready_changed();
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
        let cancel_host = {
            let mut st = self.shared.lock();
            st.pending = Some(Pending { snapshot, done });
            if st.busy {
                st.running = None;
                st.host.clone()
            } else {
                None
            }
        };
        if let Some(host) = cancel_host {
            host.cancel();
            return;
        }
        self.shared.start_next();
    }

    pub fn cancel(&self) {
        let cancel_host = {
            let mut st = self.shared.lock();
            st.pending = None;
            if st.busy {
                st.running = None;
                st.host.clone()
            } else {
                None
            }
        };
        if let Some(host) = cancel_host {
            host.cancel();
        }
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
