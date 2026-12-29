use std::ops::Range;

use hikari_plugin_api::{HikariPlugin, InitContext, Value, export_plugin, json};

const GSI_LEN: usize = 1024;
const TTI_LEN: usize = 128;
const TEXT_LEN: usize = 112;
const CODE_TABLE: Range<usize> = 12..14;
const LANGUAGE: Range<usize> = 14..16;
const MOST_BLOCKS: usize = 0xF1;
const LAST_BLOCK: u8 = 0xFF;
const LINE_BREAK: u8 = 0x8A;
const PADDING: u8 = 0x8F;
const UNUSED: char = char::REPLACEMENT_CHARACTER;

const ACCENTS: [(u8, &str, &str); 13] = [
    (0xC1, "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (0xC2, "ACEILNORSUYZaceilnorsuyz", "ÁĆÉÍĹŃÓŔŚÚÝŹáćéíĺńóŕśúýź"),
    (0xC3, "ACEGHIJOSUWYaceghijosuwy", "ÂĈÊĜĤÎĴÔŜÛŴŶâĉêĝĥîĵôŝûŵŷ"),
    (0xC4, "AINOUainou", "ÃĨÑÕŨãĩñõũ"),
    (0xC5, "AEIOUaeiou", "ĀĒĪŌŪāēīōū"),
    (0xC6, "AGUagu", "ĂĞŬăğŭ"),
    (0xC7, "CEGIZcegz", "ĊĖĠİŻċėġż"),
    (0xC8, "AEIOUYaeiouy", "ÄËÏÖÜŸäëïöüÿ"),
    (0xCA, "AUau", "ÅŮåů"),
    (0xCB, "CGKLNRSTcgklnrst", "ÇĢĶĻŅŖŞŢçģķļņŗşţ"),
    (0xCD, "OUou", "ŐŰőű"),
    (0xCE, "AEIUaeiu", "ĄĘĮŲąęįų"),
    (0xCF, "CDELNRSTZcdelnrstz", "ČĎĚĽŇŘŠŤŽčďěľňřšťž"),
];

#[rustfmt::skip]
const SYMBOLS: [char; 96] = [
    '\u{A0}', '¡', '¢', '£', '$', '¥', '#', '§', '¤', '‘', '“', '«', '←', '↑', '→', '↓',
    '°', '±', '²', '³', '×', 'µ', '¶', '·', '÷', '’', '”', '»', '¼', '½', '¾', '¿',
    UNUSED, UNUSED, UNUSED, UNUSED, UNUSED, UNUSED, UNUSED, UNUSED,
    UNUSED, UNUSED, UNUSED, UNUSED, UNUSED, UNUSED, UNUSED, UNUSED,
    '—', '¹', '®', '©', '™', '♪', '¬', '¦', UNUSED, UNUSED, UNUSED, UNUSED, '⅛', '⅜', '⅝', '⅞',
    'Ω', 'Æ', 'Đ', 'ª', 'Ħ', UNUSED, 'Ĳ', 'Ŀ', 'Ł', 'Ø', 'Œ', 'º', 'Þ', 'Ŧ', 'Ŋ', 'ŉ',
    'ĸ', 'æ', 'đ', 'ð', 'ħ', 'ı', 'ĳ', 'ŀ', 'ł', 'ø', 'œ', 'ß', 'þ', 'ŧ', 'ŋ', '\u{AD}',
];

fn ms_to_tc(ms: i64) -> [u8; 4] {
    let clamped = ms.max(0) as u64;
    let total_secs = clamped / 1000;
    let h = ((total_secs / 3600) % 24) as u8;
    let m = ((total_secs / 60) % 60) as u8;
    let s = (total_secs % 60) as u8;
    let f = (((clamped % 1000) * 25) / 1000) as u8;
    [h, m, s, f]
}

fn tc_to_ms(tc: &[u8]) -> i64 {
    let h = i64::from(tc[0]);
    let m = i64::from(tc[1]);
    let s = i64::from(tc[2]);
    let f = i64::from(tc[3]);
    ((h * 3600 + m * 60 + s) * 1000) + (f * 40)
}

fn iso_6937_letter(ch: char) -> Option<(u8, char)> {
    ACCENTS.iter().find_map(|(accent, bases, letters)| {
        let mut pairs = bases.chars().zip(letters.chars());
        pairs
            .find(|(_, letter)| *letter == ch)
            .map(|(base, _)| (*accent, base))
    })
}

fn to_iso_6937(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii() {
            out.push(ch as u8);
        } else if let Some((accent, base)) = iso_6937_letter(ch) {
            out.extend([accent, base as u8]);
        } else {
            let known = |at: &char| *at == ch && ch != UNUSED;
            out.push(0xA0 + SYMBOLS.iter().position(known)? as u8);
        }
    }
    Some(out)
}

