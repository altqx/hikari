use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::collections::{HashMap, VecDeque};
use std::fmt::{self, Debug, Formatter};
#[cfg(target_os = "linux")]
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use wait_timeout::ChildExt;

/// What a confined process may reach. Paths that don't exist are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxProfile {
    /// The AppContainer's name on Windows.
    pub name: String,
    pub read_execute: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    pub read_write: Vec<PathBuf>,
    pub network: bool,
    /// On Windows, run through this helper at low rights instead of in an AppContainer.
    pub low_rights_helper: Option<PathBuf>,
}

/// What this machine enforces of a profile; `missing` says why something isn't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxCoverage {
    pub files: bool,
    pub network: bool,
    pub missing: String,
}

impl SandboxCoverage {
    pub fn complete(&self) -> bool {
        self.files && self.network
    }
}

/// A process to start, with exactly this environment.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProcessStart {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub working_directory: Option<PathBuf>,
}

/// Names the variables without their values, which can be secrets.
impl Debug for ProcessStart {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessStart")
            .field("program", &self.program)
            .field("arguments", &self.arguments)
            .field("environment", &self.environment.keys())
            .field("working_directory", &self.working_directory)
            .finish()
    }
}

pub trait ProcessHandle: Send {
    fn id(&self) -> u32;
    fn wait(&mut self) -> io::Result<i32>;
    fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>>;
    /// Ends the process and what it started; after it exited, only what it left behind.
    fn kill_tree(&mut self);
}

pub struct StartedProcess {
    pub handle: Box<dyn ProcessHandle>,
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Box<dyn Read + Send>,
}

/// Starts confined processes; the app implements it over the platform's sandbox.
pub trait SandboxLauncher: Debug + Send + Sync {
    fn system_coverage(&self, network: bool) -> SandboxCoverage;
    fn coverage(&self, profile: &SandboxProfile) -> SandboxCoverage;
    fn start(&self, profile: &SandboxProfile, start: &ProcessStart) -> io::Result<StartedProcess>;
}

/// A profile with the launcher that enforces it, so neither goes without the other.
#[derive(Debug, Clone)]
pub struct Sandbox {
    pub profile: SandboxProfile,
    pub launcher: Arc<dyn SandboxLauncher>,
}

struct Unconfined {
    child: Child,
    exited: bool,
}

impl ProcessHandle for Unconfined {
    fn id(&self) -> u32 {
        self.child.id()
    }

    fn wait(&mut self) -> io::Result<i32> {
        let status = self.child.wait()?;
        self.exited = true;
        Ok(status.code().unwrap_or(-1))
    }

    fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        let status = self.child.wait_timeout(timeout)?;
        self.exited |= status.is_some();
        Ok(status.map(|s| s.code().unwrap_or(-1)))
    }

    fn kill_tree(&mut self) {
        kill_descendants(self.child.id());
        if self.exited {
            return;
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = Command::new("taskkill")
                .args(["/F", "/T", "/PID", &self.child.id().to_string()])
                .creation_flags(0x0800_0000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = self.child.kill();
        let _ = self.wait();
    }
}

/// Starts a process with the user's full rights.
pub fn start_unconfined(start: &ProcessStart) -> io::Result<StartedProcess> {
    let mut cmd = Command::new(&start.program);
    cmd.args(&start.arguments)
        .env_clear()
        .envs(&start.environment)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = &start.working_directory {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = spawn_with_retry(&mut cmd)?;
    let missing = || io::Error::other("a standard stream wasn't piped");
    let stdin = child.stdin.take().ok_or_else(missing)?;
    let stdout = child.stdout.take().ok_or_else(missing)?;
    let stderr = child.stderr.take().ok_or_else(missing)?;
    Ok(StartedProcess {
        handle: Box::new(Unconfined {
            child,
            exited: false,
        }),
        stdin: Box::new(stdin),
        stdout: Box::new(stdout),
        stderr: Box::new(stderr),
    })
}

pub(crate) fn spawn_with_retry(cmd: &mut Command) -> io::Result<Child> {
    for _ in 0..9 {
        match cmd.spawn() {
            Err(err) if err.kind() == ErrorKind::ExecutableFileBusy => {
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
    cmd.spawn()
}

pub(crate) fn warn_incomplete(what: &str, coverage: &SandboxCoverage) {
    if !coverage.missing.is_empty() {
        eprintln!(
            "warning: {what}'s sandbox is incomplete: {}",
            coverage.missing
        );
    }
}

/// The low-rights helper beside the app's own program `bridge` on Windows; none elsewhere.
pub fn low_rights_helper_beside(bridge: &Path) -> Option<PathBuf> {
    cfg!(windows).then(|| bridge.with_file_name("hikarisub-confine.exe"))
}

#[cfg(target_os = "linux")]
fn collect_descendants(root_pid: u32) -> Vec<u32> {
    let mut children_by_ppid: HashMap<u32, Vec<u32>> = HashMap::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(rparen) = stat.rfind(')') else {
            continue;
        };
        let after = stat[rparen + 1..].trim();
        let mut fields = after.split_whitespace();
        let _state = fields.next();
        if let Some(ppid) = fields.next().and_then(|s| s.parse::<u32>().ok()) {
            children_by_ppid.entry(ppid).or_default().push(pid);
        }
    }
    let mut descendants = Vec::new();
    let mut queue = VecDeque::new();
    queue.push_back(root_pid);
    while let Some(p) = queue.pop_front() {
        if let Some(kids) = children_by_ppid.get(&p) {
            for &kid in kids {
                descendants.push(kid);
                queue.push_back(kid);
            }
        }
    }
    descendants
}

#[cfg(target_os = "linux")]
fn kill_descendants(root_pid: u32) {
    let descendants = collect_descendants(root_pid);
    if !descendants.is_empty() {
        let mut cmd = Command::new("kill");
        cmd.arg("-9");
        for pid in descendants {
            cmd.arg(pid.to_string());
        }
        let _ = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(not(target_os = "linux"))]
fn kill_descendants(_root_pid: u32) {}
