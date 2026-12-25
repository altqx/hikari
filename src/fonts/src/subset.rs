use std::collections::{BTreeMap, BTreeSet};

use skrifa::raw::types::Tag;
use skrifa::raw::{CollectionRef, TableProvider};
use skrifa::{FontRef, MetadataProvider};

use crate::session::sha256_hex;
use crate::sfnt::{MAX_FACES, MAX_NAME_BYTES, MAX_RECORDS, has_symbol_cmap, raw_names};

const FAMILY: u16 = 1;
const UNIQUE_ID: u16 = 3;
const FULL_NAME: u16 = 4;
const POSTSCRIPT_NAME: u16 = 6;
const RENAMED: [u16; 9] = [
    FAMILY,
    UNIQUE_ID,
    FULL_NAME,
    POSTSCRIPT_NAME,
    16,
    18,
    20,
    21,
    25,
];
/// Windows cuts longer font names off.
const LONGEST_NAME: usize = 31;
const PREFIX_DIGITS: usize = 8;
const NO_SUBSETTING: u16 = 0x0100;

/// The names a subset face gets, so that no player takes it for the whole font.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubsetNames {
    pub family: String,
    pub full: String,
    pub postscript: String,
}

/// The names of one face, and what they become when it is subset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FaceRenames {
    pub names: SubsetNames,
    /// By the old names in lower case.
    pub renames: BTreeMap<String, String>,
}

pub fn face_count(font: &[u8]) -> u32 {
    CollectionRef::new(font).map_or(1, |fonts| fonts.len().min(MAX_FACES))
}

/// Whether the licence lets a face be subset, and the subset would keep all that shapes its text.
pub fn may_be_subset(font: &[u8], index: u32) -> bool {
    let Ok(face) = FontRef::from_index(font, index) else {
        return false;
    };
    let has = |tag: &[u8; 4]| face.table_data(Tag::new(tag)).is_some();
    let allowed = face.os2().map_or(0, |os2| os2.fs_type()) & NO_SUBSETTING == 0;
    let shaped_by_dropped_tables =
        has(b"kern") && !has(b"GPOS") || has(b"morx") && !has(b"GSUB") || has(b"Silf");
    allowed && !shaped_by_dropped_tables && !has_symbol_cmap(font, index)
}

/// `None` when the face has no family name. Faces of one family get one new family name, which
/// differs for each `salt`.
pub fn face_renames(font: &[u8], index: u32, salt: &str) -> Option<FaceRenames> {
    let names = raw_names(font, index);
    let of = |id: u16| {
        let named = names.iter().filter(move |(own, _)| *own == id);
        named.map(|(_, name)| name.as_str())
    };
    let with_prefix = |name: &str| with_prefix(name, salt);
    let family = of(FAMILY).next()?;
    let family_name = with_prefix(family);
    let full = of(FULL_NAME)
        .next()
        .map_or(family_name.clone(), with_prefix);
    let postscript = of(POSTSCRIPT_NAME).next().unwrap_or(family);
    let postscript = with_prefix(postscript).replace(' ', "");
    let mut renames = BTreeMap::new();
    for (id, new) in [
        (FAMILY, &family_name),
        (FULL_NAME, &full),
        (POSTSCRIPT_NAME, &postscript),
    ] {
        for old in of(id) {
            renames
                .entry(old.to_ascii_lowercase())
                .or_insert_with(|| new.clone());
        }
    }
    Some(FaceRenames {
        names: SubsetNames {
            family: family_name,
            full,
            postscript,
        },
        renames,
    })
}

fn with_prefix(name: &str, salt: &str) -> String {
    let digest = sha256_hex(format!("{salt}\n{}", name.to_ascii_lowercase()).as_bytes());
    let mut new = format!("{}_", digest[..PREFIX_DIGITS].to_ascii_uppercase());
    for c in name.chars() {
        if new.encode_utf16().count() + c.len_utf16() > LONGEST_NAME {
            break;
        }
        new.push(c);
    }
    new.trim_end().to_owned()
}

