use crate::toml_file::{
    format_key_segment, format_toml_file, parse_toml_file, patch_toml_setting, put_toml,
    toml_parent_mut,
};
use hikari_settings::{ParseFailure, SettingValue, read_owned_file, write_file_atomically};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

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
        let id = format!("keys.{entry}");
        let value = SettingValue::Text(key.to_owned());
        let patched = match patch_toml_setting(&bytes, &id, Some(&value)) {
            Some(p) => p,
            None => {
                let Ok(mut table) = parse_toml_file(&bytes, Self::VERSION) else {
                    return false;
                };
                put_toml(toml_parent_mut(&mut table, &id), entry, &value);
                format_toml_file(&table, Self::VERSION)
            }
        };
        write_private_atomically(&path, patched.as_bytes()).is_ok()
    }

    fn ignore_in_git(&self) -> bool {
        let file = self.gitignore_path();
        let text = read_owned_file(&file).unwrap_or_default();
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
        out == text || write_file_atomically(&file, out.as_bytes(), None).is_ok()
    }
}

fn write_private_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut temp_os = path.as_os_str().to_os_string();
    temp_os.push(".writing");
    let temp = PathBuf::from(temp_os);

    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> std::io::Result<()> {
        let mut file = opts.open(&temp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_res
}
