use std::sync::Arc;

use gpui::App;
use hikari_ffms2::Ffms2DecoderFactory;
use hikari_visual_overlay::AnalysisDecoders;

pub(crate) fn install(decoders: Arc<Ffms2DecoderFactory>, cx: &mut App) {
    cx.set_global(AnalysisDecoders(decoders));
}