/// A name table with `names`, and with the copyright, the licence and every other text of `face`.
pub fn renamed_table(face: &FontRef<'_>, names: &SubsetNames) -> Vec<u8> {
    const WINDOWS_ENGLISH: [u16; 3] = [3, 1, 0x409];
    let mut records: Vec<([u16; 4], Vec<u8>)> = Vec::new();
    if let Ok(table) = face.name() {
        let mut bytes_left = MAX_NAME_BYTES;
        for record in table.name_record().iter().take(MAX_RECORDS) {
            let id = record.name_id().to_u16();
            let start = record.string_offset().to_u32() as usize;
            let text = table.string_data().as_bytes();
            let text = start
                .checked_add(usize::from(record.length()))
                .and_then(|end| text.get(start..end));
            if let Some(text) = text.filter(|_| !RENAMED.contains(&id)) {
                if text.len() > bytes_left {
                    break;
                }
                bytes_left -= text.len();
                let place = [
                    record.platform_id(),
                    record.encoding_id(),
                    record.language_id(),
                ];
                records.push(([place[0], place[1], place[2], id], text.to_vec()));
            }
        }
    }
    for (id, name) in [
        (FAMILY, &names.family),
        (UNIQUE_ID, &names.full),
        (FULL_NAME, &names.full),
        (POSTSCRIPT_NAME, &names.postscript),
    ] {
        let [platform, encoding, language] = WINDOWS_ENGLISH;
        let text = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        records.push(([platform, encoding, language, id], text));
    }
    records.sort();
    let mut texts: Vec<u8> = Vec::new();
    let mut table: Vec<u8> = Vec::new();
    let mut put = |value: usize| {
        let value = u16::try_from(value).unwrap_or(u16::MAX);
        table.extend(value.to_be_bytes());
    };
    put(0);
    put(records.len());
    put(6 + 12 * records.len());
    for (place, text) in &records {
        for value in place {
            put(usize::from(*value));
        }
        put(text.len());
        put(texts.len());
        texts.extend(text);
    }
    table.extend(texts);
    table
}

/// The names of the fonts that an ASS script asks for, in lower case.
pub fn fonts_named(script: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    renamed_script(script, |name| {
        names.insert(name.to_ascii_lowercase());
        None
    });
    names
}

/// `script` with the fonts of its styles and `\fn` tags that `rename` has another name for.
pub fn renamed_script(script: &str, mut rename: impl FnMut(&str) -> Option<String>) -> String {
    let mut renamed = |name: &str| -> Option<String> {
        let plain = name.trim();
        let (vertical, plain) = match plain.strip_prefix('@') {
            Some(plain) => ("@", plain),
            None => ("", plain),
        };
        Some(format!("{vertical}{}", rename(plain)?))
    };
    let mut out = String::new();
    let _ = out.try_reserve_exact(script.len());
    let mut in_styles = false;
    let mut font_field = 1;
    for line in script.split_inclusive('\n') {
        let text = line.trim_end_matches(['\r', '\n']);
        let end = &line[text.len()..];
        let (key, value) = text.split_once(':').unwrap_or((text, ""));
        let key = key.trim();
        if text.starts_with('[') {
            in_styles = text.to_ascii_lowercase().contains("styles");
            font_field = 1;
        } else if in_styles && key.eq_ignore_ascii_case("format") {
            let is_font = |field: &str| field.trim().eq_ignore_ascii_case("fontname");
            font_field = value.split(',').position(is_font).unwrap_or(1);
        } else if in_styles && key.eq_ignore_ascii_case("style") {
            let mut fields: Vec<&str> = value.split(',').collect();
            let new = fields.get(font_field).and_then(|name| renamed(name));
            if let Some(new) = &new {
                fields[font_field] = new;
            }
            out.push_str(&text[..text.len() - value.len()]);
            out.push_str(&fields.join(","));
            out.push_str(end);
            continue;
        } else if !in_styles && key.eq_ignore_ascii_case("dialogue") {
            push_renamed_tags(&mut out, text, &mut renamed);
            out.push_str(end);
            continue;
        }
        out.push_str(line);
    }
    out
}

