use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_minisign::sha256_hex;
use hikari_seams::{SandboxLauncher, SandboxProfile, passed_on_environment};
pub(crate) use hikari_seams::{StartRefusal, start_confined, start_host};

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
    let mut environment = passed_on_environment();
    let temp = temp.to_string_lossy().into_owned();
    environment.insert("TEMP".to_owned(), temp.clone());
    environment.insert(
        if cfg!(windows) { "TMP" } else { "TMPDIR" }.to_owned(),
        temp,
    );
    environment
}
