use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Global};
use serde::{Deserialize, Serialize};

pub const APP_LINK_SCHEME: &str = "hikarisub:";
pub const CRASH_FORMAT_HEADER: &str = "hikari-crash 1";
pub const CRASH_FREEZE_TYPE: &str = "freeze";
pub const CRASH_SLOW_START_TYPE: &str = "slow-start";
pub const CRASH_RUST_PANIC_TYPE: &str = "rust-panic";
pub const MAX_CRASH_FRAMES: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowRequest {
    #[default]
    Default,
    Current,
    New,
}

/// Launch payload forwarded from a second process to the running instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardedRequest {
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub activation_token: String,
    #[serde(default)]
    pub window: WindowRequest,
    #[serde(default)]
    pub pick_folder: bool,
}

pub fn is_app_link(argument: &str) -> bool {
    argument
        .get(..APP_LINK_SCHEME.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(APP_LINK_SCHEME))
}

/// Parses a `hikarisub:` URL into `(host, path, query)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAppLink {
    pub raw: String,
    pub host: String,
    pub path: String,
    pub query: String,
}

pub fn parse_app_link(argument: &str) -> Option<ParsedAppLink> {
    if !is_app_link(argument) {
        return None;
    }
    let after_scheme = &argument[APP_LINK_SCHEME.len()..];
    let rest = after_scheme.strip_prefix("//").unwrap_or(after_scheme);
    let (before_query, query) = match rest.split_once('?') {
        Some((l, q)) => (l, q),
        None => (rest, ""),
    };
    let (host, path) = match before_query.split_once('/') {
        Some((h, p)) => (h, p),
        None => (before_query, ""),
    };
    if host.is_empty() {
        return None;
    }
    Some(ParsedAppLink {
        raw: argument.to_owned(),
        host: host.to_ascii_lowercase(),
        path: path.to_owned(),
        query: query.to_owned(),
    })
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_nibble(bytes[i + 1])?;
            let lo = hex_nibble(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Converts a local `file://` URL into a filesystem path; returns `None` for non-local hosts.
pub fn parse_file_url(arg: &str) -> Option<PathBuf> {
    let prefix = arg.get(..5)?;
    if !prefix.eq_ignore_ascii_case("file:") {
        return None;
    }
    let rest = &arg[5..];
    let path_part = if let Some(after) = rest.strip_prefix("///") {
        format!("/{after}")
    } else if let Some(after) = rest.strip_prefix("//") {
        let (host, tail) = after.split_once('/')?;
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        format!("/{tail}")
    } else {
        rest.to_owned()
    };
    let decoded = percent_decode_utf8(&path_part)?;
    let normalized = strip_windows_drive_slash(&decoded);
    Some(PathBuf::from(normalized))
}

fn strip_windows_drive_slash(path: &str) -> &str {
    let b = path.as_bytes();
    if b.len() >= 4
        && b[0] == b'/'
        && b[1].is_ascii_alphabetic()
        && b[2] == b':'
        && (b[3] == b'/' || b[3] == b'\\')
    {
        &path[1..]
    } else {
        path
    }
}

fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Normalizes CLI launch arguments into absolute file paths and verbatim `hikarisub:` app links.
pub fn launch_files<I, S>(arguments: I, working_directory: &Path) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Vec::new();
    let mut after_double_dash = false;
    for raw in arguments {
        let arg = raw.as_ref();
        if arg.is_empty() {
            continue;
        }
        if !after_double_dash {
            if arg == "--" {
                after_double_dash = true;
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
        }
        if is_app_link(arg) {
            out.push(arg.to_owned());
            continue;
        }
        if arg
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("file:"))
        {
            if let Some(local) = parse_file_url(arg) {
                out.push(clean_path(&local).to_string_lossy().into_owned());
            }
            continue;
        }
        let path = Path::new(arg);
        let full = if path.is_absolute() {
            clean_path(path)
        } else {
            clean_path(&working_directory.join(path))
        };
        out.push(full.to_string_lossy().into_owned());
    }
    out
}

/// Queue holding forwarded files and `hikarisub:` links until a shell window can act on them.
#[derive(Debug, Default)]
pub struct ForwardedLaunchQueue {
    files: Vec<String>,
    link: Option<String>,
    activation_token: Option<String>,
    window_request: WindowRequest,
    pick_folder: bool,
}

impl Global for ForwardedLaunchQueue {}

impl ForwardedLaunchQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.link.is_none() && !self.pick_folder
    }

    pub fn take_request(&mut self, request: ForwardedRequest) {
        let before = self.files.len();
        for item in request.files {
            if is_app_link(&item) {
                if parse_app_link(&item).is_some() {
                    self.link = Some(item);
                }
            } else if !item.is_empty() {
                self.files.push(item);
            }
        }
        if self.files.len() != before {
            self.window_request = request.window;
        }
        self.pick_folder = self.pick_folder || request.pick_folder;
        if !request.activation_token.is_empty() {
            self.activation_token = Some(request.activation_token);
        }
    }

    pub fn drain(&mut self) -> DrainedLaunch {
        DrainedLaunch {
            files: std::mem::take(&mut self.files),
            link: self.link.take(),
            activation_token: self.activation_token.take(),
            window_request: std::mem::take(&mut self.window_request),
            pick_folder: std::mem::take(&mut self.pick_folder),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainedLaunch {
    pub files: Vec<String>,
    pub link: Option<String>,
    pub activation_token: Option<String>,
    pub window_request: WindowRequest,
    pub pick_folder: bool,
}

pub type AppLinkHandler = Arc<dyn Fn(&ParsedAppLink, &mut App) -> bool + Send + Sync>;

/// Routes `hikarisub://<host>/...` links to registered shell/panel handlers.
#[derive(Default)]
pub struct AppLinkRouter {
    handlers: HashMap<String, AppLinkHandler>,
}

impl Global for AppLinkRouter {}

impl AppLinkRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_host(
        &mut self,
        host: &str,
        handler: impl Fn(&ParsedAppLink, &mut App) -> bool + Send + Sync + 'static,
    ) {
        self.handlers
            .insert(host.to_ascii_lowercase(), Arc::new(handler));
    }

    pub fn can_handle(&self, link: &str) -> bool {
        parse_app_link(link).is_some_and(|parsed| self.handlers.contains_key(&parsed.host))
    }

    pub fn route(&self, link: &str, cx: &mut App) -> bool {
        let Some(parsed) = parse_app_link(link) else {
            return false;
        };
        let Some(handler) = self.handlers.get(&parsed.host).map(Arc::clone) else {
            return false;
        };
        handler(&parsed, cx)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashFrame {
    pub module: String,
    pub offset: u64,
    pub base: Option<u64>,
    pub debug_id: Option<String>,
}

/// Structured crash or freeze record matching `qt-final`'s `hikari-crash 1` text format.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CrashRecord {
    pub version: String,
    pub record_type: String,
    pub mechanism: String,
    pub seconds: Option<u64>,
    pub startup: bool,
    pub cpu_ms: Option<i64>,
    pub load: Option<f64>,
    pub memory_stall_ms: Option<i64>,
    pub memory_load: Option<i32>,
    pub diagnosis: Option<String>,
    pub frames: Vec<CrashFrame>,
    pub render_frames: Vec<CrashFrame>,
}

impl CrashRecord {
    pub fn is_slow_start(&self) -> bool {
        self.record_type == CRASH_SLOW_START_TYPE
    }

    pub fn is_freeze(&self) -> bool {
        self.record_type == CRASH_FREEZE_TYPE || self.is_slow_start()
    }
}

pub fn diagnose_freeze(
    freeze_ms: i64,
    cpu_ms: Option<i64>,
    load: Option<f64>,
    memory_stall_ms: Option<i64>,
    memory_load: Option<i32>,
) -> Option<&'static str> {
    let cpu = cpu_ms?;
    if freeze_ms <= 0 {
        return None;
    }
    let ran = cpu as f64 / freeze_ms as f64;
    if ran >= 0.5 {
        return Some("busy");
    }
    let short_of_memory = memory_stall_ms.is_some_and(|m| m as f64 / freeze_ms as f64 >= 0.2)
        || memory_load.is_some_and(|m| m >= 90);
    if ran < 0.2 && (short_of_memory || load.is_some_and(|l| l >= 1.5)) {
        return Some("starved");
    }
    Some("blocked")
}

pub fn format_crash_record(record: &CrashRecord) -> String {
    let mut out = String::with_capacity(256);
    out.push_str(CRASH_FORMAT_HEADER);
    out.push('\n');
    out.push_str("version ");
    out.push_str(&record.version);
    out.push('\n');
    out.push_str("type ");
    out.push_str(&record.record_type);
    out.push('\n');
    out.push_str("mechanism ");
    out.push_str(&record.mechanism);
    out.push('\n');
    if record.is_freeze() {
        if let Some(secs) = record.seconds {
            out.push_str(&format!("seconds {secs}\n"));
        }
        if record.startup {
            out.push_str("phase startup\n");
        }
        if let Some(cpu) = record.cpu_ms {
            out.push_str(&format!("cpu-ms {cpu}\n"));
        }
        if let Some(load) = record.load {
            out.push_str(&format!("load {:.2}\n", load.min(9999.99)));
        }
        if let Some(stall) = record.memory_stall_ms {
            out.push_str(&format!("memory-stall-ms {stall}\n"));
        }
        if let Some(mload) = record.memory_load {
            out.push_str(&format!("memory-load {mload}\n"));
        }
        if let Some(diag) = &record.diagnosis
            && !diag.is_empty()
        {
            out.push_str("diagnosis ");
            out.push_str(diag);
            out.push('\n');
        }
    }
    let push_frames = |out: &mut String, key: &str, frames: &[CrashFrame]| {
        for frame in frames.iter().take(MAX_CRASH_FRAMES) {
            out.push_str(&format!("{key} {} 0x{:x}", frame.module, frame.offset));
            if let (Some(base), Some(debug_id)) = (frame.base, frame.debug_id.as_deref())
                && !debug_id.is_empty()
            {
                out.push_str(&format!(" 0x{base:x} {debug_id}"));
            }
            out.push('\n');
        }
    };
    push_frames(&mut out, "frame", &record.frames);
    if record.is_freeze() {
        push_frames(&mut out, "render-frame", &record.render_frames);
    }
    out
}

pub fn parse_crash_record(text: &str) -> Option<CrashRecord> {
    let mut lines = text.lines();
    if lines.next()?.trim_end_matches('\r') != CRASH_FORMAT_HEADER {
        return None;
    }
    let mut rec = CrashRecord::default();
    for raw in lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (key, val) = line.split_once(' ')?;
        match key {
            "version" => rec.version = val.to_owned(),
            "type" => rec.record_type = val.to_owned(),
            "mechanism" => rec.mechanism = val.to_owned(),
            "seconds" => rec.seconds = Some(val.parse().ok()?),
            "phase" => {
                if val != "startup" {
                    return None;
                }
                rec.startup = true;
            }
            "cpu-ms" => rec.cpu_ms = Some(val.parse().ok()?),
            "load" => rec.load = Some(val.parse().ok()?),
            "memory-stall-ms" => rec.memory_stall_ms = Some(val.parse().ok()?),
            "memory-load" => rec.memory_load = Some(val.parse().ok()?),
            "diagnosis" => rec.diagnosis = Some(val.to_owned()),
            "frame" | "render-frame" => {
                let parts: Vec<&str> = val.split(' ').collect();
                if parts.len() != 2 && parts.len() != 4 {
                    return None;
                }
                let offset = u64::from_str_radix(parts[1].strip_prefix("0x")?, 16).ok()?;
                let (base, debug_id) = if parts.len() == 4 {
                    let b = u64::from_str_radix(parts[2].strip_prefix("0x")?, 16).ok()?;
                    (Some(b), Some(parts[3].to_owned()))
                } else {
                    (None, None)
                };
                let frame = CrashFrame {
                    module: parts[0].to_owned(),
                    offset,
                    base,
                    debug_id,
                };
                if key == "frame" {
                    rec.frames.push(frame);
                } else {
                    rec.render_frames.push(frame);
                }
            }
            _ => return None,
        }
    }
    if rec.version.is_empty() || rec.record_type.is_empty() || rec.mechanism.is_empty() {
        return None;
    }
    let panic_mech = rec.mechanism == "panic";
    let panic_type = rec.record_type == CRASH_RUST_PANIC_TYPE;
    if panic_mech != panic_type || (rec.is_slow_start() && !rec.startup) {
        return None;
    }
    Some(rec)
}
