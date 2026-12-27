use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use futures::channel::mpsc;
use notify::event::{EventKind, ModifyKind};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};

pub(crate) enum FolderChange {
    /// Something at this path was added, renamed or removed.
    At(PathBuf),
    /// File contents changed inside the watched tree (e.g. saved edit for Git status refresh).
    ContentChanged,
    /// The system lost events, so any folder may have changed.
    Anywhere,
}

pub(crate) struct FolderWatch {
    watcher: RecommendedWatcher,
    watching: BTreeSet<PathBuf>,
}

impl FolderWatch {
    pub(crate) fn new() -> Option<(Self, mpsc::UnboundedReceiver<FolderChange>)> {
        let (tx, changes) = mpsc::unbounded();
        let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            for change in event.map(folder_changes).unwrap_or_default() {
                let _ = tx.unbounded_send(change);
            }
        })
        .ok()?;
        let watch = Self {
            watcher,
            watching: BTreeSet::new(),
        };
        Some((watch, changes))
    }

    /// Watches exactly the folders in `wanted`, and returns those that can't be watched.
    pub(crate) fn follow(&mut self, wanted: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
        if self.watching == *wanted {
            return Vec::new();
        }
        for gone in self.watching.difference(wanted) {
            let _ = self.watcher.unwatch(gone);
        }
        self.watching.retain(|path| wanted.contains(path));
        let mut refused = Vec::new();
        for path in wanted {
            if self.watching.contains(path) {
                continue;
            }
            match self.watcher.watch(path, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.watching.insert(path.clone());
                }
                Err(_) => refused.push(path.clone()),
            }
        }
        refused
    }

    /// Watches `path` anew on the next [`Self::follow`]: another folder may have taken its place.
    pub(crate) fn renew(&mut self, path: &Path) {
        if self.watching.remove(path) {
            let _ = self.watcher.unwatch(path);
        }
    }
}

fn folder_changes(event: Event) -> Vec<FolderChange> {
    if event.need_rescan() {
        return vec![FolderChange::Anywhere];
    }
    let listing_changed = matches!(
        event.kind,
        EventKind::Any
            | EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Name(_))
    );
    if !listing_changed {
        if matches!(
            event.kind,
            EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Any)
        ) {
            return vec![FolderChange::ContentChanged];
        }
        return Vec::new();
    }
    event.paths.into_iter().map(FolderChange::At).collect()
}
