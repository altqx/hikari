#![forbid(unsafe_code)]

pub mod explorer;
mod folder_watch;
pub mod git_status;

pub use explorer::{
    EXPLORER_PANEL_NAME, EXPLORER_TOGGLE_COMMAND, ExplorerClipboard, ExplorerFocusTarget,
    ExplorerInlineEdit, ExplorerInlineEditKind, ExplorerKey, ExplorerMenuItem, ExplorerOpenOutcome,
    ExplorerPanelController, ExplorerPanelRegistration, ExplorerPanelView, ExplorerTabRecord,
    ExplorerTrashPrompt, ExplorerVideoState, ProjectFileSearch, explorer_panel_descriptor,
    file_kind_icon, open_project_file, parse_keyframes_v1, register_explorer_menu,
    reveal_in_explorer, row_icon, tab_of_file, to_native_path,
};
pub use git_status::{ExplorerGitMap, GitDecoration, RowGitDecoration};
