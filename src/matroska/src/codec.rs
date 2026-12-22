use std::sync::Arc;

use hikari_ass::{ass_line_text, ass_time_text, legacy, load_ass};
use hikari_subtitle::{
    Chunked, Document, DocumentParts, DocumentTime, GroupMarker, Line, LineFields, LineVisibility,
    Record, Section, SectionKind, Sections, SharedLine, SubtitleFormat, TextEncoding, same_line,
};

/// Legacy Matroska subtitle codec class ("ass" → `Ass`, "ssa" → `Ssa`, anything else → `Text`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatroskaCodec {
    Ass = 0,
    Ssa = 1,
    Text = 2,
}

/// Maps a lowercase codec name to its [`MatroskaCodec`] class.
pub fn matroska_codec(codec_name: &[u8]) -> MatroskaCodec {
    if codec_name == b"ass" {
        MatroskaCodec::Ass
    } else if codec_name == b"ssa" {
        MatroskaCodec::Ssa
    } else {
        MatroskaCodec::Text
    }
}

/// Returns `bytes` unchanged when valid UTF-8, or empty bytes otherwise.
pub fn utf8_or_empty(bytes: &[u8]) -> Vec<u8> {
    if std::str::from_utf8(bytes).is_ok() {
        bytes.to_vec()
    } else {
        Vec::new()
    }
}

/// Formats milliseconds as `HH:MM:SS,mmm` for SRT cue timestamps.
pub fn srt_time_text(ms: i64) -> Vec<u8> {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1_000) % 60,
        ms % 1_000
    )
    .into_bytes()
}

fn srt_time_milliseconds(lexeme: &[u8]) -> i64 {
    let raw = trim_right(lexeme);
    if raw.is_empty() {
        return 0;
    }
    let colon = raw.iter().position(|&b| b == b':').unwrap_or(usize::MAX);
    let at = |from: usize, to: usize| legacy::atoi(wx_sub_slice(raw, from, to));
    let hours = at(0, colon.wrapping_sub(1));
    let minutes = at(colon.wrapping_add(1), colon.wrapping_add(2));
    let seconds = at(colon.wrapping_add(4), colon.wrapping_add(5));
    let millis = at(colon.wrapping_add(7), colon.wrapping_add(9));
    hours * 3_600_000 + minutes * 60_000 + seconds * 1_000 + millis
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0B | 0x0C)
}

fn trim(s: &[u8]) -> &[u8] {
    trim_right(trim_left(s))
}

fn trim_left(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|&b| !is_space(b)).unwrap_or(s.len());
    &s[start..]
}

fn trim_right(s: &[u8]) -> &[u8] {
    let end = s
        .iter()
        .rposition(|&b| !is_space(b))
        .map_or(0, |idx| idx + 1);
    &s[..end]
}

fn wx_sub_slice(s: &[u8], from: usize, to: usize) -> &[u8] {
    if from > to || from >= s.len() {
        return b"";
    }
    let end = to.saturating_add(1).min(s.len());
    &s[from..end]
}

fn to_i32_wrapping(v: i64) -> i32 {
    (v as u64 as u32) as i32
}

fn parse_strtol_prefix(s: &[u8], val: &mut i64) {
    let mut i = 0;
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    if i >= s.len() {
        return;
    }
    let mut neg = false;
    if s[i] == b'+' || s[i] == b'-' {
        neg = s[i] == b'-';
        i += 1;
    }
    let start = i;
    let mut acc: u64 = 0;
    let limit = i64::MAX as u64;
    while i < s.len() && s[i].is_ascii_digit() {
        let d = u64::from(s[i] - b'0');
        if acc > (limit + u64::from(neg) - d) / 10 {
            return;
        }
        acc = acc * 10 + d;
        i += 1;
    }
    if i == start {
        return;
    }
    *val = if neg {
        if acc == limit + 1 {
            i64::MIN
        } else {
            -(acc as i64)
        }
    } else {
        acc as i64
    };
}

