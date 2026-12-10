#![forbid(unsafe_code)]

//! The media helper: the 17 commands of `hikari-media-protocol` over a [`MediaBackend`], behind the helper endpoint.

pub mod backend;
pub mod batch;
mod helper;
pub mod index_file;
pub mod shrink;

pub use backend::MediaBackend;
pub use helper::MediaHelper;

use hikari_helper_endpoint::Exit;
use hikari_media_protocol::{HELPER_NAME, PROTOCOL_VERSION};
use std::io::{Read, Write};

/// Runs the helper over `input` and `output` until the host closes `input`.
pub fn run<B: MediaBackend>(
    backend: B,
    input: impl Read + Send + 'static,
    output: impl Write,
) -> Exit {
    hikari_helper_endpoint::run(
        HELPER_NAME,
        PROTOCOL_VERSION,
        input,
        output,
        &mut MediaHelper::new(backend),
    )
}
