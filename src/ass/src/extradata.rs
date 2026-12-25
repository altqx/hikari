use crate::text::{find_byte, trim, trim_left};
use hikari_subtitle::{DocumentParts, Extradata, ExtradataEntry, Line, LineFields, LineId};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const KARA_SOURCE_KEY: &[u8] = b"_hikari_kara_source";
pub const KARA_FROM_KEY: &[u8] = b"_hikari_kara_from";
/// Maximum decoded byte length accepted for a single `[Aegisub Extradata]` entry (16 MiB).
pub const MAX_EXTRADATA_VALUE_BYTES: usize = 16 * 1024 * 1024;

/// Failure returned by [`try_parse_extradata_line`] on malformed or oversized entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtradataDecodeError {
    Malformed,
    TooLarge {
        decoded_bytes: usize,
        max_bytes: usize,
    },
    AllocationFailed {
        requested_bytes: usize,
    },
}

fn try_reserve_bytes(len: usize) -> Result<Vec<u8>, ExtradataDecodeError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| ExtradataDecodeError::AllocationFailed {
            requested_bytes: len,
        })?;
    Ok(out)
}

fn escaped(c: u8) -> bool {
    c <= 0x1f || matches!(c, b'#' | b',' | b':' | b'|')
}

fn inline_encode(input: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(input.len());
    for &c in input {
        if escaped(c) {
            out.extend_from_slice(&[b'#', HEX[usize::from(c >> 4)], HEX[usize::from(c & 0xf)]]);
        } else {
            out.push(c);
        }
    }
    out
}

fn uu_encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (pos, chunk) in input.chunks(3).enumerate().map(|(i, chunk)| (i * 3, chunk)) {
        let mut src = [0u8; 3];
        src[..chunk.len()].copy_from_slice(chunk);
        let dst = [
            src[0] >> 2,
            ((src[0] & 0x3) << 4) | (src[1] >> 4),
            ((src[1] & 0xf) << 2) | (src[2] >> 6),
            src[2] & 0x3f,
        ];
        let chars = (input.len() - pos + 1).min(4);
        out.extend(dst[..chars].iter().map(|d| d + 33));
    }
    out
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

