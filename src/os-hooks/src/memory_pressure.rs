use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

pub const MIN_PSI_WINDOW_US: u64 = 500_000;
pub const MAX_PSI_WINDOW_US: u64 = 10_000_000;

/// Severity of an OS memory pressure notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemoryPressureLevel {
    Warning,
    Critical,
}

/// Linux PSI stall scope for `/proc/pressure/memory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PsiKind {
    Some,
    Full,
}

/// Threshold written to Linux `/proc/pressure/memory` (`<kind> <stall_us> <window_us>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PsiTrigger {
    pub kind: PsiKind,
    pub stall_us: u64,
    pub window_us: u64,
}

impl PsiTrigger {
    pub const fn new(kind: PsiKind, stall_us: u64, window_us: u64) -> Self {
        Self {
            kind,
            stall_us,
            window_us,
        }
    }

    pub fn validate(self) -> Result<Self, MemoryPressureError> {
        if self.window_us < MIN_PSI_WINDOW_US
            || self.window_us > MAX_PSI_WINDOW_US
            || self.stall_us == 0
            || self.stall_us > self.window_us
        {
            return Err(MemoryPressureError::InvalidTrigger);
        }
        Ok(self)
    }

    /// Formats the trigger string expected by Linux's PSI `write(2)` interface, including the NUL terminator.
    pub fn format_kernel_trigger(self) -> Result<String, MemoryPressureError> {
        let valid = self.validate()?;
        let label = match valid.kind {
            PsiKind::Some => "some",
            PsiKind::Full => "full",
        };
        Ok(format!("{label} {} {}\0", valid.stall_us, valid.window_us))
    }
}

/// One parsed `some` or `full` row from `/proc/pressure/memory`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PsiMetrics {
    pub avg10: f64,
    pub avg60: f64,
    pub avg300: f64,
    pub total_us: u64,
}

/// Parsed snapshot of Linux `/proc/pressure/memory`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PsiReading {
    pub some: PsiMetrics,
    pub full: Option<PsiMetrics>,
}

/// Failure modes for memory pressure configuration, parsing, or OS watcher initialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressureError {
    InvalidTrigger,
    MalformedPsi,
    Unavailable,
}

/// Configuration for [`MemoryPressureWatcher`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPressureConfig {
    pub warning_trigger: PsiTrigger,
    pub critical_trigger: Option<PsiTrigger>,
    pub cooldown: Duration,
}

impl Default for MemoryPressureConfig {
    fn default() -> Self {
        Self {
            warning_trigger: PsiTrigger::new(PsiKind::Some, 100_000, 1_000_000),
            critical_trigger: Some(PsiTrigger::new(PsiKind::Full, 100_000, 1_000_000)),
            cooldown: Duration::from_secs(5),
        }
    }
}

/// Parses the text of Linux `/proc/pressure/memory`.
pub fn parse_psi_memory(contents: &str) -> Result<PsiReading, MemoryPressureError> {
    let mut some = None;
    let mut full = None;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("some ") {
            some = Some(parse_psi_metrics(rest)?);
        } else if let Some(rest) = line.strip_prefix("full ") {
            full = Some(parse_psi_metrics(rest)?);
        }
    }
    Ok(PsiReading {
        some: some.ok_or(MemoryPressureError::MalformedPsi)?,
        full,
    })
}

fn parse_psi_metrics(fields: &str) -> Result<PsiMetrics, MemoryPressureError> {
    let mut avg10 = None;
    let mut avg60 = None;
    let mut avg300 = None;
    let mut total_us = None;
    for token in fields.split_whitespace() {
        let (key, value) = token
            .split_once('=')
            .ok_or(MemoryPressureError::MalformedPsi)?;
        match key {
            "avg10" => avg10 = Some(parse_non_negative_f64(value)?),
            "avg60" => avg60 = Some(parse_non_negative_f64(value)?),
            "avg300" => avg300 = Some(parse_non_negative_f64(value)?),
            "total" => {
                total_us = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| MemoryPressureError::MalformedPsi)?,
                );
            }
            _ => {}
        }
    }
    Ok(PsiMetrics {
        avg10: avg10.ok_or(MemoryPressureError::MalformedPsi)?,
        avg60: avg60.ok_or(MemoryPressureError::MalformedPsi)?,
        avg300: avg300.ok_or(MemoryPressureError::MalformedPsi)?,
        total_us: total_us.ok_or(MemoryPressureError::MalformedPsi)?,
    })
}

