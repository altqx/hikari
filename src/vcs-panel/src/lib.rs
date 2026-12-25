#![forbid(unsafe_code)]

pub mod accounts;
pub mod pull_requests;
pub mod source_control;

pub use pull_requests::{
    PANEL_PULL_REQUESTS, PullRequests, PullRequestsChanged, PullRequestsHandle,
    PullRequestsPanelRegistration, install_thread_marks,
};
pub use source_control::{
    GitHubCloneSettingsSection, GitState, PANEL_SOURCE_CONTROL, RepositoryChanged, RowMarksHandle,
    SourceControl, SourceControlApp, SourceControlHandle, SourceControlPanelRegistration,
    SourceControlPanelView, Tab, UnsavedDocument, commit_replacement, install_line_history,
    install_row_marks, install_source_control_commands, is_too_wide, last_change_of_line,
    repository_to_commit, status_actions,
};
