use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use hikari_settings::{SettingLink, parse_setting_link};

/// Delay (ms) used to batch back-to-back forwarded launches before opening them together.
pub const GATHER_MS: u64 = 400;

/// Retry interval (ms) while the host is busy with a close review, modal dialog, or session restore.
pub const BUSY_RETRY_MS: u64 = 100;

const MAX_MANIFEST_ID_LEN: usize = 100;
const MAX_LOGGED_LINK_CHARS: usize = 200;
const MAX_SESSION_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Window routing preference carried with a forwarded launch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LaunchWindowRequest {
    #[default]
    Default,
    New,
    Reuse,
}

/// Incoming hand-off request delivered to [`ForwardedLaunchRouter`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForwardedRequest {
    pub files: Vec<String>,
    pub activation_token: String,
    pub window: LaunchWindowRequest,
    pub pick_folder: bool,
}

/// Classification of a local path forwarded to HikariSub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    Folder,
    Refused,
    Script,
    Session,
    Keyframes,
    Subtitles,
    Video,
}

/// One tab record parsed from a `.hksession` JSON file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionTabEntry {
    pub subtitles: Option<String>,
    pub video: Option<String>,
    pub audio: Option<String>,
    pub keyframes: Option<String>,
    pub timecodes: Option<String>,
}

/// Parsed `.hksession` file payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionFile {
    pub tabs: Vec<SessionTabEntry>,
    pub current: usize,
}

/// Returns `true` when `argument` begins with `hikarisub:` (ASCII case-insensitive).
pub fn is_app_link(argument: &str) -> bool {
    argument
        .as_bytes()
        .get(..10)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"hikarisub:"))
}

