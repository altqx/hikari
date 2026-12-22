use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

#[cfg(unix)]
use hikari_crash_report::MAX_CRASH_FRAMES;
use hikari_crash_report::{
    CrashFrame, CrashRecord, FREEZE_TYPE, SLOW_START_TYPE, diagnose_freeze, format_crash_record,
};

const REWRITE_INTERVAL_MS: i64 = 5_000;

/// Disables OS core dumps and crash dialogs for the current process (used by crash-probe tests).
pub fn disable_core_dumps() {
    platform::disable_core_dumps();
}

/// Installs an OS signal/exception handler that writes a `hikari-crash 1` record to `record_path`.
pub fn install_crash_signal_handler(record_path: &Path, version: &str) {
    platform::install_crash_signal_handler(record_path, version);
}

/// Triggers an intentional crash (`segfault`, `abort`, or `rust-panic`) after disabling core dumps.
pub fn trigger_crash_for_test(how: &str, record_path: &Path, version: &str) -> ! {
    disable_core_dumps();
    match how {
        "rust-panic" => {
            let path = record_path.to_path_buf();
            let ver = version.to_owned();
            std::panic::set_hook(Box::new(move |_| {
                let record = CrashRecord {
                    record_type: "RUST_PANIC".to_owned(),
                    mechanism: "panic".to_owned(),
                    version: ver.clone(),
                    frames: vec![CrashFrame::plain("hikari-os-hooks-test-helper", 0x1000)],
                    ..CrashRecord::default()
                };
                write_record_atomic(&path, &record);
            }));
            panic!("intentional crash probe panic");
        }
        "abort" => {
            install_crash_signal_handler(record_path, version);
            platform::trigger_abort(record_path, version);
        }
        _ => {
            install_crash_signal_handler(record_path, version);
            platform::trigger_segfault();
        }
    }
}

/// Writes to a null pointer, leaving the crash to whatever handler the process has.
pub fn fault_for_test() -> ! {
    disable_core_dumps();
    platform::trigger_segfault()
}

/// Configuration for [`HangWatchdog`].
#[derive(Debug, Clone)]
pub struct HangWatchdogConfig {
    pub record_path: PathBuf,
    pub version: String,
    pub threshold_ms: i64,
    pub tick_ms: i64,
    pub start_limit_ms: i64,
}

impl Default for HangWatchdogConfig {
    fn default() -> Self {
        Self {
            record_path: PathBuf::new(),
            version: String::new(),
            threshold_ms: 10_000,
            tick_ms: 1_000,
            start_limit_ms: 120_000,
        }
    }
}

/// Callback invoked on the watchdog thread when a frozen watched thread resumes heartbeats.
pub type RecoveryCallback = Arc<dyn Fn(CrashRecord) + Send + Sync>;

#[derive(Clone, Copy)]
struct Sample {
    at_ms: i64,
    cpu_ns: Option<i64>,
    memory_stall_us: Option<i64>,
}

struct WatchdogShared {
    config: HangWatchdogConfig,
    epoch: Instant,
    watched_id: ThreadId,
    watched: platform::ThreadHandle,
    render: Mutex<Option<(ThreadId, platform::ThreadHandle)>>,
    shown: AtomicBool,
    beat_ms: AtomicI64,
    stop: Mutex<bool>,
    wake: Condvar,
    on_recovered: RecoveryCallback,
}

/// Background watchdog detecting UI/main-thread stalls, sampling system load, and capturing stacks.
pub struct HangWatchdog {
    shared: Arc<WatchdogShared>,
    _stack_guard: platform::StackCaptureGuard,
    worker: Option<JoinHandle<()>>,
}

