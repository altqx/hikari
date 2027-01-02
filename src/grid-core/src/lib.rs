#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod animation;
pub mod clipboard;
pub mod commands;
mod doc_ext;
pub mod filtering;
pub mod folds;
pub mod groups;
pub mod jump;
pub mod line_details;
pub mod made_rows;
pub mod minimap;
pub mod model;
pub mod original_columns;
pub mod prefix;
pub mod selection;
pub mod source_rows;
pub mod split;
pub mod tags;

pub use animation::{
    BakeFrame, RetimeWindow, bake_animations, builtin_style, drop_redundant, merge_blocks,
    retime_animations,
};
pub use clipboard::{
    PasteConversion, clipboard_columns, clipboard_rows, column, copy_columns, copy_rows,
    copy_rows_extradata, extradata_clipboard, parse_clipboard_rows, parse_extradata_clipboard,
    paste_columns, paste_rows, start_block, start_tag, translation_mode, with_start_block,
    with_start_tag,
};
pub use commands::{
    FrameTimes, InsertWhere, JoinKind, SortKey, TextComparator, can_move_lines, delete_lines,
    delete_text, delete_text_keep_tags, duplicate_lines, insert_line, insert_with_frame_times,
    join_lines, make_continuous, move_lines, set_fps_from_video, set_new_fps, set_style,
    sort_lines, swap_lines, time_at_new_fps,
};
pub use doc_ext::style_names;
pub use filtering::{
    FilterSettings, HiddenBlockKind, filter_by, filter_lines, hide_selected_lines, is_filtered,
    toggle_hidden_block, turn_off_filtering,
};
pub use folds::{
    AegisubFold, AegisubFolds, FOLD_KEY, FoldConversion, aegisub_folds, convert_folds_to_groups,
    fold_conversion, without_override_blocks,
};
pub use groups::{
    add_lines_to_group, copy_group, make_groups, remove_group, rename_group, select_group,
    toggle_group,
};
pub use hikari_line_measures::{LineMeasures, MeasureOptions, legacy_cps, measure_line};
pub use hikari_seams::LegacyTimebase;
pub use jump::{JumpTarget, JumpTargetKind, jump_frame, parse_jump_target};
pub use line_details::{
    STATUS_CHOICES, ShowOnly, set_line_details, shared_detail, speakers, status_message,
};
pub use made_rows::{MadeRow, MadeRun, ShownRow};
pub use minimap::{
    MinimapBucket, MinimapExternalMarks, MinimapProjection, SourceControlMark, overlapping_rows,
};
pub use model::{
    AddedWordsFn, ComparisonKind, CurrentMisspell, FilterPredicate, FoldState, GeneratedRun,
    GridColumn, LabelSlot, LineComparison, LineFilterModel, LineTableModel, MarkColour,
    ReadingLimits, ReviewMark, ReviewState, Rgb, RowKind, RowMark, RowMarkKind,
    ScriptReadingLimits, SpellMarksFn, UnplacedRunsFn, UnplacedRunsRule, cps_severity,
    is_foldable_generated_line, label_slot, line_state, reading_limits, script_reading_limits,
};
pub use original_columns::OriginalColumns;
pub use prefix::{grow_prefix_end, has_bidi_or_rtl, initial_prefix_end, prefix_target_width};
pub use selection::GridSelection;
pub use source_rows::{SourceKind, SourceNote, SourceRow, SourceRows, SourceTool, StripSyllable};
pub use split::{
    CursorSplit, FrameAnimations, SplitText, SplitTimes, SplitUnit, TextExtents, TextMeasurePort,
    WordSegments, append_float_text, default_word_segments, float_text, legacy_split_by_char,
    legacy_split_by_tag_blocks, legacy_split_by_wrap, line_frames, line_pieces, move_to_pos,
    split_at_cursor, split_at_video_time, split_by_karaoke, split_by_text, split_every,
    split_into_frames, split_text_at,
};
pub use tags::{GridTagsMode, format_grid_text};
