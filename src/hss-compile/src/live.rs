use crate::{
    CompileFailure, CompileJob, Problem, SourceFiles, compile_options, parse_source, saved_as,
};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    CompileError, CompileRun, EffectBlock, GeneratedAssLine, GeneratorContext, GeneratorFailure,
    GeneratorProvider, GraphBlock, HssBlock, HssId, KaraokeBlock, LineMaker, LiveBlocks, MadeFrom,
    MotionBlock, SourceLines, TemplateBlock,
};
use hikari_hss_session::{BlockFailure, GeneratedView, SourceState};
use hikari_subtitle::StyleRecord;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

type Made = Result<Option<Vec<GeneratedAssLine>>, CompileError>;

const BETWEEN_NEWS: Duration = Duration::from_millis(100);

/// The generated Lines of an open `.hss`, and what they were made from.
#[derive(Debug, Clone, Default)]
pub struct LiveLines {
    pub view: GeneratedView,
    made: BTreeMap<HssId, MadeSource>,
}

#[derive(Debug, Clone)]
struct MadeSource {
    source: HssBlock,
    effect: Option<EffectBlock>,
    motion: Option<MotionBlock>,
    file: Arc<LiveBlocks>,
}

impl LiveLines {
    /// The same Lines, which the next run makes again: something outside the file changed.
    pub fn to_make_again(&self) -> Self {
        Self {
            view: self.view.clone(),
            made: BTreeMap::new(),
        }
    }

    /// The Lines of `document` as it is now. Only sources whose blocks changed run again, those in
    /// `first` before the others. A block that fails takes only its own Lines away, unlike in a
    /// compile, and its source keeps the Lines it had. `tell` hears what there is so far. `None`
    /// when the run was stopped.
    pub fn next(
        &self,
        document: &SubtitleDocument,
        job: &CompileJob<'_>,
        first: &[HssId],
        tell: &mut dyn FnMut(&LiveLines),
    ) -> Result<Option<LiveLines>, CompileFailure> {
        let save = saved_as(document, job.file)?;
        let files = SourceFiles::new(job.file, job.project, &save.added_files);
        let (parsed, _) = parse_source(job, &save.bytes)?;
        let options = compile_options(job);
        let refused = |error| CompileFailure::Refused {
            problems: vec![Problem::of_compile_error(
                job.file,
                &save.bytes,
                error,
                &files,
            )],
            reasons: Vec::new(),
        };
        let blocks = LiveBlocks::new(parsed, Some(&files), &options).map_err(refused)?;
        let blocks = Arc::new(blocks);
        let run = CompileRun::default();
        let maker = blocks.maker(&run, &options);

        let known = Known::new(&self.made, &blocks);
        let mut next = LiveLines::default();
        let mut to_make: Vec<&HssBlock> = Vec::new();
        for source in maker.sources() {
            let Some(id) = source.id() else { continue };
            if let Some(made) = known.unchanged(&maker, source) {
                next.take(id, &self.view, self.view.sources[id].clone());
                next.made.insert(id.clone(), made);
                continue;
            }
            let before = self.view.lines.get(id).map(Vec::len).filter(|n| *n > 0);
            let track = maker.own_makers(id).1.map(|motion| motion.track.len());
            let expected = track.or(before);
            next.take(id, &self.view, SourceState::Making { expected });
            to_make.push(source);
        }
        next.view.styles = Arc::clone(&self.view.styles);
        if to_make.is_empty() {
            if next.view.sources.len() == self.view.sources.len() {
                next.view = self.view.clone();
            }
            return Ok(Some(next));
        }
        let place = |source: &&HssBlock| {
            let place = first.iter().position(|id| Some(id) == source.id());
            place.unwrap_or(first.len())
        };
        to_make.sort_by_key(place);

        tell(&next);
        let mut told = Instant::now();
        for source in to_make {
            let Some(id) = source.id() else { continue };
            let each = EachAlone::new(job.generators);
            let made = maker.make(source, &each);
            let failures = each.failures();
            if failures
                .iter()
                .any(|failure| failure.failure == GeneratorFailure::Stopped)
            {
                return Ok(None);
            }
            next.put(id, made.map_err(refused)?, failures);
            next.made
                .insert(id.clone(), MadeSource::new(&maker, source, &blocks));
            next.view.styles = Arc::new(newer_styles(run.added_styles(), &self.view.styles));
            if told.elapsed() >= BETWEEN_NEWS {
                tell(&next);
                told = Instant::now();
            }
        }
        Ok(Some(next))
    }

    fn take(&mut self, id: &HssId, from: &GeneratedView, state: SourceState) {
        if let Some(lines) = from.lines.get(id) {
            Arc::make_mut(&mut self.view.lines).insert(id.clone(), lines.clone());
        }
        if let Some(own) = from.before_own.get(id) {
            Arc::make_mut(&mut self.view.before_own).insert(id.clone(), *own);
        }
        Arc::make_mut(&mut self.view.sources).insert(id.clone(), state);
    }

