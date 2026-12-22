use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crash_handler::{CrashContext, CrashEventResult, CrashHandler};
use minidumper::{Client, LoopAction, MinidumpBinary, Server, ServerHandler, SocketName};

pub const CRASH_MONITOR_FLAG: &str = "--crash-monitor";
const MSG_SHUTDOWN: u32 = 0x5155_4954;
const MONITOR_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const MONITOR_POLL_INTERVAL: Duration = Duration::from_millis(15);

#[derive(Debug)]
pub enum CrashError {
    Io(io::Error),
    Minidumper(minidumper::Error),
    Handler(crash_handler::Error),
    MonitorTimeout,
}

impl fmt::Display for CrashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "crash hook I/O error: {err}"),
            Self::Minidumper(err) => write!(f, "minidumper error: {err}"),
            Self::Handler(err) => write!(f, "crash-handler error: {err}"),
            Self::MonitorTimeout => {
                f.write_str("timed out connecting to out-of-process crash monitor")
            }
        }
    }
}

impl std::error::Error for CrashError {}

impl From<io::Error> for CrashError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<minidumper::Error> for CrashError {
    fn from(value: minidumper::Error) -> Self {
        Self::Minidumper(value)
    }
}

impl From<crash_handler::Error> for CrashError {
    fn from(value: crash_handler::Error) -> Self {
        Self::Handler(value)
    }
}

struct DumpHandler {
    dump_dir: PathBuf,
    counter: AtomicU64,
    shutdown_requested: Arc<AtomicBool>,
}

impl ServerHandler for DumpHandler {
    fn create_minidump_file(&self) -> Result<(File, PathBuf), io::Error> {
        fs::create_dir_all(&self.dump_dir)?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let seq = self.counter.fetch_add(1, Ordering::Relaxed);
        let path = self
            .dump_dir
            .join(format!("hikari-{ts}-{}-{seq}.dmp", std::process::id()));
        let file = File::create(&path)?;
        Ok((file, path))
    }

    fn on_minidump_created(&self, result: Result<MinidumpBinary, minidumper::Error>) -> LoopAction {
        if let Ok(mut bin) = result {
            let _ = bin.file.flush();
        }
        LoopAction::Exit
    }

    fn on_message(&self, kind: u32, _buffer: Vec<u8>) {
        if kind == MSG_SHUTDOWN {
            self.shutdown_requested.store(true, Ordering::Release);
        }
    }

    fn on_client_disconnected(&self, num_clients: usize) -> LoopAction {
        if num_clients == 0 {
            LoopAction::Exit
        } else {
            LoopAction::Continue
        }
    }
}

const STALE_CLIENT_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(1);

/// Runs the out-of-process minidump server until a crash dump is written, all clients disconnect, or `stop` is raised.
pub fn run_crash_monitor_server(
    socket_path: &Path,
    dump_dir: &Path,
    stop: &Arc<AtomicBool>,
) -> Result<(), CrashError> {
    run_crash_monitor_server_with_poll_timeout(socket_path, dump_dir, stop, STALE_CLIENT_TIMEOUT)
}

/// Runs the out-of-process minidump server, dropping a client that sends nothing for `poll_timeout`.
pub fn run_crash_monitor_server_with_poll_timeout(
    socket_path: &Path,
    dump_dir: &Path,
    stop: &Arc<AtomicBool>,
    poll_timeout: Duration,
) -> Result<(), CrashError> {
    ensure_dir(dump_dir)?;
    if let Some(parent) = socket_path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_dir(parent)?;
    }
    #[cfg(unix)]
    {
        let _ = fs::remove_file(socket_path);
    }

    let mut server = Server::with_name(SocketName::Path(socket_path))?;
    let handler = DumpHandler {
        dump_dir: dump_dir.to_path_buf(),
        counter: AtomicU64::new(0),
        shutdown_requested: Arc::clone(stop),
    };

    let result = server.run(Box::new(handler), stop.as_ref(), Some(poll_timeout));
    #[cfg(unix)]
    {
        let _ = fs::remove_file(socket_path);
    }
    result?;
    Ok(())
}

