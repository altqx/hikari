#![forbid(unsafe_code)]

mod chunked;
mod line;
mod parts;
mod records;
mod time;

pub use chunked::Chunked;
pub use line::{GroupMarker, Line, LineFields, LineId, LineView, LineVisibility};
pub use parts::DocumentParts;
pub use records::{
    Diagnostic, DiagnosticKind, Extradata, ExtradataEntry, FormatRecord, OpaqueRecord,
    PropertyRecord, Record, Section, SectionKind, Severity, SourceSpan, StyleRecord,
    SubtitleFormat, TextEncoding,
};
pub use time::{DocumentTime, IntField, TimeField};