fn parse_non_negative_f64(value: &str) -> Result<f64, MemoryPressureError> {
    let parsed = value
        .parse::<f64>()
        .map_err(|_| MemoryPressureError::MalformedPsi)?;
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(MemoryPressureError::MalformedPsi);
    }
    Ok(parsed)
}

/// Classifies a [`PsiReading`] against `avg10` stall percentage thresholds.
pub fn classify_psi_reading(
    reading: &PsiReading,
    warning_some_avg10: f64,
    critical_full_avg10: f64,
) -> Option<MemoryPressureLevel> {
    if let Some(full) = reading.full
        && full.avg10 >= critical_full_avg10
    {
        return Some(MemoryPressureLevel::Critical);
    }
    if reading.some.avg10 >= warning_some_avg10 {
        return Some(MemoryPressureLevel::Warning);
    }
    None
}

type PressureCallback = Box<dyn FnMut(MemoryPressureLevel) + Send + 'static>;

/// Background OS memory pressure watcher that shuts down deterministically on drop.
pub struct MemoryPressureWatcher {
    inner: Option<sys::PlatformWatcher>,
}

impl MemoryPressureWatcher {
    /// Starts watching OS memory pressure, returning a graceful no-op watcher when unsupported.
    pub fn start(
        config: MemoryPressureConfig,
        on_pressure: impl FnMut(MemoryPressureLevel) + Send + 'static,
    ) -> Self {
        Self::try_start(config, on_pressure).unwrap_or_else(|_| Self::inactive())
    }

    /// Starts watching OS memory pressure, failing if the trigger config is invalid or the OS lacks support.
    pub fn try_start(
        config: MemoryPressureConfig,
        on_pressure: impl FnMut(MemoryPressureLevel) + Send + 'static,
    ) -> Result<Self, MemoryPressureError> {
        config.warning_trigger.validate()?;
        if let Some(critical) = config.critical_trigger {
            critical.validate()?;
        }
        let inner = sys::PlatformWatcher::start(config, Box::new(on_pressure))?;
        Ok(Self { inner: Some(inner) })
    }

    /// Starts watching OS memory pressure and delivers events over a channel.
    pub fn channel(config: MemoryPressureConfig) -> (Self, Receiver<MemoryPressureLevel>) {
        let (tx, rx) = mpsc::channel();
        let watcher = Self::start(config, move |level| {
            let _ = tx.send(level);
        });
        (watcher, rx)
    }

    /// Returns an inactive no-op watcher handle.
    pub fn inactive() -> Self {
        Self { inner: None }
    }

    /// Whether the underlying OS pressure listener is currently active.
    pub fn is_active(&self) -> bool {
        self.inner.is_some()
    }

    /// Stops the background watcher and waits for its thread or dispatch source to finish.
    pub fn stop(&mut self) {
        if let Some(mut inner) = self.inner.take() {
            inner.stop();
        }
    }
}

