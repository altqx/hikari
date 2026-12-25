use std::collections::{BTreeMap, BTreeSet, HashSet};

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_hss::{BlockMeta, GraphBlock, HssBlock, HssDocument, HssId, derive_line_seed};
use hikari_hss_session::{HssBinding, edit_hss, insert_block, shown_style_name};
use hikari_subtitle::{Line, LineId};

use crate::eval::graph_candidates;
use crate::graph::{
    DocumentGraph, GraphLineRef, GraphTarget, NodeGraph, graph_json, graph_name_of, line_ref,
    parse_graph, resolve_line_refs,
};
use crate::image_source::{ImageSourcePort, populate_graph_image_hashes};

/// Block ids stand above every real Line's id, and stay exact as a JavaScript number.
const FIRST_BLOCK_ID: u64 = 1 << 52;

/// The [`LineId`] that stands for a `[graph]` block of a `.hss`, where an `.ass` has a graph Line. It is the same
/// each time the file is open, and no Line of the Document has it.
pub fn graph_block_line(id: &HssId) -> LineId {
    LineId(FIRST_BLOCK_ID | (derive_line_seed(id, id, None) >> 12))
}

pub(crate) fn graph_of_block(block: &GraphBlock) -> DocumentGraph {
    let mut graph = parse_graph(&block.body.join("\n"));
    if let (Ok(graph), None) = (&mut graph, &block.style) {
        graph.all_styles = true;
    }
    DocumentGraph {
        line: graph_block_line(&block.id),
        name: block.name.clone(),
        style: shown_style_name(block.style.as_deref().unwrap_or_default()),
        graph,
    }
}

fn blocks(hss: &HssDocument) -> impl Iterator<Item = &GraphBlock> {
    hss.blocks.iter().filter_map(|block| match block {
        HssBlock::Graph(graph) => Some(graph),
        _ => None,
    })
}

/// The file's own graphs, or `None` for a Document that isn't a `.hss`.
pub(crate) fn hss_graphs(document: &SubtitleDocument) -> Option<Vec<DocumentGraph>> {
    let hss = HssBinding::of(document)?.hss();
    Some(blocks(hss).map(graph_of_block).collect())
}

pub(crate) fn graph_block(document: &SubtitleDocument, line: LineId) -> Option<&GraphBlock> {
    let hss = HssBinding::of(document)?.hss();
    blocks(hss).find(|block| graph_block_line(&block.id) == line)
}

/// Whether `document` makes its graphs' Lines itself, from `[graph]` blocks. Such a Document has no Apply.
pub fn runs_its_own_graphs(document: &SubtitleDocument) -> bool {
    HssBinding::of(document).is_some()
}

/// The Lines that an effect or motion of the `.hss` already makes Lines from.
pub fn lines_with_a_maker(document: &SubtitleDocument) -> BTreeSet<LineId> {
    let Some(binding) = HssBinding::of(document) else {
        return BTreeSet::new();
    };
    let sources = binding.hss().blocks.iter().flat_map(|block| match block {
        HssBlock::Effect(effect) => &effect.sources[..],
        HssBlock::Motion(motion) => &motion.sources[..],
        _ => &[],
    });
    let sources: HashSet<&HssId> = sources.collect();
    if sources.is_empty() {
        return BTreeSet::new();
    }
    let is_source = |line: &LineId| {
        let id = binding.hss_id(*line);
        id.is_some_and(|id| sources.contains(&id))
    };
    let lines = document.lines().map(|line| line.id);
    lines.filter(is_source).collect()
}

/// A graph's JSON as the Document holds it.
pub fn graph_source(document: &SubtitleDocument, line: LineId) -> Option<Vec<u8>> {
    if let Some(block) = graph_block(document, line) {
        return Some(block.body.join("\n").into_bytes());
    }
    document.line(line).map(|line| line.text.clone())
}

/// How a graph names `line` in its `sources` and `skip`: in a `.hss` also by the Line's own id.
pub fn line_ref_in(document: &SubtitleDocument, line: &Line) -> GraphLineRef {
    GraphLineRef {
        id: block_id(document, line.id),
        ..line_ref(line)
    }
}

