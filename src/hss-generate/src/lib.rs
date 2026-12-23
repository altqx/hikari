#![forbid(unsafe_code)]

mod frames;
mod gradient;
mod graph;
mod layers;
mod motion;
mod scratch;
mod templates;

use hikari_hss::{
    CompileError, EffectBlock, EffectKind, GeneratedAssLine, GeneratorContext, GeneratorFailure,
    GeneratorProvider, GraphBlock, HssBlock, HssId, KaraokeBlock, MotionBlock, TemplateBlock,
};
use hikari_motion_data::FrameTimes;
use hikari_seams::TextMeasurePort;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub use gradient::{gradient_spec, settled_gradient, write_gradient};
pub use scratch::{generated_line, source_document};

/// `None` when this version can't run the block at all.
pub type Made = Result<Option<Vec<GeneratedAssLine>>, GeneratorFailure>;

/// Ends a run from another thread.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Whether the Lua in this file, as it is now, may run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LuaPermission {
    Allowed,
    #[default]
    Denied,
}

/// Measures text in the user's fonts and the file's own. Without one, a tool that needs a size fails.
#[derive(Clone, Default)]
pub struct Measure(pub Option<Arc<dyn TextMeasurePort>>);

impl fmt::Debug for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Measure").field(&self.0.is_some()).finish()
    }
}

/// What the generators read besides the file.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub frame_times: Option<FrameTimes>,
    pub video_size: Option<(u32, u32)>,
    pub measure: Measure,
    pub lua: LuaPermission,
    pub stop: Stop,
}

/// Runs a file's templates, graphs, effects and motion.
#[derive(Debug, Default)]
pub struct Generators {
    pub inputs: Inputs,
}

impl Generators {
    fn finish(&self, block: &HssId, source: &HssId, made: Made) -> Result<OutLines, CompileError> {
        let made = if self.inputs.stop.is_stopped() {
            Err(GeneratorFailure::Stopped)
        } else {
            made
        };
        made.map_err(|failure| CompileError::Generator {
            block: block.clone(),
            source: source.clone(),
            failure,
        })
    }
}

type OutLines = Option<Vec<GeneratedAssLine>>;

fn id_of(source: &HssBlock) -> Result<&HssId, CompileError> {
    source.id().ok_or(CompileError::CannotCompile(Vec::new()))
}

impl GeneratorProvider for Generators {
    fn run_templates(
        &self,
        templates: &[&TemplateBlock],
        karaoke: &KaraokeBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<OutLines, CompileError> {
        let Some(first) = templates.first() else {
            return Ok(None);
        };
        let made = templates::lines(templates, karaoke, ctx, &self.inputs);
        self.finish(&first.id, &karaoke.id, made)
    }

    fn run_graph(
        &self,
        graph: &GraphBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<OutLines, CompileError> {
        let made = graph::lines(graph, source, ctx, &self.inputs);
        self.finish(&graph.id, id_of(source)?, made)
    }

    fn run_effect(
        &self,
        effect: &EffectBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<OutLines, CompileError> {
        let made = match effect.kind {
            EffectKind::Gradient => gradient::lines(effect, source, ctx, &self.inputs),
            EffectKind::Layers => layers::lines(effect, source, ctx, &self.inputs),
            EffectKind::Frames => frames::lines(effect, source, ctx, &self.inputs),
            EffectKind::Other(_) => Ok(None),
        };
        self.finish(&effect.id, id_of(source)?, made)
    }

    fn run_motion(
        &self,
        motion: &MotionBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<OutLines, CompileError> {
        let made = motion::lines(motion, source, ctx, &self.inputs);
        self.finish(&motion.id, id_of(source)?, made)
    }
}
