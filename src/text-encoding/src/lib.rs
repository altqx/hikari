#![forbid(unsafe_code)]

mod encoding;
mod legacy;
mod lyrics;

pub use encoding::{
    Encoded, TextEncoding, encode_utf8, encoding_label, is_wide_text, reopen_encodings,
    suggested_encoding, utf8_from,
};
pub use legacy::{
    CURRENT_LEGACY_TEXT_PLATFORM, LegacyTextPlatform, decode_legacy_text, decode_wx_conv_auto,
    legacy_detect_charset, legacy_is_utf8_without_bom, read_legacy_text_file,
};
pub use lyrics::{LyricsEncoding, detect_lyrics_encoding, evident_lyrics_encoding, lyrics_utf8};
