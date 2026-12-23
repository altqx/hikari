use crate::legacy::legacy_detect_charset;
use crate::lyrics::{LyricsEncoding, evident_lyrics_encoding};
use encoding_rs::{DecoderResult, EncoderResult, Encoding};

const SUBSTITUTE_BYTE: u8 = 0x1A;

/// An encoding offered in the Reopen with Encoding menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextEncoding {
    pub name: &'static str,
    pub label: &'static str,
}

/// Result of encoding UTF-8 text into a target encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    pub bytes: Vec<u8>,
    pub unencodable: Vec<char>,
}

const REOPEN_ENCODINGS: [TextEncoding; 17] = [
    TextEncoding {
        name: "UTF-8",
        label: "UTF-8",
    },
    TextEncoding {
        name: "UTF-16LE",
        label: "UTF-16 LE",
    },
    TextEncoding {
        name: "UTF-16BE",
        label: "UTF-16 BE",
    },
    TextEncoding {
        name: "Shift_JIS",
        label: "Shift-JIS",
    },
    TextEncoding {
        name: "GB18030",
        label: "GB18030",
    },
    TextEncoding {
        name: "Big5",
        label: "Big5",
    },
    TextEncoding {
        name: "EUC-KR",
        label: "EUC-KR",
    },
    TextEncoding {
        name: "windows-1250",
        label: "Windows-1250",
    },
    TextEncoding {
        name: "windows-1251",
        label: "Windows-1251",
    },
    TextEncoding {
        name: "windows-1252",
        label: "Windows-1252",
    },
    TextEncoding {
        name: "windows-1253",
        label: "Windows-1253",
    },
    TextEncoding {
        name: "windows-1254",
        label: "Windows-1254",
    },
    TextEncoding {
        name: "windows-1257",
        label: "Windows-1257",
    },
    TextEncoding {
        name: "ISO-8859-1",
        label: "ISO-8859-1",
    },
    TextEncoding {
        name: "ISO-8859-2",
        label: "ISO-8859-2",
    },
    TextEncoding {
        name: "ISO-8859-15",
        label: "ISO-8859-15",
    },
    TextEncoding {
        name: "KOI8-R",
        label: "KOI8-R",
    },
];

const ISO_8859_16_HIGH: [char; 96] = [
    '\u{00A0}', '\u{0104}', '\u{0105}', '\u{0141}', '\u{20AC}', '\u{201E}', '\u{0160}', '\u{00A7}',
    '\u{0161}', '\u{00A9}', '\u{0218}', '\u{00AB}', '\u{0179}', '\u{00AD}', '\u{017A}', '\u{017B}',
    '\u{00B0}', '\u{00B1}', '\u{010C}', '\u{0142}', '\u{017D}', '\u{201D}', '\u{00B6}', '\u{00B7}',
    '\u{017E}', '\u{010D}', '\u{0219}', '\u{00BB}', '\u{0152}', '\u{0153}', '\u{0178}', '\u{017C}',
    '\u{00C0}', '\u{00C1}', '\u{00C2}', '\u{0102}', '\u{00C4}', '\u{0106}', '\u{00C6}', '\u{00C7}',
    '\u{00C8}', '\u{00C9}', '\u{00CA}', '\u{00CB}', '\u{00CC}', '\u{00CD}', '\u{00CE}', '\u{00CF}',
    '\u{0110}', '\u{0143}', '\u{00D2}', '\u{00D3}', '\u{00D4}', '\u{0150}', '\u{00D6}', '\u{015A}',
    '\u{0170}', '\u{00D9}', '\u{00DA}', '\u{00DB}', '\u{00DC}', '\u{0118}', '\u{021A}', '\u{00DF}',
    '\u{00E0}', '\u{00E1}', '\u{00E2}', '\u{0103}', '\u{00E4}', '\u{0107}', '\u{00E6}', '\u{00E7}',
    '\u{00E8}', '\u{00E9}', '\u{00EA}', '\u{00EB}', '\u{00EC}', '\u{00ED}', '\u{00EE}', '\u{00EF}',
    '\u{0111}', '\u{0144}', '\u{00F2}', '\u{00F3}', '\u{00F4}', '\u{0151}', '\u{00F6}', '\u{015B}',
    '\u{0171}', '\u{00F9}', '\u{00FA}', '\u{00FB}', '\u{00FC}', '\u{0119}', '\u{021B}', '\u{00FF}',
];

#[derive(Clone, Copy)]
pub(crate) enum Codec {
    Utf8,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
    Iso8859_1,
    Iso8859_16,
    EncodingRs(&'static Encoding),
}

pub(crate) fn compare_encoding_names(a: &str, b: &str) -> bool {
    let mut ai = a
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| b.to_ascii_lowercase());
    let mut bi = b
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| b.to_ascii_lowercase());
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if x == y => continue,
            _ => return false,
        }
    }
}

