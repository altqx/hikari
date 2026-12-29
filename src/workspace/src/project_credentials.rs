use crate::toml_file::{edit_toml_file, format_key_segment, parse_toml_file};
use hikari_settings::{ParseFailure, read_owned_file, write_in_project};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const IGNORED_ENTRIES: &[&str] = &["credentials.toml", "project.local.toml"];

/// A Project's AI keys: `.hikari/credentials.toml`, `version = 1` and a `[keys]` table of entry
/// names to keys. `.hikari/.gitignore` keeps it out of git.
#[derive(Debug, Clone)]
pub struct ProjectCredentials {
    root: PathBuf,
}

impl ProjectCredentials {
    pub const VERSION: i64 = 1;

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(".hikari").join("credentials.toml")
    }

    pub fn gitignore_path(&self) -> PathBuf {
        self.root.join(".hikari").join(".gitignore")
    }

    pub fn exists(&self) -> bool {
        self.path().is_file()
    }

    /// Reads the `[keys]` entries. Empty when the file is missing; returns the parse problem when
    /// the file is corrupt.
    pub fn keys(&self) -> (BTreeMap<String, String>, Option<ParseFailure>) {
        let mut out = BTreeMap::new();
        let Some(bytes) = read_owned_file(&self.path()) else {
            return (out, None);
        };
        let table = match parse_toml_file(&bytes, Self::VERSION) {
            Ok(table) => table,
            Err(failure) => return (out, Some(failure)),
        };
        if let Some(keys) = table.get("keys").and_then(toml::Value::as_table) {
            for (entry, node) in keys {
                if let Some(key) = node.as_str() {
                    out.insert(entry.clone(), key.to_owned());
                }
            }
        }
        (out, None)
    }

    /// Writes the file with an empty entry for each of `entries`, private to the user where the
    /// system allows, and adds any missing lines to `.hikari/.gitignore`. Leaves an existing file
    /// untouched.
    pub fn create(&self, entries: &[&str]) -> bool {
        if fs::create_dir_all(self.root.join(".hikari")).is_err() || !self.ignore_in_git() {
            return false;
        }
        if self.exists() {
            return true;
        }
        let mut text = String::from(
            "# AI keys for this project. Git ignores this file.\n\
             # HikariSub never sends it to Hikari AI.\n\
             version = 1\n\n\
             [keys]\n",
        );
        for entry in entries {
            text.push_str(&format_key_segment(entry));
            text.push_str(" = \"\"\n");
        }
        let path = self.path();
        write_private_atomically(&path, text.as_bytes()).is_ok()
    }

    /// Sets `entry` to `key`, creating the file first if needed.
    pub fn put(&self, entry: &str, key: &str) -> bool {
        if !self.create(&[]) {
            return false;
        }
        let path = self.path();
        let Some(bytes) = read_owned_file(&path) else {
            return false;
        };
        let id = ["keys", entry].map(str::to_owned);
        let value = toml::Value::String(key.to_owned());
        let Some(edited) = edit_toml_file(&bytes, Self::VERSION, &id, Some(&value)) else {
            return false;
        };
        write_private_atomically(&path, edited.as_bytes()).is_ok()
    }

    fn ignore_in_git(&self) -> bool {
        let file = self.gitignore_path();
        let text = match read_owned_file(&file) {
            Some(text) => text,
            None if matches!(file.try_exists(), Ok(false)) => String::new(),
            None => return false,
        };
        let lines: Vec<&str> = text
            .split('\n')
            .map(|line| {
                let trimmed = line.trim_end_matches(['\r', ' ', '\t']);
                trimmed.strip_prefix('/').unwrap_or(trimmed)
            })
            .collect();
        let mut out = text.clone();
        for &name in IGNORED_ENTRIES {
            if lines.contains(&name) {
                continue;
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(name);
            out.push('\n');
        }
        out == text || write_in_project(&self.root, &file, out.as_bytes()).is_ok()
    }
}

fn unique_temp_path(path: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut temp_os = path.as_os_str().to_os_string();
    temp_os.push(format!(".writing.{}.{seq}", std::process::id()));
    PathBuf::from(temp_os)
}

fn replace_private_file(temp: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut tries = 0u32;
        loop {
            match fs::rename(temp, target) {
                Ok(()) => return Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = fs::remove_file(target);
                    if tries >= 10 {
                        return Err(err);
                    }
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(err) => {
                    let held = err.kind() == std::io::ErrorKind::PermissionDenied
                        || err.raw_os_error() == Some(32);
                    let readonly = fs::metadata(target)
                        .map(|m| m.permissions().readonly())
                        .unwrap_or(false);
                    if !held || tries >= 10 || readonly {
                        return Err(err);
                    }
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(temp, target)
    }
}

fn write_private_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut temp = unique_temp_path(path);
    let mut file = loop {
        match opts.open(&temp) {
            Ok(file) => break file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                temp = unique_temp_path(path);
            }
            Err(err) => return Err(err),
        }
    };

    let write_res = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        replace_private_file(&temp, path)
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_ignores_preexisting_writing_file() {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hikari-creds-temp-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let creds = ProjectCredentials::new(&root);
        fs::create_dir_all(root.join(".hikari")).unwrap();
        let decoy = root.join(".hikari").join("credentials.toml.writing");
        fs::write(&decoy, b"decoy").unwrap();

        assert!(creds.put("openai", "sk-first"));
        assert!(creds.put("openai", "sk-second"));
        assert_eq!(fs::read(&decoy).unwrap(), b"decoy");
        let (keys, problem) = creds.keys();
        assert!(problem.is_none());
        assert_eq!(keys["openai"], "sk-second");

        let ignore = creds.gitignore_path();
        let own_rules = b"# \xb9cie\xbfki\nfonts/\n";
        fs::write(&ignore, own_rules).unwrap();
        assert!(!creds.put("openai", "sk-third"));
        assert_eq!(fs::read(&ignore).unwrap(), own_rules);

        let _ = fs::remove_dir_all(&root);
    }
}
