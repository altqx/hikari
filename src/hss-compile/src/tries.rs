use crate::{
    CompileFailure, CompileJob, Problem, SourceFiles, compile_options, parse_source, saved_as,
};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::{CompileRun, HssBlock, HssId, LiveBlocks};
use hikari_hss_generate::uses_chance;
use hikari_hss_session::{GeneratedView, HssBinding, HssEditError, SourcesAlone, edit_hss};
use hikari_subtitle::{GroupMarker, LineId};
use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;
use std::sync::Arc;

/// One source whose Lines can be made again with another `seed:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reroll {
    source: HssId,
    blocks: HashSet<HssId>,
    /// How many other sources take the new seed too, because the same blocks make their Lines.
    pub shared_with: usize,
}

/// A script with the Lines of one source only, and the time they show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriedLines {
    pub script: Vec<u8>,
    pub start_ms: i64,
    pub end_ms: i64,
}

fn seed_of(block: &mut HssBlock) -> Option<&mut Option<HssId>> {
    match block {
        HssBlock::Template(template) => Some(&mut template.seed),
        HssBlock::Graph(graph) => Some(&mut graph.seed),
        HssBlock::Effect(effect) => Some(&mut effect.seed),
        _ => None,
    }
}

impl Reroll {
    /// `None` when no block of the file itself that uses chance makes Lines from `line`.
    pub fn of(document: &SubtitleDocument, line: LineId) -> Option<Self> {
        let binding = HssBinding::of(document)?;
        let source = binding.hss_id(line)?;
        if !binding.hss().blocks.iter().any(uses_chance) {
            return None;
        }
        let makers = binding.line_makers(document);
        let own = makers.run_for(line);
        let is_template = |block: &HssBlock| matches!(block, HssBlock::Template(_));
        let templates_use_chance = own.iter().any(|b| is_template(b) && uses_chance(b));
        let changing = own.into_iter().filter(|block| match is_template(block) {
            true => templates_use_chance,
            false => uses_chance(block),
        });
        let changing: HashSet<HssId> = changing.filter_map(|b| b.id().cloned()).collect();
        if changing.is_empty() {
            return None;
        }
        let is_changing = |block: &HssBlock| block.id().is_some_and(|id| changing.contains(id));
        let others = document
            .lines()
            .filter(|line| line.group != GroupMarker::Description)
            .filter_map(|line| Some((binding.hss_id(line.id)?, line.id)))
            .filter(|(id, _)| *id != source);
        let others: BTreeMap<HssId, LineId> = others.collect();
        let shares = |line: &LineId| makers.run_for(*line).into_iter().any(is_changing);
        Some(Self {
            shared_with: others.into_values().filter(shares).count(),
            source,
            blocks: changing,
        })
    }

    /// Writes `seed` into the blocks that make this source's Lines. Run it in a Command.
    pub fn take(
        &self,
        document: &mut SubtitleDocument,
        seed: &HssId,
    ) -> Result<(), HssEditError<Infallible>> {
        edit_hss(document, |hss| {
            for block in &mut hss.blocks {
                if block.id().is_some_and(|id| self.blocks.contains(id))
                    && let Some(own) = seed_of(block)
                {
                    *own = Some(seed.clone());
                }
            }
            Ok(())
        })
    }

    /// What [`Self::take`] would make of the source. No other source's Lines are asked for.
    pub fn try_seed(
        &self,
        document: &SubtitleDocument,
        seed: &HssId,
        job: &CompileJob<'_>,
    ) -> Result<TriedLines, CompileFailure> {
        let mut tried = document.clone();
        self.take(&mut tried, seed)
            .map_err(|_| CompileFailure::NotHss)?;
        let view = lines_of_source(&tried, &self.source, job)?;
        lines_alone(&tried, &self.source, &view).ok_or(CompileFailure::NotHss)
    }
}

/// The generated Lines of `source` in `document`, a changed copy of the open one, as a view with no
/// other source. No other source's Lines are asked for.
pub fn lines_of_source(
    document: &SubtitleDocument,
    source: &HssId,
    job: &CompileJob<'_>,
) -> Result<GeneratedView, CompileFailure> {
    let save = saved_as(document, job.file)?;
    let files = SourceFiles::new(job.file, job.project, &save.added_files);
    let refused = |error| {
        let loaded = files.loaded();
        CompileFailure::Refused {
            problems: vec![Problem::of_compile_error(
                job.file,
                &save.bytes,
                error,
                &loaded,
                Some(&files),
            )],
            reasons: Vec::new(),
        }
    };
    let (parsed, _) = parse_source(job, &save.bytes)?;
    let options = compile_options(job);
    let blocks = LiveBlocks::new(parsed, Some(&files), &options).map_err(refused)?;
    job.generators.outside_inputs(&blocks.file());
    let run = CompileRun::default();
    let maker = blocks.maker(&run, &options);
    let mut sources = maker.sources();
    let made_from = sources.find(|made_from| made_from.id == source);
    let made_from = made_from.ok_or(CompileFailure::NotHss)?;
    let made = maker.make(&made_from, job.generators).map_err(refused)?;
    let before_own = made.before_own.map(|own| (source.clone(), own));
    Ok(GeneratedView {
        lines: Arc::new(BTreeMap::from([(source.clone(), made.lines)])),
        before_own: Arc::new(before_own.into_iter().collect()),
        styles: Arc::new(run.added_styles()),
        ..GeneratedView::default()
    })
}

/// What the picture shows of `source` with the Lines in `view`, without the rest of the file.
pub fn lines_alone(
    document: &SubtitleDocument,
    source: &HssId,
    view: &GeneratedView,
) -> Option<TriedLines> {
    let shown = SourcesAlone::of(document)?.shown(view, source);
    let times = shown.lines().filter(|line| !line.comment).map(|line| {
        let ms = |microseconds: i64| microseconds.div_euclid(1000);
        let (start, end) = (line.start.value, line.end.value);
        (ms(start.microseconds()), ms(end.microseconds()))
    });
    let (start_ms, end_ms) = times
        .reduce(|(start, end), (from, to)| (start.min(from), end.max(to)))
        .unwrap_or_default();
    Some(TriedLines {
        start_ms,
        end_ms,
        script: encode_ass(shown.parts(), SaveOptions::default()),
    })
}
