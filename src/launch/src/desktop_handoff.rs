use std::fs;
use std::path::{Path, PathBuf};

/// URL schemes permitted to reach the desktop hand-off seam.
pub const RECORDED_SCHEMES: &[&str] = &["file", "http", "https"];

/// Exit code used by guarded processes when an unrecorded URL scheme was refused.
pub const UNHANDLED_EXIT_CODE: i32 = 70;

/// Detached child process invocation recorded by [`RecordingDesktopGuard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedProcess {
    pub program: String,
    pub arguments: Vec<String>,
}

/// Platform seam for opening URLs, revealing paths in the file manager, and spawning detached tools.
pub trait DesktopRoutes {
    fn open_url(&mut self, url: &str) -> bool;
    fn select_in_folder(&mut self, path: &Path);
    fn start_detached(&mut self, program: &str, arguments: &[String]) -> bool;
}

/// Dispatches desktop hand-offs through an injected [`DesktopRoutes`] backend.
pub struct DesktopHandoff<R: DesktopRoutes> {
    routes: R,
}

impl<R: DesktopRoutes> DesktopHandoff<R> {
    /// Creates a hand-off dispatcher backed by `routes`.
    pub fn new(routes: R) -> Self {
        Self { routes }
    }

    /// Borrows the underlying route implementation.
    pub fn routes(&self) -> &R {
        &self.routes
    }

    /// Mutably borrows the underlying route implementation.
    pub fn routes_mut(&mut self) -> &mut R {
        &mut self.routes
    }

    /// Opens `url` through the configured route.
    pub fn open_url(&mut self, url: &str) -> bool {
        self.routes.open_url(url)
    }

    /// Reveals `path` in the system file manager through the configured route.
    pub fn select_in_folder(&mut self, path: &Path) {
        self.routes.select_in_folder(path);
    }

    /// Launches a detached process through the configured route.
    pub fn start_detached(&mut self, program: &str, arguments: &[String]) -> bool {
        self.routes.start_detached(program, arguments)
    }
}

/// Callback notified when [`RecordingDesktopGuard`] refuses an unrecorded URL scheme.
pub type RefusalReporter = Box<dyn FnMut(&str) + Send>;

/// In-memory desktop hand-off guard that records allowed schemes and refuses all others.
pub struct RecordingDesktopGuard {
    opened: Vec<String>,
    revealed: Vec<PathBuf>,
    started: Vec<StartedProcess>,
    refused: Vec<String>,
    ever_refused: Vec<String>,
    diagnostics: Vec<String>,
    start_result: bool,
    refusal_reporter: Option<RefusalReporter>,
}

impl Default for RecordingDesktopGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordingDesktopGuard {
    /// Creates an empty recording guard whose detached starts succeed by default.
    pub fn new() -> Self {
        Self {
            opened: Vec::new(),
            revealed: Vec::new(),
            started: Vec::new(),
            refused: Vec::new(),
            ever_refused: Vec::new(),
            diagnostics: Vec::new(),
            start_result: true,
            refusal_reporter: None,
        }
    }