pub(crate) fn block_id(document: &SubtitleDocument, line: LineId) -> Option<String> {
    let id = HssBinding::of(document)?.id_for(line).ok()?;
    Some(id.to_string())
}

/// Whether `a` and `b` are the same Line, or show the same karaoke block.
pub fn is_same_source(document: &SubtitleDocument, a: LineId, b: LineId) -> bool {
    let block = |line| HssBinding::of(document)?.hss_id(line);
    a == b || block(a).is_some_and(|id| block(b) == Some(id))
}

pub(crate) fn graph_body(graph: &NodeGraph) -> Vec<String> {
    let text = format!("{:#}", graph_json(graph));
    text.lines().map(str::to_owned).collect()
}

fn run_on_blocks(
    session: &mut DocumentSession,
    name: &str,
    edit: impl FnOnce(&mut HssDocument) -> Result<(), CommandRefusal>,
) -> Result<(), CommandRefusal> {
    let revision = session.revision();
    session.run(Command::new(
        name.as_bytes().to_vec(),
        revision,
        BTreeSet::new(),
        true,
        |document: &mut SubtitleDocument| edit_hss(document, edit).is_ok(),
    ))
}

pub(crate) fn edit_block(
    session: &mut DocumentSession,
    line: LineId,
    name: &str,
    edit: impl FnOnce(&mut GraphBlock),
) -> Result<(), CommandRefusal> {
    run_on_blocks(session, name, |hss| {
        let found = hss.blocks.iter_mut().find_map(|block| match block {
            HssBlock::Graph(graph) if graph_block_line(&graph.id) == line => Some(graph),
            _ => None,
        });
        edit(found.ok_or(CommandRefusal::UnknownLine)?);
        Ok(())
    })
}

pub(crate) fn add_block(
    session: &mut DocumentSession,
    name: &str,
    style: &str,
    graph: &NodeGraph,
    command_name: &str,
) -> Result<LineId, CommandRefusal> {
    let binding = HssBinding::of(session.document()).ok_or(CommandRefusal::Invalid)?;
    let id = binding.id_for_block();
    let id = id.map_err(|_| CommandRefusal::Invalid)?;
    let line = graph_block_line(&id);
    let block = GraphBlock {
        id,
        name: name.to_owned(),
        style: (!style.is_empty()).then(|| binding.stored_style(style)),
        seed: None,
        body: graph_body(graph),
        meta: BlockMeta::edited_default(),
    };
    run_on_blocks(session, command_name, |hss| {
        insert_block(hss, HssBlock::Graph(block));
        Ok(())
    })?;
    Ok(line)
}

/// The file's own name of the style that the Document shows as `shown`.
pub(crate) fn stored_style(document: &SubtitleDocument, shown: &str) -> String {
    let binding = HssBinding::of(document);
    binding.map_or_else(|| shown.to_owned(), |binding| binding.stored_style(shown))
}

pub(crate) fn delete_block(
    session: &mut DocumentSession,
    line: LineId,
) -> Result<(), CommandRefusal> {
    run_on_blocks(session, "Delete graph", |hss| {
        let before = hss.blocks.len();
        hss.blocks.retain(
            |block| !matches!(block, HssBlock::Graph(graph) if graph_block_line(&graph.id) == line),
        );
        if hss.blocks.len() == before {
            return Err(CommandRefusal::UnknownLine);
        }
        Ok(())
    })
}

/// The graph Lines of an `.ass` Document on its way to a `.hss`, with the Lines each one names.
pub struct GraphLines(Vec<(LineId, GraphBlock, BTreeSet<LineId>)>);

