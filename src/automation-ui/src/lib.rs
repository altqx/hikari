#![forbid(unsafe_code)]

pub mod colour;
pub mod commands;
pub mod dialog_memory;
mod filter_settings;
pub mod hotkeys_ui;
mod hss_templates;
mod karaoke_report;
mod macro_keys;
pub mod manager_view;
pub mod packages;
pub mod panel;
pub mod progress;
mod progress_card;
pub mod repeat;
mod resolution_ui;
mod run_log;
pub mod runtime;
pub mod script_dialog;
pub mod template_badge;
pub mod template_editor;
pub mod template_panel;
pub mod template_presets;
pub mod template_state;
pub mod template_view;
mod widgets;
pub mod wiring;

pub use colour::{
    ScriptColour, format_colour_field, format_legacy_colour, parse_colour_input,
    parse_legacy_colour,
};
pub use commands::{
    AutomationCommandsGlobal, COMMAND_AUTOMATION_RUN_MACRO, COMMAND_KARAOKE_APPLY_TEMPLATE,
    register_automation_commands,
};
pub use dialog_memory::{
    LastDialogAnswer, MAX_KEPT_ANSWERS, NamedDialogValues, ScriptDialogMemory,
    accepted_dialog_value, cancel_answer, dialog_geometry_id, dialog_memory_key, dialog_value_of,
    filled_by_name, is_question, last_dialog_answer, named_dialog_values, safe_prefill,
};
pub use filter_settings::filter_settings_view;
pub use hotkeys_ui::{
    AutomationHotkeysController, HotkeyConflictInfo, MacroSettingsRow, MissingMacroHotkey,
    SavedMacroHotkeyRecord,
};
pub use macro_keys::imported_macro_problems;
pub use manager_view::{AutomationPanelRegistration, AutomationPanelView};
pub use packages::{
    PackageFailure, PackageJob, PackageJobKind, PackageState, ScriptPackages,
    dependency_control_scripts,
};
pub use panel::{
    AUTOMATION_PANEL_MIN_WIDTH, AutomationMenuChecker, AutomationPanelController,
    MacroCheckOutcome, MacroCheckResult, MacroMenuNode, MacroRow, NarrowRowLayout,
    PANEL_AUTOMATION, ScriptRow, ScriptRowState, automation_panel_meta, build_macro_menu_tree,
    describe_macro_menu,
};
pub use progress::{
    AutomationProgressController, DEFAULT_CARD_DELAY_MS, MAX_TASK_CHARS, MacroFinishKind,
    ProgressCardState,
};
pub use repeat::{
    AutomationRepeatController, DialogControlInfo, DialogReplayDecision, GivenAnswer, GivenAnswers,
    LastMacroRun, RecordedDialogAnswer, controls_with_values, same_dialog_shape,
    shown_button_label,
};
pub use runtime::{
    ApprovedScript, ApprovedScriptEnd, AskedAbout, AutomationRuntime, AutomationRuntimeConfig,
    AutomationRuntimeEvent, AutomationRuntimeHandle, FinishedRun, FrameReply, MacroMediaHandle,
    MacroMediaSource, MacroNotice, MacroOutcome, MacroRequest, MediaAnswers, MediaPlace,
    NotStarted, ScriptAnswer, ScriptFailure, ScriptNotStarted, ScriptQuestion, edit_script,
};
pub use script_dialog::{
    AegisubButtonReturn, AegisubDialogAnswer, ControlRowSpec, ControlState, DialogReply,
    DialogShownOptions, GRID_MAX_CELLS, MnemonicTarget, ParsedMnemonicLabel,
    ScriptDialogController, ScriptDialogHandle, ScriptDialogView, ScriptDialogViewEvent,
    aegisub_dialog_answer, apply_button_id_map, format_float_shortest, is_button_id,
    is_colour_kind, is_growing_kind, is_numeric_kind, open_script_dialog, parse_mnemonic_label,
    validate_button_ids,
};
pub use template_badge::install_video_template_cover;
pub use template_editor::{
    PANEL_TEMPLATE_EDITOR, PreviewLineRow, SharedTemplater, TEMPLATE_EDITOR_FOLD_WIDTH,
    TemplateApplyOutcome, TemplateApplySummary, TemplateEditorController, TemplateIssue,
    TemplateListRow, template_editor_panel_meta,
};
pub use template_presets::{
    BUILTIN_PRESETS, BuiltinPresetSpec, EffectParts, LnUse, PluginKaraokePreset, PresetListItem,
    TemplateCompletion, char_range, compute_completions, effect_in_mode, effect_parts,
    effect_with_class, effect_with_modifier, has_modifier, list_presets, load_preset_at,
    lua_message, stock_effect_of, strip_ass_tags_plain,
};
pub use template_state::{
    TemplateEditor, TemplateEditorEvent, TemplateRunProgress, set_up_template_editor,
};
pub use template_view::{TemplateEditorRegistration, TemplateEditorView};
pub use wiring::{
    COMMAND_SHORTCUTS_IN_SETTINGS, MACRO_COMMAND_PREFIX, ShowPanelHook, macro_command_id,
    register_automation_runtime,
};
