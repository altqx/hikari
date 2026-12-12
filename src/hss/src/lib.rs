#![forbid(unsafe_code)]

mod diagnostics;
mod id;
mod includes;
mod model;
mod parser;
mod time;
mod writer;

pub use diagnostics::{HssDiagnostic, HssDiagnosticKind, HssPosition, HssSeverity, ReadOnlyReason};
pub use id::{HssId, IdError, derive_line_seed, is_base32_char, lua_seed_53};
pub use includes::{
    IncludeError, IncludeLimits, IncludeResolver, MAX_INCLUDE_DEPTH, MAX_INCLUDED_FILES,
    MAX_TOTAL_INCLUDED_BYTES, ResolvedDocument, resolve_includes,
};
pub use model::{
    AssBlock, AssExtraDataEntry, BlockMeta, CURRENT_ENGINE, CURRENT_VERSION, ChapterBlock,
    Collisions, EditionBlock, EffectBlock, EffectKind, ExtraItem, GraphBlock, GroupBlock,
    HashedFile, HssBlock, HssDocument, HssHeader, IncludeSpec, KanjiGroup, KaraokeBlock,
    KaraokeHighlight, KaraokeSyllable, KaraokeTag, LineBlock, LineOrigin, LineStatus, MotionBlock,
    MotionFrame, MuxAttachmentBlock, MuxBlock, MuxChaptersSource, MuxTrackBlock, NoteBlock,
    NoteKind, ParsedHss, PluginBlock, StandaloneComment, StyleBlock, TemplateBlock, TemplateClass,
    TemplateKind, TemplateLoop, TemplaterKind, TextDirection, UnknownBlock, VideoCheck,
};
pub use parser::{ParseLimits, parse_hss, parse_hss_with_limits};
pub use time::{
    TimeParseError, canonical_ass_colour, extract_episode_from_filename, format_hss_number,
    format_hss_time, is_valid_ass_colour, parse_hss_number, parse_hss_time,
};
pub use writer::{encode_block, encode_hss};
