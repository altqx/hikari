#![forbid(unsafe_code)]

mod attachments;
mod chunked;
mod document;
mod line;
mod parts;
mod records;
mod time;

pub use attachments::{AttachmentKind, encode_ass_attachment};
pub use chunked::Chunked;
pub use document::{Arranged, Document, LinePayload, PropertySlot, StyleSlot};
pub use line::{GroupMarker, Line, LineFields, LineId, LineView, LineVisibility};
pub use parts::DocumentParts;
pub use records::{
    Diagnostic, DiagnosticKind, Extradata, ExtradataEntry, FormatRecord, OpaqueRecord,
    PropertyRecord, Record, Section, SectionKind, Severity, SourceSpan, StyleRecord,
    SubtitleFormat, TextEncoding,
};
pub use time::{DocumentTime, IntField, TimeField};
