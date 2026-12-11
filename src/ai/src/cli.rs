use crate::HttpFetcher;
use hikari_agent_catalog::{
    canonical_path, detect_shim_manager, normalize_separators, scan_agents,
};
use serde_json::{Map, Value, json};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wait_timeout::ChildExt;

pub const VERSION_TIMEOUT_MS: u64 = 10_000;
pub const LATEST_TIMEOUT_MS: u64 = 15_000;
pub const SHIM_RESOLVE_TIMEOUT_MS: u32 = 3_000;
pub const LATEST_MAX_AGE_SECS: i64 = 24 * 60 * 60;
pub const LATEST_MAX_ANSWER_BYTES: usize = 1 << 20;
pub const UPDATE_DEFAULT_TIMEOUT_MS: u64 = 30 * 60 * 1000;
const OUTPUT_TAIL_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentInstallMethod {
    Native,
    Npm,
    Bun,
    Pnpm,
    Yarn,
    Volta,
    Homebrew,
    WinGet,
    Chocolatey,
    Mise,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentLatestSource {
    Npm,
    HomebrewCask,
    HomebrewFormula,
    ClaudeChannel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInstall {
    pub method: AgentInstallMethod,
    pub program: String,
    pub arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub manual_command: String,
    pub latest: AgentLatestSource,
    pub package: String,
}

impl Default for AgentInstall {
    fn default() -> Self {
        Self {
            method: AgentInstallMethod::Unknown,
            program: String::new(),
            arguments: Vec::new(),
            environment: BTreeMap::new(),
            manual_command: String::new(),
            latest: AgentLatestSource::Npm,
            package: String::new(),
        }
    }
}

pub type FindToolFn = Box<dyn Fn(&str, &[String]) -> String + Send + Sync>;

pub struct AgentHost {
    pub home: String,
    pub volta_home: String,
    pub windows: bool,
    pub find_tool: Option<FindToolFn>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentCompat {
    pub minimum: String,
    pub broken: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentBadge {
    Current,
    UpdateAvailable,
    Unsupported,
    KnownBroken,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCli {
    pub agent: String,
    pub path: String,
    pub real_path: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentCatalogEntry {
    pub path: String,
    pub real_path: String,
    pub unresolved_shim: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLatestSources {
    pub npm: String,
    pub homebrew: String,
    pub claude: String,
}

impl Default for AgentLatestSources {
    fn default() -> Self {
        Self {
            npm: "https://registry.npmjs.org/".to_owned(),
            homebrew: "https://formulae.brew.sh/api/".to_owned(),
            claude: "https://downloads.claude.ai/claude-code-releases/".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentUpdateOutcome {
    Updated,
    Unchanged,
    Failed,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentUpdateResult {
    pub outcome: AgentUpdateOutcome,
    pub version: String,
    pub last_line: String,
}

fn npm_package(agent: &str) -> &'static str {
    if agent == "claude" {
        "@anthropic-ai/claude-code"
    } else {
        "@openai/codex"
    }
}

fn directory_of(path: &str) -> String {
    let norm = normalize_separators(path);
    match norm.rfind('/') {
        Some(0) => "/".to_owned(),
        Some(pos) => norm[..pos].to_owned(),
        None => String::new(),
    }
}

fn to_native_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    }
}

fn contains_ci(haystack: &str, needle: &str, ci: bool) -> bool {
    if ci {
        haystack
            .to_ascii_lowercase()
            .contains(&needle.to_ascii_lowercase())
    } else {
        haystack.contains(needle)
    }
}

fn ends_with_ci(haystack: &str, suffix: &str, ci: bool) -> bool {
    if ci {
        haystack.len() >= suffix.len()
            && haystack[haystack.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    } else {
        haystack.ends_with(suffix)
    }
}

fn manual_install(
    method: AgentInstallMethod,
    command: &str,
    latest: AgentLatestSource,
    package: &str,
) -> AgentInstall {
    AgentInstall {
        method,
        manual_command: command.to_owned(),
        latest,
        package: package.to_owned(),
        ..AgentInstall::default()
    }
}

fn package_manager(
    method: AgentInstallMethod,
    tool: String,
    arguments: Vec<String>,
    shown: &str,
    package: &str,
    host: &AgentHost,
) -> AgentInstall {
    let manual_cmd = format!("{shown} {}", arguments.join(" "));
    let mut install = manual_install(method, &manual_cmd, AgentLatestSource::Npm, package);
    let cmd_shim =
        host.windows && method != AgentInstallMethod::Bun && method != AgentInstallMethod::Volta;
    if !tool.is_empty() && !cmd_shim {
        install.program = tool;
        install.arguments = arguments;
    }
    install
}

fn is_winget_claude(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if !lower.ends_with("/claude.exe") {
        return false;
    }
    if lower.ends_with("/winget/links/claude.exe") {
        return true;
    }
    if let Some(pos) = lower.find("/winget/packages/anthropic.claudecode_") {
        let rest = &lower[pos + "/winget/packages/anthropic.claudecode_".len()..];
        if let Some(slash) = rest.find('/') {
            return &rest[slash..] == "/claude.exe";
        }
    }
    false
}

fn is_choco_claude(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.ends_with("/chocolatey/bin/claude.exe")
        || lower.ends_with("/chocolatey/lib/claude-code/tools/claude.exe")
}

fn is_mise_path(s: &str, ci: bool) -> bool {
    contains_ci(s, "/mise/installs/", ci)
        || contains_ci(s, "/mise/shims/", ci)
        || contains_ci(s, "/mise/command-wrappers/", ci)
}

fn is_native_claude_bin(p: &str, ci: bool) -> bool {
    ends_with_ci(p, "/.local/bin/claude", ci) || ends_with_ci(p, "/.local/bin/claude.exe", ci)
}

fn is_native_claude_dir(s: &str, ci: bool) -> bool {
    contains_ci(s, "/.local/share/claude/", ci) || contains_ci(s, "/.claude/local/", ci)
}

fn is_bun_path(s: &str, ci: bool) -> bool {
    contains_ci(s, "/.bun/bin/", ci) || contains_ci(s, "/.bun/install/global/node_modules/", ci)
}

fn is_pnpm_path(s: &str, ci: bool) -> bool {
    contains_ci(s, "/.local/share/pnpm/", ci)
        || contains_ci(s, "/Library/pnpm/", ci)
        || contains_ci(s, "/AppData/Local/pnpm/", ci)
        || contains_ci(s, "/pnpm/global/", ci)
}

fn is_yarn_global_path(s: &str, ci: bool) -> bool {
    contains_ci(s, "/yarn/global/node_modules/", ci)
        || contains_ci(s, "/yarn/data/global/node_modules/", ci)
}

fn base_name_without_ext(path: &str) -> &str {
    let file = path.rsplit(['/', '\\']).next().unwrap_or("");
    match file.rfind('.') {
        Some(dot) => &file[..dot],
        None => file,
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn parse_homebrew_keg(r: &str) -> Option<(&str, bool, &str)> {
    for (marker, cask) in [("/Cellar/", false), ("/Caskroom/", true)] {
        if let Some(pos) = r.find(marker) {
            let prefix = &r[..pos];
            let after = &r[pos + marker.len()..];
            let mut segments = after.split('/');
            let name = segments.next()?;
            let version = segments.next()?;
            if !name.is_empty() && !version.is_empty() && segments.next().is_some() {
                return Some((prefix, cask, name));
            }
        }
    }
    None
}

pub fn detect_agent_install(
    agent: &str,
    path: &str,
    real_path: &str,
    host: &AgentHost,
) -> AgentInstall {
    let slashed = |s: &str| {
        if host.windows {
            normalize_separators(s)
        } else {
            s.to_owned()
        }
    };
    let p = slashed(path);
    let r = slashed(if real_path.is_empty() {
        path
    } else {
        real_path
    });
    let package = npm_package(agent);
    let latest = format!("{package}@latest");
    let claude = agent == "claude";
    let find = |tool: &str, dirs: &[String]| -> String {
        host.find_tool
            .as_ref()
            .map(|f| f(tool, dirs))
            .unwrap_or_default()
    };

    if claude && host.windows {
        if is_winget_claude(&p) || is_winget_claude(&r) {
            return manual_install(
                AgentInstallMethod::WinGet,
                "winget upgrade Anthropic.ClaudeCode",
                AgentLatestSource::Npm,
                package,
            );
        }
        if is_choco_claude(&p) || is_choco_claude(&r) {
            return manual_install(
                AgentInstallMethod::Chocolatey,
                "choco upgrade claude-code",
                AgentLatestSource::Npm,
                package,
            );
        }
    }
    if is_mise_path(&p, host.windows) || is_mise_path(&r, host.windows) {
        return manual_install(
            AgentInstallMethod::Mise,
            "",
            AgentLatestSource::Npm,
            package,
        );
    }

    let from_node_modules = r.contains("/node_modules/");
    if claude
        && !from_node_modules
        && (is_native_claude_bin(&p, host.windows)
            || is_native_claude_dir(&p, host.windows)
            || is_native_claude_dir(&r, host.windows))
    {
        return AgentInstall {
            method: AgentInstallMethod::Native,
            program: path.to_owned(),
            arguments: vec!["update".to_owned()],
            manual_command: "claude update".to_owned(),
            latest: AgentLatestSource::ClaudeChannel,
            ..AgentInstall::default()
        };
    }
    if !claude
        && !from_node_modules
        && let Some(at) = r.find("/packages/standalone/")
        && at > 0
    {
        let mut env = BTreeMap::new();
        env.insert("CODEX_HOME".to_owned(), to_native_separators(&r[..at]));
        return AgentInstall {
            method: AgentInstallMethod::Native,
            program: path.to_owned(),
            arguments: vec!["update".to_owned()],
            environment: env,
            manual_command: "codex update".to_owned(),
            latest: AgentLatestSource::Npm,
            package: package.to_owned(),
        };
    }

    if is_bun_path(&p, host.windows) || is_bun_path(&r, host.windows) {
        return package_manager(
            AgentInstallMethod::Bun,
            find("bun", &[directory_of(&p)]),
            vec!["i".to_owned(), "-g".to_owned(), latest],
            "bun",
            package,
            host,
        );
    }
    if is_pnpm_path(&p, host.windows) || is_pnpm_path(&r, host.windows) {
        return package_manager(
            AgentInstallMethod::Pnpm,
            find("pnpm", &[directory_of(&p)]),
            vec!["add".to_owned(), "-g".to_owned(), latest],
            "pnpm",
            package,
            host,
        );
    }
    if is_yarn_global_path(&r, host.windows) {
        return package_manager(
            AgentInstallMethod::Yarn,
            find("yarn", &[]),
            vec!["global".to_owned(), "add".to_owned(), latest],
            "yarn",
            package,
            host,
        );
    }
    if base_name_without_ext(&r) == "volta-shim"
        && !host.volta_home.is_empty()
        && Path::new(&format!(
            "{}/tools/image/packages/{package}",
            host.volta_home
        ))
        .exists()
    {
        return package_manager(
            AgentInstallMethod::Volta,
            find("volta", &[format!("{}/bin", host.volta_home)]),
            vec!["install".to_owned(), latest],
            "volta",
            package,
            host,
        );
    }

    let modules = format!("/lib/node_modules/{package}/");
    if let Some(at) = r.find(&modules) {
        let prefix = &r[..at];
        return package_manager(
            AgentInstallMethod::Npm,
            find("npm", &[format!("{prefix}/bin")]),
            vec![
                "install".to_owned(),
                "-g".to_owned(),
                "--prefix".to_owned(),
                to_native_separators(prefix),
                latest,
            ],
            "npm",
            package,
            host,
        );
    }
    if host.windows
        && Path::new(&format!(
            "{}/node_modules/{package}/package.json",
            directory_of(&p)
        ))
        .exists()
    {
        return package_manager(
            AgentInstallMethod::Npm,
            String::new(),
            vec!["install".to_owned(), "-g".to_owned(), latest],
            "npm",
            package,
            host,
        );
    }

    if let Some((prefix, cask, name)) = parse_homebrew_keg(&r) {
        let brew = format!("{prefix}/bin/brew");
        if is_executable_file(Path::new(&brew)) {
            let mut arguments = vec!["upgrade".to_owned()];
            if cask {
                arguments.push("--cask".to_owned());
            }
            arguments.push(name.to_owned());
            let manual_command = format!("brew {}", arguments.join(" "));
            return AgentInstall {
                method: AgentInstallMethod::Homebrew,
                program: brew,
                arguments,
                environment: BTreeMap::new(),
                manual_command,
                latest: if cask {
                    AgentLatestSource::HomebrewCask
                } else {
                    AgentLatestSource::HomebrewFormula
                },
                package: name.to_owned(),
            };
        }
    }

    manual_install(
        AgentInstallMethod::Unknown,
        "",
        AgentLatestSource::Npm,
        package,
    )
}

pub fn version_in(output: &str) -> String {
    let bytes = output.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let word_start = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if word_start && bytes[i].is_ascii_digit() {
            let start = i;
            let mut p = i;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            if p < bytes.len() && bytes[p] == b'.' {
                p += 1;
                let minor_start = p;
                while p < bytes.len() && bytes[p].is_ascii_digit() {
                    p += 1;
                }
                if p > minor_start && p < bytes.len() && bytes[p] == b'.' {
                    p += 1;
                    let patch_start = p;
                    while p < bytes.len() && bytes[p].is_ascii_digit() {
                        p += 1;
                    }
                    if p > patch_start {
                        if p < bytes.len() && bytes[p] == b'-' {
                            let pre_start = p + 1;
                            let mut q = pre_start;
                            while q < bytes.len()
                                && (bytes[q].is_ascii_alphanumeric() || bytes[q] == b'.')
                            {
                                q += 1;
                            }
                            if q > pre_start {
                                p = q;
                            }
                        }
                        return output[start..p].to_owned();
                    }
                }
            }
        }
        i += 1;
    }
    String::new()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<String>,
}

fn parse_semver(mut text: &str) -> Option<SemVer> {
    if let Some(rest) = text.strip_prefix('v').or_else(|| text.strip_prefix('V')) {
        text = rest;
    }
    if let Some((before, _)) = text.split_once('+') {
        text = before;
    }
    let (core, prerelease) = match text.split_once('-') {
        Some((c, pre)) if !pre.is_empty() => (
            c,
            pre.split('.').map(str::to_owned).collect::<Vec<String>>(),
        ),
        Some(_) => return None,
        None => (text, Vec::new()),
    };
    let mut nums = core.split('.');
    let major: u64 = nums.next()?.parse().ok()?;
    let minor: u64 = nums.next()?.parse().ok()?;
    let patch: u64 = nums.next()?.parse().ok()?;
    if nums.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn compare_ident(a: &str, b: &str) -> Ordering {
    let a_num = !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit());
    let b_num = !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit());
    match (a_num, b_num) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
        (false, false) => a.cmp(b),
    }
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    match (parse_semver(a), parse_semver(b)) {
        (Some(va), Some(vb)) => {
            let core = (va.major, va.minor, va.patch).cmp(&(vb.major, vb.minor, vb.patch));
            if core != Ordering::Equal {
                return core;
            }
            match (va.prerelease.is_empty(), vb.prerelease.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (ia, ib) in va.prerelease.iter().zip(&vb.prerelease) {
                        let cmp = compare_ident(ia, ib);
                        if cmp != Ordering::Equal {
                            return cmp;
                        }
                    }
                    va.prerelease.len().cmp(&vb.prerelease.len())
                }
            }
        }
        _ => a.cmp(b),
    }
}

pub fn agent_badge(installed: &str, latest: &str, compat: &AgentCompat) -> AgentBadge {
    if installed.is_empty() {
        return AgentBadge::Unknown;
    }
    if compat.broken.iter().any(|v| v == installed) {
        return AgentBadge::KnownBroken;
    }
    if !compat.minimum.is_empty() && compare_versions(installed, &compat.minimum) == Ordering::Less
    {
        return AgentBadge::Unsupported;
    }
    if latest.is_empty() {
        return AgentBadge::Unknown;
    }
    if compare_versions(installed, latest) == Ordering::Less {
        AgentBadge::UpdateAvailable
    } else {
        AgentBadge::Current
    }
}

pub fn claude_update_channel(home: &Path) -> String {
    let Ok(bytes) = fs::read(home.join(".claude").join("settings.json")) else {
        return "latest".to_owned();
    };
    let slice = if bytes.len() > LATEST_MAX_ANSWER_BYTES {
        &bytes[..LATEST_MAX_ANSWER_BYTES]
    } else {
        &bytes
    };
    if let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(slice)
        && let Some("stable") = obj.get("autoUpdatesChannel").and_then(Value::as_str)
    {
        return "stable".to_owned();
    }
    "latest".to_owned()
}

pub fn find_agent_cli(agent: &str, dirs: &[&str]) -> (String, String) {
    let results = scan_agents(dirs, &[agent], SHIM_RESOLVE_TIMEOUT_MS);
    let Some(entry) = results.into_iter().next() else {
        return (String::new(), String::new());
    };
    if !entry.path.is_empty() {
        return (entry.path, String::new());
    }
    (String::new(), entry.unresolved_shim)
}

pub fn agent_shim_manager(path: &str) -> &'static str {
    detect_shim_manager(path)
}

pub fn canonical_agent_path(path: &str) -> String {
    canonical_path(path)
}

fn spawn_with_retry(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    for attempt in 0..10 {
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(err)
                if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt + 1 < 10 =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    }
    cmd.spawn()
}

pub fn agent_version(path: &str, timeout_ms: u64) -> String {
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = spawn_with_retry(&mut cmd) else {
        return String::new();
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return String::new();
    };
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take(64 * 1024).read_to_end(&mut buf);
        buf
    });
    let exited = child.wait_timeout(Duration::from_millis(timeout_ms));
    let ok = match exited {
        Ok(Some(status)) => status.success(),
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            false
        }
    };
    if !ok {
        return String::new();
    }
    let bytes = reader.join().unwrap_or_default();
    version_in(&String::from_utf8_lossy(&bytes))
}

pub fn probe_agent_cli(agent: &str, dirs: &[&str]) -> (Option<AgentCli>, String) {
    let results = scan_agents(dirs, &[agent], SHIM_RESOLVE_TIMEOUT_MS);
    let Some(entry) = results.into_iter().next() else {
        return (None, String::new());
    };
    if entry.path.is_empty() {
        return (None, entry.unresolved_shim);
    }
    let real = if entry.real_path.is_empty() {
        canonical_path(&entry.path)
    } else {
        entry.real_path
    };
    let version = agent_version(&entry.path, VERSION_TIMEOUT_MS);
    (
        Some(AgentCli {
            agent: agent.to_owned(),
            path: entry.path,
            real_path: real,
            version,
        }),
        String::new(),
    )
}

pub struct AgentCatalog {
    entries: Arc<Mutex<HashMap<String, AgentCatalogEntry>>>,
    generation: Arc<AtomicU64>,
    refreshing: Arc<AtomicBool>,
}

impl Default for AgentCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentCatalog {
    pub fn new() -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            generation: Arc::new(AtomicU64::new(0)),
            refreshing: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn entry(&self, command: &str) -> Option<AgentCatalogEntry> {
        self.entries
            .lock()
            .ok()
            .and_then(|map| map.get(command).cloned())
    }

    pub fn path(&self, command: &str) -> String {
        self.entry(command).map(|e| e.path).unwrap_or_default()
    }

    pub fn real_path(&self, command: &str) -> String {
        self.entry(command).map(|e| e.real_path).unwrap_or_default()
    }

    pub fn refreshing(&self) -> bool {
        self.refreshing.load(AtomicOrdering::Acquire)
    }

    /// Scans `commands` on `dirs` (or PATH when empty) on a worker thread and invokes `on_change` only if entries changed.
    pub fn refresh<F>(
        &self,
        commands: Vec<String>,
        dirs: Vec<String>,
        on_change: F,
    ) -> thread::JoinHandle<()>
    where
        F: FnOnce() + Send + 'static,
    {
        let generation = self.generation.fetch_add(1, AtomicOrdering::AcqRel) + 1;
        self.refreshing.store(true, AtomicOrdering::Release);
        let entries = Arc::clone(&self.entries);
        let gen_ref = Arc::clone(&self.generation);
        let refreshing = Arc::clone(&self.refreshing);
        thread::spawn(move || {
            let dir_refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
            let cmd_refs: Vec<&str> = commands.iter().map(String::as_str).collect();
            let found = scan_agents(&dir_refs, &cmd_refs, SHIM_RESOLVE_TIMEOUT_MS);
            if gen_ref.load(AtomicOrdering::Acquire) != generation {
                return;
            }
            let mut next = HashMap::with_capacity(found.len());
            for item in found {
                next.insert(
                    item.name,
                    AgentCatalogEntry {
                        path: item.path,
                        real_path: item.real_path,
                        unresolved_shim: item.unresolved_shim,
                    },
                );
            }
            let changed = if let Ok(mut guard) = entries.lock() {
                if *guard == next {
                    false
                } else {
                    *guard = next;
                    true
                }
            } else {
                false
            };
            refreshing.store(false, AtomicOrdering::Release);
            if changed {
                on_change();
            }
        })
    }
}

pub struct AgentLatestVersions<F: HttpFetcher> {
    cache_file: PathBuf,
    sources: AgentLatestSources,
    fetcher: F,
}

fn read_cache_map(path: &Path) -> Map<String, Value> {
    let Ok(bytes) = fs::read(path) else {
        return Map::new();
    };
    let slice = if bytes.len() > LATEST_MAX_ANSWER_BYTES {
        &bytes[..LATEST_MAX_ANSWER_BYTES]
    } else {
        &bytes
    };
    match serde_json::from_slice::<Value>(slice) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn write_cache_map(path: &Path, map: &Map<String, Value>) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(&Value::Object(map.clone())) {
        let tmp = path.with_file_name(format!(".agent-versions.tmp.{}", std::process::id()));
        if fs::write(&tmp, &bytes).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

fn latest_in(source: AgentLatestSource, body: &[u8]) -> String {
    if source == AgentLatestSource::ClaudeChannel {
        return version_in(String::from_utf8_lossy(body).trim());
    }
    let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(body) else {
        return String::new();
    };
    let text = if source == AgentLatestSource::HomebrewFormula {
        obj.get("versions")
            .and_then(|v| v.get("stable"))
            .and_then(Value::as_str)
            .unwrap_or("")
    } else {
        obj.get("version").and_then(Value::as_str).unwrap_or("")
    };
    version_in(text)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl<F: HttpFetcher> AgentLatestVersions<F> {
    pub fn new(cache_file: PathBuf, sources: AgentLatestSources, fetcher: F) -> Self {
        Self {
            cache_file,
            sources,
            fetcher,
        }
    }

    pub fn fetcher(&self) -> &F {
        &self.fetcher
    }

    pub fn url(&self, install: &AgentInstall, channel: &str) -> String {
        match install.latest {
            AgentLatestSource::Npm => format!("{}{}/latest", self.sources.npm, install.package),
            AgentLatestSource::HomebrewCask => {
                format!("{}cask/{}.json", self.sources.homebrew, install.package)
            }
            AgentLatestSource::HomebrewFormula => {
                format!("{}formula/{}.json", self.sources.homebrew, install.package)
            }
            AgentLatestSource::ClaudeChannel => {
                let ch = if channel == "stable" {
                    "stable"
                } else {
                    "latest"
                };
                format!("{}{ch}", self.sources.claude)
            }
        }
    }

    pub fn latest(&self, install: &AgentInstall, channel: &str) -> String {
        let key = self.url(install, channel);
        let cache = read_cache_map(&self.cache_file);
        let now = now_secs();
        let stale = if let Some(Value::Object(entry)) = cache.get(&key) {
            let checked = entry.get("checked").and_then(Value::as_i64).unwrap_or(0);
            let ver = entry
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if checked <= now && now - checked < LATEST_MAX_AGE_SECS {
                return ver;
            }
            ver
        } else {
            String::new()
        };

        let mut version = match self
            .fetcher
            .get(&key, LATEST_MAX_ANSWER_BYTES, LATEST_TIMEOUT_MS)
        {
            Ok(body) => latest_in(install.latest, &body),
            Err(_) => String::new(),
        };
        if version.is_empty() {
            version = stale;
        }
        let mut next = read_cache_map(&self.cache_file);
        next.insert(
            key,
            json!({
                "version": version,
                "checked": now_secs(),
            }),
        );
        write_cache_map(&self.cache_file, &next);
        version
    }
}

pub struct AgentUpdateHandle {
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<AgentUpdateResult>>,
}

impl AgentUpdateHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, AtomicOrdering::Release);
    }

    pub fn running(&self) -> bool {
        self.running.load(AtomicOrdering::Acquire)
    }

    pub fn wait(mut self) -> AgentUpdateResult {
        self.join
            .take()
            .and_then(|j| j.join().ok())
            .unwrap_or(AgentUpdateResult {
                outcome: AgentUpdateOutcome::Failed,
                version: String::new(),
                last_line: String::new(),
            })
    }
}

fn last_non_empty_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_owned()
}

fn tail_append(buf: &mut Vec<u8>, chunk: &[u8]) {
    buf.extend_from_slice(chunk);
    if buf.len() > OUTPUT_TAIL_BYTES {
        let drop_n = buf.len() - OUTPUT_TAIL_BYTES;
        buf.drain(..drop_n);
    }
}

pub fn start_agent_update(
    install: AgentInstall,
    cli_path: String,
    before: String,
    timeout_ms: u64,
) -> AgentUpdateHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(true));
    let cancel_worker = Arc::clone(&cancel);
    let running_worker = Arc::clone(&running);

    let join = thread::spawn(move || {
        let finish = |outcome: AgentUpdateOutcome, version: String, output: &[u8]| {
            running_worker.store(false, AtomicOrdering::Release);
            AgentUpdateResult {
                outcome,
                version,
                last_line: last_non_empty_line(output),
            }
        };
        if install.program.is_empty() {
            return finish(AgentUpdateOutcome::Failed, String::new(), &[]);
        }
        let mut cmd = Command::new(&install.program);
        cmd.args(&install.arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &install.environment {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(mut child) = spawn_with_retry(&mut cmd) else {
            return finish(AgentUpdateOutcome::Failed, String::new(), &[]);
        };
        let output = Arc::new(Mutex::new(Vec::<u8>::new()));
        let spawn_reader = |pipe: Option<Box<dyn Read + Send>>| {
            let out_buf = Arc::clone(&output);
            pipe.map(|mut r| {
                thread::spawn(move || {
                    let mut chunk = [0u8; 1024];
                    while let Ok(n) = r.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        if let Ok(mut guard) = out_buf.lock() {
                            tail_append(&mut guard, &chunk[..n]);
                        }
                    }
                })
            })
        };
        let r_out = spawn_reader(
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        );
        let r_err = spawn_reader(
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        );

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut timed_out = false;
        let mut cancelled = false;
        let exit_status = loop {
            if cancel_worker.load(AtomicOrdering::Acquire) {
                cancelled = true;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        timed_out = true;
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };

        if !cancelled && !timed_out {
            if let Some(h) = r_out {
                let _ = h.join();
            }
            if let Some(h) = r_err {
                let _ = h.join();
            }
        }
        let collected = output.lock().map(|g| g.clone()).unwrap_or_default();

        if cancelled {
            return finish(AgentUpdateOutcome::Cancelled, String::new(), &collected);
        }
        if timed_out {
            return finish(AgentUpdateOutcome::TimedOut, String::new(), &collected);
        }
        let Some(status) = exit_status else {
            return finish(AgentUpdateOutcome::Failed, String::new(), &collected);
        };
        if !status.success() {
            return finish(AgentUpdateOutcome::Failed, String::new(), &collected);
        }
        let version = agent_version(&cli_path, VERSION_TIMEOUT_MS);
        if version.is_empty() {
            return finish(AgentUpdateOutcome::Failed, String::new(), &collected);
        }
        let outcome = if version == before {
            AgentUpdateOutcome::Unchanged
        } else {
            AgentUpdateOutcome::Updated
        };
        finish(outcome, version, &collected)
    });

    AgentUpdateHandle {
        cancel,
        running,
        join: Some(join),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("hikari-ai-cli-{tag}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file_path(&self, rel: &str) -> String {
            normalize_separators(&self.0.join(rel).to_string_lossy())
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_file(path: &str, data: &[u8]) {
        let p = Path::new(path);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, data).unwrap();
    }

    fn host(dir: &TempDir, windows: bool) -> AgentHost {
        AgentHost {
            home: "/home/u".to_owned(),
            volta_home: dir.file_path("volta"),
            windows,
            find_tool: Some(Box::new(|name, _| format!("/tools/{name}"))),
        }
    }

    fn make_fake_cli(dir: &TempDir, agent: &str, version: &str, action: &str) -> String {
        let bin = dir.0.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let state_file = dir.0.join(format!("state-{agent}.txt"));
        fs::write(&state_file, format!("{version}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = bin.join(agent);
            let body = match action {
                "same" => format!(
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then cat \"{}\"; exit 0; fi\necho \"Up to date\"\nexit 0\n",
                    state_file.display()
                ),
                "fail" => format!(
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then cat \"{}\"; exit 0; fi\necho \"starting\"\necho \"error: the download failed\" >&2\nexit 1\n",
                    state_file.display()
                ),
                "hang" => format!(
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then cat \"{}\"; exit 0; fi\nexec sleep 30\n",
                    state_file.display()
                ),
                other => {
                    let bumped = other.strip_prefix("bump ").unwrap_or(version);
                    format!(
                        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then cat \"{}\"; exit 0; fi\necho \"{bumped}\" > \"{}\"\necho \"Updated to {bumped}\"\nexit 0\n",
                        state_file.display(),
                        state_file.display()
                    )
                }
            };
            fs::write(&script, body).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            normalize_separators(&script.to_string_lossy())
        }
        #[cfg(windows)]
        {
            let script = bin.join(format!("{agent}.cmd"));
            let state_win = state_file.to_string_lossy().replace('/', "\\");
            let body = match action {
                "same" => format!(
                    "@echo off\r\nif \"%1\"==\"--version\" (type \"{state_win}\" & exit /b 0)\r\necho Up to date\r\nexit /b 0\r\n"
                ),
                "fail" => format!(
                    "@echo off\r\nif \"%1\"==\"--version\" (type \"{state_win}\" & exit /b 0)\r\necho starting\r\necho error: the download failed 1>&2\r\nexit /b 1\r\n"
                ),
                "hang" => format!(
                    "@echo off\r\nif \"%1\"==\"--version\" (type \"{state_win}\" & exit /b 0)\r\nping -n 30 127.0.0.1 >NUL\r\n"
                ),
                other => {
                    let bumped = other.strip_prefix("bump ").unwrap_or(version);
                    format!(
                        "@echo off\r\nif \"%1\"==\"--version\" (type \"{state_win}\" & exit /b 0)\r\n> \"{state_win}\" echo {bumped}\r\necho Updated to {bumped}\r\nexit /b 0\r\n"
                    )
                }
            };
            fs::write(&script, body).unwrap();
            normalize_separators(&script.to_string_lossy())
        }
    }

    struct FakeFetcher {
        files: Mutex<HashMap<String, String>>,
        requested: Mutex<Vec<String>>,
    }

    impl FakeFetcher {
        fn new() -> Self {
            Self {
                files: Mutex::new(HashMap::new()),
                requested: Mutex::new(Vec::new()),
            }
        }

        fn set(&self, url: &str, body: &str) {
            self.files
                .lock()
                .unwrap()
                .insert(url.to_owned(), body.to_owned());
        }

        fn request_count(&self) -> usize {
            self.requested.lock().unwrap().len()
        }
    }

    impl HttpFetcher for FakeFetcher {
        fn get(&self, url: &str, max_bytes: usize, _timeout_ms: u64) -> Result<Vec<u8>, String> {
            self.requested.lock().unwrap().push(url.to_owned());
            let body = self
                .files
                .lock()
                .unwrap()
                .get(url)
                .cloned()
                .ok_or_else(|| "not found".to_owned())?;
            let bytes = body.into_bytes();
            if bytes.len() > max_bytes {
                return Err("too large".to_owned());
            }
            Ok(bytes)
        }
    }

    // parity: AgentCliTest.ClaudesInstallerIsUpdatedWithClaudeUpdate
    #[test]
    fn agent_cli_claudes_installer_is_updated_with_claude_update() {
        let dir = TempDir::new("claude-native");
        let install = detect_agent_install(
            "claude",
            "/home/u/.local/bin/claude",
            "/home/u/.local/share/claude/versions/2.1.4",
            &host(&dir, false),
        );
        assert_eq!(install.method, AgentInstallMethod::Native);
        assert_eq!(install.program, "/home/u/.local/bin/claude");
        assert_eq!(install.arguments, vec!["update"]);
        assert_eq!(install.manual_command, "claude update");
        assert_eq!(install.latest, AgentLatestSource::ClaudeChannel);
    }

    // parity: AgentCliTest.CodexsInstallerIsUpdatedWithTheHomeThatOwnsIt
    #[test]
    fn agent_cli_codexs_installer_is_updated_with_owning_home() {
        let dir = TempDir::new("codex-native");
        let install = detect_agent_install(
            "codex",
            "/home/u/.local/bin/codex",
            "/home/u/.codex/packages/standalone/releases/0.58.0/codex",
            &host(&dir, false),
        );
        assert_eq!(install.method, AgentInstallMethod::Native);
        assert_eq!(install.arguments, vec!["update"]);
        assert_eq!(
            install.environment.get("CODEX_HOME").map(String::as_str),
            Some(to_native_separators("/home/u/.codex").as_str())
        );
        assert_eq!(install.latest, AgentLatestSource::Npm);
        assert_eq!(install.package, "@openai/codex");
    }

    // parity: AgentCliTest.AnNpmGlobalInstallUpdatesUnderItsOwnPrefix
    #[test]
    fn agent_cli_npm_global_install_updates_under_own_prefix() {
        let dir = TempDir::new("npm");
        let real = "/home/u/.npm-global/lib/node_modules/@anthropic-ai/claude-code/cli.js";
        for path in [
            "/home/u/.npm-global/bin/claude",
            "/home/u/.local/bin/claude",
        ] {
            let install = detect_agent_install("claude", path, real, &host(&dir, false));
            assert_eq!(install.method, AgentInstallMethod::Npm);
            assert_eq!(install.program, "/tools/npm");
            let expected_args = vec![
                "install".to_owned(),
                "-g".to_owned(),
                "--prefix".to_owned(),
                to_native_separators("/home/u/.npm-global"),
                "@anthropic-ai/claude-code@latest".to_owned(),
            ];
            assert_eq!(install.arguments, expected_args);
            assert_eq!(
                install.manual_command,
                format!("npm {}", expected_args.join(" "))
            );
            assert_eq!(install.package, "@anthropic-ai/claude-code");
        }
    }

    // parity: AgentCliTest.BunPnpmAndYarnGlobalsUseTheirOwnCommands
    #[test]
    fn agent_cli_bun_pnpm_and_yarn_globals_use_own_commands() {
        let dir = TempDir::new("pkg-mgrs");
        let cases = [
            (
                "/home/u/.bun/bin/codex",
                "",
                AgentInstallMethod::Bun,
                vec!["/tools/bun", "i", "-g", "@openai/codex@latest"],
            ),
            (
                "/home/u/.local/share/pnpm/codex",
                "",
                AgentInstallMethod::Pnpm,
                vec!["/tools/pnpm", "add", "-g", "@openai/codex@latest"],
            ),
            (
                "/home/u/.yarn/bin/codex",
                "/home/u/.config/yarn/global/node_modules/@openai/codex/bin/codex.js",
                AgentInstallMethod::Yarn,
                vec!["/tools/yarn", "global", "add", "@openai/codex@latest"],
            ),
        ];
        for (path, real, method, expected) in cases {
            let install = detect_agent_install("codex", path, real, &host(&dir, false));
            assert_eq!(install.method, method, "{path}");
            let mut full = vec![install.program];
            full.extend(install.arguments);
            assert_eq!(full, expected, "{path}");
        }
    }

    // parity: AgentCliTest.VoltaNeedsItsShimAndThePackageItInstalled
    #[test]
    fn agent_cli_volta_needs_shim_and_installed_package() {
        let dir = TempDir::new("volta");
        let shim = dir.file_path("volta/bin/volta-shim");
        assert_eq!(
            detect_agent_install(
                "codex",
                "/home/u/.volta/bin/codex",
                &shim,
                &host(&dir, false)
            )
            .method,
            AgentInstallMethod::Unknown
        );
        fs::create_dir_all(dir.0.join("volta/tools/image/packages/@openai/codex")).unwrap();
        let install = detect_agent_install(
            "codex",
            "/home/u/.volta/bin/codex",
            &shim,
            &host(&dir, false),
        );
        assert_eq!(install.method, AgentInstallMethod::Volta);
        assert_eq!(install.program, "/tools/volta");
        assert_eq!(install.arguments, vec!["install", "@openai/codex@latest"]);
    }

    #[cfg(unix)]
    // parity: AgentCliTest.HomebrewNeedsBrewInTheKegsPrefix
    #[test]
    fn agent_cli_homebrew_needs_brew_in_kegs_prefix() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("brew");
        let prefix = dir.file_path("brew");
        let cask = format!("{prefix}/Caskroom/claude-code/2.1.4/claude");
        assert_eq!(
            detect_agent_install(
                "claude",
                &format!("{prefix}/bin/claude"),
                &cask,
                &host(&dir, false)
            )
            .method,
            AgentInstallMethod::Unknown
        );
        let brew = format!("{prefix}/bin/brew");
        write_file(&brew, b"#!/bin/sh\n");
        fs::set_permissions(&brew, fs::Permissions::from_mode(0o755)).unwrap();

        let from_cask = detect_agent_install(
            "claude",
            &format!("{prefix}/bin/claude"),
            &cask,
            &host(&dir, false),
        );
        assert_eq!(from_cask.method, AgentInstallMethod::Homebrew);
        assert_eq!(from_cask.program, brew);
        assert_eq!(
            from_cask.arguments,
            vec!["upgrade", "--cask", "claude-code"]
        );
        assert_eq!(from_cask.latest, AgentLatestSource::HomebrewCask);
        assert_eq!(from_cask.package, "claude-code");

        let from_formula = detect_agent_install(
            "codex",
            &format!("{prefix}/bin/codex"),
            &format!("{prefix}/Cellar/codex/0.58.0/bin/codex"),
            &host(&dir, false),
        );
        assert_eq!(from_formula.arguments, vec!["upgrade", "codex"]);
        assert_eq!(from_formula.latest, AgentLatestSource::HomebrewFormula);
    }

    // parity: AgentCliTest.WinGetChocolateyMiseAndUnknownInstallsAreNeverRun
    #[test]
    fn agent_cli_winget_choco_mise_and_unknown_never_run() {
        let dir = TempDir::new("manual");
        let cases = [
            (
                "claude",
                r"C:\Users\u\AppData\Local\Microsoft\WinGet\Links\claude.exe",
                true,
                AgentInstallMethod::WinGet,
                "winget upgrade Anthropic.ClaudeCode",
            ),
            (
                "claude",
                r"C:\ProgramData\chocolatey\bin\claude.exe",
                true,
                AgentInstallMethod::Chocolatey,
                "choco upgrade claude-code",
            ),
            (
                "claude",
                "/home/u/.local/share/mise/installs/node/22/bin/claude",
                false,
                AgentInstallMethod::Mise,
                "",
            ),
            (
                "codex",
                "/usr/bin/codex",
                false,
                AgentInstallMethod::Unknown,
                "",
            ),
        ];
        for (agent, path, windows, method, manual) in cases {
            let install = detect_agent_install(agent, path, "", &host(&dir, windows));
            assert_eq!(install.method, method, "{path}");
            assert!(install.program.is_empty(), "{path}");
            assert_eq!(install.manual_command, manual, "{path}");
        }
    }

    // parity: AgentCliTest.WindowsCmdShimsAreLeftToTheUser
    #[test]
    fn agent_cli_windows_cmd_shims_are_left_to_user() {
        let dir = TempDir::new("win-cmd");
        let npm = dir.file_path("npm");
        write_file(
            &format!("{npm}/node_modules/@anthropic-ai/claude-code/package.json"),
            b"{}",
        );
        let shim = detect_agent_install(
            "claude",
            &format!("{npm}/claude.cmd"),
            "",
            &host(&dir, true),
        );
        assert_eq!(shim.method, AgentInstallMethod::Npm);
        assert!(shim.program.is_empty());
        assert_eq!(
            shim.manual_command,
            "npm install -g @anthropic-ai/claude-code@latest"
        );

        let pnpm = detect_agent_install(
            "codex",
            "C:/Users/u/AppData/Local/pnpm/codex.cmd",
            "",
            &host(&dir, true),
        );
        assert_eq!(pnpm.method, AgentInstallMethod::Pnpm);
        assert!(pnpm.program.is_empty());
        assert_eq!(pnpm.manual_command, "pnpm add -g @openai/codex@latest");
    }

    // parity: AgentCliTest.VersionsAreReadFromEitherCliOutput
    #[test]
    fn agent_cli_versions_are_read_from_either_cli_output() {
        assert_eq!(version_in("2.1.4 (Claude Code)\n"), "2.1.4");
        assert_eq!(version_in("codex-cli 0.58.0"), "0.58.0");
        assert_eq!(version_in("codex-cli 0.59.0-alpha.2"), "0.59.0-alpha.2");
        assert_eq!(version_in("command not found"), "");
    }

    // parity: AgentCliTest.BadgesComeFromTheLatestVersionAndTheManifest
    #[test]
    fn agent_cli_badges_come_from_latest_version_and_manifest() {
        let compat = AgentCompat {
            minimum: "2.0.0".to_owned(),
            broken: vec!["2.0.9".to_owned()],
        };
        assert_eq!(
            agent_badge("2.1.4", "2.2.0", &compat),
            AgentBadge::UpdateAvailable
        );
        assert_eq!(agent_badge("2.2.0", "2.2.0", &compat), AgentBadge::Current);
        assert_eq!(
            agent_badge("2.0.9", "2.2.0", &compat),
            AgentBadge::KnownBroken
        );
        assert_eq!(agent_badge("1.9.0", "", &compat), AgentBadge::Unsupported);
        assert_eq!(agent_badge("2.1.4", "", &compat), AgentBadge::Unknown);
        assert_eq!(agent_badge("", "2.2.0", &compat), AgentBadge::Unknown);
    }

    // parity: AgentCliTest.ClaudesChannelComesFromItsSettings
    #[test]
    fn agent_cli_claudes_channel_comes_from_settings() {
        let dir = TempDir::new("channel");
        let home = dir.0.join("home");
        assert_eq!(claude_update_channel(&home), "latest");
        write_file(
            &dir.file_path("home/.claude/settings.json"),
            br#"{"autoUpdatesChannel": "stable"}"#,
        );
        assert_eq!(claude_update_channel(&home), "stable");
        write_file(
            &dir.file_path("home/.claude/settings.json"),
            br#"{"autoUpdatesChannel": "../x"}"#,
        );
        assert_eq!(claude_update_channel(&home), "latest");
    }

    // parity: AgentCliTest.LatestVersionsAreReadOnceADayFromEachSource
    #[test]
    fn agent_cli_latest_versions_read_once_a_day_from_each_source() {
        let dir = TempDir::new("latest");
        let fetcher = FakeFetcher::new();
        fetcher.set(
            "http://local/npm/@openai/codex/latest",
            r#"{"name": "@openai/codex", "version": "0.60.0"}"#,
        );
        fetcher.set(
            "http://local/brew/cask/claude-code.json",
            r#"{"version": "2.2.0,abc123"}"#,
        );
        fetcher.set(
            "http://local/brew/formula/codex.json",
            r#"{"versions": {"stable": "0.61.0"}}"#,
        );
        fetcher.set("http://local/claude/stable", "2.0.30\n");

        let cache = dir.0.join("agent-versions.json");
        let latest = AgentLatestVersions::new(
            cache.clone(),
            AgentLatestSources {
                npm: "http://local/npm/".to_owned(),
                homebrew: "http://local/brew/".to_owned(),
                claude: "http://local/claude/".to_owned(),
            },
            fetcher,
        );
        let npm = AgentInstall {
            latest: AgentLatestSource::Npm,
            package: "@openai/codex".to_owned(),
            ..AgentInstall::default()
        };
        assert_eq!(latest.latest(&npm, "latest"), "0.60.0");
        assert_eq!(
            latest.latest(
                &AgentInstall {
                    latest: AgentLatestSource::HomebrewCask,
                    package: "claude-code".to_owned(),
                    ..AgentInstall::default()
                },
                "latest"
            ),
            "2.2.0"
        );
        assert_eq!(
            latest.latest(
                &AgentInstall {
                    latest: AgentLatestSource::HomebrewFormula,
                    package: "codex".to_owned(),
                    ..AgentInstall::default()
                },
                "latest"
            ),
            "0.61.0"
        );
        assert_eq!(
            latest.latest(
                &AgentInstall {
                    latest: AgentLatestSource::ClaudeChannel,
                    ..AgentInstall::default()
                },
                "stable"
            ),
            "2.0.30"
        );
        assert_eq!(latest.fetcher().request_count(), 4);

        latest.fetcher().set(
            "http://local/npm/@openai/codex/latest",
            r#"{"version": "0.62.0"}"#,
        );
        assert_eq!(latest.latest(&npm, "latest"), "0.60.0");
        assert_eq!(latest.fetcher().request_count(), 4);

        let mut map = read_cache_map(&cache);
        map.insert(
            "http://local/npm/@openai/codex/latest".to_owned(),
            json!({"version": "0.60.0", "checked": now_secs() - 2 * 24 * 60 * 60}),
        );
        write_cache_map(&cache, &map);
        assert_eq!(latest.latest(&npm, "latest"), "0.62.0");
        assert_eq!(latest.fetcher().request_count(), 5);
    }

    // parity: AgentCliTest.AnUnreadableSourceKeepsTheLastAnswer
    #[test]
    fn agent_cli_unreadable_source_keeps_last_answer() {
        let dir = TempDir::new("unreadable");
        let cache = dir.0.join("agent-versions.json");
        let latest = AgentLatestVersions::new(
            cache.clone(),
            AgentLatestSources {
                npm: "http://local/npm/".to_owned(),
                ..AgentLatestSources::default()
            },
            FakeFetcher::new(),
        );
        let npm = AgentInstall {
            latest: AgentLatestSource::Npm,
            package: "@openai/codex".to_owned(),
            ..AgentInstall::default()
        };
        assert_eq!(latest.latest(&npm, ""), "");

        let mut map = Map::new();
        map.insert(
            "http://local/npm/@openai/codex/latest".to_owned(),
            json!({"version": "0.58.0", "checked": 0}),
        );
        write_cache_map(&cache, &map);
        assert_eq!(latest.latest(&npm, ""), "0.58.0");
    }

    // parity: AgentCliTest.TheProbeFindsTheCliAndAsksItsVersion
    #[test]
    fn agent_cli_probe_finds_cli_and_asks_version() {
        let dir = TempDir::new("probe");
        let _cli = make_fake_cli(&dir, "claude", "2.1.4", "same");
        let bin = dir.file_path("bin");
        let (found, unresolved) = probe_agent_cli("claude", &[bin.as_str()]);
        assert!(unresolved.is_empty());
        let found = found.expect("found claude");
        assert_eq!(found.version, "2.1.4");
        assert_eq!(found.agent, "claude");

        let (missing, _) = probe_agent_cli("codex", &[bin.as_str()]);
        assert_eq!(missing, None);
    }

    // parity: AgentCliTest.AnUpdateCountsOnlyWhenTheVersionChanged
    #[test]
    fn agent_cli_update_counts_only_when_version_changed() {
        let dir = TempDir::new("update-bump");
        let cli = make_fake_cli(&dir, "claude", "2.1.4", "bump 2.2.0");
        let install = AgentInstall {
            method: AgentInstallMethod::Native,
            program: cli.clone(),
            arguments: vec!["update".to_owned()],
            ..AgentInstall::default()
        };
        let handle = start_agent_update(install, cli, "2.1.4".to_owned(), 10_000);
        let res = handle.wait();
        assert_eq!(res.outcome, AgentUpdateOutcome::Updated);
        assert_eq!(res.version, "2.2.0");

        let cli_same = make_fake_cli(&dir, "codex", "2.1.4", "same");
        let install_same = AgentInstall {
            method: AgentInstallMethod::Native,
            program: cli_same.clone(),
            arguments: vec!["update".to_owned()],
            ..AgentInstall::default()
        };
        let res_same =
            start_agent_update(install_same, cli_same, "2.1.4".to_owned(), 10_000).wait();
        assert_eq!(res_same.outcome, AgentUpdateOutcome::Unchanged);
        assert_eq!(res_same.version, "2.1.4");
        assert_eq!(res_same.last_line, "Up to date");
    }

    // parity: AgentCliTest.AFailedUpdateKeepsItsLastLine
    #[test]
    fn agent_cli_failed_update_keeps_last_line() {
        let dir = TempDir::new("update-fail");
        let cli = make_fake_cli(&dir, "codex", "0.58.0", "fail");
        let install = AgentInstall {
            method: AgentInstallMethod::Native,
            program: cli.clone(),
            arguments: vec!["update".to_owned()],
            ..AgentInstall::default()
        };
        let res = start_agent_update(install, cli, "0.58.0".to_owned(), 10_000).wait();
        assert_eq!(res.outcome, AgentUpdateOutcome::Failed);
        assert_eq!(res.last_line, "error: the download failed");
    }

    // parity: AgentCliTest.AHangingUpdateTimesOutOrIsCancelled
    #[test]
    fn agent_cli_hanging_update_times_out_or_is_cancelled() {
        let dir = TempDir::new("update-hang");
        #[cfg(windows)]
        let (install, cli) = {
            let cli = make_fake_cli(&dir, "claude", "2.1.4", "same");
            (
                AgentInstall {
                    method: AgentInstallMethod::Native,
                    program: "ping.exe".to_owned(),
                    arguments: vec!["-n".to_owned(), "30".to_owned(), "127.0.0.1".to_owned()],
                    ..AgentInstall::default()
                },
                cli,
            )
        };
        #[cfg(not(windows))]
        let (install, cli) = {
            let cli = make_fake_cli(&dir, "claude", "2.1.4", "hang");
            (
                AgentInstall {
                    method: AgentInstallMethod::Native,
                    program: cli.clone(),
                    arguments: vec!["update".to_owned()],
                    ..AgentInstall::default()
                },
                cli,
            )
        };
        let timed =
            start_agent_update(install.clone(), cli.clone(), "2.1.4".to_owned(), 250).wait();
        assert_eq!(timed.outcome, AgentUpdateOutcome::TimedOut);

        let handle = start_agent_update(install, cli, "2.1.4".to_owned(), 10_000);
        assert!(handle.running());
        thread::sleep(Duration::from_millis(80));
        handle.cancel();
        let cancelled = handle.wait();
        assert_eq!(cancelled.outcome, AgentUpdateOutcome::Cancelled);
    }

    // parity: AgentCliTest.AgentCatalogRefreshesOffTheCallingThreadAndCachesEntries
    #[test]
    fn agent_cli_catalog_refreshes_off_calling_thread_and_caches_entries() {
        let dir = TempDir::new("catalog");
        let cli = make_fake_cli(&dir, "claude", "2.1.4", "same");
        let bin = dir.file_path("bin");
        let catalog = AgentCatalog::new();
        let changes = Arc::new(AtomicUsize::new(0));

        let c1 = Arc::clone(&changes);
        catalog
            .refresh(
                vec!["claude".to_owned(), "codex".to_owned()],
                vec![bin.clone()],
                move || {
                    c1.fetch_add(1, AtomicOrdering::SeqCst);
                },
            )
            .join()
            .unwrap();
        assert!(!catalog.refreshing());
        assert_eq!(changes.load(AtomicOrdering::SeqCst), 1);
        #[cfg(windows)]
        assert!(
            catalog.path("claude").eq_ignore_ascii_case(&cli),
            "{} != {cli}",
            catalog.path("claude")
        );
        #[cfg(not(windows))]
        assert_eq!(catalog.path("claude"), cli);
        assert_eq!(catalog.real_path("claude"), canonical_agent_path(&cli));
        assert!(catalog.path("codex").is_empty());

        let c2 = Arc::clone(&changes);
        catalog
            .refresh(
                vec!["claude".to_owned(), "codex".to_owned()],
                vec![bin.clone()],
                move || {
                    c2.fetch_add(1, AtomicOrdering::SeqCst);
                },
            )
            .join()
            .unwrap();
        assert_eq!(changes.load(AtomicOrdering::SeqCst), 1);

        fs::remove_file(&cli).unwrap();
        let c3 = Arc::clone(&changes);
        catalog
            .refresh(
                vec!["claude".to_owned(), "codex".to_owned()],
                vec![bin],
                move || {
                    c3.fetch_add(1, AtomicOrdering::SeqCst);
                },
            )
            .join()
            .unwrap();
        assert_eq!(changes.load(AtomicOrdering::SeqCst), 2);
        assert!(catalog.path("claude").is_empty());
    }

    #[cfg(unix)]
    mod shim_tests {
        use super::*;
        use std::os::unix::fs::{PermissionsExt, symlink};

        fn write_exec(path: &Path, body: &str) {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, body).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn setup_mise(dir: &TempDir, answer: &str) -> (String, String, String) {
            let mise_bin = dir.0.join("usr/bin/mise");
            write_exec(&mise_bin, &format!("#!/bin/sh\n{answer}\n"));
            let wrappers = dir.0.join("mise/command-wrappers/bin");
            let shims = dir.0.join("mise/shims");
            let linked = dir.0.join("linked");
            for d in [&wrappers, &shims, &linked] {
                fs::create_dir_all(d).unwrap();
                let target = d.join("claude");
                let _ = fs::remove_file(&target);
                symlink(&mise_bin, &target).unwrap();
            }
            (
                wrappers.to_string_lossy().into_owned(),
                shims.to_string_lossy().into_owned(),
                linked.to_string_lossy().into_owned(),
            )
        }

        // parity: AgentShimTest.AShimGivesWayToTheRealCliFurtherOnThePath
        #[test]
        fn agent_shim_gives_way_to_real_cli_further_on_path() {
            let dir = TempDir::new("shim-yields");
            let (wrappers, shims, linked) = setup_mise(&dir, "exit 1");
            let asdf = dir.0.join(".asdf/shims");
            write_exec(
                &asdf.join("claude"),
                "#!/bin/sh\nexec asdf exec claude \"$@\"\n",
            );
            let real = make_fake_cli(&dir, "claude", "2.1.4", "same");
            let bin = dir.file_path("bin");
            let asdf_s = asdf.to_string_lossy().into_owned();
            let (found, _) = find_agent_cli(
                "claude",
                &[
                    wrappers.as_str(),
                    shims.as_str(),
                    asdf_s.as_str(),
                    linked.as_str(),
                    bin.as_str(),
                ],
            );
            assert_eq!(found, real);
        }

        // parity: AgentShimTest.AShimAloneIsResolvedByItsVersionManager
        #[test]
        fn agent_shim_alone_is_resolved_by_version_manager() {
            let dir = TempDir::new("shim-resolves");
            let installed = dir.0.join("mise/installs/claude/2.1.4/bin/claude");
            write_exec(&installed, "#!/bin/sh\n");
            let installed_s = installed.to_string_lossy().into_owned();
            let (wrappers, shims, linked) = setup_mise(
                &dir,
                &format!("[ \"$1 $2\" = \"which claude\" ] && echo {installed_s}"),
            );
            for d in [&wrappers, &shims, &linked] {
                let (found, _) = find_agent_cli("claude", &[d.as_str()]);
                assert_eq!(found, installed_s, "{d}");
            }

            let asdf_shims = dir.0.join(".asdf/shims");
            let asdf_bin = dir.0.join("asdf-bin");
            write_exec(
                &asdf_bin.join("asdf"),
                &format!("#!/bin/sh\n[ \"$1 $2\" = \"which claude\" ] && echo {installed_s}\n"),
            );
            write_exec(
                &asdf_shims.join("claude"),
                "#!/bin/sh\nexec asdf exec claude \"$@\"\n",
            );
            let asdf_shims_s = asdf_shims.to_string_lossy().into_owned();
            let asdf_bin_s = asdf_bin.to_string_lossy().into_owned();
            let (found, _) =
                find_agent_cli("claude", &[asdf_shims_s.as_str(), asdf_bin_s.as_str()]);
            assert_eq!(found, installed_s);
        }

        // parity: AgentShimTest.AShimItsManagerCantResolveIsNotFoundAndSaysSo
        #[test]
        fn agent_shim_unresolved_is_not_found_and_reports_shim() {
            let dir = TempDir::new("shim-unresolved");
            let (_wrappers, shims, _linked) = setup_mise(&dir, "exit 1");
            let (found, unresolved) = find_agent_cli("claude", &[shims.as_str()]);
            assert!(found.is_empty());
            assert_eq!(unresolved, format!("{shims}/claude"));
            assert_eq!(agent_shim_manager(&unresolved), "mise");

            let (codex_found, codex_shim) = find_agent_cli("codex", &[shims.as_str()]);
            assert!(codex_found.is_empty());
            assert!(codex_shim.is_empty());

            setup_mise(&dir, &format!("echo {shims}/claude"));
            assert!(find_agent_cli("claude", &[shims.as_str()]).0.is_empty());

            setup_mise(&dir, &format!("echo {}", dir.file_path("nowhere/claude")));
            assert!(find_agent_cli("claude", &[shims.as_str()]).0.is_empty());

            setup_mise(&dir, "sleep 30");
            let (timed_found, timed_shim) = find_agent_cli("claude", &[shims.as_str()]);
            assert!(timed_found.is_empty());
            assert_eq!(timed_shim, format!("{shims}/claude"));
        }
    }
}
