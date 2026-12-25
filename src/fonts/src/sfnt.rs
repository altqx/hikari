use std::collections::HashSet;

use hikari_seams::{TextExtents, TextMeasureStyle};
use skrifa::attribute::{Attributes, Style};
use skrifa::instance::Size;
use skrifa::raw::tables::cmap::PlatformId as CmapPlatformId;
use skrifa::raw::tables::name::{Name, NameRecord};
use skrifa::raw::{CollectionRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{FontRef, GlyphId, MetadataProvider, NamedInstance};

use crate::service::{FontAttachment, NameMatch, SystemFace};

pub(crate) const MAX_FACES: u32 = 256;
const MAX_NAMES: usize = 4096;
pub(crate) const MAX_RECORDS: usize = 16384;
pub(crate) const MAX_NAME_BYTES: usize = 1 << 20;

const PLATFORM_UNICODE: u16 = 0;
const PLATFORM_WINDOWS: u16 = 3;

/// Failure returned by fallible SFNT/TTC inspection helpers on untrusted font headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontParseError {
    TooManyFaces { count: u32, max_faces: u32 },
    AllocationFailed { requested_bytes: usize },
}

fn try_reserve_vec<T>(len: usize) -> Result<Vec<T>, FontParseError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| FontParseError::AllocationFailed {
            requested_bytes: len.saturating_mul(std::mem::size_of::<T>()),
        })?;
    Ok(out)
}

fn try_decode_sfnt_name(platform_id: u16, raw: &[u8]) -> Result<String, FontParseError> {
    let mut out = String::new();
    if matches!(platform_id, PLATFORM_WINDOWS | PLATFORM_UNICODE) {
        out.try_reserve_exact(raw.len() / 2)
            .map_err(|_| FontParseError::AllocationFailed {
                requested_bytes: raw.len() / 2,
            })?;
        let units = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair));
        for decoded in char::decode_utf16(units) {
            out.push(decoded.unwrap_or(char::REPLACEMENT_CHARACTER));
        }
    } else if let Ok(s) = std::str::from_utf8(raw) {
        out.try_reserve_exact(s.len())
            .map_err(|_| FontParseError::AllocationFailed {
                requested_bytes: s.len(),
            })?;
        out.push_str(s);
    } else {
        out.try_reserve_exact(raw.len())
            .map_err(|_| FontParseError::AllocationFailed {
                requested_bytes: raw.len(),
            })?;
        for &b in raw {
            out.push(b as char);
        }
    }
    Ok(out)
}

fn raw_name_bytes<'a>(table: &Name<'a>, record: &NameRecord) -> Option<&'a [u8]> {
    let start = record.string_offset().to_u32() as usize;
    let end = start.checked_add(record.length() as usize)?;
    table.string_data().as_bytes().get(start..end)
}

fn decode_sfnt_name(platform_id: u16, raw: &[u8]) -> String {
    try_decode_sfnt_name(platform_id, raw).unwrap_or_default()
}

fn face_count(bytes: &[u8]) -> u32 {
    CollectionRef::new(bytes).map(|c| c.len()).unwrap_or(1)
}

fn take_budget(bytes_left: &mut usize, len: usize) -> bool {
    if len > *bytes_left {
        *bytes_left = 0;
        return false;
    }
    *bytes_left -= len;
    true
}

/// The names of a face by their ids, in the table's order.
pub(crate) fn raw_names(bytes: &[u8], index: u32) -> Vec<(u16, String)> {
    let Ok(face) = FontRef::from_index(bytes, index) else {
        return Vec::new();
    };
    let Ok(table) = face.name() else {
        return Vec::new();
    };
    let named = table.name_record().iter().take(MAX_RECORDS);
    let named = named.filter_map(|record| {
        let text = decode_sfnt_name(record.platform_id(), raw_name_bytes(&table, record)?);
        (!text.is_empty()).then(|| (record.name_id().to_u16(), text))
    });
    named.collect()
}

