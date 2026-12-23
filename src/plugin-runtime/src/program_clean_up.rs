use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::program_downloads::{STAGE_PREFIX, is_safe_plugin_dir_name, is_valid_sha256};

const SET_ASIDE_PREFIX: &str = ".gone-";
const COPIES_LOCK: &str = ".copies.lock";
const CLEAN_UP_LOCK: &str = ".clean-up.lock";

static SET_ASIDE_SEQ: AtomicU64 = AtomicU64::new(1);

/// The downloads each installed plugin still names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NeededDownloads(BTreeMap<String, Needed>);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Needed {
    Everything,
    Only(BTreeSet<String>),
}

impl NeededDownloads {
    pub fn add(&mut self, plugin: &str, hashes: BTreeSet<String>) {
        let needed = self.0.entry(plugin.to_owned());
        if let Needed::Only(known) = needed.or_insert_with(|| Needed::Only(BTreeSet::new())) {
            known.extend(hashes);
        }
    }

    pub fn add_everything(&mut self, plugin: &str) {
        self.0.insert(plugin.to_owned(), Needed::Everything);
    }
}

#[derive(Default)]
struct Running {
    programs: usize,
    unneeded: bool,
}

type RunningDownloads = BTreeMap<(String, String), Running>;

/// Removes downloaded programs that no plugin, running program or other copy of the app needs.
pub struct ProgramCleanUp {
    root: PathBuf,
    due: AtomicBool,
    running: Mutex<RunningDownloads>,
    this_copy: Mutex<Option<File>>,
}

/// Keeps a download in place while a program from it runs.
pub struct RunningDownload {
    clean_up: Arc<ProgramCleanUp>,
    download: (String, String),
}

impl Drop for RunningDownload {
    fn drop(&mut self) {
        let mut running = lock(&self.clean_up.running);
        let Some(entry) = running.get_mut(&self.download) else {
            return;
        };
        entry.programs -= 1;
        if entry.programs == 0 {
            if entry.unneeded {
                self.clean_up.ask();
            }
            running.remove(&self.download);
        }
    }
}

impl ProgramCleanUp {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            due: AtomicBool::new(true),
            running: Mutex::default(),
            this_copy: Mutex::default(),
        }
    }

    pub fn ask(&self) {
        self.due.store(true, Ordering::SeqCst);
    }

    pub fn take_due(&self) -> bool {
        self.due.swap(false, Ordering::SeqCst)
    }

    /// Must come before the program is looked up, or it may be removed in between.
    pub fn hold(self: &Arc<Self>, plugin: &str, sha256: &str) -> RunningDownload {
        let download = (plugin.to_owned(), sha256.to_owned());
        lock(&self.running)
            .entry(download.clone())
            .or_default()
            .programs += 1;
        RunningDownload {
            clean_up: Arc::clone(self),
            download,
        }
    }

    /// Until this copy of the app ends, no other copy removes a download.
    pub fn join_copies(&self) {
        let mut this_copy = lock(&self.this_copy);
        if this_copy.is_some() || fs::create_dir_all(&self.root).is_err() {
            return;
        }
        *this_copy = open_lock(&self.root.join(COPIES_LOCK)).filter(|f| f.lock_shared().is_ok());
    }

    /// Moves what isn't needed out of use; `delete_set_aside` then deletes it. The caller makes
    /// sure that no download of this copy is being written.
    pub fn set_aside(&self, needed: &NeededDownloads) {
        if !is_real_folder(&self.root) {
            return;
        }
        self.join_copies();
        self.if_only_copy(|| {
            for (plugin, folder) in real_folders(&self.root) {
                if is_safe_plugin_dir_name(&plugin) {
                    self.set_aside_of(&plugin, &folder, needed.0.get(&plugin));
                }
            }
        });
    }

    fn set_aside_of(&self, plugin: &str, folder: &Path, needed: Option<&Needed>) {
        let nothing = BTreeSet::new();
        let hashes = match needed {
            Some(Needed::Everything) => return,
            Some(Needed::Only(hashes)) => hashes,
            None => &nothing,
        };
        let mut running = lock(&self.running);
        for (name, download) in real_folders(folder) {
            let ours = is_valid_sha256(&name) || name.starts_with(STAGE_PREFIX);
            if !ours || hashes.contains(&name) {
                continue;
            }
            if let Some(entry) = running.get_mut(&(plugin.to_owned(), name)) {
                entry.unneeded = true;
                continue;
            }
            let seq = SET_ASIDE_SEQ.fetch_add(1, Ordering::Relaxed);
            let aside = format!("{SET_ASIDE_PREFIX}{}-{seq}", std::process::id());
            let _ = fs::rename(download, self.root.join(aside));
        }
        if needed.is_none() {
            let _ = fs::remove_dir(folder);
        }
    }

    pub fn delete_set_aside(&self) {
        if !is_real_folder(&self.root) {
            return;
        }
        for (name, folder) in real_folders(&self.root) {
            if name.starts_with(SET_ASIDE_PREFIX) {
                let _ = fs::remove_dir_all(folder);
            }
        }
    }

    fn if_only_copy(&self, work: impl FnOnce()) {
        let this_copy = lock(&self.this_copy);
        let (Some(copies), Some(cleaning)) = (
            this_copy.as_ref(),
            open_lock(&self.root.join(CLEAN_UP_LOCK)),
        ) else {
            return;
        };
        if cleaning.try_lock().is_err() {
            return;
        }
        if copies.unlock().is_ok() {
            if copies.try_lock().is_ok() {
                work();
                let _ = copies.unlock();
            }
            let _ = copies.lock_shared();
        }
        let _ = cleaning.unlock();
    }
}

impl Drop for ProgramCleanUp {
    fn drop(&mut self) {
        if let Some(copies) = lock(&self.this_copy).take() {
            let _ = copies.unlock();
        }
    }
}

fn open_lock(path: &Path) -> Option<File> {
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(false);
    options.open(path).ok()
}

fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.is_dir())
}

/// The folders in `folder` by name, without links to folders.
fn real_folders(folder: &Path) -> Vec<(String, PathBuf)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| is_real_folder(&entry.path()))
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
