use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const MAX_LEDGER_BYTES: u64 = 256 * 1024;

#[derive(Debug, Default, Serialize, Deserialize)]
struct LedgerFile {
    #[serde(default)]
    loaded: BTreeSet<String>,
    #[serde(default)]
    held: BTreeSet<String>,
}

/// Persists open full-trust web view panels in `plugin-panels.json` so panels open during
/// an unclean exit are held back on the next launch until the user chooses "Load again".
#[derive(Debug, Clone)]
pub struct LoadedPanelsLedger {
    path: PathBuf,
    loaded: BTreeMap<String, BTreeSet<String>>,
    held: BTreeSet<String>,
}

impl LoadedPanelsLedger {
    /// Opens `path`, promoting any previously `loaded` entries into `held`.
    /// Returns the ledger plus any save warning when `path` cannot be written.
    pub fn open(path: PathBuf) -> (Self, Option<String>) {
        let mut ledger = Self {
            path,
            loaded: BTreeMap::new(),
            held: BTreeSet::new(),
        };
        let mut needs_save = false;
        if let Ok(file) = std::fs::File::open(&ledger.path) {
            let mut raw = String::new();
            let mut limited = file.take(MAX_LEDGER_BYTES + 1);
            if limited.read_to_string(&mut raw).is_ok()
                && (raw.len() as u64) <= MAX_LEDGER_BYTES
                && let Ok(parsed) = serde_json::from_str::<LedgerFile>(&raw)
            {
                ledger.held = parsed.held;
                for plugin_id in parsed.loaded {
                    ledger.held.insert(plugin_id);
                    needs_save = true;
                }
                if !ledger.held.is_empty() {
                    needs_save = true;
                }
            }
        }
        let warning = if needs_save {
            ledger.save().err()
        } else {
            None
        };
        (ledger, warning)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_loaded(&self, plugin_id: &str) -> bool {
        self.loaded.contains_key(plugin_id)
    }

    pub fn is_held(&self, plugin_id: &str) -> bool {
        self.held.contains(plugin_id)
    }

    pub fn held_plugins(&self) -> &BTreeSet<String> {
        &self.held
    }

    pub fn mark_loaded(&mut self, plugin_id: &str, panel_id: &str) -> Result<(), String> {
        self.held.remove(plugin_id);
        let panels = self.loaded.entry(plugin_id.to_owned()).or_default();
        panels.insert(panel_id.to_owned());
        self.save()
    }

    pub fn mark_unloaded(&mut self, plugin_id: &str, panel_id: &str) -> Result<(), String> {
        if let Some(panels) = self.loaded.get_mut(plugin_id) {
            panels.remove(panel_id);
            if panels.is_empty() {
                self.loaded.remove(plugin_id);
            }
        }
        self.save_or_remove()
    }

    pub fn release_hold(&mut self, plugin_id: &str) -> Result<(), String> {
        self.held.remove(plugin_id);
        self.save_or_remove()
    }

    pub fn clear_on_clean_close(&mut self) -> Result<(), String> {
        self.loaded.clear();
        self.save_or_remove()
    }

    fn save_or_remove(&self) -> Result<(), String> {
        if self.loaded.is_empty() && self.held.is_empty() {
            match std::fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("Couldn't save {}: {e}", self.path.display())),
            }
        } else {
            self.save()
        }
    }

    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            return Err(format!("Couldn't save {}: {e}", self.path.display()));
        }
        let body = serde_json::to_vec_pretty(&LedgerFile {
            loaded: self.loaded.keys().cloned().collect(),
            held: self.held.clone(),
        })
        .map_err(|e| format!("Couldn't save {}: {e}", self.path.display()))?;
        let tmp = self.path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, &body) {
            return Err(format!("Couldn't save {}: {e}", self.path.display()));
        }
        if let Err(e) = std::fs::rename(&tmp, &self.path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Couldn't save {}: {e}", self.path.display()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hikari-webview-ledger-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unclean_exit_promotes_loaded_to_held_and_clean_close_removes_file() {
        let dir = temp_dir("crash-hold");
        let file = dir.join("plugin-panels.json");

        std::fs::write(&file, r#"{"loaded":["com.example.board"]}"#).unwrap();
        let (mut ledger, warning) = LoadedPanelsLedger::open(file.clone());
        assert!(warning.is_none());
        assert!(ledger.is_held("com.example.board"));
        assert!(!ledger.is_loaded("com.example.board"));

        ledger.mark_loaded("com.example.board", "board").unwrap();
        ledger.mark_loaded("com.example.board", "notes").unwrap();
        assert!(!ledger.is_held("com.example.board"));
        ledger.mark_unloaded("com.example.board", "board").unwrap();
        let (after_crash, _) = LoadedPanelsLedger::open(file.clone());
        assert!(after_crash.is_held("com.example.board"));
        ledger.mark_unloaded("com.example.board", "notes").unwrap();
        assert!(!file.exists());

        ledger.mark_loaded("com.example.board", "board").unwrap();
        assert!(ledger.is_loaded("com.example.board"));
        assert!(file.exists());

        ledger.clear_on_clean_close().unwrap();
        assert!(!file.exists());

        std::fs::write(&file, r#"{"held":["com.example.board"]}"#).unwrap();
        let (ledger2, warning2) = LoadedPanelsLedger::open(file.clone());
        assert!(warning2.is_none());
        assert!(ledger2.is_held("com.example.board"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unwritable_loaded_panels_file_returns_save_warning() {
        let dir = temp_dir("unwritable");
        let locked = dir.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        let file = locked.join("plugin-panels.json");
        std::fs::write(&file, r#"{"held":["com.example.board"]}"#).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let orig_mode = std::fs::metadata(&locked).unwrap().permissions().mode();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();

            let probe = locked.join("writable-probe");
            let is_writable = std::fs::write(&probe, b"x").is_ok();
            let _ = std::fs::remove_file(&probe);

            if !is_writable {
                let (ledger, warning) = LoadedPanelsLedger::open(file.clone());
                assert!(ledger.is_held("com.example.board"));
                let msg = warning.expect("expected save failure warning");
                assert!(
                    msg.starts_with("Couldn't save ") && msg.contains("plugin-panels.json"),
                    "unexpected warning: {msg}"
                );
            }

            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(orig_mode)).unwrap();
        }

        #[cfg(windows)]
        {
            let bad_path = dir.join("nonexistent\0bad").join("plugin-panels.json");
            let (mut ledger, _) = LoadedPanelsLedger::open(bad_path);
            let msg = ledger
                .mark_loaded("com.example.board", "board")
                .expect_err("expected save failure warning");
            assert!(
                msg.starts_with("Couldn't save ") && msg.contains("plugin-panels.json"),
                "unexpected warning: {msg}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
