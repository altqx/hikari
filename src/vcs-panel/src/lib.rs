#![forbid(unsafe_code)]

pub mod controller;
pub mod source_control;
pub mod views;

pub use controller::{MergeTabState, MergeViewFilter, PullRequestSection, PullRequestsController};
pub use source_control::{
    GitState, RowMarksHandle, SourceControl, SourceControlApp, SourceControlHandle,
    SourceControlPanelRegistration, SourceControlPanelView, Tab, UnsavedDocument,
    install_line_history, install_row_marks, install_source_control_commands, last_change_of_line,
    status_actions,
};
pub use views::{
    MergeTabView, PANEL_PULL_REQUESTS, PANEL_SOURCE_CONTROL, PullRequestsPanelRegistration,
    PullRequestsPanelView,
};