    fn put(&mut self, id: &HssId, made: SourceLines, failures: Vec<BlockFailure>) {
        if failures.is_empty() || !made.lines.is_empty() {
            Arc::make_mut(&mut self.view.lines).insert(id.clone(), made.lines);
            let before_own = Arc::make_mut(&mut self.view.before_own);
            match made.before_own {
                Some(own) => before_own.insert(id.clone(), own),
                None => before_own.remove(id),
            };
        }
        let state = if failures.is_empty() {
            SourceState::Ready
        } else {
            SourceState::Failed(failures)
        };
        Arc::make_mut(&mut self.view.sources).insert(id.clone(), state);
    }
}

fn newer_styles(mut styles: Vec<StyleRecord>, before: &[StyleRecord]) -> Vec<StyleRecord> {
    for style in before {
        if !styles.iter().any(|newer| newer.name == style.name) {
            styles.push(style.clone());
        }
    }
    styles
}

impl MadeSource {
    fn new(maker: &LineMaker<'_>, source: &HssBlock, file: &Arc<LiveBlocks>) -> Self {
        let (effect, motion) = source
            .id()
            .map(|id| maker.own_makers(id))
            .unwrap_or_default();
        Self {
            source: source.clone(),
            effect: effect.cloned(),
            motion: motion.cloned(),
            file: Arc::clone(file),
        }
    }
}

/// What the last runs made, seen from the file as it is now. Those runs share few versions of the
/// file, so each version is compared once.
struct Known<'a> {
    made: &'a BTreeMap<HssId, MadeSource>,
    now: &'a Arc<LiveBlocks>,
    versions: Vec<Version>,
}

struct Version {
    file: Arc<LiveBlocks>,
    same_setup: bool,
    same_karaoke: bool,
    same_blocks: bool,
}

impl<'a> Known<'a> {
    fn new(made: &'a BTreeMap<HssId, MadeSource>, now: &'a Arc<LiveBlocks>) -> Self {
        let mut versions: Vec<Version> = Vec::new();
        for made in made.values() {
            if versions
                .iter()
                .any(|version| Arc::ptr_eq(&version.file, &made.file))
            {
                continue;
            }
            let same_setup = now.has_same_setup(&made.file);
            versions.push(Version {
                file: Arc::clone(&made.file),
                same_setup,
                same_karaoke: same_setup && now.has_same_karaoke(&made.file),
                same_blocks: same_setup && now.has_same_blocks(&made.file),
            });
        }
        Self {
            made,
            now,
            versions,
        }
    }

    fn unchanged(&self, maker: &LineMaker<'_>, source: &HssBlock) -> Option<MadeSource> {
        let id = source.id()?;
        let made = self.made.get(id)?;
        let version = self
            .versions
            .iter()
            .find(|version| Arc::ptr_eq(&version.file, &made.file))?;
        let is_same = match maker.made_from(source) {
            MadeFrom::File => version.same_blocks,
            MadeFrom::Karaoke => version.same_karaoke,
            MadeFrom::Source => {
                version.same_setup
                    && made.source == *source
                    && maker.own_makers(id) == (made.effect.as_ref(), made.motion.as_ref())
            }
        };
        is_same.then(|| MadeSource {
            file: Arc::clone(self.now),
            ..made.clone()
        })
    }
}

struct EachAlone<'a> {
    inner: &'a dyn GeneratorProvider,
    failures: Mutex<Vec<BlockFailure>>,
}

impl<'a> EachAlone<'a> {
    fn new(inner: &'a dyn GeneratorProvider) -> Self {
        Self {
            inner,
            failures: Mutex::default(),
        }
    }

    fn failures(self) -> Vec<BlockFailure> {
        let failures = self.failures.into_inner();
        failures.unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, block: &HssId, made: Made) -> Made {
        let failure = match made {
            Ok(None) => BlockFailure {
                block: block.clone(),
                failure: GeneratorFailure::NotSupported,
            },
            Err(CompileError::Generator { block, failure, .. }) => BlockFailure { block, failure },
            other => return other,
        };
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        failures.push(failure);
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
        self.note(&first.id, self.inner.run_templates(templates, karaoke, ctx))
    }

    fn run_graph(&self, graph: &GraphBlock, source: &HssBlock, ctx: &GeneratorContext<'_>) -> Made {
        self.note(&graph.id, self.inner.run_graph(graph, source, ctx))
    }

    fn run_effect(
        &self,
        effect: &EffectBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        self.note(&effect.id, self.inner.run_effect(effect, source, ctx))
    }

    fn run_motion(
        &self,
        motion: &MotionBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Made {
        self.note(&motion.id, self.inner.run_motion(motion, source, ctx))
    }
}