/// Extracts bounded unique family, typographic family, full, and PostScript names from an SFNT/TTC binary.
pub fn font_names(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let count = face_count(bytes).min(MAX_FACES);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut records = 0usize;
    let mut bytes_left = MAX_NAME_BYTES;

    for index in 0..count {
        if out.len() >= MAX_NAMES || records >= MAX_RECORDS || bytes_left == 0 {
            break;
        }
        let Ok(face) = FontRef::from_index(bytes, index) else {
            continue;
        };
        let Ok(name_table) = face.name() else {
            continue;
        };
        let mut fallback_family: Option<String> = None;
        let mut fallback_ps: Option<String> = None;

        for record in name_table.name_record() {
            if out.len() >= MAX_NAMES || records >= MAX_RECORDS || bytes_left == 0 {
                break;
            }
            records += 1;
            let name_id = record.name_id();
            let interesting = matches!(
                name_id,
                StringId::FAMILY_NAME
                    | StringId::TYPOGRAPHIC_FAMILY_NAME
                    | StringId::FULL_NAME
                    | StringId::POSTSCRIPT_NAME
            );
            if !interesting {
                continue;
            }
            let Some(raw) = raw_name_bytes(&name_table, record) else {
                continue;
            };
            if !take_budget(&mut bytes_left, raw.len()) {
                break;
            }
            let text = decode_sfnt_name(record.platform_id(), raw);
            if text.is_empty() {
                continue;
            }
            if name_id == StringId::FAMILY_NAME && fallback_family.is_none() {
                fallback_family = Some(text.clone());
            }
            if name_id == StringId::POSTSCRIPT_NAME && fallback_ps.is_none() {
                fallback_ps = Some(text.clone());
            }
            if out.len() < MAX_NAMES && seen.insert(text.clone()) {
                out.push(text);
            }
        }
        if let Some(fam) = fallback_family
            && out.len() < MAX_NAMES
            && take_budget(&mut bytes_left, fam.len())
            && seen.insert(fam.clone())
        {
            out.push(fam);
        }
        if let Some(ps) = fallback_ps
            && out.len() < MAX_NAMES
            && take_budget(&mut bytes_left, ps.len())
            && seen.insert(ps.clone())
        {
            out.push(ps);
        }
    }

    out
}

/// Reads ordered SFNT names for a single face and classifies how `requested` matches them.
pub fn read_face_names(bytes: &[u8], index: u32, requested: &str) -> (Vec<String>, NameMatch) {
    let Ok(face) = FontRef::from_index(bytes, index) else {
        return (Vec::new(), NameMatch::None);
    };
    let Ok(name_table) = face.name() else {
        return (Vec::new(), NameMatch::None);
    };
    let mut by_id: [Vec<String>; 4] = Default::default();
    let mut bytes_left = MAX_NAME_BYTES;
    for record in name_table.name_record().iter().take(MAX_RECORDS) {
        let slot = match record.name_id() {
            StringId::FAMILY_NAME => 0,
            StringId::TYPOGRAPHIC_FAMILY_NAME => 1,
            StringId::FULL_NAME => 2,
            StringId::POSTSCRIPT_NAME => 3,
            _ => continue,
        };
        let Some(raw) = raw_name_bytes(&name_table, record) else {
            continue;
        };
        if !take_budget(&mut bytes_left, raw.len()) {
            break;
        }
        let text = decode_sfnt_name(record.platform_id(), raw);
        if !text.is_empty() && !by_id[slot].contains(&text) {
            by_id[slot].push(text);
        }
    }
    let matches = [
        NameMatch::Family,
        NameMatch::TypographicFamily,
        NameMatch::FullName,
        NameMatch::PostScriptName,
    ];
    let want = requested.to_ascii_lowercase();
    let mut family_names = Vec::new();
    let mut matched = NameMatch::None;
    for (slot, kind) in matches.into_iter().enumerate() {
        for text in &by_id[slot] {
            if !family_names.contains(text) {
                family_names.push(text.clone());
            }
            if matched == NameMatch::None && text.to_ascii_lowercase() == want {
                matched = kind;
            }
        }
    }
    (family_names, matched)
}

