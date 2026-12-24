#![forbid(unsafe_code)]

pub mod ass_input;
pub mod commands;
mod context_menu;
mod field_history;
pub mod fields;
mod grammar;
pub mod panel;
mod problem_marks;
pub mod remove_tags_options;
mod suggestions;
mod tag_button_settings;
pub mod tag_buttons;
pub mod tag_popup;
pub mod text_menu;
mod text_steps;

pub use ass_input::{
    ASS_TEXT_INPUT_CONTEXT, AssTextInput, AssTextInputEvent, bind_ass_input_keys, build_text_runs,
};
pub use commands::register_editor_commands;
pub use fields::{
    AlignmentPopoverState, EditorFocusField, INSPECTOR_CHROME_X, INSPECTOR_CONTROL_HEIGHT,
    InspectorHeights, InspectorLayout, InspectorSlot, InspectorStep, MaskedTimeFieldState,
    NumberFieldState, SlotPlacement, alignment_cell_grid, alignment_from_grid, alignment_icon_role,
    alignment_tooltip, draft_problem_key, editor_problem_text, editor_tab_order,
    field_base_tooltip, field_label_text, inspector_label_font_pt, margin_hint_text,
    pending_field_text,
};
pub use hikari_shell::colour_popover::{
    self, ColourMode, ColourPickerOptions, ColourPopover, ColourPopoverEvent,
    FallbackScreenSamplerBackend, ScreenSamplerFactoryGlobal,
};
pub use panel::{
    EDITOR_PANEL_NAME, EditorPanel, EditorPanelRegistration, TAG_LIST_OVERLAY_ID,
    WritesWhileTyping, bind_editor_dock, register_editor_panel,
};
pub use problem_marks::ProblemMark;
pub use remove_tags_options::{
    MAX_REMOVE_OPTIONS_JSON_BYTES, RememberedRemoveTagsOptions, RemoveTagsLines,
    load_remove_tags_options, parse_remove_tags_options, save_remove_tags_options,
    serialize_remove_tags_options,
};
pub use tag_buttons::{
    TagButtonEditorEvent, TagButtonEditorPopover, TagButtonSettingsList, TagButtonsChanged,
    TagButtonsModel, can_move_visual, moved_visual_index, tag_button_accessible_name,
    visual_button_indices,
};
pub use tag_popup::{
    TagListPopup, TagListPopupEvent, TagListView, selected_announcement, tag_description,
};
pub use text_menu::{
    EditorContextMenuState, FixSuggestions, GRID_ALIGN_DISTRIBUTE_ICON_ROLE,
    PHANTOM_KEEP_END_ICON_ROLE, PHANTOM_KEEP_START_ICON_ROLE, add_tag_button_label,
    check_spelling_label, folded_alignment_label, tag_strip_more_label,
};