/// Active in-process crash handler connected to an out-of-process `minidumper` monitor.
pub struct CrashGuard {
    handler: Option<CrashHandler>,
    client: Option<Arc<Client>>,
    monitor_child: Option<Child>,
    keepalive: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
}

fn keep_alive(client: &Arc<Client>) -> Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)> {
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let client = Arc::clone(client);
    std::thread::Builder::new()
        .name("hikari-crash-ping".to_owned())
        .spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                let _ = client.ping();
                std::thread::park_timeout(PING_INTERVAL);
            }
        })
        .ok()
        .map(|thread| (stop, thread))
}

impl CrashGuard {
    /// Connects to an already-running `minidumper` monitor and attaches `crash-handler`.
    pub fn attach_to_server(
        socket_path: &Path,
        monitor_pid: Option<u32>,
    ) -> Result<Self, CrashError> {
        let client = Arc::new(Client::with_name(SocketName::Path(socket_path))?);
        let client_for_crash = Arc::clone(&client);

        // SAFETY: The closure runs in signal/exception context and only invokes
        // minidumper::Client::request_dump, which is designed for crash-handler execution.
        let event = unsafe {
            crash_handler::make_crash_event(move |ctx: &CrashContext| {
                CrashEventResult::Handled(client_for_crash.request_dump(ctx).is_ok())
            })
        };
        let handler = CrashHandler::attach(event)?;

        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let Some(pid) = monitor_pid {
            handler.set_ptracer(Some(pid));
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let _ = monitor_pid;

        let keepalive = keep_alive(&client);
        Ok(Self {
            handler: Some(handler),
            client: Some(client),
            monitor_child: None,
            keepalive,
        })
    }

    /// Spawns `<exe> --crash-monitor <socket_path> <dump_dir>`, waits for IPC readiness, and attaches.
    pub fn spawn_monitor_and_attach(
        exe: &Path,
        socket_path: &Path,
        dump_dir: &Path,
    ) -> Result<Self, CrashError> {
        let mut child = Command::new(exe)
            .arg(CRASH_MONITOR_FLAG)
            .arg(socket_path)
            .arg(dump_dir)
            .spawn()?;

        let deadline = Instant::now() + MONITOR_CONNECT_TIMEOUT;
        let pid = child.id();
        loop {
            match Self::attach_to_server(socket_path, Some(pid)) {
                Ok(mut guard) => {
                    guard.monitor_child = Some(child);
                    return Ok(guard);
                }
                Err(_) if Instant::now() < deadline => {
                    if let Ok(Some(_)) = child.try_wait() {
                        return Err(CrashError::MonitorTimeout);
                    }
                    std::thread::sleep(MONITOR_POLL_INTERVAL);
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(err);
                }
            }
        }
    }

    /// Sends a heartbeat ping to the out-of-process crash monitor; the guard also pings it every second.
    pub fn ping(&self) -> Result<(), CrashError> {
        if let Some(client) = &self.client {
            client.ping()?;
        }
        Ok(())
    }
}

impl Drop for CrashGuard {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.keepalive.take() {
            stop.store(true, Ordering::Release);
            thread.thread().unpark();
            let _ = thread.join();
        }
        if let Some(client) = self.client.take() {
            let _ = client.send_message(MSG_SHUTDOWN, Vec::new());
            drop(client);
        }
        drop(self.handler.take());
        if let Some(mut child) = self.monitor_child.take() {
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Installs an unwinding panic hook that persists a `hikari-crash 1` panic record while chaining to the previous hook.
pub fn install_panic_record_hook(record_path: PathBuf, app_version: String) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_panic_record(&record_path, &app_version);
        prev(info);
    }));
}

/// Writes a `hikari-crash 1` panic record to `path`.
pub fn write_panic_record(path: &Path, app_version: &str) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_dir(parent)?;
    }
    let body = format!("hikari-crash 1\nversion {app_version}\ntype rust-panic\nmechanism panic\n");
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, body.as_bytes())?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Lists pending `.dmp` minidump files in `dump_dir` in sorted order.
pub fn discover_pending_dumps(dump_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dump_dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("dmp"))
        })
        .collect();
    out.sort();
    out
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
