#![forbid(unsafe_code)]

mod buttons;
pub mod paint;
pub mod panel;
pub mod spectrum_tiles;
pub mod view;

pub use paint::{
    AudioTextCache, DEFAULT_TEXT_CACHE_CAPACITY, TextColourKey, apply_theme_audio_colours,
    paint_audio_shapes, paint_audio_shapes_cached,
};
pub use panel::{AUDIO_PANEL_ID, AudioPanelRegistration, register_audio_panel};
pub use spectrum_tiles::{
    MAX_CACHED_TILES, SPECTRUM_TILE_HEIGHT, SPECTRUM_TILE_WIDTH, SpectrumTileCache,
    SpectrumTileKey, bgra_to_render_image,
};
pub use view::{
    AudioLoading, AudioMinBodySink, AudioOutputControl, AudioPanelPlayer, AudioPanelShared,
    AudioPanelVideo, AudioPanelVideoHandle, AudioPanelView, ShownVideo, active_audio_panel,
    audio_panel_in, output_devices_changed,
};
