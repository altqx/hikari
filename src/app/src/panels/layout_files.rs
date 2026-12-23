use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use hikari_document::atomic_write;

use super::saved::parse_arrangement_text;

static TICKETS: AtomicU64 = AtomicU64::new(1);
static NEWEST: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());

/// One save of a layout file. Saves may run on any thread: an older one never replaces a newer one.
pub(super) struct LayoutSave {
    path: PathBuf,
    json: String,
    backup: Option<PathBuf>,
    ticket: u64,
}

impl LayoutSave {
    pub(super) fn new(path: PathBuf, json: String) -> Self {
        Self {
            path,
            json,
            backup: None,
            ticket: TICKETS.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Keeps the layout that this save replaces at `backup`.
    pub(super) fn backup_to(mut self, backup: PathBuf) -> Self {
        self.backup = Some(backup);
        self
    }

    pub(super) fn run(self) -> bool {
        let mut newest = NEWEST.lock().unwrap_or_else(PoisonError::into_inner);
        let newest = newest.entry(self.path.clone()).or_default();
        if *newest > self.ticket {
            return true;
        }
        let old = fs::read_to_string(&self.path).ok();
        if old.as_ref() != Some(&self.json) {
            let usable = old.filter(|old| parse_arrangement_text(old).is_some());
            if let Some((backup, old)) = self.backup.zip(usable) {
                let _ = atomic_write(&backup, old.as_bytes(), None);
            }
            if atomic_write(&self.path, self.json.as_bytes(), None).is_err() {
                return false;
            }
        }
        *newest = self.ticket;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_save_never_replaces_a_newer_one_and_the_last_layout_is_kept() {
        let folder =
            std::env::temp_dir().join(format!("hikari-layout-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let (path, backup) = (folder.join("layout.json"), folder.join("previous.json"));
        let layout = |preset: &str| format!(r#"{{"schema":1,"preset":"{preset}"}}"#);
        let save = |preset| LayoutSave::new(path.clone(), layout(preset)).backup_to(backup.clone());

        assert!(save("Editing").run());
        let older = save("Timing");
        assert!(save("Karaoke").run());
        assert!(older.run());

        assert_eq!(fs::read_to_string(&path).unwrap(), layout("Karaoke"));
        assert_eq!(fs::read_to_string(&backup).unwrap(), layout("Editing"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
