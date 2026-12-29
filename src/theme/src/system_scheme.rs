use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::{self, JoinHandle};

const MAX_CACHE_BYTES: usize = 64;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// XDG Desktop Portal namespace for appearance settings.
pub const PORTAL_APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";

/// XDG Desktop Portal key for preferred colour scheme.
pub const PORTAL_COLOR_SCHEME_KEY: &str = "color-scheme";

/// Operating system light/dark colour-scheme preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SystemColorScheme {
    #[default]
    Unknown,
    Dark,
    Light,
}

/// Decoded D-Bus value received from the XDG Settings portal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalValue {
    U32(u32),
    String(String),
    Variant(Box<PortalValue>),
    Other,
}

/// Failure modes returned by a [`PortalTransport`] read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalReadError {
    /// Portal does not implement `ReadOne` and caller should try legacy `Read`.
    Unsupported,
    /// Portal service is currently absent or unreachable.
    Unavailable,
}

/// Callback invoked when the portal emits `SettingChanged(namespace, key, value)`.
pub type PortalSignalCallback = Arc<dyn Fn(&str, &str, PortalValue) + Send + Sync>;

/// Callback invoked when the portal service becomes available on the bus.
pub type PortalReadyCallback = Arc<dyn Fn() + Send + Sync>;

/// Callback invoked when [`PortalColourScheme`] observes a scheme change.
pub type SchemeChangeCallback = Arc<dyn Fn(SystemColorScheme) + Send + Sync>;

/// Abstraction over the XDG Settings portal transport for background reads and signals.
pub trait PortalTransport: Send + Sync + 'static {
    fn read_one(&self, namespace: &str, key: &str) -> Result<PortalValue, PortalReadError>;

    fn read_legacy(&self, _namespace: &str, _key: &str) -> Result<PortalValue, PortalReadError> {
        Err(PortalReadError::Unavailable)
    }

    fn subscribe(
        &self,
        on_signal: PortalSignalCallback,
        on_service_ready: PortalReadyCallback,
    ) -> Box<dyn Send + Sync>;
}

struct PortalState {
    scheme: Mutex<SystemColorScheme>,
    pending_read: Mutex<bool>,
    wakeup: Condvar,
    stop: AtomicBool,
    on_change: Mutex<Option<SchemeChangeCallback>>,
}

impl PortalState {
    fn update_scheme(&self, next: SystemColorScheme) {
        let changed = {
            let mut guard = self.scheme.lock().unwrap_or_else(|e| e.into_inner());
            if *guard == next {
                false
            } else {
                *guard = next;
                true
            }
        };
        if changed {
            let cb = self
                .on_change
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(cb) = cb {
                cb(next);
            }
        }
    }

    fn request_read(&self) {
        let mut pending = self.pending_read.lock().unwrap_or_else(|e| e.into_inner());
        *pending = true;
        self.wakeup.notify_one();
    }
}

/// Non-blocking XDG Settings portal colour-scheme watcher with clean worker shutdown.
pub struct PortalColourScheme {
    state: Arc<PortalState>,
    _subscription: Box<dyn Send + Sync>,
    worker: Option<JoinHandle<()>>,
}

impl PortalColourScheme {
    /// Parses an XDG portal `color-scheme` value (`1` = dark, `2` = light, `0`/other = unknown).
    pub fn from_value(value: &PortalValue) -> SystemColorScheme {
        match value {
            PortalValue::U32(1) => SystemColorScheme::Dark,
            PortalValue::U32(2) => SystemColorScheme::Light,
            PortalValue::Variant(inner) => Self::from_value(inner),
            PortalValue::U32(_) | PortalValue::String(_) | PortalValue::Other => {
                SystemColorScheme::Unknown
            }
        }
    }

