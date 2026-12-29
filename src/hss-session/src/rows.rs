use crate::binding::HssBinding;
use crate::project::{KaraokePart, Origin, OriginKind};
use crate::reconcile::text;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    EffectKind, GeneratedAssLine, GraphBlock, GraphScope, HssBlock, HssId, TemplateBlock,
    TemplateClass,
};
use hikari_subtitle::{GroupMarker, Line, LineId, LockReason};
use std::collections::{BTreeMap, HashMap};

/// Generated Lines by the id of their source, as a compile or a read-back gives them.
pub type GeneratedLines = BTreeMap<HssId, Vec<GeneratedAssLine>>;

/// The kind of a Document Line's Grid row, as `docs/ux/hss-grid.md` lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HssRowKind {
    Line,
    CommentLine,
    KaraokeBlock,
    KaraokePart(KaraokePart),
    GroupHeader,
    IncludedLine,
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
pub struct RowFacts {
    pub line: LineId,
    pub kind: HssRowKind,
    pub lock: Option<LockReason>,
    /// The included file, as written in `include:` and relative to the open file.
    pub include: Option<String>,
    pub depth: usize,
}

impl RowFacts {
    fn line(line: LineId, kind: HssRowKind, lock: Option<LockReason>, depth: usize) -> Self {
        Self {
            line,
            kind,
            lock,
            include: None,
            depth,
        }
    }
}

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

    pub fn rows(&self, document: &SubtitleDocument) -> Vec<RowFacts> {
        document
            .lines()
            .map(|line| self.origin_row(line, self.origin(line.id), line.group_depth()))
            .collect()
    }
}
