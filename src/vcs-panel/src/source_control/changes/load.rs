use std::path::PathBuf;
use std::sync::Arc;

use hikari_vcs::{
    AssDiff, Compared, FileChange, FileVersion, GitEngine, HssChanges, LinePlaces, TextHunk,
    VcsFailure, decode_text_bytes, diff_ass, diff_text,
};

use super::super::service::Repository;

/// A file's two sides to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShownFile {
    pub root: PathBuf,
    pub path: String,
    pub old_path: Option<String>,
    pub compared: Compared,
    /// The commit is a stash.
    pub is_stashed: bool,
}

pub(in super::super) enum LineChanges {
    Ass(AssDiff),
    Hss(HssChanges),
}

impl LineChanges {
    pub fn between(old: &[u8], new: &[u8], path: &str) -> Option<Self> {
        let path = path.to_lowercase();
        if path.ends_with(".hss") {
            return HssChanges::new(old, new).map(Self::Hss);
        }
        let is_ass = path.ends_with(".ass") || path.ends_with(".ssa");
        is_ass.then(|| Self::Ass(diff_ass(old, new)))
    }

    pub fn shown(&self) -> &AssDiff {
        match self {
            Self::Ass(diff) => diff,
            Self::Hss(changes) => &changes.shown,
        }
    }
}

pub(super) struct Loaded {
    pub change: Arc<FileChange>,
    /// `None` for a file that only shows as text.
    pub lines: Option<LineChanges>,
    pub hunks: Vec<TextHunk>,
    pub old_text: Vec<String>,
    pub new_text: Vec<String>,
    /// Where the Lines are on each side, when comments can go on them.
    pub places: Option<[LinePlaces; 2]>,
}

impl ShownFile {
    pub fn of_change(repo: &Repository, path: &str, compared: Compared) -> Self {
        let is_staged = compared == Compared::Staged;
        let was_at = repo.staged_from(path).filter(|_| is_staged);
        Self {
            root: repo.root.clone(),
            path: path.to_owned(),
            old_path: was_at.map(str::to_owned),
            compared,
            is_stashed: false,
        }
    }

    pub(super) fn load(&self, git: &GitEngine) -> Result<Loaded, VcsFailure> {
        let old_path = self.old_path.as_deref();
        let change = git.file_change(&self.root, &self.path, old_path, self.compared.clone())?;
        let (old, new) = (text_of(&change.old), text_of(&change.new));
        let hunks = diff_text(old, new);
        // MUST KILL: `diff_ass` doesn't show every change, such as one in UTF-16 or to a comment.
        let lines = LineChanges::between(old, new, &self.path)
            .filter(|lines| lines.shown().has_changes() || hunks.is_empty())
            .filter(|_| self.compared != Compared::Unmerged);
        let can_comment = matches!(self.compared, Compared::Between { .. });
        let was_at = old_path.unwrap_or(&self.path);
        Ok(Loaded {
            places: (can_comment && lines.is_some()).then(|| {
                [
                    LinePlaces::read(old, was_at),
                    LinePlaces::read(new, &self.path),
                ]
            }),
            lines,
            hunks,
            old_text: shown_lines(old),
            new_text: shown_lines(new),
            change: Arc::new(change),
        })
    }
}

fn text_of(version: &FileVersion) -> &[u8] {
    match version {
        FileVersion::Text(text) => text,
        FileVersion::Missing | FileVersion::Binary { .. } | FileVersion::TooLarge { .. } => b"",
    }
}

fn shown_lines(file: &[u8]) -> Vec<String> {
    let text =
        decode_text_bytes(file).unwrap_or_else(|| String::from_utf8_lossy(file).into_owned());
    let lines = text.split_inclusive('\n');
    lines
        .map(|line| line.trim_end_matches(['\n', '\r']).to_owned())
        .collect()
}