fn from_iso_6937(field: &[u8]) -> String {
    let mut out = String::with_capacity(field.len());
    let mut bytes = field.iter().copied();
    while let Some(byte) = bytes.next() {
        if let Some((_, bases, letters)) = ACCENTS.iter().find(|(accent, ..)| *accent == byte) {
            let Some(base) = bytes.next().map(char::from) else {
                break;
            };
            let mut pairs = bases.chars().zip(letters.chars());
            let letter = pairs.find(|(known, _)| *known == base);
            out.push(letter.map_or(base, |(_, letter)| letter));
            continue;
        }
        match byte {
            LINE_BREAK => out.push_str("\\N"),
            0x80..=0x9F => {}
            0xA0.. => out.push(SYMBOLS[usize::from(byte - 0xA0)]),
            _ => out.push(char::from(byte)),
        }
    }
    out
}

fn from_utf8_field(field: &[u8]) -> Option<String> {
    let text = match str::from_utf8(field) {
        Ok(text) => text,
        Err(error) => {
            let (text, rest) = field.split_at(error.valid_up_to());
            let cut_short = error.error_len().is_none();
            if !cut_short && rest.iter().any(|&byte| byte != PADDING) {
                return None;
            }
            str::from_utf8(text).ok()?
        }
    };
    Some(text.to_owned())
}

pub struct EbuStlPlugin;

impl HikariPlugin for EbuStlPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn export_format(id: &str, snapshot: Value, _options: Value) -> Result<Vec<u8>, String> {
        if id != "ebu-stl" {
            return Err(format!("unknown format {id}"));
        }
        let lines = snapshot
            .get("lines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let texts = lines.iter().map(|line| line["text"].as_str().unwrap_or(""));
        let latin: Option<Vec<Vec<u8>>> = texts.clone().map(to_iso_6937).collect();
        let mut out = vec![b' '; GSI_LEN];
        out[0..3].copy_from_slice(b"850");
        out[3..11].copy_from_slice(b"STL25.01");
        out[11] = b'1';
        if latin.is_some() {
            out[CODE_TABLE].copy_from_slice(b"00");
            out[LANGUAGE].copy_from_slice(b"00");
        }
        let texts = latin.unwrap_or_else(|| texts.map(|text| text.as_bytes().to_vec()).collect());

        for (idx, (line, text)) in lines.iter().zip(&texts).enumerate() {
            let mut tti = [PADDING; TTI_LEN];
            let sn = (idx + 1) as u16;
            tti[0] = 0;
            tti[1..3].copy_from_slice(&sn.to_le_bytes());
            tti[4] = 0;
            let start = line.get("start").and_then(Value::as_i64).unwrap_or(0);
            let end = line
                .get("end")
                .and_then(Value::as_i64)
                .unwrap_or(start + 1000);
            tti[5..9].copy_from_slice(&ms_to_tc(start));
            tti[9..13].copy_from_slice(&ms_to_tc(end));
            tti[13] = 20;
            tti[14] = 0x02;
            tti[15] = 0;
            let blocks = text.len().div_ceil(TEXT_LEN).max(1);
            if blocks > MOST_BLOCKS {
                return Err(format!("line {} is too long for EBU STL", idx + 1));
            }
            for block in 0..blocks {
                let part = &text[block * TEXT_LEN..text.len().min((block + 1) * TEXT_LEN)];
                tti[3] = if block + 1 == blocks {
                    LAST_BLOCK
                } else {
                    block as u8
                };
                tti[16..].fill(PADDING);
                tti[16..16 + part.len()].copy_from_slice(part);
                out.extend_from_slice(&tti);
            }
        }
        let blocks = (out.len() - GSI_LEN) / TTI_LEN;
        let count = |n: usize| format!("{:05}", n.min(99_999));
        out[238..243].copy_from_slice(count(blocks).as_bytes());
        out[243..248].copy_from_slice(count(lines.len()).as_bytes());
        Ok(out)
    }

    fn import_format(id: &str, bytes: Vec<u8>, _filename: &str) -> Result<Value, String> {
        if id != "ebu-stl" {
            return Err(format!("unknown format {id}"));
        }
        if bytes.len() < GSI_LEN || &bytes[3..11] != b"STL25.01" {
            return Err("invalid EBU-STL GSI header".to_owned());
        }
        let mut times = Vec::new();
        let mut texts: Vec<Vec<u8>> = Vec::new();
        let mut continues = false;
        for chunk in bytes[GSI_LEN..].as_chunks::<TTI_LEN>().0 {
            match texts.last_mut().filter(|_| continues) {
                Some(text) => text.extend_from_slice(&chunk[16..]),
                None => {
                    times.push((tc_to_ms(&chunk[5..9]), tc_to_ms(&chunk[9..13])));
                    texts.push(chunk[16..].to_vec());
                }
            }
            continues = usize::from(chunk[3]) < MOST_BLOCKS - 1;
        }
        let unicode: Option<Vec<String>> = if &bytes[LANGUAGE] == b"  " {
            texts.iter().map(|text| from_utf8_field(text)).collect()
        } else {
            None
        };
        let texts =
            unicode.unwrap_or_else(|| texts.iter().map(|text| from_iso_6937(text)).collect());
        let lines: Vec<Value> = times
            .into_iter()
            .zip(texts)
            .map(|((start, end), text)| json!({ "start": start, "end": end, "text": text }))
            .collect();
        Ok(json!({ "lines": lines }))
    }
}

export_plugin!(EbuStlPlugin);
