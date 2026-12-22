use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use hikari_minisign::sha256_hex;
use hikari_seams::{ProcessStart, SandboxLauncher, SandboxProfile, StartedProcess};

const BUSY_RETRIES: u64 = 8;
#[cfg(windows)]
const PASSED_ON: [&str; 5] = ["PATH", "USERPROFILE", "LANG", "SystemRoot", "LOCALAPPDATA"];
#[cfg(not(windows))]
const PASSED_ON: [&str; 3] = ["PATH", "HOME", "LANG"];

type NetworkAllowedFn = Arc<dyn Fn() -> bool + Send + Sync>;
type RefusedFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// How plugin programs are confined, and who hears when one couldn't be.
#[derive(Clone)]
pub struct ProgramConfinement {
    pub launcher: Arc<dyn SandboxLauncher>,
    /// Whether the user lets plugins connect to the internet.
    pub network_allowed: NetworkAllowedFn,
    /// The low-rights helper on Windows; none elsewhere.
    pub low_rights_helper: Option<PathBuf>,
    /// Gets the plugin's id and why its program wasn't started.
    pub refused: RefusedFn,
}

/// Why a confined process didn't start.
#[derive(Debug)]
pub enum StartRefusal {
    /// The profile can't be enforced, so nothing was started.
    Sandbox(String),
    Spawn(io::Error),
}

fn hashed_name(prefix: &str, id: &str) -> String {
    format!("{prefix}{}", &sha256_hex(id.as_bytes())[..32])
}

pub(crate) fn program_profile_name(plugin_id: &str, program_id: &str) -> String {
    hashed_name("HikariSub.Program.", &format!("{plugin_id}/{program_id}"))
}

pub(crate) fn host_profile(
    host_binary: &Path,
    plugin_id: &str,
    package: &Path,
    compiled: &Path,
) -> SandboxProfile {
    SandboxProfile {
        name: hashed_name("HikariSub.Plugin.", plugin_id),
        read_execute: host_binary
            .parent()
            .map(Path::to_path_buf)
            .into_iter()
            .collect(),
        read: vec![package.to_path_buf()],
        read_write: vec![compiled.to_path_buf()],
        ..SandboxProfile::default()
    }
}

/// The few variables a plugin process gets from HikariSub's own environment, with `temp` as its temporary folder.
pub(crate) fn base_environment(temp: &Path) -> BTreeMap<String, String> {
    let mut environment: BTreeMap<String, String> = PASSED_ON
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), std::env::var(name).ok()?)))
        .collect();
    let temp = temp.to_string_lossy().into_owned();
    environment.insert("TEMP".to_owned(), temp.clone());
    environment.insert(
        if cfg!(windows) { "TMP" } else { "TMPDIR" }.to_owned(),
        temp,
    );
    environment
}

/// Starts `start` only when the machine enforces all of `profile` and every folder and file in it could be set up.
pub(crate) fn start_confined(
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

/// Starts a plugin host, which keeps the plugin to its permissions by itself. Where the system lacks the sandbox,
/// or a part of it, the host starts without; it doesn't where the system has it but couldn't set it up.
pub(crate) fn start_host(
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
    use hikari_seams::SandboxCoverage;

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
