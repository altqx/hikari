#![forbid(unsafe_code)]

pub mod aegisub_frame_times;
pub mod align_to_video;
pub mod center_times;
pub mod reading_limits;
pub mod reference_navigation;
mod retime;
pub mod shift_times;
pub mod subtitle_boundary;
pub mod timebase;
pub mod timecodes_file;
pub mod timing_helpers;

pub use aegisub_frame_times::AegisubFrameTimes;
pub use align_to_video::{
    AlignSearch, BgraFrame, DEFAULT_ALIGN_TOLERANCE, KeyColour, KeyPoint, KeyShape,
    MAX_ALIGN_TOLERANCE, align_active_line, colours_match, key_point_holds, key_shape,
    pixel_colour,
};
pub use center_times::{center_times_in_frames, centered_time};
pub use reading_limits::{
    ReadingLimits, ScriptInfoWrite, ScriptReadingLimits, apply_reading_limits, cps_severity,
    profile_reading_limits, reading_limits, reading_limits_info, script_reading_limits,
};
pub use reference_navigation::{
    LinkedMatch, Occurrence, TimePrecision, legacy_milliseconds, seek_occurrences,
    seek_occurrences_for_documents, seek_occurrences_for_line, seek_occurrences_for_precisions,
    seek_occurrences_with_precision,
};
pub use shift_times::{
    ShiftContext, ShiftFailure, ShiftOutcome, ShiftPlan, ShiftProblem, ShiftTimesSettings,
    ShiftedLine, apply_shift_profile, change_tag_times, plan_shift, shift_profile_name,
    shift_profile_text, shift_rule, shift_times,
};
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
