use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Magic header prefix for single-instance hand-off frames.
pub const HANDOFF_MAGIC: &[u8; 15] = b"HIKARISUB-OPEN\x01";
/// Byte sent by the holder once a valid hand-off request frame is decoded.
pub const HANDOFF_ACK: u8 = 1;
/// Prefix byte of the 5-byte commit message sent by the secondary start.
pub const HANDOFF_COMMIT: u8 = 2;
/// Receipt byte sent by the holder once the committed request is accepted.
pub const HANDOFF_TAKEN: u8 = 3;

const VERSION_BASIC: u32 = 1;
const VERSION_WINDOW: u32 = 2;
const VERSION_OPTIONS: u32 = 3;
const MAX_PAYLOAD_BYTES: usize = 1 << 20;
const COMMIT_SIZE: usize = 5;
const HANDED_ON_MAX_BYTES: u64 = 1 << 20;
/// How many starts may try to open one saved list.
pub const HANDED_ON_MAX_TRIES: u32 = 2;

/// Window routing preference forwarded alongside launch files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum WindowRequest {
    #[default]
    Default = 0,
    New = 1,
    Reuse = 2,
}

impl WindowRequest {
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Default),
            1 => Some(Self::New),
            2 => Some(Self::Reuse),
            _ => None,
        }
    }
}

/// Platform endpoints identifying a single-instance lock and listener.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SingleInstanceLocation {
    pub server: String,
    pub lock: String,
}

impl SingleInstanceLocation {
    /// Short name for files that belong to the app at this location.
    pub fn tag(&self) -> String {
        short_hash(&self.server)
    }
}

fn short_hash(text: &str) -> String {
    use std::fmt::Write;
    Sha256::digest(text.as_bytes())[..8]
        .iter()
        .fold(String::with_capacity(16), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// Launch request delivered from a secondary start to the primary instance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SingleInstanceRequest {
    pub files: Vec<String>,
    pub activation_token: String,
    pub window: WindowRequest,
    pub pick_folder: bool,
}

/// Outcome of [`SingleInstance::claim`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleInstanceRole {
    Primary,
    Forwarded,
    Alone,
}

/// Timeout parameters controlling the two-phase hand-off protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SingleInstanceTimings {
    pub read_timeout: Duration,
    pub max_commit_window: Duration,
    pub min_receipt_wait: Duration,
}

impl Default for SingleInstanceTimings {
    fn default() -> Self {
        Self {
            read_timeout: Duration::from_millis(5_000),
            max_commit_window: Duration::from_millis(5_000),
            min_receipt_wait: Duration::from_millis(200),
        }
    }
}

/// Result of attempting to decode a framed hand-off request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeStatus {
    Incomplete,
    Complete(SingleInstanceRequest),
    Malformed,
}

/// Returns `true` when `argument` is a `hikarisub:` application link.
pub fn is_app_link(argument: &str) -> bool {
    argument
        .as_bytes()
        .get(..10)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"hikarisub:"))
}

/// Strips HikariSub's own startup switches, decodes `file:` URLs, preserves `hikarisub:` links,
/// and resolves relative file paths against `working_dir`.
pub fn launch_files(arguments: &[String], working_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut after_double_dash = false;
    while i < arguments.len() {
        let arg = &arguments[i];
        i += 1;
        if !after_double_dash {
            if arg == "--" {
                after_double_dash = true;
                continue;
            }
            if arg == "--version"
                || arg == "-n"
                || arg == "--new-window"
                || arg == "-r"
                || arg == "--reuse-window"
                || arg == "--open-folder"
                || arg.starts_with("--hikari-health=")
                || arg.starts_with("--hikari-updated-from=")
                || arg.starts_with("--export-docs=")
            {
                continue;
            }
            if arg == "--export-docs" {
                if i < arguments.len() {
                    i += 1;
                }
                continue;
            }
            if arg == "--test-plugin" {
                i = (i + 2).min(arguments.len());
                continue;
            }
            if arg == "--hikari-apply-update" {
                i = (i + 4).min(arguments.len());
                continue;
            }
        }
        if arg.is_empty() {
            continue;
        }
        if is_app_link(arg) {
            out.push(arg.clone());
            continue;
        }
        let resolved_str = if arg
            .as_bytes()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file:"))
        {
            let Some(local) = decode_file_url(arg) else {
                continue;
            };
            local
        } else {
            arg.clone()
        };
        let path = Path::new(&resolved_str);
        let full = if path.is_absolute() {
            clean_path(path)
        } else {
            clean_path(&working_dir.join(path))
        };
        out.push(full.to_string_lossy().into_owned());
    }
    out
}

fn decode_file_url(url: &str) -> Option<String> {
    let rest = url.get(5..)?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let path_part = if let Some(after) = rest.strip_prefix("//") {
        let slash = after.find('/')?;
        let host = &after[..slash];
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        &after[slash..]
    } else if rest.starts_with('/') {
        rest
    } else {
        return None;
    };
    let decoded = percent_decode(path_part)?;
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            return Some(decoded[1..].to_owned());
        }
    }
    Some(decoded)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.is_absolute() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[derive(Debug, Serialize, Deserialize)]
struct HandedOnFile {
    kept_secs: i64,
    files: Vec<String>,
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn read_handed_on(file: &File, max_age_secs: i64) -> Vec<String> {
    let mut buf = Vec::new();
    if file
        .take(HANDED_ON_MAX_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() as u64 > HANDED_ON_MAX_BYTES
    {
        return Vec::new();
    }
    let Ok(record) = serde_json::from_slice::<HandedOnFile>(&buf) else {
        return Vec::new();
    };
    let age = now_epoch_secs().saturating_sub(record.kept_secs);
    if age >= 0 && age <= max_age_secs {
        record.files
    } else {
        Vec::new()
    }
}

/// Persists `files` into the handed-on queue at `path` (deduplicating against existing entries).
pub fn save_handed_on(path: &Path, files: &[String]) -> bool {
    save_handed_on_at(path, files, now_epoch_secs())
}

/// Persists `files` into `path` using an explicit Unix timestamp (seconds).
pub fn save_handed_on_at(path: &Path, files: &[String], kept_secs: i64) -> bool {
    let mut kept = File::open(path)
        .map(|file| read_handed_on(&file, i64::MAX))
        .unwrap_or_default();
    for file in files {
        if !kept.contains(file) {
            kept.push(file.clone());
        }
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err() {
        return false;
    }
    let record = HandedOnFile {
        kept_secs,
        files: kept,
    };
    let Ok(bytes) = serde_json::to_vec(&record) else {
        return false;
    };
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".tmp.{}", std::process::id()));
    let tmp = PathBuf::from(tmp_os);
    let Ok(mut out) = File::create(&tmp) else {
        return false;
    };
    if out.write_all(&bytes).is_err() || out.sync_all().is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    drop(out);
    if fs::rename(&tmp, path).is_err() {
        #[cfg(windows)]
        let replaced = if path.exists() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path).is_ok()
        } else {
            false
        };
        #[cfg(not(windows))]
        let replaced = false;
        if !replaced {
            let _ = fs::remove_file(&tmp);
            return false;
        }
    }
    true
}

/// Files with the locked lists they came from. The lists stay on disk until [`Self::finish`];
/// if this start dies first, a later one takes them again.
#[derive(Debug, Default)]
pub struct KeptFiles {
    files: Vec<String>,
    lists: Vec<(PathBuf, File)>,
}

impl KeptFiles {
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// Removes the lists, once nothing needs their files any more.
    pub fn finish(self) {
        for (path, _lock) in &self.lists {
            let _ = fs::remove_file(path);
        }
    }

    fn add(&mut self, files: Vec<String>, list: (PathBuf, File)) {
        for file in files {
            if !self.files.contains(&file) {
                self.files.push(file);
            }
        }
        self.lists.push(list);
    }
}

/// Files earlier starts left behind.
#[derive(Debug, Default)]
pub struct HandedOn {
    /// To finish once the files are open, passed on or saved again.
    pub to_open: KeptFiles,
    /// Files that [`HANDED_ON_MAX_TRIES`] starts ended before opening. To finish once the user has been told.
    pub given_up: KeptFiles,
}

