#![forbid(unsafe_code)]

mod compile;
mod diagnostics;
mod fields;
mod generated_change;
mod graph_scope;
mod id;
mod import;
mod includes;
mod karaoke;
mod merge;
mod model;
mod parser;
mod script_paths;
mod syllable_text;
mod text_merge;
mod time;
mod tool_info;
mod writer;

pub use compile::{
    CompileError, CompileOptions, CompileRun, CompiledAss, CompiledAssReadBack, EFFECT_FROM_KEY,
    GeneratedAssLine, GeneratedOrigin, GeneratedOutput, GeneratorContext, GeneratorFailure,
    GeneratorFile, GeneratorProvider, LineMaker, LineSource, LiveBlocks, LiveSource, MadeFrom,
    NoopGeneratorProvider, SOURCE_STAMP_KEY, SourceLines, ass_uu_decode, ass_uu_encode,
    compile_to_ass, decode_generated, encode_generated, has_changed_generated_lines,
    include_offset_of, verify_compiled_ass, without_source_stamp,
};
pub use diagnostics::{HssDiagnostic, HssDiagnosticKind, HssPosition, HssSeverity, ReadOnlyReason};
pub use fields::BlockField;
pub use generated_change::{
    ChangeBlock, ChangePlace, Changed, Laid, LaidLine, LineChange, MadePlace, PlaceNumber,
    PlacePart, SourceTimes, change_place, lay_changes,
};
pub use graph_scope::{GraphScope, rewrite_graph_image_paths};
pub use hikari_subtitle::{AttachmentKind, LineStatus};
pub use id::{HssId, IdError, derive_line_seed, is_base32_char, lua_seed_53};
pub use import::{
    ImportError, ImportOptions, ImportedAttachment, ImportedHss, KaraokeSources, attachment_file,
    has_karaoke_tags, import_ass, is_view_state_key, section_body,
};
pub use includes::{
    IncludeError, IncludeLimits, IncludeResolver, MAX_INCLUDE_DEPTH, MAX_INCLUDED_FILES,
    MAX_TOTAL_INCLUDED_BYTES, ResolvedDocument, is_absolute_path, resolve_includes,
};
pub use karaoke::{draws_karaoke_marks, has_karaoke_marks};
pub use merge::{
    BlockKey, HssChangeKind, HssConflict, HssDiff, HssDiffRow, HssFieldChange, HssMerge,
    HssMergeRefusal, HssResolutionError, Resolution, diff_hss, merge_hss, stage_row,
};
pub use model::{
    AssBlock, AssExtraDataEntry, BlockMeta, CURRENT_ENGINE, CURRENT_VERSION, ChapterBlock,
    Collisions, EditionBlock, EffectBlock, EffectKind, ExtraItem, GraphBlock, GroupBlock,
    HashedFile, HssBlock, HssDocument, HssHeader, IncludeSpec, KanjiGroup, KaraokeBlock,
    KaraokeHighlight, KaraokeSyllable, KaraokeTag, LineBlock, LineOrigin, MotionBlock, MotionFrame,
    MuxAttachmentBlock, MuxBlock, MuxChaptersSource, MuxTrackBlock, NoteBlock, NoteKind, ParsedHss,
    PluginBlock, StandaloneComment, StyleBlock, TemplateBlock, TemplateClass, TemplateKind,
    TemplateLoop, TemplaterKind, TextDirection, UnknownBlock, VideoCheck,
};
pub use parser::{ParseLimits, parse_hss, parse_hss_with_limits};
pub use script_paths::{
    script_path_fits_ass, script_paths_of, script_paths_value, unmarked_script_paths,
};
pub use syllable_text::{SyllableCut, SyllableText, TimedKaraoke};
pub use time::{
    TimeParseError, canonical_ass_colour, extract_episode_from_filename, format_hss_number,
    format_hss_time, is_valid_ass_colour, parse_hss_number, parse_hss_time,
};
pub use tool_info::{
    QcNote, number_qc_notes, number_srv3_options, qc_note_of, qc_note_value, read_qc_note, srv3_of,
    srv3_value,
};
pub use writer::{encode_block, encode_hss, encode_with_blocks};