    /// Starts watching `transport` on a background thread without blocking the caller.
    pub fn new(
        transport: Arc<dyn PortalTransport>,
        initial: SystemColorScheme,
        on_change: Option<SchemeChangeCallback>,
    ) -> Self {
        let state = Arc::new(PortalState {
            scheme: Mutex::new(initial),
            pending_read: Mutex::new(true),
            wakeup: Condvar::new(),
            stop: AtomicBool::new(false),
            on_change: Mutex::new(on_change),
        });

        let weak_signal = Arc::downgrade(&state);
        let on_signal: PortalSignalCallback = Arc::new(move |namespace, key, value| {
            if namespace != PORTAL_APPEARANCE_NAMESPACE || key != PORTAL_COLOR_SCHEME_KEY {
                return;
            }
            if let Some(state) = weak_signal.upgrade() {
                state.update_scheme(Self::from_value(&value));
            }
        });

        let weak_ready = Arc::downgrade(&state);
        let on_ready: PortalReadyCallback = Arc::new(move || {
            if let Some(state) = weak_ready.upgrade() {
                state.request_read();
            }
        });

        let subscription = transport.subscribe(on_signal, on_ready);
        let weak_worker: Weak<PortalState> = Arc::downgrade(&state);
        let worker = thread::Builder::new()
            .name("hikari-portal-scheme".to_owned())
            .spawn(move || {
                loop {
                    let Some(state) = weak_worker.upgrade() else {
                        break;
                    };
                    if state.stop.load(Ordering::Acquire) {
                        break;
                    }
                    let should_read = {
                        let mut pending =
                            state.pending_read.lock().unwrap_or_else(|e| e.into_inner());
                        while !*pending && !state.stop.load(Ordering::Acquire) {
                            pending = state
                                .wakeup
                                .wait(pending)
                                .unwrap_or_else(|e| e.into_inner());
                        }
                        if state.stop.load(Ordering::Acquire) {
                            break;
                        }
                        *pending = false;
                        true
                    };
                    drop(state);

                    if should_read {
                        let result = match transport
                            .read_one(PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY)
                        {
                            Err(PortalReadError::Unsupported) => transport
                                .read_legacy(PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY),
                            other => other,
                        };
                        if let Ok(value) = result
                            && let Some(state) = weak_worker.upgrade()
                            && !state.stop.load(Ordering::Acquire)
                        {
                            state.update_scheme(Self::from_value(&value));
                        }
                    }
                }
            })
            .ok();

        Self {
            state,
            _subscription: subscription,
            worker,
        }
    }

    /// Returns the most recently observed colour scheme.
    pub fn scheme(&self) -> SystemColorScheme {
        *self.state.scheme.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replaces the change listener notified whenever the observed colour scheme changes.
    pub fn set_on_change(&self, on_change: Option<SchemeChangeCallback>) {
        *self
            .state
            .on_change
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = on_change;
    }
}

impl Drop for PortalColourScheme {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        {
            let _guard = self
                .state
                .pending_read
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.state.wakeup.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Reads the cached colour scheme (`light` or `dark`) from `path`, refusing symlinks and oversized files.
pub fn read_cached_scheme(path: &Path) -> SystemColorScheme {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return SystemColorScheme::Unknown;
    };
    if !meta.file_type().is_file() {
        return SystemColorScheme::Unknown;
    }
    let Ok(file) = File::open(path) else {
        return SystemColorScheme::Unknown;
    };
    let mut buf = Vec::new();
    if file
        .take((MAX_CACHE_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() > MAX_CACHE_BYTES
    {
        return SystemColorScheme::Unknown;
    }
    match std::str::from_utf8(&buf).ok().map(str::trim) {
        Some("light") => SystemColorScheme::Light,
        Some("dark") => SystemColorScheme::Dark,
        _ => SystemColorScheme::Unknown,
    }
}

fn replace_file(tmp: &Path, target: &Path) -> io::Result<()> {
    match fs::rename(tmp, target) {
        Ok(()) => Ok(()),
        Err(err) => {
            #[cfg(windows)]
            {
                if let Ok(meta) = fs::symlink_metadata(target)
                    && meta.file_type().is_symlink()
                {
                    return Err(err);
                }
                let _ = fs::remove_file(target);
                fs::rename(tmp, target)
            }
            #[cfg(not(windows))]
            {
                Err(err)
            }
        }
    }
}

/// Atomically writes `light\n` or `dark\n` to `path`, or removes it for `Unknown`, refusing symlink
/// targets.
pub fn write_cached_scheme(path: &Path, scheme: SystemColorScheme) -> bool {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return false;
    }
    let payload: &[u8] = match scheme {
        SystemColorScheme::Light => b"light\n",
        SystemColorScheme::Dark => b"dark\n",
        SystemColorScheme::Unknown => {
            return match fs::remove_file(path) {
                Ok(()) => true,
                Err(err) => err.kind() == io::ErrorKind::NotFound,
            };
        }
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let pid = std::process::id();
    let mut tmp = None;
    let mut file = None;
    for _ in 0..16 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut candidate: OsString = path.as_os_str().to_os_string();
        candidate.push(format!(".tmp.{pid}.{seq}"));
        let candidate_path = std::path::PathBuf::from(candidate);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate_path)
        {
            Ok(f) => {
                tmp = Some(candidate_path);
                file = Some(f);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return false,
        }
    }
    let (Some(tmp_path), Some(mut handle)) = (tmp, file) else {
        return false;
    };
    let result = (|| -> io::Result<()> {
        handle.write_all(payload)?;
        handle.sync_all()?;
        drop(handle);
        replace_file(&tmp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    true
}
