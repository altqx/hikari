#![forbid(unsafe_code)]

mod attachments;
mod chunked;
mod document;
mod history;
mod line;
mod parts;
mod records;
mod time;

pub use attachments::{AttachmentKind, encode_ass_attachment};
pub use chunked::{ChunkSet, Chunked};
pub use document::{Arranged, Document, LinePayload, PropertySlot, StyleSlot, Touched};
pub use history::{
    BYTE_BUDGET, History, Jump, LinesTouched, MIN_STEPS, STEP_CAPACITY, Step, StepSelection,
    lines_touched,
};
pub use line::{
    GroupMarker, Line, LineFields, LineId, LineView, LineVisibility, SharedLine, same_line,
};
pub use parts::DocumentParts;
pub use records::{
    Diagnostic, DiagnosticKind, Extradata, ExtradataEntry, FormatRecord, OpaqueRecord,
    PropertyRecord, Record, Section, SectionKind, Sections, Severity, SourceSpan, StyleRecord,
    SubtitleFormat, TextEncoding,
};
pub use time::{DocumentTime, FrameRate, IntField, Provenance, TimeField};
