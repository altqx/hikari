use std::collections::BTreeMap;
use std::io;
use std::thread;
use std::time::Duration;

use crate::sandbox::{ProcessStart, SandboxLauncher, SandboxProfile, StartedProcess};

const BUSY_RETRIES: u64 = 8;
#[cfg(windows)]
const PASSED_ON: [&str; 5] = ["PATH", "USERPROFILE", "LANG", "SystemRoot", "LOCALAPPDATA"];
#[cfg(not(windows))]
const PASSED_ON: [&str; 3] = ["PATH", "HOME", "LANG"];

/// Why a confined process didn't start.
#[derive(Debug)]
pub enum StartRefusal {
    /// The profile can't be enforced, so nothing was started.
    Sandbox(String),
    Spawn(io::Error),
}

/// The few variables a confined process gets from HikariSub's own environment.
pub fn passed_on_environment() -> BTreeMap<String, String> {
    PASSED_ON
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), std::env::var(name).ok()?)))
        .collect()
}

/// Starts `start` only when the machine enforces all of `profile` and every folder and file in it could be set up.
pub fn start_confined(
    launcher: &dyn SandboxLauncher,
    profile: &SandboxProfile,
    start: &ProcessStart,
) -> Result<StartedProcess, StartRefusal> {
    let coverage = launcher.coverage(profile);
    if !coverage.complete() || !coverage.missing.is_empty() {
        return Err(StartRefusal::Sandbox(coverage.missing));
    }
    start_retrying(launcher, profile, start)
}

/// Starts a helper that keeps what it runs to its permissions by itself. Where the system lacks the sandbox,
/// or a part of it, the helper starts without; it doesn't where the system has it but couldn't set it up.
pub fn start_host(
    launcher: &dyn SandboxLauncher,
    profile: &SandboxProfile,
    start: &ProcessStart,
) -> Result<StartedProcess, StartRefusal> {
    let system = launcher.system_coverage(profile.network);
    let coverage = launcher.coverage(profile);
    if (system.files && !coverage.files) || (system.network && !coverage.network) {
        return Err(StartRefusal::Sandbox(coverage.missing));
    }
    start_retrying(launcher, profile, start)
}

fn start_retrying(
    launcher: &dyn SandboxLauncher,
    profile: &SandboxProfile,
    start: &ProcessStart,
) -> Result<StartedProcess, StartRefusal> {
    for attempt in 1..=BUSY_RETRIES {
        match launcher.start(profile, start) {
            Err(err) if err.kind() == io::ErrorKind::ExecutableFileBusy => {
                thread::sleep(Duration::from_millis(5 * attempt));
            }
            result => return result.map_err(StartRefusal::Spawn),
        }
    }
    launcher.start(profile, start).map_err(StartRefusal::Spawn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::SandboxCoverage;

    #[derive(Debug)]
    struct Launcher {
        system: (bool, bool),
        profile: (bool, bool),
        folder_refused: bool,
    }

    fn covered((files, network): (bool, bool)) -> SandboxCoverage {
        SandboxCoverage {
            files,
            network,
            missing: "why".to_owned(),
        }
    }

    impl SandboxLauncher for Launcher {
        fn system_coverage(&self, _network: bool) -> SandboxCoverage {
            covered(self.system)
        }

        fn coverage(&self, _profile: &SandboxProfile) -> SandboxCoverage {
            let mut coverage = covered(self.profile);
            if coverage.complete() && !self.folder_refused {
                coverage.missing.clear();
            }
            coverage
        }

        fn start(&self, _: &SandboxProfile, _: &ProcessStart) -> io::Result<StartedProcess> {
            Err(io::Error::other("reached the launcher"))
        }
    }

    #[test]
    fn a_host_starts_where_the_system_lacks_the_sandbox_but_not_where_it_failed() {
        let (all, none) = ((true, true), (false, false));
        let cases = [
            (all, all, false, true, true),
            (all, all, true, true, false),
            (none, none, false, true, false),
            ((true, false), (true, false), false, true, false),
            (all, none, false, false, false),
            (all, (true, false), false, false, false),
            ((true, false), none, false, false, false),
        ];
        let reached = |started| match started {
            Err(StartRefusal::Spawn(_)) => true,
            Err(StartRefusal::Sandbox(why)) => {
                assert_eq!(why, "why");
                false
            }
            Ok(_) => panic!("nothing was to be started"),
        };
        for (system, profile, folder_refused, host, program) in cases {
            let launcher = Launcher {
                system,
                profile,
                folder_refused,
            };
            let (profile, start) = (SandboxProfile::default(), ProcessStart::default());
            let started = (
                reached(start_host(&launcher, &profile, &start)),
                reached(start_confined(&launcher, &profile, &start)),
            );
            assert_eq!(started, (host, program), "{launcher:?}");
        }
    }
}