fn is_id_word(word: &str) -> bool {
    if word.is_empty() || word.starts_with('-') || word.ends_with('-') || word.contains("--") {
        return false;
    }
    word.bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn fits_manifest_id(id: &str) -> bool {
    if id.len() > MAX_MANIFEST_ID_LEN || !id.contains('.') {
        return false;
    }
    id.split('.').all(is_id_word)
}

/// Extracts and validates the plugin ID from `hikarisub://plugin/install?id=<id>`.
pub fn parse_install_link_id(link: &str) -> Option<String> {
    const SCHEME: &[u8] = b"hikarisub://";
    const ACTION: &str = "plugin/install?id=";
    let prefix = link.as_bytes().get(..SCHEME.len())?;
    if !prefix.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let rest = link.get(SCHEME.len()..)?;
    let id = rest.strip_prefix(ACTION)?;
    fits_manifest_id(id).then(|| id.to_owned())
}

/// Truncates and percent-encodes an unrecognized `hikarisub:` link for safe log output.
pub fn sanitize_logged_link(link: &str) -> String {
    let prefix: String = link.chars().take(MAX_LOGGED_LINK_CHARS).collect();
    let mut out = String::with_capacity(prefix.len());
    for &byte in prefix.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b':' | b'/' | b'?' | b'=' | b'&' | b'.' | b'-' | b'_' | b'~'
            );
        if keep {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

/// Decodes a `file:` URL into a local filesystem path, rejecting non-local hosts.
pub fn decode_file_url(url: &str) -> Option<String> {
    if !url
        .as_bytes()
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file:"))
    {
        return None;
    }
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
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Strips startup switches, decodes `file:` URLs, preserves `hikarisub:` links, and resolves relative paths.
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
                || arg == "--check-libraries"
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

/// Classifies `path` for single-file or multi-file open routing.
pub fn open_kind_of(path: &str, single: bool, extra_subtitles: &[String]) -> OpenKind {
    if Path::new(path).is_dir() {
        return OpenKind::Folder;
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if matches!(ext.as_str(), "exe" | "zip" | "rar" | "7z") {
        return OpenKind::Refused;
    }
    if matches!(ext.as_str(), "lua" | "moon") {
        return OpenKind::Script;
    }
    if matches!(ext.as_str(), "hksession" | "kls") {
        return if single {
            OpenKind::Session
        } else {
            OpenKind::Refused
        };
    }
    if single
        && (matches!(ext.as_str(), "pass" | "stats" | "log")
            || (ext == "txt" && path.ends_with("_keyframes.txt")))
    {
        return OpenKind::Keyframes;
    }
    if matches!(
        ext.as_str(),
        "hss" | "ass" | "ssa" | "txt" | "srt" | "sub" | "lrc" | "vtt" | "srv3" | "ytt"
    ) {
        return OpenKind::Subtitles;
    }
    if extra_subtitles
        .iter()
        .any(|extra| extra.eq_ignore_ascii_case(&ext))
    {
        return OpenKind::Subtitles;
    }
    OpenKind::Video
}

/// Reads and parses a `.hksession` JSON file up to 4 MiB.
pub fn parse_session_json(path: &Path) -> Option<SessionFile> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() > MAX_SESSION_FILE_BYTES {
        return None;
    }
    let mut raw = String::new();
    file.take(MAX_SESSION_FILE_BYTES + 1)
        .read_to_string(&mut raw)
        .ok()?;
    if raw.len() as u64 > MAX_SESSION_FILE_BYTES {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let tabs_val = value.get("tabs")?.as_array()?;
    let mut tabs = Vec::with_capacity(tabs_val.len());
    for entry in tabs_val {
        let obj = entry.as_object()?;
        let field = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        tabs.push(SessionTabEntry {
            subtitles: field("subtitles"),
            video: field("video"),
            audio: field("audio"),
            keyframes: field("keyframes"),
            timecodes: field("timecodes"),
        });
    }
    let current = value
        .get("current")
        .and_then(serde_json::Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(0);
    Some(SessionFile { tabs, current })
}

/// Returns `true` when any path referenced in `session` points to a remote/UNC network share.
pub fn session_has_remote_paths(session: &SessionFile) -> bool {
    let is_remote = |opt: &Option<String>| {
        opt.as_deref()
            .is_some_and(|p| p.starts_with(r"\\") || p.starts_with("//"))
    };
    session.tabs.iter().any(|tab| {
        is_remote(&tab.subtitles)
            || is_remote(&tab.video)
            || is_remote(&tab.audio)
            || is_remote(&tab.keyframes)
            || is_remote(&tab.timecodes)
    })
}

/// Host callbacks required by [`ForwardedLaunchRouter`] to execute deferred launch actions.
pub trait LaunchHost {
    fn quitting(&self) -> bool;
    fn quit_reviews(&self) -> i32;
    fn quit_approved(&self) -> bool;
    fn is_busy(&self) -> bool;
    fn target_untouched(&self) -> bool;
    fn extra_subtitle_extensions(&self) -> Vec<String> {
        Vec::new()
    }

    fn activate_window(&mut self, activation_token: &str);
    fn log_refused_link(&mut self, sanitized_link: &str);
    fn open_setting_link(&mut self, link: SettingLink);
    fn open_install_link(&mut self, plugin_id: &str);
    fn show_folder_picker(&mut self);
    fn open_folder(&mut self, path: &str, request: LaunchWindowRequest);
    fn open_new_window(&mut self) -> bool;
    fn open_subtitles(&mut self, path: &str, reuse_current: bool) -> bool;
    fn open_session_file(&mut self, path: &str) -> bool;
    fn open_video(&mut self, path: &str, reuse_current: bool) -> bool;
    fn open_keyframes(&mut self, path: &str, reuse_current: bool) -> bool;
    fn open_script(&mut self, path: &str) -> bool {
        let _ = path;
        false
    }
    fn open_multiple(&mut self, paths: &[String], reuse_first: bool) -> bool;
    fn on_files_forwarded(&mut self);
}

/// Pure, deterministic state machine coordinating forwarded files, deep links, folder pickers, and quit races.
#[derive(Debug, Default)]
pub struct ForwardedLaunchRouter {
    window_ready: bool,
    files: Vec<String>,
    window_request: LaunchWindowRequest,
    link: Option<String>,
    pick_folder: bool,
    pending_token: String,
    pending_activate: bool,
    after_quit_review: i32,
    quit_token: String,
    quit_token_review: i32,
    scheduled_in_ms: Option<u64>,
}

impl ForwardedLaunchRouter {
    /// Creates a router waiting for the main window to become ready.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when any files, deep links, or folder-picker requests are still queued.
    pub fn pending(&self) -> bool {
        !self.files.is_empty() || self.link.is_some() || self.pick_folder
    }

    /// Returns the remaining milliseconds until the next scheduled flush, if any.
    pub fn scheduled_in_ms(&self) -> Option<u64> {
        self.scheduled_in_ms
    }

    /// Marks the main window ready, replays deferred activation, and schedules any queued work.
    pub fn set_window_ready(&mut self, host: &mut impl LaunchHost) {
        self.window_ready = true;
        if self.pending_activate {
            self.pending_activate = false;
            let token = std::mem::take(&mut self.pending_token);
            host.activate_window(&token);
        }
        if self.pending() {
            self.scheduled_in_ms = Some(GATHER_MS);
        }
    }

    /// Queues a forwarded single-instance request and activates the window or defers until ready.
    pub fn take(&mut self, request: ForwardedRequest, host: &mut impl LaunchHost) {
        let before_files = self.files.len();
        self.keep(&request.files, host);
        if self.files.len() != before_files {
            self.window_request = request.window;
        }
        self.pick_folder = self.pick_folder || request.pick_folder;

        let mut token = request.activation_token;
        if host.quitting() && !token.is_empty() {
            self.quit_token = std::mem::take(&mut token);
            self.quit_token_review = host.quit_reviews();
        }
        if self.window_ready {
            host.activate_window(&token);
        } else {
            self.pending_activate = true;
            self.pending_token = token;
        }
        if self.pending() && self.window_ready {
            self.scheduled_in_ms = Some(GATHER_MS);
        }
        if request.files.is_empty() && host.quitting() {
            self.after_quit_review = host.quit_reviews();
        }
    }

    /// Notifies the router that an in-progress quit review was cancelled, replaying any held token.
    pub fn on_quit_cancelled(&mut self, host: &mut impl LaunchHost) {
        if self.quit_token.is_empty() || self.quit_token_review != host.quit_reviews() {
            return;
        }
        self.quit_token_review = 0;
        let token = std::mem::take(&mut self.quit_token);
        host.activate_window(&token);
    }

    /// Returns `true` when an empty start arrived during the quit review that was ultimately approved.
    pub fn start_after_quit(&self, host: &impl LaunchHost) -> bool {
        self.after_quit_review > 0
            && self.after_quit_review == host.quit_reviews()
            && host.quit_approved()
    }

    /// Returns the Wayland activation token captured during the approved quit review, if any.
    pub fn activation_token_after_quit(&self, host: &impl LaunchHost) -> String {
        if self.quit_token_review == host.quit_reviews() && host.quit_approved() {
            self.quit_token.clone()
        } else {
            String::new()
        }
    }

    /// Drains all unopened files and any pending deep link for hand-off to the next start on quit.
    pub fn take_unopened(&mut self) -> Vec<String> {
        self.scheduled_in_ms = None;
        let mut unopened = std::mem::take(&mut self.files);
        if let Some(link) = self.link.take() {
            unopened.push(link);
        }
        unopened
    }

    /// Advances the internal timer by `elapsed_ms`, flushing queued work once due.
    pub fn tick(&mut self, elapsed_ms: u64, host: &mut impl LaunchHost) {
        let Some(left) = self.scheduled_in_ms else {
            return;
        };
        if elapsed_ms < left {
            self.scheduled_in_ms = Some(left - elapsed_ms);
            return;
        }
        self.scheduled_in_ms = None;
        self.flush_step(host);
    }

    fn keep(&mut self, arguments: &[String], host: &mut impl LaunchHost) {
        for argument in arguments {
            if !is_app_link(argument) {
                self.files.push(argument.clone());
            } else if parse_install_link_id(argument).is_some()
                || parse_setting_link(argument).is_some()
            {
                self.link = Some(argument.clone());
            } else {
                host.log_refused_link(&sanitize_logged_link(argument));
            }
        }
    }

    fn flush_step(&mut self, host: &mut impl LaunchHost) {
        if !self.window_ready || !self.pending() {
            return;
        }
        if host.is_busy() {
            self.scheduled_in_ms = Some(BUSY_RETRY_MS);
            return;
        }
        if self.files.is_empty()
            && let Some(link) = self.link.take()
        {
            if let Some(setting) = parse_setting_link(&link) {
                host.open_setting_link(setting);
            } else if let Some(id) = parse_install_link_id(&link) {
                host.open_install_link(&id);
            }
            if self.pick_folder {
                self.scheduled_in_ms = Some(BUSY_RETRY_MS);
            }
            return;
        }
        if self.files.is_empty() {
            self.pick_folder = false;
            host.show_folder_picker();
            return;
        }
        if self.link.is_some() || self.pick_folder {
            self.scheduled_in_ms = Some(BUSY_RETRY_MS);
        }
        let files = std::mem::take(&mut self.files);
        let request = std::mem::take(&mut self.window_request);
        open_forwarded(files, request, host);
    }
}

fn sorted_files(mut files: Vec<String>) -> Vec<String> {
    files.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    files
}

fn open_forwarded(paths: Vec<String>, request: LaunchWindowRequest, host: &mut impl LaunchHost) {
    let mut files = Vec::new();
    let mut folder = false;
    for path in sorted_files(paths) {
        if open_kind_of(&path, false, &[]) == OpenKind::Folder {
            host.open_folder(&path, request);
            folder = true;
        } else {
            files.push(path);
        }
    }
    if files.is_empty() {
        return;
    }
    if !folder && request == LaunchWindowRequest::New && !host.open_new_window() {
        return;
    }
    let untouched = host.target_untouched();
    let extra = host.extra_subtitle_extensions();
    let accepted = if files.len() == 1 {
        let file = &files[0];
        match open_kind_of(file, true, &extra) {
            OpenKind::Subtitles => {
                fs::metadata(file).is_ok() && host.open_subtitles(file, untouched)
            }
            OpenKind::Session => host.open_session_file(file),
            OpenKind::Video => host.open_video(file, untouched),
            OpenKind::Keyframes => host.open_keyframes(file, untouched),
            OpenKind::Script => host.open_script(file),
            OpenKind::Folder | OpenKind::Refused => false,
        }
    } else {
        host.open_multiple(&files, untouched)
    };
    if accepted {
        host.on_files_forwarded();
    }
}
