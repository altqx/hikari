use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hikari_seams::{
    ProcessHandle, ProcessStart, Sandbox, SandboxCoverage, SandboxLauncher, SandboxProfile,
    StartedProcess,
};

use crate::sandbox::{ChildSetup, LUA_NODES_PROFILE_NAME, Launcher, PipedChild, system_coverage};

/// The platform's sandbox for the AI component, its agents, and plugins with their programs.
#[derive(Debug)]
pub struct OsSandbox;

struct Confined(PipedChild);

impl ProcessHandle for Confined {
    fn id(&self) -> u32 {
        self.0.id()
    }

    fn wait(&mut self) -> io::Result<i32> {
        self.0.wait()
    }

    fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        self.0.wait_timeout(timeout)
    }

    fn kill_tree(&mut self) {
        self.0.kill_tree();
    }

    fn runs(&self, pid: u32) -> bool {
        self.0.runs(pid)
    }
}

/// The sandbox `hikari-lua-helper` runs Lua nodes in: its own folder and no network.
pub fn lua_node_sandbox(helper: &Path) -> Sandbox {
    let helper = std::path::absolute(helper).unwrap_or_else(|_| helper.to_path_buf());
    Sandbox {
        profile: SandboxProfile {
            name: LUA_NODES_PROFILE_NAME.to_owned(),
            read_execute: helper
                .parent()
                .filter(|folder| !folder.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .into_iter()
                .collect(),
            ..SandboxProfile::default()
        },
        launcher: Arc::new(OsSandbox),
    }
}

impl SandboxLauncher for OsSandbox {
    fn system_coverage(&self, network: bool) -> SandboxCoverage {
        system_coverage(network)
    }

    fn coverage(&self, profile: &SandboxProfile) -> SandboxCoverage {
        Launcher::new(profile.clone()).coverage().clone()
    }

    fn start(&self, profile: &SandboxProfile, start: &ProcessStart) -> io::Result<StartedProcess> {
        let arguments: Vec<OsString> = start.arguments.iter().map(OsString::from).collect();
        let setup = ChildSetup {
            environment: start.environment.clone(),
            working_directory: start.working_directory.clone(),
        };
        let mut child =
            Launcher::new(profile.clone()).start_piped(&start.program, &arguments, &setup)?;
        let missing = || io::Error::other("a standard stream wasn't piped");
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;
        Ok(StartedProcess {
            handle: Box::new(Confined(child)),
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
        })
    }

    #[cfg(windows)]
    fn open_pipe(&self, profile: &SandboxProfile) -> io::Result<Arc<dyn hikari_seams::AgentPipe>> {
        let pipe = crate::AgentPipe::open(Launcher::new(profile.clone()).container_sid())?;
        Ok(Arc::new(pipe))
    }
}

#[cfg(windows)]
impl hikari_seams::AgentPipe for crate::AgentPipe {
    fn name(&self) -> &str {
        self.name()
    }

    fn accept(
        &self,
        admits: &dyn Fn(u32) -> bool,
    ) -> io::Result<Box<dyn hikari_seams::PipeConnection>> {
        Ok(Box::new(self.accept(admits)?))
    }

    fn close(&self) {
        self.close();
    }
}

#[cfg(windows)]
impl hikari_seams::PipeConnection for crate::AgentPipeStream {
    fn try_clone(&self) -> io::Result<Box<dyn hikari_seams::PipeConnection>> {
        Ok(Box::new(self.try_clone()?))
    }

    fn close(&self) {
        self.close();
    }
}
