#![forbid(unsafe_code)]

//! Host side of the HKRI helper process protocol.

mod core;

pub use crate::core::{Event, Handler, HostCore, HostError, HostEvent, Limits, State};

use hikari_helper_framing::{Decoder, Outcome, kind};
use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

const READ_CHUNK: usize = 1 << 16;
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type PrepareHook = Box<dyn FnOnce(&mut Command) + Send + 'static>;
type LifecycleHook = Arc<dyn Fn(HostEvent) + Send + Sync + 'static>;

struct Shared {
    core: HostCore,
    stopping: bool,
    write_closed: bool,
    writer_inflight: bool,
    lifecycle: Option<LifecycleHook>,
    process_id: u32,
    in_callback: usize,
    callback_thread: Option<ThreadId>,
}

struct HostInner {
    program: OsString,
    arguments: Vec<OsString>,
    prepare: Mutex<Option<PrepareHook>>,
    state: Mutex<Shared>,
    writer_ready: Condvar,
    state_changed: Condvar,
    callback_done: Condvar,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    stderr_thread: Mutex<Option<JoinHandle<()>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl HostInner {
    fn lock_state(&self) -> MutexGuard<'_, Shared> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn kill_and_reap(&self) {
        let mut child_guard = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut child) = child_guard.take() {
            let _ = child.kill();
            wait_child_bounded(&mut child, SHUTDOWN_WAIT);
            self.lock_state().process_id = 0;
        }
    }

    fn join_stderr(&self) {
        let handle = self
            .stderr_thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = handle
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
    }

    fn push_thread(&self, handle: JoinHandle<()>) {
        self.threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(handle);
    }

    fn join_all_threads(&self) {
        self.join_stderr();
        let handles =
            std::mem::take(&mut *self.threads.lock().unwrap_or_else(PoisonError::into_inner));
        let me = thread::current().id();
        for handle in handles {
            if handle.thread().id() != me {
                let _ = handle.join();
            }
        }
    }

    fn fail_now(&self, from_stop: bool) {
        let (was_live, handlers, lifecycle) = {
            let mut guard = self.lock_state();
            if !from_stop && guard.stopping {
                return;
            }
            if from_stop {
                guard.stopping = true;
                guard.write_closed = true;
                guard.core.clear_outgoing();
                self.writer_ready.notify_all();
                self.state_changed.notify_all();
            }
            let me = thread::current().id();
            while guard.in_callback > 0 && guard.callback_thread != Some(me) {
                guard = self
                    .callback_done
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            drop(guard);
            if from_stop {
                self.kill_and_reap();
            } else {
                let mut child_guard = self.child.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(mut child) = child_guard.take() {
                    wait_child_bounded(&mut child, SHUTDOWN_WAIT);
                }
            }
            self.join_stderr();
            let mut guard = self.lock_state();
            guard.process_id = 0;
            guard.write_closed = true;
            let (was_live, handlers) = guard.core.fail();
            let lifecycle = if was_live {
                guard.lifecycle.clone()
            } else {
                None
            };
            self.writer_ready.notify_all();
            self.state_changed.notify_all();
            (was_live, handlers, lifecycle)
        };

        for mut handler in handlers {
            handler(Err(HostError::HelperLost));
        }
        if was_live && let Some(cb) = lifecycle {
            cb(HostEvent::Lost);
        }
    }

    fn shutdown_on_drop(&self) {
        {
            let mut guard = self.lock_state();
            guard.lifecycle = None;
            guard.stopping = true;
            guard.write_closed = true;
            self.writer_ready.notify_all();
            self.state_changed.notify_all();
        }
        {
            let mut child_guard = self.child.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(mut child) = child_guard.take() {
                if !wait_child_bounded(&mut child, SHUTDOWN_WAIT) {
                    let _ = child.kill();
                    let _ = wait_child_bounded(&mut child, SHUTDOWN_WAIT);
                }
                self.lock_state().process_id = 0;
            }
        }
        self.join_all_threads();
    }
}

