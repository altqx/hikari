use crate::binding::HssBinding;
use crate::rows::GeneratedLines;
use hikari_document::SubtitleDocument;
use hikari_hss::{GeneratedAssLine, GeneratorFailure, HssBlock, HssId};
use hikari_subtitle::{
    Chunked, DocumentParts, IntField, Line, LineId, Record, SectionKind, SharedLine, StyleRecord,
    TimeField,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What the templates, graphs, effects and motion of an open `.hss` have made. It lives beside the
/// Document and is never part of it. Every id is a source's: the Line or karaoke block, not the
/// block that made the Lines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeneratedView {
    /// The newest finished Lines of each source. They stay while newer ones are being made.
    pub lines: Arc<GeneratedLines>,
    /// How many of a source's generated Lines come before its own. A source that isn't listed
    /// doesn't show itself in the picture: its generated Lines are there in its place.
    pub before_own: Arc<BTreeMap<HssId, usize>>,
    /// The styles that the generated Lines use and the Document doesn't have.
    pub styles: Arc<Vec<StyleRecord>>,
    /// Every source that a block makes Lines for.
    pub sources: Arc<BTreeMap<HssId, SourceState>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceState {
    /// `expected` is how many Lines are likely to come, when that is known.
    Making {
        expected: Option<usize>,
    },
    Ready,
    /// The user stopped the run. An edit starts it again.
    Stopped,
    /// At least one block made no Lines for this source.
    Failed(Vec<BlockFailure>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockFailure {
    pub block: HssId,
    pub failure: GeneratorFailure,
}

impl GeneratedView {
    pub fn is_making(&self) -> bool {
        self.sources
            .values()
            .any(|state| matches!(state, SourceState::Making { .. }))
    }

    /// Whether the picture has the source's generated Lines and not its own.
    pub fn is_replaced(&self, source: &HssId) -> bool {
        self.lines.contains_key(source) && !self.before_own.contains_key(source)
    }

    /// Every failure with the source it is about.
    pub fn failures(&self) -> impl Iterator<Item = (&HssId, &BlockFailure)> {
        self.sources.iter().flat_map(|(source, state)| {
            let failures = match state {
                SourceState::Failed(failures) => failures.as_slice(),
                _ => &[],
            };
            failures.iter().map(move |failure| (source, failure))
        })
    }
}

impl HssBinding {
    /// Whether the file has a block that makes Lines.
    pub fn makes_lines(&self) -> bool {
        let included = self.included.iter().flat_map(|included| &included.blocks);
        let blocks = self.hss.blocks.iter();
        blocks.chain(included.map(|(block, _)| block)).any(|block| {
            matches!(
                block,
                HssBlock::Template(_)
                    | HssBlock::Graph(_)
                    | HssBlock::Effect(_)
                    | HssBlock::Motion(_)
            )
        })
    }
}

/// `document` as the picture shows it: with its generated Lines where a compile puts them, except
/// those of the `unseen` sources, which show as themselves. For showing only, never to edit or save.
pub fn with_generated_lines(
    document: &SubtitleDocument,
    view: &GeneratedView,
    unseen: &BTreeSet<HssId>,
) -> SubtitleDocument {
    let Some(binding) = HssBinding::of(document).filter(|_| !view.lines.is_empty()) else {
        return document.clone();
    };
    let composer = Composer {
        binding,
        view,
        unseen,
    };
    let mut parts = document.parts().clone();
    let mut next = parts.next_line_id;
    composer.add_styles(&mut parts);
    for section in 0..parts.sections.len() {
        if parts.sections[section].kind == SectionKind::Events {
            parts.sections.update_records(section, |records| {
                let all: Vec<_> = records.iter().collect();
                *records = Chunked::from(composer.shown(&all, &mut next));
                records.len()
            });
        }
    }
    parts.next_line_id = next;
    SubtitleDocument::new(parts)
}

type Records = DocumentParts<SharedLine>;
type LineRecord = Record<SharedLine>;

pub(crate) struct Composer<'a> {
    pub binding: &'a HssBinding,
    pub view: &'a GeneratedView,
    pub unseen: &'a BTreeSet<HssId>,
}

impl Composer<'_> {
    pub fn source_of(&self, record: Option<&LineRecord>) -> Option<HssId> {
        match record? {
            Record::Line(line) => self.binding.hss_id(line.id),
            _ => None,
        }
    }

    pub fn add_styles(&self, parts: &mut Records) {
        if self.view.styles.is_empty() {
            return;
        }
        let kinds = parts.sections.iter().map(|section| section.kind);
        let styles = kinds.collect::<Vec<_>>();
        if let Some(section) = styles.iter().position(|kind| *kind == SectionKind::Styles) {
            parts.sections.update_records(section, |records| {
                for style in self.view.styles.iter() {
                    records.push(Record::Style(Box::new(style.clone())));
                }
                self.view.styles.len()
            });
        }
    }

    /// `records` with their generated Lines. `before` and `after` are the sources of the records
    /// around them: a karaoke block shows in several.
    pub fn pieces<'r>(
        &'r self,
        records: &[&'r LineRecord],
        before: Option<&HssId>,
        after: Option<&HssId>,
    ) -> Vec<Piece<'r>> {
        let sources: Vec<_> = records.iter().map(|r| self.source_of(Some(r))).collect();
        let mut pieces = Vec::with_capacity(records.len());
        for (at, record) in records.iter().enumerate() {
            let source = sources[at].as_ref();
            let made = source
                .filter(|source| !self.unseen.contains(*source))
                .and_then(|source| self.view.lines.get_key_value(source));
            let Some((source, made)) = made else {
                pieces.push(Piece::Own(record));
                continue;
            };
            let own = self.view.before_own.get(source).copied();
            let (first, rest) = made.split_at(own.unwrap_or(made.len()).min(made.len()));
            let previous = match at.checked_sub(1) {
                Some(at) => sources[at].as_ref(),
                None => before,
            };
            let following = sources.get(at + 1).map_or(after, Option::as_ref);
            if previous != Some(source) && !first.is_empty() {
                pieces.push(Piece::Made(source, Side::Before, first));
            }
            if own.is_some() {
                pieces.push(Piece::Own(record));
            }
            if following != Some(source) && !rest.is_empty() {
                pieces.push(Piece::Made(source, Side::After, rest));
            }
        }
        pieces
    }

    fn shown(&self, records: &[&LineRecord], next: &mut u64) -> Vec<LineRecord> {
        let mut shown = Vec::with_capacity(records.len());
        for piece in self.pieces(records, None, None) {
            match piece {
                Piece::Own(record) => shown.push(record.clone()),
                Piece::Made(_, _, lines) => push_generated(&mut shown, lines, next),
            }
        }
        shown
    }
}

