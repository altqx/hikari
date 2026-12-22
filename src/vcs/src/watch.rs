use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::engine::{GitEngine, check_output, svec};
use crate::error::{VcsFailure, VcsProblem};

const LEAST_BETWEEN_CHANGES: Duration = Duration::from_millis(300);

/// Reports changes in one repository until it is dropped.
pub struct RepoWatcher {
    _watcher: RecommendedWatcher,
}

impl GitEngine {
    /// Calls `on_change` from its own thread when the repository's files, index or refs change on
    /// disk, whoever changes them. Changes less than 300 ms apart come as one call.
    pub fn watch(
        &self,
        repo: &Path,
        on_change: impl Fn() + Send + 'static,
    ) -> Result<RepoWatcher, VcsFailure> {
        let root = canonical(repo);
        let git_dirs = self.git_dirs(repo)?;
        let (changed, changes) = channel();
        let seen_dirs = git_dirs.clone();
        let mut watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                if event.map_or(true, |event| is_a_change(&event, &seen_dirs)) {
                    let _ = changed.send(());
                }
            },
            // A link in the repository could lead to the whole disk.
            Config::default().with_follow_symlinks(false),
        )
        .map_err(cannot_watch)?;
        let outside = git_dirs.iter().filter(|dir| !dir.starts_with(&root));
        for folder in [&root].into_iter().chain(outside) {
            watcher
                .watch(folder, RecursiveMode::Recursive)
                .map_err(cannot_watch)?;
        }
        thread::spawn(move || report(&changes, on_change));
        Ok(RepoWatcher { _watcher: watcher })
    }

    /// The repository's own Git folder, and the one it shares when it is a linked worktree.
    fn git_dirs(&self, repo: &Path) -> Result<Vec<PathBuf>, VcsFailure> {
        let args = svec(&["rev-parse", "--absolute-git-dir", "--git-common-dir"]);
        let out = self.run_untrusted(repo, &args, 64 << 10, b"")?;
        check_output(&out, repo)?;
        let mut dirs: Vec<PathBuf> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|line| canonical(&repo.join(line)))
            .collect();
        dirs.dedup();
        Ok(dirs)
    }
}

fn report(changes: &Receiver<()>, on_change: impl Fn()) {
    while changes.recv().is_ok() {
        thread::sleep(LEAST_BETWEEN_CHANGES);
        while changes.try_recv().is_ok() {}
        on_change();
    }
}

/// Reading a repository opens its files, so an access can't count as a change.
fn is_a_change(event: &Event, git_dirs: &[PathBuf]) -> bool {
    !event.kind.is_access()
        && (event.paths.is_empty() || event.paths.iter().any(|path| shows(path, git_dirs)))
}

fn shows(path: &Path, git_dirs: &[PathBuf]) -> bool {
    let Some(inside) = git_dirs.iter().find_map(|dir| path.strip_prefix(dir).ok()) else {
        return true;
    };
    let is_lock = inside.extension().is_some_and(|e| e == "lock");
    let is_store = ["objects", "lfs"]
        .iter()
        .any(|name| inside.starts_with(name));
    !is_lock && !is_store
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn cannot_watch(e: notify::Error) -> VcsFailure {
    VcsFailure::new(
        VcsProblem::Failed,
        format!("The repository can't be watched for changes: {e}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::EventKind;
    use notify::event::{AccessKind, ModifyKind};

    #[test]
    fn reads_locks_and_stored_objects_are_no_change() {
        let git = [PathBuf::from("/repo/.git")];
        let modified = |path: &str| {
            let event = Event::new(EventKind::Modify(ModifyKind::Any)).add_path(path.into());
            is_a_change(&event, &git)
        };
        for path in [
            "/repo/ep01.ass",
            "/repo/package.lock",
            "/repo/.git/index",
            "/repo/.git/HEAD",
            "/repo/.git/refs/heads/objects",
            "/repo/.git/logs/refs/stash",
        ] {
            assert!(modified(path), "{path}");
        }
        for path in ["/repo/.git/index.lock", "/repo/.git/objects/ab/cdef"] {
            assert!(!modified(path), "{path}");
        }
        let read = Event::new(EventKind::Access(AccessKind::Any)).add_path("/repo/a.ass".into());
        assert!(!is_a_change(&read, &git));
    }
}
