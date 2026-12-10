use crate::chunked::Chunked;
use crate::line::Line;
use std::ops::{Deref, Index, IndexMut};
use std::sync::Arc;

/// A record's byte range in the source, without its line terminator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceSpan {
    pub offset: usize,
    pub length: usize,
    /// 0 for the last line, 1 for LF or CR, 2 for CRLF.
    pub terminator_length: u8,
}

impl SourceSpan {
    pub const fn end(&self) -> usize {
        self.offset + self.length
    }

    pub const fn full_len(&self) -> usize {
        self.length + self.terminator_length as usize
    }

    pub const fn full_end(&self) -> usize {
        self.offset + self.full_len()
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
    pub inserted: Option<Box<[u8]>>,
}

/// One record of a section. `L` is the Line payload: [`Line`] in Rust, a C++ handle behind the bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record<L = Line> {
    Line(L),
    Style(Box<StyleRecord>),
    Property(Box<PropertyRecord>),
    Format(Box<FormatRecord>),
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

/// A Document's sections, each shared with the copies (undo steps) that haven't changed it.
/// Mutable access copies only the section it reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sections<L: Clone = Line>(Vec<Arc<Section<L>>>);

impl<L: Clone> Default for Sections<L> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<L: Clone> Sections<L> {
    pub fn push(&mut self, section: Section<L>) {
        self.0.push(Arc::new(section));
    }

    pub fn insert(&mut self, index: usize, section: Section<L>) {
        self.0.insert(index, Arc::new(section));
    }

    pub fn remove(&mut self, index: usize) -> Section<L> {
        Arc::unwrap_or_clone(self.0.remove(index))
    }

    pub fn last_mut(&mut self) -> Option<&mut Section<L>> {
        self.0.last_mut().map(Arc::make_mut)
    }

    /// Runs `change` on a copy of section `index`'s records and keeps the copy only when `change`
    /// reports a change, so a section it leaves alone stays shared.
    pub fn update_records(
        &mut self,
        index: usize,
        change: impl FnOnce(&mut Chunked<Record<L>>) -> usize,
    ) -> usize {
        let mut records = self.0[index].records.clone();
        let changed = change(&mut records);
        if changed > 0 {
            Arc::make_mut(&mut self.0[index]).records = records;
        }
        changed
    }
}

impl<L: Clone> Deref for Sections<L> {
    type Target = [Arc<Section<L>>];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<L: Clone> Index<usize> for Sections<L> {
    type Output = Section<L>;

    fn index(&self, index: usize) -> &Section<L> {
        &self.0[index]
    }
}

impl<L: Clone> IndexMut<usize> for Sections<L> {
    fn index_mut(&mut self, index: usize) -> &mut Section<L> {
        Arc::make_mut(&mut self.0[index])
    }
}

impl<L: Clone> From<Vec<Section<L>>> for Sections<L> {
    fn from(sections: Vec<Section<L>>) -> Self {
        sections.into_iter().collect()
    }
}

impl<L: Clone> From<Vec<Arc<Section<L>>>> for Sections<L> {
    fn from(sections: Vec<Arc<Section<L>>>) -> Self {
        Self(sections)
    }
}

impl<L: Clone> FromIterator<Section<L>> for Sections<L> {
    fn from_iter<I: IntoIterator<Item = Section<L>>>(iter: I) -> Self {
        Self(iter.into_iter().map(Arc::new).collect())
    }
}

impl<L: Clone> FromIterator<Arc<Section<L>>> for Sections<L> {
    fn from_iter<I: IntoIterator<Item = Arc<Section<L>>>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<L: Clone> IntoIterator for Sections<L> {
    type Item = Section<L>;
    type IntoIter =
        std::iter::Map<std::vec::IntoIter<Arc<Section<L>>>, fn(Arc<Section<L>>) -> Section<L>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter().map(Arc::unwrap_or_clone as fn(_) -> _)
    }
}

impl<'a, L: Clone> IntoIterator for &'a Sections<L> {
    type Item = &'a Arc<Section<L>>;
    type IntoIter = std::slice::Iter<'a, Arc<Section<L>>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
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

#[cfg(all(test, target_pointer_width = "64"))]
mod size_tests {
    use super::*;
    use crate::line::SharedLine;
    use std::mem::size_of;

    #[test]
    fn record_sizes_stay_compact() {
        assert_eq!(size_of::<SourceSpan>(), 24);
        assert_eq!(size_of::<OpaqueRecord>(), 40);
        assert_eq!(size_of::<FormatRecord>(), 48);
        assert_eq!(size_of::<PropertyRecord>(), 80);
        assert_eq!(size_of::<StyleRecord>(), 80);
        assert_eq!(size_of::<Record<Box<Line>>>(), 48);
        assert_eq!(size_of::<Section<Box<Line>>>(), 96);
        assert_eq!(size_of::<Record<Arc<Line>>>(), 48);
        assert_eq!(size_of::<Section<Arc<Line>>>(), 96);
        assert_eq!(size_of::<SharedLine>(), 40);
        assert_eq!(size_of::<Record<SharedLine>>(), 48);
        assert_eq!(size_of::<Section<SharedLine>>(), 96);
    }
}
