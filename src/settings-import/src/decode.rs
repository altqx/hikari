use std::fmt::Write as _;
use std::path::{Component, Path};

use sha2::{Digest, Sha256};

/// Maximum size in bytes accepted from an imported source file.
pub const MAX_SOURCE_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Platform text-mode reading rules (Windows stops at Ctrl+Z; CRLF folds to LF on both).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadBy {
    Windows,
    Linux,
}

/// Default [`ReadBy`] for the current target platform.
#[cfg(windows)]
pub const CURRENT_READ_BY: ReadBy = ReadBy::Windows;

/// Default [`ReadBy`] for the current target platform.
#[cfg(not(windows))]
pub const CURRENT_READ_BY: ReadBy = ReadBy::Linux;

/// Explicit single-byte decoding for non-UTF-8 files without a BOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interpretation {
    Latin1,
    Windows1252,
}

/// Metadata collected while decoding a legacy settings file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextEvidence {
    pub utf8_bom: bool,
    pub utf16_bom: bool,
    pub valid_utf8: bool,
    pub decoded: bool,
    pub crlf: bool,
    pub interpretation: String,
}

/// Result of decoding raw legacy settings bytes into LF-normalized UTF-8 text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecodedText {
    pub text: Option<String>,
    pub evidence: TextEvidence,
}

const CP1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

fn from_utf16(bytes: &[u8], big_endian: bool) -> Option<String> {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let units = chunks.iter().map(|&pair| {
        if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    });
    let mut out = String::with_capacity(bytes.len() / 2);
    for decoded in char::decode_utf16(units) {
        out.push(decoded.ok()?);
    }
    Some(out)
}

fn from_single_byte(bytes: &[u8], interpretation: Interpretation) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let code = if interpretation == Interpretation::Windows1252 && (0x80..=0x9F).contains(&b) {
            u32::from(CP1252_HIGH[usize::from(b - 0x80)])
        } else {
            u32::from(b)
        };
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        }
    }
    out
}

fn fold_bytes(bytes: &[u8], read_by: ReadBy, crlf: &mut bool) -> Vec<u8> {
    let slice = if read_by == ReadBy::Windows {
        match bytes.iter().position(|&b| b == 0x1A) {
            Some(pos) => &bytes[..pos],
            None => bytes,
        }
    } else {
        bytes
    };
    let mut out = Vec::with_capacity(slice.len());
    let mut i = 0;
    while i < slice.len() {
        if slice[i] == b'\r' && i + 1 < slice.len() && slice[i + 1] == b'\n' {
            *crlf = true;
            i += 1;
            continue;
        }
        out.push(slice[i]);
        i += 1;
    }
    out
}

/// Decodes raw settings bytes into LF-normalized UTF-8 text, recording BOM and encoding evidence.
pub fn decode_settings_text(
    bytes: &[u8],
    read_by: ReadBy,
    interpretation: Option<Interpretation>,
) -> DecodedText {
    let mut out = DecodedText::default();
    if bytes.len() > MAX_SOURCE_FILE_BYTES {
        return out;
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        out.evidence.utf8_bom = true;
        let body = fold_bytes(rest, read_by, &mut out.evidence.crlf);
        if let Ok(text) = String::from_utf8(body) {
            out.evidence.valid_utf8 = true;
            out.evidence.interpretation = "UTF-8".to_owned();
            out.text = Some(text);
        }
    } else if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        out.evidence.utf16_bom = true;
        let big = bytes.starts_with(&[0xFE, 0xFF]);
        if let Some(decoded) = from_utf16(&bytes[2..], big) {
            let folded = fold_bytes(decoded.as_bytes(), read_by, &mut out.evidence.crlf);
            if let Ok(text) = String::from_utf8(folded) {
                out.evidence.interpretation = if big {
                    "UTF-16BE".to_owned()
                } else {
                    "UTF-16LE".to_owned()
                };
                out.text = Some(text);
            }
        }
    } else {
        let body = fold_bytes(bytes, read_by, &mut out.evidence.crlf);
        match String::from_utf8(body) {
            Ok(text) => {
                out.evidence.valid_utf8 = true;
                out.evidence.interpretation = "UTF-8".to_owned();
                out.text = Some(text);
            }
            Err(err) => {
                if let Some(interp) = interpretation {
                    out.text = Some(from_single_byte(err.as_bytes(), interp));
                    out.evidence.interpretation = match interp {
                        Interpretation::Latin1 => "Latin-1".to_owned(),
                        Interpretation::Windows1252 => "Windows-1252".to_owned(),
                    };
                }
            }
        }
    }
    out.evidence.decoded = out.text.is_some();
    out
}

/// Computes the lowercase hexadecimal SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Returns `true` when `path` is a safe forward-slash relative path containing only normal segments.
pub fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty()
        || path.contains('\0')
        || path.contains('\\')
        || path.starts_with('/')
        || path.ends_with('/')
    {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    let mut has_segment = false;
    for comp in Path::new(path).components() {
        match comp {
            Component::Normal(_) => has_segment = true,
            _ => return false,
        }
    }
    has_segment
}
