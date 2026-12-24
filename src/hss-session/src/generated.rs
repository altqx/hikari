use crate::binding::{HssBinding, document_styles};
use crate::project::{KaraokePart, OriginKind, effective_styles};
use crate::rows::GeneratedLines;
use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    CompileOptions, GeneratedAssLine, GeneratedOrigin, GeneratorFailure, HssBlock, HssDocument,
    HssId, NoopGeneratorProvider, compile_to_ass,
};
use hikari_subtitle::{
    Chunked, DocumentParts, IntField, Line, LineId, Record, SectionKind, SharedLine, StyleRecord,
    TimeField,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
    /// How each source's `lines` came about. A source whose Lines were read back from a compiled ASS isn't in it.
    pub made: Arc<BTreeMap<HssId, Arc<MadeLines>>>,
}

/// The Lines of one source before its changes, and what the changes did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MadeLines {
    /// What each block gave, in the order they were asked.
    pub calls: Arc<Vec<BlockLines>>,
    /// Where each of the source's shown Lines comes from.
    pub origins: Vec<GeneratedOrigin>,
    /// The made Lines that a change removes, by number, with the change.
    pub removed: Vec<(usize, HssId)>,
    /// The changes that are in Lines read back from a compiled ASS, so that nobody can say in which.
    pub read_with: Vec<HssId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockLines {
    pub block: HssId,
    /// `None` when the block made nothing because it failed or can't run.
    pub lines: Option<Vec<GeneratedAssLine>>,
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

    /// The view after an edit: its Lines stay to be shown, but none are made for the Document as it is now.
    pub fn outdated(mut self) -> Self {
        for state in Arc::make_mut(&mut self.sources).values_mut() {
            if *state == SourceState::Ready {
                *state = SourceState::Making { expected: None };
            }
        }
        self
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
    /// The included blocks, then the file's own, with karaoke blocks as a save writes them now. Other Lines are as they
    /// were read.
    pub fn blocks(&self) -> impl Iterator<Item = &HssBlock> {
        let removed = self.removed_karaoke();
        let own = self.hss.blocks.iter();
        let own = own.filter_map(move |block| match block.id() {
            Some(id) if removed.contains(id) => None,
            Some(id) => Some(self.karaoke.blocks.get(id).map_or(block, Arc::as_ref)),
            None => Some(block),
        });
        self.included_blocks()
            .chain(own)
            .chain(self.added_karaoke())
    }

    fn included_blocks(&self) -> impl Iterator<Item = &HssBlock> {
        let included = self.included.iter().flat_map(|included| &included.blocks);
        included.map(|(block, _)| block)
    }

    /// Whether the file has a block that makes Lines.
    pub fn makes_lines(&self) -> bool {
        self.included_blocks()
            .chain(&self.hss.blocks)
            .any(is_generator)
    }
}

pub(crate) fn is_generator(block: &HssBlock) -> bool {
    matches!(
        block,
        HssBlock::Template(_) | HssBlock::Graph(_) | HssBlock::Effect(_) | HssBlock::Motion(_)
    )
}

/// Adds each of `styles` that `lines` use and `document` doesn't have.
pub(crate) fn add_used_styles<'a>(
    document: &mut SubtitleDocument,
    styles: &[StyleRecord],
    lines: impl Iterator<Item = &'a GeneratedAssLine>,
) {
    if styles.is_empty() {
        return;
    }
    let used: HashSet<&[u8]> = lines.map(|line| line.style.as_bytes()).collect();
    let own = document_styles(document).into_iter();
    let mut known: HashSet<Vec<u8>> = own.map(|style| style.name.clone()).collect();
    for style in styles {
        if used.contains(&*style.name) && known.insert(style.name.clone()) {
            document.append_style(style.fields.clone());
        }
    }
}

impl HssBinding {
    /// What the file's `.ass` holds before its first Line: Script Info, styles, and the Comment Lines of its
    /// templates and graphs.
    pub fn before_lines(&self) -> Option<SubtitleDocument> {
        let comes_first = |block: &&HssBlock| {
            matches!(
                block,
                HssBlock::Template(_) | HssBlock::Graph(_) | HssBlock::Ass(_)
            )
        };
        let blocks = self.included_blocks().chain(&self.hss.blocks);
        let styles = effective_styles(&self.hss, self.included.as_deref());
        let styles = styles.into_iter().map(HssBlock::Style);
        let mut header = self.hss.header.clone();
        header.includes.clear();
        let head = HssDocument {
            header,
            blocks: styles.chain(blocks.filter(comes_first).cloned()).collect(),
            ..HssDocument::new(self.hss.header.seed.clone()?)
        };
        let options = CompileOptions {
            include_sources_for_aegisub: true,
            ..CompileOptions::default()
        };
        let compiled = compile_to_ass(&head, None, &NoopGeneratorProvider, &options).ok()?;
        Some(SubtitleDocument::new(
            load_ass(&compiled.ass_bytes).document,
        ))
    }
}

