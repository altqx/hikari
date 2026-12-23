#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const MAX_WHICH_OUTPUT_BYTES: usize = 64 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFound {
    pub name: String,
    pub path: String,
    pub real_path: String,
    pub unresolved_shim: String,
    pub shim_manager: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShimManager {
    None,
    Mise,
    Asdf,
}

impl ShimManager {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Mise => "mise",
            Self::Asdf => "asdf",
        }
    }
}

pub fn normalize_separators(path: &str) -> String {
    if path.contains('\\') {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    }
}

pub fn strip_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| path.strip_prefix("//?/UNC/"))
    {
        return format!("//{}", normalize_separators(rest));
    }
    if let Some(rest) = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix("//?/"))
    {
        return normalize_separators(rest);
    }
    normalize_separators(path)
}

pub fn canonical_path(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    match fs::canonicalize(path) {
        Ok(canonical) => {
            let text = canonical.to_string_lossy();
            strip_verbatim_prefix(&text)
        }
        Err(_) => String::new(),
    }
}

fn complete_base_name(path: &str) -> &str {
    let file = path.rsplit(['/', '\\']).next().unwrap_or("");
    match file.rfind('.') {
        Some(dot) => &file[..dot],
        None => file,
    }
}

fn ends_with_dir_and_file(normalized: &str, dir_pattern: &str, case_insensitive: bool) -> bool {
    let Some(slash) = normalized.rfind('/') else {
        return false;
    };
    if slash + 1 >= normalized.len() {
        return false;
    }
    let prefix = &normalized[..=slash];
    if case_insensitive {
        prefix.len() >= dir_pattern.len()
            && prefix[prefix.len() - dir_pattern.len()..].eq_ignore_ascii_case(dir_pattern)
    } else {
        prefix.ends_with(dir_pattern)
    }
}

fn is_mise_name(name: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        name.eq_ignore_ascii_case("mise") || name.eq_ignore_ascii_case("rtx")
    } else {
        name == "mise" || name == "rtx"
    }
}

fn shim_of_with_case(path: &str, case_insensitive: bool) -> ShimManager {
    let normalized = normalize_separators(path);
    let canonical = canonical_path(path);
    let target = complete_base_name(&canonical);
    if is_mise_name(target, case_insensitive)
        || ends_with_dir_and_file(&normalized, "/mise/shims/", case_insensitive)
        || ends_with_dir_and_file(&normalized, "/mise/command-wrappers/bin/", case_insensitive)
        || ends_with_dir_and_file(&normalized, "/mise/command-wrappers/", case_insensitive)
    {
        return ShimManager::Mise;
    }
    if ends_with_dir_and_file(&normalized, "/.asdf/shims/", case_insensitive) {
        return ShimManager::Asdf;
    }
    ShimManager::None
}

pub fn detect_shim_manager(path: &str) -> &'static str {
    shim_of_with_case(path, cfg!(windows)).as_str()
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

#[cfg(windows)]
fn path_extensions() -> Vec<String> {
    let raw = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    let exts: Vec<String> = raw
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if exts.is_empty() {
        vec![
            ".COM".to_owned(),
            ".EXE".to_owned(),
            ".BAT".to_owned(),
            ".CMD".to_owned(),
        ]
    } else {
        exts
    }
}

fn find_in_dir(dir: &Path, name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    #[cfg(windows)]
    {
        let direct = dir.join(name);
        if Path::new(name).extension().is_some() && is_executable_file(&direct) {
            return Some(normalize_separators(&direct.to_string_lossy()));
        }
        for ext in path_extensions() {
            let candidate = dir.join(format!("{name}{ext}"));
            if is_executable_file(&candidate) {
                return Some(normalize_separators(&candidate.to_string_lossy()));
            }
        }
        if is_executable_file(&direct) {
            return Some(normalize_separators(&direct.to_string_lossy()));
        }
        None
    }
    #[cfg(not(windows))]
    {
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            Some(normalize_separators(&candidate.to_string_lossy()))
        } else {
            None
        }
    }
}

fn find_executable(name: &str, search: &[PathBuf]) -> Option<String> {
    for dir in search {
        if let Some(found) = find_in_dir(dir, name) {
            return Some(found);
        }
    }
    None
}

/// The program that `name` starts from the user's `PATH`.
pub fn program_on_path(name: &str) -> Option<PathBuf> {
    find_executable(name, &search_dirs(&[])).map(PathBuf::from)
}