impl GraphLines {
    /// Read it before karaoke goes into blocks: a graph finds its Lines by their text.
    pub fn of(document: &SubtitleDocument) -> Self {
        let block = |line: &Line| {
            let name = graph_name_of(line)?;
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let (source, style) = (text(&line.text), text(&line.style));
            let named = parse_graph(&source).map(|graph| {
                let refs = graph.sources.iter().chain(&graph.skip).cloned();
                let candidates = graph_candidates(document, &style, &graph);
                resolve_line_refs(&candidates, &refs.collect::<Vec<_>>()).lines
            });
            let block = GraphBlock {
                id: HssId::generate().ok()?,
                name,
                style: Some(style).filter(|style| !style.is_empty()),
                seed: None,
                body: source.split('\n').map(str::to_owned).collect(),
                meta: BlockMeta::edited_default(),
            };
            Some((
                line.id,
                block,
                named.unwrap_or_default().into_iter().collect(),
            ))
        };
        Self(document.lines().filter_map(|line| block(line)).collect())
    }

    /// Puts them in blocks of `document`, which is a `.hss` by now. Run it in a Command. Gives how many it put in.
    pub fn into_blocks(self, document: &mut SubtitleDocument) -> usize {
        self.into_blocks_with_images(document, None)
    }

    /// As [`Self::into_blocks`], attaching content SHA-256 digests to `textures.image` nodes when `images` is provided.
    pub fn into_blocks_with_images(
        self,
        document: &mut SubtitleDocument,
        images: Option<&dyn ImageSourcePort>,
    ) -> usize {
        let mut blocks = Vec::with_capacity(self.0.len());
        let mut taken = BTreeSet::new();
        for (line, mut block, named) in self.0 {
            if let Ok(mut graph) = parse_graph(&block.body.join("\n")) {
                let lines = document.lines().filter(|line| named.contains(&line.id));
                let refs = lines.map(|line| line_ref_in(document, line)).collect();
                match graph.target {
                    GraphTarget::Lines => graph.sources = refs,
                    GraphTarget::Karaoke => graph.skip = refs,
                }
                if let Some(images) = images {
                    populate_graph_image_hashes(&mut graph, images);
                }
                block.body = graph_body(&graph);
            }
            blocks.push(block);
            taken.insert(line);
        }
        let added = edit_hss(document, |hss| {
            for block in blocks {
                insert_block(hss, HssBlock::Graph(block));
            }
            Ok::<_, CommandRefusal>(())
        });
        if added.is_err() {
            return 0;
        }
        document.remove_lines_if(|line| taken.contains(&line.id))
    }
}

/// What the chance in a `[graph]` block's nodes starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockSeeds<'a> {
    graph: &'a HssId,
    seed: &'a HssId,
}

impl<'a> BlockSeeds<'a> {
    pub fn new(block: &'a GraphBlock, master: &'a HssId) -> Self {
        Self {
            graph: &block.id,
            seed: block.seed.as_ref().unwrap_or(master),
        }
    }

    /// The seed of the graph's own draws. The seed in the graph's settings still tells two versions of it apart.
    pub fn of_graph(&self, settings: i64) -> i64 {
        derive_line_seed(self.seed, self.graph, None).wrapping_add_signed(settings) as i64
    }

    pub fn of_source(&self, source: &HssId) -> u64 {
        derive_line_seed(self.seed, self.graph, Some(source))
    }
}

/// What a run on an open `.hss` needs to make the Lines the file itself makes.
#[derive(Clone)]
pub struct FileRun {
    pub seed: i64,
    pub line_seeds: BTreeMap<LineId, u64>,
    pub before_lines: Option<SubtitleDocument>,
}

/// `None` where the Document isn't a `.hss`. `seed` is the one in the settings of the graph at `line`.
pub fn file_run(
    document: &SubtitleDocument,
    line: LineId,
    seed: i64,
    sources: impl IntoIterator<Item = LineId>,
) -> Option<FileRun> {
    let binding = HssBinding::of(document)?;
    let block = graph_block(document, line)?;
    let seeds = BlockSeeds::new(block, binding.hss().header.seed.as_ref()?);
    let of_source = |source| Some((source, seeds.of_source(&binding.id_for(source).ok()?)));
    Some(FileRun {
        seed: seeds.of_graph(seed),
        line_seeds: sources.into_iter().filter_map(of_source).collect(),
        before_lines: binding.before_lines(),
    })
}
