#![forbid(unsafe_code)]

pub mod colour;
pub mod dialog_memory;
pub mod script_dialog;

pub use colour::{
    ColourPopoverEvent, ColourPopoverHandle, ColourPopoverOutcome, ColourPopoverSpec, ScriptColour,
    ScriptColourPopover, format_colour_field, format_legacy_colour, open_colour_popover,
    parse_colour_input, parse_legacy_colour, place_colour_popover,
};
pub use dialog_memory::{
    LastDialogAnswer, MAX_KEPT_ANSWERS, NamedDialogValues, SavedDialogSize, ScriptDialogMemory,
    accepted_dialog_value, cancel_answer, dialog_geometry_id, dialog_memory_key, dialog_value_of,
    filled_by_name, is_question, last_dialog_answer, named_dialog_values, safe_prefill,
};
pub use script_dialog::{
    AegisubButtonReturn, AegisubDialogAnswer, ButtonRect, CellRect, ControlRowSpec, ControlState,
    DeletePresetPrompt, DialogFocusTarget, DialogKeyResult, DialogLayoutMetrics, DialogReply,
    DialogShownOptions, GRID_MAX_CELLS, ParsedMnemonicLabel, PresetClashRow, PresetMenuEntry,
    SavePresetPopoverState, ScriptDialogController, ScriptDialogPresenter, ScriptDialogView,
    ScriptDialogViewEvent, ScriptDialogWindowHandle, aegisub_dialog_answer, apply_button_id_map,
    compute_dialog_layout, compute_growing_columns, format_float_shortest, format_mnemonic_display,
    is_button_id, is_colour_kind, is_growing_kind, is_numeric_kind, open_script_dialog_window,
    parse_mnemonic_label, tier_from_opt_text, validate_button_ids,
};
