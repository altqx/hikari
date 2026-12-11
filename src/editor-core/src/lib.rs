#![forbid(unsafe_code)]

pub mod colour;
pub mod editor_fields;
pub mod editor_font_colour;
pub mod lua_pattern;
pub mod measures {
    pub use hikari_line_measures::{LineMeasures, MeasureOptions, legacy_cps, measure_line};
}
pub mod reading_limits;
pub mod screen_sampler;
pub mod snippet;
pub mod syntax;
pub mod tag_buttons;
pub mod tag_cleanup;
pub mod tag_commands;
pub mod tag_list;
pub mod tag_list_controller;
pub mod text_projection;
pub mod word_diff;

pub use colour::{
    Channels, ColourPickerState, MAX_RECENT_COLOURS, TagColour, ass_colour_text, clip_colour_value,
    colour_to_html, hsl_to_hsv, hsl_to_rgb, hsv_to_hsl, hsv_to_rgb, html_to_colour,
    parse_ass_colour, rgb_to_hsl, rgb_to_hsv,
};
pub use editor_fields::{
    EditorTimeTexts, LAYER_RANGE, LegacyTimebase, MARGIN_RANGE, MicroDvdTime, NumberFieldDrag,
    NumberFieldRange, TIME_FIELD_DIGITS, TIME_FIELD_MAX_MS, TimeCtrlForm, TimeFieldDrag,
    TimeFieldEdit, TimeFieldForm, TimeFieldMouse, TimeFieldRole, TimeFieldState, TypedTime,
    backspace_time_field, begin_time_field_drag, drag_number_field, drag_time_field,
    edited_duration_text, editor_time_texts, field_precision_time, layer_value, legacy_alignment,
    micro_dvd_field_time, micro_dvd_frame_time, number_field_value, paste_into_time_field,
    time_ctrl_form, time_field_form, time_field_mouse_step, time_field_step, type_into_time_field,
    typed_time, wheel_number_field, wheel_time_field,
};
pub use editor_font_colour::{
    EditStep, FontValues, StepResult, apply_steps, apply_steps_to_line, caret_after_dialog,
    change_colour, change_colour_in_line, colour_in_effect, colour_non_ass_step,
    default_font_values, font_in_effect, font_steps,
};
pub use hikari_line_measures::{LineMeasures, MeasureOptions, legacy_cps, measure_line};
pub use lua_pattern::{LuaMatch, LuaPatternError, LuaReplaced};
pub use reading_limits::{
    ReadingLimits, ScriptInfoWrite, ScriptReadingLimits, apply_reading_limits, cps_severity,
    profile_reading_limits, reading_limits, reading_limits_info, script_reading_limits,
};
pub use screen_sampler::{
    PointerButton, PointerButtons, PointerEvent, PointerEventKind, PortalEvent, PortalFailure,
    REGRAB_INTERVAL_MS, REGRAB_MAX_TRIES, SAMPLE_GRID_SIZE, SAMPLE_MAGNIFICATION, ScreenPoint,
    ScreenRect, ScreenSamplerBackend, ScreenSamplerRoute, ScreenSamplerState,
    ScreenSamplerUnavailableReason, ScreenSize, move_to_pointer_origin, route_for,
};
pub use snippet::{Expansion, MirroredEdit, Place, SnippetWalk, Stop, Walk, WalkAfter};
pub use syntax::{
    SYNTAX_ROLE_COUNT, SyntaxRole, SyntaxRun, TextState, colour_runs, colour_runs_into, text_state,
};
pub use tag_buttons::{
    MAX_TAG_BUTTONS, TAG_BUTTON_ICON_ROLES, TagButton, TagButtonProblem, TagButtonType,
    TagButtonsStore, is_known_tag_button_icon, validate_tag_button,
};
pub use tag_cleanup::{
    BlockScope, CleanupOptions, TAG_FAMILY_COUNT, TagCleanupOptions, TagFamilies, TagFamily,
};
pub use tag_commands::{
    EditorText, NonAssFormat, TagEditor, apply_tag_button, find_brackets, insert_tag_button_text,
    insert_tag_button_text_at, put_in_non_ass, put_in_non_ass_line, put_tag_in_line,
    toggle_non_ass_tag, toggle_tag,
};
pub use tag_list::{
    TAG_ENTRIES, TAG_ENTRY_COUNT, TAG_LIST_MAX_VISIBLE, TagCompletion, TagEntry, TagList,
    TagListOptions, TagPut, TagType, inserted_tag, shown_by_options,
};
pub use tag_list_controller::{
    ActiveHover, CompletionQuery, HoverQuery, PluginSnippet, ProviderHover, ProviderRow,
    TagListController, TagListPut, TagListRow, utf16_range_to_utf8,
};
pub use text_projection::{
    MapRefusal, PROTECTED_MARKER, Projection, ProjectionSpan, SpanKind, display_offset,
    grapheme_boundaries_utf16, mapped_replace, project, raw_offset, to_utf8, to_utf16,
};
pub use word_diff::{DiffKind, DiffPart, word_diff};
