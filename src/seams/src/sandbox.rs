use std::collections::BTreeMap;
use std::fmt::{self, Debug, Formatter};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
    /// Whether `pid` is one of the processes this start is confined to.
    fn runs(&self, _pid: u32) -> bool {
        false
    }
}

/// One end of an agent's connection. Clones can read and write at the same time.
pub trait PipeConnection: Read + Write + Send {
    fn try_clone(&self) -> io::Result<Box<dyn PipeConnection>>;
    /// Ends waiting reads and writes on every clone.
    fn close(&self);
}

/// A named pipe for one agent, serving one connection at a time.
pub trait AgentPipe: Send + Sync {
    fn name(&self) -> &str;
    /// Waits until the earlier connection is dropped, then for a client whose process id `admits`
    /// allows.
    fn accept(&self, admits: &dyn Fn(u32) -> bool) -> io::Result<Box<dyn PipeConnection>>;
    /// Ends a waiting `accept` and the open connection for good.
    fn close(&self);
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
    /// Opens a pipe that a process confined to `profile` can reach.
    fn open_pipe(&self, _profile: &SandboxProfile) -> io::Result<Arc<dyn AgentPipe>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// A profile with the launcher that enforces it, so neither goes without the other.
#[derive(Debug, Clone)]
pub struct Sandbox {
    pub profile: SandboxProfile,
    pub launcher: Arc<dyn SandboxLauncher>,
}