    /// Returns the URL schemes accepted by the guard.
    pub fn recorded_schemes() -> &'static [&'static str] {
        RECORDED_SCHEMES
    }

    /// Returns all URLs opened since creation or the last [`Self::clear`].
    pub fn opened(&self) -> &[String] {
        &self.opened
    }

    /// Returns all paths revealed since creation or the last [`Self::clear`].
    pub fn revealed(&self) -> &[PathBuf] {
        &self.revealed
    }

    /// Returns all detached starts recorded since creation or the last [`Self::clear`].
    pub fn started(&self) -> &[StartedProcess] {
        &self.started
    }

    /// Returns all URLs refused since creation or the last [`Self::clear`].
    pub fn refused(&self) -> &[String] {
        &self.refused
    }

    /// Returns all URLs refused without a custom reporter over the guard's full lifetime.
    pub fn ever_refused(&self) -> &[String] {
        &self.ever_refused
    }

    /// Returns formatted refusal diagnostic lines produced when no custom reporter is installed.
    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    /// Clears per-test recorded lists and resets [`Self::set_start_result`] to `true`.
    pub fn clear(&mut self) {
        self.opened.clear();
        self.revealed.clear();
        self.started.clear();
        self.refused.clear();
        self.start_result = true;
    }

    /// Configures the boolean returned by subsequent [`DesktopRoutes::start_detached`] calls.
    pub fn set_start_result(&mut self, started: bool) {
        self.start_result = started;
    }

    /// Installs or clears a custom refusal callback, returning any previously installed reporter.
    pub fn replace_refusal_report(
        &mut self,
        report: Option<RefusalReporter>,
    ) -> Option<RefusalReporter> {
        std::mem::replace(&mut self.refusal_reporter, report)
    }

    /// Returns [`UNHANDLED_EXIT_CODE`] when any unreported refusal occurred, or `0` otherwise.
    pub fn exit_code(&self) -> i32 {
        if self.ever_refused.is_empty() {
            0
        } else {
            UNHANDLED_EXIT_CODE
        }
    }

    fn refuse(&mut self, url: &str) {
        self.refused.push(url.to_owned());
        if let Some(reporter) = self.refusal_reporter.as_mut() {
            reporter(url);
        } else {
            self.ever_refused.push(url.to_owned());
            self.diagnostics.push(format!(
                "desktop guard: {url} was not opened: no test handler records its scheme, so it would have reached the desktop; the run fails at exit"
            ));
        }
    }
}

impl DesktopRoutes for RecordingDesktopGuard {
    fn open_url(&mut self, url: &str) -> bool {
        let Some(scheme) = url_scheme(url) else {
            self.refuse(url);
            return false;
        };
        if !RECORDED_SCHEMES
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        {
            self.refuse(url);
            return false;
        }
        self.opened.push(url.to_owned());
        true
    }

    fn select_in_folder(&mut self, path: &Path) {
        self.revealed.push(path.to_path_buf());
    }

    fn start_detached(&mut self, program: &str, arguments: &[String]) -> bool {
        self.started.push(StartedProcess {
            program: program.to_owned(),
            arguments: arguments.to_vec(),
        });
        self.start_result
    }
}

fn url_scheme(url: &str) -> Option<&str> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    if scheme.is_empty() {
        return None;
    }
    let bytes = scheme.as_bytes();
    if !bytes[0].is_ascii_alphabetic()
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
    Some(scheme)
}

/// Encodes a local filesystem `path` as a `file://` URL with percent-encoded special bytes.
pub fn file_url_from_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !raw.starts_with('/') {
        out.push('/');
    }
    for byte in raw.as_bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':');
        if keep {
            out.push(*byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

/// Builds the HikariSub user-guide documentation URL for `locale`.
pub fn user_guide_url(locale: &str) -> String {
    let lang = locale
        .split(['-', '_'])
        .next()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphabetic()))
        .unwrap_or("en");
    format!("https://hikarisub.org/{}/docs", lang.to_ascii_lowercase())
}

/// Builds a GitHub bug-report issue URL prefilled with `title` and `body`.
pub fn issue_report_url(title: &str, body: &str) -> String {
    let mut url = format!(
        "https://github.com/altqx/hikari/issues/new?template=bug.yml&title={}",
        percent_encode_query(title)
    );
    if !body.is_empty() {
        url.push_str("&body=");
        url.push_str(&percent_encode_query(body));
    }
    url
}

fn percent_encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

/// Ensures `user_folder` exists and opens it in the file manager via `desktop`, ignoring empty paths.
pub fn open_user_folder(user_folder: Option<&Path>, desktop: &mut impl DesktopRoutes) -> bool {
    let Some(folder) = user_folder else {
        return false;
    };
    if folder.as_os_str().is_empty() {
        return false;
    }
    if fs::create_dir_all(folder).is_err() {
        return false;
    }
    desktop.open_url(&file_url_from_path(folder))
}