fn manager_program(manager: ShimManager, shim: &str, search: &[PathBuf]) -> Option<String> {
    match manager {
        ShimManager::None => None,
        ShimManager::Mise => {
            let target = canonical_path(shim);
            if !target.is_empty() && is_mise_name(complete_base_name(&target), cfg!(windows)) {
                return Some(target);
            }
            find_executable("mise", search)
        }
        ShimManager::Asdf => find_executable("asdf", search),
    }
}

fn run_which_with_timeout(program: &str, agent: &str, timeout_ms: u32) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(["which", agent])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut line = String::new();
        let mut limited = BufReader::new(stdout.take(MAX_WHICH_OUTPUT_BYTES as u64));
        let _ = limited.read_line(&mut line);
        line
    });
    let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let status = status?;
    if !status.success() {
        return None;
    }
    let text = reader.join().ok()?;
    let first = text.trim();
    if first.is_empty() {
        return None;
    }
    let resolved_path = Path::new(first);
    if !resolved_path.is_absolute()
        || !is_executable_file(resolved_path)
        || shim_of_with_case(first, cfg!(windows)) != ShimManager::None
    {
        return None;
    }
    Some(normalize_separators(first))
}

fn search_dirs(dirs: &[&str]) -> Vec<PathBuf> {
    if !dirs.is_empty() {
        return dirs
            .iter()
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .collect();
    }
    match env::var_os("PATH") {
        Some(path) => env::split_paths(&path)
            .filter(|p| !p.as_os_str().is_empty())
            .collect(),
        None => Vec::new(),
    }
}

fn scan_one(name: &str, search: &[PathBuf], timeout_ms: u32) -> AgentFound {
    let mut out = AgentFound {
        name: name.to_owned(),
        path: String::new(),
        real_path: String::new(),
        unresolved_shim: String::new(),
        shim_manager: String::new(),
    };
    if name.is_empty() {
        return out;
    }
    let as_path = Path::new(name);
    if as_path.is_absolute() {
        if is_executable_file(as_path) {
            out.path = normalize_separators(name);
            out.real_path = canonical_path(name);
        }
        return out;
    }
    let mut first_shim: Option<String> = None;
    for dir in search {
        let Some(found) = find_in_dir(dir, name) else {
            continue;
        };
        if shim_of_with_case(&found, cfg!(windows)) == ShimManager::None {
            out.real_path = canonical_path(&found);
            out.path = found;
            return out;
        }
        if first_shim.is_none() {
            first_shim = Some(found);
        }
    }
    let Some(shim) = first_shim else {
        return out;
    };
    let manager = shim_of_with_case(&shim, cfg!(windows));
    if let Some(program) = manager_program(manager, &shim, search)
        && let Some(resolved) = run_which_with_timeout(&program, name, timeout_ms)
    {
        out.real_path = canonical_path(&resolved);
        out.path = resolved;
        return out;
    }
    out.unresolved_shim = shim;
    out.shim_manager = manager.as_str().to_owned();
    out
}

