use gpui::{App, Global};

/// A picture of the video at its own size, without subtitles.
pub struct StillPicture {
    pub width: u32,
    pub height: u32,
    /// Three bytes a pixel, without padding.
    pub rgb: Vec<u8>,
}

/// What the active window's video shows.
pub enum VideoStill {
    NoVideo,
    Playing,
    Shown {
        time_ms: i64,
        /// May wait for the decoder, so it belongs in the background.
        draw: Box<dyn FnOnce() -> Option<StillPicture> + Send>,
    },
}

/// Installed by the app, which has the videos.
pub struct VideoStillSource(pub fn(&App) -> VideoStill);

impl Global for VideoStillSource {}
