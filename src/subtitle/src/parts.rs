use crate::line::Line;
use crate::native::NativeSource;
use crate::records::{ExtradataEntry, Record, SectionKind, Sections, SubtitleFormat, TextEncoding};
use crate::time::FrameRate;
use std::sync::Arc;

/// A whole Document as plain values: what a reader produces and a Document is built from.
#[derive(Debug, Clone)]
pub struct DocumentParts<L: Clone = Line> {
    pub source: Arc<[u8]>,
    pub encoding: TextEncoding,
    pub format: SubtitleFormat,
    pub sections: Sections<L>,
    pub extradata: Vec<ExtradataEntry>,
    /// The id the next new Line gets.
    pub next_line_id: u64,
    pub frame_rate: Option<FrameRate>,
    pub native: Option<NativeSource>,
}

impl<L: Clone> DocumentParts<L> {
    /// The last Script Info value for `key`.
    pub fn script_info(&self, key: &[u8]) -> Option<&[u8]> {
        self.sections
            .iter()
            .filter(|section| section.kind == SectionKind::ScriptInfo)
            .flat_map(|section| section.records.iter())
            .filter_map(|record| match record {
                Record::Property(p) if p.key == key => Some(p.value.as_slice()),
                _ => None,
            })
            .next_back()
    }

    pub fn lines(&self) -> impl Iterator<Item = &L> {
        self.sections
            .iter()
            .flat_map(|section| section.records.iter())
            .filter_map(|record| match record {
                Record::Line(line) => Some(line),
                _ => None,
            })
    }
}
