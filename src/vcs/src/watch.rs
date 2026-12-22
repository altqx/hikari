use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use notify::event::{EventKind, ModifyKind};
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::drivers::ATTRIBUTES_FILE;
use crate::engine::{GitEngine, check_output, in_repo, subfolders, svec};
use crate::error::{VcsFailure, VcsProblem};

const LEAST_BETWEEN_CHANGES: Duration = Duration::from_millis(300);
const MOST_BETWEEN_CHANGES: Duration = Duration::from_secs(5);
const GIT_STORES: [&str; 2] = ["objects", "lfs"];

/// How much of a [`RepoSnapshot`](crate::RepoSnapshot) a change can make wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stale {
    /// Only the files' states.
    Files,
    Everything,
}

/// Reports changes in one repository until it is dropped.
pub struct RepoWatcher {
    _watching: Arc<Watching>,
}

struct Watching {
    watcher: Mutex<RecommendedWatcher>,
    changed: Sender<Change>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Change {
    stale: Stale,
    has_new_folder: bool,
}

impl Change {
    const UNKNOWN: Self = Self {
        stale: Stale::Everything,
        has_new_folder: true,
    };

    fn and(self, other: Self) -> Self {
        Self {
            stale: self.stale.max(other.stale),
            has_new_folder: self.has_new_folder || other.has_new_folder,
        }
    }
}

/// The folders whose changes matter to one repository.
#[derive(Clone)]
struct Scope {
    root: PathBuf,
    git_dirs: Vec<PathBuf>,
    ignored: HashSet<PathBuf>,
}

impl GitEngine {
    /// Calls `on_change` from its own thread when the repository's files, index or refs change on
    /// disk, whoever changes them. Changes less than 300 ms apart come as one call, and calls come
    /// further and further apart, up to 5 s, while changes go on. Ignored folders don't count.
    pub fn watch(
        &self,
        repo: &Path,
        on_change: impl Fn(Stale) + Send + 'static,
    ) -> Result<RepoWatcher, VcsFailure> {
        let mut scope = Scope {
            root: canonical(repo),
            git_dirs: self.git_dirs(repo)?,
            ignored: HashSet::new(),
        };
        scope.ignored = self.all_ignored_folders(&scope.root).unwrap_or_default();
        let (changed, changes) = channel();
        let watcher = Mutex::new(scope.watch(changed.clone())?);
        let watching = Arc::new(Watching { watcher, changed });
        let watched = Arc::downgrade(&watching);
        let engine = self.clone();
        thread::spawn(move || {
            report(&changes, |mut change| {
                if let Some(watching) = watched.upgrade()
                    && engine.follow_folders(&watching, &mut scope, change)
                {
                    change.stale = Stale::Everything;
                }
                on_change(change.stale);
            });
        });
        Ok(RepoWatcher {
            _watching: watching,
        })
    }

    /// Whether the watched folders changed. What happened in between may have gone unseen then.
    fn follow_folders(&self, watching: &Watching, scope: &mut Scope, change: Change) -> bool {
        if !change.has_new_folder && change.stale != Stale::Everything {
            return false;
        }
        let Ok(ignored) = self.all_ignored_folders(&scope.root) else {
            return false;
        };
        if !change.has_new_folder && ignored == scope.ignored {
            return false;
        }
        let next = Scope {
            ignored,
            ..scope.clone()
        };
        let Ok(watcher) = next.watch(watching.changed.clone()) else {
            return false;
        };
        *watching
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = watcher;
        *scope = next;
        true
    }

