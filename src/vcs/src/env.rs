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

/// A name no Git transport has. A repository can allow one protocol over `protocol.allow=never`,
/// but it can't override `GIT_ALLOW_PROTOCOL`, and Git before 2.45 ignores `GIT_NO_LAZY_FETCH`.
const NO_PROTOCOL: &str = "none";

/// Environment for untrusted Git reads: strips all `GIT_*` variables and disables config/prompts/locks.
pub fn clean_untrusted_env() -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| !k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_"))
        .collect();
    use_host_libraries(&mut env);
    let overrides = [
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_ASKPASS", ""),
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("GIT_NO_LAZY_FETCH", "1"),
        ("GIT_ALLOW_PROTOCOL", NO_PROTOCOL),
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

/// The AppImage's AppRun puts HikariSub's own libraries first in `LD_LIBRARY_PATH` and keeps the
/// earlier value here. Git, SSH and their helpers are the system's and need that one.
fn use_host_libraries(env: &mut Vec<(OsString, OsString)>) {
    const LIBRARIES: &str = "LD_LIBRARY_PATH";
    let Some(at) = env
        .iter()
        .position(|(name, _)| name == "HIKARISUB_HOST_LIBRARY_PATH")
    else {
        return;
    };
    let (_, host) = env.swap_remove(at);
    env.retain(|(name, _)| name != LIBRARIES);
    if !host.is_empty() {
        env.push((LIBRARIES.into(), host));
    }
}

/// Variables that point Git at another repository, set when HikariSub itself was started by Git.
const REPOSITORY_VARIABLES: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// Environment for trusted Git runs: keeps user config, SSH agent, hooks, and credential helpers.
pub fn trusted_env(extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| {
            !REPOSITORY_VARIABLES
                .iter()
                .any(|name| k.to_string_lossy().eq_ignore_ascii_case(name))
        })
        .collect();
    use_host_libraries(&mut env);
    let defaults = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_EDITOR", ":"),
        ("LC_ALL", "C"),
        // Without it Git LFS says nothing while it sends a large file.
        ("GIT_LFS_FORCE_PROGRESS", "1"),
    ];
    for (k, v) in defaults.into_iter().chain(extra.iter().copied()) {
        env.retain(|(ek, _)| !ek.to_string_lossy().eq_ignore_ascii_case(k));
        env.push((OsString::from(k), OsString::from(v)));
    }
    env
}

/// Turns the `filter.*` settings named in `keys` (from `git config -z --name-only`) off through
/// `GIT_CONFIG_COUNT`, which takes any name; `-c` can't carry one that holds an `=`.
/// `None` when a name isn't UTF-8 and so can't be turned off.
pub fn filters_off_env(keys: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    let mut env = Vec::new();
    let mut count = 0;
    for key in keys.split(|&b| b == 0).filter(|key| !key.is_empty()) {
        let key = std::str::from_utf8(key).ok()?;
        let value = if key.ends_with(".required") {
            "false"
        } else {
            ""
        };
        env.push((format!("GIT_CONFIG_KEY_{count}").into(), key.into()));
        env.push((format!("GIT_CONFIG_VALUE_{count}").into(), value.into()));
        count += 1;
    }
    env.push(("GIT_CONFIG_COUNT".into(), count.to_string().into()));
    Some(env)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_image_hands_git_the_libraries_from_before_it_started() {
        let pair = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
        let own = pair("LD_LIBRARY_PATH", "/tmp/.mount/lib:/opt/lib");
        for (host, expected) in [
            (Some("/opt/lib"), vec![pair("LD_LIBRARY_PATH", "/opt/lib")]),
            (Some(""), vec![]),
            (None, vec![own.clone()]),
        ] {
            let mut env = vec![own.clone()];
            env.extend(host.map(|host| pair("HIKARISUB_HOST_LIBRARY_PATH", host)));
            use_host_libraries(&mut env);
            assert_eq!(env, expected);
        }
    }
}