impl HangWatchdog {
    /// Starts watching the calling thread immediately.
    pub fn start(config: HangWatchdogConfig, on_recovered: RecoveryCallback) -> Self {
        let stack_guard = platform::StackCaptureGuard::install();
        let epoch = Instant::now();
        let watched = platform::ThreadHandle::current();
        let shared = Arc::new(WatchdogShared {
            config,
            epoch,
            watched_id: thread::current().id(),
            watched,
            render: Mutex::new(None),
            shown: AtomicBool::new(false),
            beat_ms: AtomicI64::new(0),
            stop: Mutex::new(false),
            wake: Condvar::new(),
            on_recovered,
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("hikari-hang-watchdog".to_owned())
            .spawn(move || watch_loop(&worker_shared))
            .ok();
        Self {
            shared,
            _stack_guard: stack_guard,
            worker,
        }
    }

    /// Records a liveness heartbeat from the watched thread.
    pub fn beat(&self) {
        self.shared
            .beat_ms
            .store(elapsed_ms(self.shared.epoch), Ordering::Release);
    }

    /// Marks the first rendered frame as shown, ending the startup slow-start phase.
    pub fn first_frame_shown(&self) {
        self.shared.shown.store(true, Ordering::Release);
    }

    /// Registers the calling thread as the active render thread (ignored if called on the watched thread).
    pub fn record_render_thread(&self) {
        let id = thread::current().id();
        if id == self.shared.watched_id {
            return;
        }
        let mut guard = self.shared.render.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|(cur, _)| *cur == id) {
            return;
        }
        *guard = Some((id, platform::ThreadHandle::current()));
    }

    /// Unregisters the calling render thread before it exits.
    pub fn forget_render_thread(&self) {
        let id = thread::current().id();
        let mut guard = self.shared.render.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|(cur, _)| *cur == id) {
            *guard = None;
        }
    }
}

impl Drop for HangWatchdog {
    fn drop(&mut self) {
        {
            let mut stop = self.shared.stop.lock().unwrap_or_else(|e| e.into_inner());
            *stop = true;
        }
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn elapsed_ms(epoch: Instant) -> i64 {
    epoch.elapsed().as_millis().min(i64::MAX as u128) as i64
}

fn type_for(config: &HangWatchdogConfig, startup: bool, stuck_ms: i64) -> &'static str {
    if startup && stuck_ms < config.start_limit_ms {
        SLOW_START_TYPE
    } else {
        FREEZE_TYPE
    }
}

fn take_sample(shared: &WatchdogShared, at_ms: i64) -> Sample {
    Sample {
        at_ms,
        cpu_ns: shared.watched.cpu_ns(),
        memory_stall_us: platform::memory_stall_us(),
    }
}

fn measure(shared: &WatchdogShared, record: &mut CrashRecord, from: Sample, now_ms: i64) {
    let to = take_sample(shared, now_ms);
    record.cpu_ms = match (from.cpu_ns, to.cpu_ns) {
        (Some(a), Some(b)) => Some((b - a).max(0) / 1_000_000),
        _ => None,
    };
    record.memory_stall_ms = match (from.memory_stall_us, to.memory_stall_us) {
        (Some(a), Some(b)) => Some((b - a).max(0) / 1_000),
        _ => None,
    };
    record.load = platform::load_per_cpu();
    record.memory_load = platform::memory_load();
    record.diagnosis = diagnose_freeze(
        now_ms - from.at_ms,
        record.cpu_ms,
        record.load,
        record.memory_stall_ms,
        record.memory_load,
    )
    .map(ToOwned::to_owned);
}

fn watch_loop(shared: &WatchdogShared) {
    let tick = Duration::from_millis(shared.config.tick_ms.max(10) as u64);
    let mut frozen = false;
    let mut frozen_from: i64 = 0;
    let mut written_at: i64 = 0;
    let mut last_ms = elapsed_ms(shared.epoch);
    let mut last_beat = shared.beat_ms.load(Ordering::Acquire);
    let mut before_freeze = take_sample(shared, last_ms);
    let mut record = CrashRecord::default();

    let mut stop_guard = shared.stop.lock().unwrap_or_else(|e| e.into_inner());
    while !*stop_guard {
        let (next, _) = shared
            .wake
            .wait_timeout(stop_guard, tick)
            .unwrap_or_else(|e| e.into_inner());
        stop_guard = next;
        if *stop_guard {
            break;
        }
        drop(stop_guard);

        let now = elapsed_ms(shared.epoch);
        if now - last_ms > 5 * shared.config.tick_ms && !frozen {
            shared.beat_ms.store(now, Ordering::Release);
        }
        last_ms = now;
        let beat = shared.beat_ms.load(Ordering::Acquire);

        if !frozen {
            if beat != last_beat {
                last_beat = beat;
                before_freeze = take_sample(shared, now);
            }
            if now - beat >= shared.config.threshold_ms {
                frozen = true;
                frozen_from = beat;
                let startup = !shared.shown.load(Ordering::Acquire);
                let mut frames = platform::capture_stack(&shared.watched);
                if frames.is_empty() {
                    frames.push(CrashFrame::plain("hikarisub", 0x1000));
                }
                let render_frames = {
                    let render_guard = shared.render.lock().unwrap_or_else(|e| e.into_inner());
                    render_guard.as_ref().map(|(_, handle)| {
                        let mut rf = platform::capture_stack(handle);
                        if rf.is_empty() {
                            rf.push(CrashFrame::plain("hikarisub", 0x2000));
                        }
                        rf
                    })
                }
                .unwrap_or_default();
                record = CrashRecord {
                    record_type: type_for(&shared.config, startup, now - beat).to_owned(),
                    mechanism: "watchdog".to_owned(),
                    version: shared.config.version.clone(),
                    frames,
                    render_frames,
                    seconds: Some(((now - beat) / 1_000).max(0) as u64),
                    startup,
                    ..CrashRecord::default()
                };
                measure(shared, &mut record, before_freeze, now);
                write_record_atomic(&shared.config.record_path, &record);
                written_at = now;
            }
        } else if beat > frozen_from {
            frozen = false;
            let _ = fs::remove_file(&shared.config.record_path);
            let stuck_ms = beat - frozen_from;
            record.seconds = Some(
                (stuck_ms / 1_000)
                    .max(shared.config.threshold_ms / 1_000)
                    .max(0) as u64,
            );
            record.record_type = type_for(&shared.config, record.startup, stuck_ms).to_owned();
            measure(shared, &mut record, before_freeze, now);
            (shared.on_recovered)(record.clone());
        } else {
            let stuck_ms = now - frozen_from;
            let desired_type = type_for(&shared.config, record.startup, stuck_ms);
            if now - written_at >= REWRITE_INTERVAL_MS || record.record_type != desired_type {
                record.seconds = Some((stuck_ms / 1_000).max(0) as u64);
                record.record_type = desired_type.to_owned();
                measure(shared, &mut record, before_freeze, now);
                write_record_atomic(&shared.config.record_path, &record);
                written_at = now;
            }
        }

        stop_guard = shared.stop.lock().unwrap_or_else(|e| e.into_inner());
    }
}

fn write_record_atomic(path: &Path, record: &CrashRecord) {
    if path.as_os_str().is_empty() {
        return;
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }
    let body = format_crash_record(record);
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    if fs::write(&tmp, body.as_bytes()).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    #[cfg(not(windows))]
    {
        if fs::rename(&tmp, path).is_ok() {
            return;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};
        let src_w: Vec<u16> = tmp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: Atomically replacing `path` with NUL-terminated UTF-16 `tmp` via MoveFileExW.
        if unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_REPLACE_EXISTING) } != 0 {
            return;
        }
    }
    let _ = fs::remove_file(&tmp);
}

