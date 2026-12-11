use hikari_document::SubtitleDocument;
use hikari_subtitle::{PropertyRecord, PropertySlot, Record, SectionKind};

pub const SRV3_GLOW: u8 = 1 << 0;
pub const SRV3_HARD_SHADOW: u8 = 1 << 1;
pub const SRV3_SOFT_SHADOW: u8 = 1 << 2;
pub const SRV3_BEVEL: u8 = 1 << 3;

const KEY_PREFIX: &[u8] = b"Hikari srv3 ";

const SHADOW_WORDS: [(&[u8], u8); 4] = [
    (b"glow", SRV3_GLOW),
    (b"soft", SRV3_SOFT_SHADOW),
    (b"hard", SRV3_HARD_SHADOW),
    (b"bevel", SRV3_BEVEL),
];

const BUILT_INS: [(&[u8], u8); 15] = [
    (b"YTPlain", 0),
    (b"YTPlainBox", 0),
    (b"YTGlow", SRV3_GLOW),
    (b"YTGlowBox", SRV3_GLOW),
    (b"YTSoftShadow", SRV3_SOFT_SHADOW),
    (b"YTSoftShadowBox", SRV3_SOFT_SHADOW),
    (b"YTHardShadow", SRV3_HARD_SHADOW),
    (b"YTHardShadowBox", SRV3_HARD_SHADOW),
    (b"YTBevel", SRV3_BEVEL),
    (b"YTBevelBox", SRV3_BEVEL),
    (b"__ytplain", 0),
    (b"__ytglow", SRV3_GLOW),
    (b"__ytsoftshadow", SRV3_SOFT_SHADOW),
    (b"__ythardshadow", SRV3_HARD_SHADOW),
    (b"__ytbevel", SRV3_BEVEL),
];

/// Per-style YouTube SRV3 export options stored in `[Script Info]` as `Hikari SRV3 Style <n>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Srv3StyleOptions {
    pub style: Vec<u8>,
    pub shadows: u8,
    pub karaoke: bool,
    pub current_word_text: Option<u32>,
    pub current_word_outline: Option<u32>,
    pub current_word_shadow: Option<u32>,
}

/// Whether `style` is one of YTSubConverter's built-in YouTube style names.
pub fn is_srv3_built_in_style(style: &[u8]) -> bool {
    BUILT_INS.iter().any(|(name, _)| *name == style)
}

/// Default SRV3 options for `style` (the built-in shadow set, or a soft shadow otherwise).
pub fn srv3_default_options(style: &[u8]) -> Srv3StyleOptions {
    for &(name, shadows) in &BUILT_INS {
        if name == style {
            return Srv3StyleOptions {
                style: style.to_vec(),
                shadows,
                ..Srv3StyleOptions::default()
            };
        }
    }
    Srv3StyleOptions {
        style: style.to_vec(),
        shadows: SRV3_SOFT_SHADOW,
        ..Srv3StyleOptions::default()
    }
}

fn is_options_key(key: &[u8]) -> bool {
    let Some(rest) = key.strip_prefix(KEY_PREFIX) else {
        return false;
    };
    !rest.is_empty() && rest.iter().all(u8::is_ascii_digit)
}

fn parse_colour_field(field: &[u8]) -> Option<Option<u32>> {
    if field.is_empty() {
        return Some(None);
    }
    if field.len() != 7 || field[0] != b'#' {
        return None;
    }
    let hex = std::str::from_utf8(&field[1..]).ok()?;
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    Some(Some(rgb))
}

fn parse_shadow_field(mut field: &[u8]) -> Option<u8> {
    if field == b"none" {
        return Some(0);
    }
    let mut shadows = 0u8;
    while !field.is_empty() {
        let (word, rest) = match field.iter().position(|&b| b == b'+') {
            Some(pos) => (&field[..pos], &field[pos + 1..]),
            None => (field, &[][..]),
        };
        let mut known = false;
        for &(name, bit) in &SHADOW_WORDS {
            if word == name {
                shadows |= bit;
                known = true;
            }
        }
        if !known {
            return None;
        }
        field = rest;
    }
    Some(shadows)
}

