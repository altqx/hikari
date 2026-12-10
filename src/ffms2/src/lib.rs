//! The media helper's C seam to FFMS2, libavformat and libswresample (ADR 0039).

mod backend;
pub mod checks;
pub mod media;
mod sys;

pub use backend::Ffms2;
