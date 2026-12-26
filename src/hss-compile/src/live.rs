use crate::{
    CompileFailure, CompileJob, Problem, SourceFiles, compile_options, parse_source, saved_as,
};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    ChangeBlock, CompileError, CompileRun, EffectBlock, GeneratedAssLine, GeneratorContext,
    GeneratorFailure, GeneratorProvider, GraphBlock, HssBlock, HssId, KaraokeBlock, LineMaker,
    LiveBlocks, LiveSource, MadeFrom, MotionBlock, SourceLines, TemplateBlock,
};
use hikari_hss_generate::blends_its_sources;
use hikari_hss_session::{BlockFailure, BlockLines, GeneratedView, MadeLines, SourceState};
use hikari_subtitle::StyleRecord;
use std::collections::{BTreeMap, HashSet};
use std::iter::once_with;
use std::ops::ControlFlow;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

type Made = Result<Option<Vec<GeneratedAssLine>>, CompileError>;

const BETWEEN_NEWS: Duration = Duration::from_millis(100);

/// The generated Lines of an open `.hss`, and what they were made from.
#[derive(Debug, Clone, Default)]
pub struct LiveLines {
    pub view: GeneratedView,
    made: BTreeMap<HssId, MadeSource>,
}

struct Finished {
    id: HssId,
    made: Result<SourceLines, CompileError>,
    failures: Vec<BlockFailure>,
    from: MadeSource,
}

#[derive(Debug, Clone)]
struct MadeSource {
    source: HssBlock,
    effect: Option<EffectBlock>,
    motion: Option<MotionBlock>,
    changes: Vec<ChangeBlock>,
    calls: Arc<Vec<BlockLines>>,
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

    /// The same Lines, of which the next run makes those again that Lua without permission stopped.
    pub fn with_other_permission(&self) -> Self {
        let mut again = self.clone();
        again.made.retain(|id, _| {
            let Some(SourceState::Failed(failures)) = self.view.sources.get(id) else {
                return true;
            };
            let mut failures = failures.iter();
            failures.all(|failed| failed.failure != GeneratorFailure::LuaNotAllowed)
        });
        again
    }

    /// As [`to_make_again`](Self::to_make_again), for one source.
    pub fn to_make_source_again(&self, source: &HssId) -> Self {
        let mut again = self.clone();
        again.made.remove(source);
        again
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
        let blocks = LiveBlocks::new(parsed, Some(&files), &options).map_err(refused)?;
        let blocks = Arc::new(blocks);
        let run = CompileRun::default();
        let maker = blocks.maker(&run, &options);

        let known = Known::new(&self.made, &blocks);
        let mut next = LiveLines::default();
        let mut to_make: Vec<LiveSource<'_>> = Vec::new();
        let mut has_other_changes = false;
        for source in maker.sources() {
            let id = source.id;
            if let Some(made) = known.unchanged(&maker, &source) {
                let state = self.view.sources[id].clone();
                next.take(id, &self.view, state.clone());
                if made.changes.iter().eq(source.changes.iter().copied()) {
                    next.made.insert(id.clone(), made);
                    continue;
                }
                if have_places(&made.calls) {
                    let again = maker.make(&source, &Replay(&made.calls));
                    next.put(id, again.map_err(refused)?, state, Arc::clone(&made.calls));
                    next.made.insert(id.clone(), made.with_changes(&source));
                    has_other_changes = true;
                    continue;
                }
            }
            let before = self.view.lines.get(id).map(Vec::len).filter(|n| *n > 0);
            let track = source.bare.2.map(|motion| motion.track.len());
            let expected = track.or(before);
            next.take(id, &self.view, SourceState::Making { expected });
            to_make.push(source);
        }
        next.view.styles = Arc::clone(&self.view.styles);
        if to_make.is_empty() {
            if !has_other_changes && next.view.sources.len() == self.view.sources.len() {
                next.view = self.view.clone();
            }
            return Ok(Some(next));
        }
        let place = |source: &LiveSource<'_>| {
            let place = first.iter().position(|id| id == source.id);
            place.unwrap_or(first.len())
        };
        to_make.sort_by_key(place);