/// Fallibly lists every readable SFNT/TTC face from an external memory font attachment,
/// rejecting collections whose untrusted face count exceeds `MAX_FACES` or cannot be reserved.
pub fn try_external_faces(font: &FontAttachment) -> Result<Vec<SystemFace>, FontParseError> {
    if font.bytes.is_empty() {
        return Ok(Vec::new());
    }
    let count = face_count(&font.bytes);
    if count > MAX_FACES {
        return Err(FontParseError::TooManyFaces {
            count,
            max_faces: MAX_FACES,
        });
    }
    let mut out = try_reserve_vec::<SystemFace>(count as usize)?;
    let mut records = 0usize;
    let mut bytes_left = MAX_NAME_BYTES;
    for index in 0..count {
        let Ok(face) = FontRef::from_index(&font.bytes, index) else {
            continue;
        };
        let mut families = Vec::new();
        let mut win_families: Vec<(u16, String)> = Vec::new();
        let mut style = String::new();
        let mut postscript_name = String::new();

        if let Ok(name_table) = face.name() {
            for record in name_table.name_record() {
                if records >= MAX_RECORDS || bytes_left == 0 {
                    break;
                }
                records += 1;
                let Some(raw) = raw_name_bytes(&name_table, record) else {
                    continue;
                };
                if !take_budget(&mut bytes_left, raw.len()) {
                    break;
                }
                match record.name_id() {
                    StringId::FAMILY_NAME => {
                        let text = try_decode_sfnt_name(record.platform_id(), raw)?;
                        if !text.is_empty() {
                            if record.platform_id() == PLATFORM_WINDOWS {
                                win_families.push((record.language_id(), text.clone()));
                            }
                            if !families.contains(&text) {
                                families.push(text);
                            }
                        }
                    }
                    StringId::TYPOGRAPHIC_FAMILY_NAME => {
                        let text = try_decode_sfnt_name(record.platform_id(), raw)?;
                        if !text.is_empty() && !families.contains(&text) {
                            families.push(text);
                        }
                    }
                    StringId::SUBFAMILY_NAME if style.is_empty() => {
                        let text = try_decode_sfnt_name(record.platform_id(), raw)?;
                        if !text.is_empty() {
                            style = text;
                        }
                    }
                    StringId::POSTSCRIPT_NAME if postscript_name.is_empty() => {
                        let text = try_decode_sfnt_name(record.platform_id(), raw)?;
                        if !text.is_empty() {
                            postscript_name = text;
                        }
                    }
                    _ => {}
                }
            }
        }

        let listed_family = if cfg!(windows) {
            win_families
                .iter()
                .find(|(lang, _)| *lang == 0x0409)
                .or_else(|| win_families.first())
                .map(|(_, text)| text.clone())
                .or_else(|| families.first().cloned())
                .unwrap_or_default()
        } else {
            families.first().cloned().unwrap_or_default()
        };

        let attrs = Attributes::new(&face);
        out.push(SystemFace {
            families,
            listed_family,
            style,
            postscript_name,
            path: font.name.clone(),
            external_file: font.name.clone(),
            index: index as i32,
            weight: attrs.weight.value().round() as i32,
            width: attrs.stretch.percentage().round() as i32,
            italic: matches!(attrs.style, Style::Italic | Style::Oblique(_)),
        });
    }
    Ok(out)
}

/// Lists every readable SFNT/TTC face from an external memory font attachment (bounded by `MAX_FACES`).
pub fn external_faces(font: &FontAttachment) -> Vec<SystemFace> {
    if font.bytes.is_empty() {
        return Vec::new();
    }
    match try_external_faces(font) {
        Ok(faces) => faces,
        Err(FontParseError::TooManyFaces { .. }) => Vec::new(),
        Err(FontParseError::AllocationFailed { .. }) => Vec::new(),
    }
}

/// The face at `index`, whose low 16 bits count the faces of a collection. The high ones are
/// Fontconfig's number for a named style of a variable font, see [`instance_of`].
pub(crate) fn face_at(bytes: &[u8], index: u32) -> Option<FontRef<'_>> {
    FontRef::from_index(bytes, index & 0xFFFF).ok()
}

pub(crate) fn instance_of<'a>(face: &FontRef<'a>, index: u32) -> Option<NamedInstance<'a>> {
    let instance = (index >> 16).checked_sub(1)?;
    face.named_instances().get(instance as usize)
}

