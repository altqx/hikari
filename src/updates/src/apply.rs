use crate::check::{
    APPLY_BAD_ARGUMENTS, APPLY_FAILED, APPLY_MISMATCH, APPLY_NO_SUMS, APPLY_OK,
    APPLY_UPDATE_SWITCH, ApplyRequest, InstallCheck, MAX_PACKAGE_BYTES, MAX_SUMS_BYTES,
    asset_name_for, check_install_version, check_listed_sha256, is_plain_windows_path,
    listed_sha256, nsis_update_arguments,
};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Win32 file/directory access right bitmasks used by [`is_protected`].
pub const FILE_WRITE_DATA: u32 = 0x0002;
pub const FILE_APPEND_DATA: u32 = 0x0004;
pub const FILE_DELETE_CHILD: u32 = 0x0040;
pub const DELETE: u32 = 0x0001_0000;
pub const WRITE_DAC: u32 = 0x0004_0000;
pub const WRITE_OWNER: u32 = 0x0008_0000;
pub const FILE_GENERIC_READ: u32 = 0x0012_0089;
pub const FILE_GENERIC_EXECUTE: u32 = 0x0012_00A0;
pub const FILE_ADD_SUBDIRECTORY: u32 = 0x0004;

const CHANGES_MASK: u32 =
    FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER;
const REPLACES_MASK: u32 = FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER;

/// Directory entry inspected when checking whether an install tree is protected from unprivileged writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub name: String,
    pub folder: bool,
    pub reparse: bool,
}

/// Quotes one argument according to Windows `CommandLineToArgvW` rules.
pub fn quote_windows_arg(argument: &str) -> String {
    let mut quoted = String::with_capacity(argument.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for ch in argument.chars() {
        if ch == '\\' {
            backslashes += 1;
            continue;
        }
        if ch == '"' {
            for _ in 0..backslashes * 2 + 1 {
                quoted.push('\\');
            }
            quoted.push('"');
        } else {
            for _ in 0..backslashes {
                quoted.push('\\');
            }
            quoted.push(ch);
        }
        backslashes = 0;
    }
    for _ in 0..backslashes * 2 {
        quoted.push('\\');
    }
    quoted.push('"');
    quoted
}

/// Parses a Windows `CommandLineToArgvW`-quoted command line back into arguments.
pub fn parse_windows_command_line(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let mut arg = String::new();
        let mut in_quotes = false;
        while i < chars.len() {
            if !in_quotes && (chars[i] == ' ' || chars[i] == '\t') {
                break;
            }
            if chars[i] == '\\' {
                let mut slashes = 0;
                while i < chars.len() && chars[i] == '\\' {
                    slashes += 1;
                    i += 1;
                }
                if i < chars.len() && chars[i] == '"' {
                    for _ in 0..slashes / 2 {
                        arg.push('\\');
                    }
                    if slashes % 2 == 1 {
                        arg.push('"');
                    } else {
                        in_quotes = !in_quotes;
                    }
                    i += 1;
                } else {
                    for _ in 0..slashes {
                        arg.push('\\');
                    }
                }
            } else if chars[i] == '"' {
                in_quotes = !in_quotes;
                i += 1;
            } else {
                arg.push(chars[i]);
                i += 1;
            }
        }
        out.push(arg);
    }
    out
}

/// Formats the `--hikari-apply-update` argument string for `request`.
pub fn command_line(request: &ApplyRequest) -> String {
    format!(
        "{APPLY_UPDATE_SWITCH} {} {} {} {}",
        quote_windows_arg(&request.version),
        quote_windows_arg(&request.file),
        request.pid,
        if request.relaunch { "1" } else { "0" }
    )
}

fn tree_is_protected(
    folder: &str,
    rights_of: &dyn Fn(&str) -> Option<u32>,
    list_of: &dyn Fn(&str) -> Option<Vec<TreeEntry>>,
    depth: usize,
) -> bool {
    let Some(rights) = rights_of(folder) else {
        return false;
    };
    if (rights & CHANGES_MASK) != 0 || depth > 32 {
        return false;
    }
    let Some(entries) = list_of(folder) else {
        return false;
    };
    for entry in entries {
        if entry.reparse {
            return false;
        }
        let path = format!("{folder}\\{}", entry.name);
        if entry.folder {
            if !tree_is_protected(&path, rights_of, list_of, depth + 1) {
                return false;
            }
        } else {
            let Some(file_rights) = rights_of(&path) else {
                return false;
            };
            if (file_rights & CHANGES_MASK) != 0 {
                return false;
            }
        }
    }
    true
}

