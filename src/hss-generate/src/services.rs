use hikari_node_effects::{ImageSourcePort, NodeEffectCache};
use hikari_seams::{AudioPeaksPort, GlyphOutlinePort, LuaNodeExecutor, TextMeasurePort};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// The sound a graph reads, and a name that changes when the sound does.
#[derive(Clone)]
pub struct AudioPeaks {
    pub port: Arc<dyn AudioPeaksPort>,
    pub identity: String,
}

/// The program that runs templates.
#[derive(Debug, Clone)]
pub struct LuaHelper {
    pub path: PathBuf,
    /// The folders `require` searches, one on each line.
    pub include: String,
}

/// The parts of HikariSub a generator asks while it runs.
#[derive(Clone, Default)]
pub struct Services {
    pub text: Option<Arc<dyn TextMeasurePort>>,
    pub glyphs: Option<Arc<dyn GlyphOutlinePort>>,
    pub audio: Option<AudioPeaks>,
    pub lua_nodes: Option<Arc<dyn LuaNodeExecutor>>,
    pub images: Option<Arc<dyn ImageSourcePort>>,
    /// Keeps what each graph made from each source, so an edit runs a graph only on the sources it changed.
    pub graph_cache: Option<Arc<NodeEffectCache>>,
    /// Without it no template is run.
    pub templater: Option<LuaHelper>,
}

impl fmt::Debug for Services {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Services")
            .field("text", &self.text.is_some())
            .field("glyphs", &self.glyphs.is_some())
            .field("audio", &self.audio.as_ref().map(|audio| &audio.identity))
            .field("lua_nodes", &self.lua_nodes.is_some())
            .field("images", &self.images.is_some())
            .field("graph_cache", &self.graph_cache.is_some())
            .field("templater", &self.templater)
            .finish()
    }
}
