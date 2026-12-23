#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod aegisub_frame_times;
pub mod align_to_video;
pub mod case_fold;
pub mod center_times;
pub mod conversion;
pub mod export_steps;
pub mod find_replace;
pub mod interpolate;
pub mod line_runs;
pub mod matrix_conversion;
pub mod perspective;
pub mod problems;
pub mod qc_notes;
mod raw_dialogue;
pub mod reading_limits;
pub mod reference_navigation;
pub mod resample;
mod retime;
pub mod script_properties;
pub mod script_resolution;
pub mod select_lines;
pub mod shift_preview;
pub mod shift_times;
pub mod shift_times_store;
pub mod srv3_options;
pub mod style_manager;
pub mod subtitle_boundary;
pub mod subtitle_comparison;
pub mod tag_lerp;
pub mod tag_removal;
pub mod text_commands;
pub mod timebase;
pub mod timecodes_file;
pub mod timing_helpers;
pub mod translation_mode;
pub mod translation_project;
pub mod wx_regex;

pub use aegisub_frame_times::AegisubFrameTimes;
pub use align_to_video::{
    AlignSearch, BgraFrame, DEFAULT_ALIGN_TOLERANCE, KeyColour, KeyPoint, KeyShape,
    MAX_ALIGN_TOLERANCE, align_active_line, colours_match, key_point_holds, key_shape,
    pixel_colour,
};
pub use center_times::{center_times_in_frames, centered_time};
pub use conversion::{
    AssConversionSummary, ConversionSettingsError, DEFAULT_VIDEO_FPS, conversion_options_from_hub,
    conversion_options_from_settings, convert_document_from_hub, convert_document_from_settings,
    convert_document_with_collate_from_hub, convert_document_with_collate_from_settings,
    show_conversion_settings, show_conversion_settings_for_window,
};
pub use find_replace::{
    FileWrite, FindAnswer, FindCount, FindField, FindInSubsHistory, FindInText, FindLines, FindLog,
    FindLogKind, FindMatchAt, FindQuestion, FindQuestionInfo, FindQuestionKind, FindRecent,
    FindReplace, FindReplaceHost, FindReplaceSettings, FindResult, FindScope,
    find_replace_from_options, find_replace_options, load_find_in_subs_history,
    load_find_in_subs_history_for_window, record_find_in_subs_history, replace_keeps_file_bytes,
    save_find_in_subs_recent, save_find_in_subs_recent_for_hub, utf16_to_utf8_offset,
};
pub use qc_notes::{
    QcNotesPreferences, filter_qc_notes, load_qc_notes_preferences,
    load_qc_notes_preferences_for_window, save_qc_notes_preferences,
    save_qc_notes_preferences_for_hub,
};
pub use reading_limits::{
    ReadingLimits, ScriptInfoWrite, ScriptReadingLimits, apply_reading_limits, cps_severity,
    profile_reading_limits, reading_limits, reading_limits_info, script_reading_limits,
};
pub use reference_navigation::{
    LinkedMatch, Occurrence, TimePrecision, legacy_milliseconds, seek_occurrences,
    seek_occurrences_for_documents, seek_occurrences_for_line, seek_occurrences_for_precisions,
    seek_occurrences_with_precision,
};
pub use select_lines::{
    SelectAction, SelectField, SelectLinesResult, SelectLinesSettings, SelectMatch, SelectMode,
    add_recent_selection, select_lines, select_lines_from_options, select_lines_options,
    styles_pattern,
};
pub use shift_preview::{ShiftPreview, ShiftPreviewRow, ShiftRuleCounts};
pub use shift_times::{
    ShiftContext, ShiftFailure, ShiftOutcome, ShiftPlan, ShiftProblem, ShiftTimesSettings,
    ShiftedLine, apply_shift_profile, change_tag_times, plan_shift, shift_profile_name,
    shift_profile_text, shift_rule, shift_times,
};
pub use shift_times_store::{ShiftSettingsSource, ShiftTimesState, ShiftTool};
pub use subtitle_boundary::{LineFrames, next_boundary_in_line, previous_boundary_in_line};
pub use timebase::LegacyTimebase;
pub use timecodes_file::{
    TIMECODES_DENOMINATOR, Timecodes, TimecodesError, TimecodesFormat, TimecodesProblem,
    TimecodesRules, parse_timecodes, timecodes_text,
};
pub use timing_helpers::{
    TimeSpanMs, TimingEdge, TimingReason, TimingSuggestion, TimingToward, accept_timing,
    change_lead, extend_neighbour, nudge_edge_by_frames, nudge_edge_by_ms, selected_lines_span,
    snap_to_adjacent_keyframe, snap_to_scene, suggest_timing,
};