/// Claims the list at `path` and those of starts that died with one, dropping lists older than `max_age_secs`.
pub fn take_handed_on(path: &Path, max_age_secs: i64) -> HandedOn {
    let mut taken = HandedOn::default();
    let (Some(folder), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return taken;
    };
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| now.as_nanos());
    let claimed = |tries: u32, id: &str| folder.join(format!("{name}.{tries}.{id}"));
    let _ = fs::rename(
        path,
        claimed(0, &format!("{id:032x}-{}", std::process::id())),
    );

    let Ok(entries) = fs::read_dir(folder) else {
        return taken;
    };
    let mut lists: Vec<(String, u32)> = entries
        .flatten()
        .filter_map(|entry| {
            let entry = entry.file_name();
            let (tries, id) = entry
                .to_str()?
                .strip_prefix(name)?
                .strip_prefix('.')?
                .split_once('.')?;
            Some((id.to_owned(), tries.parse().ok()?))
        })
        .collect();
    lists.sort();
    for (id, tries) in lists {
        let found = claimed(tries, &id);
        let Ok(lock) = File::open(&found) else {
            continue;
        };
        if lock.try_lock().is_err() {
            continue;
        }
        let own = claimed(tries + 1, &id);
        // MUST KILL: only this rename proves the list is ours; another start may have finished it before we got the lock
        if fs::rename(&found, &own).is_err() {
            continue;
        }
        let files = read_handed_on(&lock, max_age_secs);
        if files.is_empty() {
            let _ = fs::remove_file(&own);
        } else if tries < HANDED_ON_MAX_TRIES {
            taken.to_open.add(files, (own, lock));
        } else {
            taken.given_up.add(files, (own, lock));
        }
    }
    taken
}

fn write_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u32).to_be_bytes());
    buf.extend_from_slice(s.as_bytes());
}

fn read_u32(slice: &[u8], cursor: &mut usize) -> Option<u32> {
    let end = cursor.checked_add(4)?;
    let bytes: [u8; 4] = slice.get(*cursor..end)?.try_into().ok()?;
    *cursor = end;
    Some(u32::from_be_bytes(bytes))
}

fn read_i32(slice: &[u8], cursor: &mut usize) -> Option<i32> {
    let end = cursor.checked_add(4)?;
    let bytes: [u8; 4] = slice.get(*cursor..end)?.try_into().ok()?;
    *cursor = end;
    Some(i32::from_be_bytes(bytes))
}

fn read_str(slice: &[u8], cursor: &mut usize) -> Option<String> {
    let len = read_u32(slice, cursor)? as usize;
    let end = cursor.checked_add(len)?;
    let bytes = slice.get(*cursor..end)?;
    *cursor = end;
    std::str::from_utf8(bytes).ok().map(ToOwned::to_owned)
}

fn wrap_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(HANDOFF_MAGIC.len() + 4 + payload.len());
    frame.extend_from_slice(HANDOFF_MAGIC);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

/// Encodes `request` into a framed hand-off packet.
pub fn encode_request(request: &SingleInstanceRequest) -> Vec<u8> {
    let mut payload = Vec::new();
    let version = if request.pick_folder {
        VERSION_OPTIONS
    } else if request.window == WindowRequest::Default {
        VERSION_BASIC
    } else {
        VERSION_WINDOW
    };
    payload.extend_from_slice(&version.to_be_bytes());
    payload.extend_from_slice(&(request.files.len() as u32).to_be_bytes());
    for file in &request.files {
        write_str(&mut payload, file);
    }
    write_str(&mut payload, &request.activation_token);
    if version == VERSION_WINDOW {
        payload.extend_from_slice(&(request.window as i32).to_be_bytes());
    } else if version == VERSION_OPTIONS {
        let mut options = BTreeMap::new();
        options.insert("pick-folder", "1".to_owned());
        if request.window != WindowRequest::Default {
            options.insert("window", (request.window as i32).to_string());
        }
        payload.extend_from_slice(&(options.len() as u32).to_be_bytes());
        for (k, v) in options {
            write_str(&mut payload, k);
            write_str(&mut payload, &v);
        }
    }
    wrap_frame(&payload)
}

/// Encodes a version-3 options hand-off packet (useful for testing option negotiation).
pub fn encode_options_request(
    files: &[String],
    activation_token: &str,
    options: &BTreeMap<String, String>,
) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&VERSION_OPTIONS.to_be_bytes());
    payload.extend_from_slice(&(files.len() as u32).to_be_bytes());
    for file in files {
        write_str(&mut payload, file);
    }
    write_str(&mut payload, activation_token);
    payload.extend_from_slice(&(options.len() as u32).to_be_bytes());
    for (k, v) in options {
        write_str(&mut payload, k);
        write_str(&mut payload, v);
    }
    wrap_frame(&payload)
}

/// Encodes the 5-byte commit message carrying the sender's receipt wait budget in milliseconds.
pub fn encode_commit(wait_ms: u32) -> [u8; COMMIT_SIZE] {
    let mut out = [0u8; COMMIT_SIZE];
    out[0] = HANDOFF_COMMIT;
    out[1..5].copy_from_slice(&wait_ms.to_be_bytes());
    out
}

/// Decodes a framed hand-off packet from `buffer`.
pub fn decode_request(buffer: &[u8]) -> DecodeStatus {
    let prefix_len = buffer.len().min(HANDOFF_MAGIC.len());
    if buffer[..prefix_len] != HANDOFF_MAGIC[..prefix_len] {
        return DecodeStatus::Malformed;
    }
    let header_len = HANDOFF_MAGIC.len() + 4;
    if buffer.len() < header_len {
        return DecodeStatus::Incomplete;
    }
    let size = u32::from_be_bytes(
        buffer[HANDOFF_MAGIC.len()..header_len]
            .try_into()
            .unwrap_or([0; 4]),
    ) as usize;
    if size > MAX_PAYLOAD_BYTES {
        return DecodeStatus::Malformed;
    }
    let total = match header_len.checked_add(size) {
        Some(t) => t,
        None => return DecodeStatus::Malformed,
    };
    if buffer.len() < total {
        return DecodeStatus::Incomplete;
    }
    if buffer.len() > total {
        return DecodeStatus::Malformed;
    }
    let payload = &buffer[header_len..total];
    let mut cursor = 0usize;
    let Some(version) = read_u32(payload, &mut cursor) else {
        return DecodeStatus::Malformed;
    };
    let Some(file_count) = read_u32(payload, &mut cursor) else {
        return DecodeStatus::Malformed;
    };
    let mut files = Vec::with_capacity((file_count as usize).min(1024));
    for _ in 0..file_count {
        let Some(f) = read_str(payload, &mut cursor) else {
            return DecodeStatus::Malformed;
        };
        files.push(f);
    }
    let Some(activation_token) = read_str(payload, &mut cursor) else {
        return DecodeStatus::Malformed;
    };
    let mut window = WindowRequest::Default;
    let mut pick_folder = false;
    match version {
        VERSION_BASIC => {}
        VERSION_WINDOW => {
            let Some(raw) = read_i32(payload, &mut cursor) else {
                return DecodeStatus::Malformed;
            };
            let Some(parsed) = WindowRequest::from_i32(raw) else {
                return DecodeStatus::Malformed;
            };
            window = parsed;
        }
        VERSION_OPTIONS => {
            let Some(opt_count) = read_u32(payload, &mut cursor) else {
                return DecodeStatus::Malformed;
            };
            for _ in 0..opt_count {
                let Some(key) = read_str(payload, &mut cursor) else {
                    return DecodeStatus::Malformed;
                };
                let Some(val) = read_str(payload, &mut cursor) else {
                    return DecodeStatus::Malformed;
                };
                if key == "window" {
                    let Ok(raw) = val.parse::<i32>() else {
                        return DecodeStatus::Malformed;
                    };
                    let Some(parsed) = WindowRequest::from_i32(raw) else {
                        return DecodeStatus::Malformed;
                    };
                    window = parsed;
                } else if key == "pick-folder" {
                    match val.as_str() {
                        "0" => pick_folder = false,
                        "1" => pick_folder = true,
                        _ => return DecodeStatus::Malformed,
                    }
                }
            }
        }
        _ => return DecodeStatus::Malformed,
    }
    if cursor != payload.len() {
        return DecodeStatus::Malformed;
    }
    DecodeStatus::Complete(SingleInstanceRequest {
        files,
        activation_token,
        window,
        pick_folder,
    })
}

/// Called on a connection's thread when a request waits for [`SingleInstance::drain_requests`].
pub type RequestCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct WaitingRequests {
    list: Mutex<WaitingList>,
    changed: Condvar,
}