/// `document` as the picture shows it: with its generated Lines where a compile puts them, except
/// those of the `unseen` sources, which show as themselves. A generated Line has a Line of its source in `generated_from`. For showing only, never to edit or save.
pub fn with_generated_lines(
    document: &SubtitleDocument,
    view: &GeneratedView,
    unseen: &BTreeSet<HssId>,
) -> SubtitleDocument {
    let binding = HssBinding::of(document);
    let Some(binding) = binding.filter(|b| !view.lines.is_empty() || b.shows_karaoke()) else {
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

/// How many Lines a compile gives for each Line of `document`. Generated Lines count at a Line of
/// their source. `comments` counts Comment Lines too.
pub fn compiled_line_counts(
    document: &SubtitleDocument,
    view: &GeneratedView,
    comments: bool,
) -> HashMap<LineId, usize> {
    let mut counts = HashMap::new();
    let Some(binding) = HssBinding::of(document) else {
        return counts;
    };
    let composer = Composer {
        binding,
        view,
        unseen: &BTreeSet::new(),
    };
    for section in document.parts().sections.iter() {
        let lines = section.records.iter();
        let lines: Vec<_> = lines.filter(|r| matches!(r, Record::Line(_))).collect();
        for piece in composer.pieces(&lines, None, None) {
            let (line, count) = match piece {
                Piece::Own(record) => {
                    let Record::Line(line) = &*record else {
                        continue;
                    };
                    let is_written = comments || !(line.comment || line.unparsed);
                    (line.id, usize::from(is_written))
                }
                Piece::Made(_, _, made, of) => {
                    let written = made.iter().filter(|line| comments || !line.comment);
                    (line_id(of), written.count())
                }
            };
            *counts.entry(line).or_default() += count;
        }
    }
    counts
}

fn style_names(parts: &Records) -> impl Iterator<Item = Vec<u8>> {
    let records = parts
        .sections
        .iter()
        .flat_map(|section| section.records.iter());
    records.filter_map(|record| match record {
        Record::Style(style) => Some(style.name.clone()),
        _ => None,
    })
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
            let own: HashSet<Vec<u8>> = style_names(parts).collect();
            let added = self.view.styles.iter();
            let added: Vec<_> = added.filter(|style| !own.contains(&style.name)).collect();
            parts.sections.update_records(section, |records| {
                for style in &added {
                    records.push(Record::Style(Box::new(StyleRecord::clone(style))));
                }
                added.len()
            });
        }
    }

    /// A karaoke Line shows readings, highlights and inline-fx in the app only.
    fn rendered<'r>(&self, record: &'r LineRecord) -> Cow<'r, LineRecord> {
        let text = match record {
            Record::Line(line) => self.binding.rendered_karaoke(line),
            _ => None,
        };
        match (record, text) {
            (Record::Line(line), Some(text)) => Cow::Owned(Record::Line(SharedLine::new(Line {
                text: text.into_bytes(),
                ..Line::clone(line)
            }))),
            _ => Cow::Borrowed(record),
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
                pieces.push(Piece::Own(self.rendered(record)));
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
                pieces.push(Piece::Made(source, Side::Before, first, record));
            }
            if own.is_some() {
                pieces.push(Piece::Own(self.rendered(record)));
            }
            if following != Some(source) && !rest.is_empty() {
                pieces.push(Piece::Made(source, Side::After, rest, record));
            }
        }
        pieces
    }

    fn part_lines(&self, records: &[&LineRecord]) -> PartLines {
        let shown = |record: &&LineRecord| {
            let line = line_id(record);
            let origin = self.binding.origin(line)?;
            let part = match origin.kind {
                OriginKind::KaraokePart(part) => Some(part),
                OriginKind::Karaoke { .. } => None,
                _ => return None,
            };
            Some(((origin.id.clone(), part), line))
        };
        records.iter().filter_map(shown).collect()
    }

    pub fn shown(&self, records: &[&LineRecord], next: &mut u64) -> Vec<LineRecord> {
        let part_lines = self.part_lines(records);
        let mut shown = Vec::with_capacity(records.len());
        for piece in self.pieces(records, None, None) {
            match piece {
                Piece::Own(record) => shown.push(record.into_owned()),
                Piece::Made(source, _, lines, of) => {
                    let source_line = |made: &GeneratedAssLine| {
                        let of_part = part_lines.get(&(source.clone(), part_of(made)));
                        of_part.copied().unwrap_or_else(|| line_id(of))
                    };
                    push_generated(&mut shown, lines, source_line, next);
                }
            }
        }
        shown
    }
}

type PartLines = HashMap<(HssId, Option<KaraokePart>), LineId>;

fn part_of(made: &GeneratedAssLine) -> Option<KaraokePart> {
    let place = made.place.as_ref()?;
    [KaraokePart::Kanji, KaraokePart::Translation]
        .into_iter()
        .find(|part| place.has_word(part.word()))
}

fn line_id(record: &LineRecord) -> LineId {
    match record {
        Record::Line(line) => line.id,
        _ => LineId(0),
    }
}

/// Which side of a source's own Line generated Lines are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Side {
    Before,
    After,
}

pub(crate) enum Piece<'a> {
    Own(Cow<'a, LineRecord>),
    /// With one of the source's own records beside them.
    Made(&'a HssId, Side, &'a [GeneratedAssLine], &'a LineRecord),
}

pub(crate) fn push_generated(
    shown: &mut Vec<LineRecord>,
    lines: &[GeneratedAssLine],
    source: impl Fn(&GeneratedAssLine) -> LineId,
    next: &mut u64,
) {
    shown.extend(lines.iter().map(|made| {
        let line = Line {
            generated_from: source(made),
            ..shown_line(made, LineId(*next))
        };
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
