use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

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

pub struct SnapshotPicture {
    pub width: u32,
    pub height: u32,
    pub pixels: SnapshotPixels,
}

/// The shown frame, at the video's own size. Drawing it may wait for the decoder.
pub struct VideoSnapshot {
    pub width: u32,
    pub height: u32,
    draw: Box<dyn FnOnce() -> Result<SnapshotPicture, String> + Send>,
}

impl VideoSnapshot {
    pub fn new(
        width: u32,
        height: u32,
        draw: impl FnOnce() -> Result<SnapshotPicture, String> + Send + 'static,
    ) -> Self {
        Self {
            width,
            height,
            draw: Box::new(draw),
        }
    }

    pub fn draw(self) -> Result<SnapshotPicture, String> {
        (self.draw)()
    }

    pub fn encode_png(self) -> Result<Vec<u8>, String> {
        let picture = self.draw()?;
        let (pixels, colour) = match &picture.pixels {
            SnapshotPixels::Rgb(pixels) => (pixels, ColorType::Rgb8),
            SnapshotPixels::Rgba(pixels) => (pixels, ColorType::Rgba8),
        };
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(pixels, picture.width, picture.height, colour.into())
            .map_err(|e| format!("PNG encode failed: {e}"))?;
        Ok(png)
    }
}

/// A snapshot and its new, still empty file, which keeps the name until the picture is in it.
pub struct UnsavedSnapshot {
    snapshot: VideoSnapshot,
    path: PathBuf,
    file: File,
}

impl UnsavedSnapshot {
    /// Creates the file at `path`, which must not exist yet.
    pub(crate) fn create(snapshot: VideoSnapshot, path: PathBuf) -> Result<Self, String> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| cannot_write(&path, &e))?;
        Ok(Self {
            snapshot,
            path,
            file,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Fills the file, or removes it if that fails.
    pub fn save(self) -> Result<(), String> {
        let Self {
            snapshot,
            path,
            mut file,
        } = self;
        let saved = snapshot
            .encode_png()
            .and_then(|png| file.write_all(&png).map_err(|e| cannot_write(&path, &e)));
        if saved.is_err() {
            drop(file);
            let _ = std::fs::remove_file(&path);
        }
        saved
    }
}

fn cannot_write(path: &Path, error: &std::io::Error) -> String {
    format!("cannot write {}: {error}", path.display())
}