impl Drop for MemoryPressureWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::{MemoryPressureConfig, MemoryPressureError, MemoryPressureLevel, PressureCallback};
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    const PSI_MEMORY_PATH: &str = "/proc/pressure/memory";
    const TOKEN_STOP: u64 = 0;
    const TOKEN_WARNING: u64 = 1;
    const TOKEN_CRITICAL: u64 = 2;

    pub(super) struct PlatformWatcher {
        stop_fd: OwnedFd,
        thread: Option<JoinHandle<()>>,
    }

    impl PlatformWatcher {
        pub(super) fn start(
            config: MemoryPressureConfig,
            on_pressure: PressureCallback,
        ) -> Result<Self, MemoryPressureError> {
            Self::start_at_path(PSI_MEMORY_PATH, config, on_pressure)
        }

        pub(super) fn start_at_path(
            path: &str,
            config: MemoryPressureConfig,
            on_pressure: PressureCallback,
        ) -> Result<Self, MemoryPressureError> {
            let warn_trigger = config.warning_trigger.format_kernel_trigger()?;
            let warn_fd = open_and_register_psi(path, &warn_trigger)?;
            let crit_fd = match config.critical_trigger {
                Some(trigger) => {
                    let text = trigger.format_kernel_trigger()?;
                    open_and_register_psi(path, &text).ok()
                }
                None => None,
            };
            Self::start_with_fds(warn_fd, crit_fd, config.cooldown, on_pressure)
        }

        fn start_with_fds(
            warn_fd: OwnedFd,
            crit_fd: Option<OwnedFd>,
            cooldown: Duration,
            mut on_pressure: PressureCallback,
        ) -> Result<Self, MemoryPressureError> {
            // SAFETY: `epoll_create1` with `EPOLL_CLOEXEC` creates a new epoll file descriptor or returns -1.
            let ep_raw = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
            if ep_raw < 0 {
                return Err(MemoryPressureError::Unavailable);
            }
            // SAFETY: `ep_raw` is a newly created valid fd owned exclusively by `epfd`.
            let epfd = unsafe { OwnedFd::from_raw_fd(ep_raw) };

            // SAFETY: `eventfd` creates a new non-blocking close-on-exec eventfd or returns -1.
            let stop_raw = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
            if stop_raw < 0 {
                return Err(MemoryPressureError::Unavailable);
            }
            // SAFETY: `stop_raw` is a newly created valid fd owned exclusively by `stop_fd`.
            let stop_fd = unsafe { OwnedFd::from_raw_fd(stop_raw) };

            add_epoll(
                epfd.as_raw_fd(),
                stop_fd.as_raw_fd(),
                libc::EPOLLIN as u32,
                TOKEN_STOP,
            )?;
            add_epoll(
                epfd.as_raw_fd(),
                warn_fd.as_raw_fd(),
                libc::EPOLLPRI as u32,
                TOKEN_WARNING,
            )?;
            let crit_fd = crit_fd.filter(|cfd| {
                add_epoll(
                    epfd.as_raw_fd(),
                    cfd.as_raw_fd(),
                    libc::EPOLLPRI as u32,
                    TOKEN_CRITICAL,
                )
                .is_ok()
            });

            let thread = thread::Builder::new()
                .name("hikari-mem-pressure".to_owned())
                .spawn(move || {
                    let mut warn_fd = Some(warn_fd);
                    let mut crit_fd = crit_fd;
                    let mut events = [libc::epoll_event { events: 0, u64: 0 }; 4];
                    let mut last_fired: Option<Instant> = None;
                    let err_mask = (libc::EPOLLERR | libc::EPOLLHUP) as u32;
                    let pri_mask = libc::EPOLLPRI as u32;
                    loop {
                        if warn_fd.is_none() && crit_fd.is_none() {
                            break;
                        }
                        // SAFETY: `epfd` is open and `events` points to 4 writable `epoll_event` entries.
                        let ready = unsafe {
                            libc::epoll_wait(epfd.as_raw_fd(), events.as_mut_ptr(), 4, -1)
                        };
                        if ready < 0 {
                            let err = std::io::Error::last_os_error();
                            if err.kind() == std::io::ErrorKind::Interrupted {
                                continue;
                            }
                            break;
                        }
                        let mut stop_now = false;
                        let mut level: Option<MemoryPressureLevel> = None;
                        for ev in &events[..ready as usize] {
                            let flags = ev.events;
                            match ev.u64 {
                                TOKEN_STOP => stop_now = true,
                                TOKEN_CRITICAL => {
                                    if (flags & err_mask) != 0 {
                                        if let Some(fd) = crit_fd.take() {
                                            del_epoll(epfd.as_raw_fd(), fd.as_raw_fd());
                                        }
                                    } else if (flags & pri_mask) != 0 {
                                        level = Some(MemoryPressureLevel::Critical);
                                    }
                                }
                                TOKEN_WARNING => {
                                    if (flags & err_mask) != 0 {
                                        if let Some(fd) = warn_fd.take() {
                                            del_epoll(epfd.as_raw_fd(), fd.as_raw_fd());
                                        }
                                    } else if (flags & pri_mask) != 0 {
                                        level = Some(level.unwrap_or(MemoryPressureLevel::Warning));
                                    }
                                }
                                _ => {}
                            }
                        }
                        if stop_now {
                            break;
                        }
                        if let Some(lvl) = level {
                            let now = Instant::now();
                            let cooled = last_fired
                                .is_none_or(|prev| now.saturating_duration_since(prev) >= cooldown);
                            if cooled || lvl == MemoryPressureLevel::Critical {
                                last_fired = Some(now);
                                on_pressure(lvl);
                            }
                        }
                    }
                })
                .map_err(|_| MemoryPressureError::Unavailable)?;

            Ok(Self {
                stop_fd,
                thread: Some(thread),
            })
        }

        pub(super) fn stop(&mut self) {
            if let Some(handle) = self.thread.take() {
                let one: u64 = 1;
                // SAFETY: `stop_fd` is a valid eventfd and `&one` points to an 8-byte buffer.
                unsafe {
                    let _ = libc::write(
                        self.stop_fd.as_raw_fd(),
                        (&one as *const u64).cast(),
                        std::mem::size_of::<u64>(),
                    );
                }
                let _ = handle.join();
            }
        }
    }

    impl Drop for PlatformWatcher {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn open_and_register_psi(path: &str, trigger: &str) -> Result<OwnedFd, MemoryPressureError> {
        let c_path = CString::new(path).map_err(|_| MemoryPressureError::Unavailable)?;
        // SAFETY: `c_path` is a valid NUL-terminated string passed to `open(2)`.
        let raw = unsafe {
            libc::open(
                c_path.as_ptr(),
                libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if raw < 0 {
            return Err(MemoryPressureError::Unavailable);
        }
        // SAFETY: `raw` is a newly opened fd owned exclusively by `fd`.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let bytes = trigger.as_bytes();
        // SAFETY: `fd` is open for writing and `bytes` is a valid initialized slice.
        let written = unsafe { libc::write(fd.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
        if written < 0 || written as usize != bytes.len() {
            return Err(MemoryPressureError::Unavailable);
        }
        Ok(fd)
    }

    fn add_epoll(epfd: RawFd, fd: RawFd, mask: u32, token: u64) -> Result<(), MemoryPressureError> {
        let mut ev = libc::epoll_event {
            events: mask,
            u64: token,
        };
        // SAFETY: `epfd` and `fd` are open descriptors and `&mut ev` points to a valid `epoll_event`.
        let rc = unsafe { libc::epoll_ctl(epfd, libc::EPOLL_CTL_ADD, fd, &mut ev) };
        if rc < 0 {
            return Err(MemoryPressureError::Unavailable);
        }
        Ok(())
    }

    fn del_epoll(epfd: RawFd, fd: RawFd) {
        // SAFETY: `epfd` and `fd` are open descriptors and Linux ignores the event pointer for `EPOLL_CTL_DEL`.
        unsafe {
            let _ = libc::epoll_ctl(epfd, libc::EPOLL_CTL_DEL, fd, std::ptr::null_mut());
        }
    }

    #[cfg(test)]
    pub(super) fn try_open_missing_path() -> Result<PlatformWatcher, MemoryPressureError> {
        PlatformWatcher::start_at_path(
            "/proc/pressure/nonexistent_hikari_psi_test",
            MemoryPressureConfig::default(),
            Box::new(|_| {}),
        )
    }

    #[cfg(test)]
    pub(super) fn start_with_closed_pipes(
        on_pressure: PressureCallback,
    ) -> Result<PlatformWatcher, MemoryPressureError> {
        fn closed_pipe_read_end() -> Result<OwnedFd, MemoryPressureError> {
            let mut fds = [-1i32; 2];
            // SAFETY: `fds` is a writable 2-element array for `pipe2`.
            if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } < 0 {
                return Err(MemoryPressureError::Unavailable);
            }
            // SAFETY: Both descriptors were created by `pipe2` and are owned exclusively here.
            let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
            // SAFETY: `fds[1]` is the write end created by `pipe2`, dropped immediately to trigger `EPOLLHUP`.
            let _write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
            Ok(read_fd)
        }

        let warn_fd = closed_pipe_read_end()?;
        let crit_fd = closed_pipe_read_end()?;
        PlatformWatcher::start_with_fds(warn_fd, Some(crit_fd), Duration::ZERO, on_pressure)
    }
}

#[cfg(windows)]
mod sys {
    use super::{MemoryPressureConfig, MemoryPressureError, MemoryPressureLevel, PressureCallback};
    use std::ptr;
    use std::thread::{self, JoinHandle};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Memory::{
        CreateMemoryResourceNotification, LowMemoryResourceNotification,
        QueryMemoryResourceNotification,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    };

    struct OwnedHandle(HANDLE);

    // SAFETY: Win32 memory resource notification and event handles are safe to share/close across threads.
    unsafe impl Send for OwnedHandle {}

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is a valid Win32 handle owned exclusively by this wrapper.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    pub(super) struct PlatformWatcher {
        stop_event: HANDLE,
        thread: Option<JoinHandle<()>>,
        _stop_guard: OwnedHandle,
    }

    // SAFETY: `stop_event` is an immutable Win32 event handle signaled only via `SetEvent` before join.
    unsafe impl Send for PlatformWatcher {}

    impl PlatformWatcher {
        pub(super) fn start(
            config: MemoryPressureConfig,
            mut on_pressure: PressureCallback,
        ) -> Result<Self, MemoryPressureError> {
            // SAFETY: `CreateMemoryResourceNotification` takes a valid notification enum value.
            let mem_raw =
                unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) };
            if mem_raw.is_null() {
                return Err(MemoryPressureError::Unavailable);
            }
            let mem_handle = OwnedHandle(mem_raw);

            // SAFETY: `CreateEventW` with null security/name creates an anonymous manual-reset event.
            let stop_raw = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
            if stop_raw.is_null() {
                return Err(MemoryPressureError::Unavailable);
            }
            let stop_guard = OwnedHandle(stop_raw);
            let stop_for_thread = stop_raw as usize;
            let cooldown_ms = config.cooldown.as_millis().min((u32::MAX - 1) as u128) as u32;

            let thread = thread::Builder::new()
                .name("hikari-mem-pressure".to_owned())
                .spawn(move || {
                    let _keep_mem = mem_handle;
                    let handles = [stop_for_thread as HANDLE, _keep_mem.0];
                    loop {
                        // SAFETY: Both handles remain live until after this thread exits and joins.
                        let waited =
                            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                        if waited == WAIT_OBJECT_0 {
                            break;
                        }
                        if waited == WAIT_OBJECT_0 + 1 {
                            let mut is_low: i32 = 0;
                            // SAFETY: `_keep_mem.0` is a valid memory notification handle and `&mut is_low` is writable.
                            let ok = unsafe {
                                QueryMemoryResourceNotification(_keep_mem.0, &mut is_low)
                            };
                            if ok != 0 && is_low != 0 {
                                on_pressure(MemoryPressureLevel::Warning);
                            }
                            if cooldown_ms > 0 {
                                // SAFETY: `handles[0]` is the valid manual-reset stop event.
                                let stop_wait =
                                    unsafe { WaitForSingleObject(handles[0], cooldown_ms) };
                                if stop_wait == WAIT_OBJECT_0 {
                                    break;
                                }
                            }
                        } else {
                            break;
                        }
                    }
                })
                .map_err(|_| MemoryPressureError::Unavailable)?;

            Ok(Self {
                stop_event: stop_raw,
                thread: Some(thread),
                _stop_guard: stop_guard,
            })
        }

        pub(super) fn stop(&mut self) {
            if let Some(handle) = self.thread.take() {
                if !self.stop_event.is_null() {
                    // SAFETY: `stop_event` remains valid while `_stop_guard` is alive.
                    unsafe {
                        let _ = SetEvent(self.stop_event);
                    }
                }
                let _ = handle.join();
            }
        }
    }

    impl Drop for PlatformWatcher {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{MemoryPressureConfig, MemoryPressureError, MemoryPressureLevel, PressureCallback};
    use std::ffi::c_void;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    const DISPATCH_MEMORYPRESSURE_WARN: usize = 0x02;
    const DISPATCH_MEMORYPRESSURE_CRITICAL: usize = 0x04;
    const DISPATCH_QUEUE_PRIORITY_DEFAULT: isize = 0;

    #[repr(C)]
    struct DispatchObject {
        _private: [u8; 0],
    }

    type DispatchQueueT = *mut DispatchObject;
    type DispatchSourceT = *mut DispatchObject;
    type DispatchSourceTypeT = *const c_void;
    type DispatchFunctionT = extern "C" fn(*mut c_void);

    unsafe extern "C" {
        static _dispatch_source_type_memorypressure: c_void;
        fn dispatch_get_global_queue(identifier: isize, flags: usize) -> DispatchQueueT;
        fn dispatch_source_create(
            source_type: DispatchSourceTypeT,
            handle: usize,
            mask: usize,
            queue: DispatchQueueT,
        ) -> DispatchSourceT;
        fn dispatch_source_get_data(source: DispatchSourceT) -> usize;
        fn dispatch_set_context(object: *mut DispatchObject, context: *mut c_void);
        fn dispatch_source_set_event_handler_f(source: DispatchSourceT, handler: DispatchFunctionT);
        fn dispatch_source_set_cancel_handler_f(
            source: DispatchSourceT,
            handler: DispatchFunctionT,
        );
        fn dispatch_resume(object: *mut DispatchObject);
        fn dispatch_source_cancel(source: DispatchSourceT);
        fn dispatch_release(object: *mut DispatchObject);
    }

    struct CallbackContext {
        source: DispatchSourceT,
        cooldown: Duration,
        last_fired: Mutex<Option<Instant>>,
        callback: Mutex<PressureCallback>,
        cancelled: (Mutex<bool>, Condvar),
    }

    // SAFETY: `source` is an immutable libdispatch source pointer only read while active; mutable fields are mutex-guarded.
    unsafe impl Send for CallbackContext {}
    // SAFETY: `source` is read-only after creation and all mutable state in `CallbackContext` is mutex-guarded.
    unsafe impl Sync for CallbackContext {}

    extern "C" fn on_event(ctx: *mut c_void) {
        // SAFETY: `ctx` is a live `Arc<CallbackContext>` ref held by the dispatch source until `on_cancel` runs.
        let ctx = unsafe { &*(ctx as *const CallbackContext) };
        // SAFETY: `ctx.source` is the active dispatch source invoking this handler.
        let flags = unsafe { dispatch_source_get_data(ctx.source) };
        let level = if (flags & DISPATCH_MEMORYPRESSURE_CRITICAL) != 0 {
            MemoryPressureLevel::Critical
        } else if (flags & DISPATCH_MEMORYPRESSURE_WARN) != 0 {
            MemoryPressureLevel::Warning
        } else {
            return;
        };
        let now = Instant::now();
        let mut last = ctx.last_fired.lock().unwrap_or_else(|e| e.into_inner());
        let cooled = last.is_none_or(|prev| now.saturating_duration_since(prev) >= ctx.cooldown);
        if !cooled && level != MemoryPressureLevel::Critical {
            return;
        }
        *last = Some(now);
        drop(last);
        let mut cb = ctx.callback.lock().unwrap_or_else(|e| e.into_inner());
        cb(level);
    }

    extern "C" fn on_cancel(ctx: *mut c_void) {
        // SAFETY: `ctx` is the owned `Arc<CallbackContext>` ref transferred to the dispatch source in `start`.
        let ctx = unsafe { Arc::from_raw(ctx.cast::<CallbackContext>()) };
        let (lock, cv) = &ctx.cancelled;
        let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
        *done = true;
        cv.notify_all();
        drop(done);
        drop(ctx);
    }

    pub(super) struct PlatformWatcher {
        source: DispatchSourceT,
        ctx: Option<Arc<CallbackContext>>,
    }

    // SAFETY: `PlatformWatcher` only cancels and releases `source` under `&mut self` synchronization.
    unsafe impl Send for PlatformWatcher {}

    impl PlatformWatcher {
        pub(super) fn start(
            config: MemoryPressureConfig,
            on_pressure: PressureCallback,
        ) -> Result<Self, MemoryPressureError> {
            // SAFETY: libdispatch global default queue is always available on macOS.
            let queue = unsafe { dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT, 0) };
            // SAFETY: `_dispatch_source_type_memorypressure` is the system memory pressure source type.
            let source = unsafe {
                dispatch_source_create(
                    std::ptr::addr_of!(_dispatch_source_type_memorypressure),
                    0,
                    DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL,
                    queue,
                )
            };
            if source.is_null() {
                return Err(MemoryPressureError::Unavailable);
            }
            let ctx = Arc::new(CallbackContext {
                source,
                cooldown: config.cooldown,
                last_fired: Mutex::new(None),
                callback: Mutex::new(on_pressure),
                cancelled: (Mutex::new(false), Condvar::new()),
            });
            let raw_ctx = Arc::into_raw(Arc::clone(&ctx)) as *mut c_void;
            // SAFETY: `source` is newly created and owns one `Arc<CallbackContext>` ref reclaimed in `on_cancel`.
            unsafe {
                dispatch_set_context(source, raw_ctx);
                dispatch_source_set_event_handler_f(source, on_event);
                dispatch_source_set_cancel_handler_f(source, on_cancel);
                dispatch_resume(source);
            }
            Ok(Self {
                source,
                ctx: Some(ctx),
            })
        }

        pub(super) fn stop(&mut self) {
            if self.source.is_null() {
                return;
            }
            // SAFETY: `self.source` is an active dispatch source created in `start`.
            unsafe {
                dispatch_source_cancel(self.source);
            }
            if let Some(ctx) = self.ctx.as_ref() {
                let (lock, cv) = &ctx.cancelled;
                let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !*done {
                    done = cv.wait(done).unwrap_or_else(|e| e.into_inner());
                }
            }
            // SAFETY: `on_cancel` has signaled completion and owns its own `Arc` clone independently of `self.source`.
            unsafe {
                dispatch_release(self.source);
            }
            self.source = std::ptr::null_mut();
            self.ctx = None;
        }
    }

    impl Drop for PlatformWatcher {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod sys {
    use super::{MemoryPressureConfig, MemoryPressureError, PressureCallback};

    pub(super) struct PlatformWatcher;

    impl PlatformWatcher {
        pub(super) fn start(
            _config: MemoryPressureConfig,
            _on_pressure: PressureCallback,
        ) -> Result<Self, MemoryPressureError> {
            Err(MemoryPressureError::Unavailable)
        }

        pub(super) fn stop(&mut self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psi_trigger_validation_and_formatting_enforces_kernel_bounds() {
        let valid = PsiTrigger::new(PsiKind::Some, 100_000, 1_000_000);
        assert_eq!(
            valid.format_kernel_trigger(),
            Ok("some 100000 1000000\0".to_owned())
        );

        let full = PsiTrigger::new(PsiKind::Full, 500_000, 10_000_000);
        assert_eq!(
            full.format_kernel_trigger(),
            Ok("full 500000 10000000\0".to_owned())
        );

        for invalid in [
            PsiTrigger::new(PsiKind::Some, 0, 1_000_000),
            PsiTrigger::new(PsiKind::Some, 1_000_001, 1_000_000),
            PsiTrigger::new(PsiKind::Some, 100_000, 499_999),
            PsiTrigger::new(PsiKind::Full, 100_000, 10_000_001),
        ] {
            assert_eq!(
                invalid.format_kernel_trigger(),
                Err(MemoryPressureError::InvalidTrigger)
            );
        }
    }

    #[test]
    fn psi_parser_and_classifier_handle_valid_and_malformed_inputs() {
        let sample = "\
some avg10=12.50 avg60=3.25 avg300=1.00 total=6686353599
full avg10=2.05 avg60=1.00 avg300=0.50 total=4328418056
";
        let reading = parse_psi_memory(sample).unwrap();
        assert_eq!(reading.some.avg10, 12.5);
        assert_eq!(reading.some.avg60, 3.25);
        assert_eq!(reading.some.avg300, 1.0);
        assert_eq!(reading.some.total_us, 6_686_353_599);
        assert_eq!(reading.full.unwrap().avg10, 2.05);

        assert_eq!(classify_psi_reading(&reading, 20.0, 5.0), None);
        assert_eq!(
            classify_psi_reading(&reading, 10.0, 5.0),
            Some(MemoryPressureLevel::Warning)
        );
        assert_eq!(
            classify_psi_reading(&reading, 10.0, 2.0),
            Some(MemoryPressureLevel::Critical)
        );

        let some_only = "some avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        let parsed = parse_psi_memory(some_only).unwrap();
        assert_eq!(parsed.full, None);
        assert_eq!(classify_psi_reading(&parsed, 1.0, 1.0), None);

        for malformed in [
            "",
            "full avg10=1.0 avg60=1.0 avg300=1.0 total=0\n",
            "some avg10=-1.0 avg60=0.0 avg300=0.0 total=0\n",
            "some avg10=NaN avg60=0.0 avg300=0.0 total=0\n",
            "some avg10=1.0 avg60=0.0 total=0\n",
            "some garbage",
        ] {
            assert_eq!(
                parse_psi_memory(malformed),
                Err(MemoryPressureError::MalformedPsi)
            );
        }
    }

    #[test]
    fn watcher_validates_config_falls_back_cleanly_and_shuts_down_without_hanging() {
        let bad = MemoryPressureConfig {
            warning_trigger: PsiTrigger::new(PsiKind::Some, 0, 1_000_000),
            ..MemoryPressureConfig::default()
        };
        assert_eq!(
            MemoryPressureWatcher::try_start(bad, |_| {}).err(),
            Some(MemoryPressureError::InvalidTrigger)
        );
        assert!(!MemoryPressureWatcher::start(bad, |_| {}).is_active());

        #[cfg(target_os = "linux")]
        {
            assert_eq!(
                sys::try_open_missing_path().err(),
                Some(MemoryPressureError::Unavailable)
            );

            let (tx, rx) = mpsc::channel();
            let watcher = sys::start_with_closed_pipes(Box::new(move |lvl| {
                let _ = tx.send(lvl);
            }))
            .unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            );
            drop(watcher);
        }

        let (mut watcher, _rx) = MemoryPressureWatcher::channel(MemoryPressureConfig::default());
        watcher.stop();
        assert!(!watcher.is_active());
        watcher.stop();
        assert!(!watcher.is_active());
    }
}
