#![forbid(unsafe_code)]

pub mod api;
pub mod askpass;
pub mod engine;
pub mod env;
pub mod error;
pub mod porcelain;
pub mod runner;
pub mod types;

pub use api::{
    VcsApiCaller, VcsApiDocumentHost, VcsApiError, VcsApiHost, VcsApiProjectHost, VcsApiResult,
    handle_vcs_refs, handle_vcs_show, is_valid_api_ref,
};
pub use askpass::{AskpassBridge, AskpassPrompt, askpass_client_exchange};
pub use engine::{GitEngine, discover_repositories};
pub use env::{
    MIN_GIT_VERSION, clean_untrusted_env, find_git_executable, guarded_untrusted_args,
    parse_git_version,
};
pub use error::{VcsFailure, VcsProblem};
pub use porcelain::{decode_text_bytes, parse_porcelain_v2_z};
pub use runner::{GitCommandOutput, RunOptions, run_git_command};
pub use types::{
    BranchStatus, FileStatus, FileStatusKind, GitLimits, GitVersion, IndexStages, RemoteInfo,
    RepoLocation, RepoStatus, StashEntry, TrustMode, VcsCommit, VcsFile, VcsPort, VcsRef, VcsRefs,
};