fn parse_value(mut value: &[u8]) -> Option<Srv3StyleOptions> {
    let mut fields: [&[u8]; 6] = [&[]; 6];
    for (i, slot) in fields.iter_mut().enumerate() {
        let comma = value.iter().position(|&b| b == b',');
        if comma.is_none() != (i + 1 == 6) {
            return None;
        }
        match comma {
            Some(pos) => {
                *slot = &value[..pos];
                value = &value[pos + 1..];
            }
            None => {
                *slot = value;
                value = &[];
            }
        }
    }
    let shadows = parse_shadow_field(fields[1])?;
    let karaoke = match fields[2] {
        b"karaoke" => true,
        b"-" => false,
        _ => return None,
    };
    let text = parse_colour_field(fields[3])?;
    let outline = parse_colour_field(fields[4])?;
    let shadow = parse_colour_field(fields[5])?;
    if fields[0].is_empty() {
        return None;
    }
    Some(Srv3StyleOptions {
        style: fields[0].to_vec(),
        shadows,
        karaoke,
        current_word_text: text,
        current_word_outline: outline,
        current_word_shadow: shadow,
    })
}

fn key_for(number: usize) -> Vec<u8> {
    let mut out = Vec::from(KEY_PREFIX);
    out.extend_from_slice(number.to_string().as_bytes());
    out
}

fn push_colour_text(out: &mut Vec<u8>, rgb: Option<u32>) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let Some(rgb) = rgb else {
        return;
    };
    out.push(b'#');
    for shift in [20u32, 16, 12, 8, 4, 0] {
        out.push(HEX[((rgb >> shift) & 0xF) as usize]);
    }
}

fn value_of(options: &Srv3StyleOptions) -> Vec<u8> {
    let mut out = options.style.clone();
    out.push(b',');
    let shadow_start = out.len();
    for &(name, bit) in &SHADOW_WORDS {
        if options.shadows & bit != 0 {
            if out.len() > shadow_start {
                out.push(b'+');
            }
            out.extend_from_slice(name);
        }
    }
    if out.len() == shadow_start {
        out.extend_from_slice(b"none");
    }
    out.push(b',');
    out.extend_from_slice(if options.karaoke { b"karaoke" } else { b"-" });
    out.push(b',');
    push_colour_text(&mut out, options.current_word_text);
    out.push(b',');
    push_colour_text(&mut out, options.current_word_outline);
    out.push(b',');
    push_colour_text(&mut out, options.current_word_shadow);
    out
}

fn each_property(document: &SubtitleDocument, mut visit: impl FnMut(&PropertyRecord)) {
    for section in document.parts().sections.iter() {
        if section.kind != SectionKind::ScriptInfo {
            continue;
        }
        for record in section.records.iter() {
            if let Record::Property(property) = record {
                visit(property);
            }
        }
    }
}

/// Reads every valid `Hikari SRV3 Style <n>` property from `[Script Info]`.
pub fn srv3_style_options(document: &SubtitleDocument) -> Vec<Srv3StyleOptions> {
    let mut out = Vec::new();
    each_property(document, |property| {
        if is_options_key(&property.key)
            && let Some(parsed) = parse_value(&property.value)
        {
            out.push(parsed);
        }
    });
    out
}

/// Replaces `Hikari SRV3 Style <n>` properties as one contiguous block in `[Script Info]`.
pub fn set_srv3_style_options(
    document: &mut SubtitleDocument,
    options: &[Srv3StyleOptions],
) -> bool {
    let block: Vec<PropertySlot> = options
        .iter()
        .enumerate()
        .map(|(i, o)| PropertySlot {
            from: None,
            property: Some((key_for(i + 1), value_of(o))),
        })
        .collect();
    let mut slots = Vec::new();
    let mut placed = false;
    let mut any = false;
    let mut index = 0usize;
    each_property(document, |property| {
        any = true;
        if !is_options_key(&property.key) {
            slots.push(PropertySlot {
                from: Some(index),
                property: None,
            });
            index += 1;
            return;
        }
        index += 1;
        if !placed {
            slots.extend(block.iter().cloned());
        }
        placed = true;
    });
    if !any {
        for slot in &block {
            if let Some((key, value)) = &slot.property
                && !document.set_script_info(key, value.clone())
            {
                return false;
            }
        }
        return true;
    }
    if !placed {
        slots.extend(block);
    }
    document.rearrange_script_info(&slots)
}