/// Which side of a source's own Line generated Lines are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Side {
    Before,
    After,
}

pub(crate) enum Piece<'a> {
    Own(&'a LineRecord),
    Made(&'a HssId, Side, &'a [GeneratedAssLine]),
}

pub(crate) fn push_generated(
    shown: &mut Vec<LineRecord>,
    lines: &[GeneratedAssLine],
    next: &mut u64,
) {
    shown.extend(lines.iter().map(|made| {
        let line = shown_line(made, LineId(*next));
        *next += 1;
        Record::Line(SharedLine::new(line))
    }));
}

fn shown_line(made: &GeneratedAssLine, id: LineId) -> Line {
    let number = |value: i64| IntField {
        lexeme: value.to_string().into_bytes(),
        value,
    };
    let time = |value| TimeField {
        lexeme: Vec::new(),
        value,
    };
    Line {
        id,
        comment: made.comment,
        layer: number(made.layer),
        start: time(made.start),
        end: time(made.end),
        style: made.style.clone().into_bytes(),
        actor: made.actor.clone().into_bytes(),
        margin_left: number(made.margin_left),
        margin_right: number(made.margin_right),
        margin_vertical: number(made.margin_vertical),
        effect: made.effect.clone().into_bytes(),
        text: made.text.clone().into_bytes(),
        edited: true,
        inserted: true,
        ..Line::default()
    }
}
