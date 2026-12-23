use hikari_seams::{AudioPeaksPort, GlyphOutlinePort, LuaNodeExecutor, TextMeasurePort};
use std::fmt;
use std::sync::Arc;

/// The sound a graph reads, and a name that changes when the sound does.
#[derive(Clone)]
pub struct AudioPeaks {
    pub port: Arc<dyn AudioPeaksPort>,
    pub identity: String,
}

/// The parts of HikariSub a generator asks while it runs.
#[derive(Clone, Default)]
pub struct Services {
    pub text: Option<Arc<dyn TextMeasurePort>>,
    pub glyphs: Option<Arc<dyn GlyphOutlinePort>>,
    pub audio: Option<AudioPeaks>,
    pub lua_nodes: Option<Arc<dyn LuaNodeExecutor>>,
}

impl fmt::Debug for Services {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Services")
            .field("text", &self.text.is_some())
            .field("glyphs", &self.glyphs.is_some())
            .field("audio", &self.audio.as_ref().map(|audio| &audio.identity))
            .field("lua_nodes", &self.lua_nodes.is_some())
            .finish()
    }
}
