#![forbid(unsafe_code)]

pub mod address;
mod ai_review;
pub mod api;
pub mod askpass;
pub mod ass_diff;
pub mod ass_merge;
mod ass_rows;
pub mod attributes;
mod committer;
pub mod drivers;
pub mod engine;
pub mod env;
pub mod error;
pub mod file_change;
mod file_merge;
pub mod guards;
pub mod history;
pub mod hosts;
mod hss_changes;
pub mod line_places;
pub mod porcelain;
pub mod progress;
pub mod prompts;
pub mod pull_request;
pub mod row_marks;
mod runner;
pub mod session;
pub mod side_bar;
pub mod snapshot;
pub mod stash;
pub mod suggested;
pub mod summary;
pub mod sync;
pub mod text_diff;
pub mod types;
pub mod watch;
mod work;

pub use address::{clone_folder_name, is_folder_name, without_credentials};
pub use ai_review::{ReviewComment, ReviewedChanges, WrittenReview};
pub use api::{
    VcsApiCaller, VcsApiDocumentHost, VcsApiError, VcsApiHost, VcsApiProjectHost, VcsApiResult,
    handle_vcs_refs, handle_vcs_show, is_valid_api_ref,
};
pub use askpass::{AskpassBridge, askpass_client_exchange, run_as_git_helper};
pub use ass_diff::{
    AssDiff, AssLineSnapshot, ChangeKind, LineDiffKind, LineDiffRow, LineField, PropertyDiff,
    StyleDiff, StyleFieldDiff, TextDiffKind, TextDiffSpan, apply_rows, diff_ass, diff_ass_text,
    diff_lines_q875, revert_rows, tokenize_ass_text,
};
pub use ass_merge::{
    AssMergeResult, ConflictResolution, HeaderConflict, HeaderResolution, LineConflict,
    merge_ass_three_way,
};
pub use attributes::{LeftBecause, LeftFile, LineEndsKept};
pub use committer::Committer;
pub use drivers::{
    AttributesCommit, DriverSetupStatus, DriversInstalled, check_driver_setup,
    format_ass_diff_for_terminal, install_gitattributes_and_drivers, install_local_drivers,
    run_git_diff_driver, run_git_merge_driver,
};
pub use engine::{GitEngine, GitPlace, in_repo};
pub use env::{
    MIN_GIT_VERSION, clean_untrusted_env, filters_off_env, find_git_executable,
    guarded_untrusted_args, parse_git_version,
};
pub use error::{VcsFailure, VcsProblem};
pub use file_change::{ChangedPart, Compared, FileChange, FileVersion};
pub use file_merge::{BadAnswer, FileMerge, MergeAnswer, MergeConflict, MergeSide};
pub use guards::{
    IndexLock, LARGE_FILE_BYTES, LargeFile, StagedAll, is_video_or_audio, starter_gitignore,
    wait_for_running_writes,
};
pub use hikari_hss::{HssDiffRow, HssFieldChange};
pub use history::{FileCommit, HistoryEnd, LineChange, LineHistory, LineHistoryEntry};
pub use hss_changes::HssChanges;
pub use line_places::{LinePlaces, distance_to_change, text_line_after};
pub use porcelain::{decode_text_bytes, parse_porcelain_v2_z};
pub use progress::GitProgress;
pub use prompts::SignInPrompt;
pub use pull_request::{RequestedBranch, RequestedChanges, RequestedFile, RequestedFileKind};
pub use row_marks::{RowChange, RowChangeKind, VCS_ROW_MARKS_SOURCE, rows_since};
pub use runner::{GitCommandOutput, RunOptions, run_git_command};
pub use session::{JobId, RepoEvent, RepoSession};
pub use side_bar::{
    BranchNameProblem, ChangeGroups, ChangedFile, CommitAction, CommitBlocked, CommitButton,
    FileState, SideBar, SideBarNotice, branch_name_problem,
};
pub use snapshot::{LocalBranch, OpenOperation, RepoSnapshot, Upstream, UpstreamDistance};
pub use stash::{StagedAgain, StashedWork};
pub use suggested::suggested_lines;
pub use summary::{ChangeSummary, SummaryLimits};
pub use text_diff::{TextHunk, apply_hunks, diff_text, revert_hunks, text_lines, with_lines};
pub use types::{
    BranchStatus, FileStatus, FileStatusKind, GitLimits, GitVersion, IndexStages, PushTarget,
    RefName, RemoteInfo, RepoLocation, RepoOperation, RepoStatus, StashEntry, TrustMode, VcsCommit,
    VcsFile, VcsPort, VcsRef, VcsRefs,
};
pub use watch::{RepoWatcher, watch_for_repository};
pub use work::{
    AboutWork, AskedGit, AskedLine, GitWork, MergeWinner, SettledWork, WorkAround, names_for_ai,
    target_of_request,
};
