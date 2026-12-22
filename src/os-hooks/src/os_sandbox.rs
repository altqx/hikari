use std::ffi::OsString;
use std::io;
use std::time::Duration;

use hikari_seams::{
    ProcessHandle, ProcessStart, SandboxCoverage, SandboxLauncher, SandboxProfile, StartedProcess,
};

use crate::sandbox::{
    ChildSetup, Coverage, Launcher, Network, PipedChild, Profile, system_coverage,
};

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
}

fn network(allowed: bool) -> Network {
    if allowed { Network::Any } else { Network::None }
}

fn reported(coverage: &Coverage) -> SandboxCoverage {
    SandboxCoverage {
        files: coverage.files,
        network: coverage.network,
        missing: coverage.missing.clone(),
    }
}

fn launcher(profile: &SandboxProfile) -> Launcher {
    Launcher::new(Some(Profile {
        name: profile.name.clone(),
        read_execute: profile.read_execute.clone(),
        read: profile.read.clone(),
        read_write: profile.read_write.clone(),
        network: network(profile.network),
        low_rights_helper: profile.low_rights_helper.clone(),
    }))
}

impl SandboxLauncher for OsSandbox {
    fn system_coverage(&self, allowed: bool) -> SandboxCoverage {
        reported(&system_coverage(network(allowed)))
    }

    fn coverage(&self, profile: &SandboxProfile) -> SandboxCoverage {
        reported(launcher(profile).coverage())
    }

    fn start(&self, profile: &SandboxProfile, start: &ProcessStart) -> io::Result<StartedProcess> {
        let arguments: Vec<OsString> = start.arguments.iter().map(OsString::from).collect();
        let setup = ChildSetup {
            environment: start.environment.clone(),
            working_directory: start.working_directory.clone(),
        };
        let mut child = launcher(profile).start_piped(&start.program, &arguments, &setup)?;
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
}