#[derive(Default)]
struct WaitingList {
    next_id: u64,
    open: Vec<WaitingRequest>,
}

struct WaitingRequest {
    id: u64,
    deadline: Instant,
    request: SingleInstanceRequest,
}

impl WaitingRequests {
    fn add(&self, request: SingleInstanceRequest, deadline: Instant) -> u64 {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let id = list.next_id;
        list.next_id += 1;
        list.open.push(WaitingRequest {
            id,
            deadline,
            request,
        });
        id
    }

    fn take_in_time(&self) -> Vec<SingleInstanceRequest> {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let in_time: Vec<WaitingRequest> = list
            .open
            .extract_if(.., |waiting| now < waiting.deadline)
            .collect();
        self.changed.notify_all();
        in_time.into_iter().map(|waiting| waiting.request).collect()
    }

    fn wake_all(&self) {
        let _list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        self.changed.notify_all();
    }

    /// Whether `id` was taken before its deadline or `stop`; if not, it can't be taken any more.
    fn wait_taken(&self, id: u64, stop: &AtomicBool) -> bool {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let Some(at) = list.open.iter().position(|open| open.id == id) else {
                return true;
            };
            let deadline = list.open[at].deadline;
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || stop.load(Ordering::Acquire) {
                list.open.remove(at);
                return false;
            }
            list = self
                .changed
                .wait_timeout(list, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

struct PauseGate {
    paused: Mutex<bool>,
    cv: Condvar,
}

impl PauseGate {
    fn new() -> Self {
        Self {
            paused: Mutex::new(false),
            cv: Condvar::new(),
        }
    }

    fn set_paused(&self, paused: bool) {
        let mut guard = self.paused.lock().unwrap_or_else(|e| e.into_inner());
        *guard = paused;
        if !paused {
            self.cv.notify_all();
        }
    }

    fn wait_while_paused(&self, stop: &AtomicBool) {
        let mut guard = self.paused.lock().unwrap_or_else(|e| e.into_inner());
        while *guard && !stop.load(Ordering::Acquire) {
            let (next, _) = self
                .cv
                .wait_timeout(guard, Duration::from_millis(10))
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
        }
    }
}

struct ServerState {
    stop: AtomicBool,
    listening: AtomicBool,
    timings: SingleInstanceTimings,
    pause: PauseGate,
    waiting: WaitingRequests,
    callback: Mutex<Option<RequestCallback>>,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

impl ServerState {
    fn offer(&self, request: SingleInstanceRequest, deadline: Instant) -> bool {
        let id = self.waiting.add(request, deadline);
        let cb = self
            .callback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(cb) = cb {
            cb();
        }
        self.waiting.wait_taken(id, &self.stop)
    }
}

/// Single-instance coordinator with OS lock ownership, peer trust checks, and two-phase commit hand-off.
pub struct SingleInstance {
    location: SingleInstanceLocation,
    timings: SingleInstanceTimings,
    state: Arc<ServerState>,
    lock: Mutex<Option<platform::InstanceLock>>,
    accept_thread: Mutex<Option<JoinHandle<()>>>,
}

impl SingleInstance {
    /// Derives the per-user, per-session lock and server endpoint for the current OS session.
    pub fn for_session() -> Option<SingleInstanceLocation> {
        platform::for_session(None)
    }

    /// Like [`Self::for_session`], but shared only by starts that use the same user folder.
    pub fn for_session_and_folder(folder: &Path) -> Option<SingleInstanceLocation> {
        platform::for_session(Some(folder))
    }

    /// Derives the Unix session lock and server endpoint from explicit environment values.
    #[cfg(unix)]
    pub fn for_session_with_env(
        wayland_display: Option<&str>,
        display: Option<&str>,
        xdg_runtime_dir: Option<&str>,
    ) -> Option<SingleInstanceLocation> {
        platform::for_session_with_env(None, wayland_display, display, xdg_runtime_dir)
    }

    /// Returns `false` on Windows above medium integrity (or when integrity cannot be read), `true` elsewhere.
    pub fn trusts_user_files() -> bool {
        platform::trusts_user_files()
    }

    /// Creates a coordinator for `location` using default timings.
    pub fn new(location: SingleInstanceLocation) -> Self {
        Self::with_timings(location, SingleInstanceTimings::default())
    }

    /// Creates a coordinator for `location` with custom protocol timings.
    pub fn with_timings(location: SingleInstanceLocation, timings: SingleInstanceTimings) -> Self {
        let state = Arc::new(ServerState {
            stop: AtomicBool::new(false),
            listening: AtomicBool::new(false),
            timings,
            pause: PauseGate::new(),
            waiting: WaitingRequests::default(),
            callback: Mutex::new(None),
            workers: Mutex::new(Vec::new()),
        });
        Self {
            location,
            timings,
            state,
            lock: Mutex::new(None),
            accept_thread: Mutex::new(None),
        }
    }

    /// Registers a callback that asks the app to call [`Self::drain_requests`].
    pub fn set_on_request(&self, cb: RequestCallback) {
        *self
            .state
            .callback
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(cb);
    }

    /// Pauses or resumes request/commit processing in the listener (used to test timeout and late-commit paths).
    pub fn set_reads_paused(&self, paused: bool) {
        self.state.pause.set_paused(paused);
    }

    /// Returns whether this instance is currently listening as the primary holder.
    pub fn listening(&self) -> bool {
        self.state.listening.load(Ordering::Acquire)
    }

    /// Accepts all waiting requests. The caller must open their files: only now are the later starts told
    /// that they were taken. A request that isn't accepted in time stays with the start that sent it.
    pub fn drain_requests(&self) -> Vec<SingleInstanceRequest> {
        self.state.waiting.take_in_time()
    }

    /// Attempts to claim primary ownership, or forward `request` to the running primary within `timeout`.
    pub fn claim(
        &self,
        request: &SingleInstanceRequest,
        hand_over: bool,
        timeout: Duration,
    ) -> SingleInstanceRole {
        if self.location.server.is_empty() || self.location.lock.is_empty() {
            return SingleInstanceRole::Alone;
        }
        if self.try_lock() {
            return self.serve();
        }
        if !hand_over {
            return SingleInstanceRole::Alone;
        }
        let started = Instant::now();
        loop {
            let remaining = timeout.saturating_sub(started.elapsed());
            if self.hand_over(request, remaining) {
                return SingleInstanceRole::Forwarded;
            }
            if self.try_lock() {
                return self.serve();
            }
            if started.elapsed() >= timeout {
                return SingleInstanceRole::Alone;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Attempts to claim primary ownership for an instance currently running alone.
    pub fn reclaim(&self) -> bool {
        if self.listening() {
            return true;
        }
        if self.location.server.is_empty() || self.location.lock.is_empty() || !self.try_lock() {
            return false;
        }
        self.serve() == SingleInstanceRole::Primary
    }

    /// Stops listening, refuses requests that weren't accepted, lets taken receipts flush, and releases the OS lock.
    pub fn release(&self) {
        self.state.stop.store(true, Ordering::Release);
        self.state.listening.store(false, Ordering::Release);
        self.state.pause.set_paused(false);
        self.state.waiting.wake_all();

        let current_id = thread::current().id();
        let accept = self
            .accept_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let served = accept.is_some();
        if let Some(handle) = accept {
            platform::wake_listener(&self.location.server);
            if handle.thread().id() != current_id {
                let _ = handle.join();
            }
        }

        let workers: Vec<JoinHandle<()>> = {
            let mut list = self.state.workers.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *list)
        };
        for handle in workers {
            if handle.thread().id() != current_id {
                let _ = handle.join();
            }
        }

        if served {
            platform::cleanup_server_endpoint(&self.location.server);
        }
        self.unlock();
    }

    fn try_lock(&self) -> bool {
        let mut guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return true;
        }
        if let Some(acquired) = platform::InstanceLock::try_acquire(&self.location.lock) {
            *guard = Some(acquired);
            true
        } else {
            false
        }
    }

    fn unlock(&self) {
        let mut guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    fn serve(&self) -> SingleInstanceRole {
        self.state.stop.store(false, Ordering::Release);
        let Ok(listener) = platform::Listener::bind(&self.location.server) else {
            self.unlock();
            return SingleInstanceRole::Alone;
        };
        self.state.listening.store(true, Ordering::Release);
        let state = Arc::clone(&self.state);
        match thread::Builder::new()
            .name("hikari-single-instance-accept".to_owned())
            .spawn(move || accept_loop(listener, state))
        {
            Ok(handle) => {
                *self.accept_thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
                SingleInstanceRole::Primary
            }
            Err(_) => {
                self.state.listening.store(false, Ordering::Release);
                self.unlock();
                SingleInstanceRole::Alone
            }
        }
    }

    fn hand_over(&self, request: &SingleInstanceRequest, timeout: Duration) -> bool {
        let connect_timeout = timeout.min(Duration::from_secs(1));
        let Ok(mut conn) = platform::ClientStream::connect(&self.location.server, connect_timeout)
        else {
            return false;
        };
        if !conn.verify_server() {
            return false;
        }
        let started = Instant::now();
        let left = || timeout.saturating_sub(started.elapsed());
        let frame = encode_request(request);
        if conn.write_all_timeout(&frame, left()).is_err() {
            return false;
        }
        let mut ack = [0u8; 1];
        if conn.read_exact_timeout(&mut ack, left()).is_err() || ack[0] != HANDOFF_ACK {
            return false;
        }
        let max_wait = self.timings.max_commit_window.saturating_mul(2);
        let wait = left().clamp(self.timings.min_receipt_wait, max_wait);
        let commit = encode_commit(wait.as_millis().min(u32::MAX as u128) as u32);
        if conn.write_all_timeout(&commit, wait).is_err() {
            return false;
        }
        let mut receipt = [0u8; 1];
        conn.read_exact_timeout(&mut receipt, wait).is_ok() && receipt[0] == HANDOFF_TAKEN
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.release();
    }
}

fn accept_loop(mut listener: platform::Listener, state: Arc<ServerState>) {
    while !state.stop.load(Ordering::Acquire) {
        let stream = match listener.accept_poll() {
            Ok(stream) => stream,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(_) => {
                if state.stop.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
                continue;
            }
        };
        if state.stop.load(Ordering::Acquire) {
            break;
        }
        let worker_state = Arc::clone(&state);
        if let Ok(handle) = thread::Builder::new()
            .name("hikari-single-instance-conn".to_owned())
            .spawn(move || handle_connection(stream, worker_state))
        {
            let mut workers = state.workers.lock().unwrap_or_else(|e| e.into_inner());
            workers.retain(|h| !h.is_finished());
            workers.push(handle);
        }
    }
}

fn handle_connection(mut stream: platform::ServerStream, state: Arc<ServerState>) {
    if !stream.verify_client() {
        return;
    }
    let read_deadline = Instant::now() + state.timings.read_timeout;
    let mut buf = Vec::new();
    let request = loop {
        state.pause.wait_while_paused(&state.stop);
        if state.stop.load(Ordering::Acquire) {
            return;
        }
        let remaining = read_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let slice_wait = remaining.min(Duration::from_millis(25));
        let mut chunk = [0u8; 4096];
        match stream.read_chunk_timeout(&mut chunk, slice_wait) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > HANDOFF_MAGIC.len() + 4 + MAX_PAYLOAD_BYTES {
                    return;
                }
                match decode_request(&buf) {
                    DecodeStatus::Complete(req) => break req,
                    DecodeStatus::Malformed => return,
                    DecodeStatus::Incomplete => {}
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
    };

    if state.stop.load(Ordering::Acquire) {
        return;
    }
    let acked_at = Instant::now();
    if stream.write_all(&[HANDOFF_ACK]).is_err() {
        return;
    }

    let commit_deadline = acked_at + state.timings.max_commit_window;
    let mut commit_buf = Vec::with_capacity(COMMIT_SIZE + 1);
    while commit_buf.len() < COMMIT_SIZE {
        state.pause.wait_while_paused(&state.stop);
        if state.stop.load(Ordering::Acquire) {
            return;
        }
        let remaining = commit_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let slice_wait = remaining.min(Duration::from_millis(25));
        let mut chunk = [0u8; 16];
        match stream.read_chunk_timeout(&mut chunk, slice_wait) {
            Ok(0) => return,
            Ok(n) => {
                commit_buf.extend_from_slice(&chunk[..n]);
                if commit_buf.len() > COMMIT_SIZE {
                    return;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
    }

    state.pause.wait_while_paused(&state.stop);
    if state.stop.load(Ordering::Acquire)
        || commit_buf.len() != COMMIT_SIZE
        || commit_buf[0] != HANDOFF_COMMIT
    {
        return;
    }
    let wait_ms = u32::from_be_bytes([commit_buf[1], commit_buf[2], commit_buf[3], commit_buf[4]]);
    let half_wait = Duration::from_millis(u64::from(wait_ms) / 2);
    let window = half_wait.min(state.timings.max_commit_window);
    if acked_at.elapsed() > window {
        return;
    }

    let max_left = state.timings.max_commit_window.saturating_mul(2);
    let left = Duration::from_millis(u64::from(wait_ms)).min(max_left);
    if !state.offer(request, acked_at + window) {
        return;
    }
    let taken_until = Instant::now() + left;
    if stream.write_all(&[HANDOFF_TAKEN]).is_err() {
        return;
    }

    let mut drain = [0u8; 64];
    while Instant::now() < taken_until {
        let remaining = taken_until.saturating_duration_since(Instant::now());
        let step = remaining.min(Duration::from_millis(50));
        match stream.read_chunk_timeout(&mut drain, step) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
}

/// Connects a raw local socket/pipe client to `server` (used by wire-level protocol tests).
pub fn connect_raw_client(server: &str, timeout: Duration) -> io::Result<RawClientStream> {
    platform::ClientStream::connect(server, timeout).map(RawClientStream)
}

/// Raw client stream to a [`SingleInstance`] listener for low-level framing tests.
pub struct RawClientStream(platform::ClientStream);

#[cfg(windows)]
pub use platform::{current_process_is_elevated, current_session_id, spawn_at_low_integrity};

impl RawClientStream {
    pub fn write_all_timeout(&mut self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
        self.0.write_all_timeout(bytes, timeout)
    }

    pub fn read_chunk_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.0.read_chunk_timeout(buf, timeout)
    }
}

/// Raw server listener on the platform's single-instance transport (for protocol fault tests).
pub struct RawServerListener(platform::Listener);

impl RawServerListener {
    pub fn bind(server: &str) -> io::Result<Self> {
        platform::Listener::bind(server).map(Self)
    }

    pub fn accept(&mut self) -> io::Result<RawServerStream> {
        self.0.accept().map(RawServerStream)
    }
}

/// Raw accepted connection from [`RawServerListener`].
pub struct RawServerStream(platform::ServerStream);

impl RawServerStream {
    pub fn read_chunk_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.0.read_chunk_timeout(buf, timeout)
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes)
    }
}

#[cfg(unix)]
mod platform {
    use super::{SingleInstanceLocation, clean_path, short_hash};
    use std::ffi::CString;
    use std::fs;
    use std::io::{self, Read, Write};
    use std::os::fd::{AsRawFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::time::{Duration, Instant};

    pub struct InstanceLock {
        fd: RawFd,
    }

    impl InstanceLock {
        pub fn try_acquire(lock_path: &str) -> Option<Self> {
            let path = Path::new(lock_path);
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = fs::create_dir_all(parent);
            }
            let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
            // SAFETY: Opening a NUL-terminated path with O_NOFOLLOW | O_CLOEXEC and mode 0600.
            let fd = unsafe {
                libc::open(
                    cpath.as_ptr(),
                    libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                    0o600,
                )
            };
            if fd < 0 {
                return None;
            }
            // SAFETY: `fd` is an open file descriptor owned by this function.
            let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                // SAFETY: Closing the newly opened fd on lock failure.
                unsafe { libc::close(fd) };
                return None;
            }
            Some(Self { fd })
        }
    }

    impl Drop for InstanceLock {
        fn drop(&mut self) {
            if self.fd >= 0 {
                // SAFETY: `self.fd` is owned exclusively by `InstanceLock`; explicit LOCK_UN releases immediately even across concurrent fork().
                unsafe {
                    libc::flock(self.fd, libc::LOCK_UN);
                    libc::close(self.fd);
                }
                self.fd = -1;
            }
        }
    }

    pub struct Listener {
        inner: UnixListener,
    }

    impl Listener {
        pub fn bind(server: &str) -> io::Result<Self> {
            let path = Path::new(server);
            let _ = fs::remove_file(path);
            let inner = UnixListener::bind(path)?;
            inner.set_nonblocking(true)?;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            Ok(Self { inner })
        }

        pub fn accept_poll(&mut self) -> io::Result<ServerStream> {
            let mut pfd = libc::pollfd {
                fd: self.inner.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: Polling valid UnixListener file descriptor for up to 25 ms.
            let rc = unsafe { libc::poll(&raw mut pfd, 1, 25) };
            if rc == 0 {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "accept timed out"));
            }
            if rc < 0 {
                return Err(io::Error::last_os_error());
            }
            let (stream, _) = self.inner.accept()?;
            stream.set_nonblocking(false)?;
            Ok(ServerStream { inner: stream })
        }

        pub fn accept(&mut self) -> io::Result<ServerStream> {
            loop {
                match self.accept_poll() {
                    Ok(stream) => return Ok(stream),
                    Err(err)
                        if matches!(
                            err.kind(),
                            io::ErrorKind::TimedOut
                                | io::ErrorKind::WouldBlock
                                | io::ErrorKind::Interrupted
                        ) => {}
                    Err(err) => return Err(err),
                }
            }
        }
    }

    pub struct ServerStream {
        inner: UnixStream,
    }

    impl ServerStream {
        pub fn verify_client(&self) -> bool {
            same_user_fd(self.inner.as_raw_fd())
        }

        pub fn read_chunk_timeout(
            &mut self,
            buf: &mut [u8],
            timeout: Duration,
        ) -> io::Result<usize> {
            self.inner
                .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
            self.inner.read(buf)
        }

        pub fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.inner.write_all(bytes)?;
            self.inner.flush()
        }
    }

    pub struct ClientStream {
        inner: UnixStream,
    }

    impl ClientStream {
        pub fn connect(server: &str, timeout: Duration) -> io::Result<Self> {
            let deadline = Instant::now() + timeout;
            loop {
                match UnixStream::connect(server) {
                    Ok(inner) => return Ok(Self { inner }),
                    Err(err)
                        if matches!(
                            err.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(err) => return Err(err),
                }
            }
        }

        pub fn verify_server(&self) -> bool {
            same_user_fd(self.inner.as_raw_fd())
        }

        pub fn write_all_timeout(&mut self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
            self.inner
                .set_write_timeout(Some(timeout.max(Duration::from_millis(1))))?;
            self.inner.write_all(bytes)?;
            self.inner.flush()
        }

        pub fn read_exact_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<()> {
            let deadline = Instant::now() + timeout;
            let mut offset = 0;
            while offset < buf.len() {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "read timed out"));
                }
                self.inner.set_read_timeout(Some(left))?;
                match self.inner.read(&mut buf[offset..]) {
                    Ok(0) => {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "peer disconnected",
                        ));
                    }
                    Ok(n) => offset += n,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) => return Err(err),
                }
            }
            Ok(())
        }

        pub fn read_chunk_timeout(
            &mut self,
            buf: &mut [u8],
            timeout: Duration,
        ) -> io::Result<usize> {
            self.inner
                .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
            self.inner.read(buf)
        }
    }

