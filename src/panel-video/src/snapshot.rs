use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::Path;

use image::{ColorType, ImageEncoder as _, codecs::png::PngEncoder};

/// What a snapshot of the shown frame holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSnapshotMode {
    RawVideo,
    SubbedVideo,
    SubtitlesOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnapshotPixels {
    Rgb(Vec<u8>),
    /// Straight alpha.
    Rgba(Vec<u8>),
}

/// A picture of the shown frame, at the video's own size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoSnapshot {
    pub width: u32,
    pub height: u32,
    pub pixels: SnapshotPixels,
}

impl VideoSnapshot {
    pub fn encode_png(&self) -> Result<Vec<u8>, String> {
        let (pixels, colour) = match &self.pixels {
            SnapshotPixels::Rgb(pixels) => (pixels, ColorType::Rgb8),
            SnapshotPixels::Rgba(pixels) => (pixels, ColorType::Rgba8),
        };
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(pixels, self.width, self.height, colour.into())
            .map_err(|e| format!("PNG encode failed: {e}"))?;
        Ok(png)
    }

    /// Writes the picture to `path`, which must not exist yet.
    pub fn save_new_png(&self, path: &Path) -> Result<(), String> {
        let png = self.encode_png()?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(&png))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}