    fn all_ignored_folders(&self, repo: &Path) -> Result<HashSet<PathBuf>, VcsFailure> {
        let args = svec(&[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        check_output(&out, repo)?;
        let folders: Vec<PathBuf> = String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter_map(|name| name.strip_suffix('/'))
            .map(|name| in_repo(repo, name))
            .collect();
        // Git also lists a folder that isn't ignored itself when all its files are.
        Ok(self.ignored_folders(repo, &folders))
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
    let seen = changed.clone();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<Event>| {
            let names_git = |path: &PathBuf| path.file_name().is_some_and(|name| name == ".git");
            if event.is_ok_and(|it| !it.kind.is_access() && it.paths.iter().any(names_git)) {
                let _ = seen.send(Change::UNKNOWN);
            }
        },
        Config::default().with_follow_symlinks(false),
    )
    .map_err(cannot_watch)?;
    watcher
        .watch(folder, RecursiveMode::NonRecursive)
        .map_err(cannot_watch)?;
    thread::spawn(move || report(&changes, |_| on_found()));
    let watcher = Mutex::new(watcher);
    Ok(RepoWatcher {
        _watching: Arc::new(Watching { watcher, changed }),
    })
}

impl Scope {
    fn watch(&self, changed: Sender<Change>) -> Result<RecommendedWatcher, VcsFailure> {
        let scope = self.clone();
        let mut watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let change = event.map_or(Some(Change::UNKNOWN), |it| scope.change_after(&it));
                if let Some(change) = change {
                    let _ = changed.send(change);
                }
            },
            // A link in the repository could lead to the whole disk.
            Config::default().with_follow_symlinks(false),
        )
        .map_err(cannot_watch)?;
        // inotify needs a watch for every folder, and the user has a limited number of them.
        let (folders, mode) = if cfg!(target_os = "linux") {
            (self.folders(), RecursiveMode::NonRecursive)
        } else {
            let outside = self
                .git_dirs
                .iter()
                .filter(|it| !it.starts_with(&self.root));
            let roots = [&self.root].into_iter().chain(outside).cloned();
            (roots.collect(), RecursiveMode::Recursive)
        };
        for folder in folders {
            if let Err(e) = watcher.watch(&folder, mode)
                && folder.exists()
            {
                return Err(cannot_watch(e));
            }
        }
        Ok(watcher)
    }

    fn folders(&self) -> HashSet<PathBuf> {
        let mut found = HashSet::new();
        let mut waiting = self.git_dirs.clone();
        waiting.push(self.root.clone());
        while let Some(folder) = waiting.pop() {
            let inside = subfolders(&folder);
            waiting.extend(
                inside
                    .into_iter()
                    .filter(|it| !self.ignored.contains(it) && !is_git_store(it)),
            );
            let nested_git_dir = folder.join(".git");
            if is_real_folder(&nested_git_dir) {
                found.insert(nested_git_dir);
            }
            found.insert(folder);
        }
        found
    }

    /// Reading a repository opens its files, so an access can't count as a change.
    fn change_after(&self, event: &Event) -> Option<Change> {
        if event.kind.is_access() {
            return None;
        }
        if event.paths.is_empty() {
            return Some(Change::UNKNOWN);
        }
        let brings_paths = matches!(
            event.kind,
            EventKind::Any
                | EventKind::Create(_)
                | EventKind::Modify(ModifyKind::Any | ModifyKind::Name(_))
        );
        let changes = event.paths.iter().filter_map(|path| {
            Some(Change {
                stale: self.stale_with(path)?,
                has_new_folder: brings_paths && is_real_folder(path),
            })
        });
        changes.reduce(Change::and)
    }

    fn stale_with(&self, path: &Path) -> Option<Stale> {
        let in_git = self
            .git_dirs
            .iter()
            .find_map(|it| path.strip_prefix(it).ok());
        let Some(inside) = in_git else {
            let is_ignored = path.ancestors().any(|it| self.ignored.contains(it));
            let has_rules = [ATTRIBUTES_FILE, ".gitignore"]
                .iter()
                .any(|name| path.file_name().is_some_and(|it| it == *name));
            return match (is_ignored, has_rules) {
                (true, _) => None,
                (false, true) => Some(Stale::Everything),
                (false, false) => Some(Stale::Files),
            };
        };
        let is_lock = inside.extension().is_some_and(|e| e == "lock");
        let is_store = GIT_STORES.iter().any(|name| inside.starts_with(name));
        if is_lock || is_store {
            None
        } else if inside == Path::new("index") {
            Some(Stale::Files)
        } else {
            Some(Stale::Everything)
        }
    }
}

/// A branch can be called `objects` too, but no folder of branches holds a `HEAD`.
fn is_git_store(folder: &Path) -> bool {
    let has_store_name = GIT_STORES
        .iter()
        .any(|name| folder.file_name().is_some_and(|it| it == *name));
    has_store_name && folder.with_file_name("HEAD").is_file()
}

fn is_real_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|it| it.is_dir())
}