    pub fn wake_listener(server: &str) {
        let _ = UnixStream::connect(server);
    }

    pub fn cleanup_server_endpoint(server: &str) {
        let _ = fs::remove_file(server);
    }

    fn same_user_fd(fd: RawFd) -> bool {
        #[cfg(target_os = "linux")]
        {
            let mut cred = libc::ucred {
                pid: 0,
                uid: 0,
                gid: 0,
            };
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            // SAFETY: Querying SO_PEERCRED on a connected Unix stream fd into a properly sized `libc::ucred`.
            let rc = unsafe {
                libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_PEERCRED,
                    (&raw mut cred).cast(),
                    &raw mut len,
                )
            };
            if rc != 0 {
                return false;
            }
            // SAFETY: `getuid` has no preconditions.
            cred.uid == unsafe { libc::getuid() }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = fd;
            true
        }
    }

    fn private_folder(path: &Path, create: bool) -> bool {
        if create {
            let _ = fs::create_dir(path);
            let folder = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(path);
            if let Ok(folder) = folder {
                let _ = folder.set_permissions(fs::Permissions::from_mode(0o700));
            }
        }
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        // SAFETY: `getuid` has no preconditions.
        let uid = unsafe { libc::getuid() };
        meta.file_type().is_dir() && meta.uid() == uid && (meta.mode() & 0o777) == 0o700
    }

    fn session_display(
        wayland_display: Option<&str>,
        display: Option<&str>,
        xdg_runtime_dir: Option<&str>,
    ) -> String {
        if let Some(wayland) = wayland_display
            && !wayland.is_empty()
        {
            let path = Path::new(wayland);
            let full = if !path.is_absolute()
                && let Some(runtime) = xdg_runtime_dir
                && !runtime.is_empty()
            {
                clean_path(&Path::new(runtime).join(path))
            } else {
                clean_path(path)
            };
            return format!("wayland:{}", full.to_string_lossy());
        }
        let mut disp = display.unwrap_or("").to_owned();
        if let Some(colon) = disp.rfind(':') {
            let mut host = disp[..colon].to_owned();
            let mut number = disp[colon + 1..].to_owned();
            if let Some(dot) = number.find('.') {
                number.truncate(dot);
            }
            if host == "unix" {
                host.clear();
            }
            disp = format!("{host}:{number}");
        }
        format!("x11:{disp}")
    }

    fn fits_socket(path: &str) -> bool {
        let max_sun = std::mem::size_of_val(
            &libc::sockaddr_un {
                sun_family: 0,
                sun_path: [0; 108],
            }
            .sun_path,
        );
        path.len() < max_sun
    }

    pub fn for_session(folder: Option<&Path>) -> Option<SingleInstanceLocation> {
        let wayland = std::env::var("WAYLAND_DISPLAY").ok();
        let display = std::env::var("DISPLAY").ok();
        let runtime = std::env::var("XDG_RUNTIME_DIR").ok();
        for_session_with_env(
            folder,
            wayland.as_deref(),
            display.as_deref(),
            runtime.as_deref(),
        )
    }

    pub fn for_session_with_env(
        folder: Option<&Path>,
        wayland_display: Option<&str>,
        display: Option<&str>,
        xdg_runtime_dir: Option<&str>,
    ) -> Option<SingleInstanceLocation> {
        const PREFIX: &str = "io.github.altqx.HikariSub.Instance-";
        let mut session = session_display(wayland_display, display, xdg_runtime_dir);
        if let Some(folder) = folder {
            session.push_str(&format!("\n{}", folder.to_string_lossy()));
        }
        let tag = short_hash(&session);
        let make = |folder: &Path| {
            let base = format!("{}/{PREFIX}{tag}", folder.to_string_lossy());
            SingleInstanceLocation {
                server: format!("{base}.socket"),
                lock: format!("{base}.lock"),
            }
        };
        if let Some(runtime) = xdg_runtime_dir
            && !runtime.is_empty()
        {
            let rt_path = Path::new(runtime);
            if rt_path.is_absolute() {
                let candidate = make(rt_path);
                if fits_socket(&candidate.server) && private_folder(rt_path, false) {
                    return Some(candidate);
                }
            }
        }
        // SAFETY: `getuid` has no preconditions.
        let uid = unsafe { libc::getuid() };
        let own = std::env::temp_dir().join(format!("hikarisub-{uid}"));
        let candidate = make(&own);
        if fits_socket(&candidate.server) && private_folder(&own, true) {
            return Some(candidate);
        }
        None
    }

    pub fn trusts_user_files() -> bool {
        true
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_link_in_place_of_the_private_folder_leaves_its_target_alone() {
            let dir = std::env::temp_dir().join(format!("hk-private-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let (shared, link) = (dir.join("shared"), dir.join("link"));
            fs::create_dir_all(&shared).unwrap();
            fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
            std::os::unix::fs::symlink(&shared, &link).unwrap();
            let mode = || fs::metadata(&shared).unwrap().mode() & 0o777;

            assert!(!private_folder(&link, true));
            assert_eq!(mode(), 0o755);
            assert!(private_folder(&shared, true));
            assert_eq!(mode(), 0o700);
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::{SingleInstanceLocation, short_hash};
    use crate::user_alone::current_user_sid_string;
    use std::collections::HashSet;
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
        PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
        TOKEN_USER, TokenIntegrityLevel, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
        GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::SystemServices::SECURITY_MANDATORY_MEDIUM_RID;
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, GetCurrentProcess, GetCurrentProcessId, OpenProcess,
        OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, ReleaseMutex, ResetEvent,
        WaitForSingleObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    struct EventHandle(HANDLE);

    impl EventHandle {
        fn new_manual_reset() -> io::Result<Self> {
            // SAFETY: Creating an unnamed manual-reset unsignaled Win32 event.
            let handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
            if handle.is_null() {
                Err(io::Error::last_os_error())
            } else {
                Ok(Self(handle))
            }
        }
    }

    impl Drop for EventHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Closing valid event handle created by CreateEventW.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn pipe_path(server: &str) -> String {
        if server.starts_with(r"\\.\pipe\") {
            server.to_owned()
        } else {
            format!(r"\\.\pipe\{server}")
        }
    }

    fn token_user_buf(process: HANDLE) -> Option<Vec<u8>> {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: Opening process token with TOKEN_QUERY and valid out-pointer.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 || token.is_null() {
            return None;
        }
        let mut size = 0u32;
        // SAFETY: Probing required buffer size for TokenUser.
        unsafe { GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut size) };
        let mut buf = vec![0u8; size as usize];
        // SAFETY: `buf` has `size` bytes as reported by GetTokenInformation.
        let ok = size > 0
            && unsafe {
                GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut size)
            } != 0;
        // SAFETY: Closing opened token handle.
        unsafe { CloseHandle(token) };
        ok.then_some(buf)
    }

    fn integrity_level(process: HANDLE) -> u32 {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: Opening process token with TOKEN_QUERY.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 || token.is_null() {
            return 0;
        }
        let mut size = 0u32;
        // SAFETY: Probing required buffer size for TokenIntegrityLevel.
        unsafe { GetTokenInformation(token, TokenIntegrityLevel, ptr::null_mut(), 0, &mut size) };
        let mut buf = vec![0u8; size as usize];
        let mut level = 0u32;
        if size > 0 {
            // SAFETY: `buf` has `size` bytes as reported by GetTokenInformation(TokenIntegrityLevel).
            let got = unsafe {
                GetTokenInformation(
                    token,
                    TokenIntegrityLevel,
                    buf.as_mut_ptr().cast(),
                    size,
                    &mut size,
                )
            };
            if got != 0 {
                // SAFETY: Validated buffer from GetTokenInformation(TokenIntegrityLevel).
                unsafe {
                    let label: PSID = (*(buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>())).Label.Sid;
                    let count = *GetSidSubAuthorityCount(label);
                    if count > 0 {
                        level = *GetSidSubAuthority(label, u32::from(count - 1));
                    }
                }
            }
        }
        // SAFETY: Closing opened token handle.
        unsafe { CloseHandle(token) };
        level
    }

    fn trusted_pid(pid: u32) -> bool {
        let mut ours = 0u32;
        let mut theirs = 0u32;
        // SAFETY: Querying Windows session IDs into stack u32 out-parameters.
        let same_session = unsafe {
            ProcessIdToSessionId(GetCurrentProcessId(), &mut ours) != 0
                && ProcessIdToSessionId(pid, &mut theirs) != 0
                && ours == theirs
        };
        if !same_session {
            return false;
        }
        // SAFETY: Opening peer process for limited query.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return false;
        }
        let other = token_user_buf(process);
        let peer_level = integrity_level(process);
        // SAFETY: Closing peer process handle.
        unsafe { CloseHandle(process) };
        // SAFETY: GetCurrentProcess returns a pseudo-handle requiring no close.
        let current = unsafe { GetCurrentProcess() };
        let self_user = token_user_buf(current);
        let self_level = integrity_level(current);
        let (Some(other_buf), Some(self_buf)) = (other, self_user) else {
            return false;
        };
        // SAFETY: Both buffers hold valid TOKEN_USER structs returned by GetTokenInformation.
        let same_sid = unsafe {
            let other_sid = (*(other_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid;
            let self_sid = (*(self_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid;
            EqualSid(other_sid, self_sid) != 0
        };
        same_sid && peer_level != 0 && peer_level >= self_level
    }

    static HELD_LOCKS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

    pub struct InstanceLock {
        handle: HANDLE,
        key: String,
        owned: bool,
    }

    // SAFETY: Win32 mutex handles are process-wide and released on drop under Mutex synchronization.
    unsafe impl Send for InstanceLock {}

    impl InstanceLock {
        pub fn try_acquire(lock_name: &str) -> Option<Self> {
            let key = lock_name.to_ascii_lowercase();
            let mut held = HELD_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
            let set = held.get_or_insert_with(HashSet::new);
            if set.contains(&key) {
                return None;
            }
            let name_w = wide(lock_name);
            // SAFETY: Creating/opening a named mutex with a NUL-terminated UTF-16 name.
            let handle = unsafe { CreateMutexW(ptr::null(), 0, name_w.as_ptr()) };
            if handle.is_null() {
                return None;
            }
            // SAFETY: Non-blocking acquire on the valid mutex handle.
            let status = unsafe { WaitForSingleObject(handle, 0) };
            if status == WAIT_OBJECT_0 || status == WAIT_ABANDONED {
                set.insert(key.clone());
                Some(Self {
                    handle,
                    key,
                    owned: true,
                })
            } else {
                // SAFETY: Closing unowned mutex handle.
                unsafe { CloseHandle(handle) };
                None
            }
        }
    }

    impl Drop for InstanceLock {
        fn drop(&mut self) {
            let mut held = HELD_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
            if self.owned {
                // SAFETY: Releasing mutex previously acquired by WaitForSingleObject.
                unsafe { ReleaseMutex(self.handle) };
                self.owned = false;
            }
            if !self.handle.is_null() {
                // SAFETY: Closing valid mutex handle.
                unsafe { CloseHandle(self.handle) };
                self.handle = ptr::null_mut();
            }
            if let Some(set) = held.as_mut() {
                set.remove(&self.key);
            }
        }
    }

    fn create_pipe_instance(pipe_w: &[u16], sddl_w: &[u16]) -> io::Result<HANDLE> {
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Converting a NUL-terminated SDDL string; freed via LocalFree below.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        // SAFETY: Creating a local-only overlapped named pipe instance with the SDDL security attributes.
        let handle = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                255,
                64 * 1024,
                64 * 1024,
                0,
                &sa,
            )
        };
        // SAFETY: Security descriptor allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sd.cast()) };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(handle)
    }

    pub struct Listener {
        pipe_w: Vec<u16>,
        sddl_w: Vec<u16>,
        pending: HANDLE,
    }

    // SAFETY: Listener owns its Win32 pipe handle exclusively on the accept thread.
    unsafe impl Send for Listener {}

    impl Listener {
        pub fn bind(server: &str) -> io::Result<Self> {
            let sid = current_user_sid_string().ok_or_else(|| {
                io::Error::new(io::ErrorKind::PermissionDenied, "missing current user SID")
            })?;
            let sddl = format!("D:P(A;;GA;;;{sid})");
            let sddl_w = wide(&sddl);
            let pipe_w = wide(&pipe_path(server));
            let pending = create_pipe_instance(&pipe_w, &sddl_w)?;
            Ok(Self {
                pipe_w,
                sddl_w,
                pending,
            })
        }

        pub fn accept_poll(&mut self) -> io::Result<ServerStream> {
            let handle = if self.pending != INVALID_HANDLE_VALUE && !self.pending.is_null() {
                let h = self.pending;
                self.pending = INVALID_HANDLE_VALUE;
                h
            } else {
                create_pipe_instance(&self.pipe_w, &self.sddl_w)?
            };
            let event = match EventHandle::new_manual_reset() {
                Ok(e) => e,
                Err(err) => {
                    self.pending = handle;
                    return Err(err);
                }
            };
            // SAFETY: Zero-initializing OVERLAPPED with valid event handle for ConnectNamedPipe.
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = event.0;
            // SAFETY: Starting overlapped ConnectNamedPipe on valid FILE_FLAG_OVERLAPPED pipe handle.
            let connected = unsafe { ConnectNamedPipe(handle, &mut ov) };
            if connected == 0 {
                // SAFETY: Reading Win32 last error immediately after ConnectNamedPipe.
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_PENDING {
                    // SAFETY: Waiting up to 25 ms for a client to connect.
                    let wait = unsafe { WaitForSingleObject(event.0, 25) };
                    if wait != WAIT_OBJECT_0 {
                        let mut transferred = 0u32;
                        // SAFETY: Cancelling pending ConnectNamedPipe and awaiting completion before `ov` drops.
                        let raced_connected = unsafe {
                            CancelIoEx(handle, &ov);
                            GetOverlappedResult(handle, &ov, &mut transferred, 1) != 0
                        };
                        if !raced_connected {
                            self.pending = handle;
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "accept poll timed out",
                            ));
                        }
                    } else {
                        let mut transferred = 0u32;
                        // SAFETY: Completing signaled overlapped ConnectNamedPipe result.
                        if unsafe { GetOverlappedResult(handle, &ov, &mut transferred, 0) } == 0 {
                            // SAFETY: Reading Win32 last error after GetOverlappedResult.
                            let res_err = unsafe { GetLastError() };
                            // SAFETY: Closing pipe handle on connect failure.
                            unsafe { CloseHandle(handle) };
                            return Err(io::Error::from_raw_os_error(res_err as i32));
                        }
                    }
                } else if err != ERROR_PIPE_CONNECTED {
                    // SAFETY: Closing pipe handle on connect failure.
                    unsafe { CloseHandle(handle) };
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
            }
            if let Ok(next) = create_pipe_instance(&self.pipe_w, &self.sddl_w) {
                self.pending = next;
            }
            Ok(ServerStream { handle })
        }

        pub fn accept(&mut self) -> io::Result<ServerStream> {
            loop {
                match self.accept_poll() {
                    Ok(stream) => return Ok(stream),
                    Err(err)
                        if matches!(
                            err.kind(),
                            io::ErrorKind::TimedOut
                                | io::ErrorKind::WouldBlock
                                | io::ErrorKind::Interrupted
                        ) => {}
                    Err(err) => return Err(err),
                }
            }
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            if self.pending != INVALID_HANDLE_VALUE && !self.pending.is_null() {
                // SAFETY: Closing unused pending pipe handle on listener drop.
                unsafe { CloseHandle(self.pending) };
                self.pending = INVALID_HANDLE_VALUE;
            }
        }
    }

    pub struct ServerStream {
        handle: HANDLE,
    }

    // SAFETY: Pipe handle is owned exclusively by this connection thread.
    unsafe impl Send for ServerStream {}

    impl ServerStream {
        pub fn verify_client(&self) -> bool {
            let mut pid = 0u32;
            // SAFETY: Querying client PID of a connected named pipe handle.
            unsafe { GetNamedPipeClientProcessId(self.handle, &mut pid) != 0 && trusted_pid(pid) }
        }

        pub fn read_chunk_timeout(
            &mut self,
            buf: &mut [u8],
            timeout: Duration,
        ) -> io::Result<usize> {
            read_pipe_timeout(self.handle, buf, timeout)
        }

        pub fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            write_pipe_timeout(self.handle, bytes, Duration::from_secs(2))
        }
    }

    impl Drop for ServerStream {
        fn drop(&mut self) {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                // SAFETY: Closing server pipe handle without FlushFileBuffers/DisconnectNamedPipe so unread bytes stay readable.
                unsafe { CloseHandle(self.handle) };
                self.handle = INVALID_HANDLE_VALUE;
            }
        }
    }

    pub struct ClientStream {
        handle: HANDLE,
    }

    // SAFETY: Pipe client handle is owned exclusively by this caller.
    unsafe impl Send for ClientStream {}

    impl ClientStream {
        pub fn connect(server: &str, timeout: Duration) -> io::Result<Self> {
            let path_w = wide(&pipe_path(server));
            let deadline = Instant::now() + timeout;
            loop {
                // SAFETY: Opening existing named pipe for overlapped read/write.
                let handle = unsafe {
                    CreateFileW(
                        path_w.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        ptr::null(),
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                        ptr::null_mut(),
                    )
                };
                if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                    return Ok(Self { handle });
                }
                // SAFETY: Reading Win32 last error immediately after CreateFileW.
                let err = unsafe { GetLastError() };
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() || err != ERROR_PIPE_BUSY {
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
                let wait_ms = left.as_millis().min(100) as u32;
                // SAFETY: Waiting for busy named pipe instance to become available.
                unsafe { WaitNamedPipeW(path_w.as_ptr(), wait_ms.max(1)) };
            }
        }

        pub fn verify_server(&self) -> bool {
            let mut pid = 0u32;
            // SAFETY: Querying server PID of connected named pipe handle.
            let ok = unsafe { GetNamedPipeServerProcessId(self.handle, &mut pid) != 0 };
            if !ok || !trusted_pid(pid) {
                return false;
            }
            // SAFETY: Granting foreground window permission to verified primary instance PID.
            unsafe { AllowSetForegroundWindow(pid) };
            true
        }

        pub fn write_all_timeout(&mut self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
            write_pipe_timeout(self.handle, bytes, timeout)
        }

        pub fn read_exact_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<()> {
            let deadline = Instant::now() + timeout;
            let mut offset = 0;
            while offset < buf.len() {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "read timed out"));
                }
                match read_pipe_timeout(self.handle, &mut buf[offset..], left) {
                    Ok(0) => {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "peer disconnected",
                        ));
                    }
                    Ok(n) => offset += n,
                    Err(err) => return Err(err),
                }
            }
            Ok(())
        }

        pub fn read_chunk_timeout(
            &mut self,
            buf: &mut [u8],
            timeout: Duration,
        ) -> io::Result<usize> {
            read_pipe_timeout(self.handle, buf, timeout)
        }
    }

    impl Drop for ClientStream {
        fn drop(&mut self) {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                // SAFETY: Closing valid client pipe handle.
                unsafe { CloseHandle(self.handle) };
                self.handle = INVALID_HANDLE_VALUE;
            }
        }
    }

    fn read_pipe_timeout(handle: HANDLE, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let event = EventHandle::new_manual_reset()?;
        // SAFETY: Zero-initializing OVERLAPPED with valid event handle for ReadFile.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = event.0;
        let to_read = buf.len().min(u32::MAX as usize) as u32;
        let mut read = 0u32;
        // SAFETY: `buf` is valid for `to_read` writable bytes and `ov` stays alive until GetOverlappedResult completes.
        let ok = unsafe { ReadFile(handle, buf.as_mut_ptr().cast(), to_read, &mut read, &mut ov) };
        if ok != 0 {
            return Ok(read as usize);
        }
        // SAFETY: Reading Win32 last error immediately after ReadFile.
        let err = unsafe { GetLastError() };
        if err == ERROR_BROKEN_PIPE || err == ERROR_NO_DATA {
            return Ok(0);
        }
        if err != ERROR_IO_PENDING {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let wait_ms = timeout.as_millis().min(u32::MAX as u128 - 1) as u32;
        // SAFETY: Waiting for overlapped ReadFile up to `timeout`.
        let wait = unsafe { WaitForSingleObject(event.0, wait_ms) };
        if wait != WAIT_OBJECT_0 {
            // SAFETY: Cancelling in-flight ReadFile and awaiting completion so `buf` and `ov` stay valid.
            let done = unsafe {
                CancelIoEx(handle, &ov);
                GetOverlappedResult(handle, &ov, &mut read, 1)
            };
            if done != 0 {
                return Ok(read as usize);
            }
            // SAFETY: Reading Win32 last error after cancelled GetOverlappedResult.
            let res_err = unsafe { GetLastError() };
            if res_err == ERROR_BROKEN_PIPE || res_err == ERROR_NO_DATA {
                return Ok(0);
            }
            return Err(io::Error::new(io::ErrorKind::TimedOut, "pipe read timeout"));
        }
        // SAFETY: Retrieving byte count from signaled overlapped ReadFile.
        if unsafe { GetOverlappedResult(handle, &ov, &mut read, 0) } != 0 {
            return Ok(read as usize);
        }
        // SAFETY: Reading Win32 last error after GetOverlappedResult.
        let res_err = unsafe { GetLastError() };
        if res_err == ERROR_BROKEN_PIPE || res_err == ERROR_NO_DATA {
            return Ok(0);
        }
        Err(io::Error::from_raw_os_error(res_err as i32))
    }

    fn write_pipe_timeout(handle: HANDLE, mut bytes: &[u8], timeout: Duration) -> io::Result<()> {
        let deadline = Instant::now() + timeout;
        let event = EventHandle::new_manual_reset()?;
        while !bytes.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            // SAFETY: Resetting manual-reset event before starting next overlapped WriteFile.
            unsafe { ResetEvent(event.0) };
            // SAFETY: Zero-initializing OVERLAPPED with valid event handle for WriteFile.
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = event.0;
            let chunk = bytes.len().min(u32::MAX as usize) as u32;
            let mut written = 0u32;
            // SAFETY: `bytes` is valid for `chunk` readable bytes and `ov` stays alive until GetOverlappedResult completes.
            let ok =
                unsafe { WriteFile(handle, bytes.as_ptr().cast(), chunk, &mut written, &mut ov) };
            if ok == 0 {
                // SAFETY: Reading Win32 last error immediately after WriteFile.
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
                let wait_ms = left.as_millis().min(u32::MAX as u128 - 1) as u32;
                // SAFETY: Waiting for overlapped WriteFile up to remaining deadline.
                let wait = unsafe { WaitForSingleObject(event.0, wait_ms) };
                if wait != WAIT_OBJECT_0 {
                    // SAFETY: Cancelling in-flight WriteFile and awaiting completion so `bytes` and `ov` stay valid.
                    let done = unsafe {
                        CancelIoEx(handle, &ov);
                        GetOverlappedResult(handle, &ov, &mut written, 1)
                    };
                    if done == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "pipe write timeout",
                        ));
                    }
                } else {
                    // SAFETY: Retrieving written byte count from signaled overlapped WriteFile.
                    if unsafe { GetOverlappedResult(handle, &ov, &mut written, 0) } == 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            if written == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "pipe write zero"));
            }
            bytes = &bytes[written as usize..];
        }
        Ok(())
    }

    pub fn wake_listener(server: &str) {
        let _ = ClientStream::connect(server, Duration::from_millis(25));
    }

    pub fn cleanup_server_endpoint(_server: &str) {}

    pub fn for_session(folder: Option<&Path>) -> Option<SingleInstanceLocation> {
        const PREFIX: &str = "io.github.altqx.HikariSub.Instance-";
        let sid = current_user_sid_string()?;
        // SAFETY: GetCurrentProcess returns a pseudo-handle.
        let level = integrity_level(unsafe { GetCurrentProcess() });
        if level == 0 {
            return None;
        }
        let mut session = 0u32;
        // SAFETY: Querying current process session ID.
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
            return None;
        }
        let mut name = format!("{PREFIX}{sid}");
        if level != SECURITY_MANDATORY_MEDIUM_RID as u32 {
            name.push_str(&format!("-IL{level:x}"));
        }
        if let Some(folder) = folder {
            name.push_str(&format!("-{}", short_hash(&folder.to_string_lossy())));
        }
        Some(SingleInstanceLocation {
            server: format!("{name}-{session}"),
            lock: format!(r"Local\{name}"),
        })
    }

    pub fn trusts_user_files() -> bool {
        // SAFETY: GetCurrentProcess returns a pseudo-handle.
        let level = integrity_level(unsafe { GetCurrentProcess() });
        level != 0 && level <= SECURITY_MANDATORY_MEDIUM_RID as u32
    }

    pub fn current_session_id() -> Option<u32> {
        let mut session = 0u32;
        // SAFETY: Querying current process session ID.
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } != 0 {
            Some(session)
        } else {
            None
        }
    }

    pub fn current_process_is_elevated() -> Option<bool> {
        use windows_sys::Win32::Security::{TOKEN_ELEVATION, TokenElevation};
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: Opening current process token with TOKEN_QUERY.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0
            || token.is_null()
        {
            return None;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
        // SAFETY: Querying TokenElevation into stack TOKEN_ELEVATION struct.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                (&raw mut elevation).cast(),
                size,
                &mut size,
            )
        };
        // SAFETY: Closing opened process token.
        unsafe { CloseHandle(token) };
        (ok != 0).then_some(elevation.TokenIsElevated != 0)
    }

    pub fn spawn_at_low_integrity(program: &Path, command_line: &str) -> io::Result<u32> {
        use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
        use windows_sys::Win32::Security::{
            DuplicateTokenEx, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
            TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TokenPrimary,
        };
        use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
        use windows_sys::Win32::System::Threading::{
            CREATE_NO_WINDOW, CreateProcessAsUserW, GetExitCodeProcess, PROCESS_INFORMATION,
            STARTUPINFOW,
        };

        let mut own: HANDLE = ptr::null_mut();
        // SAFETY: Opening current process token for duplication and integrity downgrade.
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
                &mut own,
            )
        } == 0
            || own.is_null()
        {
            return Err(io::Error::last_os_error());
        }
        let mut low: HANDLE = ptr::null_mut();
        // SAFETY: Duplicating process token as a primary token.
        let dup_ok = unsafe {
            DuplicateTokenEx(
                own,
                0,
                ptr::null(),
                SecurityImpersonation,
                TokenPrimary,
                &mut low,
            )
        };
        // SAFETY: Closing original process token handle.
        unsafe { CloseHandle(own) };
        if dup_ok == 0 || low.is_null() {
            return Err(io::Error::last_os_error());
        }
        let low_sid_w = wide("S-1-16-4096");
        let mut low_sid: PSID = ptr::null_mut();
        // SAFETY: Converting Low Integrity SID string; freed via LocalFree.
        if unsafe { ConvertStringSidToSidW(low_sid_w.as_ptr(), &mut low_sid) } == 0
            || low_sid.is_null()
        {
            // SAFETY: Closing duplicated token handle on SID conversion failure.
            unsafe { CloseHandle(low) };
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Zero-initializing TOKEN_MANDATORY_LABEL before setting Sid and Attributes.
        let mut label: TOKEN_MANDATORY_LABEL = unsafe { std::mem::zeroed() };
        label.Label.Attributes = SE_GROUP_INTEGRITY as u32;
        label.Label.Sid = low_sid;
        // SAFETY: Lowering duplicated primary token integrity level to Low.
        let set_ok = unsafe {
            SetTokenInformation(
                low,
                TokenIntegrityLevel,
                (&raw const label).cast(),
                std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32,
            )
        };
        // SAFETY: Freeing SID allocated by ConvertStringSidToSidW.
        unsafe { LocalFree(low_sid.cast()) };
        if set_ok == 0 {
            // SAFETY: Closing duplicated token handle on SetTokenInformation failure.
            unsafe { CloseHandle(low) };
            return Err(io::Error::last_os_error());
        }
        let app_w = wide(&program.to_string_lossy());
        let mut cmd_w = wide(command_line);
        // SAFETY: Zero-initializing STARTUPINFOW and PROCESS_INFORMATION structs.
        let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        // SAFETY: Zero-initializing PROCESS_INFORMATION out struct.
        let mut proc_info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: Launching child helper binary under the low-integrity primary token.
        let created = unsafe {
            CreateProcessAsUserW(
                low,
                app_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                CREATE_NO_WINDOW,
                ptr::null(),
                ptr::null(),
                &startup,
                &mut proc_info,
            )
        };
        // SAFETY: Closing duplicated token handle once CreateProcessAsUserW returns.
        unsafe { CloseHandle(low) };
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Closing thread handle and waiting up to 15s for child process exit.
        unsafe {
            CloseHandle(proc_info.hThread);
            WaitForSingleObject(proc_info.hProcess, 15_000);
            let mut code = 0u32;
            let got = GetExitCodeProcess(proc_info.hProcess, &mut code);
            CloseHandle(proc_info.hProcess);
            if got != 0 {
                Ok(code)
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_past_its_deadline_is_never_taken_or_reported_as_taken() {
        let waiting = WaitingRequests::default();
        let named = |file: &str| SingleInstanceRequest {
            files: vec![file.into()],
            ..SingleInstanceRequest::default()
        };
        let now = Instant::now();
        let late = waiting.add(named("/late.ass"), now);
        let in_time = waiting.add(named("/in-time.ass"), now + Duration::from_secs(3600));

        assert_eq!(waiting.take_in_time(), [named("/in-time.ass")]);
        let stop = AtomicBool::new(false);
        assert!(waiting.wait_taken(in_time, &stop));
        assert!(!waiting.wait_taken(late, &stop));
        assert_eq!(waiting.take_in_time(), []);
    }
}
