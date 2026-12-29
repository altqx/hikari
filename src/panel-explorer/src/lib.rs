#![forbid(unsafe_code)]

pub mod explorer;
mod folder_watch;
pub mod git_status;
#[cfg(test)]
mod test_dir;
pub mod text_file;
pub mod text_file_tab;

pub use explorer::{
    EXPLORER_PANEL_NAME, ExplorerClipboard, ExplorerInlineEdit, ExplorerInlineEditKind,
    ExplorerKey, ExplorerMenuItem, ExplorerOpenOutcome, ExplorerPanelController,
    ExplorerPanelRegistration, ExplorerPanelView, ExplorerTrashPrompt, ProjectFileSearch,
    explorer_panel_descriptor, file_kind_icon, open_project_file, refresh_explorers_for_repository,
    register_explorer_menu, reveal_in_explorer, row_icon, tab_of_file, to_native_path,
};
pub use git_status::{ExplorerGitMap, GitDecoration, RowGitDecoration};
pub use text_file::{
    LineEnding, LoadedTextFile, MAX_TEXT_FILE_BYTES, TextFileError, canonical_tab_path,
    is_known_binary_file, load_text_file, resolve_regular_file_path, save_text_file,
    text_file_tab_key,
};
pub use text_file_tab::{
    TextFileTab, format_text_file_error, open_text_file_or_notify, open_text_file_tab,
};
