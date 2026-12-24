use crate::binding::HssBinding;
use crate::edit::{HssEditError, edit_hss};
use crate::generated::{Composer, GeneratedView};
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssId};
use hikari_subtitle::{Chunked, DocumentParts, Record, SectionKind, SharedLine};
use std::collections::{BTreeSet, HashMap};

/// A change to a block that leaves the renderer less to draw.
#[derive(Debug, Clone, PartialEq)]
pub enum QuickerChange {
    StripWidth {
        from: f64,
        to: f64,
    },
    MaskSpacing {
        from: f64,
        to: f64,
    },
    Glows {
        from: usize,
        to: usize,
    },
    /// `from` is `None` when the tool works the steps out from the Line.
    ShadowSteps {
        from: Option<i32>,
        to: i32,
    },
    Loops {
        name: Option<String>,
        from: u32,
        to: u32,
    },
    /// The copies that a Repeat node of a graph makes.
    Copies {
        node: String,
        from: i64,
        to: i64,
    },
}

/// A [`QuickerChange`] that was tried, with what it gave.
#[derive(Debug, Clone, PartialEq)]
pub struct QuickerWay {
    pub change: QuickerChange,
    /// The revision of the Document that `block` and `view` were made from. They fit no other.
    pub made_from: u64,
    pub block: HssBlock,
    /// How long a picture of the source takes with the change.
    pub frame_ms: f64,
    pub lines: usize,
    /// How many other sources get other Lines from the change.
    pub other_sources: usize,
    /// All generated Lines of the file with the change.
    pub view: GeneratedView,
}

/// A source whose generated Lines alone take too long to draw for the video to keep its speed.
#[derive(Debug, Clone, PartialEq)]
pub struct SlowSource {
    pub lines: usize,
    /// How long a picture takes on average where the most Lines are on screen at once.
    pub frame_ms: f64,
    /// How long a picture may take at the video's frame rate.
    pub budget_ms: f64,
    /// The changes that make it quicker, the quickest first.
    pub ways: Vec<QuickerWay>,
    /// Whether other changes are still being tried.
    pub is_trying: bool,
}

/// Puts `block` in the place of the one with its id. Run it in a Command.
pub fn replace_block(
    document: &mut SubtitleDocument,
    block: &HssBlock,
) -> Result<(), HssEditError<()>> {
    edit_hss(document, |hss| {
        let mut blocks = hss.blocks.iter_mut();
        let known = blocks.find(|known| known.id().is_some() && known.id() == block.id());
        *known.ok_or(())? = block.clone();
        Ok(())
    })
}

type LineRecord = Record<SharedLine>;

/// The Lines that one source puts in the picture, without the rest of the Document's.
pub struct SourcesAlone {
    document: SubtitleDocument,
    without_lines: DocumentParts<SharedLine>,
    own: HashMap<HssId, Vec<LineRecord>>,
}

impl SourcesAlone {
    pub fn of(document: &SubtitleDocument) -> Option<Self> {
        let binding = HssBinding::of(document)?;
        let mut own: HashMap<HssId, Vec<LineRecord>> = HashMap::new();
        let mut without_lines = document.parts().clone();
        for section in 0..without_lines.sections.len() {
            if without_lines.sections[section].kind != SectionKind::Events {
                continue;
            }
            without_lines.sections.update_records(section, |records| {
                let mut rest = Vec::new();
                for record in records.iter() {
                    match record {
                        Record::Line(line) => {
                            if let Some(id) = binding.hss_id(line.id) {
                                own.entry(id).or_default().push(record.clone());
                            }
                        }
                        _ => rest.push(record.clone()),
                    }
                }
                *records = Chunked::from(rest);
                records.len()
            });
        }
        Some(Self {
            document: document.clone(),
            without_lines,
            own,
        })
    }

    pub fn shown(&self, view: &GeneratedView, source: &HssId) -> SubtitleDocument {
        let mut parts = self.without_lines.clone();
        let Some((binding, own)) = HssBinding::of(&self.document).zip(self.own.get(source)) else {
            return SubtitleDocument::new(parts);
        };
        let composer = Composer {
            binding,
            view,
            unseen: &BTreeSet::new(),
        };
        composer.add_styles(&mut parts);
        let mut next = parts.next_line_id;
        let own: Vec<&LineRecord> = own.iter().collect();
        let lines = composer.shown(&own, &mut next);
        let mut sections = parts.sections.iter();
        let events = sections.position(|section| section.kind == SectionKind::Events);
        if let Some(events) = events {
            parts.sections.update_records(events, |records| {
                let shown = records.iter().cloned().chain(lines);
                *records = Chunked::from(shown.collect::<Vec<_>>());
                records.len()
            });
        }
        parts.next_line_id = next;
        SubtitleDocument::new(parts)
    }
}
