use crate::binding::HssBinding;
use crate::project::{KaraokePart, Origin, OriginKind};
use hikari_ass::KARA_FROM_KEY;
use hikari_document::SubtitleDocument;
use hikari_grid_core::RowKind;
use hikari_hss::{
    EFFECT_FROM_KEY, EffectKind, GeneratedAssLine, HssBlock, HssId, TemplateClass, has_karaoke_tags,
};
use hikari_subtitle::{DocumentTime, GroupMarker, Line, LineId};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Generated Lines by the id of the block that made them, as a compile or a read-back gives them.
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

/// Why a row can't be edited in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockReason {
    Included,
    Karaoke,
    KaraokePart,
    Generated,
}

/// What made a generated run, for the run row's "template syl · Romaji".
#[derive(Debug, Clone, PartialEq)]
pub enum Generator {
    Template { class: TemplateClass, style: String },
    Graph { name: String },
    Effect(EffectKind),
    Motion { frames: usize },
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedRun {
    pub generator: Generator,
    pub count: usize,
    pub start: DocumentTime,
    pub end: DocumentTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowRef {
    Line(LineId),
    Group { id: HssId, name: String },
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

const MAX_GROUP_DEPTH: usize = 64;

struct Groups<'a> {
    by_id: HashMap<&'a HssId, (&'a str, Option<&'a HssId>)>,
    open: Vec<&'a HssId>,
}

impl<'a> Groups<'a> {
    fn chain(&self, innermost: &'a HssId) -> Vec<&'a HssId> {
        let mut chain = vec![innermost];
        while chain.len() < MAX_GROUP_DEPTH
            && let Some((_, Some(parent))) = chain.last().and_then(|id| self.by_id.get(id))
            && !chain.contains(parent)
        {
            chain.push(parent);
        }
        chain.reverse();
        chain
    }

    fn enter(&mut self, group: Option<&'a HssId>, rows: &mut Vec<RowFacts>) -> usize {
        let chain = group.map(|g| self.chain(g)).unwrap_or_default();
        let shared = self
            .open
            .iter()
            .zip(&chain)
            .take_while(|(a, b)| a == b)
            .count();
        for (depth, id) in chain.iter().enumerate().skip(shared) {
            let name = self.by_id.get(id).map_or("", |(name, _)| name);
            rows.push(RowFacts {
                row: RowRef::Group {
                    id: (*id).clone(),
                    name: name.to_owned(),
                },
                kind: HssRowKind::GroupHeader,
                lock: None,
                include: None,
                depth,
                run: None,
            });
        }
        self.open = chain;
        self.open.len()
    }
}

impl HssBinding {
    fn generator_for(&self, source: &HssId) -> Generator {
        let blocks = &self.hss.blocks;
        let source_block = blocks.iter().find(|b| b.id() == Some(source)).or_else(|| {
            self.included
                .iter()
                .flat_map(|i| i.blocks.iter().map(|(b, _)| b))
                .find(|b| b.id() == Some(source))
        });
        for block in blocks {
            match block {
                HssBlock::Effect(e) if e.sources.contains(source) => {
                    return Generator::Effect(e.kind.clone());
                }
                HssBlock::Motion(m) if m.sources.contains(source) => {
                    return Generator::Motion {
                        frames: m.track.len(),
                    };
                }
                _ => {}
            }
        }
        let style = match source_block {
            Some(HssBlock::Karaoke(k)) => &k.style,
            Some(HssBlock::Line(l)) => &l.style,
            _ => return Generator::Unknown,
        };
        if matches!(source_block, Some(HssBlock::Karaoke(_)))
            && let Some(template) = blocks.iter().find_map(|b| match b {
                HssBlock::Template(t)
                    if t.all || t.styles.is_empty() || t.styles.iter().any(|s| s == style) =>
                {
                    Some(t)
                }
                _ => None,
            })
        {
            return Generator::Template {
                class: template.class,
                style: style.clone(),
            };
        }
        blocks
            .iter()
            .find_map(|b| match b {
                HssBlock::Graph(g) if g.style.as_ref().is_none_or(|s| s == style) => {
                    Some(Generator::Graph {
                        name: g.name.clone(),
                    })
                }
                _ => None,
            })
            .unwrap_or(Generator::Unknown)
    }

    fn origin_row(&self, line: &Line, origin: Option<&Origin>, depth: usize) -> RowFacts {
        let lock = origin.and_then(Self::lock_of);
        match origin.map(|origin| &origin.kind) {
            Some(OriginKind::Karaoke { .. }) => {
                RowFacts::line(line.id, HssRowKind::KaraokeBlock, lock, depth)
            }
            Some(OriginKind::KaraokePart(part)) => {
                RowFacts::line(line.id, HssRowKind::KaraokePart(*part), lock, depth)
            }
            Some(OriginKind::Included { file }) => RowFacts {
                include: Some(file.clone()),
                ..RowFacts::line(line.id, HssRowKind::IncludedLine, lock, depth)
            },
            Some(OriginKind::Own { .. }) | None if line.comment => {
                RowFacts::line(line.id, HssRowKind::CommentLine, None, depth)
            }
            Some(OriginKind::Own { .. }) | None => {
                RowFacts::line(line.id, HssRowKind::Line, None, depth)
            }
        }
    }

    fn group_of(&self, origin: Option<&Origin>) -> Option<&HssId> {
        let id = &origin?.id;
        self.hss.blocks.iter().find_map(|b| match b {
            HssBlock::Line(l) if &l.id == id => l.group.as_ref(),
            HssBlock::Karaoke(k) if &k.id == id => k.group.as_ref(),
            _ => None,
        })
    }

    fn push_run(
        &self,
        rows: &mut Vec<RowFacts>,
        source: LineId,
        id: &HssId,
        generated: Option<&GeneratedLines>,
        depth: usize,
    ) {
        let Some(output) = generated.and_then(|g| g.get(id)).filter(|o| !o.is_empty()) else {
            return;
        };
        rows.push(RowFacts {
            row: RowRef::GeneratedRun { source },
            kind: HssRowKind::GeneratedRun,
            lock: Some(LockReason::Generated),
            include: None,
            depth,
            run: Some(GeneratedRun {
                generator: self.generator_for(id),
                count: output.len(),
                start: output.iter().map(|g| g.start).min().unwrap_or_default(),
                end: output.iter().map(|g| g.end).max().unwrap_or_default(),
            }),
        });
        rows.extend((0..output.len()).map(|index| RowFacts {
            row: RowRef::GeneratedLine { source, index },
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
        let mut groups = Groups {
            by_id: self
                .hss
                .blocks
                .iter()
                .filter_map(|b| match b {
                    HssBlock::Group(g) => Some((&g.id, (g.name.as_str(), g.parent.as_ref()))),
                    _ => None,
                })
                .collect(),
            open: Vec::new(),
        };
        let sources: HashMap<LineId, &HssId> = generated
            .into_iter()
            .flat_map(|g| g.keys())
            .filter_map(|id| self.line_of(id).map(|line| (line, id)))
            .collect();

        let mut rows = Vec::with_capacity(document.lines().size_hint().0);
        let mut pending: Option<(LineId, &HssId, usize)> = None;
        for line in document.lines() {
            let line: &Line = line;
            let origin = self.origins.get(&line.id);
            if let Some((source, id, depth)) = pending
                && origin.map(|origin| &origin.id) != Some(id)
            {
                self.push_run(&mut rows, source, id, generated, depth);
                pending = None;
            }
            let included = matches!(
                origin.map(|origin| &origin.kind),
                Some(OriginKind::Included { .. })
            );
            let depth = groups.enter(
                if included {
                    None
                } else {
                    self.group_of(origin)
                },
                &mut rows,
            );
            rows.push(self.origin_row(line, origin, depth));
            if let Some(id) = sources.get(&line.id) {
                pending = Some((line.id, id, depth));
            }
        }
        if let Some((source, id, depth)) = pending {
            self.push_run(&mut rows, source, id, generated, depth);
        }
        rows
    }
}

fn effect_is(effect: &str, word: &str) -> bool {
    effect == word
        || effect
            .strip_prefix(word)
            .is_some_and(|rest| rest.starts_with(' '))
}

/// Infers the rows of an `.ass` Document as ASS import reads its Lines; template, code and graph Lines aren't rows.
pub fn infer_ass_rows(document: &SubtitleDocument) -> Vec<RowFacts> {
    let lines: Vec<&Line> = document.lines().map(|l| &**l).collect();
    let mut template_all = false;
    let mut selected_styles: HashSet<&[u8]> = HashSet::new();
    for line in lines.iter().filter(|l| l.comment) {
        let effect = String::from_utf8_lossy(&line.effect);
        let effect = effect.trim();
        if effect_is(effect, "template") || effect_is(effect, "code") {
            if effect.split_whitespace().any(|t| t == "all") {
                template_all = true;
            } else {
                selected_styles.insert(&line.style);
            }
        } else if effect_is(effect, "graph") {
            selected_styles.insert(&line.style);
        }
    }

    lines
        .iter()
        .filter_map(|line| {
            let effect = String::from_utf8_lossy(&line.effect);
            let effect = effect.trim();
            let depth = line.outer_groups.len() + usize::from(line.group != GroupMarker::None);
            if line.group == GroupMarker::Description {
                return Some(RowFacts::line(
                    line.id,
                    HssRowKind::GroupHeader,
                    None,
                    line.outer_groups.len(),
                ));
            }
            if line.comment
                && (effect_is(effect, "template")
                    || effect_is(effect, "code")
                    || effect_is(effect, "graph"))
            {
                return None;
            }
            let linked = line
                .extra
                .iter()
                .any(|e| e.key == KARA_FROM_KEY || e.key == EFFECT_FROM_KEY);
            if line.generated_from != LineId(0) || linked || effect_is(effect, "fx") {
                return Some(RowFacts::line(
                    line.id,
                    HssRowKind::GeneratedLine,
                    Some(LockReason::Generated),
                    depth,
                ));
            }
            let karaoke_effect = effect.is_empty() || effect.eq_ignore_ascii_case("karaoke");
            let karaoke = if line.comment {
                effect.eq_ignore_ascii_case("karaoke")
                    && (template_all || selected_styles.contains(line.style.as_slice()))
            } else {
                karaoke_effect && has_karaoke_tags(&String::from_utf8_lossy(&line.text))
            };
            let kind = if karaoke {
                HssRowKind::KaraokeBlock
            } else if line.comment {
                HssRowKind::CommentLine
            } else {
                HssRowKind::Line
            };
            Some(RowFacts::line(line.id, kind, None, depth))
        })
        .collect()
}