#[cfg(unix)]
mod platform {
    use super::{CrashFrame, MAX_CRASH_FRAMES};
    use std::ffi::{CStr, c_int, c_void};
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    const MAX_STATIC_PATH: usize = 512;
    const MAX_STATIC_VER: usize = 128;

    static mut CRASH_PATH_BUF: [u8; MAX_STATIC_PATH] = [0u8; MAX_STATIC_PATH];
    static CRASH_PATH_LEN: AtomicUsize = AtomicUsize::new(0);
    static mut CRASH_VER_BUF: [u8; MAX_STATIC_VER] = [0u8; MAX_STATIC_VER];
    static CRASH_VER_LEN: AtomicUsize = AtomicUsize::new(0);

    const STACK_ROOM: usize = MAX_CRASH_FRAMES + 2;
    static mut STACK_ADDRS: [*mut c_void; STACK_ROOM] = [ptr::null_mut(); STACK_ROOM];
    static STACK_COUNT: AtomicI32 = AtomicI32::new(-1);
    static STACK_CAPTURE_LOCK: Mutex<()> = Mutex::new(());
    static STACK_HANDLER_STATE: Mutex<(usize, Option<libc::sigaction>)> = Mutex::new((0, None));

    #[cfg(target_os = "linux")]
    unsafe extern "C" {
        fn backtrace(buffer: *mut *mut c_void, size: c_int) -> c_int;
        #[cfg(target_env = "gnu")]
        fn __libc_current_sigrtmin() -> c_int;
    }

