use crate::{CompileFailure, CompileJob, export_source};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssDocument, HssId, LineMakers};
use hikari_hss_session::{HssBinding, HssEditError, edit_hss};
use hikari_subtitle::LineId;
use std::collections::{BTreeSet, HashSet};
use std::convert::Infallible;

/// One source whose Lines can be made again with another `seed:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reroll {
    source: LineId,
    blocks: HashSet<HssId>,
    makers: HashSet<HssId>,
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

fn makes_lines(block: &HssBlock) -> bool {
    matches!(
        block,
        HssBlock::Template(_) | HssBlock::Graph(_) | HssBlock::Effect(_) | HssBlock::Motion(_)
    )
}

impl Reroll {
    /// `None` when no block of the file itself that `uses_chance` makes Lines from `line`.
    pub fn of(
        document: &SubtitleDocument,
        line: LineId,
        uses_chance: impl Fn(&HssBlock) -> bool,
    ) -> Option<Self> {
        let binding = HssBinding::of(document)?;
        let blocks = &binding.hss().blocks;
        let id = binding.hss_id(line)?;
        let mut lines = document.lines().map(|line| line.id);
        let source = lines.find(|line| binding.hss_id(*line).as_ref() == Some(&id))?;
        let own = blocks.iter().find(|block| block.id() == Some(&id))?;
        let line_makers = LineMakers::new(blocks);
        let made_by = |source: &HssBlock| {
            let makers = line_makers.of(source).into_iter();
            makers.filter_map(|block| Some((block.id()?.clone(), block)))
        };
        let makers = made_by(own).map(|(id, _)| id).collect();
        let is_template = |block: &HssBlock| matches!(block, HssBlock::Template(_));
        let templates_use_chance =
            made_by(own).any(|(_, block)| is_template(block) && uses_chance(block));
        let seeded = made_by(own).filter(|(_, block)| {
            uses_chance(block) || (templates_use_chance && is_template(block))
        });
        let seeded: HashSet<HssId> = seeded.map(|(id, _)| id).collect();
        if seeded.is_empty() {
            return None;
        }
        let sources = blocks.iter().filter(|block| {
            matches!(block, HssBlock::Line(_) | HssBlock::Karaoke(_)) && block.id() != Some(&id)
        });
        let shares = |source: &&HssBlock| made_by(source).any(|(id, _)| seeded.contains(&id));
        let shared_with = sources.filter(shares).count();
        Some(Self {
            source,
            blocks: seeded,
            makers,
            shared_with,
        })
    }

    fn give_seed(&self, hss: &mut HssDocument, seed: &HssId) {
        for block in &mut hss.blocks {
            if block.id().is_some_and(|id| self.blocks.contains(id))
                && let Some(own) = seed_of(block)
            {
                *own = Some(seed.clone());
            }
        }
    }

    /// Writes `seed` into the blocks that make this source's Lines. Run it in a Command.
    pub fn take(
        &self,
        document: &mut SubtitleDocument,
        seed: &HssId,
    ) -> Result<(), HssEditError<Infallible>> {
        edit_hss(document, |hss| {
            self.give_seed(hss, seed);
            Ok(())
        })
    }

    /// What [`Self::take`] would make of the source, as a script. Blocks that only make other
    /// sources' Lines don't run, except templates, which share one run.
    pub fn try_seed(
        &self,
        document: &SubtitleDocument,
        seed: &HssId,
        job: &CompileJob<'_>,
    ) -> Result<TriedLines, CompileFailure> {
        let mut tried = document.clone();
        edit_hss(&mut tried, |hss| {
            let has_template = hss.blocks.iter().any(|block| {
                matches!(block, HssBlock::Template(_))
                    && block.id().is_some_and(|id| self.makers.contains(id))
            });
            hss.blocks.retain(|block| {
                let is_shared = has_template && matches!(block, HssBlock::Template(_));
                let is_maker = block.id().is_some_and(|id| self.makers.contains(id));
                !makes_lines(block) || is_shared || is_maker
            });
            self.give_seed(hss, seed);
            Ok::<_, Infallible>(())
        })
        .map_err(|_| CompileFailure::NotHss)?;

        let mut export = job.export.clone();
        export.lines = Some(BTreeSet::from([self.source]));
        let made = export_source(&tried, &CompileJob { export, ..*job })?;
        let own = made.options.lines.unwrap_or_default();
        let mut lines = made.document;
        lines.remove_lines_if(|line| line.comment || !own.contains(&line.id));
        let ms = |microseconds: i64| microseconds.div_euclid(1000);
        let starts = lines.lines().map(|line| line.start.value.microseconds());
        let ends = lines.lines().map(|line| line.end.value.microseconds());
        Ok(TriedLines {
            start_ms: ms(starts.min().unwrap_or_default()),
            end_ms: ms(ends.max().unwrap_or_default()),
            script: encode_ass(lines.parts(), SaveOptions::default()),
        })
    }
}
