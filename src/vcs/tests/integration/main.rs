mod ass_diff_merge_tests;
mod ass_merge_tests;
mod file_change_tests;
mod git_engine_tests;
mod git_reader_tests;
mod guards_tests;
mod hosts_tests;
mod line_ends_tests;
mod line_history_tests;
mod session_tests;
mod snapshot_tests;
mod summary_tests;
mod sync_tests;
mod work_tests;

use std::path::Path;
use std::process::Command;

use hikari_vcs::{GitEngine, find_git_executable};

/// Git that reads no settings of the user or the system.
pub(crate) fn engine() -> GitEngine {
    let mut engine = GitEngine::new();
    let nowhere = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-git-settings");
    engine.set_home_override(Some(nowhere));
    engine
}

pub(crate) fn git_command() -> Command {
    let mut git = Command::new(find_git_executable(None, None).expect("git"));
    git.env("GIT_CONFIG_NOSYSTEM", "1").env(
        "GIT_CONFIG_GLOBAL",
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-git-settings"),
    );
    git
}
