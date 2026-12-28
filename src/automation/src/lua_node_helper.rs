use hikari_helper_framing::{MAX_PAYLOAD, Outcome, kind};
use hikari_helper_host::{Event, HelperHost, HostError, HostEvent, Limits, State};
use hikari_helper_messages::Writer;
use hikari_lua_protocol::{
    Command, LuaNodePort, NodeCall, NodeFailure, NodeRows, PROTOCOL_VERSION, decode_node_rows,
    encode_node_call_into,
};
use hikari_seams::{
    LuaNodeExecutor, ProcessStart, Sandbox, StartRefusal, StartedProcess, passed_on_environment,
    start_host,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct LuaNodeHelperOptions {
    pub helper: PathBuf,
    pub sandbox: Sandbox,
    pub time_limit: Duration,
}

impl LuaNodeHelperOptions {
    pub fn new(helper: impl Into<PathBuf>, sandbox: Sandbox) -> Self {
        Self {
            helper: helper.into(),
            sandbox,
            time_limit: Duration::from_secs(10),
        }
    }

    fn start(&self) -> Result<StartedProcess, NodeFailure> {
        let Sandbox { profile, launcher } = &self.sandbox;
        let start = ProcessStart {
            program: self.helper.clone(),
            environment: passed_on_environment(),
            ..ProcessStart::default()
        };
        start_host(launcher.as_ref(), profile, &start).map_err(|refusal| NodeFailure {
            message: match refusal {
                StartRefusal::Sandbox(why) => format!(
                    "the Lua helper wasn't started, because HikariSub can't sandbox it on this computer: {why}"
                ),
                StartRefusal::Spawn(_) => "the Lua helper stopped".to_owned(),
            },
            stops_run: true,
        })
    }
}

fn seconds_text(duration: Duration) -> String {
    let ms = duration.as_millis() as u64;
    if ms.is_multiple_of(1000) {
        let secs = ms / 1000;
        if secs == 1 {
            "1 second".to_owned()
        } else {
            format!("{secs} seconds")
        }
    } else {
        let secs = ms as f64 / 1000.0;
        format!("{secs} seconds")
    }
}

struct Inner {
    options: LuaNodeHelperOptions,
    host: Option<HelperHost>,
    next_run: u64,
    lifecycle: Arc<(Mutex<Option<HostEvent>>, Condvar)>,
    pid: Arc<AtomicU32>,
}

impl Inner {
    fn stop_host(&mut self) {
        self.pid.store(0, Ordering::Relaxed);
        if let Some(host) = self.host.take() {
            host.stop();
        }
    }

    fn ensure_ready(&mut self, starts: &AtomicUsize) -> Result<(), NodeFailure> {
        if let Some(host) = &self.host
            && host.state() == State::Ready
        {
            return Ok(());
        }
        self.stop_host();
        *self
            .lifecycle
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;

        let lifecycle = Arc::clone(&self.lifecycle);
        let limits = Limits {
            max_outstanding_bytes: MAX_PAYLOAD,
            ..Limits::default()
        };
        let host = HelperHost::started(self.options.start()?, PROTOCOL_VERSION as u16, limits)
            .with_lifecycle(move |ev| {
                let mut slot = lifecycle.0.lock().unwrap_or_else(PoisonError::into_inner);
                *slot = Some(ev);
                lifecycle.1.notify_all();
            });
        starts.fetch_add(1, Ordering::Relaxed);
        host.start();
        self.pid.store(host.process_id(), Ordering::Relaxed);
        self.host = Some(host);

        let deadline = Instant::now() + self.options.time_limit.max(Duration::from_secs(5));
        let mut guard = self
            .lifecycle
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(ev) = guard.take() {
                drop(guard);
                return match ev {
                    HostEvent::Ready => {
                        if let Some(h) = &self.host {
                            self.pid.store(h.process_id(), Ordering::Relaxed);
                        }
                        Ok(())
                    }
                    HostEvent::Refused(_) => {
                        self.stop_host();
                        Err(NodeFailure {
                            message: "the Lua helper is from another version".to_owned(),
                            stops_run: true,
                        })
                    }
                    HostEvent::Lost => {
                        self.stop_host();
                        Err(NodeFailure {
                            message: "the Lua helper stopped".to_owned(),
                            stops_run: true,
                        })
                    }
                };
            }
            let now = Instant::now();
            if now >= deadline {
                drop(guard);
                self.stop_host();
                return Err(NodeFailure {
                    message: "the Lua helper stopped".to_owned(),
                    stops_run: true,
                });
            }
            let (g, _) = self
                .lifecycle
                .1
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            guard = g;
        }
    }

    fn run_batch(
        &mut self,
        call: &NodeCall,
        starts: &AtomicUsize,
    ) -> Result<NodeRows, NodeFailure> {
        self.ensure_ready(starts)?;

        let mut writer = Writer::new();
        writer.i32(Command::RunNodes as i32);
        encode_node_call_into(&mut writer, call);
        let payload = writer.into_vec();

        type PendingReply = Arc<(Mutex<Option<Result<Event, HostError>>>, Condvar)>;
        let done: PendingReply = Arc::new((Mutex::new(None), Condvar::new()));
        let done_cb = Arc::clone(&done);
        let run_id = self.next_run;
        self.next_run += 1;

        let req_id = {
            let Some(host) = &self.host else {
                return Err(NodeFailure {
                    message: "the Lua helper stopped".to_owned(),
                    stops_run: true,
                });
            };
            host.request(
                run_id,
                &payload,
                Box::new(move |ev: Result<Event, HostError>| match ev {
                    Ok(event) if event.kind == kind::TERMINAL => {
                        let mut slot = done_cb.0.lock().unwrap_or_else(PoisonError::into_inner);
                        *slot = Some(Ok(event));
                        done_cb.1.notify_all();
                    }
                    Err(err) => {
                        let mut slot = done_cb.0.lock().unwrap_or_else(PoisonError::into_inner);
                        *slot = Some(Err(err));
                        done_cb.1.notify_all();
                    }
                    Ok(_) => {}
                }),
            )
        };

        let Ok(_req_id) = req_id else {
            self.stop_host();
            return Err(NodeFailure {
                message: "the Lua helper could not take the batch".to_owned(),
                stops_run: true,
            });
        };

        let deadline = Instant::now() + self.options.time_limit;
        let mut guard = done.0.lock().unwrap_or_else(PoisonError::into_inner);
        let finished = loop {
            if let Some(ev) = guard.take() {
                break Some(ev);
            }
            let now = Instant::now();
            if now >= deadline {
                let (g, _) = done
                    .1
                    .wait_timeout(guard, Duration::from_millis(50))
                    .unwrap_or_else(PoisonError::into_inner);
                guard = g;
                break guard.take();
            }
            let (g, _) = done
                .1
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            guard = g;
        };
        drop(guard);

        let Some(event_result) = finished else {
            self.stop_host();
            return Err(NodeFailure {
                message: format!(
                    "took longer than {} and was stopped",
                    seconds_text(self.options.time_limit)
                ),
                stops_run: true,
            });
        };

        match event_result {
            Err(_) => {
                self.stop_host();
                Err(NodeFailure {
                    message: "the Lua helper stopped".to_owned(),
                    stops_run: true,
                })
            }
            Ok(event) => match event.outcome {
                Outcome::Ok => decode_node_rows(&event.payload, &call.outputs).ok_or_else(|| {
                    self.stop_host();
                    NodeFailure {
                        message: "the Lua helper returned malformed rows".to_owned(),
                        stops_run: true,
                    }
                }),
                Outcome::Failed | Outcome::InvalidInput | Outcome::Unsupported => {
                    let message = String::from_utf8_lossy(&event.payload).into_owned();
                    Err(NodeFailure {
                        message: if message.is_empty() {
                            "Lua node failed".to_owned()
                        } else {
                            message
                        },
                        stops_run: false,
                    })
                }
                Outcome::Cancelled => {
                    self.stop_host();
                    Err(NodeFailure {
                        message: "cancelled".to_owned(),
                        stops_run: true,
                    })
                }
            },
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.stop_host();
    }
}

/// Runs Lua node batches in a dedicated `hikari-lua-helper` process with a per-batch time limit.
pub struct LuaNodeHelper {
    inner: Mutex<Inner>,
    starts: AtomicUsize,
    pid: Arc<AtomicU32>,
}

impl LuaNodeHelper {
    pub fn new(options: LuaNodeHelperOptions) -> Self {
        let pid = Arc::new(AtomicU32::new(0));
        Self {
            inner: Mutex::new(Inner {
                options,
                host: None,
                next_run: 1,
                lifecycle: Arc::new((Mutex::new(None), Condvar::new())),
                pid: Arc::clone(&pid),
            }),
            starts: AtomicUsize::new(0),
            pid,
        }
    }

    pub fn starts(&self) -> usize {
        self.starts.load(Ordering::Relaxed)
    }

    pub fn process_id(&self) -> u32 {
        self.pid.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop_host();
    }

    pub fn set_time_limit(&self, limit: Duration) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .options
            .time_limit = limit;
    }
}

impl LuaNodeExecutor for LuaNodeHelper {
    fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.run_batch(call, &self.starts)
    }
}

impl LuaNodePort for LuaNodeHelper {
    fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        LuaNodeExecutor::run(self, call)
    }
}
