#![forbid(unsafe_code)]

pub mod ass_input;
pub mod commands;
mod context_menu;
mod field_history;
pub mod fields;
mod grammar;
pub mod panel;
mod problem_marks;
mod suggestions;
mod tag_button_settings;
pub mod tag_buttons;
pub mod tag_popup;
pub mod text_menu;
mod text_steps;

pub use ass_input::{AssTextInput, bind_ass_input_keys};
pub use commands::register_editor_commands;
pub use fields::{EditorFocusField, draft_problem_key};
pub use hikari_shell::colour_popover::ScreenSamplerFactoryGlobal;
pub use panel::{
    EDITOR_PANEL_NAME, EditorPanel, EditorPanelRegistration, WritesWhileTyping, bind_editor_dock,
    register_editor_panel,
};