fn push_renamed_tags(
    out: &mut String,
    mut text: &str,
    renamed: &mut impl FnMut(&str) -> Option<String>,
) {
    while let Some(open) = text.find('{') {
        let close = text[open..].find('}').map_or(text.len(), |at| open + at);
        let (before, block) = (&text[..open], &text[open..close]);
        out.push_str(before);
        let mut tags = block.split('\\');
        out.push_str(tags.next().unwrap_or_default());
        for tag in tags {
            out.push('\\');
            let start = tag.trim_start();
            let Some(name) = start.strip_prefix("fn") else {
                out.push_str(tag);
                continue;
            };
            let in_transform = name.strip_suffix(')');
            let new = renamed(name).map(|new| (new, ""));
            let new = new.or_else(|| Some((renamed(in_transform?)?, ")")));
            match new {
                Some((new, after)) => {
                    out.push_str("fn");
                    out.push_str(&new);
                    out.push_str(after);
                }
                None => out.push_str(tag),
            }
        }
        text = &text[close..];
    }
    out.push_str(text);
}

/// Whether `subset` still draws every character of `text` that `font` draws.
pub fn covers_as_much(font: &[u8], index: u32, subset: &[u8], text: &str) -> bool {
    let (Ok(font), Ok(subset)) = (FontRef::from_index(font, index), FontRef::new(subset)) else {
        return false;
    };
    let (before, after) = (font.charmap(), subset.charmap());
    let characters: BTreeSet<char> = text.chars().collect();
    let is_drawn = |glyph: Option<skrifa::GlyphId>| glyph.is_some_and(|glyph| glyph.to_u32() != 0);
    characters
        .into_iter()
        .all(|c| !is_drawn(before.map(c)) || is_drawn(after.map(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "[V4+ Styles]\r\n\
        Format: Name, Fontsize, Fontname, Bold\r\n\
        Style: Arial,40, Arial ,0\r\n\
        Style: Tate,40,@メイリオ,0\r\n\
        [Events]\r\n\
        Format: Layer, Text\r\n\
        Dialogue: 0,Arial {\\b1\\fnarial\\i1}a{\\t(0,9,\\fnMeiryo UI)}\\fnArial{\\fn@Meiryo UI}{\\fnOther}{\\fn}\r\n\
        Comment: 0,{\\fnArial}\r\n";

    #[test]
    fn every_font_name_of_a_script_changes_and_nothing_else() {
        let named: Vec<String> = fonts_named(SCRIPT).into_iter().collect();
        assert_eq!(
            named,
            ["", "arial", "meiryo ui", "meiryo ui)", "other", "メイリオ"]
        );
        let same = renamed_script(SCRIPT, |_| None);
        assert_eq!(same, SCRIPT);
        let renamed = renamed_script(SCRIPT, |name| match name.to_ascii_lowercase().as_str() {
            "arial" => Some("A1_Arial".into()),
            "メイリオ" | "meiryo ui" => Some("B2_Meiryo".into()),
            _ => None,
        });
        let expected = SCRIPT
            .replace("40, Arial ,", "40,A1_Arial,")
            .replace("@メイリオ", "@B2_Meiryo")
            .replace("\\b1\\fnarial", "\\b1\\fnA1_Arial")
            .replace("\\fnMeiryo UI)", "\\fnB2_Meiryo)")
            .replace("\\fn@Meiryo UI}", "\\fn@B2_Meiryo}");
        assert_eq!(renamed, expected);
    }

    #[test]
    fn long_names_stay_apart_and_fit_windows() {
        let [w3, w6] = [
            "Hiragino Kaku Gothic ProN W3",
            "Hiragino Kaku Gothic ProN W6",
        ]
        .map(|name| with_prefix(name, ""));
        assert_ne!(w3, w6);
        assert_eq!(w3.len(), LONGEST_NAME);
        assert_eq!(with_prefix("ARIAL", "")[..9], with_prefix("Arial", "")[..9]);
    }
}
