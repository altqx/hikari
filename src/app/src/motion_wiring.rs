use std::sync::Arc;

use gpui::App;
use hikari_ffms2::Ffms2DecoderFactory;
use hikari_visual_overlay::AnalysisDecoders;

pub(crate) fn install(cx: &mut App) {
    cx.set_global(AnalysisDecoders(Arc::new(Ffms2DecoderFactory::new(0))));
}