/// Returns `true` if the face has a non-`.notdef` glyph for `ch` (including Windows symbol cmap `0xF000 + ch`).
pub fn has_glyph(bytes: &[u8], index: u32, ch: char) -> bool {
    if ch == '\0' {
        return false;
    }
    let Some(face) = face_at(bytes, index) else {
        return false;
    };
    if face.charmap().map(ch).is_some_and(|gid| gid.to_u32() != 0) {
        return true;
    }
    if (ch as u32) <= 0xFF
        && let Ok(cmap) = face.cmap()
    {
        let offset_data = cmap.offset_data();
        for record in cmap.encoding_records() {
            if record.platform_id() == CmapPlatformId::Windows
                && record.encoding_id() == 0
                && let Ok(sub) = record.subtable(offset_data)
            {
                if sub
                    .map_codepoint(0xF000 + ch as u32)
                    .is_some_and(|gid| gid.to_u32() != 0)
                {
                    return true;
                }
                if sub
                    .map_codepoint(ch as u32)
                    .is_some_and(|gid| gid.to_u32() != 0)
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Returns `true` when every character in `characters` is covered by the face (never `'\0'`).
pub fn face_covers_all(bytes: &[u8], index: u32, characters: &[char]) -> bool {
    let Some(face) = face_at(bytes, index) else {
        return false;
    };
    let charmap = face.charmap();
    for &ch in characters {
        if ch == '\0' {
            return false;
        }
        if charmap.map(ch).is_none_or(|gid| gid.to_u32() == 0) {
            return false;
        }
    }
    true
}

/// Detects a Windows symbol cmap subtable (platform 3, encoding 0) in the `cmap` table.
pub fn has_symbol_cmap(bytes: &[u8], index: u32) -> bool {
    let Some(face) = face_at(bytes, index) else {
        return false;
    };
    face.cmap().is_ok_and(|cmap| {
        cmap.encoding_records()
            .iter()
            .any(|rec| rec.platform_id() == CmapPlatformId::Windows && rec.encoding_id() == 0)
    })
}

/// Measures unscaled-then-scaled text extents directly from an SFNT face for [`hikari_seams::TextMeasurePort`].
pub fn measure_face_extents(
    bytes: &[u8],
    index: u32,
    style: &TextMeasureStyle,
    text: &str,
) -> Option<TextExtents> {
    let face = face_at(bytes, index)?;
    let head = face.head().ok()?;
    let hhea = face.hhea().ok()?;
    let location = instance_of(&face, index)
        .map(|instance| instance.location())
        .unwrap_or_default();
    let metrics = face.glyph_metrics(Size::unscaled(), &location);
    let upem = head.units_per_em() as f64;
    if upem <= 0.0 {
        return None;
    }
    let (raw_asc, raw_desc) = face
        .os2()
        .ok()
        .map(|os2| (os2.us_win_ascent() as f64, os2.us_win_descent() as f64))
        .filter(|(a, d)| a + d > 0.0)
        .unwrap_or_else(|| {
            (
                hhea.ascender().to_i16() as f64,
                (-hhea.descender().to_i16()) as f64,
            )
        });
    let cell_units = if raw_asc + raw_desc > 0.0 {
        raw_asc + raw_desc
    } else {
        upem
    };
    let px_per_unit = style.font_size / cell_units;
    let ascender = raw_asc * px_per_unit;
    let descender = raw_desc * px_per_unit;
    let ext_lead = (hhea.line_gap().to_i16().max(0) as f64) * px_per_unit;
    let base_height = (ascender + descender).max(style.font_size);

    let charmap = face.charmap();
    let mut base_width = 0.0f64;
    for ch in text.chars() {
        let gid = charmap.map(ch).unwrap_or(GlyphId::NOTDEF);
        let adv = f64::from(metrics.advance_width(gid).unwrap_or(0.0)) * px_per_unit;
        base_width += adv + style.spacing;
    }

    let sx = (style.scale_x / 100.0) as f32;
    let sy = (style.scale_y / 100.0) as f32;
    Some(TextExtents {
        width: (sx * (base_width as f32)) as f64,
        height: (sy * (base_height as f32)) as f64,
        descent: (sy * (descender as f32)) as f64,
        ext_lead: (sy * (ext_lead as f32)) as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn malicious_ttc_header_face_count_and_impossible_alloc_return_typed_errors() {
        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        ttc.extend_from_slice(&[0u8; 4 * 0x1_0000]);
        let attachment = FontAttachment {
            name: "crafted.ttc".to_owned(),
            bytes: Arc::from(ttc),
        };
        assert_eq!(
            try_external_faces(&attachment),
            Err(FontParseError::TooManyFaces {
                count: 65_536,
                max_faces: MAX_FACES,
            })
        );
        assert!(external_faces(&attachment).is_empty());

        assert_eq!(
            try_reserve_vec::<SystemFace>(usize::MAX / std::mem::size_of::<SystemFace>()),
            Err(FontParseError::AllocationFailed {
                requested_bytes: (usize::MAX / std::mem::size_of::<SystemFace>())
                    .saturating_mul(std::mem::size_of::<SystemFace>()),
            })
        );
    }
}
