use crate::encoding::{
    Codec, decode_encoding_rs_strict, decode_iso_8859_1, decode_iso_8859_16, decode_utf16_strict,
    decode_utf32_strict, resolve_codec,
};
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use std::borrow::Cow;
use std::path::Path;

/// Line-ending folding platform convention for legacy text files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyTextPlatform {
    Windows,
    Linux,
}

#[cfg(windows)]
pub const CURRENT_LEGACY_TEXT_PLATFORM: LegacyTextPlatform = LegacyTextPlatform::Windows;

#[cfg(not(windows))]
pub const CURRENT_LEGACY_TEXT_PLATFORM: LegacyTextPlatform = LegacyTextPlatform::Linux;

/// Returns true when `bytes` is valid UTF-8 containing at least one non-ASCII byte.
pub fn legacy_is_utf8_without_bom(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| b > 0x7F) && std::str::from_utf8(bytes).is_ok()
}

fn is_truncated_utf8(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => false,
        Err(err) => {
            err.error_len().is_none() && bytes[..err.valid_up_to()].iter().any(|&b| b > 0x7F)
        }
    }
}

fn looks_like_iso_8859_16_romanian(bytes: &[u8]) -> bool {
    let mut non_ascii = 0usize;
    let mut romanian_hits = 0usize;
    let mut control_c1 = false;
    for &b in bytes {
        if b < 0x80 {
            continue;
        }
        non_ascii += 1;
        if (0x80..=0x9F).contains(&b) {
            control_c1 = true;
            break;
        }
        if matches!(b, 0xAA | 0xBA | 0xDE | 0xFE | 0xC3 | 0xE3 | 0xCE | 0xEE) {
            romanian_hits += 1;
        }
    }
    !control_c1
        && non_ascii >= 4
        && romanian_hits * 2 >= non_ascii
        && bytes
            .iter()
            .any(|&b| matches!(b, 0xAA | 0xBA | 0xDE | 0xFE))
}

fn has_windows_1252_c1(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| (0x80..=0x9F).contains(&b))
}

/// Detects the character set name for `bytes`, upper-cased, or empty when `bytes` is empty.
pub fn legacy_detect_charset(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
    {
        return "UTF-32".to_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return "UTF-16".to_owned();
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return "UTF-8".to_owned();
    }
    if bytes.iter().all(|&b| b <= 0x7F) && !bytes.contains(&0x1B) {
        return "ASCII".to_owned();
    }
    if is_truncated_utf8(bytes) {
        return "UTF-8".to_owned();
    }

    // Pass last=false so a truncated trailing multibyte sequence does not disqualify the true charset before strict decoding.
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Allow);
    detector.feed(bytes, false);
    let detected = detector.guess(None, Utf8Detection::Allow);
    let upper = detected.name().to_ascii_uppercase();

    if (upper == "WINDOWS-1250" || upper == "WINDOWS-1252")
        && looks_like_iso_8859_16_romanian(bytes)
    {
        return "ISO-8859-16".to_owned();
    }
    if upper == "WINDOWS-1252" && !has_windows_1252_c1(bytes) {
        return "ISO-8859-1".to_owned();
    }
    upper
}

fn is_wide_charset(name: &str) -> bool {
    name.starts_with("UTF-16") || name.starts_with("UTF-32")
}

fn fold_crlf(bytes: &[u8]) -> Cow<'_, [u8]> {
    if !bytes.contains(&b'\r') {
        return Cow::Borrowed(bytes);
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    Cow::Owned(out)
}

