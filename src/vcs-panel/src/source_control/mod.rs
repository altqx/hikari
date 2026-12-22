mod actions;
mod app;
mod clone;
mod flow;
mod menus;
mod panel;
mod places;
mod questions;
mod rows;
mod service;
mod sign_in;
mod sync;
#[cfg(test)]
mod tests;
mod text;

pub use app::{FolderChosen, SourceControlApp, Trash, UnsavedDocument};
pub use menus::install_source_control_commands;
pub use panel::{SourceControlPanelRegistration, SourceControlPanelView};
pub use places::Tab;
pub use service::{GitState, Repository, RunningJob, SourceControl, SourceControlHandle};
