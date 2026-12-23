use std::path::{Path, PathBuf};
use std::{env, fs};

use gpui::{Task, WeakEntity};
use hikari_document::DocumentId;
use hikari_vcs::{GitEngine, RepoLocation};

use super::changes::ChangesView;

const DEEPEST_REPOSITORY: usize = 6;

/// A document open in a tab, and its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub document: DocumentId,
    pub path: PathBuf,
}

/// A repository found by walking up from a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Around {
    pub location: RepoLocation,
    /// It holds the home folder or a whole drive, so it opens only when the user asks.
    pub is_too_wide: bool,
}

/// What a folder's path leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct KnownFolder {
    pub real: PathBuf,
    pub around: Option<Around>,
}

impl KnownFolder {
    pub fn read(folder: &Path) -> Self {
        let real = real_path(folder);
        Self {
            around: repository_around(&real),
            real,
        }
    }
}

/// The repositories of a Project folder.
#[derive(Default)]
pub(super) struct Found {
    pub folder: PathBuf,
    pub inside: Vec<RepoLocation>,
    pub around: Option<Around>,
}

impl Found {
    pub fn read(engine: &GitEngine, project: &Path) -> Self {
        let folder = real_path(project);
        if is_too_wide(&folder) {
            return Self {
                around: repository_around(&folder),
                inside: Vec::new(),
                folder,
            };
        }
        let inside = engine.find_repositories(&folder, DEEPEST_REPOSITORY);
        let is_repository = inside.first().is_some_and(|first| first.root == folder);
        let parent = folder.parent().filter(|_| !is_repository);
        Self {
            around: parent.and_then(repository_around),
            inside,
            folder,
        }
    }
}

/// What one shell window has open.
pub(super) struct Place {
    pub project: Option<PathBuf>,
    pub found: Option<Found>,
    pub tabs: Vec<Tab>,
    pub current: Option<DocumentId>,
    pub picked: Option<PathBuf>,
    /// The roots of its open repositories.
    pub roots: Vec<PathBuf>,
    pub search: Task<()>,
    pub changes: Option<WeakEntity<ChangesView>>,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            project: None,
            found: None,
            tabs: Vec::new(),
            current: None,
            picked: None,
            roots: Vec::new(),
            search: Task::ready(()),
            changes: None,
        }
    }
}

impl Place {
    pub fn is_empty(&self) -> bool {
        self.project.is_none() && self.tabs.is_empty()
    }

    pub fn current_tab(&self) -> Option<&Tab> {
        self.tabs
            .iter()
            .find(|tab| Some(tab.document) == self.current)
    }
}

/// `fs::canonicalize` gives `\\?\` paths on Windows, which Git doesn't take as a working folder.
pub(super) fn real_path(path: &Path) -> PathBuf {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !cfg!(windows) {
        return real;
    }
    let text = real.to_string_lossy();
    match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => PathBuf::from(format!(r"\\{share}")),
        (None, Some(local)) => PathBuf::from(local),
        (None, None) => real,
    }
}

fn repository_around(folder: &Path) -> Option<Around> {
    folder.ancestors().find_map(|folder| {
        let meta = fs::symlink_metadata(folder.join(".git")).ok()?;
        Some(Around {
            is_too_wide: is_too_wide(folder),
            location: RepoLocation {
                root: folder.to_path_buf(),
                is_submodule: meta.is_file(),
            },
        })
    })
}

pub(super) fn is_too_wide(folder: &Path) -> bool {
    let home = env::home_dir().map(|home| real_path(&home));
    holds_a_home_or_drive(folder, home.as_deref())
}

fn holds_a_home_or_drive(folder: &Path, home: Option<&Path>) -> bool {
    folder.parent().is_none() || home.is_some_and(|home| home.starts_with(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_that_holds_a_home_or_a_drive_is_too_wide() {
        let home = Path::new("/home/ana");
        for (folder, is_wide) in [
            ("/", true),
            ("/home", true),
            ("/home/ana", true),
            ("/home/ana/subs", false),
            ("/home/an", false),
            ("/srv/subs", false),
        ] {
            let seen = holds_a_home_or_drive(Path::new(folder), Some(home));
            assert_eq!(seen, is_wide, "{folder}");
        }
    }
}