        job.generators.outside_inputs(&blocks.file());
        tell(&next);
        let mut told = Instant::now();
        let make = |source: LiveSource<'_>| {
            let each = EachAlone::new(job.generators);
            let made = maker.make(&source, &each);
            let (calls, failures) = each.finish();
            Finished {
                id: source.id.clone(),
                from: MadeSource::new(&source, Arc::new(calls), &blocks),
                made,
                failures,
            }
        };
        let mut keep = |finished: Finished| -> Result<ControlFlow<()>, CompileFailure> {
            let Finished { id, failures, .. } = finished;
            let is_stopped = |failed: &BlockFailure| failed.failure == GeneratorFailure::Stopped;
            if failures.iter().any(is_stopped) {
                return Ok(ControlFlow::Break(()));
            }
            let state = if failures.is_empty() {
                SourceState::Ready
            } else {
                SourceState::Failed(failures)
            };
            let calls = Arc::clone(&finished.from.calls);
            let has_failed = matches!(state, SourceState::Failed(_));
            next.put(&id, finished.made.map_err(refused)?, state, calls);
            if has_failed {
                next.show_if_nothing_else_does(&id, finished.from.effect.as_ref());
            }
            next.made.insert(id, finished.from);
            next.view.styles = Arc::new(newer_styles(run.added_styles(), &self.view.styles));
            if told.elapsed() >= BETWEEN_NEWS {
                tell(&next);
                told = Instant::now();
            }
            Ok(ControlFlow::Continue(()))
        };
        let (whole_runs, own_runs): (Vec<_>, Vec<_>) = to_make
            .into_iter()
            .partition(|source| maker.is_in_a_whole_run(source));
        let all = thread::scope(|scope| {
            let (done, finished) = channel();
            if !whole_runs.is_empty() {
                scope.spawn(|| {
                    let done = done;
                    let mut made = whole_runs.into_iter().map(make);
                    made.try_for_each(|made| done.send(made).ok())
                });
            } else {
                drop(done);
            }
            for source in own_runs {
                let ready = finished.try_iter();
                for made in ready.chain(once_with(|| make(source))) {
                    if keep(made)?.is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                }
            }
            for made in finished {
                if keep(made)?.is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
            Ok(ControlFlow::Continue(()))
        })?;
        Ok(all.is_continue().then_some(next))
    }

    fn take(&mut self, id: &HssId, from: &GeneratedView, state: SourceState) {
        if let Some(lines) = from.lines.get(id) {
            Arc::make_mut(&mut self.view.lines).insert(id.clone(), lines.clone());
        }
        if let Some(own) = from.before_own.get(id) {
            Arc::make_mut(&mut self.view.before_own).insert(id.clone(), *own);
        }
        if let Some(made) = from.made.get(id) {
            Arc::make_mut(&mut self.view.made).insert(id.clone(), Arc::clone(made));
        }
        Arc::make_mut(&mut self.view.sources).insert(id.clone(), state);
    }

    fn put(
        &mut self,
        id: &HssId,
        made: SourceLines,
        state: SourceState,
        calls: Arc<Vec<BlockLines>>,
    ) {
        let has_failed = matches!(state, SourceState::Failed(_));
        if !has_failed || !made.lines.is_empty() {
            Arc::make_mut(&mut self.view.lines).insert(id.clone(), made.lines);
            let made_lines = MadeLines {
                calls,
                origins: made.origins,
                removed: made.removed,
                read_with: made.read_with,
            };
            Arc::make_mut(&mut self.view.made).insert(id.clone(), Arc::new(made_lines));
            let before_own = Arc::make_mut(&mut self.view.before_own);
            match made.before_own {
                Some(own) => before_own.insert(id.clone(), own),
                None => before_own.remove(id),
            };
        }
        Arc::make_mut(&mut self.view.sources).insert(id.clone(), state);
    }

    /// A source that had no Lines of its own shows itself, unless its effect still has some at another source.
    fn show_if_nothing_else_does(&mut self, id: &HssId, effect: Option<&EffectBlock>) {
        let mut sources = effect.into_iter().flat_map(|effect| &effect.sources);
        let has_lines = |id| {
            self.view
                .lines
                .get(id)
                .is_some_and(|lines| !lines.is_empty())
        };
        if has_lines(id) || sources.any(has_lines) || !self.view.lines.contains_key(id) {
            return;
        }
        Arc::make_mut(&mut self.view.lines).remove(id);
        Arc::make_mut(&mut self.view.before_own).remove(id);
        Arc::make_mut(&mut self.view.made).remove(id);
    }
}

