use crate::chunked::Chunked;
use crate::line::Line;

/// A record's byte range in the source, without its line terminator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceSpan {
    pub offset: usize,
    pub length: usize,
    /// 0 for the last line, 1 for LF or CR, 2 for CRLF.
    pub terminator_length: usize,
}

impl SourceSpan {
    pub const fn end(&self) -> usize {
        self.offset + self.length
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextEncoding {
    #[default]
    Utf8,
    Utf8WithBom,
}

/// One `[Aegisub Extradata]` value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extradata {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtradataEntry {
    pub id: u32,
    pub data: Extradata,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleRecord {
    pub name: Vec<u8>,
    /// The positional fields after `Style:`, untrimmed.
    pub fields: Vec<Vec<u8>>,
    pub span: SourceSpan,
    pub inserted: bool,
    pub edited: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertyRecord {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
    pub span: SourceSpan,
    pub edited: bool,
    pub inserted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormatRecord {
    pub fields: Vec<Vec<u8>>,
    pub span: SourceSpan,
}

/// A line kept verbatim: blank lines, comments, attachment data, unknown content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpaqueRecord {
    pub span: SourceSpan,
    /// Added in the editor: written as this line.
    pub inserted: Option<Vec<u8>>,
}

/// One record of a section. `L` is the Line payload: [`Line`] in Rust, a C++ handle behind the bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record<L = Line> {
    Line(L),
    Style(StyleRecord),
    Property(PropertyRecord),
    Format(FormatRecord),
    Opaque(OpaqueRecord),
}

impl<L> Record<L> {
    pub fn map_line<M>(self, f: impl FnOnce(L) -> M) -> Record<M> {
        match self {
            Record::Line(line) => Record::Line(f(line)),
            Record::Style(r) => Record::Style(r),
            Record::Property(r) => Record::Property(r),
            Record::Format(r) => Record::Format(r),
            Record::Opaque(r) => Record::Opaque(r),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SectionKind {
    #[default]
    Preamble,
    ScriptInfo,
    Styles,
    SsaStyles,
    Events,
    Fonts,
    Graphics,
    Unknown,
    Hikari,
    Cues,
    AegisubExtradata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<L: Clone = Line> {
    pub kind: SectionKind,
    /// As authored, such as `[Events]`; empty for the preamble.
    pub header: Vec<u8>,
    pub header_span: Option<SourceSpan>,
    pub records: Chunked<Record<L>>,
}

impl<L: Clone> Default for Section<L> {
    fn default() -> Self {
        Self {
            kind: SectionKind::Preamble,
            header: Vec::new(),
            header_span: None,
            records: Chunked::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticKind {
    InvalidUtf8,
    UnsupportedEncoding,
    MalformedTime,
    MalformedEvent,
    MalformedPair,
    RepeatedSection,
    UnknownSection,
    SsaStyles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub kind: DiagnosticKind,
    pub byte_offset: usize,
    pub excerpt: Vec<u8>,
}

/// The values match HikariSub legacy's format codes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SubtitleFormat {
    PlainText = 0,
    #[default]
    Ass = 1,
    Srt = 2,
    TmPlayer = 3,
    MicroDvd = 4,
    Mpl2 = 5,
}
