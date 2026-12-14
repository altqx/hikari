use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Global};
use serde::{Deserialize, Serialize};

pub use hikari_crash_report::record::{
    CRASH_FORMAT_HEADER, CRASH_FREEZE_TYPE, CRASH_RUST_PANIC_TYPE, CRASH_SLOW_START_TYPE,
    CrashFrame, CrashRecord, MAX_CRASH_FRAMES, diagnose_freeze, format_crash_record,
    parse_crash_record,
};

pub const APP_LINK_SCHEME: &str = "hikarisub:";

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

    pub fn has_files(&self) -> bool {
        !self.files.is_empty()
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