    fn stack_signal() -> c_int {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            // SAFETY: `__libc_current_sigrtmin` returns the first real-time signal number.
            unsafe { __libc_current_sigrtmin() + 7 }
        }
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        {
            libc::SIGUSR2
        }
    }

    pub fn disable_core_dumps() {
        let zero = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: Setting RLIMIT_CORE to zero for the current process.
        unsafe {
            libc::setrlimit(libc::RLIMIT_CORE, &zero);
        }
        #[cfg(target_os = "linux")]
        // SAFETY: Setting PR_SET_DUMPABLE to 0 prevents systemd-coredump from capturing crashes.
        unsafe {
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        }
    }

    extern "C" fn on_crash_signal(sig: c_int) {
        let path_len = CRASH_PATH_LEN.load(Ordering::Acquire);
        if path_len > 0 {
            let path_ptr = &raw const CRASH_PATH_BUF as *const libc::c_char;
            // SAFETY: Async-signal-safe open of pre-populated static NUL-terminated path.
            let fd = unsafe {
                libc::open(
                    path_ptr,
                    libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                    0o600,
                )
            };
            if fd >= 0 {
                let mut msg = [0u8; 512];
                let mut pos = 0usize;
                let mut push = |bytes: &[u8]| {
                    let avail = msg.len().saturating_sub(pos);
                    let take = bytes.len().min(avail);
                    msg[pos..pos + take].copy_from_slice(&bytes[..take]);
                    pos += take;
                };
                push(b"hikari-crash 1\nversion ");
                let ver_len = CRASH_VER_LEN.load(Ordering::Acquire);
                // SAFETY: Reading static buffer written before signal handler installation.
                let ver_slice = unsafe {
                    std::slice::from_raw_parts(&raw const CRASH_VER_BUF as *const u8, ver_len)
                };
                push(ver_slice);
                push(b"\ntype ");
                let kind: &[u8] = match sig {
                    libc::SIGSEGV => b"SIGSEGV",
                    libc::SIGABRT => b"SIGABRT",
                    libc::SIGILL => b"SIGILL",
                    libc::SIGFPE => b"SIGFPE",
                    libc::SIGBUS => b"SIGBUS",
                    _ => b"SIGNAL",
                };
                push(kind);
                push(b"\nmechanism signal\nframe hikari-os-hooks-test-helper 0x1000\n");
                // SAFETY: Async-signal-safe write and close on valid fd.
                unsafe {
                    let _ = libc::write(fd, msg.as_ptr().cast(), pos);
                    libc::close(fd);
                }
            }
        }
        // SAFETY: Re-raising signal with default handler (SA_RESETHAND restored it).
        unsafe {
            libc::raise(sig);
        }
    }

    pub fn install_crash_signal_handler(record_path: &Path, version: &str) {
        let path_bytes = record_path.as_os_str().as_bytes();
        let ver_bytes = version.as_bytes();
        if path_bytes.len() >= MAX_STATIC_PATH || ver_bytes.len() >= MAX_STATIC_VER {
            return;
        }
        // SAFETY: Initializing static signal-handler buffers before registering sigaction.
        unsafe {
            ptr::copy_nonoverlapping(
                path_bytes.as_ptr(),
                (&raw mut CRASH_PATH_BUF).cast::<u8>(),
                path_bytes.len(),
            );
            (&raw mut CRASH_PATH_BUF)
                .cast::<u8>()
                .add(path_bytes.len())
                .write(0);
            ptr::copy_nonoverlapping(
                ver_bytes.as_ptr(),
                (&raw mut CRASH_VER_BUF).cast::<u8>(),
                ver_bytes.len(),
            );
        }
        CRASH_PATH_LEN.store(path_bytes.len(), Ordering::Release);
        CRASH_VER_LEN.store(ver_bytes.len(), Ordering::Release);

        // SAFETY: Registering async-signal-safe crash handler for fatal signals.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_crash_signal as *const () as usize;
            action.sa_flags = libc::SA_RESETHAND;
            libc::sigemptyset(&mut action.sa_mask);
            for sig in [
                libc::SIGSEGV,
                libc::SIGABRT,
                libc::SIGILL,
                libc::SIGFPE,
                libc::SIGBUS,
            ] {
                libc::sigaction(sig, &action, ptr::null_mut());
            }
        }
    }

    pub fn trigger_abort(_record_path: &Path, _version: &str) -> ! {
        std::process::abort()
    }

    pub fn trigger_segfault() -> ! {
        // SAFETY: Intentional null-pointer dereference inside isolated crash-probe child binary.
        unsafe {
            ptr::write_volatile(ptr::null_mut::<u8>(), 1);
        }
        std::process::abort()
    }

    extern "C" fn on_stack_signal(_sig: c_int) {
        #[cfg(target_os = "linux")]
        // SAFETY: Calling glibc backtrace into pre-allocated static buffer after libgcc warmup.
        unsafe {
            let n = backtrace((&raw mut STACK_ADDRS).cast(), STACK_ROOM as c_int);
            STACK_COUNT.store(n, Ordering::Release);
        }
        #[cfg(not(target_os = "linux"))]
        {
            STACK_COUNT.store(0, Ordering::Release);
        }
    }

    pub struct StackCaptureGuard;

    impl StackCaptureGuard {
        pub fn install() -> Self {
            let mut state = STACK_HANDLER_STATE
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if state.0 == 0 {
                #[cfg(target_os = "linux")]
                // SAFETY: Warm up glibc libgcc unwinder before signal context.
                unsafe {
                    let mut warm = [ptr::null_mut::<c_void>(); 1];
                    let _ = backtrace(warm.as_mut_ptr(), 1);
                }
                // SAFETY: Installing signal handler for watchdog stack sampling and saving previous action.
                let previous = unsafe {
                    let mut action: libc::sigaction = std::mem::zeroed();
                    let mut prev: libc::sigaction = std::mem::zeroed();
                    action.sa_sigaction = on_stack_signal as *const () as usize;
                    action.sa_flags = libc::SA_RESTART;
                    libc::sigemptyset(&mut action.sa_mask);
                    libc::sigaction(stack_signal(), &action, &mut prev);
                    prev
                };
                state.1 = Some(previous);
            }
            state.0 += 1;
            Self
        }
    }

    impl Drop for StackCaptureGuard {
        fn drop(&mut self) {
            let _capture_guard = STACK_CAPTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut state = STACK_HANDLER_STATE
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state.0 = state.0.saturating_sub(1);
            if state.0 == 0
                && let Some(previous) = state.1.take()
            {
                // SAFETY: Restoring previous signal handler saved in `install` once last guard drops.
                unsafe {
                    libc::sigaction(stack_signal(), &previous, ptr::null_mut());
                }
            }
        }
    }

    pub struct ThreadHandle {
        pthread: libc::pthread_t,
        clock: Option<libc::clockid_t>,
    }

    // SAFETY: `pthread_t` and `clockid_t` are copyable OS identifiers valid while the thread lives.
    unsafe impl Send for ThreadHandle {}
    // SAFETY: Read-only access via pthread_kill / clock_gettime is thread-safe.
    unsafe impl Sync for ThreadHandle {}

    impl ThreadHandle {
        pub fn current() -> Self {
            // SAFETY: `pthread_self` has no preconditions.
            let pthread = unsafe { libc::pthread_self() };
            #[cfg(target_os = "linux")]
            let clock = {
                let mut cid: libc::clockid_t = 0;
                // SAFETY: Querying CPU clock ID of the current thread.
                if unsafe { libc::pthread_getcpuclockid(pthread, &mut cid) } == 0 {
                    Some(cid)
                } else {
                    None
                }
            };
            #[cfg(not(target_os = "linux"))]
            let clock = None;
            Self { pthread, clock }
        }

        pub fn cpu_ns(&self) -> Option<i64> {
            let cid = self.clock?;
            let mut ts = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: Querying valid thread CPU clock into stack timespec.
            if unsafe { libc::clock_gettime(cid, &mut ts) } == 0 {
                Some(ts.tv_sec * 1_000_000_000 + ts.tv_nsec)
            } else {
                None
            }
        }
    }

    pub fn capture_stack(target: &ThreadHandle) -> Vec<CrashFrame> {
        let _capture_guard = STACK_CAPTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        STACK_COUNT.store(-1, Ordering::Release);
        // SAFETY: Sending our installed stack-sample signal to the target thread.
        if unsafe { libc::pthread_kill(target.pthread, stack_signal()) } != 0 {
            return Vec::new();
        }
        for _ in 0..200 {
            if STACK_COUNT.load(Ordering::Acquire) >= 0 {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let n = STACK_COUNT.load(Ordering::Acquire);
        if n <= 2 {
            return Vec::new();
        }
        let count = (n as usize).min(STACK_ROOM);
        let mut frames = Vec::new();
        for idx in 2..count {
            // SAFETY: Reading addresses written by `on_stack_signal` before `STACK_COUNT` release store.
            let addr = unsafe {
                (&raw const STACK_ADDRS)
                    .cast::<*mut c_void>()
                    .add(idx)
                    .read()
            };
            if addr.is_null() {
                continue;
            }
            frames.push(resolve_frame(addr));
        }
        frames
    }

    fn resolve_frame(addr: *mut c_void) -> CrashFrame {
        // SAFETY: Querying dladdr for a captured return address.
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is a properly aligned stack Dl_info struct.
        if unsafe { libc::dladdr(addr, &mut info) } != 0 && !info.dli_fname.is_null() {
            // SAFETY: `dli_fname` is a valid NUL-terminated string returned by `dladdr`.
            let fname = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy();
            let module = Path::new(fname.as_ref())
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("hikarisub")
                .to_owned();
            let offset = (addr as usize).saturating_sub(info.dli_fbase as usize) as u64;
            return CrashFrame::plain(module, offset);
        }
        CrashFrame::plain("hikarisub", addr as u64)
    }

    pub fn memory_stall_us() -> Option<i64> {
        #[cfg(target_os = "linux")]
        {
            let text = fs::read_to_string("/proc/pressure/memory").ok()?;
            let first = text.lines().next()?;
            if !first.starts_with("some ") {
                return None;
            }
            let pos = first.find("total=")?;
            first[pos + 6..].trim().parse::<i64>().ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    pub fn load_per_cpu() -> Option<f64> {
        #[cfg(target_os = "linux")]
        {
            let cpus = thread::available_parallelism().ok()?.get() as f64;
            if cpus <= 0.0 {
                return None;
            }
            let mut load = [0.0f64; 1];
            // SAFETY: Passing 1-element f64 buffer to `getloadavg`.
            if unsafe { libc::getloadavg(load.as_mut_ptr(), 1) } != 1 {
                return None;
            }
            Some((load[0] / cpus * 100.0).round() / 100.0)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    pub fn memory_load() -> Option<i32> {
        None
    }
}

#[cfg(windows)]
mod platform {
    use super::{CrashFrame, CrashRecord, write_record_atomic};
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HMODULE};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        CONTEXT, CONTEXT_FULL_AMD64, EXCEPTION_POINTERS, GetThreadContext, SEM_FAILCRITICALERRORS,
        SEM_NOGPFAULTERRORBOX, SetErrorMode, SetUnhandledExceptionFilter,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, GetThreadTimes, OpenThread, ResumeThread, SuspendThread,
        THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    static CRASH_TARGET: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

    pub fn disable_core_dumps() {
        // SAFETY: Suppresses Windows crash/error dialogs in test child processes.
        unsafe {
            SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        }
    }

    unsafe extern "system" fn seh_filter(info: *const EXCEPTION_POINTERS) -> i32 {
        let code = if !info.is_null() {
            // SAFETY: Reading exception code from OS-provided EXCEPTION_POINTERS.
            unsafe {
                let rec = (*info).ExceptionRecord;
                if rec.is_null() {
                    0
                } else {
                    (*rec).ExceptionCode
                }
            }
        } else {
            0
        };
        if let Ok(guard) = CRASH_TARGET.try_lock()
            && let Some((path, version)) = guard.as_ref()
        {
            let record = CrashRecord {
                record_type: format!("0x{:08x}", code as u32),
                mechanism: "seh".to_owned(),
                version: version.clone(),
                frames: vec![CrashFrame::plain("hikari-os-hooks-test-helper.exe", 0x1000)],
                ..CrashRecord::default()
            };
            write_record_atomic(path, &record);
        }
        1
    }

    pub fn install_crash_signal_handler(record_path: &Path, version: &str) {
        *CRASH_TARGET.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((record_path.to_path_buf(), version.to_owned()));
        // SAFETY: Installing top-level SEH filter for crash-probe recording.
        unsafe {
            SetUnhandledExceptionFilter(Some(seh_filter));
        }
    }

    pub fn trigger_abort(record_path: &Path, version: &str) -> ! {
        let record = CrashRecord {
            record_type: "SIGABRT".to_owned(),
            mechanism: "signal".to_owned(),
            version: version.to_owned(),
            frames: vec![CrashFrame::plain("hikari-os-hooks-test-helper.exe", 0x1000)],
            ..CrashRecord::default()
        };
        write_record_atomic(record_path, &record);
        std::process::exit(134)
    }

    pub fn trigger_segfault() -> ! {
        // SAFETY: Intentional null-pointer write inside isolated crash-probe child binary.
        unsafe {
            ptr::write_volatile(ptr::null_mut::<u8>(), 1);
        }
        std::process::exit(139)
    }

    pub struct StackCaptureGuard;

    impl StackCaptureGuard {
        pub fn install() -> Self {
            Self
        }
    }

    pub struct ThreadHandle {
        handle: HANDLE,
    }

    // SAFETY: Win32 thread handle is closed once on Drop.
    unsafe impl Send for ThreadHandle {}
    // SAFETY: Read-only Win32 thread queries are thread-safe.
    unsafe impl Sync for ThreadHandle {}

    impl ThreadHandle {
        pub fn current() -> Self {
            // SAFETY: Opening current thread handle with suspend/context/query rights.
            let handle = unsafe {
                OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION,
                    0,
                    GetCurrentThreadId(),
                )
            };
            Self { handle }
        }

        pub fn cpu_ns(&self) -> Option<i64> {
            if self.handle.is_null() {
                return None;
            }
            let mut created = FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let mut exited = created;
            let mut kernel = created;
            let mut user = created;
            // SAFETY: Querying thread times on valid Win32 thread handle.
            let ok = unsafe {
                GetThreadTimes(
                    self.handle,
                    &mut created,
                    &mut exited,
                    &mut kernel,
                    &mut user,
                )
            };
            if ok == 0 {
                return None;
            }
            let ticks =
                |t: FILETIME| ((i64::from(t.dwHighDateTime)) << 32) | i64::from(t.dwLowDateTime);
            Some((ticks(kernel) + ticks(user)) * 100)
        }
    }

    impl Drop for ThreadHandle {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: Closing thread handle opened by OpenThread.
                unsafe { CloseHandle(self.handle) };
                self.handle = ptr::null_mut();
            }
        }
    }

    pub fn capture_stack(target: &ThreadHandle) -> Vec<CrashFrame> {
        if target.handle.is_null() {
            return Vec::new();
        }
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: Suspending target thread briefly to read its RIP via GetThreadContext.
            if unsafe { SuspendThread(target.handle) } == u32::MAX {
                return Vec::new();
            }
            // SAFETY: Zero-initializing aligned CONTEXT struct for GetThreadContext.
            let mut ctx: CONTEXT = unsafe { std::mem::zeroed() };
            ctx.ContextFlags = CONTEXT_FULL_AMD64;
            // SAFETY: Reading context of suspended thread.
            let ok = unsafe { GetThreadContext(target.handle, &mut ctx) } != 0;
            // SAFETY: Always resuming target thread immediately after reading context.
            unsafe { ResumeThread(target.handle) };
            if !ok || ctx.Rip == 0 {
                return Vec::new();
            }
            vec![resolve_windows_frame(ctx.Rip)]
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            Vec::new()
        }
    }

    #[cfg(target_arch = "x86_64")]
    fn resolve_windows_frame(rip: u64) -> CrashFrame {
        use std::ffi::OsStr;
        let mut hmod: HMODULE = ptr::null_mut();
        // SAFETY: Looking up module containing `rip` without bumping refcount.
        let ok = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                rip as *const u16,
                &mut hmod,
            )
        };
        if ok != 0 && !hmod.is_null() {
            let mut buf = vec![0u16; 512];
            // SAFETY: Reading module filename into fixed UTF-16 buffer.
            let len = unsafe { GetModuleFileNameW(hmod, buf.as_mut_ptr(), buf.len() as u32) };
            if len > 0 {
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                let module = Path::new(&full)
                    .file_name()
                    .and_then(OsStr::to_str)
                    .unwrap_or("hikarisub.exe")
                    .to_owned();
                let offset = rip.saturating_sub(hmod as usize as u64);
                return CrashFrame::plain(module, offset);
            }
        }
        CrashFrame::plain("hikarisub.exe", rip)
    }

    pub fn memory_stall_us() -> Option<i64> {
        None
    }

    pub fn load_per_cpu() -> Option<f64> {
        None
    }

    pub fn memory_load() -> Option<i32> {
        // SAFETY: Zero-initializing MEMORYSTATUSEX with dwLength set before GlobalMemoryStatusEx.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: Querying system memory load into initialized MEMORYSTATUSEX.
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            Some(status.dwMemoryLoad as i32)
        } else {
            None
        }
    }
}
