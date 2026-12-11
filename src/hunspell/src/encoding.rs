#[cfg(feature = "vcpkg")]
use encoding_rs::EncoderResult;
use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
#[cfg(feature = "vcpkg")]
use std::ffi::c_char;

/// Resolves a Hunspell `SET` encoding name to an `encoding_rs` [`Encoding`].
pub fn lookup_encoding(name: &str) -> &'static Encoding {
    let trimmed = name.trim();
    let upper = trimmed.to_ascii_uppercase();
    if matches!(upper.as_str(), "UTF-8" | "UTF8") {
        return UTF_8;
    }
    if upper == "MICROSOFT-CP1251" {
        return Encoding::for_label(b"windows-1251").unwrap_or(WINDOWS_1252);
    }
    if matches!(upper.as_str(), "TIS620-2533" | "TIS-620") {
        return Encoding::for_label(b"windows-874").unwrap_or(WINDOWS_1252);
    }
    if let Some(rest) = upper.strip_prefix("ISO8859-") {
        let label = format!("ISO-8859-{rest}");
        return Encoding::for_label(label.as_bytes()).unwrap_or(WINDOWS_1252);
    }
    Encoding::for_label(trimmed.as_bytes()).unwrap_or(WINDOWS_1252)
}

/// Encodes `word` into `scratch` as a NUL-terminated byte string in `encoding`, rejecting empty
/// strings, embedded NULs, and characters unrepresentable in `encoding`.
#[cfg(feature = "vcpkg")]
pub fn encode_cstr_into(
    word: &str,
    encoding: &'static Encoding,
    scratch: &mut Vec<u8>,
) -> Option<*const c_char> {
    if word.is_empty() || word.as_bytes().contains(&0) {
        return None;
    }
    if encoding == UTF_8 {
        scratch.clear();
        scratch.extend_from_slice(word.as_bytes());
        scratch.push(0);
        return Some(scratch.as_ptr().cast::<c_char>());
    }

    let mut encoder = encoding.new_encoder();
    let mut needed = word.len().saturating_mul(4).max(64) + 1;
    loop {
        if scratch.len() < needed {
            scratch.resize(needed, 0);
        }
        let limit = scratch.len() - 1;
        let (result, _read, written) =
            encoder.encode_from_utf8_without_replacement(word, &mut scratch[..limit], true);
        match result {
            EncoderResult::InputEmpty => {
                if written == 0 || scratch[..written].contains(&0) {
                    return None;
                }
                scratch[written] = 0;
                return Some(scratch.as_ptr().cast::<c_char>());
            }
            EncoderResult::Unmappable(_) => return None,
            EncoderResult::OutputFull => {
                needed = scratch.len().saturating_mul(2);
                encoder = encoding.new_encoder();
            }
        }
    }
}

/// Decodes dictionary-encoded suggestion bytes into a UTF-8 `String`.
#[cfg(feature = "vcpkg")]
pub fn decode_bytes(bytes: &[u8], encoding: &'static Encoding) -> String {
    if encoding == UTF_8 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let (decoded, _, _) = encoding.decode(bytes);
    decoded.into_owned()
}
