use std::path::Path;

use crate::engine::GitEngine;
use crate::error::VcsFailure;
use crate::guards::RunningWrite;

/// Whether the changes that were staged when they went into a stash are staged again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StagedAgain {
    Yes,
    No,
}

/// What became of the changes [`GitEngine::with_changes_stashed`] put away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StashedWork {
    Nothing,
    PutBack(StagedAgain),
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
        let _unfinished = RunningWrite::begin(repo);
        let (stashed, stash) = self.stash_changes(repo, message);
        let result = stashed.and_then(|()| work(self));
        let Some(commit) = stash else {
            return (result, StashedWork::Nothing);
        };
        let put_back = self.not_cancelled().pop_stash(repo, &commit);
        (
            result,
            put_back.map_or_else(StashedWork::StillStashed, StashedWork::PutBack),
        )
    }

    /// The new stash, which can be there even when the push failed or was cancelled halfway.
    fn stash_changes(
        &self,
        repo: &Path,
        message: &str,
    ) -> (Result<(), VcsFailure>, Option<String>) {
        let newest = || -> Result<Option<String>, VcsFailure> {
            let stashes = self.not_cancelled().stashes(repo)?;
            Ok(stashes.into_iter().next().map(|stash| stash.commit))
        };
        let before = match newest() {
            Ok(before) => before,
            Err(failure) => return (Err(failure), None),
        };
        let pushed = self.stash_push(repo, Some(message), false);
        match newest() {
            Ok(after) => (pushed, after.filter(|after| before.as_ref() != Some(after))),
            Err(failure) => (pushed.and(Err(failure)), None),
        }
    }

    fn pop_stash(&self, repo: &Path, commit: &str) -> Result<StagedAgain, VcsFailure> {
        let stashes = self.stashes(repo)?;
        match stashes.iter().find(|stash| stash.commit == commit) {
            Some(stash) => self.stash_apply(repo, stash.index, true),
            None => Ok(StagedAgain::Yes),
        }
    }
}
