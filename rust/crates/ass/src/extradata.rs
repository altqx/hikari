use crate::text::{find_byte, trim, trim_left};
use hikari_subtitle::{Extradata, ExtradataEntry, Line, LineId};
use std::collections::BTreeMap;

pub const KARA_SOURCE_KEY: &[u8] = b"_hikari_kara_source";
pub const KARA_FROM_KEY: &[u8] = b"_hikari_kara_from";

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

// As Aegisub's strtol over the two characters: an invalid digit ends the number.
fn inline_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] != b'#' || i + 2 >= input.len() {
            out.push(input[i]);
            i += 1;
            continue;
        }
        out.push(match (hex_digit(input[i + 1]), hex_digit(input[i + 2])) {
            (None, _) => 0,
            (Some(high), None) => high,
            (Some(high), Some(low)) => high * 16 + low,
        });
        i += 3;
    }
    out
}

fn uu_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 1 < input.len() {
        let mut count = 0;
        let mut src = [0u8; 4];
        while count < 4 && pos < input.len() {
            let c = input[pos];
            pos += 1;
            if c != 0 && c != b'\n' && c != b'\r' {
                src[count] = c.wrapping_sub(33);
                count += 1;
            }
        }
        if count > 1 {
            out.push((src[0] << 2) | (src[1] >> 4));
        }
        if count > 2 {
            out.push(((src[1] & 0xf) << 4) | (src[2] >> 2));
        }
        if count > 3 {
            out.push(((src[2] & 0x3) << 6) | src[3]);
        }
    }
    out
}

fn number(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() {
        return None;
    }
    let mut value: u64 = 0;
    for &c in digits {
        if !c.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u64::from(c - b'0');
        if value > u64::from(u32::MAX) {
            return None;
        }
    }
    u32::try_from(value).ok()
}

/// One `Data: id,key,kind value` line of `[Aegisub Extradata]`.
pub fn parse_extradata_line(line: &[u8]) -> Option<ExtradataEntry> {
    let rest = trim(line).strip_prefix(b"Data:")?;
    let rest = trim_left(rest);
    let id_end = find_byte(rest, b',')?;
    let id = number(&rest[..id_end]);
    let rest = &rest[id_end + 1..];
    let key_end = find_byte(rest, b',');
    let (Some(id), Some(key_end)) = (id, key_end) else {
        return None;
    };
    if key_end == 0 || key_end + 1 >= rest.len() {
        return None;
    }
    let value = &rest[key_end + 2..];
    let value = match rest[key_end + 1] {
        b'e' => inline_decode(value),
        b'u' => uu_decode(value),
        _ => Vec::new(),
    };
    Some(ExtradataEntry { id, data: Extradata { key: inline_decode(&rest[..key_end]), value } })
}

/// The `{=1=2}` ids before a Line's text, and the prefix's length in bytes.
pub fn extradata_prefix(text: &[u8]) -> Option<(Vec<u32>, usize)> {
    if !text.starts_with(b"{=") {
        return None;
    }
    let mut ids = Vec::new();
    let mut pos = 1;
    while pos < text.len() && text[pos] == b'=' {
        let mut end = pos + 1;
        while end < text.len() && text[end].is_ascii_digit() {
            end += 1;
        }
        ids.push(number(&text[pos + 1..end])?);
        pos = end;
    }
    if pos >= text.len() || text[pos] != b'}' {
        return None;
    }
    Some((ids, pos + 1))
}

/// The values `ids` name, in their order; unknown ids are skipped.
pub fn resolve_extradata(table: &[ExtradataEntry], ids: &[u32]) -> Vec<Extradata> {
    ids.iter().filter_map(|id| table.iter().find(|entry| entry.id == *id).map(|entry| entry.data.clone())).collect()
}

/// The last value for `key`.
pub fn extradata_value<'a>(extra: &'a [Extradata], key: &[u8]) -> Option<&'a [u8]> {
    extra.iter().rev().find(|e| e.key == key).map(|e| e.value.as_slice())
}

fn kara_token<'a>(line: &'a Line, key: &[u8]) -> Option<&'a [u8]> {
    const BASE32: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";
    let value = extradata_value(&line.extra, key)?;
    let token = value.strip_prefix(b"1;")?;
    (value.len() == 10 && token.iter().all(|c| BASE32.contains(c))).then_some(token)
}

/// Each Line holding a kara-from token is generated from the first Line holding it as its kara source.
pub fn link_generated_lines<'a>(lines: impl Iterator<Item = &'a mut Line>) {
    let mut lines: Vec<&mut Line> = lines.collect();
    let mut sources: BTreeMap<Vec<u8>, LineId> = BTreeMap::new();
    for line in &lines {
        if let Some(token) = kara_token(line, KARA_SOURCE_KEY) {
            sources.entry(token.to_vec()).or_insert(line.id);
        }
    }
    for line in &mut lines {
        let source = kara_token(line, KARA_FROM_KEY).and_then(|token| sources.get(token)).copied();
        if let Some(source) = source.filter(|source| *source != line.id) {
            line.generated_from = source;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_lines_decode_their_key_and_value() {
        let entry = parse_extradata_line(b"Data: 7,_aegi#2Cfold,e0;0#3A1").unwrap();
        assert_eq!(entry.id, 7);
        assert_eq!(entry.data.key, b"_aegi,fold");
        assert_eq!(entry.data.value, b"0;0:1");
        assert!(parse_extradata_line(b"Data: x,key,evalue").is_none());
        assert!(parse_extradata_line(b"Data: 1,,evalue").is_none());
        assert!(parse_extradata_line(b"Data: 1,key,").is_none());
    }

    #[test]
    fn an_invalid_hex_digit_ends_the_escape() {
        assert_eq!(inline_decode(b"#G1x"), b"\0x");
        assert_eq!(inline_decode(b"#4Gx"), b"\x04x");
        assert_eq!(inline_decode(b"a#4"), b"a#4");
    }

    #[test]
    fn prefixes_name_their_ids() {
        assert_eq!(extradata_prefix(b"{=1=22}text"), Some((vec![1, 22], 7)));
        assert_eq!(extradata_prefix(b"{=1=}text"), None);
        assert_eq!(extradata_prefix(b"{=1"), None);
        assert_eq!(extradata_prefix(b"{\\i1}"), None);
    }
}