/// Checks whether `install_dir` and all ancestors/descendants are protected from unprivileged modification.
pub fn is_protected(
    install_dir: &str,
    rights_of: &dyn Fn(&str) -> Option<u32>,
    list_of: &dyn Fn(&str) -> Option<Vec<TreeEntry>>,
) -> bool {
    let mut dir = install_dir;
    while dir.len() > 3 && dir.ends_with('\\') {
        dir = &dir[..dir.len() - 1];
    }
    let bytes = dir.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
        || dir.contains('/')
        || dir.contains("\\\\")
    {
        return false;
    }
    for part in dir[3..].split('\\') {
        if part == "." || part == ".." {
            return false;
        }
    }
    let mut pos = 2usize;
    while pos < dir.len() {
        let ancestor = if pos == 2 { &dir[..3] } else { &dir[..pos] };
        let Some(rights) = rights_of(ancestor) else {
            return false;
        };
        if (rights & REPLACES_MASK) != 0 {
            return false;
        }
        match dir[pos + 1..].find('\\') {
            Some(rel) => pos = pos + 1 + rel,
            None => break,
        }
    }
    tree_is_protected(dir, rights_of, list_of, 0)
}

/// Callback fetching `SHA256SUMS` text for a release version.
pub type FetchSumsFn<'a> = Box<dyn Fn(&str) -> Option<String> + 'a>;

/// Callback staging an installer into an admin-private folder, returning `(folder, file)`.
pub type StageCopyFn<'a> = Box<dyn Fn(&Path, &Path, &str) -> Option<(PathBuf, PathBuf)> + 'a>;

/// Callback launching a verified installer with command-line arguments.
pub type RunInstallerFn<'a> = Box<dyn FnMut(&Path, &str) -> bool + 'a>;

/// Injectable environment for [`apply`] so verification and staging are tested without UAC or network I/O.
pub struct ApplyEnv<'a> {
    pub installed: String,
    pub install_dir: String,
    pub all_users: bool,
    pub staging_parent: Option<PathBuf>,
    /// Local filesystem path corresponding to `request.file` (defaults to `PathBuf::from(&request.file)`).
    pub source_override: Option<PathBuf>,
    pub fetch_sums: FetchSumsFn<'a>,
    pub stage_private_copy: Option<StageCopyFn<'a>>,
    pub run: RunInstallerFn<'a>,
}

fn hash_file(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: i64 = 0;
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as i64);
        if total > MAX_PACKAGE_BYTES {
            return None;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Some(hex)
}

fn default_stage_copy(
    source: &Path,
    staging_parent: &Path,
    asset: &str,
) -> Option<(PathBuf, PathBuf)> {
    let mut counter = 0u64;
    let folder = loop {
        counter += 1;
        let candidate =
            staging_parent.join(format!("HikariSub-update-{}-{counter}", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && counter < 32 => continue,
            Err(_) => return None,
        }
    };
    let staged = folder.join(asset);
    let mut src = File::open(source).ok()?;
    let mut dst = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .ok()?;
    let mut buf = [0u8; 64 * 1024];
    let mut total: i64 = 0;
    loop {
        let n = match src.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => {
                let _ = fs::remove_file(&staged);
                let _ = fs::remove_dir(&folder);
                return None;
            }
        };
        total = total.saturating_add(n as i64);
        if total > MAX_PACKAGE_BYTES {
            let _ = fs::remove_file(&staged);
            let _ = fs::remove_dir(&folder);
            return None;
        }
        if std::io::Write::write_all(&mut dst, &buf[..n]).is_err() {
            let _ = fs::remove_file(&staged);
            let _ = fs::remove_dir(&folder);
            return None;
        }
    }
    if dst.sync_all().is_err() {
        let _ = fs::remove_file(&staged);
        let _ = fs::remove_dir(&folder);
        return None;
    }
    Some((folder, staged))
}

/// Verifies `request` against `SHA256SUMS`, optionally stages a private copy for all-users installs, and launches the installer.
pub fn apply(request: &ApplyRequest, env: &mut ApplyEnv<'_>) -> i32 {
    apply_for_arch(request, env, cfg!(target_arch = "aarch64"))
}

