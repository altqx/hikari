//! The media helper's C seam to FFMS2, libavformat and libswresample (ADR 0039).

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(feature = "vcpkg")]
pub mod ahead;
#[cfg(feature = "vcpkg")]
mod backend;
#[cfg(feature = "vcpkg")]
pub mod checks;
#[cfg(feature = "vcpkg")]
pub mod decoder;
#[cfg(feature = "vcpkg")]
pub mod index_file;
#[cfg(feature = "vcpkg")]
pub mod media;
#[cfg(feature = "vcpkg")]
pub mod playback;
#[cfg(feature = "vcpkg")]
pub mod playing;
#[cfg(feature = "vcpkg")]
mod sys;
pub mod yuv_simd;

#[cfg(feature = "vcpkg")]
pub use backend::Ffms2;
#[cfg(feature = "vcpkg")]
pub use decoder::{Ffms2DecoderFactory, Ffms2VideoDecoder};

/// Ends the process here with `status` if a graphics driver was used. NVIDIA's exit handler can wait forever for its own threads.
#[cfg(feature = "vcpkg")]
pub fn exit_past_drivers(status: i32) {
    if playback::DRIVER_USED.load(std::sync::atomic::Ordering::Relaxed) {
        playback::exit_at_once(status);
    }
}

#[cfg(not(feature = "vcpkg"))]
pub fn exit_past_drivers(_status: i32) {}

/// Names the FFMS2 index file of a video opened with one audio track, or -1 for none.
pub type IndexFileOf = Arc<dyn Fn(&Path, i32) -> PathBuf + Send + Sync>;

#[cfg(not(feature = "vcpkg"))]
#[derive(Clone, Default)]
pub struct Ffms2DecoderFactory;

#[cfg(not(feature = "vcpkg"))]
impl Ffms2DecoderFactory {
    pub fn new(
        _threads: i32,
        _media_helper: Option<PathBuf>,
        _index_file: Option<IndexFileOf>,
    ) -> Self {
        Self
    }

    pub fn hardware_switch(&self) -> Arc<std::sync::atomic::AtomicBool> {
        Arc::default()
    }
}

#[cfg(not(feature = "vcpkg"))]
impl hikari_video::frame::VideoDecoderFactory for Ffms2DecoderFactory {
    fn open(
        &self,
        _path: &Path,
    ) -> Result<Box<dyn hikari_video::frame::VideoDecoder>, hikari_video::frame::VideoDecodeError>
    {
        Err(hikari_video::frame::VideoDecodeError::UnsupportedFormat(
            "FFMS2 decoding requires the hikari-ffms2/vcpkg feature".to_owned(),
        ))
    }
}
