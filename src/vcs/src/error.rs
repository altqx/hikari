use serde::{Deserialize, Serialize};

/// Categorized failure from Git CLI or VCS operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VcsProblem {
    NoGit,
    GitTooOld,
    TimedOut,
    Cancelled,
    NoRepository,
    UnsafeRepository,
    Untrusted,
    NoRef,
    NoFile,
    TooLarge,
    NotText,
    Conflict,
    /// The repository's index lock is taken, or was left behind.
    Locked,
    /// A file isn't as the user saw it any more.
    ChangedMeanwhile,
    /// A change can only be staged or discarded as a whole.
    NotInParts,
    SignInNeeded,
    Failed,
}

/// Structured error returned by [`crate::VcsPort`] and [`crate::GitEngine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcsFailure {
    pub problem: VcsProblem,
    pub message: String,
}

impl VcsFailure {
    pub fn new(problem: VcsProblem, message: impl Into<String>) -> Self {
        Self {
            problem,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for VcsFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for VcsFailure {}
