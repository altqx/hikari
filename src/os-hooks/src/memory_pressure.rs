use std::time::Duration;

const COOLDOWN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemoryPressureLevel {
    Warning,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressureError {
    Unavailable,
}

type PressureCallback = Box<dyn FnMut(MemoryPressureLevel) + Send + 'static>;

/// Background OS memory pressure watcher that shuts down deterministically on drop.
pub struct MemoryPressureWatcher {
    inner: Option<sys::PlatformWatcher>,
}

impl MemoryPressureWatcher {
    /// Starts watching OS memory pressure, returning a graceful no-op watcher when unsupported.
    pub fn start(on_pressure: impl FnMut(MemoryPressureLevel) + Send + 'static) -> Self {
        Self::try_start(on_pressure).unwrap_or_else(|_| Self::inactive())
    }

    /// Starts watching OS memory pressure, failing if the OS lacks support.
    pub fn try_start(
        on_pressure: impl FnMut(MemoryPressureLevel) + Send + 'static,
    ) -> Result<Self, MemoryPressureError> {
        let inner = sys::PlatformWatcher::start(Box::new(on_pressure))?;
        Ok(Self { inner: Some(inner) })
    }

    pub fn inactive() -> Self {
        Self { inner: None }
    }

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
    use super::{COOLDOWN, MemoryPressureError, MemoryPressureLevel, PressureCallback};
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    const PSI_MEMORY_PATH: &str = "/proc/pressure/memory";
    const WARNING_TRIGGER: &str = "some 100000 1000000\0";
    const CRITICAL_TRIGGER: &str = "full 100000 1000000\0";
    const TOKEN_STOP: u64 = 0;
    const TOKEN_WARNING: u64 = 1;
    const TOKEN_CRITICAL: u64 = 2;

    pub(super) struct PlatformWatcher {
        stop_fd: OwnedFd,
        thread: Option<JoinHandle<()>>,
    }

    impl PlatformWatcher {
        pub(super) fn start(on_pressure: PressureCallback) -> Result<Self, MemoryPressureError> {
            Self::start_at_path(PSI_MEMORY_PATH, on_pressure)
        }

        fn start_at_path(
            path: &str,
            on_pressure: PressureCallback,
        ) -> Result<Self, MemoryPressureError> {
            let warn_fd = open_and_register_psi(path, WARNING_TRIGGER)?;
            let crit_fd = open_and_register_psi(path, CRITICAL_TRIGGER).ok();
            Self::start_with_fds(warn_fd, crit_fd, COOLDOWN, on_pressure)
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
    use super::{COOLDOWN, MemoryPressureError, MemoryPressureLevel, PressureCallback};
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
            let cooldown_ms = COOLDOWN.as_millis() as u32;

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
                            // SAFETY: `handles[0]` is the valid manual-reset stop event.
                            let stop_wait = unsafe { WaitForSingleObject(handles[0], cooldown_ms) };
                            if stop_wait == WAIT_OBJECT_0 {
                                break;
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
    use super::{COOLDOWN, MemoryPressureError, MemoryPressureLevel, PressureCallback};
    use std::ffi::c_void;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Instant;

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
        let cooled = last.is_none_or(|prev| now.saturating_duration_since(prev) >= COOLDOWN);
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
        pub(super) fn start(on_pressure: PressureCallback) -> Result<Self, MemoryPressureError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_falls_back_cleanly_and_shuts_down_without_hanging() {
        #[cfg(target_os = "linux")]
        {
            use std::sync::mpsc;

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

        let mut watcher = MemoryPressureWatcher::start(|_| {});
        watcher.stop();
        assert!(!watcher.is_active());
        watcher.stop();
        assert!(!watcher.is_active());
    }
}
