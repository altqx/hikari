#![forbid(unsafe_code)]

pub mod explorer;
mod folder_watch;
pub mod quick_open;

pub use explorer::{
    EXPLORER_PANEL_NAME, EXPLORER_TOGGLE_COMMAND, ExplorerFocusTarget, ExplorerInlineEdit,
    ExplorerKey, ExplorerMenuItem, ExplorerOpenOutcome, ExplorerPanelController,
    ExplorerPanelHandle, ExplorerPanelRegistration, ExplorerPanelView, ExplorerTabRecord,
    ExplorerTrashPrompt, ExplorerVideoState, explorer_panel_descriptor, parse_keyframes_v1,
    register_explorer_menu, to_native_path,
};
pub use quick_open::{
    QuickOpenCommand, QuickOpenController, QuickOpenKey, QuickOpenMode, QuickOpenOutcome,
    QuickOpenPopupView, QuickOpenShortcut, QuickOpenTabDocument, parse_time_or_frame,
};
