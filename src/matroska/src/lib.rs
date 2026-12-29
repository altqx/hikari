#![forbid(unsafe_code)]

pub mod attachments;
pub mod codec;
pub mod ffmpeg;
pub mod helper_port;
pub mod loader;
pub mod mux;
pub mod port;

pub use attachments::{EbmlAttachmentReader, list_attachments};
pub use codec::{
    MatroskaCodec, matroska_codec, matroska_document, matroska_line, srt_time_text, utf8_or_empty,
};
pub use helper_port::HelperMatroskaPort;
pub use loader::{MatroskaLoadHooks, MatroskaLoadState, MatroskaLoaded, MatroskaSubtitleLoad};
pub use port::{
    AttachmentBlob, AttachmentMeta, AttachmentReadLimits, AttachmentReader, MatroskaError,
    MatroskaFailure, MatroskaPacket, MatroskaPort, MatroskaSubtitles, MatroskaTrack, OfferedTrack,
    matroska_subtitle_path, offered_tracks, subtitles_from_mkv_enabled,
};
