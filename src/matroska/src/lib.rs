#![forbid(unsafe_code)]

pub mod attachments;
pub mod codec;
pub mod ebml;
pub mod ffmpeg;
pub mod helper_port;
pub mod loader;
pub mod mux;
pub mod port;
pub mod timecodes;

pub use attachments::{EbmlAttachmentReader, list_attachments};
pub use codec::{
    MatroskaCodec, encode_srt, load_srt, matroska_codec, matroska_document, matroska_line,
    srt_time_text, utf8_or_empty,
};
pub use ebml::{
    EbmlMatroskaPort, parse_attachments_bytes, parse_subtitles_bytes, parse_tracks_bytes,
};
pub use helper_port::HelperMatroskaPort;
pub use loader::{MatroskaLoadHooks, MatroskaLoadState, MatroskaLoaded, MatroskaSubtitleLoad};
pub use port::{
    AttachmentBlob, AttachmentMeta, AttachmentReadLimits, AttachmentReader, MatroskaAttachment,
    MatroskaError, MatroskaFailure, MatroskaPacket, MatroskaPort, MatroskaSubtitles, MatroskaTrack,
    OfferedTrack, fonts_from_mkv_enabled, is_mkv_extension, matroska_subtitle_path, offered_tracks,
    subtitles_from_mkv_enabled,
};
pub use timecodes::{
    AegisubFrameTimes, TIMECODES_DENOMINATOR, Timecodes, TimecodesError, TimecodesFormat,
    TimecodesProblem, TimecodesRules, parse_timecodes,
};
