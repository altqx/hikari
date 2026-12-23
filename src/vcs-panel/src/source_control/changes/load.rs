use std::path::PathBuf;
use std::sync::Arc;

use hikari_vcs::{
    AssDiff, Compared, FileChange, FileVersion, GitEngine, TextHunk, VcsFailure, decode_text_bytes,
    diff_ass, diff_text,
};

use super::super::service::Repository;

/// A file's two sides to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct ShownFile {
    pub root: PathBuf,
    pub path: String,
    pub old_path: Option<String>,
    pub compared: Compared,
}

pub(super) struct Loaded {
    pub change: Arc<FileChange>,
    /// `None` for a file that only shows as text.
    pub lines: Option<AssDiff>,
    pub hunks: Vec<TextHunk>,
    pub old_text: Vec<String>,
    pub new_text: Vec<String>,
}

impl ShownFile {
    pub fn of_change(repo: &Repository, path: &str, compared: Compared) -> Self {
        let entries = repo.snapshot.iter().flat_map(|it| &it.status.entries);
        let was_at = entries
            .filter(|_| compared == Compared::Staged)
            .find(|entry| entry.path == path)
            .and_then(|entry| entry.orig_path.clone());
        Self {
            root: repo.root.clone(),
            path: path.to_owned(),
            old_path: was_at,
            compared,
        }
    }

    pub fn load(&self, git: &GitEngine) -> Result<Loaded, VcsFailure> {
        let old_path = self.old_path.as_deref();
        let change = git.file_change(&self.root, &self.path, old_path, self.compared.clone())?;
        let (old, new) = (text_of(&change.old), text_of(&change.new));
        let hunks = diff_text(old, new);
        let name = self.path.to_lowercase();
        let is_subtitles = [".ass", ".ssa"].iter().any(|end| name.ends_with(end));
        // MUST KILL: `diff_ass` doesn't show every change, such as one in UTF-16 or to a comment.
        let lines = is_subtitles
            .then(|| diff_ass(old, new))
            .filter(|diff| diff.has_changes() || hunks.is_empty());
        Ok(Loaded {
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

/// The lines of [`hikari_vcs::text_lines`] as they are shown.
fn shown_lines(file: &[u8]) -> Vec<String> {
    let text =
        decode_text_bytes(file).unwrap_or_else(|| String::from_utf8_lossy(file).into_owned());
    let lines = text.split_inclusive('\n');
    lines
        .map(|line| line.trim_end_matches(['\n', '\r']).to_owned())
        .collect()
}
