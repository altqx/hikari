use std::path::Path;

use crate::engine::GitEngine;
use crate::error::VcsFailure;

/// What became of the changes [`GitEngine::with_changes_stashed`] put away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StashedWork {
    Nothing,
    PutBack,
    /// They wait in the newest stash: they conflict, or the work left a merge open.
    StillStashed(VcsFailure),
}

impl GitEngine {
    /// Runs `work` with the uncommitted changes put away, then puts them back, also when `work`
    /// failed or was cancelled.
    pub fn with_changes_stashed(
        &self,
        repo: &Path,
        message: &str,
        work: impl FnOnce(&Self) -> Result<(), VcsFailure>,
    ) -> (Result<(), VcsFailure>, StashedWork) {
        let stash = match self.stash_changes(repo, message) {
            Ok(stash) => stash,
            Err(failure) => return (Err(failure), StashedWork::Nothing),
        };
        let result = work(self);
        let Some(commit) = stash else {
            return (result, StashedWork::Nothing);
        };
        let put_back = self.not_cancelled().pop_stash(repo, &commit);
        (
            result,
            put_back.map_or_else(StashedWork::StillStashed, |()| StashedWork::PutBack),
        )
    }

    fn stash_changes(&self, repo: &Path, message: &str) -> Result<Option<String>, VcsFailure> {
        let newest = || -> Result<Option<String>, VcsFailure> {
            let stashes = self.not_cancelled().stashes(repo)?;
            Ok(stashes.into_iter().next().map(|stash| stash.commit))
        };
        let before = newest()?;
        self.stash_push(repo, Some(message), false)?;
        Ok(newest()?.filter(|after| before.as_ref() != Some(after)))
    }

    fn pop_stash(&self, repo: &Path, commit: &str) -> Result<(), VcsFailure> {
        let stashes = self.stashes(repo)?;
        match stashes.iter().find(|stash| stash.commit == commit) {
            Some(stash) => self.stash_apply(repo, stash.index, true),
            None => Ok(()),
        }
    }
}
