#![forbid(unsafe_code)]

pub mod export_dialog;
pub mod find_replace_panel;
pub mod fps_dialog;
pub mod problems_panel;
pub mod resample_interpolate;
pub mod script_properties_dialog;
pub mod select_lines_dialog;
pub mod shift_times_panel;
pub mod style_manager_inplace;
pub mod style_manager_panel;
pub mod style_preview;

use std::path::PathBuf;

use gpui::{App, BorrowAppContext as _};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, HotkeyWindow,
    PanelRegistrationStore, WorkspaceHandle,
};
use serde_json::json;

pub use export_dialog::{
    BASE_DIALOG_HEIGHT_PX, BeforeExportState, EXPORT_COMMAND_ID, EXPORT_ENCODINGS, EXPORT_FORMATS,
    EncodedBytes, ExportDialogEvent, ExportDialogView, ExportFormatMeta, ExportLineScope,
    ExportQuestion, ExportQuestionKind, ExportReport, ExportReportLineNote, ExportReportLossRow,
    FOOTER_BUTTON_GAP_PX, NOTHING_LOST_BANNER_HEIGHT_PX, REPORT_EXTRA_HEIGHT_PX, SavedExportRecipe,
    Srv3ColourPopoverState, Srv3ColourSlot, Srv3StyleRowState, TextEncodingEntry,
    deserialize_recipe, encode_text_for_export, format_meta, format_meta_by_id,
    format_takes_encoding, format_uses_frames, is_ttml_format, is_valid_language_tag,
    loss_description, loss_kind_label, save_export_recipe_to_settings, serialize_recipe,
};
pub use find_replace_panel::{
    FIND_NEXT_COMMAND_ID, FIND_PANEL_NAME, FIND_PREVIOUS_COMMAND_ID, FIND_REPLACE_COMMAND_ID,
    FindReplacePanelRegistration, FindReplacePanelView, SEARCH_COMMAND_ID, format_find_question,
};
pub use fps_dialog::{
    EditableComboState, SET_NEW_FPS_COMMAND_ID, STANDARD_FPS_CHOICES, SetNewFpsDialogEvent,
    SetNewFpsDialogView, parse_positive_fps,
};
pub use problems_panel::{
    ADD_QC_NOTE_COMMAND_ID, CaretQuickFix, EFFECTS_SOURCE, EffectsProblemsSource,
    PROBLEMS_PANEL_NAME, ProblemEntryKind, ProblemListEntry, ProblemsPanelRegistration,
    ProblemsPanelView, QC_NOTES_COMMAND_ID, QC_UNSUPPORTED_REASON, QcAddEditorState,
    QcDeleteAllPrompt, READING_SOURCE, ReadingProblemsSettings, ReadingProblemsSource,
    SeverityCountChip, SourceCountChip, SquiggleMark, SquiggleStrokeStyle, apply_problem_fix,
    compute_graph_line_problems, compute_reading_problems, line_editor_squiggles,
    project_problems_to_entity, project_utf16_for_hidden_tags, quick_fixes_at_caret, seam_severity,
    severity_from_id, severity_id, squiggle_at_utf16, strip_ass_tag_blocks,
};
pub use resample_interpolate::{
    ComparisonController, InterpolateDialogView, MatrixChoice, RESAMPLE_COMMAND_ID,
    ResampleAspectMode, ResampleDialogEvent, ResampleDialogView, ResolutionMismatchPrompt,
};
pub use script_properties_dialog::{
    SCRIPT_PROPERTIES_COMMAND_ID, ScriptPropertiesDialogView, ScriptPropertiesEvent,
};
pub use select_lines_dialog::{
    SELECT_LINES_COMMAND_ID, SelectLinesDialogEvent, SelectLinesDialogView, StyleChooserState,
    select_line_from_video, select_lines_visible_on_video,
};
pub use shift_times_panel::{
    NarrowShiftLayoutReport, SHIFT_TIMES_HOTKEY_COMMAND_ID, SHIFT_TIMES_PANEL_NAME,
    SHOW_SHIFT_TIMES_COMMAND_ID, SHOW_TIMING_POSTPROCESSOR_COMMAND_ID, ShiftStylesPopupState,
    ShiftTimesPanelRegistration, ShiftTimesPanelView, ShiftTimesStateGlobal,
    TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID, load_shift_settings_from_store, pack_shift_options,
    parse_ass_time_ms, run_shift_command,
};
pub use style_manager_inplace::{
    DialogNaturalBounds, StyleFocusTarget, StyleInPlaceState, StylePrompt, StylePromptKind,
    StyleToast, dialog_natural_bounds,
};
pub use style_manager_panel::{
    BORDER_STYLES, BorderStyleOption, CatalogRowInfo, MissingStylePrompt, STYLE_ENCODINGS,
    STYLE_MANAGER_COMMAND_ID, STYLE_MANAGER_PANEL_NAME, StyleColourPopover, StyleColourSlot,
    StyleEditorLayoutReport, StyleEditorState, StyleEncodingOption, StyleManagerPanelRegistration,
    StyleManagerView, TransferClashInfo,
};
pub use style_preview::{
    PreviewChipLayout, PreviewFrame, PreviewRect, PreviewTarget, RenderedStylePreview,
    format_ass_clock_ms, format_preview_chip, place_preview_chip, render_style_on_frame,
};