/// Converts one Matroska subtitle packet into its legacy ASS dialogue or SRT cue line.
pub fn matroska_line(start: i64, duration: i64, line: &[u8], codec: MatroskaCodec) -> Vec<u8> {
    let mut block = utf8_or_empty(line);
    let mut start_time = to_i32_wrapping(start);
    let mut end_time =
        to_i32_wrapping((i64::from(start_time) as u64).wrapping_add(duration as u64) as i64);
    let ass = codec != MatroskaCodec::Text;
    if ass {
        start_time = to_i32_wrapping(i64::from(start_time) + 5);
        end_time = to_i32_wrapping(i64::from(end_time) + 5);
        start_time = start_time / 10 * 10;
        end_time = end_time / 10 * 10;
    }
    let sub_start = i64::from(start_time.max(0));
    let sub_end = i64::from(end_time.max(0));
    if !ass {
        let mut out = srt_time_text(sub_start);
        out.extend_from_slice(b" --> ");
        out.extend_from_slice(&srt_time_text(sub_end));
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&block);
        return out;
    }

    let first_comma = block
        .iter()
        .position(|&b| b == b',')
        .map_or(-1isize, |p| p as isize);
    let after_first = (first_comma + 1) as usize;
    block = if after_first > block.len() {
        Vec::new()
    } else {
        block[after_first..].to_vec()
    };

    let second_comma = block
        .iter()
        .position(|&b| b == b',')
        .map_or(-1isize, |p| p as isize);
    let mut layer = 0i64;
    // MUST KILL: second_comma == -1 (no comma) passes `!= 0`, reading the whole string as both layer and remainder
    if second_comma != 0 {
        let left_slice = if second_comma < 0 {
            block.as_slice()
        } else {
            &block[..second_comma as usize]
        };
        parse_strtol_prefix(left_slice, &mut layer);
        let after_second = (second_comma + 1) as usize;
        block = if after_second > block.len() {
            Vec::new()
        } else {
            block[after_second..].to_vec()
        };
    }

    if block.is_empty() {
        block = b"Default,,0000,0000,0000,,".to_vec();
    }
    if !block.starts_with(b",") {
        block.insert(0, b',');
    }

    let mut out = Vec::with_capacity(block.len() + 40);
    out.extend_from_slice(b"Dialogue: ");
    out.extend_from_slice(layer.to_string().as_bytes());
    out.push(b',');
    out.extend_from_slice(ass_time_text(sub_start).as_bytes());
    out.push(b',');
    out.extend_from_slice(ass_time_text(sub_end).as_bytes());
    out.extend_from_slice(&block);
    out
}

#[derive(Default, Clone, Copy)]
struct Colour {
    r: i64,
    g: i64,
    b: i64,
    a: i64,
}

fn parse_i64_exact(s: &[u8], radix: u32) -> Option<i64> {
    let text = std::str::from_utf8(s).ok()?;
    if text.is_empty() {
        return None;
    }
    i64::from_str_radix(text, radix).ok()
}

fn is_decimal_number(s: &[u8]) -> bool {
    if s.is_empty() {
        return false;
    }
    let start = usize::from(s[0] == b'+' || s[0] == b'-');
    start < s.len() && s[start..].iter().all(u8::is_ascii_digit)
}

fn parse_style_colour(text: &[u8]) -> Colour {
    let mut c = Colour::default();
    if is_decimal_number(text) {
        let v = parse_i64_exact(text, 10).unwrap_or(0);
        c.r = v & 0xFF;
        c.g = (v >> 8) & 0xFF;
        c.b = (v >> 16) & 0xFF;
        c.a = (v >> 24) & 0xFF;
        return c;
    }
    let html = text.first() == Some(&b'#');
    let mut cleaned = Vec::with_capacity(text.len());
    for &ch in text {
        let up = ch.to_ascii_uppercase();
        if !matches!(up, b'&' | b'H' | b'#') {
            cleaned.push(up);
        }
    }
    let mut slice: &[u8] = &cleaned;
    if slice.len() > 7 {
        if let Some(a) = parse_i64_exact(wx_sub_slice(slice, 0, 1), 16) {
            c.a = a;
        }
        slice = &slice[2..];
    }
    let mut red = wx_sub_slice(slice, 4, 5);
    let green = wx_sub_slice(slice, 2, 3);
    let mut blue = wx_sub_slice(slice, 0, 1);
    if html {
        std::mem::swap(&mut red, &mut blue);
    }
    if let Some(r) = parse_i64_exact(red, 16) {
        c.r = r;
    }
    if let Some(g) = parse_i64_exact(green, 16) {
        c.g = g;
    }
    if let Some(b) = parse_i64_exact(blue, 16) {
        c.b = b;
    }
    c
}

