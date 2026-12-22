use hikari_ai::sandbox::{
    ProcessStart, SandboxCoverage, SandboxLauncher, SandboxProfile, StartedProcess,
    start_unconfined,
};
use std::io;
use std::sync::Mutex;

/// Stands in for the platform's sandbox: reports `coverage` and records what it was asked to confine.
#[derive(Debug)]
pub struct RecordingLauncher {
    pub coverage: SandboxCoverage,
    pub started: Mutex<Vec<SandboxProfile>>,
}

impl RecordingLauncher {
    pub fn new(files: bool, network: bool, missing: &str) -> Self {
        Self {
            coverage: SandboxCoverage {
                files,
                network,
                missing: missing.to_owned(),
            },
            started: Mutex::default(),
        }
    }
}

impl SandboxLauncher for RecordingLauncher {
    fn system_coverage(&self, _network: bool) -> SandboxCoverage {
        self.coverage.clone()
    }

    fn coverage(&self, _profile: &SandboxProfile) -> SandboxCoverage {
        self.coverage.clone()
    }

    fn start(&self, profile: &SandboxProfile, start: &ProcessStart) -> io::Result<StartedProcess> {
        self.started.lock().unwrap().push(profile.clone());
        start_unconfined(start)
    }
}
