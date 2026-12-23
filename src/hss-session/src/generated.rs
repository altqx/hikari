use crate::binding::{HssBinding, document_styles};
use crate::rows::GeneratedLines;
use hikari_document::SubtitleDocument;
use hikari_hss::{GeneratedAssLine, GeneratorFailure, HssBlock, HssId};
use hikari_subtitle::{
    Chunked, IntField, Line, LineId, Record, SectionKind, SharedLine, StyleRecord, TimeField,
};
use std::collections::{BTreeMap, HashSet};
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
    /// Every source that a block makes Lines for.
    pub sources: Arc<BTreeMap<HssId, SourceState>>,
    /// The styles that templates and graphs made for their Lines, such as the furigana ones. A style of the file
    /// with the same name stands before it.
    pub styles: Arc<Vec<StyleRecord>>,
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

/// `document` as the picture shows it: with its generated Lines where a compile puts them. For
/// showing only, never to edit or save.
pub fn with_generated_lines(document: &SubtitleDocument, view: &GeneratedView) -> SubtitleDocument {
    let Some(binding) = HssBinding::of(document).filter(|_| !view.lines.is_empty()) else {
        return document.clone();
    };
    let mut parts = document.parts().clone();
    let mut next = parts.next_line_id;
    for section in 0..parts.sections.len() {
        if parts.sections[section].kind != SectionKind::Events {
            continue;
        }
        parts.sections.update_records(section, |records| {
            let mut shown = Vec::with_capacity(records.len());
            let mut after: Option<(HssId, &[GeneratedAssLine])> = None;
            for record in records.iter() {
                let source = match record {
                    Record::Line(line) => binding.hss_id(line.id),
                    _ => None,
                };
                if after
                    .as_ref()
                    .is_some_and(|(id, _)| Some(id) != source.as_ref())
                    && let Some((_, lines)) = after.take()
                {
                    push_generated(&mut shown, lines, &mut next);
                }
                let made = source.and_then(|id| Some((view.lines.get(&id)?.as_slice(), id)));
                let Some((made, id)) = made else {
                    shown.push(record.clone());
                    continue;
                };
                if after.is_none() {
                    let own = view.before_own.get(&id).copied().unwrap_or(made.len());
                    let (before, rest) = made.split_at(own.min(made.len()));
                    push_generated(&mut shown, before, &mut next);
                    after = Some((id.clone(), rest));
                }
                if view.before_own.contains_key(&id) {
                    shown.push(record.clone());
                }
            }
            if let Some((_, lines)) = after {
                push_generated(&mut shown, lines, &mut next);
            }
            *records = Chunked::from(shown);
            records.len()
        });
    }
    parts.next_line_id = next;
    let mut shown = SubtitleDocument::new(parts);
    add_used_styles(&mut shown, &view.styles, view.lines.values().flatten());
    shown
}

fn push_generated(shown: &mut Vec<Record<SharedLine>>, lines: &[GeneratedAssLine], next: &mut u64) {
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
