mod actions;
mod app;
mod changes;
mod clone;
mod commands;
mod flow;
mod line_history;
mod menus;
mod panel;
mod places;
mod questions;
mod row_marks;
mod rows;
mod service;
mod sign_in;
mod status;
mod sync;
#[cfg(test)]
mod tests;
mod text;

pub use app::{FolderChosen, SourceControlApp, Trash, UnsavedDocument};
pub use commands::install_source_control_commands;
pub use line_history::{install_line_history, last_change_of_line};
pub use panel::{SourceControlPanelRegistration, SourceControlPanelView};
pub use places::Tab;
pub use row_marks::{RowMarks, RowMarksHandle, install_row_marks};
pub use service::{GitState, Repository, RunningJob, SourceControl, SourceControlHandle};
pub use status::status_actions;
