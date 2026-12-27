use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use hikari_theme::{Colour, Roles};
use hikari_vcs::{FileStatus, FileStatusKind, GitEngine, RepoStatus, in_repo};

/// Git working-tree decoration for a file or aggregated ancestor folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum GitDecoration {
    Ignored,
    Untracked,
    Added,
    Renamed,
    Modified,
    Deleted,
    Conflicted,
}

impl GitDecoration {
    pub const fn badge(self) -> Option<&'static str> {
        match self {
            Self::Untracked => Some("U"),
            Self::Added => Some("A"),
            Self::Modified => Some("M"),
            Self::Deleted => Some("D"),
            Self::Renamed => Some("R"),
            Self::Conflicted => Some("!"),
            Self::Ignored => None,
        }
    }

    pub const fn colour(self, roles: &Roles) -> Colour {
        match self {
            Self::Untracked | Self::Added => roles.success(),
            Self::Modified => roles.warning(),
            Self::Deleted | Self::Conflicted => roles.danger(),
            Self::Renamed => roles.accent(),
            Self::Ignored => roles.muted(),
        }
    }
}

/// Resolved Git decoration for one visible Explorer row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowGitDecoration {
    File(GitDecoration),
    FolderDot(GitDecoration),
    Ignored,
}

/// Per-path Git status decorations and propagated folder indicators for one Explorer root.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ExplorerGitMap {
    root: PathBuf,
    files: HashMap<PathBuf, GitDecoration>,
    folder_changes: HashMap<PathBuf, GitDecoration>,
    ignored_folders: BTreeSet<PathBuf>,
}

impl ExplorerGitMap {
    /// Builds a decoration map from a `git status --porcelain=v2` snapshot anchored at `folder`.
    pub fn from_repo_status(folder: &Path, prefix: &str, status: &RepoStatus) -> Self {
        let root = clean_path(folder);
        let mut map = Self {
            root: root.clone(),
            files: HashMap::new(),
            folder_changes: HashMap::new(),
            ignored_folders: BTreeSet::new(),
        };
        for entry in &status.entries {
            let raw_path = entry.path.as_str();
            let is_ignored_dir = entry.kind == FileStatusKind::Ignored && raw_path.ends_with('/');
            let rel = if prefix.is_empty() {
                raw_path
            } else if let Some(stripped) = raw_path.strip_prefix(prefix) {
                stripped
            } else {
                continue;
            };
            let trimmed = rel.trim_end_matches('/');
            if trimmed.is_empty() {
                if is_ignored_dir {
                    map.ignored_folders.insert(root.clone());
                }
                continue;
            }
            let full = clean_path(&in_repo(&root, trimmed));
            let decoration = classify_status(entry);
            if decoration == GitDecoration::Ignored {
                if is_ignored_dir {
                    map.ignored_folders.insert(full);
                } else {
                    map.files.entry(full).or_insert(GitDecoration::Ignored);
                }
                continue;
            }
            map.files
                .entry(full.clone())
                .and_modify(|existing| {
                    if decoration > *existing {
                        *existing = decoration;
                    }
                })
                .or_insert(decoration);
            for ancestor in full.ancestors().skip(1) {
                if ancestor == root || !ancestor.starts_with(&root) {
                    break;
                }
                map.folder_changes
                    .entry(ancestor.to_path_buf())
                    .and_modify(|existing| {
                        if decoration > *existing {
                            *existing = decoration;
                        }
                    })
                    .or_insert(decoration);
            }
        }
        map
    }

    /// Queries Git status for `folder` using an untrusted read-only engine; returns `None` outside a Git repo.
    pub fn query_folder(folder: &Path) -> Option<Self> {
        if folder.as_os_str().is_empty() || !folder.is_dir() {
            return None;
        }
        let engine = GitEngine::new();
        let (prefix, status) = engine.status_with_ignored(folder).ok()?;
        Some(Self::from_repo_status(folder, &prefix, &status))
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.folder_changes.is_empty() && self.ignored_folders.is_empty()
    }

    /// Returns the Git decoration for `path` (file badge/tint, folder dot, or ignored muted state).
    pub fn decoration_for(&self, path: &Path, is_folder: bool) -> Option<RowGitDecoration> {
        if self.is_empty() {
            return None;
        }
        if is_folder {
            if self.is_under_ignored_folder(path, true) {
                return Some(RowGitDecoration::Ignored);
            }
            if let Some(&dec) = self.folder_changes.get(path) {
                return Some(RowGitDecoration::FolderDot(dec));
            }
            return None;
        }
        if let Some(&dec) = self.files.get(path) {
            return Some(if dec == GitDecoration::Ignored {
                RowGitDecoration::Ignored
            } else {
                RowGitDecoration::File(dec)
            });
        }
        if self.is_under_ignored_folder(path, false) {
            return Some(RowGitDecoration::Ignored);
        }
        None
    }

