#![forbid(unsafe_code)]

mod attachments;
mod checked;
mod chunked;
mod document;
mod fxhash;
mod history;
mod line;
mod line_details;
mod native;
mod parts;
mod records;
mod style;
mod time;
mod timeline;

pub use attachments::{
    AttachedFile, AttachedFont, AttachedFontSections, AttachmentDecodeError, AttachmentInfo,
    AttachmentKind, MAX_ASS_ATTACHMENT_BYTES, attached_files, attached_fonts, attachment_bytes,
    attachment_name, attachments, decode_ass_attachment, embedding_restricted,
    encode_ass_attachment, names_windows_device, try_decode_ass_attachment,
};
pub use checked::{
    ArithmeticError, Checked, Rounding, checked_add, checked_mul, checked_sub, compare_products,
    mul_div,
};
pub use chunked::{ChunkSet, Chunked};
pub use document::{Arranged, Document, LinePayload, PropertySlot, StyleSlot, Touched};
pub use fxhash::{FxBuildHasher, FxHashMap, FxHashSet, FxHasher};
pub use history::{
    BYTE_BUDGET, History, Jump, LinesTouched, MIN_STEPS, STEP_CAPACITY, Step, StepSelection,
    lines_touched,
};
pub use line::{
    GroupMarker, Line, LineFields, LineId, LineRare, LineView, LineVisibility, SharedBytes,
    SharedLine, same_line,
};
pub use line_details::{DetailsChange, HeldDetails, LineDetails, LineStatus};
pub use native::{LockReason, LockedLine, NativeCopy, NativeFormat, NativeSource, SavePlace};
pub use parts::DocumentParts;
pub use records::{
    Diagnostic, DiagnosticKind, Extradata, ExtradataEntry, FormatRecord, OpaqueRecord,
    PropertyRecord, Record, Section, SectionKind, Sections, Severity, SourceSpan, StyleRecord,
    SubtitleFormat, TextEncoding,
};
pub use style::{
    Colour, StyleValues, decode_style, decode_styles, parse_colour, style_count, style_raw_fields,
    style_tag_value,
};
pub use time::{
    AudioSampleFrame, CompactLexeme, DocumentTime, DocumentTimeConversion, FrameRate, IntField,
    MICROS_PER_SECOND, MediaTimestamp, Provenance, Rational, TimeDelta, TimeField, TimeRange,
    VideoFrameIndex, to_document_time,
};
pub use timeline::{FrameTimeline, TimelineDiagnostic, TimelineDiagnosticKind, frame_offset};
