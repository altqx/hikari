use crate::encoding::utf8_from;
use crate::legacy::legacy_detect_charset;

/// Character encodings supported for lyrics import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LyricsEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Gb18030,
    Big5,
    ShiftJis,
    EucKr,
}

impl LyricsEncoding {
    pub fn as_name(self) -> &'static str {
        match self {
            LyricsEncoding::Utf8 => "UTF-8",
            LyricsEncoding::Utf16Le => "UTF-16LE",
            LyricsEncoding::Utf16Be => "UTF-16BE",
            LyricsEncoding::Gb18030 => "GB18030",
            LyricsEncoding::Big5 => "Big5",
            LyricsEncoding::ShiftJis => "Shift_JIS",
            LyricsEncoding::EucKr => "EUC-KR",
        }
    }
}

/// Returns the encoding named by a BOM, or `Utf8` when `bytes` is valid UTF-8.
pub fn evident_lyrics_encoding(bytes: &[u8]) -> Option<LyricsEncoding> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(LyricsEncoding::Utf8);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Some(LyricsEncoding::Utf16Le);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Some(LyricsEncoding::Utf16Be);
    }
    if std::str::from_utf8(bytes).is_ok() {
        return Some(LyricsEncoding::Utf8);
    }
    None
}

/// Detects the lyrics encoding by BOM, valid UTF-8, or detector guess, defaulting to `Gb18030`.
pub fn detect_lyrics_encoding(bytes: &[u8]) -> LyricsEncoding {
    if let Some(evident) = evident_lyrics_encoding(bytes) {
        return evident;
    }
    match legacy_detect_charset(bytes).as_str() {
        "BIG5" => LyricsEncoding::Big5,
        "SHIFT_JIS" => LyricsEncoding::ShiftJis,
        "EUC-KR" | "UHC" => LyricsEncoding::EucKr,
        _ => LyricsEncoding::Gb18030,
    }
}

/// Strictly decodes `bytes` from `encoding` into UTF-8 without a leading BOM.
pub fn lyrics_utf8(bytes: &[u8], encoding: LyricsEncoding) -> Option<Vec<u8>> {
    utf8_from(bytes, encoding.as_name())
}
