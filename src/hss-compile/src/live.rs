use crate::{CompileFailure, CompileJob, SourceFiles, compile_what_runs, saved_as};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    CompileError, EffectBlock, GeneratedAssLine, GeneratorContext, GeneratorFailure,
    GeneratorProvider, GraphBlock, HssBlock, HssId, KaraokeBlock, MotionBlock, TemplateBlock,
};
use hikari_hss_generate::generated_line;
use hikari_hss_session::{BlockFailure, GeneratedLines, GeneratedView, SourceState};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

type Made = Result<Option<Vec<GeneratedAssLine>>, CompileError>;

/// The generated Lines of an open `.hss` as it is now. A block that fails takes only its own Lines
/// away, unlike in a compile. `None` when the run was stopped.
pub fn live_lines(
    document: &SubtitleDocument,
    job: &CompileJob<'_>,
) -> Result<Option<GeneratedView>, CompileFailure> {
    let save = saved_as(document, job.file)?;
    let run = EachAlone::new(job.generators);
    let made = compile_what_runs(
        &CompileJob {
            generators: &run,
            export: job.export.clone(),
            ..*job
        },
        &save.bytes,
        &SourceFiles::new(job, &save.added_files),
    );
    let seen = run
        .seen
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    if seen.stopped {
        return Ok(None);
    }
    let made = made?;

    let mut lines: GeneratedLines = seen
        .made
        .iter()
        .map(|source| (source.clone(), Vec::new()))
        .collect();
    let mut before_own = BTreeMap::new();
    for (line, source) in made.ass.document.lines().zip(&made.ass.sources) {
        let Some(made) = lines.get_mut(&source.block) else {
            continue;
        };
        if source.is_generated {
            made.push(generated_line(line));
        } else if !source.is_for_aegisub && !line.comment {
            before_own.entry(source.block.clone()).or_insert(made.len());
        }
    }
    let ready = seen.made.into_iter().map(|id| (id, SourceState::Ready));
    let failed = seen
        .failed
        .into_iter()
        .map(|(id, failures)| (id, SourceState::Failed(failures)));
    Ok(Some(GeneratedView {
        lines: Arc::new(lines),
        before_own: Arc::new(before_own),
        sources: Arc::new(ready.chain(failed).collect()),
    }))
}

/// The sources that `document`'s blocks make Lines for, with the number of Lines where a block says it.
pub fn generator_sources(
    document: &SubtitleDocument,
    job: &CompileJob<'_>,
) -> Result<BTreeMap<HssId, Option<usize>>, CompileFailure> {
    let save = saved_as(document, job.file)?;
    let run = Counted::default();
    compile_what_runs(
        &CompileJob {
            generators: &run,
            export: job.export.clone(),
            ..*job
        },
        &save.bytes,
        &SourceFiles::new(job, &save.added_files),
    )?;
    Ok(run.0.into_inner().unwrap_or_else(PoisonError::into_inner))
}

#[derive(Default)]
struct Seen {
    made: HashSet<HssId>,
    failed: BTreeMap<HssId, Vec<BlockFailure>>,
    stopped: bool,
}

struct EachAlone<'a> {
    inner: &'a dyn GeneratorProvider,
    seen: Mutex<Seen>,
}

impl<'a> EachAlone<'a> {
    fn new(inner: &'a dyn GeneratorProvider) -> Self {
        Self {
            inner,
            seen: Mutex::default(),
        }
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, block: &HssId, source: &HssId, made: Made) -> Made {
        let mut seen = self.seen();
        let (block, failure) = match made {
            Ok(Some(lines)) => {
                seen.made.insert(source.clone());
                return Ok(Some(lines));
            }
            Ok(None) => (block.clone(), GeneratorFailure::NotSupported),
            Err(CompileError::Generator {
                failure: GeneratorFailure::Stopped,
                block,
                source,
            }) => {
                seen.stopped = true;
                return Err(CompileError::Generator {
                    failure: GeneratorFailure::Stopped,
                    block,
                    source,
                });
            }
            Err(CompileError::Generator { block, failure, .. }) => (block, failure),
            Err(other) => return Err(other),
        };
        seen.failed
            .entry(source.clone())
            .or_default()
            .push(BlockFailure { block, failure });
        Ok(None)
    }
}

impl GeneratorProvider for EachAlone<'_> {
    fn run_templates(
        &self,
        templates: &[&TemplateBlock],
        karaoke: &KaraokeBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        let Some(first) = templates.first() else {
            return Ok(None);
        };
        let made = self.inner.run_templates(templates, karaoke, ctx);
        self.note(&first.id, &karaoke.id, made)
    }

    fn run_graph(&self, graph: &GraphBlock, source: &HssBlock, ctx: &GeneratorContext<'_>) -> Made {
        let made = self.inner.run_graph(graph, source, ctx);
        match source.id() {
            Some(id) => self.note(&graph.id, id, made),
            None => made,
        }
    }

    fn run_effect(
        &self,
        effect: &EffectBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        let made = self.inner.run_effect(effect, source, ctx);
        match source.id() {
            Some(id) => self.note(&effect.id, id, made),
            None => made,
        }
    }

    fn run_motion(
        &self,
        motion: &MotionBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        let made = self.inner.run_motion(motion, source, ctx);
        match source.id() {
            Some(id) => self.note(&motion.id, id, made),
            None => made,
        }
    }
}

#[derive(Default)]
struct Counted(Mutex<BTreeMap<HssId, Option<usize>>>);

impl Counted {
    fn note(&self, source: Option<&HssId>, lines: Option<usize>) -> Made {
        if let Some(source) = source {
            let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let count = counts.entry(source.clone()).or_default();
            *count = lines.or(*count);
        }
        Ok(None)
    }
}

impl GeneratorProvider for Counted {
    fn run_templates(
        &self,
        _: &[&TemplateBlock],
        karaoke: &KaraokeBlock,
        _: &GeneratorContext<'_>,
    ) -> Made {
        self.note(Some(&karaoke.id), None)
    }

    fn run_graph(&self, _: &GraphBlock, source: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        self.note(source.id(), None)
    }

    fn run_effect(&self, _: &EffectBlock, source: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        self.note(source.id(), None)
    }

    fn run_motion(
        &self,
        motion: &MotionBlock,
        source: &HssBlock,
        _: &GeneratorContext<'_>,
    ) -> Made {
        self.note(source.id(), Some(motion.track.len()))
    }
}
