//! The media helper's C seam to FFMS2, libavformat and libswresample (ADR 0039).

#[cfg(feature = "vcpkg")]
mod backend;
#[cfg(feature = "vcpkg")]
pub mod checks;
#[cfg(feature = "vcpkg")]
pub mod decoder;
#[cfg(feature = "vcpkg")]
pub mod media;
#[cfg(feature = "vcpkg")]
mod sys;
pub mod yuv_simd;

#[cfg(feature = "vcpkg")]
pub use backend::Ffms2;
#[cfg(feature = "vcpkg")]
pub use decoder::{Ffms2DecoderFactory, Ffms2VideoDecoder};

#[cfg(not(feature = "vcpkg"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Ffms2DecoderFactory {
    pub threads: i32,
}

#[cfg(not(feature = "vcpkg"))]
impl Ffms2DecoderFactory {
    pub const fn new(threads: i32) -> Self {
        Self { threads }
    }
}

#[cfg(not(feature = "vcpkg"))]
impl hikari_video::frame::VideoDecoderFactory for Ffms2DecoderFactory {
    fn open(
        &self,
        _path: &std::path::Path,
    ) -> Result<Box<dyn hikari_video::frame::VideoDecoder>, hikari_video::frame::VideoDecodeError>
    {
        Err(hikari_video::frame::VideoDecodeError::UnsupportedFormat(
            "FFMS2 decoding requires the hikari-ffms2/vcpkg feature".to_owned(),
        ))
    }
}
