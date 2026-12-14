use crate::apply::command_line;
use crate::check::{
    APPLY_BAD_ARGUMENTS, APPLY_FAILED, APPLY_MISMATCH, APPLY_NO_SUMS, APPLY_OK, ApplyRequest,
    MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES, UpdatePackage, appimage_staging_path,
    is_release_version, is_sha256_hex, is_valid_asset_name, manual_install_command,
    update_copy_key,
};
use hikari_package_info::{
    PackageInfo, PackageKind, is_newer_version, parse_package_kind, parse_semver,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(unix)]
use std::process::{Child, Stdio};
use std::sync::Arc;
#[cfg(unix)]
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// State of [`UpdateInstaller`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum InstallerState {
    #[default]
    Idle,
    Downloading,
    Ready,
    Manual,
}

impl InstallerState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Downloading => "downloading",
            Self::Ready => "ready",
            Self::Manual => "manual",
        }
    }
}

/// Action returned by [`UpdateInstaller::install_at_exit`] for the caller to exec after shutdown.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ExitAction {
    pub program: String,
    pub arguments: Vec<String>,
}

/// How the `--hikari-apply-update` helper run by [`NsisHost::run_helper`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperRun {
    Exited(i32),
    /// The user said no at the UAC prompt; the update stays pending.
    Declined,
    NotStarted,
}

/// The Windows calls [`UpdateInstaller::install_at_exit`] installs NSIS updates through.
pub trait NsisHost: Send {
    /// Whether an all-users update may run elevated: this process already is, or `install_dir` is user-proof.
    fn may_elevate(&self, install_dir: &Path) -> bool;
    /// Runs `program parameters` hidden, through UAC when `elevate`, and waits for it.
    fn run_helper(&mut self, program: &Path, parameters: &str, elevate: bool) -> HelperRun;
}

/// Result of fetching a URL over an injected [`UpdateTransport`].
#[derive(Clone, Debug)]
pub enum FetchError {
    Status(u16),
    TooLarge,
    Io(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(code) => write!(f, "HTTP {code}"),
            Self::TooLarge => write!(f, "response exceeded size limit"),
            Self::Io(msg) => f.write_str(msg),
        }
    }
}

