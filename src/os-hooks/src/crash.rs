use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crash_handler::{CrashContext, CrashEventResult, CrashHandler};
use minidumper::{Client, LoopAction, MinidumpBinary, Server, ServerHandler, SocketName};

pub const CRASH_MONITOR_FLAG: &str = "--crash-monitor";
const MSG_SHUTDOWN: u32 = 0x5155_4954;
const MONITOR_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const MONITOR_POLL_INTERVAL: Duration = Duration::from_millis(15);
const MONITOR_EXIT_GRACE: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub enum CrashError {
    Io(io::Error),
    Minidumper(minidumper::Error),
    Handler(crash_handler::Error),
    MonitorTimeout,
    MonitorEnded(ExitStatus),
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
            Self::MonitorEnded(status) => write!(f, "crash monitor ended early: {status}"),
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

/// Runs the out-of-process minidump server until a crash dump is written, all clients disconnect, `stop` is raised,
/// or `app` ends: the read end of a pipe the watched app holds open for as long as it runs.
///
/// An app that says nothing is kept: sleep, a debugger or a stopped process can silence a healthy one.
pub fn run_crash_monitor_server(
    socket_path: &Path,
    dump_dir: &Path,
    stop: &Arc<AtomicBool>,
    mut app: impl Read + Send + 'static,
) -> Result<(), CrashError> {
    let app_ended = Arc::clone(stop);
    std::thread::Builder::new()
        .name("hikari-crash-app".to_owned())
        .spawn(move || {
            let _ = io::copy(&mut app, &mut io::sink());
            app_ended.store(true, Ordering::Release);
        })?;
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

    let result = server.run(Box::new(handler), stop.as_ref(), None);
    #[cfg(unix)]
    {
        let _ = fs::remove_file(socket_path);
    }
    result?;
    Ok(())
}

type ClientSlot = Arc<OnceLock<Client>>;

/// The started monitor process, held by the thread that connects to it.
struct Monitor {
    stop_connecting: Sender<()>,
    connecting: JoinHandle<Child>,
}

/// Active in-process crash handler that asks an out-of-process `minidumper` monitor for dumps.
pub struct CrashGuard {
    handler: Option<CrashHandler>,
    client: ClientSlot,
    monitor: Option<Monitor>,
}

impl CrashGuard {
    /// Attaches `crash-handler` and connects to an already-running `minidumper` monitor. A process has one handler:
    /// while another guard lives this fails without reaching the monitor, which ends once its last client leaves.
    pub fn attach_to_server(socket_path: &Path) -> Result<Self, CrashError> {
        let slot = ClientSlot::default();
        let handler = attach_handler(&slot)?;
        let _ = slot.set(Client::with_name(SocketName::Path(socket_path))?);
        Ok(Self {
            handler: Some(handler),
            client: slot,
            monitor: None,
        })
    }

    /// Attaches `crash-handler`, starts `<this program> --crash-monitor <socket_path> <dump_dir>` and connects to it
    /// in the background. The monitor's standard input is the pipe that tells it this process still runs.
    ///
    /// `on_settled` hears once whether crashes leave a dump from then on. Dropping the guard before that ends the
    /// monitor, and `on_settled` is not called.
    pub fn start(
        socket_path: &Path,
        dump_dir: &Path,
        on_settled: impl FnOnce(Result<(), CrashError>) + Send + 'static,
    ) -> Option<Self> {
        let slot = ClientSlot::default();
        let started = attach_handler(&slot)
            .and_then(|handler| Ok((handler, spawn_monitor(socket_path, dump_dir)?)));
        let (handler, child) = match started {
            Ok(started) => started,
            Err(err) => {
                on_settled(Err(err));
                return None;
            }
        };
        #[cfg(any(target_os = "linux", target_os = "android"))]
        handler.set_ptracer(Some(child.id()));
        Some(Self {
            handler: Some(handler),
            client: Arc::clone(&slot),
            monitor: Some(Monitor::connect(
                child,
                socket_path.to_path_buf(),
                slot,
                on_settled,
            )),
        })
    }
}

fn attach_handler(slot: &ClientSlot) -> Result<CrashHandler, CrashError> {
    let slot = Arc::clone(slot);
    // SAFETY: The closure runs in signal/exception context and only reads an atomic and invokes
    // minidumper::Client::request_dump, which is designed for crash-handler execution.
    let event = unsafe {
        crash_handler::make_crash_event(move |ctx: &CrashContext| {
            CrashEventResult::Handled(
                slot.get()
                    .is_some_and(|client| client.request_dump(ctx).is_ok()),
            )
        })
    };
    Ok(CrashHandler::attach(event)?)
}

fn spawn_monitor(socket_path: &Path, dump_dir: &Path) -> io::Result<Child> {
    Command::new(std::env::current_exe()?)
        .arg(CRASH_MONITOR_FLAG)
        .arg(socket_path)
        .arg(dump_dir)
        .stdin(Stdio::piped())
        .spawn()
}

impl Monitor {
    fn connect(
        mut child: Child,
        socket_path: PathBuf,
        slot: ClientSlot,
        on_settled: impl FnOnce(Result<(), CrashError>) + Send + 'static,
    ) -> Self {
        let (stop_connecting, stopped) = mpsc::channel();
        let connecting = std::thread::spawn(move || {
            match wait_for_monitor(&mut child, &socket_path, &stopped) {
                Some(Ok(client)) => {
                    let _ = slot.set(client);
                    on_settled(Ok(()));
                }
                Some(Err(err)) => {
                    end_now(&mut child);
                    let _ = fs::remove_file(&socket_path);
                    on_settled(Err(err));
                }
                None => {
                    end_now(&mut child);
                    let _ = fs::remove_file(&socket_path);
                }
            }
            child
        });
        Self {
            stop_connecting,
            connecting,
        }
    }

    fn stop_connecting(self) -> Option<Child> {
        drop(self.stop_connecting);
        self.connecting.join().ok()
    }
}

/// Returns `None` when the guard is dropped first.
fn wait_for_monitor(
    child: &mut Child,
    socket_path: &Path,
    stopped: &Receiver<()>,
) -> Option<Result<Client, CrashError>> {
    let deadline = Instant::now() + MONITOR_CONNECT_TIMEOUT;
    loop {
        if let Ok(client) = Client::with_name(SocketName::Path(socket_path)) {
            return Some(Ok(client));
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Some(Err(CrashError::MonitorEnded(status)));
        }
        if Instant::now() >= deadline {
            return Some(Err(CrashError::MonitorTimeout));
        }
        if stopped.recv_timeout(MONITOR_POLL_INTERVAL) != Err(RecvTimeoutError::Timeout) {
            return None;
        }
    }
}

fn end_now(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for CrashGuard {
    fn drop(&mut self) {
        let child = self.monitor.take().and_then(Monitor::stop_connecting);
        if let Some(client) = self.client.get() {
            let _ = client.send_message(MSG_SHUTDOWN, Vec::new());
        }
        drop(self.handler.take());
        self.client = ClientSlot::default();
        let Some(mut child) = child else {
            return;
        };
        let deadline = Instant::now() + MONITOR_EXIT_GRACE;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        end_now(&mut child);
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