/// Verifies and launches the NSIS installer for the specified CPU architecture (`arm64` vs x64).
pub fn apply_for_arch(request: &ApplyRequest, env: &mut ApplyEnv<'_>, arm64: bool) -> i32 {
    if check_install_version(&request.version, &env.installed) != InstallCheck::Ok {
        return APPLY_BAD_ARGUMENTS;
    }
    if !is_plain_windows_path(&request.file) || env.install_dir.is_empty() {
        return APPLY_BAD_ARGUMENTS;
    }
    if env.all_users && env.staging_parent.is_none() {
        return APPLY_BAD_ARGUMENTS;
    }
    let Some(sums) = (env.fetch_sums)(&request.version) else {
        return APPLY_NO_SUMS;
    };
    if sums.len() > MAX_SUMS_BYTES {
        return APPLY_NO_SUMS;
    }
    let key = if arm64 { "nsis-windows-arm64" } else { "nsis" };
    let asset = asset_name_for(key, &request.version);
    if listed_sha256(&sums, &asset).is_none() {
        return APPLY_MISMATCH;
    }

    let source_path = env
        .source_override
        .clone()
        .unwrap_or_else(|| PathBuf::from(&request.file));
    let mut staged_folder: Option<PathBuf> = None;
    let installer = if env.all_users {
        if !source_path.is_file() {
            return APPLY_BAD_ARGUMENTS;
        }
        let parent = env.staging_parent.as_deref().unwrap();
        let staged = match &env.stage_private_copy {
            Some(hook) => hook(&source_path, parent, &asset),
            None => default_stage_copy(&source_path, parent, &asset),
        };
        let Some((folder, file)) = staged else {
            return APPLY_FAILED;
        };
        staged_folder = Some(folder);
        file
    } else {
        source_path
    };

    let discard = |folder: &Option<PathBuf>, file: &Path| {
        if let Some(dir) = folder {
            let _ = fs::remove_file(file);
            let _ = fs::remove_dir(dir);
        }
    };

    let Some(actual) = hash_file(&installer) else {
        discard(&staged_folder, &installer);
        return if env.all_users {
            APPLY_FAILED
        } else {
            APPLY_BAD_ARGUMENTS
        };
    };
    if check_listed_sha256(&sums, &asset, &actual) != InstallCheck::Ok {
        discard(&staged_folder, &installer);
        return APPLY_MISMATCH;
    }

    let arguments = nsis_update_arguments(
        env.all_users,
        request.relaunch,
        i64::from(request.pid),
        &env.install_dir,
    );
    if !(env.run)(&installer, &arguments) {
        discard(&staged_folder, &installer);
        return APPLY_FAILED;
    }
    APPLY_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_for_arch_verifies_arm64_installer_against_sha256sums() {
        let dir = std::env::temp_dir().join(format!("hikari-apply-arm64-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let installer_file = dir.join("setup.exe");
        fs::write(&installer_file, b"arm64-installer-bytes").unwrap();
        let digest = hash_file(&installer_file).unwrap();

        let request = ApplyRequest {
            version: "0.2.0".to_owned(),
            file: r"C:\Users\tester\AppData\Local\HikariSub\setup.exe".to_owned(),
            pid: 42,
            relaunch: true,
        };

        let x64_only_sums = format!("{digest}  HikariSub-0.2.0-windows-x64-setup.exe\n");
        let mut launched = false;
        let mut env_missing = ApplyEnv {
            installed: "0.1.0".to_owned(),
            install_dir: r"C:\Program Files\HikariSub".to_owned(),
            all_users: false,
            staging_parent: None,
            source_override: Some(installer_file.clone()),
            fetch_sums: Box::new(move |_| Some(x64_only_sums.clone())),
            stage_private_copy: None,
            run: Box::new(|_, _| {
                launched = true;
                true
            }),
        };
        assert_eq!(
            apply_for_arch(&request, &mut env_missing, true),
            APPLY_MISMATCH
        );
        drop(env_missing);
        assert!(!launched);

        let arm64_sums = format!("{digest}  HikariSub-0.2.0-windows-arm64-setup.exe\n");
        let mut launched_args = String::new();
        let mut env_ok = ApplyEnv {
            installed: "0.1.0".to_owned(),
            install_dir: r"C:\Program Files\HikariSub".to_owned(),
            all_users: false,
            staging_parent: None,
            source_override: Some(installer_file),
            fetch_sums: Box::new(move |_| Some(arm64_sums.clone())),
            stage_private_copy: None,
            run: Box::new(|_, args| {
                launched_args = args.to_owned();
                true
            }),
        };
        assert_eq!(apply_for_arch(&request, &mut env_ok, true), APPLY_OK);
        drop(env_ok);
        assert!(launched_args.contains("/UPDATE /WAITPID=42 /RELAUNCH"));
        let _ = fs::remove_dir_all(&dir);
    }
}