pub(crate) fn resolve_codec(name: &str) -> Option<Codec> {
    if compare_encoding_names(name, "UTF-8") || compare_encoding_names(name, "ASCII") {
        return Some(Codec::Utf8);
    }
    if compare_encoding_names(name, "UTF-16LE") {
        return Some(Codec::Utf16Le);
    }
    if compare_encoding_names(name, "UTF-16BE") {
        return Some(Codec::Utf16Be);
    }
    if compare_encoding_names(name, "UTF-32LE") {
        return Some(Codec::Utf32Le);
    }
    if compare_encoding_names(name, "UTF-32BE") {
        return Some(Codec::Utf32Be);
    }
    if compare_encoding_names(name, "ISO-8859-1")
        || compare_encoding_names(name, "latin1")
        || compare_encoding_names(name, "l1")
    {
        return Some(Codec::Iso8859_1);
    }
    if compare_encoding_names(name, "ISO-8859-16") || compare_encoding_names(name, "latin10") {
        return Some(Codec::Iso8859_16);
    }
    if compare_encoding_names(name, "UHC")
        || compare_encoding_names(name, "CP949")
        || compare_encoding_names(name, "windows-949")
    {
        return Some(Codec::EncodingRs(encoding_rs::EUC_KR));
    }
    Encoding::for_label(name.trim().as_bytes()).map(Codec::EncodingRs)
}

/// Returns the 17 encodings offered by Reopen with Encoding in menu order.
pub fn reopen_encodings() -> &'static [TextEncoding] {
    &REOPEN_ENCODINGS
}

/// Returns the display label for an encoding name, falling back to `name` itself.
pub fn encoding_label(name: &str) -> String {
    for entry in &REOPEN_ENCODINGS {
        if compare_encoding_names(entry.name, name) {
            return entry.label.to_owned();
        }
    }
    name.to_owned()
}

/// Suggests a non-UTF-8 encoding for `bytes`, or `None` when `bytes` is UTF-8/ASCII or unknown.
pub fn suggested_encoding(bytes: &[u8]) -> Option<String> {
    if let Some(evident) = evident_lyrics_encoding(bytes) {
        return match evident {
            LyricsEncoding::Utf16Le => Some("UTF-16LE".to_owned()),
            LyricsEncoding::Utf16Be => Some("UTF-16BE".to_owned()),
            _ => None,
        };
    }
    let name = legacy_detect_charset(bytes);
    if name.is_empty() || name == "ASCII" || name == "UTF-8" || resolve_codec(&name).is_none() {
        return None;
    }
    for entry in &REOPEN_ENCODINGS {
        if compare_encoding_names(entry.name, &name) {
            return Some(entry.name.to_owned());
        }
    }
    Some(name)
}

pub(crate) fn decode_utf16_strict(bytes: &[u8], little_endian: bool) -> Option<String> {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let units = chunks.iter().map(|&pair| {
        if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    let mut out = String::with_capacity(chunks.len());
    for decoded in char::decode_utf16(units) {
        out.push(decoded.ok()?);
    }
    Some(out)
}

pub(crate) fn decode_utf32_strict(bytes: &[u8], little_endian: bool) -> Option<String> {
    let (chunks, remainder) = bytes.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(chunks.len());
    for &quad in chunks {
        let code = if little_endian {
            u32::from_le_bytes(quad)
        } else {
            u32::from_be_bytes(quad)
        };
        out.push(char::from_u32(code)?);
    }
    Some(out)
}

pub(crate) fn decode_iso_8859_1(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        out.push(char::from(b));
    }
    out
}

pub(crate) fn decode_iso_8859_16(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b < 0xA0 {
            out.push(char::from(b));
        } else {
            out.push(ISO_8859_16_HIGH[(b - 0xA0) as usize]);
        }
    }
    out
}

pub(crate) fn decode_encoding_rs_strict(enc: &'static Encoding, bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    let mut decoder = enc.new_decoder_without_bom_handling();
    let max = decoder.max_utf8_buffer_length_without_replacement(bytes.len())?;
    let mut out = String::with_capacity(max);
    let (result, read) = decoder.decode_to_string_without_replacement(bytes, &mut out, true);
    match result {
        DecoderResult::InputEmpty if read == bytes.len() => Some(out),
        _ => None,
    }
}

/// Whether `bytes` are UTF-16 or UTF-32 text, which bytes of any other encoding break when mixed in.
pub fn is_wide_text(bytes: &[u8]) -> bool {
    const BOMS: [&[u8]; 3] = [&[0xFF, 0xFE], &[0xFE, 0xFF], &[0x00, 0x00, 0xFE, 0xFF]];
    let (pairs, _) = bytes.as_chunks::<2>();
    const LEAST_SHARE: usize = 20;
    let half_zero = pairs.iter().filter(|[a, b]| (*a == 0) != (*b == 0)).count();
    BOMS.iter().any(|bom| bytes.starts_with(bom))
        || (half_zero > 0 && half_zero * LEAST_SHARE >= pairs.len())
}