pub fn scan_agents(dirs: &[&str], names: &[&str], timeout_ms: u32) -> Vec<AgentFound> {
    let search = search_dirs(dirs);
    names
        .iter()
        .map(|name| scan_one(name, &search, timeout_ms))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_windows_verbatim_and_normalizes_separators() {
        assert_eq!(
            strip_verbatim_prefix(r"\\?\C:\Users\u\claude.exe"),
            "C:/Users/u/claude.exe"
        );
        assert_eq!(
            strip_verbatim_prefix(r"\\?\UNC\server\share\bin\claude.exe"),
            "//server/share/bin/claude.exe"
        );
        assert_eq!(strip_verbatim_prefix("/usr/bin/claude"), "/usr/bin/claude");
    }

    #[test]
    fn detects_mise_and_asdf_shim_paths() {
        assert_eq!(
            shim_of_with_case("/home/u/.local/share/mise/shims/claude", false),
            ShimManager::Mise
        );
        assert_eq!(
            shim_of_with_case(
                "/home/u/.local/share/mise/command-wrappers/bin/claude",
                false
            ),
            ShimManager::Mise
        );
        assert_eq!(
            shim_of_with_case("/home/u/.local/share/mise/command-wrappers/claude", false),
            ShimManager::Mise
        );
        assert_eq!(
            shim_of_with_case(r"C:\Users\u\AppData\Local\Mise\Shims\claude.cmd", true),
            ShimManager::Mise
        );
        assert_eq!(
            shim_of_with_case("/home/u/.asdf/shims/codex", false),
            ShimManager::Asdf
        );
        assert_eq!(
            shim_of_with_case("/usr/local/bin/claude", false),
            ShimManager::None
        );
    }

    #[cfg(unix)]
    mod unix_tests {
        use super::*;
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(1);

        struct TempDir(PathBuf);

        impl TempDir {
            fn new(tag: &str) -> Self {
                let id = SEQ.fetch_add(1, Ordering::Relaxed);
                let path = env::temp_dir().join(format!(
                    "hikari-agent-catalog-{tag}-{}-{id}",
                    std::process::id()
                ));
                let _ = fs::remove_dir_all(&path);
                fs::create_dir_all(&path).expect("temp dir");
                Self(path)
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        fn write_exec(path: &Path, body: &str) {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent dir");
            }
            fs::write(path, body).expect("write exec");
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        #[test]
        fn real_cli_beats_earlier_shims() {
            let tmp = TempDir::new("real-beats-shim");
            let mise_bin = tmp.0.join("usr/bin/mise");
            write_exec(&mise_bin, "#!/bin/sh\nexit 1\n");
            let shims = tmp.0.join("mise/shims");
            fs::create_dir_all(&shims).expect("shims");
            symlink(&mise_bin, shims.join("claude")).expect("symlink");
            let asdf = tmp.0.join(".asdf/shims");
            write_exec(&asdf.join("claude"), "#!/bin/sh\nexit 1\n");
            let real_dir = tmp.0.join("bin");
            let real = real_dir.join("claude");
            write_exec(&real, "#!/bin/sh\necho ok\n");

            let dirs = [
                shims.to_string_lossy().into_owned(),
                asdf.to_string_lossy().into_owned(),
                real_dir.to_string_lossy().into_owned(),
            ];
            let dir_refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
            let found = scan_agents(&dir_refs, &["claude"], 1000);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].path, real.to_string_lossy());
            assert!(found[0].unresolved_shim.is_empty());
        }

        #[test]
        fn resolves_mise_and_asdf_shims_and_handles_timeout() {
            let tmp = TempDir::new("resolve-shims");
            let installed = tmp.0.join("mise/installs/claude/2.1.4/bin/claude");
            write_exec(&installed, "#!/bin/sh\n");
            let mise_bin = tmp.0.join("usr/bin/mise");
            write_exec(
                &mise_bin,
                &format!(
                    "#!/bin/sh\n[ \"$1 $2\" = \"which claude\" ] && echo {}\n",
                    installed.display()
                ),
            );
            let shims = tmp.0.join("mise/shims");
            fs::create_dir_all(&shims).expect("shims");
            symlink(&mise_bin, shims.join("claude")).expect("symlink");

            let shims_s = shims.to_string_lossy().into_owned();
            let found = scan_agents(&[shims_s.as_str()], &["claude"], 1000);
            assert_eq!(found[0].path, installed.to_string_lossy());
            assert!(found[0].unresolved_shim.is_empty());

            let asdf_shims = tmp.0.join(".asdf/shims");
            let asdf_bin = tmp.0.join("asdf-bin");
            write_exec(&asdf_shims.join("claude"), "#!/bin/sh\n");
            write_exec(
                &asdf_bin.join("asdf"),
                &format!(
                    "#!/bin/sh\n[ \"$1 $2\" = \"which claude\" ] && echo {}\n",
                    installed.display()
                ),
            );
            let asdf_dirs = [
                asdf_shims.to_string_lossy().into_owned(),
                asdf_bin.to_string_lossy().into_owned(),
            ];
            let asdf_refs: Vec<&str> = asdf_dirs.iter().map(String::as_str).collect();
            let found = scan_agents(&asdf_refs, &["claude"], 1000);
            assert_eq!(found[0].path, installed.to_string_lossy());

            write_exec(&mise_bin, "#!/bin/sh\nsleep 30\n");
            let started = Instant::now();
            let timed = scan_agents(&[shims_s.as_str()], &["claude"], 150);
            assert!(started.elapsed() < Duration::from_secs(2));
            assert!(timed[0].path.is_empty());
            assert_eq!(
                timed[0].unresolved_shim,
                shims.join("claude").to_string_lossy()
            );
            assert_eq!(timed[0].shim_manager, "mise");
        }
    }
}
