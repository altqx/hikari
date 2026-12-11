use std::collections::BTreeSet;

use hikari_ass::{ass_line_text, ass_time_text, load_ass};
use hikari_document::{
    Command, CommandRefusal, DocumentSession, SubtitleDocument, group_depth, group_memberships,
};
use hikari_override_tags::{TokenKind, tokenize_bytes};
use hikari_subtitle::{
    Extradata, GroupMarker, Line, LineFields, LineId, LineVisibility, SubtitleFormat,
};

use crate::doc_ext::{edit_line, insert_shared_before, select_all_ids, without_blocks};

pub mod column {
    pub const LAYER: u32 = 1;
    pub const START: u32 = 2;
    pub const END: u32 = 4;
    pub const STYLE: u32 = 8;
    pub const ACTOR: u32 = 16;
    pub const MARGIN_LEFT: u32 = 32;
    pub const MARGIN_RIGHT: u32 = 64;
    pub const MARGIN_VERTICAL: u32 = 128;
    pub const EFFECT: u32 = 256;
    pub const TEXT: u32 = 1024;
    pub const TRANSLATION: u32 = 2048;
    pub const TEXT_WITHOUT_TAGS: u32 = TRANSLATION;
    pub const START_BLOCK: u32 = 4096;
    pub const CLIP: u32 = 8192;
    pub const NAMED_TAGS: u32 = 16384;
    pub const TAGS: u32 = START_BLOCK | CLIP | NAMED_TAGS;
}

#[derive(Debug, Clone, PartialEq)]
pub struct PasteConversion {
    pub style: Vec<u8>,
    pub prefix: Vec<u8>,
    pub fps: f32,
}

impl Default for PasteConversion {
    fn default() -> Self {
        Self {
            style: b"Default".to_vec(),
            prefix: Vec::new(),
            fps: 23.976,
        }
    }
}

pub fn translation_mode(session: &DocumentSession) -> bool {
    session.document().script_info(b"TLMode") == Some(b"Yes")
}

fn escaped_extradata(c: u8) -> bool {
    c <= 0x1f || matches!(c, b'#' | b',' | b':' | b'|')
}

