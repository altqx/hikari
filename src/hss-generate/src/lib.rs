#![forbid(unsafe_code)]

mod cache;
mod chance;
mod copy_effect;
#[cfg(test)]
mod effect_tests;
mod fields;
mod frames;
mod gradient;
mod gradient_edit;
mod graph;
mod installed_fonts;
mod layers;
mod lua_code;
mod media_reads;
mod motion;
mod motion_edit;
mod quicker;
mod scratch;
mod services;
mod templates;

use hikari_hss::{
    CompileError, EffectBlock, EffectKind, GeneratedAssLine, GeneratorContext, GeneratorFailure,
    GeneratorProvider, GraphBlock, HssBlock, HssId, KaraokeBlock, MotionBlock, TemplateBlock,
};
use hikari_motion_data::FrameTimes;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use hikari_automation::karaoke_templates::{
    DEFAULT_LUA_TIMEOUT, MAX_LUA_TIMEOUT, MIN_LUA_TIMEOUT,
};

pub use cache::{CacheSetup, CachedGenerators, FinishedLines, GeneratedCache, read_back};
pub use chance::uses_chance;
pub use copy_effect::{CopiedEffect, PastedEffect, copy_effect, paste_effect};
pub use frames::{frames_animations, frames_items};
pub use gradient::{blends_its_sources, gradient_spec, settled_gradient, write_gradient};
pub use gradient_edit::{kept_gradients, set_gradient};
pub use installed_fonts::InstalledFonts;
pub use layers::{layer_items, layer_options};
pub use lua_code::{
    LuaCodeId, LuaPermission, graph_code, lua_codes, permission_to_try, templates_code,
};
pub use media_reads::reads_frame_times;
pub use motion_edit::{
    MotionExtension, MotionRefusal, SelectedMotion, check_extend_motion, extend_motion,
    motion_shift, remove_motion, selected_motion, set_motion,
};
pub use quicker::quicker_blocks;
pub use scratch::{WholeFile, generated_line, source_document};
pub use services::{AudioPeaks, LuaHelper, Services};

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

    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0)
    }
}

impl From<Arc<AtomicBool>> for Stop {
    fn from(is_stopped: Arc<AtomicBool>) -> Self {
        Self(is_stopped)
    }
}

/// What the generators read besides the file.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub frame_times: Option<FrameTimes>,
    pub video_size: Option<(u32, u32)>,
    pub lua: LuaPermission,
    pub lua_timeout: Option<Duration>,
    pub services: Services,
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
        templates::lines(templates, karaoke, ctx, &self.inputs)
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