fn hex_colour(c: Colour) -> Vec<u8> {
    format!(
        "&H{:02X}{:02X}{:02X}{:02X}",
        (c.a & 0xFF) as u8,
        (c.b & 0xFF) as u8,
        (c.g & 0xFF) as u8,
        (c.r & 0xFF) as u8
    )
    .into_bytes()
}

fn split_style_tokens(s: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for i in 0..=s.len() {
        if i == s.len() || s[i] == b',' {
            if i == s.len() && start == s.len() && (s.is_empty() || s.last() == Some(&b',')) {
                break;
            }
            out.push(&s[start..i]);
            start = i + 1;
        }
    }
    out
}

fn normalize_style_line(style_line: &[u8], ssa: bool) -> Vec<u8> {
    let tokens = split_style_tokens(style_line);
    let mut idx = 0usize;
    let mut next = || -> Option<&[u8]> {
        let tok = tokens.get(idx).copied();
        if tok.is_some() {
            idx += 1;
        }
        tok
    };

    let mut name = Vec::new();
    let mut fontname = Vec::new();
    let mut fontsize = Vec::new();
    let mut primary = Colour::default();
    let mut secondary = Colour::default();
    let mut outline = Colour::default();
    let mut back = Colour::default();
    let mut bold = false;
    let mut italic = false;
    let mut underline = false;
    let mut strike_out = false;
    let mut scale_x = Vec::new();
    let mut scale_y = Vec::new();
    let mut spacing = Vec::new();
    let mut angle = Vec::new();
    let mut border_style = 1i32;
    let mut outline_width = Vec::new();
    let mut shadow = Vec::new();
    let mut alignment = Vec::new();
    let mut margin_l = Vec::new();
    let mut margin_r = Vec::new();
    let mut margin_v = Vec::new();
    let mut encoding = Vec::new();

    'parse: {
        let Some(first) = next() else { break 'parse };
        if let Some(space) = first.iter().position(|&b| b == b' ') {
            name = first[space + 1..].to_vec();
        }
        let Some(t) = next() else { break 'parse };
        fontname = t.to_vec();
        let Some(t) = next() else { break 'parse };
        fontsize = t.to_vec();
        let Some(t) = next() else { break 'parse };
        primary = parse_style_colour(t);
        let Some(t) = next() else { break 'parse };
        secondary = parse_style_colour(t);

        if !ssa {
            let Some(t) = next() else { break 'parse };
            outline = parse_style_colour(t);
            let Some(t) = next() else { break 'parse };
            back = parse_style_colour(t);
        } else {
            let Some(_) = next() else { break 'parse };
            let Some(t) = next() else { break 'parse };
            outline = parse_style_colour(t);
            back = outline;
        }

        let Some(t) = next() else { break 'parse };
        bold = t != b"0";
        let Some(t) = next() else { break 'parse };
        italic = t != b"0";

        if !ssa {
            let Some(t) = next() else { break 'parse };
            underline = t != b"0";
            let Some(t) = next() else { break 'parse };
            strike_out = t != b"0";
            let Some(t) = next() else { break 'parse };
            scale_x = t.to_vec();
            let Some(t) = next() else { break 'parse };
            scale_y = t.to_vec();
            let Some(t) = next() else { break 'parse };
            spacing = t.to_vec();
            let Some(t) = next() else { break 'parse };
            angle = t.to_vec();
        } else {
            scale_x = b"100".to_vec();
            scale_y = b"100".to_vec();
            spacing = b"0".to_vec();
            angle = b"0".to_vec();
        }

        let Some(t) = next() else { break 'parse };
        let trimmed = trim(t);
        if let Ok(s) = std::str::from_utf8(trimmed)
            && let Ok(border) = s.parse::<i32>()
            && matches!(border, 3 | 4)
        {
            border_style = border;
        }

        let Some(t) = next() else { break 'parse };
        outline_width = t.to_vec();
        let Some(t) = next() else { break 'parse };
        shadow = t.to_vec();
        let Some(t) = next() else { break 'parse };
        alignment = if ssa {
            match t {
                b"9" => b"4".to_vec(),
                b"10" => b"5".to_vec(),
                b"11" => b"6".to_vec(),
                b"5" => b"7".to_vec(),
                b"6" => b"8".to_vec(),
                b"7" => b"9".to_vec(),
                other => other.to_vec(),
            }
        } else {
            t.to_vec()
        };

        let Some(t) = next() else { break 'parse };
        margin_l = t.to_vec();
        let Some(t) = next() else { break 'parse };
        margin_r = t.to_vec();
        let Some(t) = next() else { break 'parse };
        margin_v = t.to_vec();
        if ssa {
            let Some(_) = next() else { break 'parse };
        }
        let Some(t) = next() else { break 'parse };
        encoding = trim_right(t).to_vec();
    }

    let flag = |v: bool| -> &[u8] { if v { b"-1" } else { b"0" } };
    let border_text = border_style.to_string().into_bytes();
    let p_hex = hex_colour(primary);
    let s_hex = hex_colour(secondary);
    let o_hex = hex_colour(outline);
    let b_hex = hex_colour(back);
    let fields: [&[u8]; 23] = [
        &name,
        &fontname,
        &fontsize,
        &p_hex,
        &s_hex,
        &o_hex,
        &b_hex,
        flag(bold),
        flag(italic),
        flag(underline),
        flag(strike_out),
        &scale_x,
        &scale_y,
        &spacing,
        &angle,
        &border_text,
        &outline_width,
        &shadow,
        &alignment,
        &margin_l,
        &margin_r,
        &margin_v,
        &encoding,
    ];
    let mut out = Vec::from(&b"Style: "[..]);
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(field);
    }
    out.extend_from_slice(b"\r\n");
    out
}

struct LegacyDialogue {
    format: SubtitleFormat,
    non_dialogue: bool,
    line: Line,
    raw: Vec<u8>,
}

fn replace_all_bytes(input: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    out
}

fn format_ass_line(line: &Line) -> Vec<u8> {
    let mut raw = Vec::new();
    let view = line.view();
    ass_line_text(line, &view, b"", &mut raw);
    raw.extend_from_slice(b"\r\n");
    raw
}

fn parse_legacy_dialogue(ldial: &[u8]) -> LegacyDialogue {
    let mut line = Line {
        style: b"Default".to_vec(),
        end: hikari_subtitle::TimeField {
            value: DocumentTime::from_microseconds(5_000 * 1_000),
            ..Default::default()
        },
        ..Default::default()
    };

    if ldial.starts_with(b"Dialogue") || ldial.starts_with(b"Comment") {
        let tokens: Vec<&[u8]> = if ldial.is_empty() {
            Vec::new()
        } else {
            ldial.split(|&b| b == b',').collect()
        };
        if tokens.len() >= 9 {
            line.comment = !tokens[0].starts_with(b"Dialogue");
            let first = tokens[0];
            if let Some(pos) = first.windows(6).position(|w| w == b"arked=") {
                let eq = first[pos..].iter().rposition(|&b| b == b'=').unwrap() + pos;
                line.layer.value = legacy::atoi(&first[eq + 1..]);
            } else if let Some(space) = first.iter().position(|&b| b == b' ') {
                line.layer.value = legacy::atoi(&first[space + 1..]);
            } else {
                line.layer.value = 0;
            }
            line.start.value =
                DocumentTime::from_microseconds(legacy::ass_time_milliseconds(tokens[1]) * 1_000);
            line.end.value =
                DocumentTime::from_microseconds(legacy::ass_time_milliseconds(tokens[2]) * 1_000);
            line.style = tokens[3].to_vec();
            line.actor = legacy::actor_markers(tokens[4], &mut line);
            line.margin_left.value = legacy::atoi(tokens[5]);
            line.margin_right.value = legacy::atoi(tokens[6]);
            line.margin_vertical.value = legacy::atoi(tokens[7]);
            line.effect = trim(tokens[8]).to_vec();

            let mut pos = 0usize;
            let mut found = true;
            for _ in 0..9 {
                if let Some(rel) = ldial[pos..].iter().position(|&b| b == b',') {
                    pos += rel + 1;
                } else {
                    found = false;
                    break;
                }
            }
            line.text = if found {
                trim(&ldial[pos..]).to_vec()
            } else {
                Vec::new()
            };
            let raw = format_ass_line(&line);
            return LegacyDialogue {
                format: SubtitleFormat::Ass,
                non_dialogue: false,
                line,
                raw,
            };
        }
    }

    line.layer.value = 0;
    line.margin_left.value = 0;
    line.margin_right.value = 0;
    line.margin_vertical.value = 0;

    if ldial.windows(5).any(|w| w == b" --> ") {
        let space = ldial.iter().position(|&b| b == b' ').unwrap_or(ldial.len());
        let start_ms = srt_time_milliseconds(&ldial[..space]);
        let after_first = if space < ldial.len() {
            &ldial[space + 1..]
        } else {
            b""
        };
        let next = after_first.iter().position(|&b| b == b' ');
        let eend = next.map_or(&b""[..], |n| &after_first[n + 1..]);
        let newline = eend.iter().position(|&b| b == b'\n');
        let end_slice = newline.map_or(eend, |n| &eend[..n]);
        let end_ms = srt_time_milliseconds(trim_right(end_slice));
        let body = newline.map_or(&b""[..], |n| &eend[n + 1..]);
        let no_cr: Vec<u8> = body.iter().copied().filter(|&b| b != b'\r').collect();
        let text = replace_all_bytes(&no_cr, b"\n", b"\\N");
        line.start.value = DocumentTime::from_microseconds(start_ms * 1_000);
        line.end.value = DocumentTime::from_microseconds(end_ms * 1_000);
        line.text = text.clone();
        let srt_body = replace_all_bytes(&text, b"\\N", b"\r\n");
        let mut raw = srt_time_text(start_ms);
        raw.extend_from_slice(b" --> ");
        raw.extend_from_slice(&srt_time_text(end_ms));
        raw.extend_from_slice(b"\r\n");
        raw.extend_from_slice(&srt_body);
        raw.extend_from_slice(b"\r\n\r\n");
        return LegacyDialogue {
            format: SubtitleFormat::Srt,
            non_dialogue: false,
            line,
            raw,
        };
    }

    if ldial.starts_with(b";")
        || (ldial.starts_with(b"{")
            && ldial.ends_with(b"}")
            && ldial.iter().filter(|&&b| b == b'{').count() == 1
            && ldial.iter().filter(|&&b| b == b'}').count() == 1)
    {
        line.comment = true;
        line.visibility = LineVisibility::Hidden;
        line.text = trim_right(ldial).to_vec();
        let raw = format_ass_line(&line);
        return LegacyDialogue {
            format: SubtitleFormat::Ass,
            non_dialogue: true,
            line,
            raw,
        };
    }

    let no_cr: Vec<u8> = ldial.iter().copied().filter(|&b| b != b'\r').collect();
    let replaced = replace_all_bytes(&no_cr, b"\n", b"\\N");
    line.text = trim_right(&replaced).to_vec();
    let raw = format_ass_line(&line);
    LegacyDialogue {
        format: SubtitleFormat::PlainText,
        non_dialogue: false,
        line,
        raw,
    }
}

fn add_script_info(info: &mut Vec<(Vec<u8>, Vec<u8>)>, key: Vec<u8>, value: Vec<u8>) {
    for (k, v) in info.iter_mut() {
        if *k == key {
            *v = value;
            return;
        }
    }
    info.push((key, value));
}

fn add_script_info_line(info: &mut Vec<(Vec<u8>, Vec<u8>)>, raw: &[u8]) {
    let (key, value) = match raw.iter().position(|&b| b == b':') {
        Some(colon) => (&raw[..colon], &raw[colon + 1..]),
        None => (raw, &b""[..]),
    };
    add_script_info(info, trim(key).to_vec(), trim(value).to_vec());
}

fn copy_fields(to: &mut Line, from: &Line) {
    to.comment = from.comment;
    to.layer = from.layer.clone();
    to.start = from.start.clone();
    to.end = from.end.clone();
    to.style = from.style.clone();
    to.actor = from.actor.clone();
    to.bookmark = from.bookmark;
    to.visibility = from.visibility;
    to.group = from.group;
    to.outer_groups = from.outer_groups.clone();
    to.margin_left = from.margin_left.clone();
    to.margin_right = from.margin_right.clone();
    to.margin_vertical = from.margin_vertical.clone();
    to.effect = from.effect.clone();
    to.text = from.text.clone();
    to.translation = from.translation.clone();
}

/// Loads an SRT byte buffer into a [`Document<SharedLine>`] with [`SubtitleFormat::Srt`].
pub fn load_srt(bytes: &[u8]) -> Document<SharedLine> {
    let (encoding, body) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (TextEncoding::Utf8WithBom, rest),
        None => (TextEncoding::Utf8, bytes),
    };

    let mut raw_lines = Vec::new();
    let mut i = 0usize;
    while i < body.len() {
        let start = i;
        while i < body.len() && body[i] != b'\n' {
            i += 1;
        }
        let mut end = i;
        if end > start && body[end - 1] == b'\r' {
            end -= 1;
        }
        raw_lines.push(&body[start..end]);
        if i < body.len() {
            i += 1;
        }
    }

    let mut records = Chunked::default();
    let mut idx = 0usize;
    let mut next_id = 1u64;
    while idx < raw_lines.len() {
        while idx < raw_lines.len() && trim(raw_lines[idx]).is_empty() {
            idx += 1;
        }
        if idx >= raw_lines.len() {
            break;
        }
        let line = raw_lines[idx];
        let timing_idx = if line.windows(5).any(|w| w == b" --> ") {
            idx
        } else if idx + 1 < raw_lines.len() && raw_lines[idx + 1].windows(5).any(|w| w == b" --> ")
        {
            idx + 1
        } else {
            idx += 1;
            continue;
        };
        let timing = raw_lines[timing_idx];
        let mut text_lines = Vec::new();
        idx = timing_idx + 1;
        while idx < raw_lines.len() && !trim(raw_lines[idx]).is_empty() {
            text_lines.push(raw_lines[idx]);
            idx += 1;
        }
        let mut cue_raw = timing.to_vec();
        for tl in text_lines {
            cue_raw.push(b'\n');
            cue_raw.extend_from_slice(tl);
        }
        let mut parsed = parse_legacy_dialogue(&cue_raw).line;
        parsed.id = hikari_subtitle::LineId(next_id);
        next_id += 1;
        records.push(Record::Line(SharedLine::new(parsed)));
    }

    let mut sections = Sections::default();
    sections.push(Section {
        kind: SectionKind::Cues,
        header: Vec::new(),
        header_span: None,
        records,
    });
    let parts = DocumentParts {
        source: Arc::from(bytes),
        encoding,
        format: SubtitleFormat::Srt,
        sections,
        extradata: Vec::new(),
        next_line_id: next_id,
        frame_rate: None,
        native: None,
    };
    Document::new(parts)
}

/// Encodes a [`Document<SharedLine>`]'s dialogue lines as numbered CRLF SRT cues.
pub fn encode_srt(document: &Document<SharedLine>) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, line) in document.lines().enumerate() {
        out.extend_from_slice((index + 1).to_string().as_bytes());
        out.extend_from_slice(b"\r\n");
        let start_ms = line.start.value.microseconds() / 1_000;
        let end_ms = line.end.value.microseconds() / 1_000;
        out.extend_from_slice(&srt_time_text(start_ms));
        out.extend_from_slice(b" --> ");
        out.extend_from_slice(&srt_time_text(end_ms));
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&replace_all_bytes(&line.text, b"\\N", b"\r\n"));
        out.extend_from_slice(b"\r\n\r\n");
    }
    out
}

/// Builds a [`Document<SharedLine>`] from Matroska `CodecPrivate` bytes and packet lines converted by [`matroska_line`].
pub fn matroska_document(
    codec_private: &[u8],
    lines: &[Vec<u8>],
    codec: MatroskaCodec,
) -> Document<SharedLine> {
    let mut info: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut styles: Vec<Vec<u8>> = Vec::new();
    let mut dialogues: Vec<LegacyDialogue> = Vec::new();

    if codec != MatroskaCodec::Text {
        let priv_bytes = utf8_or_empty(codec_private);
        let mut section_type = 0u8;
        let mut i = 0usize;
        while i < priv_bytes.len() {
            let mut j = i;
            while j < priv_bytes.len() && priv_bytes[j] != b'\r' && priv_bytes[j] != b'\n' {
                j += 1;
            }
            let next = &priv_bytes[i..j];
            i = j + 1;
            if next.is_empty() {
                continue;
            }
            if next.starts_with(b"Style:") {
                styles.push(normalize_style_line(next, codec == MatroskaCodec::Ssa));
                section_type = 1;
            } else if next.starts_with(b"Comment:") {
                dialogues.push(parse_legacy_dialogue(next));
                section_type = 2;
            } else if section_type == 0
                && !next.starts_with(b";")
                && !next.starts_with(b"[")
                && !next.starts_with(b"Format:")
            {
                add_script_info_line(&mut info, next);
            }
        }
    }

    for line in lines {
        dialogues.push(parse_legacy_dialogue(line));
    }

    if codec == MatroskaCodec::Ass {
        let matrix = info
            .iter()
            .find(|(k, _)| k.as_slice() == b"YCbCr Matrix")
            .map(|(_, v)| v.as_slice());
        if matches!(matrix, None | Some(b"") | Some(b"None")) {
            add_script_info(&mut info, b"YCbCr Matrix".to_vec(), b"TV.601".to_vec());
        }
    }

    let mut format = SubtitleFormat::Ass;
    for d in &dialogues {
        if !d.non_dialogue && d.format != SubtitleFormat::PlainText {
            format = d.format;
            break;
        }
    }
    let srt = format == SubtitleFormat::Srt;

    let mut text = Vec::new();
    if !srt {
        text.extend_from_slice(b"[Script Info]\r\n");
        for (k, v) in &info {
            text.extend_from_slice(k);
            text.extend_from_slice(b": ");
            text.extend_from_slice(v);
            text.extend_from_slice(b"\r\n");
        }
        text.extend_from_slice(
            b"\r\n[V4+ Styles]\r\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, \
Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, \
MarginL, MarginR, MarginV, Encoding\r\n",
        );
        for style in &styles {
            text.extend_from_slice(style);
        }
        text.extend_from_slice(
            b"\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
        );
    }

    for (idx, d) in dialogues.iter().enumerate() {
        if srt {
            text.extend_from_slice((idx + 1).to_string().as_bytes());
            text.extend_from_slice(b"\r\n");
        }
        text.extend_from_slice(&d.raw);
    }

    let mut document = if srt {
        load_srt(&text)
    } else {
        Document::new(load_ass(&text).document)
    };

    let loaded_ids: Vec<_> = document.lines().map(|l| l.id).collect();
    if loaded_ids.len() == dialogues.len() {
        let mut updates = Vec::new();
        for (id, d) in loaded_ids.into_iter().zip(dialogues.iter()) {
            if let Some(existing) = document.line(id)
                && !same_line(&**existing, &d.line)
            {
                let mut patched: Line = (**existing).clone();
                copy_fields(&mut patched, &d.line);
                updates.push(SharedLine::new(patched));
            }
        }
        for patched in updates {
            document.restore_line(patched);
        }
    } else {
        for id in loaded_ids {
            document.remove_line(id);
        }
        for d in &dialogues {
            let mut copy = d.line.clone();
            copy.group = d.line.group;
            if copy.group == GroupMarker::None {
                copy.outer_groups = d.line.outer_groups.clone();
            }
            document.append_line(&SharedLine::new(copy));
        }
    }
    document
}