fn wait_child_bounded(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return true,
            Ok(None) => {
                if Instant::now() >= deadline {
                    return false;
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn run_writer(inner: Arc<HostInner>) {
    loop {
        let (bytes, close_after, closed) = {
            let mut guard = inner.lock_state();
            guard.writer_inflight = false;
            while !guard.core.has_outgoing() && !guard.write_closed {
                guard = inner
                    .writer_ready
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            let (bytes, close_after) = guard.core.take_outgoing();
            if !bytes.is_empty() {
                guard.writer_inflight = true;
            }
            (bytes, close_after, guard.write_closed)
        };
        if !bytes.is_empty() {
            let mut stdin_guard = inner.stdin.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(stdin) = stdin_guard.as_mut() else {
                break;
            };
            if stdin.write_all(&bytes).is_err() || stdin.flush().is_err() {
                let _ = stdin_guard.take();
                break;
            }
        }
        if close_after || closed {
            let _ = inner
                .stdin
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            break;
        }
    }
}

fn run_stderr(inner: Arc<HostInner>, mut stderr: ChildStderr) {
    let mut buf = vec![0u8; READ_CHUNK];
    loop {
        match stderr.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => inner.lock_state().core.push_diagnostics(&buf[..n]),
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn run_stdout(inner: Arc<HostInner>, mut stdout: ChildStdout) {
    let mut decoder = Decoder::new();
    let mut buf = vec![0u8; READ_CHUNK];
    loop {
        let n = match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if inner.lock_state().stopping {
            return;
        }
        decoder.feed(&buf[..n]);
        while let Some(frame) = decoder.take_frame() {
            let header = frame.header;
            let payload = decoder.payload(&frame);
            let (action, lifecycle) = {
                let mut guard = inner.lock_state();
                if guard.stopping {
                    return;
                }
                let action = guard.core.on_frame(header, payload);
                let lifecycle = match &action {
                    crate::core::FrameAction::Lifecycle(_, _) => guard.lifecycle.clone(),
                    _ => None,
                };
                if matches!(
                    action,
                    crate::core::FrameAction::NonTerminal { .. }
                        | crate::core::FrameAction::Terminal { .. }
                ) {
                    guard.in_callback += 1;
                    guard.callback_thread = Some(thread::current().id());
                }
                if guard.core.has_outgoing() {
                    inner.writer_ready.notify_all();
                }
                if matches!(action, crate::core::FrameAction::Lifecycle(_, _)) {
                    inner.state_changed.notify_all();
                }
                (action, lifecycle)
            };

            match action {
                crate::core::FrameAction::None => {}
                crate::core::FrameAction::Lifecycle(ev, refused) => {
                    if let Some(cb) = lifecycle {
                        cb(ev);
                    }
                    if refused {
                        return;
                    }
                }
                crate::core::FrameAction::NonTerminal {
                    request,
                    mut handler,
                    event,
                } => {
                    handler(Ok(event));
                    let leftover = {
                        let mut guard = inner.lock_state();
                        guard.in_callback -= 1;
                        if guard.in_callback == 0 {
                            guard.callback_thread = None;
                            inner.callback_done.notify_all();
                        }
                        guard.core.return_handler(request, handler)
                    };
                    if let Some(mut orphaned) = leftover {
                        orphaned(Err(HostError::HelperLost));
                    }
                }
                crate::core::FrameAction::Terminal { mut handler, event } => {
                    handler(Ok(event));
                    let mut guard = inner.lock_state();
                    guard.in_callback -= 1;
                    if guard.in_callback == 0 {
                        guard.callback_thread = None;
                        inner.callback_done.notify_all();
                    }
                }
            }
        }
        if decoder.failed() {
            inner.kill_and_reap();
            inner.fail_now(false);
            return;
        }
    }
    inner.fail_now(false);
}

fn run_handshake_watchdog(inner: Arc<HostInner>, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let timed_out = {
        let mut guard = inner.lock_state();
        loop {
            if guard.core.state() != State::Starting || guard.stopping {
                break false;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break true;
            };
            let (next, _) = inner
                .state_changed
                .wait_timeout(guard, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            guard = next;
        }
    };
    if timed_out {
        inner.fail_now(true);
    }
}

/// Cloneable handle to a running [`HelperHost`] safe to capture inside callbacks.
#[derive(Clone)]
pub struct HelperHandle {
    inner: Arc<HostInner>,
}

impl HelperHandle {
    pub fn state(&self) -> State {
        self.inner.lock_state().core.state()
    }

    pub fn session(&self) -> u64 {
        self.inner.lock_state().core.session()
    }

    pub fn helper_name(&self) -> String {
        self.inner.lock_state().core.helper_name().to_owned()
    }

    pub fn request(
        &self,
        run: u64,
        payload: &[u8],
        handler: impl FnMut(Result<Event, HostError>) + Send + 'static,
    ) -> Result<u64, HostError> {
        self.send(kind::REQUEST, run, payload, Box::new(handler))
    }

    pub fn push(
        &self,
        run: u64,
        payload: &[u8],
        handler: impl FnMut(Result<Event, HostError>) + Send + 'static,
    ) -> Result<u64, HostError> {
        self.send(kind::EVENT, run, payload, Box::new(handler))
    }

    fn send(
        &self,
        frame_kind: u16,
        run: u64,
        payload: &[u8],
        handler: Handler,
    ) -> Result<u64, HostError> {
        let (id, direct) = {
            let mut guard = self.inner.lock_state();
            let was_empty = !guard.core.has_outgoing();
            let id = guard.core.send(frame_kind, run, payload, handler)?;
            let direct = if was_empty
                && !guard.writer_inflight
                && payload.len() <= 4096
                && !guard.write_closed
            {
                if let Ok(stdin_guard) = self.inner.stdin.try_lock() {
                    if stdin_guard.is_some() {
                        let (bytes, close_after) = guard.core.take_outgoing();
                        Some((stdin_guard, bytes, close_after))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            (id, direct)
        };
        if let Some((mut stdin_guard, bytes, close_after)) = direct {
            if let Some(stdin) = stdin_guard.as_mut()
                && (stdin.write_all(&bytes).is_err() || stdin.flush().is_err())
            {
                let _ = stdin_guard.take();
            }
            if close_after {
                let _ = stdin_guard.take();
            }
            return Ok(id);
        }
        self.inner.writer_ready.notify_all();
        Ok(id)
    }

    pub fn cancel(&self, request: u64) {
        let mut guard = self.inner.lock_state();
        if guard.core.cancel(request) {
            self.inner.writer_ready.notify_all();
        }
    }

    pub fn answer(&self, request: u64, call: u64, outcome: Outcome, payload: &[u8]) -> bool {
        let direct = {
            let mut guard = self.inner.lock_state();
            let was_empty = !guard.core.has_outgoing();
            let ok = guard.core.answer(request, call, outcome, payload);
            if !ok {
                return false;
            }
            if was_empty && !guard.writer_inflight && payload.len() <= 1024 && !guard.write_closed {
                if let Ok(stdin_guard) = self.inner.stdin.try_lock() {
                    if stdin_guard.is_some() {
                        let (bytes, close_after) = guard.core.take_outgoing();
                        Some((stdin_guard, bytes, close_after))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((mut stdin_guard, bytes, close_after)) = direct {
            if let Some(stdin) = stdin_guard.as_mut()
                && (stdin.write_all(&bytes).is_err() || stdin.flush().is_err())
            {
                let _ = stdin_guard.take();
            }
            if close_after {
                let _ = stdin_guard.take();
            }
            return true;
        }
        self.inner.writer_ready.notify_all();
        true
    }

    pub fn stop(&self) {
        self.inner.fail_now(true);
    }

    pub fn rejected_frames(&self) -> usize {
        self.inner.lock_state().core.rejected_frames()
    }

    pub fn outstanding(&self) -> usize {
        self.inner.lock_state().core.outstanding()
    }

    pub fn diagnostics(&self) -> Vec<u8> {
        self.inner.lock_state().core.diagnostics().to_vec()
    }

    pub fn dropped_diagnostic_bytes(&self) -> usize {
        self.inner.lock_state().core.dropped_diagnostic_bytes()
    }

    pub fn process_id(&self) -> u32 {
        self.inner.lock_state().process_id
    }
}

/// Owns a helper child process speaking the HKRI protocol over stdin/stdout and diagnostics over stderr.
pub struct HelperHost {
    inner: Arc<HostInner>,
}

impl HelperHost {
    pub fn new(
        program: impl Into<OsString>,
        arguments: impl IntoIterator<Item = impl Into<OsString>>,
        protocol_version: u16,
        limits: Limits,
    ) -> Self {
        Self {
            inner: Arc::new(HostInner {
                program: program.into(),
                arguments: arguments.into_iter().map(Into::into).collect(),
                prepare: Mutex::new(None),
                state: Mutex::new(Shared {
                    core: HostCore::new(protocol_version, limits),
                    stopping: false,
                    write_closed: false,
                    writer_inflight: false,
                    lifecycle: None,
                    process_id: 0,
                    in_callback: 0,
                    callback_thread: None,
                }),
                writer_ready: Condvar::new(),
                state_changed: Condvar::new(),
                callback_done: Condvar::new(),
                stdin: Mutex::new(None),
                child: Mutex::new(None),
                stderr_thread: Mutex::new(None),
                threads: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn with_prepare(self, prepare: impl FnOnce(&mut Command) + Send + 'static) -> Self {
        *self
            .inner
            .prepare
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Box::new(prepare));
        self
    }

    pub fn with_lifecycle(self, hook: impl Fn(HostEvent) + Send + Sync + 'static) -> Self {
        self.inner.lock_state().lifecycle = Some(Arc::new(hook));
        self
    }

    pub fn handle(&self) -> HelperHandle {
        HelperHandle {
            inner: Arc::clone(&self.inner),
        }
    }

    pub fn start(&self) {
        let timeout = {
            let mut guard = self.inner.lock_state();
            if !guard.core.begin_start() {
                return;
            }
            guard.core.limits().handshake_timeout
        };

        let mut command = Command::new(&self.inner.program);
        hikari_tool_process::without_console(&mut command)
            .args(&self.inner.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        if let Some(prepare) = self
            .inner
            .prepare
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            prepare(&mut command);
        }

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => {
                let lifecycle = {
                    let mut guard = self.inner.lock_state();
                    let (was_live, _) = guard.core.fail();
                    if was_live {
                        guard.lifecycle.clone()
                    } else {
                        None
                    }
                };
                if let Some(cb) = lifecycle {
                    let handle = thread::spawn(move || cb(HostEvent::Lost));
                    self.inner.push_thread(handle);
                }
                return;
            }
        };

        let pid = child.id();
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        *self
            .inner
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(child);
        self.inner.lock_state().process_id = pid;

        let stderr_inner = Arc::clone(&self.inner);
        *self
            .inner
            .stderr_thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            Some(thread::spawn(move || run_stderr(stderr_inner, stderr)));

        *self
            .inner
            .stdin
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(stdin);
        let writer_inner = Arc::clone(&self.inner);
        self.inner
            .push_thread(thread::spawn(move || run_writer(writer_inner)));

        let stdout_inner = Arc::clone(&self.inner);
        self.inner
            .push_thread(thread::spawn(move || run_stdout(stdout_inner, stdout)));

        let watchdog_inner = Arc::clone(&self.inner);
        self.inner.push_thread(thread::spawn(move || {
            run_handshake_watchdog(watchdog_inner, timeout)
        }));
    }

    pub fn state(&self) -> State {
        self.handle().state()
    }

    pub fn session(&self) -> u64 {
        self.handle().session()
    }

    pub fn helper_name(&self) -> String {
        self.handle().helper_name()
    }

    pub fn request(
        &self,
        run: u64,
        payload: &[u8],
        handler: impl FnMut(Result<Event, HostError>) + Send + 'static,
    ) -> Result<u64, HostError> {
        self.handle().request(run, payload, handler)
    }

    pub fn push(
        &self,
        run: u64,
        payload: &[u8],
        handler: impl FnMut(Result<Event, HostError>) + Send + 'static,
    ) -> Result<u64, HostError> {
        self.handle().push(run, payload, handler)
    }

    pub fn cancel(&self, request: u64) {
        self.handle().cancel(request);
    }

    pub fn answer(&self, request: u64, call: u64, outcome: Outcome, payload: &[u8]) -> bool {
        self.handle().answer(request, call, outcome, payload)
    }

    pub fn stop(&self) {
        self.handle().stop();
    }

    pub fn rejected_frames(&self) -> usize {
        self.handle().rejected_frames()
    }

    pub fn outstanding(&self) -> usize {
        self.handle().outstanding()
    }

    pub fn diagnostics(&self) -> Vec<u8> {
        self.handle().diagnostics()
    }

    pub fn dropped_diagnostic_bytes(&self) -> usize {
        self.handle().dropped_diagnostic_bytes()
    }

    pub fn process_id(&self) -> u32 {
        self.handle().process_id()
    }
}

impl Drop for HelperHost {
    fn drop(&mut self) {
        self.inner.shutdown_on_drop();
    }
}