fn inline_encode(input: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(input.len());
    for &c in input {
        if escaped_extradata(c) {
            out.extend_from_slice(&[b'#', HEX[usize::from(c >> 4)], HEX[usize::from(c & 0xf)]]);
        } else {
            out.push(c);
        }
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

fn inline_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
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

pub fn extradata_clipboard(rows: &[Vec<Extradata>]) -> Vec<u8> {
    let mut out = Vec::new();
    for row in rows {
        for (i, entry) in row.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            out.extend_from_slice(&inline_encode(&entry.key));
            out.push(b':');
            out.extend_from_slice(&inline_encode(&entry.value));
        }
        out.push(b'\n');
    }
    out
}

pub fn parse_extradata_clipboard(mut text: &[u8]) -> Vec<Vec<Extradata>> {
    let mut rows = Vec::new();
    while !text.is_empty() {
        let end = memchr::memchr(b'\n', text).unwrap_or(text.len());
        let mut pairs = &text[..end];
        let mut row = Vec::new();
        while !pairs.is_empty() {
            let comma = memchr::memchr(b',', pairs).unwrap_or(pairs.len());
            let pair = &pairs[..comma];
            let Some(colon) = memchr::memchr(b':', pair) else {
                return Vec::new();
            };
            row.push(Extradata {
                key: inline_decode(&pair[..colon]),
                value: inline_decode(&pair[colon + 1..]),
            });
            pairs = if comma < pairs.len() {
                &pairs[comma + 1..]
            } else {
                b""
            };
        }
        rows.push(row);
        text = if end < text.len() {
            &text[end + 1..]
        } else {
            b""
        };
    }
    rows
}

fn start_block_end(text: &[u8]) -> Option<usize> {
    if text.first() != Some(&b'{') {
        return None;
    }
    memchr::memchr(b'}', &text[1..]).map(|rel| rel + 1)
}

pub fn start_block(text: &[u8]) -> Vec<u8> {
    match start_block_end(text) {
        Some(close) => text[..=close].to_vec(),
        None => Vec::new(),
    }
}

pub fn with_start_block(text: &[u8], block: &[u8]) -> Vec<u8> {
    let tail = match start_block_end(text) {
        Some(close) => &text[close + 1..],
        None => text,
    };
    let mut out = Vec::with_capacity(block.len() + tail.len());
    out.extend_from_slice(block);
    out.extend_from_slice(tail);
    out
}

fn find_start_tag_span(text: &[u8], name: &[u8]) -> Option<(usize, usize)> {
    let close = start_block_end(text)?;
    let tokens = tokenize_bytes(&text[..=close]);
    let mut found = None;
    for tok in tokens {
        if let TokenKind::Tag { name_span, .. } = tok.kind
            && name_span.as_bytes(&text[..=close]) == name
        {
            found = Some((tok.span.start, tok.span.end));
        }
    }
    found
}

pub fn start_tag(text: &[u8], name: &[u8]) -> Vec<u8> {
    match find_start_tag_span(text, name) {
        Some((start, end)) => text[start..end].to_vec(),
        None => Vec::new(),
    }
}

pub fn with_start_tag(text: &[u8], name: &[u8], tag: &[u8]) -> Vec<u8> {
    if let Some((start, end)) = find_start_tag_span(text, name) {
        let mut out = Vec::with_capacity(text.len() + tag.len());
        out.extend_from_slice(&text[..start]);
        out.extend_from_slice(tag);
        out.extend_from_slice(&text[end..]);
        return out;
    }
    if let Some(close) = start_block_end(text) {
        let mut out = Vec::with_capacity(text.len() + tag.len());
        out.extend_from_slice(&text[..close]);
        out.extend_from_slice(tag);
        out.extend_from_slice(&text[close..]);
        return out;
    }
    let mut out = Vec::with_capacity(text.len() + tag.len() + 2);
    out.push(b'{');
    out.extend_from_slice(tag);
    out.push(b'}');
    out.extend_from_slice(text);
    out
}

fn copies_tags(columns: u32) -> bool {
    (columns & column::TAGS) != 0 && (columns & (column::TEXT | column::TRANSLATION)) == 0
}

fn copied_tags(text: &[u8], columns: u32, tag_names: &[Vec<u8>]) -> Vec<u8> {
    if columns & column::START_BLOCK != 0 {
        let block = start_block(text);
        return if block.is_empty() {
            b"{}".to_vec()
        } else {
            block
        };
    }
    let mut tags = Vec::new();
    if columns & column::CLIP != 0 {
        let mut clip = start_tag(text, b"clip");
        if clip.is_empty() {
            clip = start_tag(text, b"iclip");
        }
        tags.extend_from_slice(&clip);
    }
    if columns & column::NAMED_TAGS != 0 {
        for name in tag_names {
            tags.extend_from_slice(&start_tag(text, name));
        }
    }
    let mut out = Vec::with_capacity(tags.len() + 2);
    out.push(b'{');
    out.extend_from_slice(&tags);
    out.push(b'}');
    out
}

fn pasted_tags(text: &[u8], pasted: &[u8], columns: u32, tag_names: &[Vec<u8>]) -> Vec<u8> {
    if columns & column::START_BLOCK != 0 {
        let block = start_block(pasted);
        let replacement = if block.as_slice() == b"{}" {
            b"".as_slice()
        } else {
            block.as_slice()
        };
        return with_start_block(text, replacement);
    }
    let mut out = text.to_vec();
    if columns & column::CLIP != 0 {
        for name in [b"clip".as_slice(), b"iclip".as_slice()] {
            let clip = start_tag(pasted, name);
            if !clip.is_empty() {
                let other = if name == b"clip" {
                    b"iclip".as_slice()
                } else {
                    b"clip".as_slice()
                };
                if !start_tag(&out, other).is_empty() {
                    out = with_start_tag(&out, other, &clip);
                } else {
                    out = with_start_tag(&out, name, &clip);
                }
                break;
            }
        }
    }
    if columns & column::NAMED_TAGS != 0 {
        for name in tag_names {
            let tag = start_tag(pasted, name);
            if !tag.is_empty() {
                out = with_start_tag(&out, name, &tag);
            }
        }
    }
    out
}

pub fn clipboard_rows(
    document: &SubtitleDocument,
    ids: &[LineId],
    tl_mode: bool,
    _number_srt_cues: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    for &id in ids {
        let Some(line) = document.line(id) else {
            continue;
        };
        let mut view = line.view();
        if tl_mode && !line.translation.is_empty() {
            view.text = &line.translation;
        }
        ass_line_text(line, &view, b"", &mut out);
        out.extend_from_slice(b"\r\n");
    }
    out
}

pub fn clipboard_columns(
    document: &SubtitleDocument,
    ids: &[LineId],
    columns: u32,
    tl_mode: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    for &id in ids {
        let Some(line) = document.line(id) else {
            continue;
        };
        let mut fields: Vec<Vec<u8>> = Vec::new();
        if columns & column::LAYER != 0 {
            fields.push(line.layer.value.to_string().into_bytes());
        }
        if columns & column::START != 0 {
            fields.push(ass_time_text(line.start.value.microseconds() / 1_000).into_bytes());
        }
        if columns & column::END != 0 {
            fields.push(ass_time_text(line.end.value.microseconds() / 1_000).into_bytes());
        }
        if columns & column::STYLE != 0 {
            fields.push(line.style.clone());
        }
        if columns & column::ACTOR != 0 {
            fields.push(line.actor.clone());
        }
        if columns & column::MARGIN_LEFT != 0 {
            fields.push(line.margin_left.value.to_string().into_bytes());
        }
        if columns & column::MARGIN_RIGHT != 0 {
            fields.push(line.margin_right.value.to_string().into_bytes());
        }
        if columns & column::MARGIN_VERTICAL != 0 {
            fields.push(line.margin_vertical.value.to_string().into_bytes());
        }
        if columns & column::EFFECT != 0 {
            fields.push(line.effect.clone());
        }
        let active_text = if tl_mode && !line.translation.is_empty() {
            &line.translation
        } else {
            &line.text
        };
        if columns & column::TEXT != 0 {
            fields.push(active_text.clone());
        }
        if columns & column::TEXT_WITHOUT_TAGS != 0 {
            fields.push(without_blocks(active_text));
        }
        for (idx, field) in fields.iter().enumerate() {
            if idx > 0 {
                out.push(b',');
            }
            out.extend_from_slice(field);
        }
        out.extend_from_slice(b"\r\n");
    }
    out
}

fn is_ass_event_line(raw: &[u8]) -> bool {
    raw.starts_with(b"Dialogue:") || raw.starts_with(b"Comment:")
}

pub fn parse_clipboard_rows(
    text: &[u8],
    _format: SubtitleFormat,
    conversion: &PasteConversion,
    into_translation: bool,
) -> Vec<Line> {
    let mut out = Vec::new();
    for raw_line in text.split(|&b| b == b'\n') {
        let trimmed = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if trimmed.is_empty() {
            continue;
        }
        if is_ass_event_line(trimmed) {
            let mut script = Vec::with_capacity(trimmed.len() + 16);
            script.extend_from_slice(b"[Events]\n");
            script.extend_from_slice(trimmed);
            script.push(b'\n');
            let loaded = load_ass(&script);
            let doc = SubtitleDocument::new(loaded.document);
            if let Some(parsed) = doc.lines().next() {
                let mut line = (**parsed).clone();
                if into_translation && line.translation.is_empty() {
                    line.translation = line.text.clone();
                }
                out.push(line);
                continue;
            }
        }
        let mut line = Line {
            style: conversion.style.clone(),
            ..Line::default()
        };
        if into_translation {
            line.translation = trimmed.to_vec();
        } else {
            let mut full = conversion.prefix.clone();
            full.extend_from_slice(trimmed);
            line.text = full;
        }
        out.push(line);
    }
    out
}

fn shown_selected(
    session: &DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Vec<LineId> {
    session
        .document()
        .lines()
        .filter(|l| session.selection().selected.contains(&l.id) && visible.is_none_or(|f| f(l.id)))
        .map(|l| l.id)
        .collect()
}

pub fn copy_rows(session: &DocumentSession) -> Vec<u8> {
    let ids: Vec<LineId> = session
        .document()
        .lines()
        .filter(|l| session.selection().selected.contains(&l.id))
        .map(|l| l.id)
        .collect();
    clipboard_rows(session.document(), &ids, translation_mode(session), true)
}

pub fn copy_rows_extradata(session: &DocumentSession) -> Vec<u8> {
    let mut rows = Vec::new();
    let mut any = false;
    for line in session.document().lines() {
        if session.selection().selected.contains(&line.id) {
            any = any || !line.extra.is_empty();
            rows.push(line.extra.clone());
        }
    }
    if any {
        extradata_clipboard(&rows)
    } else {
        Vec::new()
    }
}

pub fn copy_columns(session: &DocumentSession, columns: u32, tag_names: &[Vec<u8>]) -> Vec<u8> {
    let ids: Vec<LineId> = session
        .document()
        .lines()
        .filter(|l| session.selection().selected.contains(&l.id))
        .map(|l| l.id)
        .collect();
    let tl = translation_mode(session);
    if !copies_tags(columns) {
        return clipboard_columns(session.document(), &ids, columns & !column::TAGS, tl);
    }
    let mut tagged = session.document().clone();
    for &id in &ids {
        edit_line(&mut tagged, id, |l| {
            let target = if tl && !l.translation.is_empty() {
                &mut l.translation
            } else {
                &mut l.text
            };
            *target = copied_tags(target, columns, tag_names);
        });
    }
    clipboard_columns(&tagged, &ids, (columns & !column::TAGS) | column::TEXT, tl)
}

pub fn paste_rows(
    session: &mut DocumentSession,
    text: &[u8],
    visible: Option<&dyn Fn(LineId) -> bool>,
    conversion: &PasteConversion,
    extradata: &[u8],
) -> Result<(), CommandRefusal> {
    let selected = shown_selected(session, visible);
    let Some(&first_selected) = selected.first() else {
        return Err(CommandRefusal::Invalid);
    };
    let mut pasted =
        parse_clipboard_rows(text, session.document().parts().format, conversion, false);
    if pasted.is_empty() {
        return Ok(());
    }
    let extras = parse_extradata_clipboard(extradata);
    if extras.len() == pasted.len() {
        for (line, extra) in pasted.iter_mut().zip(extras) {
            line.extra = extra;
        }
    }
    let after = session
        .document()
        .line(first_selected)
        .ok_or(CommandRefusal::Invalid)?;
    let context = group_memberships(after);
    let base = pasted.iter().map(group_depth).min().unwrap_or(0);
    let visibility = after.visibility;
    for line in &mut pasted {
        if !context.empty_or_base(base) {
            let own = group_memberships(line);
            let mut markers = context.clone();
            if base <= own.len() {
                markers.extend_from_slice(&own[base..]);
            }
            let desc = line.group == GroupMarker::Description;
            line.set_group_markers(markers, desc);
        }
        if visibility != LineVisibility::Visible {
            line.visibility = visibility;
        }
    }

    let mut added = Vec::with_capacity(pasted.len());
    session.run(Command::new(
        b"Pasting lines",
        session.revision(),
        [first_selected].into_iter().collect(),
        true,
        |doc| {
            added.clear();
            for line in &pasted {
                let Some(id) = insert_shared_before(doc, first_selected, line.clone()) else {
                    return false;
                };
                added.push(id);
            }
            true
        },
    ))?;
    session.set_selection(select_all_ids(&added));
    Ok(())
}

trait GroupContextExt {
    fn empty_or_base(&self, base: usize) -> bool;
}

impl GroupContextExt for Vec<GroupMarker> {
    fn empty_or_base(&self, base: usize) -> bool {
        self.is_empty() && base == 0
    }
}

pub fn paste_columns(
    session: &mut DocumentSession,
    text: &[u8],
    mut columns: u32,
    visible: Option<&dyn Fn(LineId) -> bool>,
    conversion: &PasteConversion,
    tag_names: &[Vec<u8>],
) -> Result<(), CommandRefusal> {
    let tags = if copies_tags(columns) {
        columns & column::TAGS
    } else {
        0
    };
    let tl = translation_mode(session);
    columns &= !column::TAGS;
    let selected = shown_selected(session, visible);
    let Some(&first_selected) = selected.first() else {
        return Err(CommandRefusal::Invalid);
    };
    let pasted = parse_clipboard_rows(
        text,
        session.document().parts().format,
        conversion,
        (columns & column::TRANSLATION) != 0,
    );
    let count = pasted.len().min(selected.len());
    if count > 0 {
        let touches: BTreeSet<LineId> = selected[..count].iter().copied().collect();
        session.run(Command::new(
            b"Pasting columns",
            session.revision(),
            touches,
            true,
            |doc| {
                for i in 0..count {
                    let id = selected[i];
                    let from = &pasted[i];
                    if !edit_line(doc, id, |l| {
                        if tags != 0 {
                            let target = if tl && !l.translation.is_empty() {
                                &mut l.translation
                            } else {
                                &mut l.text
                            };
                            *target = pasted_tags(target, &from.text, tags, tag_names);
                        }
                        if columns & column::LAYER != 0 {
                            l.layer.value = from.layer.value;
                        }
                        if columns & column::START != 0 {
                            l.start.value = from.start.value;
                            l.start_frame = from.start_frame;
                        }
                        if columns & column::END != 0 {
                            l.end.value = from.end.value;
                            l.end_frame = from.end_frame;
                        }
                        if columns & column::STYLE != 0 {
                            l.style = from.style.clone();
                        }
                        if columns & column::ACTOR != 0 {
                            l.actor = from.actor.clone();
                        }
                        if columns & column::MARGIN_LEFT != 0 {
                            l.margin_left.value = from.margin_left.value;
                        }
                        if columns & column::MARGIN_RIGHT != 0 {
                            l.margin_right.value = from.margin_right.value;
                        }
                        if columns & column::MARGIN_VERTICAL != 0 {
                            l.margin_vertical.value = from.margin_vertical.value;
                        }
                        if columns & column::EFFECT != 0 {
                            l.effect = from.effect.clone();
                        }
                        if columns & column::TEXT != 0 {
                            l.text = from.text.clone();
                        }
                        if columns & column::TRANSLATION != 0 {
                            l.translation = from.translation.clone();
                        }
                    }) {
                        return false;
                    }
                }
                true
            },
        ))?;
    }
    let mut selection = session.selection().clone();
    selection.active = Some(first_selected);
    session.set_selection(selection);
    Ok(())
}
