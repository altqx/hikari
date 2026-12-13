#![forbid(unsafe_code)]

pub mod ass_input;
pub mod colour_popover;
pub mod commands;
pub mod panel;
pub mod tag_buttons;
pub mod tag_popup;

pub use ass_input::{
    ASS_TEXT_INPUT_CONTEXT, AssTextInput, AssTextInputEvent, bind_ass_input_keys, build_text_runs,
};
pub use colour_popover::{
    ColourMode, ColourPopover, ColourPopoverEvent, ColourPopoverField,
    FallbackScreenSamplerBackend, ScreenSamplerFactoryGlobal,
};
pub use commands::register_editor_commands;
pub use panel::{
    EDITOR_PANEL_NAME, EditorPanel, EditorPanelRegistration, TAG_LIST_OVERLAY_ID,
    register_editor_panel,
};
pub use tag_buttons::{
    TagButtonEditorEvent, TagButtonEditorPopover, TagButtonSettingsList, TagButtonsModel,
    can_move_visual, moved_visual_index, tag_button_accessible_name, visual_button_indices,
};
pub use tag_popup::{TagListPopup, TagListPopupEvent};