/// Strictly decodes `bytes` from `encoding` into UTF-8 without a leading BOM.
pub fn utf8_from(bytes: &[u8], encoding: &str) -> Option<Vec<u8>> {
    let codec = resolve_codec(encoding)?;
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let decoded = match codec {
        Codec::Utf8 => std::str::from_utf8(bytes).ok()?.to_owned(),
        Codec::Utf16Le => decode_utf16_strict(bytes, true)?,
        Codec::Utf16Be => decode_utf16_strict(bytes, false)?,
        Codec::Utf32Le => decode_utf32_strict(bytes, true)?,
        Codec::Utf32Be => decode_utf32_strict(bytes, false)?,
        Codec::Iso8859_1 => decode_iso_8859_1(bytes),
        Codec::Iso8859_16 => decode_iso_8859_16(bytes),
        Codec::EncodingRs(enc) => decode_encoding_rs_strict(enc, bytes)?,
    };
    let stripped = decoded.strip_prefix('\u{FEFF}').unwrap_or(&decoded);
    Some(stripped.as_bytes().to_vec())
}

fn push_unique_unencodable(unencodable: &mut Vec<char>, ch: char) {
    if !unencodable.contains(&ch) {
        unencodable.push(ch);
    }
}

fn encode_iso_8859_16_char(ch: char) -> Option<u8> {
    let code = ch as u32;
    if code < 0xA0 {
        return Some(code as u8);
    }
    ISO_8859_16_HIGH
        .iter()
        .position(|&c| c == ch)
        .map(|idx| 0xA0 + idx as u8)
}

/// Encodes valid UTF-8 `utf8` into `encoding`, recording each substituted character once in order.
pub fn encode_utf8(utf8: &[u8], encoding: &str) -> Option<Encoded> {
    let text = std::str::from_utf8(utf8).ok()?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let codec = resolve_codec(encoding)?;

    match codec {
        Codec::Utf8 => Some(Encoded {
            bytes: text.as_bytes().to_vec(),
            unencodable: Vec::new(),
        }),
        Codec::Utf16Le => {
            let mut bytes = Vec::with_capacity(2 + text.len() * 2);
            bytes.extend_from_slice(&[0xFF, 0xFE]);
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            Some(Encoded {
                bytes,
                unencodable: Vec::new(),
            })
        }
        Codec::Utf16Be => {
            let mut bytes = Vec::with_capacity(2 + text.len() * 2);
            bytes.extend_from_slice(&[0xFE, 0xFF]);
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            Some(Encoded {
                bytes,
                unencodable: Vec::new(),
            })
        }
        Codec::Utf32Le => {
            let mut bytes = Vec::with_capacity(4 + text.len() * 4);
            bytes.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x00]);
            for ch in text.chars() {
                bytes.extend_from_slice(&(ch as u32).to_le_bytes());
            }
            Some(Encoded {
                bytes,
                unencodable: Vec::new(),
            })
        }
        Codec::Utf32Be => {
            let mut bytes = Vec::with_capacity(4 + text.len() * 4);
            bytes.extend_from_slice(&[0x00, 0x00, 0xFE, 0xFF]);
            for ch in text.chars() {
                bytes.extend_from_slice(&(ch as u32).to_be_bytes());
            }
            Some(Encoded {
                bytes,
                unencodable: Vec::new(),
            })
        }
        Codec::Iso8859_1 => {
            let mut bytes = Vec::with_capacity(text.len());
            let mut unencodable = Vec::new();
            for ch in text.chars() {
                if (ch as u32) <= 0xFF {
                    bytes.push(ch as u8);
                } else {
                    push_unique_unencodable(&mut unencodable, ch);
                    bytes.push(SUBSTITUTE_BYTE);
                }
            }
            Some(Encoded { bytes, unencodable })
        }
        Codec::Iso8859_16 => {
            let mut bytes = Vec::with_capacity(text.len());
            let mut unencodable = Vec::new();
            for ch in text.chars() {
                if let Some(b) = encode_iso_8859_16_char(ch) {
                    bytes.push(b);
                } else {
                    push_unique_unencodable(&mut unencodable, ch);
                    bytes.push(SUBSTITUTE_BYTE);
                }
            }
            Some(Encoded { bytes, unencodable })
        }
        Codec::EncodingRs(enc) => {
            let mut encoder = enc.new_encoder();
            let mut bytes = Vec::with_capacity(text.len());
            let mut unencodable = Vec::new();
            let mut chunk = vec![0u8; (text.len() * 4).clamp(64, 65536)];
            let mut remaining = text;
            loop {
                let (result, read, written) =
                    encoder.encode_from_utf8_without_replacement(remaining, &mut chunk, true);
                bytes.extend_from_slice(&chunk[..written]);
                remaining = &remaining[read..];
                match result {
                    EncoderResult::InputEmpty => break,
                    EncoderResult::OutputFull => {}
                    EncoderResult::Unmappable(ch) => {
                        push_unique_unencodable(&mut unencodable, ch);
                        bytes.push(SUBSTITUTE_BYTE);
                    }
                }
            }
            Some(Encoded { bytes, unencodable })
        }
    }
}
