#![forbid(unsafe_code)]

mod bridge;
mod include_path;

pub use bridge::{
    HssDocumentSubtitleExt, KaraokeBlockSubtitleExt, KaraokeSourcesSubtitleExt,
    LineBlockSubtitleExt, TemplateBlockSubtitleExt, ass_event_to_line,
    generated_ass_line_from_line, line_to_ass_event, section_body,
};
pub use include_path::resolve_include_path;
pub use libhss::{
    AssBlock, AssExtraDataEntry, AttachmentKind, BlockField, BlockKey, BlockMeta, CURRENT_ENGINE,
    CURRENT_VERSION, ChangeBlock, ChangePlace, Changed, ChapterBlock, ChapterParent,
    CheckDiagnostic, CheckReport, CheckSeverity, Collisions, CompileError, CompileOptions,
    CompileRun, CompiledAss, CompiledAssReadBack, EFFECT_FROM_KEY, EditionBlock, EffectBlock,
    EffectKind, ExtraItem, FsIncludeResolver, GeneratedAssLine, GeneratedOrigin, GeneratedOutput,
    GeneratorContext, GeneratorFailure, GeneratorFile, GeneratorProvider, GraphBlock, GraphScope,
    GroupBlock, HashedFile, HssBlock, HssChangeKind, HssConflict, HssDiagnostic, HssDiagnosticKind,
    HssDiff, HssDiffRow, HssDocument, HssFieldChange, HssHeader, HssId, HssMerge, HssMergeRefusal,
    HssPosition, HssResolutionError, HssSeverity, IdError, ImportError, ImportOptions,
    ImportedAttachment, ImportedHss, IncludeError, IncludeLimits, IncludeResolver, IncludeSpec,
    KanjiGroup, KaraokeBlock, KaraokeHighlight, KaraokeSources, KaraokeSyllable, KaraokeTag, Laid,
    LaidLine, LineBlock, LineChange, LineMaker, LineOrigin, LineSource, LineStatus, LiveBlocks,
    LiveSource, MAX_INCLUDE_DEPTH, MAX_INCLUDED_FILES, MAX_TOTAL_INCLUDED_BYTES, MadeFrom,
    MadePlace, MotionBlock, MotionFrame, MuxAttachmentBlock, MuxBlock, MuxChaptersSource,
    MuxTrackBlock, NamedAsset, NoopGeneratorProvider, NoteBlock, NoteKind, ParseLimits, ParsedHss,
    PlaceNumber, PlacePart, PlacedBlock, PluginBlock, Problem, ProblemKind, QcNote, ReadOnlyReason,
    Resolution, ResolvedDocument, SOURCE_STAMP_KEY, SourceLines, SourceTimes, StandaloneComment,
    StyleBlock, SyllableCut, SyllableText, TemplateBlock, TemplateClass, TemplateKind,
    TemplateLoop, TemplaterKind, TextDirection, TimeParseError, TimedKaraoke, UnknownBlock,
    VideoCheck, arrange_blocks, ass, ass_uu_decode, ass_uu_encode, attachment_file, block_line,
    canonical_ass_colour, change_place, check_source, check_source_with_resolver, compile_to_ass,
    decode_generated, derive_line_seed, describe_problem, diff_hss, draws_karaoke_marks,
    encode_block, encode_generated, encode_hss, encode_with_blocks, extract_episode_from_filename,
    field_line, format_hss_number, format_hss_time, has_changed_generated_lines, has_karaoke_marks,
    has_karaoke_tags, import_ass, include_offset_of, is_absolute_path, is_base32_char,
    is_valid_ass_colour, is_view_state_key, lay_changes, load_hashed_files, lua_seed_53, merge_hss,
    number_qc_notes, number_srv3_options, own_fonts, parse_hss, parse_hss_number, parse_hss_time,
    parse_hss_with_limits, qc_note_of, qc_note_value, read_hashed_files, read_qc_note,
    resolve_chapter_parents, resolve_includes, rewrite_graph_image_paths, script_path_fits_ass,
    script_paths_of, script_paths_value, source_folder, srv3_of, srv3_value, stage_row,
    unmarked_script_paths, verify_compiled_ass, without_source_stamp,
};
