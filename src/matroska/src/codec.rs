use hikari_ass::{
    ass_line_text, ass_time_text, legacy, load_ass, load_srt, srt_time_milliseconds, srt_time_text,
    trim, trim_right,
};
use hikari_subtitle::{
    Document, DocumentTime, Line, LineFields, LineVisibility, SharedLine, SubtitleFormat,
    decode_style, is_space, same_line, style_raw_fields,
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

    let comma_in = |block: &[u8]| block.iter().position(|&b| b == b',');
    if let Some(comma) = comma_in(&block) {
        block.drain(..=comma);
    }

    let mut layer = 0i64;
    match comma_in(&block) {
        Some(0) => {}
        Some(comma) => {
            parse_strtol_prefix(&block[..comma], &mut layer);
            block.drain(..=comma);
        }
        None => parse_strtol_prefix(&block, &mut layer),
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

fn normalize_style_line(style_line: &[u8], ssa: bool) -> Vec<u8> {
    let mut out = b"Style: ".to_vec();
    out.extend_from_slice(&style_raw_fields(&decode_style(style_line, ssa)).join(&b','));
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
        style: b"Default".into(),
        end: hikari_subtitle::TimeField {
            value: DocumentTime::from_microseconds(5_000 * 1_000),
            ..Default::default()
        },
        ..Default::default()
    };

    if ldial.starts_with(b"Dialogue") || ldial.starts_with(b"Comment") {
        let tokens: Vec<&[u8]> = ldial.split(|&b| b == b',').collect();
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
            line.style = tokens[3].into();
            line.actor = legacy::actor_markers(tokens[4], &mut line);
            line.margin_left.value = legacy::atoi(tokens[5]);
            line.margin_right.value = legacy::atoi(tokens[6]);
            line.margin_vertical.value = legacy::atoi(tokens[7]);
            line.effect = trim(tokens[8]).to_vec();
            line.text = ldial
                .splitn(10, |&b| b == b',')
                .nth(9)
                .map(|text| trim(text).to_vec())
                .unwrap_or_default();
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
    to.set_outer_groups(from.outer_groups().to_vec());
    to.margin_left = from.margin_left.clone();
    to.margin_right = from.margin_right.clone();
    to.margin_vertical = from.margin_vertical.clone();
    to.effect = from.effect.clone();
    to.text = from.text.clone();
    to.set_translation(from.translation().to_vec());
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

    let loaded = if srt {
        load_srt(&text)
    } else {
        load_ass(&text)
    };
    let mut document = Document::new(loaded.document);

    let loaded_ids: Vec<_> = document.lines().map(|l| l.id).collect();
    if loaded_ids.len() == dialogues.len() {
        let mut updates = Vec::new();
        for (id, d) in loaded_ids.iter().copied().zip(dialogues.iter()) {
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
        let lines: Vec<_> = dialogues
            .iter()
            .map(|d| SharedLine::new(d.line.clone()))
            .collect();
        match loaded_ids.first() {
            Some(&first) if srt => {
                document.insert_lines_before(first, &lines);
                document.remove_lines_if(|line| !line.inserted);
            }
            _ => {
                document.remove_lines_if(|_| true);
                document.append_lines(&lines);
            }
        }
    }
    document
}
