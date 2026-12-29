#![forbid(unsafe_code)]

mod buttons;
pub mod paint;
pub mod panel;
pub mod spectrum_tiles;
#[cfg(test)]
mod test_audio;
pub mod view;

pub use panel::{AUDIO_PANEL_ID, AudioPanelRegistration, register_audio_panel};
pub use view::{
    AudioLoading, AudioMinBodySink, AudioOutputControl, AudioPanelPlayer, AudioPanelShared,
    AudioPanelVideo, AudioPanelVideoHandle, AudioPanelView, ShownVideo, active_audio_panel,
    audio_panel_in, output_devices_changed,
};
