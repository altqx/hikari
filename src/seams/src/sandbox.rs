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
