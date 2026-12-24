use std::collections::HashSet;
use std::fmt::Write as _;

use hikari_seams::{GlyphStyle, TextExtents, TextMeasureStyle, TextOutline};
use skrifa::attribute::{Attributes, Style};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::tables::cmap::PlatformId as CmapPlatformId;
use skrifa::raw::tables::name::{Name, NameRecord};
use skrifa::raw::{CollectionRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::service::{FontAttachment, NameMatch, SystemFace};

pub(crate) const MAX_FACES: u32 = 256;
const MAX_NAMES: usize = 4096;
const MAX_RECORDS: usize = 16384;
const MAX_NAME_BYTES: usize = 1 << 20;

const PLATFORM_UNICODE: u16 = 0;
const PLATFORM_WINDOWS: u16 = 3;

fn raw_name_bytes<'a>(table: &Name<'a>, record: &NameRecord) -> Option<&'a [u8]> {
    let start = record.string_offset().to_u32() as usize;
    let end = start.checked_add(record.length() as usize)?;
    table.string_data().as_bytes().get(start..end)
}

fn decode_sfnt_name(platform_id: u16, raw: &[u8]) -> String {
    if matches!(platform_id, PLATFORM_WINDOWS | PLATFORM_UNICODE) {
        let units = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair));
        char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    } else {
        match std::str::from_utf8(raw) {
            Ok(s) => s.to_owned(),
            Err(_) => raw.iter().map(|&b| b as char).collect(),
        }
    }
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
    for record in name_table.name_record() {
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

/// Lists every readable SFNT/TTC face from an external memory font attachment.
pub fn external_faces(font: &FontAttachment) -> Vec<SystemFace> {
    if font.bytes.is_empty() {
        return Vec::new();
    }
    let count = face_count(&font.bytes);
    let mut out = Vec::new();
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
                let Some(raw) = raw_name_bytes(&name_table, record) else {
                    continue;
                };
                match record.name_id() {
                    StringId::FAMILY_NAME => {
                        let text = decode_sfnt_name(record.platform_id(), raw);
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
                        let text = decode_sfnt_name(record.platform_id(), raw);
                        if !text.is_empty() && !families.contains(&text) {
                            families.push(text);
                        }
                    }
                    StringId::SUBFAMILY_NAME if style.is_empty() => {
                        let text = decode_sfnt_name(record.platform_id(), raw);
                        if !text.is_empty() {
                            style = text;
                        }
                    }
                    StringId::POSTSCRIPT_NAME if postscript_name.is_empty() => {
                        let text = decode_sfnt_name(record.platform_id(), raw);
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
    out
}

/// Returns `true` if the face has a non-`.notdef` glyph for `ch` (including Windows symbol cmap `0xF000 + ch`).
pub fn has_glyph(bytes: &[u8], index: u32, ch: char) -> bool {
    if ch == '\0' {
        return false;
    }
    let Ok(face) = FontRef::from_index(bytes, index) else {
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
    let Ok(face) = FontRef::from_index(bytes, index) else {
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
    let Ok(face) = FontRef::from_index(bytes, index) else {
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
    let face = FontRef::from_index(bytes, index).ok()?;
    let head = face.head().ok()?;
    let hhea = face.hhea().ok()?;
    let hmtx = face.hmtx().ok()?;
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
    let mut chars_count = 0usize;
    for ch in text.chars() {
        let gid = charmap.map(ch).unwrap_or(GlyphId::NOTDEF);
        let adv = hmtx.advance(gid).unwrap_or(0) as f64 * px_per_unit;
        base_width += adv;
        chars_count += 1;
    }
    if chars_count > 1 && style.spacing != 0.0 {
        base_width += style.spacing * (chars_count - 1) as f64;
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

fn push_ass_coord(out: &mut String, value: f64) {
    let rounded = (value * 100.0).round() / 100.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    if (clean - clean.round()).abs() < 1e-6 {
        let _ = write!(out, "{}", clean.round() as i64);
    } else {
        let formatted = format!("{clean:.2}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        out.push_str(trimmed);
    }
}

struct AssOutlineBuilder<'a> {
    out: &'a mut String,
    pen_x: f64,
    baseline_y: f64,
    scale_x: f64,
    scale_y: f64,
    cur_x: f64,
    cur_y: f64,
    start_x: f64,
    start_y: f64,
    last_cmd: Option<char>,
}

impl AssOutlineBuilder<'_> {
    fn map_point(&self, x: f32, y: f32) -> (f64, f64) {
        (
            self.pen_x + (x as f64) * self.scale_x,
            self.baseline_y - (y as f64) * self.scale_y,
        )
    }

    fn push_cmd(&mut self, cmd: char) {
        if !self.out.is_empty() {
            self.out.push(' ');
        }
        if self.last_cmd != Some(cmd) || cmd == 'm' {
            self.out.push(cmd);
            self.out.push(' ');
            self.last_cmd = Some(cmd);
        }
    }

    fn push_xy(&mut self, x: f64, y: f64) {
        push_ass_coord(self.out, x);
        self.out.push(' ');
        push_ass_coord(self.out, y);
    }
}

impl OutlinePen for AssOutlineBuilder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.map_point(x, y);
        self.push_cmd('m');
        self.push_xy(px, py);
        self.cur_x = px;
        self.cur_y = py;
        self.start_x = px;
        self.start_y = py;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.map_point(x, y);
        self.push_cmd('l');
        self.push_xy(px, py);
        self.cur_x = px;
        self.cur_y = py;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (qx, qy) = self.map_point(x1, y1);
        let (ex, ey) = self.map_point(x, y);
        let c1x = self.cur_x + (2.0 / 3.0) * (qx - self.cur_x);
        let c1y = self.cur_y + (2.0 / 3.0) * (qy - self.cur_y);
        let c2x = ex + (2.0 / 3.0) * (qx - ex);
        let c2y = ey + (2.0 / 3.0) * (qy - ey);
        self.push_cmd('b');
        self.push_xy(c1x, c1y);
        self.out.push(' ');
        self.push_xy(c2x, c2y);
        self.out.push(' ');
        self.push_xy(ex, ey);
        self.cur_x = ex;
        self.cur_y = ey;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1x, c1y) = self.map_point(x1, y1);
        let (c2x, c2y) = self.map_point(x2, y2);
        let (ex, ey) = self.map_point(x, y);
        self.push_cmd('b');
        self.push_xy(c1x, c1y);
        self.out.push(' ');
        self.push_xy(c2x, c2y);
        self.out.push(' ');
        self.push_xy(ex, ey);
        self.cur_x = ex;
        self.cur_y = ey;
    }

    fn close(&mut self) {
        self.cur_x = self.start_x;
        self.cur_y = self.start_y;
    }
}

/// Outlines `utf8` into an ASS drawing string directly from an SFNT face for [`hikari_seams::GlyphOutlinePort`].
pub fn outline_face_text(
    bytes: &[u8],
    index: u32,
    style: &GlyphStyle,
    utf8: &str,
) -> Option<TextOutline> {
    let face = FontRef::from_index(bytes, index).ok()?;
    let head = face.head().ok()?;
    let hhea = face.hhea().ok()?;
    let hmtx = face.hmtx().ok()?;
    let upem = head.units_per_em() as f64;
    if upem <= 0.0 || style.size <= 0.0 {
        return None;
    }
    let sx = style.scale_x / 100.0;
    let sy = style.scale_y / 100.0;
    let px_per_unit = style.size / upem;
    let scale_x = px_per_unit * sx;
    let scale_y = px_per_unit * sy;
    let ascent = hhea.ascender().to_i16() as f64 * scale_y;
    let descent = (-hhea.descender().to_i16()) as f64 * scale_y;
    let height = (ascent + descent).max(style.size * sy);

    let charmap = face.charmap();
    let outlines = face.outline_glyphs();

    let mut drawing = String::new();
    let mut pen_x = 0.0_f64;
    for (chars_count, ch) in utf8.chars().enumerate() {
        if chars_count > 0 && style.spacing != 0.0 {
            pen_x += style.spacing * sx;
        }
        let gid = charmap.map(ch).unwrap_or(GlyphId::NOTDEF);
        if let Some(glyph) = outlines.get(gid) {
            let mut builder = AssOutlineBuilder {
                out: &mut drawing,
                pen_x,
                baseline_y: ascent,
                scale_x,
                scale_y,
                cur_x: 0.0,
                cur_y: 0.0,
                start_x: 0.0,
                start_y: 0.0,
                last_cmd: None,
            };
            let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
            let _ = glyph.draw(settings, &mut builder);
        }
        pen_x += hmtx.advance(gid).unwrap_or(0) as f64 * scale_x;
    }

    Some(TextOutline {
        drawing,
        width: pen_x,
        height,
        ascent,
        descent,
    })
}
