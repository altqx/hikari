use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::drivers::ATTRIBUTES_FILE;
use crate::engine::{GitEngine, check_output, svec};
use crate::error::{VcsFailure, VcsProblem};

const LEAST_BETWEEN_CHANGES: Duration = Duration::from_millis(300);
const MOST_BETWEEN_CHANGES: Duration = Duration::from_secs(5);

/// How much of a [`RepoSnapshot`](crate::RepoSnapshot) a change can make wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stale {
    /// Only the files' states.
    Files,
    Everything,
}

/// Reports changes in one repository until it is dropped.
pub struct RepoWatcher {
    _watcher: RecommendedWatcher,
}

impl GitEngine {
    /// Calls `on_change` from its own thread when the repository's files, index or refs change on
    /// disk, whoever changes them. Changes less than 300 ms apart come as one call, and calls come
    /// further and further apart, up to 5 s, while changes go on.
    pub fn watch(
        &self,
        repo: &Path,
        on_change: impl Fn(Stale) + Send + 'static,
    ) -> Result<RepoWatcher, VcsFailure> {
        let root = canonical(repo);
        let git_dirs = self.git_dirs(repo)?;
        let (changed, changes) = channel();
        let seen_dirs = git_dirs.clone();
        let mut watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let stale =
                    event.map_or(Some(Stale::Everything), |it| stale_after(&it, &seen_dirs));
                if let Some(stale) = stale {
                    let _ = changed.send(stale);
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

/// Calls `on_found` from its own thread when `folder` itself becomes a repository.
pub fn watch_for_repository(
    folder: &Path,
    on_found: impl Fn() + Send + 'static,
) -> Result<RepoWatcher, VcsFailure> {
    let (changed, changes) = channel();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<Event>| {
            let names_git = |path: &PathBuf| path.file_name().is_some_and(|name| name == ".git");
            if event.is_ok_and(|it| !it.kind.is_access() && it.paths.iter().any(names_git)) {
                let _ = changed.send(Stale::Everything);
            }
        },
        Config::default().with_follow_symlinks(false),
    )
    .map_err(cannot_watch)?;
    watcher
        .watch(folder, RecursiveMode::NonRecursive)
        .map_err(cannot_watch)?;
    thread::spawn(move || report(&changes, |_| on_found()));
    Ok(RepoWatcher { _watcher: watcher })
}

fn report(changes: &Receiver<Stale>, on_change: impl Fn(Stale)) {
    while let Ok(mut stale) = changes.recv() {
        let mut pause = LEAST_BETWEEN_CHANGES;
        loop {
            thread::sleep(pause);
            stale = changes.try_iter().fold(stale, Stale::max);
            on_change(stale);
            pause = (pause * 2).min(MOST_BETWEEN_CHANGES);
            stale = match changes.recv_timeout(pause) {
                Ok(next) => next,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            };
        }
    }
}

/// Reading a repository opens its files, so an access can't count as a change.
fn stale_after(event: &Event, git_dirs: &[PathBuf]) -> Option<Stale> {
    if event.kind.is_access() {
        return None;
    }
    if event.paths.is_empty() {
        return Some(Stale::Everything);
    }
    let stale = event.paths.iter().map(|path| stale_with(path, git_dirs));
    stale.max().flatten()
}

fn stale_with(path: &Path, git_dirs: &[PathBuf]) -> Option<Stale> {
    let Some(inside) = git_dirs.iter().find_map(|dir| path.strip_prefix(dir).ok()) else {
        let names_drivers = path.file_name().is_some_and(|name| name == ATTRIBUTES_FILE);
        return Some(if names_drivers {
            Stale::Everything
        } else {
            Stale::Files
        });
    };
    let is_lock = inside.extension().is_some_and(|e| e == "lock");
    let is_store = ["objects", "lfs"]
        .iter()
        .any(|name| inside.starts_with(name));
    if is_lock || is_store {
        None
    } else if inside == Path::new("index") {
        Some(Stale::Files)
    } else {
        Some(Stale::Everything)
    }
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
    fn a_saved_file_makes_only_the_files_stale() {
        let git = [
            PathBuf::from("/main/.git/worktrees/signs"),
            PathBuf::from("/main/.git"),
        ];
        let stale = |path: &str| {
            let event = Event::new(EventKind::Modify(ModifyKind::Any)).add_path(path.into());
            stale_after(&event, &git)
        };
        for path in [
            "/repo/ep01.ass",
            "/repo/package.lock",
            "/main/.git/worktrees/signs/index",
        ] {
            assert_eq!(stale(path), Some(Stale::Files), "{path}");
        }
        for path in [
            "/repo/.gitattributes",
            "/main/.git/worktrees/signs/HEAD",
            "/main/.git/config",
            "/main/.git/refs/heads/objects",
            "/main/.git/logs/refs/stash",
        ] {
            assert_eq!(stale(path), Some(Stale::Everything), "{path}");
        }
        for path in [
            "/main/.git/worktrees/signs/index.lock",
            "/main/.git/objects/ab/cdef",
        ] {
            assert_eq!(stale(path), None, "{path}");
        }
        let read = Event::new(EventKind::Access(AccessKind::Any)).add_path("/repo/a.ass".into());
        assert_eq!(stale_after(&read, &git), None);
    }
}