fn report(changes: &Receiver<Change>, mut on_change: impl FnMut(Change)) {
    while let Ok(mut change) = changes.recv() {
        let mut pause = LEAST_BETWEEN_CHANGES;
        loop {
            thread::sleep(pause);
            change = changes.try_iter().fold(change, Change::and);
            on_change(change);
            pause = (pause * 2).min(MOST_BETWEEN_CHANGES);
            change = match changes.recv_timeout(pause) {
                Ok(next) => next,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            };
        }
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
    use crate::types::TrustMode;
    use notify::event::{AccessKind, CreateKind};
    use std::fs;

    #[test]
    fn a_saved_file_makes_only_the_files_stale() {
        let scope = Scope {
            root: PathBuf::from("/repo"),
            git_dirs: vec![
                PathBuf::from("/main/.git/worktrees/signs"),
                PathBuf::from("/main/.git"),
            ],
            ignored: HashSet::new(),
        };
        let stale = |path: &str| {
            let event = Event::new(EventKind::Modify(ModifyKind::Any)).add_path(path.into());
            scope.change_after(&event).map(|it| it.stale)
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
        assert_eq!(scope.change_after(&read), None);
    }

    #[test]
    fn ignored_folders_and_git_stores_are_left_out() {
        let root = std::env::temp_dir().join(format!("hikari-vcs-watch-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let root = canonical(&root);
        let mut engine = GitEngine::new();
        engine.set_trust(TrustMode::Trusted);
        engine.init(&root, "main").unwrap();
        for folder in [
            "out/video/deep",
            "season/out/deep",
            "season/previews",
            ".git/refs/heads/objects",
        ] {
            fs::create_dir_all(in_repo(&root, folder)).unwrap();
        }
        for (file, text) in [
            (".gitignore", "out/\n*.tmp\n"),
            ("out/video/deep/a.ass", ""),
            ("season/out/deep/a.ass", ""),
            ("season/previews/a.tmp", ""),
        ] {
            fs::write(in_repo(&root, file), text).unwrap();
        }
        let mut scope = Scope {
            root: root.clone(),
            git_dirs: engine.git_dirs(&root).unwrap(),
            ignored: engine.all_ignored_folders(&root).unwrap(),
        };
        let watched = scope.folders();
        let change = |scope: &Scope, name: &str| {
            let kind = EventKind::Create(CreateKind::Any);
            scope.change_after(&Event::new(kind).add_path(in_repo(&root, name)))
        };
        let in_ignored = change(&scope, "out/video/deep/b.ass");
        let in_season = change(&scope, "season/previews/b.ass").map(|it| it.has_new_folder);
        scope.ignored.clear();
        let new_folder = change(&scope, "season/out").map(|it| it.has_new_folder);
        fs::remove_dir_all(&root).unwrap();

        for (name, is_watched) in [
            ("season", true),
            ("season/previews", true),
            (".git", true),
            (".git/refs/heads/objects", true),
            (".git/objects", false),
            ("out", false),
            ("season/out", false),
            ("season/out/deep", false),
        ] {
            assert_eq!(
                watched.contains(&in_repo(&root, name)),
                is_watched,
                "{name}"
            );
        }
        assert_eq!(in_ignored, None);
        assert_eq!(in_season, Some(false));
        assert_eq!(new_folder, Some(true));
    }
}
