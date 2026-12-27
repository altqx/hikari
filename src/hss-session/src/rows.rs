use crate::binding::HssBinding;
use crate::line_kinds::{LineKind, LineKinds};
use crate::project::{KaraokePart, Origin, OriginKind};
use crate::reconcile::text;
use hikari_document::SubtitleDocument;
use hikari_grid_core::RowKind;
use hikari_hss::{
    EffectKind, GeneratedAssLine, GraphBlock, GraphScope, HssBlock, HssId, TemplateBlock,
    TemplateClass,
};
use hikari_subtitle::{DocumentTime, GroupMarker, Line, LineId, LockReason};
use std::collections::{BTreeMap, HashMap};

/// Generated Lines by the id of their source, as a compile or a read-back gives them.
pub type GeneratedLines = BTreeMap<HssId, Vec<GeneratedAssLine>>;

/// The kind of a Grid row, as `docs/ux/hss-grid.md` lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HssRowKind {
    Line,
    CommentLine,
    KaraokeBlock,
    KaraokePart(KaraokePart),
    GroupHeader,
    GeneratedRun,
    GeneratedLine,
    IncludedLine,
}

/// A [`HssRowKind`] in `hikari-grid-core`'s terms: a karaoke part is a `KaraokeBlock` row with `is_part`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GridRowKind {
    pub kind: RowKind,
    pub is_part: bool,
}

impl HssRowKind {
    pub const fn to_grid_row_kind(self) -> GridRowKind {
        let (kind, is_part) = match self {
            Self::Line => (RowKind::Dialogue, false),
            Self::CommentLine => (RowKind::Comment, false),
            Self::KaraokeBlock => (RowKind::KaraokeBlock, false),
            Self::KaraokePart(_) => (RowKind::KaraokeBlock, true),
            Self::GroupHeader => (RowKind::GroupHeader, false),
            Self::GeneratedRun => (RowKind::FoldedRun, false),
            Self::GeneratedLine => (RowKind::GeneratedLine, false),
            Self::IncludedLine => (RowKind::IncludedLine, false),
        };
        GridRowKind { kind, is_part }
    }
}

