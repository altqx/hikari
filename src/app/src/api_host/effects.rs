use std::sync::Arc;

use hikari_api::{EffectsHost, TypesetHost};
use hikari_audio_core::SharedAudioPeaks;
use hikari_node_effects::karaoke_layout::Resolution;
use hikari_node_effects::{AudioPeaksInput, NodeEffectOptions};
use hikari_seams::{AudioPeaksPort as _, FontEnvironment, ServiceRegistry};
use hikari_visual_tools::PerspectiveTextMeasure;

type FillInQuestion = dyn Fn(&str, bool, bool, &str) -> bool;

/// Node effects and text measuring over the app's services.
pub(super) struct EffectsPort {
    pub(super) services: Option<ServiceRegistry>,
    audio: Option<Arc<SharedAudioPeaks>>,
    video: Option<Resolution>,
    is_session_font: Box<dyn Fn(&str) -> bool>,
    may_fill_in: Box<FillInQuestion>,
}

impl EffectsPort {
    pub(super) fn new(
        services: Option<ServiceRegistry>,
        audio: Option<Arc<SharedAudioPeaks>>,
        video: Option<Resolution>,
        fonts: FontEnvironment,
    ) -> Self {
        let measure = services
            .as_ref()
            .map(|services| Arc::clone(services.text_measure()));
        let named = fonts.clone();
        Self {
            services,
            audio,
            video,
            is_session_font: Box::new(move |name| named.has_face_named(name)),
            may_fill_in: Box::new(move |family, bold, italic, text| {
                measure
                    .as_deref()
                    .is_some_and(|measure| fonts.may_fill_in(measure, family, bold, italic, text))
            }),
        }
    }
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
            video: self.video,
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
            leased: Some(&self.is_session_font),
            falls_back_to_leased: Some(&self.may_fill_in),
        }
    }
}