    fn is_under_ignored_folder(&self, path: &Path, include_self: bool) -> bool {
        if self.ignored_folders.is_empty() {
            return false;
        }
        let skip = usize::from(!include_self);
        for ancestor in path.ancestors().skip(skip) {
            if self.ignored_folders.contains(ancestor) {
                return true;
            }
            if ancestor == self.root || !ancestor.starts_with(&self.root) {
                break;
            }
        }
        false
    }
}

fn classify_status(entry: &FileStatus) -> GitDecoration {
    match entry.kind {
        FileStatusKind::Unmerged => GitDecoration::Conflicted,
        FileStatusKind::Untracked => GitDecoration::Untracked,
        FileStatusKind::Ignored => GitDecoration::Ignored,
        FileStatusKind::Renamed | FileStatusKind::Copied => match entry.worktree_status {
            'D' => GitDecoration::Deleted,
            'M' => GitDecoration::Modified,
            _ => GitDecoration::Renamed,
        },
        FileStatusKind::Ordinary => {
            if entry.worktree_status == 'D' || entry.index_status == 'D' {
                GitDecoration::Deleted
            } else if entry.worktree_status == 'M' || entry.index_status == 'M' {
                GitDecoration::Modified
            } else if entry.index_status == 'A' {
                GitDecoration::Added
            } else if entry.index_status == 'R' || entry.index_status == 'C' {
                GitDecoration::Renamed
            } else {
                GitDecoration::Modified
            }
        }
    }
}

fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        if !matches!(comp, std::path::Component::CurDir) {
            out.push(comp);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hikari_vcs::parse_porcelain_v2_z;

    use super::{ExplorerGitMap, GitDecoration, RowGitDecoration};

    #[test]
    fn maps_porcelain_v2_entries_folder_priority_and_ignored_descendants() {
        let raw = concat!(
            "1 .M N... 100644 100644 100644 aaa bbb sub/ep01.ass\0",
            "1 A. N... 100644 100644 100644 aaa bbb sub/ep02.ass\0",
            "1 D. N... 100644 100644 100644 aaa bbb removed.ass\0",
            "2 R. N... 100644 100644 100644 aaa bbb R100 moved/new.ass\0moved/old.ass\0",
            "u UU N... 100644 100644 100644 100644 aaa bbb ccc conflicts/clash.ass\0",
            "? conflicts/untracked.ass\0",
            "? fresh.ass\0",
            "! build/\0",
            "! notes.tmp\0",
        );
        let status = parse_porcelain_v2_z(raw.as_bytes());
        let root = PathBuf::from("/proj");
        let map = ExplorerGitMap::from_repo_status(&root, "", &status);

        assert_eq!(
            map.decoration_for(&root.join("sub/ep01.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Modified))
        );
        assert_eq!(
            map.decoration_for(&root.join("sub/ep02.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Added))
        );
        assert_eq!(
            map.decoration_for(&root.join("removed.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Deleted))
        );
        assert_eq!(
            map.decoration_for(&root.join("moved/new.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Renamed))
        );
        assert_eq!(
            map.decoration_for(&root.join("conflicts/clash.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Conflicted))
        );
        assert_eq!(
            map.decoration_for(&root.join("fresh.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Untracked))
        );
        assert_eq!(
            map.decoration_for(&root.join("notes.tmp"), false),
            Some(RowGitDecoration::Ignored)
        );

        assert_eq!(
            map.decoration_for(&root.join("sub"), true),
            Some(RowGitDecoration::FolderDot(GitDecoration::Modified))
        );
        assert_eq!(
            map.decoration_for(&root.join("conflicts"), true),
            Some(RowGitDecoration::FolderDot(GitDecoration::Conflicted))
        );
        assert_eq!(
            map.decoration_for(&root.join("moved"), true),
            Some(RowGitDecoration::FolderDot(GitDecoration::Renamed))
        );
        assert_eq!(
            map.decoration_for(&root.join("build"), true),
            Some(RowGitDecoration::Ignored)
        );
        assert_eq!(
            map.decoration_for(&root.join("build/out.mkv"), false),
            Some(RowGitDecoration::Ignored)
        );

        let sub_root = PathBuf::from("/proj/sub");
        let prefixed = ExplorerGitMap::from_repo_status(&sub_root, "sub/", &status);
        assert_eq!(
            prefixed.decoration_for(&sub_root.join("ep01.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Modified))
        );
        assert_eq!(
            prefixed.decoration_for(&sub_root.join("fresh.ass"), false),
            None
        );

        let ignored_root = PathBuf::from("/proj/build");
        let ignored_prefixed = ExplorerGitMap::from_repo_status(&ignored_root, "build/", &status);
        assert_eq!(
            ignored_prefixed.decoration_for(&ignored_root.join("out.mkv"), false),
            Some(RowGitDecoration::Ignored)
        );
        assert_eq!(
            ignored_prefixed.decoration_for(&ignored_root.join("nested"), true),
            Some(RowGitDecoration::Ignored)
        );
    }
}
