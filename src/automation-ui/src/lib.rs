#![forbid(unsafe_code)]

pub mod colour;
pub mod commands;
pub mod dialog_memory;
pub mod document_scripts_ui;
pub mod hotkeys_ui;
pub mod manager_view;
pub mod packages;
pub mod panel;
pub mod progress;
pub mod repeat;
pub mod resolution_ui;
pub mod runtime;
pub mod script_dialog;
pub mod services_ui;
pub mod template_editor;
pub mod template_presets;
mod widgets;
pub mod wiring;

pub use colour::{
    ColourPopoverEvent, ColourPopoverHandle, ColourPopoverOutcome, ColourPopoverSpec, ScriptColour,
    ScriptColourPopover, format_colour_field, format_legacy_colour, open_colour_popover,
    parse_colour_input, parse_legacy_colour, place_colour_popover,
};
pub use commands::{
    AutomationCommandsGlobal, COMMAND_AUTOMATION_RUN_MACRO, COMMAND_KARAOKE_APPLY_TEMPLATE,
    register_automation_commands,
};
pub use dialog_memory::{
    LastDialogAnswer, MAX_KEPT_ANSWERS, NamedDialogValues, SavedDialogSize, ScriptDialogMemory,
    accepted_dialog_value, cancel_answer, dialog_geometry_id, dialog_memory_key, dialog_value_of,
    filled_by_name, is_question, last_dialog_answer, named_dialog_values, safe_prefill,
};
pub use document_scripts_ui::{
    BUILTIN_TEMPLATER_MACROS, DocumentScriptsController, LastScriptOutcome,
    MAX_MACRO_DOCUMENT_BYTES, TrustPromptSpec, parent_folder_key, resolve_document_script_path,
};
pub use hotkeys_ui::{
    AutomationHotkeysController, HotkeyConflictInfo, MacroSettingsRow, MissingMacroHotkey,
    SavedMacroHotkeyRecord,
};
pub use manager_view::{AutomationPanelRegistration, AutomationPanelView};
pub use packages::{
    AutomationResetPopupController, PackageEntry, PackageFailure, PackageJob, PackageJobKind,
    PackageState, RecommendedScript, ResetReinstallRow, ScriptPackagesController,
    dependency_control_scripts, install_error_reason, recommended_script_groups,
    recommended_scripts,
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
    AutomationRepeatController, DialogReplayDecision, LastMacroRun, PluginDialogAnswerSpec,
    PluginRunRefusal, RecordedDialogAnswer, ValueBearingControlSummary, dialog_values_as_map,
    same_dialog_shape, shown_button_label, value_bearing_controls,
};
pub use resolution_ui::{
    ResolutionCommitOutcome, ResolutionReply, ScriptResolutionPromptController,
};
pub use runtime::{
    AutomationRuntime, AutomationRuntimeConfig, AutomationRuntimeEvent, AutomationRuntimeHandle,
    edit_script,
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
pub use services_ui::{
    AutomationClipboardPort, AutomationFilePickerController, FilePickerReply, FontFaceMetrics,
    ScaledTextMeasurePort, name_filters_of,
};
pub use template_editor::{
    DocumentKey, PANEL_TEMPLATE_EDITOR, PreviewLineRow, SharedDocumentSession, SharedTemplater,
    TEMPLATE_EDITOR_FOLD_WIDTH, TemplateApplyOutcome, TemplateApplySummary,
    TemplateEditorController, TemplateEditorPanelEvent, TemplateEditorPanelView, TemplateIssue,
    TemplateListRow, template_editor_panel_meta,
};
pub use template_presets::{
    BUILTIN_PRESETS, BuiltinPresetSpec, EffectParts, LnUse, PluginKaraokePreset, PresetListItem,
    TemplateCompletion, char_range, compute_completions, effect_in_mode, effect_parts,
    effect_with_class, effect_with_modifier, has_modifier, list_presets, load_preset_at,
    lua_message, stock_effect_of, strip_ass_tags_plain,
};
pub use wiring::{ShowPanelHook, register_automation_runtime};