fn wide_decode(name: &str, bytes: &[u8], platform: LegacyTextPlatform) -> Option<String> {
    let little_by_default = platform == LegacyTextPlatform::Windows;
    match name {
        "UTF-16LE" => decode_utf16_strict(bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes), true),
        "UTF-16BE" => {
            decode_utf16_strict(bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes), false)
        }
        "UTF-32LE" => decode_utf32_strict(
            bytes
                .strip_prefix(&[0xFF, 0xFE, 0x00, 0x00])
                .unwrap_or(bytes),
            true,
        ),
        "UTF-32BE" => decode_utf32_strict(
            bytes
                .strip_prefix(&[0x00, 0x00, 0xFE, 0xFF])
                .unwrap_or(bytes),
            false,
        ),
        "UTF-32" => {
            if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
                decode_utf32_strict(rest, true)
            } else if let Some(rest) = bytes.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
                decode_utf32_strict(rest, false)
            } else {
                decode_utf32_strict(bytes, little_by_default)
            }
        }
        "UTF-16" => {
            if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
                decode_utf16_strict(rest, true)
            } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
                decode_utf16_strict(rest, false)
            } else {
                decode_utf16_strict(bytes, little_by_default)
            }
        }
        _ => None,
    }
}

fn iso_2022_jp_ends_in_ascii(bytes: &[u8]) -> bool {
    let mut in_ascii = true;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1B {
            if i + 2 >= bytes.len() {
                return false;
            }
            match (bytes[i + 1], bytes[i + 2]) {
                (b'(', b'B' | b'J') => {
                    in_ascii = true;
                    i += 3;
                }
                (b'$', b'@' | b'B') => {
                    in_ascii = false;
                    i += 3;
                }
                (b'$', b'(') if i + 3 < bytes.len() && bytes[i + 3] == b'D' => {
                    in_ascii = false;
                    i += 4;
                }
                _ => return false,
            }
        } else {
            i += 1;
        }
    }
    in_ascii
}

fn decode_named(name: &str, bytes: &[u8]) -> Option<String> {
    if name == "ISO-2022-JP" && !iso_2022_jp_ends_in_ascii(bytes) {
        return None;
    }
    match resolve_codec(name)? {
        Codec::Utf8 => std::str::from_utf8(bytes).ok().map(str::to_owned),
        Codec::Iso8859_1 => Some(decode_iso_8859_1(bytes)),
        Codec::Iso8859_16 => Some(decode_iso_8859_16(bytes)),
        Codec::EncodingRs(enc) => decode_encoding_rs_strict(enc, bytes),
        Codec::Utf16Le => decode_utf16_strict(bytes, true),
        Codec::Utf16Be => decode_utf16_strict(bytes, false),
        Codec::Utf32Le => decode_utf32_strict(bytes, true),
        Codec::Utf32Be => decode_utf32_strict(bytes, false),
    }
}

/// Decodes a legacy subtitle or text file buffer using BOM, UTF-8, or detected charset.
///
/// On Windows, CRLF is folded to LF for non-wide encodings. Returns `None` on empty or invalid text.
pub fn decode_legacy_text(bytes: &[u8], platform: LegacyTextPlatform) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let has_utf8_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    let is_utf8 = has_utf8_bom || legacy_is_utf8_without_bom(bytes);
    let charset = if is_utf8 {
        String::new()
    } else {
        legacy_detect_charset(bytes)
    };
    let wide = is_wide_charset(&charset);
    let data = if platform == LegacyTextPlatform::Windows && !wide {
        fold_crlf(bytes)
    } else {
        Cow::Borrowed(bytes)
    };

    let decoded = if is_utf8 {
        let slice = if has_utf8_bom { &data[3..] } else { &data };
        std::str::from_utf8(slice).ok().map(str::to_owned)
    } else if wide {
        wide_decode(&charset, &data, platform)
    } else if charset.is_empty() {
        std::str::from_utf8(&data).ok().map(str::to_owned)
    } else {
        decode_named(&charset, &data)
    }?;

    if decoded.is_empty() {
        return None;
    }
    Some(decoded)
}

/// Reads and decodes a legacy text file using the current platform's line-ending convention.
pub fn read_legacy_text_file(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    decode_legacy_text(&bytes, CURRENT_LEGACY_TEXT_PLATFORM)
}