/// Injectable HTTP/file fetch transport so tests never touch the network.
pub trait UpdateTransport: Send + Sync {
    fn fetch(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, FetchError>;
}

/// Local `file://` transport used in tests against fixture directories on disk.
#[derive(Debug, Default)]
pub struct LocalFileTransport;

impl UpdateTransport for LocalFileTransport {
    fn fetch(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, FetchError> {
        let path =
            local_path_from_url(url).ok_or_else(|| FetchError::Io("unsupported URL".to_owned()))?;
        let mut file = File::open(&path).map_err(|err| FetchError::Io(err.to_string()))?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 32 * 1024];
        loop {
            let n = file
                .read(&mut chunk)
                .map_err(|err| FetchError::Io(err.to_string()))?;
            if n == 0 {
                break;
            }
            if buf.len().saturating_add(n) > max_bytes {
                return Err(FetchError::TooLarge);
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        Ok(buf)
    }
}

pub(crate) fn local_path_from_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.split('?').next().unwrap_or(rest);
    let decoded = percent_decode(rest)?;
    #[cfg(windows)]
    {
        let stripped = decoded.strip_prefix('/').unwrap_or(&decoded);
        Some(PathBuf::from(stripped))
    }
    #[cfg(not(windows))]
    {
        Some(PathBuf::from(decoded))
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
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

/// Callback invoked when the user asks to reveal the downloaded installer in their file manager.
pub type RevealCallback = Arc<dyn Fn(&Path) + Send + Sync>;

/// Callback invoked when the user asks to open a release URL in their browser.
pub type OpenUrlCallback = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Runtime environment configuration for [`UpdateInstaller`] and [`crate::UpdateChecker`].
#[derive(Clone)]
pub struct UpdateEnvironment {
    pub package: PackageInfo,
    pub cache_dir: String,
    pub executable: String,
    pub os_version: String,
    pub glibc_version: String,
    pub pkexec: String,
    pub helper: String,
    pub relaunch: String,
    pub aur_helper: String,
    pub health_timeout_ms: u64,
    pub windows: bool,
    pub reveal: Option<RevealCallback>,
    pub open_url: Option<OpenUrlCallback>,
}

impl Default for UpdateEnvironment {
    fn default() -> Self {
        Self {
            package: PackageInfo::default(),
            cache_dir: String::new(),
            executable: String::new(),
            os_version: String::new(),
            glibc_version: String::new(),
            pkexec: String::new(),
            helper: "/opt/hikarisub/libexec/hikarisub-update-helper".to_owned(),
            relaunch: "/usr/bin/hikarisub".to_owned(),
            aur_helper: String::new(),
            health_timeout_ms: 15_000,
            windows: cfg!(windows),
            reveal: None,
            open_url: None,
        }
    }
}

impl UpdateEnvironment {
    /// Describes the running process: its package, update cache and executable.
    pub fn current() -> Self {
        Self {
            package: hikari_package_info::detect_current_package_kind(),
            cache_dir: default_cache_dir()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default(),
            executable: std::env::current_exe()
                .map(|exe| exe.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ..Self::default()
        }
    }
}

/// The update cache shared with every earlier release: `%LOCALAPPDATA%\HikariSub\Updates` or `$XDG_CACHE_HOME/HikariSub/Updates`.
pub fn default_cache_dir() -> Option<PathBuf> {
    cache_dir_from(
        cfg!(windows),
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

fn cache_dir_from(
    windows: bool,
    local_app_data: Option<PathBuf>,
    xdg_cache_home: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    let base = if windows {
        local_app_data.filter(|dir| !dir.as_os_str().is_empty())?
    } else {
        match xdg_cache_home.filter(|dir| dir.is_absolute()) {
            Some(dir) => dir,
            None => home?.join(".cache"),
        }
    };
    Some(base.join("HikariSub").join("Updates"))
}

/// Outcome of a synchronous [`UpdateInstaller::download`] call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadOutcome {
    Ignored,
    Ready,
    Failed { message: String, report: bool },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PendingRecord {
    schema: i64,
    version: String,
    kind: String,
    file: String,
    sha256: String,
    size: i64,
    #[serde(default, skip_serializing_if = "is_false")]
    manual: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    downloaded: String,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ResultRecord {
    version: String,
    ok: bool,
    code: i32,
    message: String,
}

fn is_native(kind: PackageKind) -> bool {
    matches!(kind, PackageKind::Deb | PackageKind::Rpm)
}

fn iso_timestamp_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}Z")
}

fn sha256_file_matches(path: &Path, expected_size: i64, expected_hex: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() as i64 != expected_size {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex.eq_ignore_ascii_case(expected_hex)
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> bool {
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let tmp = path.with_extension("tmp");
    let Ok(mut file) = File::create(&tmp) else {
        return false;
    };
    if file.write_all(bytes).is_err() || file.sync_all().is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    drop(file);
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    true
}

#[cfg(unix)]
fn is_writable_path(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let mode = meta.mode();
    if meta.is_dir() {
        let probe = path.join(format!(".hikari-probe-{}", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(_) => {
                let _ = fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    } else {
        (mode & 0o222) != 0 && fs::OpenOptions::new().append(true).open(path).is_ok()
    }
}

#[cfg(not(unix))]
fn is_writable_path(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false)
}

#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) {}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let stat_path = format!("/proc/{pid}/stat");
    match fs::read_to_string(&stat_path) {
        Ok(line) => match line.rfind(')') {
            Some(close) => line
                .as_bytes()
                .get(close + 2)
                .map(|&b| b != b'Z')
                .unwrap_or(true),
            None => true,
        },
        Err(_) => false,
    }
}

#[cfg(unix)]
fn group_alive(group: u32) -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    let mut listed = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(line) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(close) = line.rfind(')') else {
            continue;
        };
        listed = true;
        let Some(rest) = line.get(close + 2..) else {
            continue;
        };
        let mut fields = rest.split(' ');
        let state = fields.next().unwrap_or("");
        let _ppid = fields.next();
        let pgrp = fields.next().and_then(|s| s.parse::<u32>().ok());
        if pgrp == Some(group) && state != "Z" {
            return true;
        }
    }
    !listed
}

#[cfg(unix)]
fn stop_image(child: &mut Child) {
    let pid = child.id();
    let target = format!("-{pid}");
    let _ = Command::new("kill")
        .args(["-s", "TERM", "--", &target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let _ = child.try_wait();
        if !process_alive(pid) && !group_alive(pid) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if group_alive(pid) || process_alive(pid) {
        let _ = Command::new("kill")
            .args(["-s", "KILL", "--", &target])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let _ = child.try_wait();
        if !process_alive(pid) && !group_alive(pid) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.wait();
}

/// Manages downloaded updates, verification, staging markers, and exit/startup hand-off.
pub struct UpdateInstaller {
    env: UpdateEnvironment,
    running: String,
    transport: Arc<dyn UpdateTransport>,
    state: InstallerState,
    progress: f64,
    restart: bool,
    watched: bool,
    pending: PendingRecord,
    nsis_host: Option<Box<dyn NsisHost>>,
}

impl UpdateInstaller {
    pub fn new(env: UpdateEnvironment, running_version: impl Into<String>) -> Self {
        Self::with_transport(env, running_version, Arc::new(LocalFileTransport))
    }

    pub fn with_transport(
        env: UpdateEnvironment,
        running_version: impl Into<String>,
        transport: Arc<dyn UpdateTransport>,
    ) -> Self {
        Self {
            env,
            running: running_version.into(),
            transport,
            state: InstallerState::Idle,
            progress: 0.0,
            restart: false,
            watched: false,
            pending: PendingRecord::default(),
            nsis_host: None,
        }
    }

    /// Lets [`Self::install_at_exit`] install NSIS updates on Windows.
    pub fn with_nsis_host(mut self, host: Box<dyn NsisHost>) -> Self {
        self.nsis_host = Some(host);
        self
    }

    pub fn environment(&self) -> &UpdateEnvironment {
        &self.env
    }

    pub fn state(&self) -> InstallerState {
        self.state
    }

    pub fn progress(&self) -> f64 {
        self.progress
    }

    pub fn ready_version(&self) -> &str {
        &self.pending.version
    }

    pub fn ready_file(&self) -> &str {
        &self.pending.file
    }

    pub fn restart_requested(&self) -> bool {
        self.restart
    }

    pub fn expect_health_report(&mut self) {
        self.watched = true;
    }

    pub fn restart_now(&mut self) {
        if self.state == InstallerState::Ready {
            self.restart = true;
        }
    }

    pub fn cancel_restart(&mut self) {
        self.restart = false;
    }

    pub fn show_in_folder(&self) {
        if !self.pending.file.is_empty()
            && let Some(reveal) = &self.env.reveal
        {
            reveal(Path::new(&self.pending.file));
        }
    }

    pub fn manual_command(&self) -> String {
        if self.state != InstallerState::Manual {
            return String::new();
        }
        manual_install_command(&self.env.helper, &self.pending.file, &self.pending.version)
    }

    fn kind_token(&self) -> &'static str {
        self.env.package.kind.token(self.env.windows)
    }

    fn app_image_str(&self) -> String {
        self.env
            .package
            .app_image
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn copy_key(&self) -> String {
        update_copy_key(self.kind_token(), &self.app_image_str())
    }

    fn version_dir(&self, version: &str) -> String {
        format!("{}/{}/{}", self.env.cache_dir, self.copy_key(), version)
    }

    fn pending_path(&self) -> PathBuf {
        PathBuf::from(format!(
            "{}/pending-{}.json",
            self.env.cache_dir,
            self.copy_key()
        ))
    }

    fn result_path(&self) -> PathBuf {
        PathBuf::from(format!(
            "{}/last-result-{}.json",
            self.env.cache_dir,
            self.copy_key()
        ))
    }

    fn installing_path(&self) -> PathBuf {
        PathBuf::from(format!(
            "{}/installing-{}",
            self.env.cache_dir,
            self.copy_key()
        ))
    }

    #[cfg(unix)]
    fn at_start_path(&self) -> PathBuf {
        PathBuf::from(format!(
            "{}/at-start-{}",
            self.env.cache_dir,
            self.copy_key()
        ))
    }

    fn appimage_staging(&self, version: &str) -> String {
        appimage_staging_path(&self.app_image_str(), version)
    }

    fn belongs_to_another_copy(&self, pending: &PendingRecord) -> bool {
        let Some(kind) = parse_package_kind(&pending.kind) else {
            return false;
        };
        if pending.kind != self.kind_token() {
            return true;
        }
        kind == PackageKind::AppImage && pending.file != self.appimage_staging(&pending.version)
    }

    #[cfg(unix)]
    fn read_pending(&self) -> Option<PendingRecord> {
        let mut file = File::open(self.pending_path()).ok()?;
        let mut buf = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_MANIFEST_BYTES as u64)
            .read_to_end(&mut buf)
            .ok()?;
        let pending: PendingRecord = serde_json::from_slice(&buf).ok()?;
        if pending.schema != 1 {
            return None;
        }
        Some(pending)
    }

    fn write_pending(&self, pending: &PendingRecord) -> bool {
        let mut record = pending.clone();
        record.schema = 1;
        record.downloaded = iso_timestamp_now();
        let Ok(bytes) = serde_json::to_vec(&record) else {
            return false;
        };
        write_atomic_bytes(&self.pending_path(), &bytes)
    }

    fn drop_pending(&mut self) {
        let _ = fs::remove_file(self.pending_path());
        self.pending = PendingRecord::default();
        self.restart = false;
        self.state = InstallerState::Idle;
    }

    fn write_result(&self, version: &str, code: i32, message: &str) {
        let record = ResultRecord {
            version: version.to_owned(),
            ok: false,
            code,
            message: message.to_owned(),
        };
        if let Ok(bytes) = serde_json::to_vec(&record) {
            let _ = write_atomic_bytes(&self.result_path(), &bytes);
        }
    }

    fn make_ready(&mut self, mut pending: PendingRecord) {
        pending.manual = is_native(self.env.package.kind) && self.env.pkexec.is_empty();
        self.pending = pending;
        self.write_pending(&self.pending);
        self.progress = 1.0;
        self.state = if self.pending.manual {
            InstallerState::Manual
        } else {
            InstallerState::Ready
        };
    }

    /// Returns whether this installation kind and location support in-app update installation.
    pub fn can_install(&self) -> bool {
        if self.env.cache_dir.is_empty() || !self.env.package.kind.installs_updates() {
            return false;
        }
        if self.env.package.kind == PackageKind::AppImage {
            let Some(image) = &self.env.package.app_image else {
                return false;
            };
            let Some(parent) = image.parent() else {
                return false;
            };
            return image.is_file() && is_writable_path(image) && is_writable_path(parent);
        }
        if self.env.windows {
            matches!(
                self.env.package.kind,
                PackageKind::NsisUser | PackageKind::NsisMachine
            )
        } else {
            is_native(self.env.package.kind)
        }
    }

    /// Reconciles leftover files, adopts a verified pending update, and returns any last failure message once.
    pub fn start(&mut self) -> String {
        if self.env.cache_dir.is_empty() {
            return String::new();
        }
        let mut message = String::new();
        let mut installing = String::new();
        let installing_path = self.installing_path();
        if let Ok(file) = File::open(&installing_path) {
            let mut buf = Vec::new();
            let _ = file.take(64).read_to_end(&mut buf);
            installing = String::from_utf8_lossy(&buf).trim().to_owned();
            let _ = fs::remove_file(&installing_path);
        }
        let result_path = self.result_path();
        if let Ok(file) = File::open(&result_path) {
            installing.clear();
            let mut buf = Vec::new();
            let _ = file.take(MAX_MANIFEST_BYTES as u64).read_to_end(&mut buf);
            let _ = fs::remove_file(&result_path);
            if let Ok(r) = serde_json::from_slice::<ResultRecord>(&buf)
                && !r.ok
            {
                message = if r.message.is_empty() {
                    format!(
                        "The update to HikariSub {} could not be installed (error {}).",
                        r.version, r.code
                    )
                } else {
                    r.message
                };
            }
        }
        if is_release_version(&installing) && is_newer_version(&installing, &self.running) {
            message = format!(
                "HikariSub {installing} was not installed: its installer did not finish. If another administrator account approved it, that account was told why."
            );
        }

        let token = self.kind_token();
        let pending_path = self.pending_path();
        if let Ok(file) = File::open(&pending_path) {
            let mut buf = Vec::new();
            let _ = file.take(MAX_MANIFEST_BYTES as u64).read_to_end(&mut buf);
            let parsed = serde_json::from_slice::<PendingRecord>(&buf).ok();
            if let Some(mut pending) = parsed {
                if self.belongs_to_another_copy(&pending) {
                    // Another copy's update: neither offered nor removed.
                } else if pending.schema == 1 && !is_newer_version(&pending.version, &self.running)
                {
                    let _ = fs::remove_file(&pending.file);
                    let _ = fs::remove_file(&pending_path);
                    if self.env.package.kind == PackageKind::AppImage
                        && let Some(image) = &self.env.package.app_image
                        && !self.watched
                    {
                        let _ = fs::remove_file(format!("{}.old", image.to_string_lossy()));
                    }
                } else if pending.schema != 1
                    || pending.kind != token
                    || fs::metadata(&pending.file)
                        .map(|m| !m.is_file() || m.len() as i64 != pending.size)
                        .unwrap_or(true)
                    || !self.can_install()
                {
                    let _ = fs::remove_file(&pending.file);
                    let _ = fs::remove_file(&pending_path);
                } else {
                    pending.manual = pending.manual
                        || (is_native(self.env.package.kind) && self.env.pkexec.is_empty());
                    self.pending = pending;
                    self.state = if self.pending.manual {
                        InstallerState::Manual
                    } else {
                        InstallerState::Ready
                    };
                }
            } else {
                let _ = fs::remove_file(&pending_path);
            }
        }

        let copy_dir = PathBuf::from(format!("{}/{}", self.env.cache_dir, self.copy_key()));
        if let Ok(entries) = fs::read_dir(&copy_dir) {
            for entry in entries.flatten() {
                if !entry.path().is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if parse_semver(&name).is_some() && !is_newer_version(&name, &self.running) {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        message
    }

    /// Downloads `package` from `url`, verifies exact size and SHA-256, and records the pending update.
    pub fn download(
        &mut self,
        version: &str,
        package: &UpdatePackage,
        url: &str,
        interactive: bool,
    ) -> DownloadOutcome {
        if !self.can_install()
            || !is_release_version(version)
            || !is_newer_version(version, &self.running)
            || !is_valid_asset_name(&package.name)
            || package.size <= 0
            || package.size > MAX_PACKAGE_BYTES
            || !is_sha256_hex(&package.sha256)
        {
            return DownloadOutcome::Ignored;
        }
        if matches!(self.state, InstallerState::Ready | InstallerState::Manual)
            && self.pending.version == version
        {
            return DownloadOutcome::Ready;
        }
        let target = if self.env.package.kind == PackageKind::AppImage {
            self.appimage_staging(version)
        } else {
            format!("{}/{}", self.version_dir(version), package.name)
        };
        if target.is_empty() {
            return DownloadOutcome::Ignored;
        }
        let candidate = PendingRecord {
            schema: 1,
            version: version.to_owned(),
            kind: self.kind_token().to_owned(),
            file: target.clone(),
            sha256: package.sha256.clone(),
            size: package.size,
            manual: false,
            downloaded: String::new(),
        };
        if sha256_file_matches(
            Path::new(&candidate.file),
            candidate.size,
            &candidate.sha256,
        ) {
            self.make_ready(candidate);
            return DownloadOutcome::Ready;
        }
        let target_path = Path::new(&target);
        if let Some(parent) = target_path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return self.fail_download(
                format!("Cannot write the update to {}", parent.display()),
                interactive,
            );
        }
        let part_path = PathBuf::from(format!("{target}.part"));
        let Ok(mut part) = File::create(&part_path) else {
            return self.fail_download(
                format!(
                    "Cannot write the update to {}",
                    target_path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
                interactive,
            );
        };
        self.progress = 0.0;
        self.state = InstallerState::Downloading;

        let max_bytes = usize::try_from(package.size.max(0)).unwrap_or(usize::MAX);
        let bytes = match self.transport.fetch(url, max_bytes) {
            Ok(bytes) => bytes,
            Err(err) => {
                drop(part);
                let _ = fs::remove_file(&part_path);
                return self
                    .fail_download(format!("Cannot download the update: {err}"), interactive);
            }
        };

        if bytes.len() as i64 != package.size {
            drop(part);
            let _ = fs::remove_file(&part_path);
            return self.fail_download(
                "The downloaded update does not match its checksum, so it was deleted.".to_owned(),
                interactive,
            );
        }
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(64);
        for byte in digest {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{byte:02x}");
        }
        if !hex.eq_ignore_ascii_case(&package.sha256) {
            drop(part);
            let _ = fs::remove_file(&part_path);
            return self.fail_download(
                "The downloaded update does not match its checksum, so it was deleted.".to_owned(),
                interactive,
            );
        }

        if part.write_all(&bytes).is_err() || part.sync_all().is_err() {
            drop(part);
            let _ = fs::remove_file(&part_path);
            return self.fail_download(
                format!(
                    "Cannot write the update to {}",
                    target_path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
                interactive,
            );
        }
        drop(part);
        if self.env.package.kind == PackageKind::AppImage {
            set_executable(&part_path);
        }
        let _ = fs::remove_file(target_path);
        if fs::rename(&part_path, target_path).is_err() {
            let _ = fs::remove_file(&part_path);
            return self.fail_download(
                format!(
                    "Cannot write the update to {}",
                    target_path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
                interactive,
            );
        }
        self.make_ready(candidate);
        DownloadOutcome::Ready
    }

    fn fail_download(&mut self, message: String, interactive: bool) -> DownloadOutcome {
        self.state = if self.pending.version.is_empty() {
            InstallerState::Idle
        } else if self.pending.manual {
            InstallerState::Manual
        } else {
            InstallerState::Ready
        };
        DownloadOutcome::Failed {
            message,
            report: interactive,
        }
    }

    /// Re-verifies the staged package and hands off installation at application exit.
    pub fn install_at_exit(&mut self, busy: Option<&mut dyn FnMut()>) -> ExitAction {
        if self.state != InstallerState::Ready
            || self.pending.version.is_empty()
            || !is_newer_version(&self.pending.version, &self.running)
        {
            return ExitAction::default();
        }
        if !sha256_file_matches(
            Path::new(&self.pending.file),
            self.pending.size,
            &self.pending.sha256,
        ) {
            let restart = self.restart;
            let version = self.pending.version.clone();
            let _ = fs::remove_file(&self.pending.file);
            self.drop_pending();
            self.write_result(
                &version,
                2,
                &format!(
                    "The download of HikariSub {version} changed or went missing, so it was not installed. It is downloaded again at the next check."
                ),
            );
            if restart {
                return self.start_installed();
            }
            return ExitAction::default();
        }
        match self.env.package.kind {
            PackageKind::NsisUser | PackageKind::NsisMachine => self.install_nsis(busy),
            PackageKind::AppImage => self.install_appimage(),
            PackageKind::Deb | PackageKind::Rpm => self.install_native(busy),
            _ => ExitAction::default(),
        }
    }

    fn install_nsis(&mut self, busy: Option<&mut dyn FnMut()>) -> ExitAction {
        let Some(mut host) = self.nsis_host.take() else {
            return ExitAction::default();
        };
        let action = self.install_nsis_with(host.as_mut(), busy);
        self.nsis_host = Some(host);
        action
    }

    fn install_nsis_with(
        &mut self,
        host: &mut dyn NsisHost,
        busy: Option<&mut dyn FnMut()>,
    ) -> ExitAction {
        let machine = self.env.package.kind == PackageKind::NsisMachine;
        let version = self.pending.version.clone();
        let file = self.pending.file.clone();
        let again = if self.restart {
            self.start_installed()
        } else {
            ExitAction::default()
        };
        let program = PathBuf::from(&self.env.executable);
        let install_dir = program.parent().unwrap_or(Path::new(""));
        if machine && !host.may_elevate(install_dir) {
            let _ = fs::remove_file(self.pending_path());
            self.write_result(
                &version,
                APPLY_FAILED,
                &format!(
                    "HikariSub is installed for all users in a folder that can be changed without administrator rights, so HikariSub {version} was not installed automatically. Run {file} to install it."
                ),
            );
            return again;
        }
        let parameters = command_line(&ApplyRequest {
            version: version.clone(),
            file: file.clone(),
            pid: std::process::id(),
            relaunch: self.restart,
        });
        if let Some(show_busy) = busy {
            show_busy();
        }
        let code = match host.run_helper(&program, &parameters, machine) {
            HelperRun::Declined => return again,
            HelperRun::NotStarted => APPLY_FAILED,
            HelperRun::Exited(code) => code,
        };
        if code == APPLY_OK {
            write_atomic_bytes(&self.installing_path(), version.as_bytes());
            return ExitAction::default();
        }
        let message = match code {
            APPLY_MISMATCH | APPLY_BAD_ARGUMENTS => {
                let _ = fs::remove_file(&file);
                let _ = fs::remove_file(self.pending_path());
                format!(
                    "The downloaded HikariSub {version} package did not pass its checks, so it was not installed."
                )
            }
            APPLY_NO_SUMS => format!(
                "HikariSub {version} could not be checked against its release on GitHub, so it was not installed. It will be tried again when you next quit."
            ),
            _ => format!(
                "The installer of HikariSub {version} could not be started. Run {file} to install it."
            ),
        };
        self.write_result(&version, code, &message);
        again
    }

    fn start_installed(&self) -> ExitAction {
        ExitAction {
            program: self.env.executable.clone(),
            arguments: Vec::new(),
        }
    }

    fn install_appimage(&mut self) -> ExitAction {
        #[cfg(unix)]
        {
            if !self.restart {
                let _ = write_atomic_bytes(&self.at_start_path(), self.pending.version.as_bytes());
                return ExitAction::default();
            }
            if !self.replace_appimage(&[]) {
                return self.start_installed();
            }
            ExitAction::default()
        }
        #[cfg(not(unix))]
        {
            ExitAction::default()
        }
    }

    /// Installs a deferred AppImage update at startup when an `at-start` marker was left by exit.
    pub fn install_appimage_at_start(&mut self, arguments: &[String]) -> bool {
        #[cfg(unix)]
        {
            if self.env.package.kind != PackageKind::AppImage
                || self.env.cache_dir.is_empty()
                || self.env.package.app_image.is_none()
            {
                return false;
            }
            let marker = self.at_start_path();
            let Ok(file) = File::open(&marker) else {
                return false;
            };
            let mut buf = Vec::new();
            let _ = file.take(64).read_to_end(&mut buf);
            let version = String::from_utf8_lossy(&buf).trim().to_owned();
            let pending = self.read_pending();
            if let Some(ref p) = pending
                && self.belongs_to_another_copy(p)
            {
                return false;
            }
            let _ = fs::remove_file(&marker);
            let Some(pending) = pending else {
                return false;
            };
            if pending.version != version
                || pending.kind != self.kind_token()
                || !is_newer_version(&pending.version, &self.running)
                || !self.can_install()
                || !sha256_file_matches(Path::new(&pending.file), pending.size, &pending.sha256)
            {
                return false;
            }
            self.pending = pending;
            self.restart = true;
            self.replace_appimage(arguments)
        }
        #[cfg(not(unix))]
        {
            let _ = arguments;
            false
        }
    }

    #[cfg(unix)]
    fn replace_appimage(&self, arguments: &[String]) -> bool {
        let Some(image) = self.env.package.app_image.as_ref() else {
            return false;
        };
        let image_str = image.to_string_lossy().into_owned();
        let old = PathBuf::from(format!("{image_str}.old"));
        let fresh = PathBuf::from(&self.pending.file);
        let version = self.pending.version.clone();
        let _ = fs::remove_file(&old);
        if fs::hard_link(image, &old).is_err()
            && fs::rename(image, &old).is_err()
            && fs::copy(image, &old).is_err()
        {
            self.write_result(
                &version,
                2,
                &format!("Cannot keep a copy of {image_str}, so the update was not installed."),
            );
            return false;
        }
        if fs::rename(&fresh, image).is_err() {
            if !image.exists() {
                let _ = fs::rename(&old, image);
            }
            self.write_result(
                &version,
                2,
                &format!("Cannot replace {image_str}, so the update was not installed."),
            );
            return false;
        }
        let health = PathBuf::from(format!(
            "{}/health-{}-{}",
            self.env.cache_dir,
            self.copy_key(),
            version
        ));
        let _ = fs::remove_file(&health);
        let mut child_args = vec![
            format!("--hikari-updated-from={}", self.running),
            format!("--hikari-health={}", health.display()),
        ];
        child_args.extend(arguments.iter().cloned());

        let mut cmd = Command::new("setsid");
        cmd.arg(image).args(&child_args);
        for var in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
            cmd.env_remove(var);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        if let Ok(mut child) = cmd.spawn() {
            let pid = child.id();
            let deadline = Instant::now() + Duration::from_millis(self.env.health_timeout_ms);
            while Instant::now() < deadline {
                if health.exists() {
                    let _ = fs::remove_file(&health);
                    return true;
                }
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                if !process_alive(pid) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            stop_image(&mut child);
        }
        let _ = fs::rename(&old, image);
        self.write_result(
            &version,
            1,
            &format!("HikariSub {version} did not start, so the version you had was put back."),
        );
        let _ = Command::new(image)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        true
    }

    fn install_native(&mut self, busy: Option<&mut dyn FnMut()>) -> ExitAction {
        let version = self.pending.version.clone();
        let again = if self.restart {
            ExitAction {
                program: self.env.executable.clone(),
                arguments: Vec::new(),
            }
        } else {
            ExitAction::default()
        };
        if self.env.pkexec.is_empty() {
            return again;
        }
        if let Some(show_busy) = busy {
            show_busy();
        }
        let started = Instant::now();
        let status = Command::new(&self.env.pkexec)
            .args([&self.env.helper, "install", &self.pending.file, &version])
            .status();
        let code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
        if code == 0 {
            if !self.restart {
                return ExitAction::default();
            }
            return ExitAction {
                program: self.env.relaunch.clone(),
                arguments: vec![format!("--hikari-updated-from={}", self.running)],
            };
        }
        if code == 126 || code == 127 {
            if code == 127 && started.elapsed() < Duration::from_secs(2) {
                self.pending.manual = true;
                self.write_pending(&self.pending);
            }
            return again;
        }
        let message = match code {
            2 | 3 => {
                let _ = fs::remove_file(&self.pending.file);
                let _ = fs::remove_file(self.pending_path());
                format!(
                    "The downloaded HikariSub {version} package did not pass its checks, so it was not installed."
                )
            }
            APPLY_NO_SUMS => format!(
                "HikariSub {version} could not be checked against its release on GitHub, so it was not installed. It will be tried again when you next quit."
            ),
            5 => format!(
                "HikariSub {version} was not installed because the package manager is busy. It will be installed when you next quit."
            ),
            _ => format!(
                "The package manager could not install HikariSub {version} (error {code}). The file is {}.",
                self.pending.file
            ),
        };
        self.write_result(&version, code, &message);
        again
    }

    /// Writes `health_file` only when it lives directly inside `cache_dir` with a `health-` prefix, then removes `$APPIMAGE.old`.
    pub fn report_healthy(&self, health_file: &str) {
        if self.env.cache_dir.is_empty() || health_file.is_empty() {
            return;
        }
        let file = Path::new(health_file);
        let cache = Path::new(&self.env.cache_dir);
        let Some(parent) = file.parent() else {
            return;
        };
        let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        let (Ok(parent_canon), Ok(cache_canon)) =
            (fs::canonicalize(parent), fs::canonicalize(cache))
        else {
            return;
        };
        if parent_canon != cache_canon || !name.starts_with("health-") {
            return;
        }
        let target = cache_canon.join(name);
        if fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .is_err()
        {
            return;
        }
        if self.env.package.kind == PackageKind::AppImage
            && let Some(image) = &self.env.package.app_image
        {
            let _ = fs::remove_file(format!("{}.old", image.to_string_lossy()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "hikari-updates-unit-{label}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn download_rejects_invalid_boundary_inputs() {
        let dir = TestDir::new("download-bounds");
        let cache = dir.0.join("cache");
        fs::create_dir_all(&cache).unwrap();
        let env = UpdateEnvironment {
            package: PackageInfo {
                kind: PackageKind::Deb,
                ..PackageInfo::default()
            },
            cache_dir: cache.to_string_lossy().into_owned(),
            windows: false,
            ..UpdateEnvironment::default()
        };
        let mut installer = UpdateInstaller::new(env, "0.1.0");
        let valid_sha = "a".repeat(64);
        let valid_pkg = UpdatePackage {
            name: "hikarisub-0.2.0-linux-amd64.deb".to_owned(),
            size: 16,
            sha256: valid_sha.clone(),
            ..UpdatePackage::default()
        };

        assert_eq!(
            installer.download("../../0.2.0", &valid_pkg, "file:///unused", true),
            DownloadOutcome::Ignored
        );
        let mut bad_name = valid_pkg.clone();
        bad_name.name = "../escape.deb".to_owned();
        assert_eq!(
            installer.download("0.2.0", &bad_name, "file:///unused", true),
            DownloadOutcome::Ignored
        );
        let mut zero_size = valid_pkg.clone();
        zero_size.size = 0;
        assert_eq!(
            installer.download("0.2.0", &zero_size, "file:///unused", true),
            DownloadOutcome::Ignored
        );
        let mut huge_size = valid_pkg.clone();
        huge_size.size = MAX_PACKAGE_BYTES + 1;
        assert_eq!(
            installer.download("0.2.0", &huge_size, "file:///unused", true),
            DownloadOutcome::Ignored
        );
        let mut bad_sha = valid_pkg;
        bad_sha.sha256 = "not-a-sha256".to_owned();
        assert_eq!(
            installer.download("0.2.0", &bad_sha, "file:///unused", true),
            DownloadOutcome::Ignored
        );
        assert_eq!(installer.state(), InstallerState::Idle);
    }

    struct FakeNsisHost {
        may_elevate: bool,
        outcome: HelperRun,
        runs: Vec<(String, bool)>,
    }

    impl NsisHost for FakeNsisHost {
        fn may_elevate(&self, _install_dir: &Path) -> bool {
            self.may_elevate
        }

        fn run_helper(&mut self, _program: &Path, parameters: &str, elevate: bool) -> HelperRun {
            self.runs.push((parameters.to_owned(), elevate));
            self.outcome
        }
    }

    #[test]
    fn nsis_updates_hand_off_to_the_apply_helper_and_keep_their_markers() {
        let dir = TestDir::new("nsis");
        let cache = dir.0.join("cache");
        fs::create_dir_all(&cache).unwrap();
        let setup = cache.join("HikariSub-0.2.0-windows-x64-setup.exe");
        let installer_for = |kind| {
            fs::write(&setup, b"setup").unwrap();
            let env = UpdateEnvironment {
                package: PackageInfo {
                    kind,
                    ..PackageInfo::default()
                },
                cache_dir: cache.to_string_lossy().into_owned(),
                executable: dir.0.join("HikariSub.exe").to_string_lossy().into_owned(),
                windows: true,
                ..UpdateEnvironment::default()
            };
            let mut installer = UpdateInstaller::new(env, "0.1.0");
            installer.pending = PendingRecord {
                version: "0.2.0".to_owned(),
                file: setup.to_string_lossy().into_owned(),
                ..PendingRecord::default()
            };
            fs::write(installer.pending_path(), b"{}").unwrap();
            installer
        };
        let host = |may_elevate, outcome| FakeNsisHost {
            may_elevate,
            outcome,
            runs: Vec::new(),
        };

        let mut installer = installer_for(PackageKind::NsisUser);
        let mut ok = host(true, HelperRun::Exited(APPLY_OK));
        assert_eq!(
            installer.install_nsis_with(&mut ok, None),
            ExitAction::default()
        );
        let (parameters, elevate) = &ok.runs[0];
        let expected = format!(
            "--hikari-apply-update \"0.2.0\" \"{}\" {} 0",
            setup.to_string_lossy(),
            std::process::id()
        );
        assert_eq!((parameters.as_str(), *elevate), (expected.as_str(), false));
        assert_eq!(fs::read(installer.installing_path()).unwrap(), b"0.2.0");

        let mut installer = installer_for(PackageKind::NsisMachine);
        let mut unsafe_folder = host(false, HelperRun::Exited(APPLY_OK));
        installer.install_nsis_with(&mut unsafe_folder, None);
        assert!(unsafe_folder.runs.is_empty());
        assert!(!installer.pending_path().exists());
        assert!(installer.result_path().exists());

        let mut installer = installer_for(PackageKind::NsisMachine);
        installer.restart = true;
        let mut mismatch = host(true, HelperRun::Exited(APPLY_MISMATCH));
        let again = installer.install_nsis_with(&mut mismatch, None);
        assert!(mismatch.runs[0].1);
        assert_eq!(again.program, installer.env.executable);
        assert!(!setup.exists() && !installer.pending_path().exists());

        let mut installer = installer_for(PackageKind::NsisUser);
        installer.restart = true;
        let _ = fs::remove_file(installer.result_path());
        let mut declined = host(true, HelperRun::Declined);
        let again = installer.install_nsis_with(&mut declined, None);
        assert_eq!(again.program, installer.env.executable);
        assert!(installer.pending_path().exists() && !installer.result_path().exists());
    }

    #[test]
    fn report_healthy_fails_closed_on_missing_cache_or_existing_target() {
        let dir = TestDir::new("health-bounds");
        let missing_cache = dir.0.join("missing");
        let env = UpdateEnvironment {
            cache_dir: missing_cache.to_string_lossy().into_owned(),
            ..UpdateEnvironment::default()
        };
        let installer = UpdateInstaller::new(env, "0.2.0");
        let missing_health = missing_cache.join("health-0.2.0");
        installer.report_healthy(&missing_health.to_string_lossy());
        assert!(!missing_health.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let cache = dir.0.join("cache");
            fs::create_dir_all(&cache).unwrap();
            let victim = dir.0.join("victim.txt");
            fs::write(&victim, b"keep").unwrap();
            let link = cache.join("health-symlink");
            symlink(&victim, &link).unwrap();

            let env = UpdateEnvironment {
                cache_dir: cache.to_string_lossy().into_owned(),
                ..UpdateEnvironment::default()
            };
            let installer = UpdateInstaller::new(env, "0.2.0");
            installer.report_healthy(&link.to_string_lossy());
            assert_eq!(fs::read(&victim).unwrap(), b"keep");
        }
    }
}
