use std::sync::Arc;

use hikari_api::{EffectsHost, TypesetHost};
use hikari_audio_core::SharedAudioPeaks;
use hikari_node_effects::{AudioPeaksInput, NodeEffectOptions};
use hikari_seams::{AudioPeaksPort as _, ServiceRegistry};
use hikari_visual_tools::PerspectiveTextMeasure;

/// Node effects and text measuring over the app's services.
pub(super) struct EffectsPort {
    pub(super) services: Option<ServiceRegistry>,
    pub(super) audio: Option<Arc<SharedAudioPeaks>>,
}

impl EffectsHost for EffectsPort {
    fn options(&self) -> NodeEffectOptions<'_> {
        let services = self.services.as_ref();
        NodeEffectOptions {
            measure: services.map(|services| services.text_measure().as_ref()),
            lua: services.map(|services| services.lua_node_executor().as_ref()),
            audio: self
                .audio
                .as_ref()
                .filter(|audio| audio.sample_rate().is_some())
                .map(|audio| AudioPeaksInput {
                    port: audio.as_ref(),
                    identity: String::new(),
                }),
            ..NodeEffectOptions::default()
        }
    }
}

impl TypesetHost for EffectsPort {
    fn measure(&self) -> PerspectiveTextMeasure<'_> {
        PerspectiveTextMeasure {
            port: self
                .services
                .as_ref()
                .map(|services| services.text_measure().as_ref()),
            ..PerspectiveTextMeasure::default()
        }
    }
}