// As Aegisub's strtol over the two characters: an invalid digit ends the number.
fn try_inline_decode(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, ExtradataDecodeError> {
    if input.len() > max_bytes.saturating_mul(3) {
        return Err(ExtradataDecodeError::TooLarge {
            decoded_bytes: input.len().div_ceil(3),
            max_bytes,
        });
    }
    let mut out = try_reserve_bytes(input.len().min(max_bytes))?;
    let mut i = 0;
    while i < input.len() {
        if out.len() >= max_bytes {
            return Err(ExtradataDecodeError::TooLarge {
                decoded_bytes: out.len() + 1,
                max_bytes,
            });
        }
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
    Ok(out)
}

fn try_uu_decode(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, ExtradataDecodeError> {
    let valid_chars = input
        .iter()
        .filter(|&&c| c != 0 && c != b'\n' && c != b'\r')
        .count();
    let decoded_len = (valid_chars / 4) * 3
        + match valid_chars % 4 {
            2 => 1,
            3 => 2,
            _ => 0,
        };
    if decoded_len > max_bytes {
        return Err(ExtradataDecodeError::TooLarge {
            decoded_bytes: decoded_len,
            max_bytes,
        });
    }
    let mut out = try_reserve_bytes(decoded_len)?;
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
    Ok(out)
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

/// Fallibly parses one `Data: id,key,kind value` line of `[Aegisub Extradata]` with bounded allocation.
pub fn try_parse_extradata_line(
    line: &[u8],
    max_value_bytes: usize,
) -> Result<ExtradataEntry, ExtradataDecodeError> {
    let rest = trim(line)
        .strip_prefix(b"Data:")
        .ok_or(ExtradataDecodeError::Malformed)?;
    let rest = trim_left(rest);
    let id_end = find_byte(rest, b',').ok_or(ExtradataDecodeError::Malformed)?;
    let id = number(&rest[..id_end]).ok_or(ExtradataDecodeError::Malformed)?;
    let rest = &rest[id_end + 1..];
    let key_end = find_byte(rest, b',').ok_or(ExtradataDecodeError::Malformed)?;
    if key_end == 0 || key_end + 1 >= rest.len() {
        return Err(ExtradataDecodeError::Malformed);
    }
    let key = try_inline_decode(&rest[..key_end], max_value_bytes)?;
    let value = &rest[key_end + 2..];
    let value = match rest[key_end + 1] {
        b'e' => try_inline_decode(value, max_value_bytes)?,
        b'u' => try_uu_decode(value, max_value_bytes)?,
        _ => Vec::new(),
    };
    Ok(ExtradataEntry {
        id,
        data: Extradata { key, value },
    })
}

/// One `Data: id,key,kind value` line of `[Aegisub Extradata]`.
pub fn parse_extradata_line(line: &[u8]) -> Option<ExtradataEntry> {
    try_parse_extradata_line(line, MAX_EXTRADATA_VALUE_BYTES).ok()
}

/// One `Data:` line. Aegisub's choice: uuencoded when escaping would grow the value more than uuencoding.
pub fn extradata_line(entry: &ExtradataEntry) -> Vec<u8> {
    let mut out = format!("Data: {},", entry.id).into_bytes();
    out.extend_from_slice(&inline_encode(&entry.data.key));
    out.push(b',');
    let escaped_value = inline_encode(&entry.data.value);
    if 4 * entry.data.value.len() < 3 * escaped_value.len() {
        out.push(b'u');
        out.extend_from_slice(&uu_encode(&entry.data.value));
    } else {
        out.push(b'e');
        out.extend_from_slice(&escaped_value);
    }
    out
}

/// `{=1=2}`, or nothing for no ids.
pub fn extradata_prefix_text(ids: &[u32]) -> Vec<u8> {
    if ids.is_empty() {
        return Vec::new();
    }
    let mut out = b"{".to_vec();
    for id in ids {
        out.extend_from_slice(format!("={id}").as_bytes());
    }
    out.push(b'}');
    out
}

/// The ids each Line is saved with, and the entries that have to be added for values the table lacks.
#[derive(Debug, Clone, Default)]
pub struct ExtradataPlan {
    pub ids: BTreeMap<LineId, Vec<u32>>,
    pub added: Vec<ExtradataEntry>,
}

fn same_extra<'a>(
    resolved: &[Extradata],
    extra: impl Iterator<Item = (&'a [u8], &'a [u8])>,
) -> bool {
    let mut resolved = resolved.iter();
    for (key, value) in extra {
        match resolved.next() {
            Some(e) if e.key == key && e.value == value => {}
            _ => return false,
        }
    }
    resolved.next().is_none()
}

pub fn plan_extradata<L: LineFields + Clone>(document: &DocumentParts<L>) -> ExtradataPlan {
    let table = &document.extradata;
    let mut next = table
        .iter()
        .map(|entry| entry.id.wrapping_add(1))
        .max()
        .unwrap_or(0);
    let carrying: Vec<&L> = document.lines().filter(|line| !line.is_plain()).collect();
    for line in &carrying {
        for id in line.view().extradata_ids {
            next = next.max(id.wrapping_add(1));
        }
    }
    let by_id = extradata_by_id(table);
    let mut by_value: HashMap<(&[u8], &[u8]), u32> = HashMap::new();
    for entry in table {
        let value = (&entry.data.key[..], &entry.data.value[..]);
        by_value.entry(value).or_insert(entry.id);
    }
    let mut plan = ExtradataPlan::default();
    for line in carrying {
        let v = line.view();
        if line.extra().next().is_none() && v.extradata_ids.is_empty() {
            continue;
        }
        if same_extra(&resolve_extradata(&by_id, v.extradata_ids), line.extra()) {
            plan.ids.insert(v.id, v.extradata_ids.to_vec());
            continue;
        }
        let mut ids = BTreeSet::new();
        for (key, value) in line.extra() {
            let id = *by_value.entry((key, value)).or_insert_with(|| {
                let id = next;
                plan.added.push(ExtradataEntry {
                    id,
                    data: Extradata {
                        key: key.to_vec(),
                        value: value.to_vec(),
                    },
                });
                next = next.wrapping_add(1);
                id
            });
            ids.insert(id);
        }
        plan.ids.insert(v.id, ids.into_iter().collect());
    }
    plan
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

/// The entries by id; the first one counts when an id is there twice.
pub fn extradata_by_id(table: &[ExtradataEntry]) -> HashMap<u32, &Extradata> {
    let mut by_id = HashMap::with_capacity(table.len());
    for entry in table {
        by_id.entry(entry.id).or_insert(&entry.data);
    }
    by_id
}

/// The values `ids` name, in their order; unknown ids are skipped.
pub fn resolve_extradata(by_id: &HashMap<u32, &Extradata>, ids: &[u32]) -> Vec<Extradata> {
    let named = ids.iter().filter_map(|id| by_id.get(id));
    named.map(|data| (*data).clone()).collect()
}

/// The last value for `key`.
pub fn extradata_value<'a>(extra: &'a [Extradata], key: &[u8]) -> Option<&'a [u8]> {
    extra
        .iter()
        .rev()
        .find(|e| e.key == key)
        .map(|e| e.value.as_slice())
}

pub fn without_extradata(extra: &[Extradata], key: &[u8]) -> Vec<Extradata> {
    extra.iter().filter(|e| e.key != key).cloned().collect()
}

pub fn with_extradata(extra: &[Extradata], key: &[u8], value: &[u8]) -> Vec<Extradata> {
    let mut out = without_extradata(extra, key);
    out.push(Extradata {
        key: key.to_vec(),
        value: value.to_vec(),
    });
    out
}

fn kara_token<'a>(line: &'a Line, key: &[u8]) -> Option<&'a [u8]> {
    const BASE32: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";
    let value = extradata_value(line.extra(), key)?;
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
        let source = kara_token(line, KARA_FROM_KEY)
            .and_then(|token| sources.get(token))
            .copied();
        if let Some(source) = source.filter(|source| *source != line.id) {
            line.set_generated_from(source);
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
        assert_eq!(try_inline_decode(b"#G1x", 64).unwrap(), b"\0x");
        assert_eq!(try_inline_decode(b"#4Gx", 64).unwrap(), b"\x04x");
        assert_eq!(try_inline_decode(b"a#4", 64).unwrap(), b"a#4");
    }

    #[test]
    fn oversized_and_unallocatable_extradata_entries_return_typed_errors() {
        assert_eq!(
            try_parse_extradata_line(b"Data: 1,k,e1234567890", 4),
            Err(ExtradataDecodeError::TooLarge {
                decoded_bytes: 5,
                max_bytes: 4,
            })
        );
        assert_eq!(
            try_parse_extradata_line(b"Data: 1,k,e1234567890123", 4),
            Err(ExtradataDecodeError::TooLarge {
                decoded_bytes: 5,
                max_bytes: 4,
            })
        );
        let uu_line = b"Data: 1,k,u!!!!!!!!";
        assert_eq!(
            try_parse_extradata_line(uu_line, 5),
            Err(ExtradataDecodeError::TooLarge {
                decoded_bytes: 6,
                max_bytes: 5,
            })
        );
        assert_eq!(
            try_reserve_bytes(usize::MAX / 2),
            Err(ExtradataDecodeError::AllocationFailed {
                requested_bytes: usize::MAX / 2,
            })
        );
    }

    #[test]
    fn prefixes_name_their_ids() {
        assert_eq!(extradata_prefix(b"{=1=22}text"), Some((vec![1, 22], 7)));
        assert_eq!(extradata_prefix(b"{=1=}text"), None);
        assert_eq!(extradata_prefix(b"{=1"), None);
        assert_eq!(extradata_prefix(b"{\\i1}"), None);
    }
}
