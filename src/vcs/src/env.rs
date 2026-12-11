use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::types::GitVersion;

/// Minimum supported Git version per ADR 0035.
pub const MIN_GIT_VERSION: GitVersion = GitVersion {
    major: 2,
    minor: 34,
    patch: 0,
};

pub fn null_device() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

/// Parses `git --version` output such as `git version 2.47.1.windows.2` or `git version 2.39.5 (Apple Git-154)`.
pub fn parse_git_version(output: &str) -> Option<GitVersion> {
    let token = output
        .split_whitespace()
        .find(|part| part.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    let mut nums = token.split('.').map(|seg| {
        let digits: String = seg.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().ok()
    });
    let major = nums.next()??;
    let minor = nums.next()??;
    let patch = nums.next().flatten().unwrap_or(0);
    Some(GitVersion {
        major,
        minor,
        patch,
    })
}

/// Resolves the `git` executable from an explicit path, `PATH`, or a bundled fallback.
pub fn find_git_executable(configured: Option<&Path>, bundled: Option<&Path>) -> Option<PathBuf> {
    if let Some(explicit) = configured {
        if explicit.as_os_str().is_empty() {
            return None;
        }
        return Some(explicit.to_path_buf());
    }
    if let Some(found) = find_on_path("git") {
        return Some(found);
    }
    bundled.filter(|p| p.is_file()).map(Path::to_path_buf)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let candidates: &[&str] = if cfg!(windows) {
        &["git.exe", "git.cmd", "git"]
    } else {
        &[name]
    };
    for dir in std::env::split_paths(&path_var) {
        for candidate in candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// Environment for untrusted Git reads: strips all `GIT_*` variables and disables config/prompts/locks.
pub fn clean_untrusted_env() -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| !k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_"))
        .collect();
    let overrides = [
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ASKPASS", ""),
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("GIT_NO_LAZY_FETCH", "1"),
        ("GIT_NO_REPLACE_OBJECTS", "1"),
        ("LC_ALL", "C"),
        ("LANGUAGE", ""),
    ];
    for (k, v) in overrides {
        env.retain(|(ek, _)| !ek.to_string_lossy().eq_ignore_ascii_case(k));
        env.push((OsString::from(k), OsString::from(v)));
    }
    env
}

/// Environment for trusted Git runs: keeps user config, SSH agent, hooks, and credential helpers.
pub fn trusted_env(extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let defaults = [("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C")];
    for (k, v) in defaults.into_iter().chain(extra.iter().copied()) {
        env.retain(|(ek, _)| !ek.to_string_lossy().eq_ignore_ascii_case(k));
        env.push((OsString::from(k), OsString::from(v)));
    }
    env
}

/// Prepends untrusted safety `-c` flags before `args` so repository/global configs cannot execute code.
pub fn guarded_untrusted_args(args: &[String]) -> Vec<String> {
    let null = null_device();
    let settings = [
        "core.fsmonitor=false".to_owned(),
        format!("core.hooksPath={null}"),
        "core.pager=cat".to_owned(),
        "core.askPass=".to_owned(),
        "credential.helper=".to_owned(),
        "log.showSignature=false".to_owned(),
        format!("gpg.program={null}"),
        "protocol.allow=never".to_owned(),
        "safe.bareRepository=explicit".to_owned(),
    ];
    let mut all = Vec::with_capacity(1 + settings.len() * 2 + args.len());
    all.push("--no-pager".to_owned());
    for setting in settings {
        all.push("-c".to_owned());
        all.push(setting);
    }
    all.extend(args.iter().cloned());
    all
}