/// Without places the Lines are from a compiled ASS, where the changes they had then are in them.
fn have_places(calls: &[BlockLines]) -> bool {
    let mut lines = calls
        .iter()
        .filter_map(|call| call.lines.as_ref())
        .flatten();
    lines.all(|line| line.place.is_some())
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
    fn new(source: &LiveSource<'_>, calls: Arc<Vec<BlockLines>>, file: &Arc<LiveBlocks>) -> Self {
        let (block, effect, motion) = source.bare;
        Self {
            source: block.clone(),
            effect: effect.cloned(),
            motion: motion.cloned(),
            changes: source.changes.iter().copied().cloned().collect(),
            calls,
            file: Arc::clone(file),
        }
    }

    fn with_changes(self, source: &LiveSource<'_>) -> Self {
        Self {
            changes: source.changes.iter().copied().cloned().collect(),
            ..self
        }
    }

    fn is_from(&self, source: &LiveSource<'_>) -> bool {
        source.bare == (&self.source, self.effect.as_ref(), self.motion.as_ref())
    }
}

/// What the last runs made, seen from the file as it is now. Those runs share few versions of the
/// file, so each version is compared once.
struct Known<'a> {
    made: &'a BTreeMap<HssId, MadeSource>,
    now: &'a Arc<LiveBlocks>,
    versions: Vec<Version<'a>>,
}

struct Version<'a> {
    file: Arc<LiveBlocks>,
    same_setup: bool,
    same_karaoke: bool,
    same_blocks: bool,
    effects_with_changed_sources: HashSet<&'a HssId>,
}

impl<'a> Known<'a> {
    fn new(made: &'a BTreeMap<HssId, MadeSource>, now: &'a Arc<LiveBlocks>) -> Self {
        let mut versions: Vec<Version<'a>> = Vec::new();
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
                effects_with_changed_sources: now.effects_with_changed_sources(&made.file),
            });
        }
        Self {
            made,
            now,
            versions,
        }
    }

    fn unchanged(&self, maker: &LineMaker<'_>, source: &LiveSource<'_>) -> Option<MadeSource> {
        let made = self.made.get(source.id)?;
        let version = self
            .versions
            .iter()
            .find(|version| Arc::ptr_eq(&version.file, &made.file))?;
        let is_same = match maker.made_from(source) {
            MadeFrom::File => version.same_blocks,
            MadeFrom::Karaoke => version.same_karaoke,
            MadeFrom::Source => {
                let has_other_stops = |effect: &EffectBlock| {
                    version.effects_with_changed_sources.contains(&effect.id)
                        && blends_its_sources(effect)
                };
                version.same_setup
                    && made.is_from(source)
                    && !source.bare.1.is_some_and(has_other_stops)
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
    calls: Mutex<Vec<BlockLines>>,
    failures: Mutex<Vec<BlockFailure>>,
}

impl<'a> EachAlone<'a> {
    fn new(inner: &'a dyn GeneratorProvider) -> Self {
        Self {
            inner,
            calls: Mutex::default(),
            failures: Mutex::default(),
        }
    }

    fn finish(self) -> (Vec<BlockLines>, Vec<BlockFailure>) {
        let calls = self.calls.into_inner();
        let failures = self.failures.into_inner();
        (
            calls.unwrap_or_else(PoisonError::into_inner),
            failures.unwrap_or_else(PoisonError::into_inner),
        )
    }

    fn keep(&self, block: &HssId, lines: Option<Vec<GeneratedAssLine>>) {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.push(BlockLines {
            block: block.clone(),
            lines,
        });
    }

    fn note(&self, block: &HssId, made: Made) -> Made {
        self.keep(block, made.as_ref().ok().cloned().flatten());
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

/// Gives again what each block gave before.
struct Replay<'a>(&'a [BlockLines]);

impl Replay<'_> {
    fn of(&self, block: Option<&HssId>) -> Made {
        let mut calls = self.0.iter();
        let call = calls.find(|call| Some(&call.block) == block);
        Ok(call.and_then(|call| call.lines.clone()))
    }
}

impl GeneratorProvider for Replay<'_> {
    fn run_templates(
        &self,
        templates: &[&TemplateBlock],
        _: &KaraokeBlock,
        _: &GeneratorContext<'_>,
    ) -> Made {
        self.of(templates.first().map(|template| &template.id))
    }

    fn run_graph(&self, graph: &GraphBlock, _: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        self.of(Some(&graph.id))
    }

    fn run_effect(&self, effect: &EffectBlock, _: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        self.of(Some(&effect.id))
    }

    fn run_motion(&self, motion: &MotionBlock, _: &HssBlock, _: &GeneratorContext<'_>) -> Made {
        self.of(Some(&motion.id))
    }
}