/// What makes Lines of a source, for its label.
#[derive(Debug, Clone, PartialEq)]
pub enum Generator {
    Template { class: TemplateClass, style: String },
    Graph { name: String },
    Effect(EffectKind),
    Motion { frames: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedRun {
    pub generators: Vec<Generator>,
    pub count: usize,
    pub start: DocumentTime,
    pub end: DocumentTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowRef {
    Line(LineId),
    GeneratedRun { source: LineId },
    GeneratedLine { source: LineId, index: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowFacts {
    pub row: RowRef,
    pub kind: HssRowKind,
    pub lock: Option<LockReason>,
    /// The included file, as written in `include:` and relative to the open file.
    pub include: Option<String>,
    pub depth: usize,
    pub run: Option<GeneratedRun>,
}

impl RowFacts {
    fn line(line: LineId, kind: HssRowKind, lock: Option<LockReason>, depth: usize) -> Self {
        Self {
            row: RowRef::Line(line),
            kind,
            lock,
            include: None,
            depth,
            run: None,
        }
    }
}

/// Finds what makes the Lines of a source.
struct Makers<'a> {
    sources: HashMap<&'a HssId, &'a HssBlock>,
    by_source: HashMap<&'a HssId, Generator>,
    templates: Vec<&'a TemplateBlock>,
    graphs: Vec<(&'a GraphBlock, GraphScope)>,
}

impl<'a> Makers<'a> {
    fn of(binding: &'a HssBinding) -> Self {
        let mut makers = Self {
            sources: HashMap::new(),
            by_source: HashMap::new(),
            templates: Vec::new(),
            graphs: Vec::new(),
        };
        for block in binding.blocks() {
            if let Some(id) = block.id() {
                makers.sources.insert(id, block);
            }
        }
        for block in binding.blocks() {
            let (sources, generator) = match block {
                HssBlock::Effect(e) => (&e.sources, Generator::Effect(e.kind.clone())),
                HssBlock::Motion(m) => {
                    let frames = m.track.len();
                    (&m.sources, Generator::Motion { frames })
                }
                HssBlock::Template(t) => {
                    makers.templates.push(t);
                    continue;
                }
                HssBlock::Graph(g) => {
                    makers.graphs.push((g, g.scope()));
                    continue;
                }
                _ => continue,
            };
            for source in sources {
                makers
                    .by_source
                    .entry(source)
                    .or_insert_with(|| generator.clone());
            }
        }
        makers
    }

    /// The effect or motion alone, or else the first template and every graph.
    fn makers_of(&self, source: &HssId, line: &Line) -> Vec<Generator> {
        if let Some(generator) = self.by_source.get(source) {
            return vec![generator.clone()];
        }
        let karaoke = match self.sources.get(source) {
            Some(HssBlock::Karaoke(karaoke)) => Some(karaoke),
            _ => None,
        };
        let template = karaoke.and_then(|karaoke| {
            let style = &karaoke.style;
            let mut templates = self.templates.iter();
            let template = templates.find(|template| template.selects(style))?;
            Some(Generator::Template {
                class: template.class,
                style: style.clone(),
            })
        });
        let runs = |(_, scope): &&(_, GraphScope)| match karaoke {
            Some(karaoke) => scope.takes_karaoke(source, [karaoke.style.as_str()]),
            None => scope.takes_line(source, &text(&line.style), &text(&line.effect)),
        };
        let graphs = self.graphs.iter().filter(runs);
        let graphs = graphs.map(|(graph, _)| Generator::Graph {
            name: graph.name.clone(),
        });
        template.into_iter().chain(graphs).collect()
    }
}

/// Where the Lines made for one source belong.
#[derive(Debug, Clone, PartialEq)]
pub struct RunPlace<'a> {
    pub id: &'a HssId,
    pub source: LineId,
    /// The source itself, or the last part of its karaoke block.
    pub last: LineId,
    pub generators: Vec<Generator>,
}

impl HssBinding {
    /// The places of the runs of these sources, in Document order.
    pub fn run_places<'a>(
        &self,
        document: &SubtitleDocument,
        sources: impl IntoIterator<Item = &'a HssId>,
    ) -> Vec<RunPlace<'a>> {
        let sources = self.lines_of(sources.into_iter().collect());
        if sources.is_empty() {
            return Vec::new();
        }
        let makers = Makers::of(self);
        let mut places: Vec<RunPlace<'a>> = Vec::with_capacity(sources.len());
        let mut open = false;
        for line in document.lines() {
            if let Some(&id) = sources.get(&line.id) {
                places.push(RunPlace {
                    id,
                    source: line.id,
                    last: line.id,
                    generators: makers.makers_of(id, line),
                });
                open = true;
            } else if open && let Some(place) = places.last_mut() {
                open = self.origin(line.id).map(|origin| &origin.id) == Some(place.id);
                if open {
                    place.last = line.id;
                }
            }
        }
        places
    }

    fn origin_row(&self, line: &Line, origin: Option<&Origin>, depth: usize) -> RowFacts {
        let lock = origin.and_then(Self::lock_of_origin);
        match origin.map(|origin| &origin.kind) {
            Some(OriginKind::Included { file, .. }) if line.group == GroupMarker::Description => {
                RowFacts {
                    include: Some(file.clone()),
                    ..RowFacts::line(line.id, HssRowKind::GroupHeader, lock, depth)
                }
            }
            _ if line.group == GroupMarker::Description => {
                RowFacts::line(line.id, HssRowKind::GroupHeader, None, depth)
            }
            Some(OriginKind::Karaoke { .. }) => {
                RowFacts::line(line.id, HssRowKind::KaraokeBlock, lock, depth)
            }
            Some(OriginKind::KaraokePart(part)) => {
                RowFacts::line(line.id, HssRowKind::KaraokePart(*part), lock, depth)
            }
            Some(OriginKind::Included { file, .. }) => RowFacts {
                include: Some(file.clone()),
                ..RowFacts::line(line.id, HssRowKind::IncludedLine, lock, depth)
            },
            Some(OriginKind::Own { .. } | OriginKind::Group { .. }) | None if line.comment => {
                RowFacts::line(line.id, HssRowKind::CommentLine, None, depth)
            }
            Some(OriginKind::Own { .. } | OriginKind::Group { .. }) | None => {
                RowFacts::line(line.id, HssRowKind::Line, None, depth)
            }
        }
    }

    fn push_run(
        &self,
        rows: &mut Vec<RowFacts>,
        source: &Line,
        id: &HssId,
        made: Option<&(&GeneratedLines, Makers<'_>)>,
        depth: usize,
    ) {
        let Some((generated, makers)) = made else {
            return;
        };
        let Some(output) = generated.get(id).filter(|output| !output.is_empty()) else {
            return;
        };
        rows.push(RowFacts {
            row: RowRef::GeneratedRun { source: source.id },
            kind: HssRowKind::GeneratedRun,
            lock: Some(LockReason::Generated),
            include: None,
            depth,
            run: Some(GeneratedRun {
                generators: makers.makers_of(id, source),
                count: output.len(),
                start: output.iter().map(|g| g.start).min().unwrap_or_default(),
                end: output.iter().map(|g| g.end).max().unwrap_or_default(),
            }),
        });
        rows.extend((0..output.len()).map(|index| RowFacts {
            row: RowRef::GeneratedLine {
                source: source.id,
                index,
            },
            kind: HssRowKind::GeneratedLine,
            lock: Some(LockReason::Generated),
            include: None,
            depth: depth + 1,
            run: None,
        }));
    }

    /// The Grid's rows for `document` in order, with each source's `generated` output after it.
    pub fn rows(
        &self,
        document: &SubtitleDocument,
        generated: Option<&GeneratedLines>,
    ) -> Vec<RowFacts> {
        let sources = self.lines_of(generated.into_iter().flat_map(|g| g.keys()).collect());
        let made = generated.map(|generated| (generated, Makers::of(self)));

        let mut rows = Vec::with_capacity(document.lines().size_hint().0);
        let mut pending: Option<(&Line, &HssId, usize)> = None;
        for line in document.lines() {
            let line: &Line = line;
            let origin = self.origin(line.id);
            if let Some((source, id, depth)) = pending
                && origin.map(|origin| &origin.id) != Some(id)
            {
                self.push_run(&mut rows, source, id, made.as_ref(), depth);
                pending = None;
            }
            let depth = line.group_depth();
            rows.push(self.origin_row(line, origin, depth));
            if let Some(id) = sources.get(&line.id) {
                pending = Some((line, id, depth));
            }
        }
        if let Some((source, id, depth)) = pending {
            self.push_run(&mut rows, source, id, made.as_ref(), depth);
        }
        rows
    }
}

/// Infers the rows of an `.ass` Document as ASS import reads its Lines; template, code and graph Lines aren't rows.
pub fn infer_ass_rows(document: &SubtitleDocument) -> Vec<RowFacts> {
    let kinds = LineKinds::of(document);
    document
        .lines()
        .filter_map(|line| {
            let depth = line.outer_groups().len() + usize::from(line.group != GroupMarker::None);
            let (kind, lock, depth) = match kinds.kind(line) {
                LineKind::Template => return None,
                LineKind::Group => (HssRowKind::GroupHeader, None, line.outer_groups().len()),
                LineKind::Generated => (
                    HssRowKind::GeneratedLine,
                    Some(LockReason::Generated),
                    depth,
                ),
                LineKind::Karaoke | LineKind::KaraokePart => {
                    (HssRowKind::KaraokeBlock, None, depth)
                }
                LineKind::Comment => (HssRowKind::CommentLine, None, depth),
                LineKind::Line => (HssRowKind::Line, None, depth),
            };
            Some(RowFacts::line(line.id, kind, lock, depth))
        })
        .collect()
}