fn require_open_document(cx: &App) -> CommandAvailability {
    if cx
        .try_global::<WorkspaceHandle>()
        .is_some_and(|ws| ws.0.read(cx).active_document().is_some())
    {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(Some("no-open-document"))
    }
}

/// Registers all B6a/B6b L3 tool panels (`PanelRegistrationStore`) and global commands
/// (`CommandRegistry`, including `GLOBAL_SHIFT_TIMES`, `GLOBAL_TIMING_POSTPROCESSOR`, and
/// `GLOBAL_EXPORT_SUBS_AS`) on `cx`.
pub fn register_tools_ui(cx: &mut App, style_catalog_dir: PathBuf) {
    if !cx.has_global::<ShiftTimesStateGlobal>() {
        cx.set_global(ShiftTimesStateGlobal::default());
    }

    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(FindReplacePanelRegistration);
            store.register(ShiftTimesPanelRegistration);
            store.register(StyleManagerPanelRegistration::new(style_catalog_dir));
            store.register(ProblemsPanelRegistration);
        });
    }

    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(SHIFT_TIMES_HOTKEY_COMMAND_ID, |_args, _window, cx| {
                let outcome = run_shift_command(false, cx).map_err(CommandError::Execution)?;
                Ok(json!({
                    "end_correction_skipped": outcome.end_correction_skipped,
                    "centering_skipped": outcome.centering_skipped,
                }))
            });
            reg.set_availability(SHIFT_TIMES_HOTKEY_COMMAND_ID, require_open_document);

            reg.register_handler(
                TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID,
                |_args, _window, cx| {
                    let outcome = run_shift_command(true, cx).map_err(CommandError::Execution)?;
                    Ok(json!({
                        "end_correction_skipped": outcome.end_correction_skipped,
                        "centering_skipped": outcome.centering_skipped,
                    }))
                },
            );
            reg.set_availability(
                TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID,
                require_open_document,
            );

            reg.register_handler(EXPORT_COMMAND_ID, |_args, _window, _cx| {
                Ok(json!({ "dialog": "export" }))
            });
            reg.set_availability(EXPORT_COMMAND_ID, require_open_document);

            for (cmd, target) in [
                (SEARCH_COMMAND_ID, FIND_PANEL_NAME),
                (FIND_REPLACE_COMMAND_ID, FIND_PANEL_NAME),
                (SHOW_SHIFT_TIMES_COMMAND_ID, SHIFT_TIMES_PANEL_NAME),
                (SHOW_TIMING_POSTPROCESSOR_COMMAND_ID, SHIFT_TIMES_PANEL_NAME),
                (STYLE_MANAGER_COMMAND_ID, STYLE_MANAGER_PANEL_NAME),
                (QC_NOTES_COMMAND_ID, PROBLEMS_PANEL_NAME),
            ] {
                if reg.descriptor(cmd).is_none() {
                    reg.register(CommandDescriptor::custom(cmd, HotkeyWindow::Global));
                }
                reg.register_handler(cmd, move |_args, _window, _cx| {
                    Ok(json!({ "panel": target }))
                });
            }

            for (cmd, dialog) in [
                (SELECT_LINES_COMMAND_ID, "select_lines"),
                (SCRIPT_PROPERTIES_COMMAND_ID, "script_properties"),
                (RESAMPLE_COMMAND_ID, "resample"),
                (SET_NEW_FPS_COMMAND_ID, "set_new_fps"),
            ] {
                if reg.descriptor(cmd).is_none() {
                    reg.register(CommandDescriptor::custom(cmd, HotkeyWindow::Global));
                }
                reg.register_handler(cmd, move |_args, _window, _cx| {
                    Ok(json!({ "dialog": dialog }))
                });
                reg.set_availability(cmd, require_open_document);
            }
        });
    }
}
