use std::collections::BTreeSet;

use hikari_document::{Command, CommandRefusal, DocumentSession, Selection};
use hikari_override_tags::Colour;
use hikari_subtitle::{Line, LineId};
use unicode_segmentation::UnicodeSegmentation;

use crate::animation::{
    BakeFrame, Resolution, RetimeWindow, StyleValues, bake_animations, decode_styles,
    drop_redundant, merge_blocks, retime_animations, script_resolution, stamp_script_resolution,
};
use crate::doc_ext::{edit_line, insert_copy_after, ms, ms_of, zero_it};
use crate::timebase::LegacyTimebase;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameAnimations {
    Keep,
    Bake,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitUnit {
    Frames,
    Seconds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitTimes {
    Estimate,
    Keep,
    Video,
    /// At the time given for the video, whatever frame it is in, between two syllables of a `.hss` karaoke block.
    AtSyllable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitText {
    Characters,
    Words,
    Wraps,
    TagBlocks,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorSplit {
    pub first: Vec<u8>,
    pub second: Vec<u8>,
    pub first_characters: usize,
    pub second_characters: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextExtents {
    pub width: f64,
    pub height: f64,
}

/// Port for measuring styled subtitle text in ASS units (implemented by L1/L2 font shaping or test mocks).
pub trait TextMeasurePort {
    fn measure(&mut self, style_fields: &[String], text: &str) -> Option<TextExtents>;
}

pub type WordSegments<'a> = &'a dyn Fn(&[u16]) -> Vec<(usize, bool)>;

pub fn default_word_segments(utf16: &[u16]) -> Vec<(usize, bool)> {
    let text = String::from_utf16_lossy(utf16);
    let mut out = Vec::new();
    let mut pos = 0usize;
    for seg in text.split_word_bounds() {
        let len = seg.encode_utf16().count();
        pos += len;
        let is_word = seg.chars().any(char::is_alphanumeric);
        out.push((pos, is_word));
    }
    out
}

pub fn append_float_text(out: &mut Vec<u8>, value: f32) {
    let formatted = format!("{:5.3}", f64::from(value));
    let trimmed = formatted.trim_start();
    let trimmed = if trimmed.contains('.') {
        trimmed.trim_end_matches('0').trim_end_matches('.')
    } else {
        trimmed
    };
    out.extend_from_slice(trimmed.as_bytes());
}

pub fn float_text(value: f32) -> Vec<u8> {
    let mut out = Vec::new();
    append_float_text(&mut out, value);
    out
}

pub fn move_to_pos(text: &[u8], line_start_ms: i64, line_end_ms: i64, at_ms: i32) -> Vec<u8> {
    let mut at: Option<usize> = None;
    let mut is_move = false;
    let mut in_block = false;
    for (i, &b) in text.iter().enumerate() {
        if b == b'{' {
            in_block = true;
        } else if b == b'}' {
            in_block = false;
        } else if in_block && b == b'\\' {
            if text[i + 1..].starts_with(b"move(") {
                at = Some(i);
                is_move = true;
                break;
            }
            if text[i + 1..].starts_with(b"pos(") {
                at = Some(i);
                break;
            }
        }
    }
    let Some(at) = at else {
        return text.to_vec();
    };
    let Some(open_rel) = memchr::memchr(b'(', &text[at..]) else {
        return text.to_vec();
    };
    let Some(close_rel) = memchr::memchr(b')', &text[at..]) else {
        return text.to_vec();
    };
    if !is_move {
        return text.to_vec();
    }
    let open = at + open_rel;
    let close = at + close_rel;
    let raw_vals = std::str::from_utf8(&text[open + 1..close]).unwrap_or("");
    let mut v = [0.0f64; 6];
    for (idx, part) in raw_vals.split(',').take(6).enumerate() {
        v[idx] = part.trim().parse::<f64>().unwrap_or(0.0);
    }
    let mut t1 = v[4] as f32;
    let mut t2 = v[5] as f32;
    if t1 == 0.0 && t2 == 0.0 {
        t1 = line_start_ms as f32;
        t2 = line_end_ms as f32;
    } else {
        t1 += line_start_ms as f32;
        t2 += line_start_ms as f32;
    }
    let mut x = v[0] as f32;
    let mut y = v[1] as f32;
    let ms_f = at_ms as f32;
    if ms_f < t1 {
    } else if ms_f > t2 {
        x = v[2] as f32;
        y = v[3] as f32;
    } else {
        let progress = (ms_f - t1) / (t2 - t1);
        x -= (x - v[2] as f32) * progress;
        y -= (y - v[3] as f32) * progress;
    }
    let mut out = Vec::with_capacity(text.len());
    out.extend_from_slice(&text[..at]);
    out.extend_from_slice(b"\\pos(");
    append_float_text(&mut out, x);
    out.push(b',');
    append_float_text(&mut out, y);
    out.push(b')');
    out.extend_from_slice(&text[close + 1..]);
    out
}

fn style_for<'a>(styles: &'a [StyleValues], name: &[u8]) -> Option<&'a StyleValues> {
    styles
        .iter()
        .find(|s| s.name.as_slice() == name)
        .or_else(|| styles.iter().find(|s| s.name.as_slice() == b"Default"))
        .or_else(|| styles.first())
}

fn shown_selected(
    session: &DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Vec<Line> {
    session
        .document()
        .lines()
        .filter(|l| {
            session.selection().selected.contains(&l.id)
                && l.visibility != hikari_subtitle::LineVisibility::Hidden
                && visible.is_none_or(|f| f(l.id))
        })
        .map(|l| (**l).clone())
        .collect()
}

pub fn split_at_video_time(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    video_ms: i64,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let selected = shown_selected(session, visible);
    if selected.len() != 1 || timebase.empty() {
        return Err(CommandRefusal::Invalid);
    }
    let cut = zero_it(i64::from(
        timebase.end_time_for(timebase.frame_at(video_ms as i32)),
    ));
    let id = selected[0].id;
    let mut copy = selected[0].clone();
    copy.start.value = ms(cut);
    session.run(Command::new(
        b"Splitting lines",
        session.revision(),
        [id].into_iter().collect(),
        true,
        move |doc| {
            if !edit_line(doc, id, |l| l.end.value = ms(cut)) {
                return false;
            }
            insert_copy_after(doc, id, copy).is_some()
        },
    ))
}

pub fn line_frames(
    line: &Line,
    timebase: &LegacyTimebase,
    styles: &[StyleValues],
    resolution: Resolution,
) -> Vec<Line> {
    let start_ms = ms_of(line.start.value) as i32;
    let end_ms = ms_of(line.end.value) as i32;
    let style = style_for(styles, &line.style);
    let mut out = Vec::new();
    let first = timebase.frame_at(start_ms);
    let last = timebase.frame_at(end_ms);
    for j in first..last {
        let mut part = line.clone();
        part.text = match style {
            Some(st) => bake_animations(
                &line.text,
                st,
                styles,
                BakeFrame {
                    now: f64::from(timebase.ms_at(j) - start_ms),
                    duration: f64::from(end_ms - start_ms),
                    play_res_x: resolution.width,
                    play_res_y: resolution.height,
                },
            ),
            None => move_to_pos(
                &line.text,
                i64::from(start_ms),
                i64::from(end_ms),
                timebase.ms_at(j),
            ),
        };
        part.start.value = ms(zero_it(i64::from(timebase.start_time_for(j))));
        part.end.value = ms(zero_it(i64::from(timebase.end_time_for(j))));
        out.push(part);
    }
    out
}

pub fn split_into_frames(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    animations: FrameAnimations,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    if !timebase.exact() {
        return Err(CommandRefusal::Invalid);
    }
    let selected = shown_selected(session, visible);
    if selected.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let styles = if animations == FrameAnimations::Bake {
        decode_styles(session.document())
    } else {
        Vec::new()
    };
    let resolution = script_resolution(session.document());
    let mut plans: Vec<(LineId, Vec<Line>)> = Vec::new();
    for line in &selected {
        let frames = line_frames(line, timebase, &styles, resolution);
        if !frames.is_empty() {
            plans.push((line.id, frames));
        }
    }
    if plans.is_empty() {
        return Ok(());
    }
    let touches: BTreeSet<LineId> = plans.iter().map(|(id, _)| *id).collect();
    session.run(Command::new(
        b"Splitting lines",
        session.revision(),
        touches,
        true,
        move |doc| {
            let res = script_resolution(doc);
            stamp_script_resolution(doc, res);
            for (id, frames) in plans {
                let first = &frames[0];
                if !edit_line(doc, id, |l| {
                    l.text = first.text.clone();
                    l.start.value = first.start.value;
                    l.end.value = first.end.value;
                }) {
                    return false;
                }
                let mut prev = id;
                for frame in frames.into_iter().skip(1) {
                    let Some(added) = insert_copy_after(doc, prev, frame) else {
                        return false;
                    };
                    prev = added;
                }
            }
            true
        },
    ))
}

pub fn line_pieces(
    line: &Line,
    timebase: &LegacyTimebase,
    count: i32,
    unit: SplitUnit,
) -> Vec<Line> {
    let start_ms = ms_of(line.start.value) as i32;
    let end_ms = ms_of(line.end.value) as i32;
    if count < 1 || end_ms <= start_ms || (unit == SplitUnit::Frames && timebase.empty()) {
        return vec![line.clone()];
    }
    let mut cuts: Vec<i32> = Vec::new();
    let mut push_cut = |t: i32| {
        let floor = cuts.last().copied().unwrap_or(start_ms);
        if t > floor && t < end_ms {
            cuts.push(t);
        }
    };
    if unit == SplitUnit::Frames {
        let mut f = timebase.frame_at(start_ms) + count;
        let last = timebase.frame_at(end_ms);
        while f < last {
            push_cut(zero_it(i64::from(timebase.start_time_for(f))) as i32);
            f += count;
        }
    } else {
        let step = i64::from(count) * 1000;
        let mut at = i64::from(start_ms) + step;
        while at < i64::from(end_ms) {
            let t = at as i32;
            if timebase.empty() {
                push_cut(zero_it(i64::from(t)) as i32);
            } else {
                let f = timebase.frame_at(t);
                if f < timebase.frame_at(end_ms) {
                    push_cut(zero_it(i64::from(timebase.start_time_for(f))) as i32);
                }
            }
            at += step;
        }
    }
    if cuts.is_empty() {
        return vec![line.clone()];
    }
    cuts.push(end_ms);
    let line_duration = f64::from(end_ms - start_ms);
    let mut out = Vec::with_capacity(cuts.len());
    let mut from = start_ms;
    for (k, &to) in cuts.iter().enumerate() {
        let mut piece = line.clone();
        if k > 0 {
            piece.start.value = ms(i64::from(from));
        }
        if k + 1 < cuts.len() {
            piece.end.value = ms(i64::from(to));
        }
        let window = RetimeWindow {
            offset: f64::from(from - start_ms),
            duration: f64::from(to - from),
            line_duration,
        };
        piece.text = retime_animations(&line.text, window);
        if !line.translation().is_empty() {
            piece.set_translation(retime_animations(line.translation(), window));
        }
        out.push(piece);
        from = to;
    }
    out
}

pub fn split_every(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    count: i32,
    unit: SplitUnit,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    if count < 1 || (unit == SplitUnit::Frames && timebase.empty()) {
        return Err(CommandRefusal::Invalid);
    }
    let selected = shown_selected(session, visible);
    if selected.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let mut plans = Vec::new();
    let mut touches = BTreeSet::new();
    for line in &selected {
        let pieces = line_pieces(line, timebase, count, unit);
        if pieces.len() > 1 {
            touches.insert(line.id);
            plans.push((line.id, pieces));
        }
    }
    if plans.is_empty() {
        return Ok(());
    }
    session.run(Command::new(
        b"Splitting lines",
        session.revision(),
        touches,
        true,
        move |doc| {
            for (id, pieces) in plans {
                let first = pieces[0].clone();
                if !edit_line(doc, id, |l| *l = first) {
                    return false;
                }
                let mut prev = id;
                for piece in pieces.into_iter().skip(1) {
                    let Some(added) = insert_copy_after(doc, prev, piece) else {
                        return false;
                    };
                    prev = added;
                }
            }
            true
        },
    ))
}

fn to_u16(bytes: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(bytes).encode_utf16().collect()
}

fn from_u16(units: &[u16]) -> Vec<u8> {
    String::from_utf16_lossy(units).into_bytes()
}

fn from_u16_str(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn is_space16(c: u16) -> bool {
    matches!(
        c,
        0x0020 | 0x0009 | 0x000A | 0x000D | 0x000B | 0x000C | 0x3000 | 0x00A0
    )
}

fn grapheme_end_u16(units: &[u16], start: usize) -> usize {
    if start >= units.len() {
        return units.len();
    }
    let tail = String::from_utf16_lossy(&units[start..]);
    let first_len = tail
        .graphemes(true)
        .next()
        .map_or(1, |g| g.encode_utf16().count());
    (start + first_len).min(units.len())
}

const CLUSTER_BREAK: u16 = 0x2028;

pub fn legacy_split_by_char(txt: &[u16], add_spaces: bool) -> Vec<Vec<u16>> {
    let mut visible_text = Vec::new();
    let mut visible_at = Vec::new();
    let mut in_brackets = false;
    let mut i = 0usize;
    while i < txt.len() {
        let ch = txt[i];
        if !in_brackets
            && ch == u16::from(b'\\')
            && i + 1 < txt.len()
            && (txt[i + 1] == u16::from(b'N') || txt[i + 1] == u16::from(b'n'))
        {
            visible_text.push(CLUSTER_BREAK);
            visible_at.push(i);
            i += 2;
            continue;
        } else if ch == u16::from(b'{') {
            in_brackets = true;
        } else if ch == u16::from(b'}') {
            in_brackets = false;
        } else if !in_brackets {
            visible_text.push(ch);
            visible_at.push(i);
        }
        i += 1;
    }

    let mut out = Vec::new();
    let mut shown = 0usize;
    let mut in_brackets = false;
    let mut char_with_tags = Vec::new();
    let mut idx = 0usize;
    while idx < txt.len() {
        let ch = txt[idx];
        if idx + 1 == txt.len() {
            char_with_tags.push(ch);
            out.push(char_with_tags);
            break;
        }
        if !in_brackets && ch == u16::from(b'\\') {
            let nch = txt[idx + 1];
            if nch == u16::from(b'N') || nch == u16::from(b'n') {
                out.push(vec![u16::from(b'\\'), u16::from(b'N')]);
                idx += 2;
                continue;
            }
        }
        char_with_tags.push(ch);
        if ch == u16::from(b'{') {
            in_brackets = true;
        } else if ch == u16::from(b'}') {
            in_brackets = false;
        } else if !in_brackets {
            if !add_spaces
                && matches!(
                    ch,
                    x if x == u16::from(b' ')
                        || x == u16::from(b'\t')
                        || x == u16::from(b'\n')
                        || x == u16::from(b'\r')
                )
            {
                char_with_tags.clear();
                idx += 1;
                continue;
            }
            while shown < visible_at.len() && visible_at[shown] != idx {
                shown += 1;
            }
            if shown < visible_at.len() {
                let end_vis = grapheme_end_u16(&visible_text, shown);
                let last = visible_at[end_vis - 1];
                if last > idx {
                    char_with_tags.extend_from_slice(&txt[idx + 1..=last]);
                    idx = last;
                }
            }
            out.push(std::mem::take(&mut char_with_tags));
        }
        idx += 1;
    }
    out
}

fn split_words_chunk(
    out: &mut Vec<Vec<u16>>,
    words_text: &[u16],
    offset: usize,
    text: &[u16],
    words: WordSegments<'_>,
) {
    let mut cur_word_pos = 0usize;
    let mut word_offset = offset;
    let mut start = 0usize;
    let mut block = false;
    for (end, is_word) in words(words_text) {
        let word = &words_text[start..end.min(words_text.len())];
        start = end;
        let word_len = word.len();
        if word_len == 0 {
            continue;
        }
        if is_word {
            cur_word_pos += word_len;
        } else if word[0] == u16::from(b'{') {
            block = true;
            cur_word_pos += word_len;
        } else if word[0] == u16::from(b'}') {
            block = false;
            cur_word_pos += word_len;
        } else if !block && is_space16(word[0]) {
            if cur_word_pos > 0 {
                out.push(text[word_offset..word_offset + cur_word_pos].to_vec());
                word_offset += cur_word_pos;
                cur_word_pos = 0;
            }
            out.push(text[word_offset..word_offset + word_len].to_vec());
            word_offset += word_len;
        } else {
            cur_word_pos += word_len;
        }
    }
    if cur_word_pos > 0 && word_offset < text.len() {
        let end = (word_offset + cur_word_pos).min(text.len());
        out.push(text[word_offset..end].to_vec());
    }
}

pub fn legacy_split_by_word(txt: &[u16], words: WordSegments<'_>) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    let mut words_text = Vec::new();
    let mut i = 0usize;
    let offset = 0usize;
    while i < txt.len() {
        let ch = txt[i];
        if i + 1 == txt.len() {
            words_text.push(ch);
            split_words_chunk(&mut out, &words_text, offset, txt, words);
            break;
        }
        if ch == u16::from(b'\\')
            && (txt[i + 1] == u16::from(b'N') || txt[i + 1] == u16::from(b'n'))
        {
            split_words_chunk(&mut out, &words_text, offset, txt, words);
            words_text.clear();
            out.push(vec![u16::from(b'\\'), u16::from(b'N')]);
            i += 2;
            continue;
        }
        words_text.push(ch);
        i += 1;
    }
    out
}

pub fn legacy_split_by_wrap(txt: &[u16]) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    let mut in_brackets = false;
    let mut wrap = Vec::new();
    let mut i = 0usize;
    while i < txt.len() {
        let ch = txt[i];
        if i + 1 == txt.len() {
            wrap.push(ch);
            out.push(wrap);
            break;
        }
        if !in_brackets
            && ch == u16::from(b'\\')
            && (txt[i + 1] == u16::from(b'N') || txt[i + 1] == u16::from(b'n'))
        {
            out.push(std::mem::take(&mut wrap));
            i += 2;
            continue;
        }
        wrap.push(ch);
        if ch == u16::from(b'{') {
            in_brackets = true;
        } else if ch == u16::from(b'}') {
            in_brackets = false;
        }
        i += 1;
    }
    out
}

pub fn legacy_split_by_tag_blocks(txt: &[u16]) -> Vec<Vec<u16>> {
    let mut out: Vec<Vec<u16>> = Vec::new();
    let mut piece = Vec::new();
    let mut has_text = false;
    let mut i = 0usize;
    while i < txt.len() {
        if txt[i] != u16::from(b'{') {
            piece.push(txt[i]);
            has_text = true;
            i += 1;
            continue;
        }
        let close = txt[i..]
            .iter()
            .position(|&c| c == u16::from(b'}'))
            .map(|rel| i + rel + 1)
            .unwrap_or(txt.len());
        if has_text {
            out.push(std::mem::take(&mut piece));
            has_text = false;
        }
        piece.extend_from_slice(&txt[i..close]);
        i = close;
    }
    if !has_text && let Some(last) = out.last_mut() {
        last.extend_from_slice(&piece);
    } else if !piece.is_empty() {
        out.push(piece);
    }
    out
}

const SF_FONTNAME: usize = 1;
const SF_FONTSIZE: usize = 2;
const SF_BOLD: usize = 7;
const SF_ITALIC: usize = 8;
const SF_SCALEX: usize = 11;
const SF_SCALEY: usize = 12;
const SF_SPACING: usize = 13;
const SF_ANGLE: usize = 14;
const SF_ALIGNMENT: usize = 18;
const SF_MARGIN_L: usize = 19;
const SF_MARGIN_R: usize = 20;
const SF_MARGIN_V: usize = 21;

fn style_fields_of(v: &StyleValues) -> Vec<String> {
    let col = |c: Colour| format!("&H{:02X}{:02X}{:02X}{:02X}", c.a, c.b, c.g, c.r);
    let s = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    vec![
        s(&v.name),
        s(&v.fontname),
        s(&v.fontsize),
        col(v.primary),
        col(v.secondary),
        col(v.outline),
        col(v.back),
        if v.bold { "-1" } else { "0" }.to_owned(),
        if v.italic { "-1" } else { "0" }.to_owned(),
        if v.underline { "-1" } else { "0" }.to_owned(),
        if v.strike_out { "-1" } else { "0" }.to_owned(),
        s(&v.scale_x),
        s(&v.scale_y),
        s(&v.spacing),
        s(&v.angle),
        v.border_style.to_string(),
        s(&v.outline_width),
        s(&v.shadow),
        s(&v.alignment),
        s(&v.margin_left),
        s(&v.margin_right),
        s(&v.margin_vertical),
        s(&v.encoding),
    ]
}

struct SimpleTag {
    name: String,
    value: String,
}

fn parse_named_tags(txt: &[u16], names: &[&str], include_plain: bool) -> Vec<SimpleTag> {
    let mut out = Vec::new();
    let len = txt.len();
    if len == 0 {
        return out;
    }
    let mut pos = 0usize;
    let mut plain_start = 0usize;
    let mut tags_block = false;
    let mut drawing = false;
    while pos < len {
        let ch = txt[pos];
        if ch == u16::from(b'}') {
            tags_block = false;
            plain_start = pos + 1;
        } else if ch == u16::from(b'{') || pos + 1 >= len {
            tags_block = true;
            if pos + 1 >= len && ch != u16::from(b'{') {
                pos += 1;
            }
            if (include_plain || drawing) && plain_start < pos {
                out.push(SimpleTag {
                    name: if drawing { "pvector" } else { "plain" }.to_owned(),
                    value: from_u16_str(&txt[plain_start..pos]),
                });
            }
        } else if tags_block && ch == u16::from(b'\\') {
            pos += 1;
            let slash = txt[pos..]
                .iter()
                .position(|&c| c == u16::from(b'\\'))
                .map(|r| pos + r);
            let bracket = txt[pos..]
                .iter()
                .position(|&c| c == u16::from(b'}'))
                .map(|r| pos + r);
            let tag_end = match (slash, bracket) {
                (None, None) => len,
                (Some(s), None) => s,
                (None, Some(b)) => b,
                (Some(s), Some(b)) => s.min(b),
            };
            let mut tag = from_u16_str(&txt[pos..tag_end]);
            if tag.ends_with(')') {
                tag.pop();
            }
            for &name in names {
                if tag.len() > name.len() && tag.starts_with(name) {
                    let rest = &tag[name.len()..];
                    let first = rest.as_bytes()[0];
                    if first == b'('
                        || first.is_ascii_digit()
                        || name == "fn"
                        || matches!(first, b'.' | b'-' | b'+')
                    {
                        let value = if name == "p" {
                            drawing = rest != "0";
                            rest.to_owned()
                        } else if let Some(inner) = rest.strip_prefix('(') {
                            inner.split(')').next().unwrap_or(inner).to_owned()
                        } else if name == "fn" {
                            rest.to_owned()
                        } else {
                            rest.chars()
                                .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
                                .collect()
                        };
                        out.push(SimpleTag {
                            name: name.to_owned(),
                            value,
                        });
                        pos = tag_end.saturating_sub(1);
                        break;
                    }
                }
            }
        }
        pos += 1;
    }
    out
}

fn find_simple_tag<'a>(tags: &'a [SimpleTag], name: &str) -> Option<&'a str> {
    tags.iter()
        .find(|t| t.name == name)
        .map(|t| t.value.as_str())
}

fn apply_style_tags(style: &mut [String], tags: &[SimpleTag], from: usize, to: usize) {
    for t in tags.iter().take(to + 1).skip(from) {
        match t.name.as_str() {
            "fs" => style[SF_FONTSIZE] = t.value.clone(),
            "fsp" => style[SF_SPACING] = t.value.clone(),
            "fscx" => style[SF_SCALEX] = t.value.clone(),
            "fscy" => style[SF_SCALEY] = t.value.clone(),
            "fn" => style[SF_FONTNAME] = t.value.clone(),
            "b" => style[SF_BOLD] = if t.value == "1" { "-1" } else { "0" }.to_owned(),
            "i" => style[SF_ITALIC] = if t.value == "1" { "-1" } else { "0" }.to_owned(),
            _ => {}
        }
    }
}

fn tagged_extents(
    measure: &mut dyn TextMeasurePort,
    style: &mut [String],
    text: &[u16],
) -> Option<(f32, f32)> {
    const NAMES: &[&str] = &["fscx", "fscy", "fsp", "fs", "fn", "b", "i"];
    let tags = parse_named_tags(text, NAMES, true);
    let mut full_w = 0.0f32;
    let mut full_h = 0.0f32;
    let mut start = 0usize;
    for (i, t) in tags.iter().enumerate() {
        if t.name != "plain" {
            continue;
        }
        if i > 0 {
            apply_style_tags(style, &tags, start, i - 1);
        }
        let e = measure.measure(style, &t.value)?;
        full_w += e.width as f32;
        full_h = full_h.max(e.height as f32);
        start = i + 1;
    }
    Some((full_w, full_h))
}

pub fn tagged_text_width(
    measure: &mut dyn TextMeasurePort,
    style: &StyleValues,
    text: &[u16],
) -> f64 {
    let mut fields = style_fields_of(style);
    tagged_extents(measure, &mut fields, text).map_or(0.0, |(w, _)| f64::from(w))
}

fn after_first_block(text: &[u16]) -> Vec<u16> {
    let mut block = false;
    for (i, &c) in text.iter().enumerate() {
        if c == u16::from(b'{') {
            block = true;
        } else if block && c == u16::from(b'}') {
            block = false;
            continue;
        }
        if !block && c != u16::from(b'{') {
            return text[i..].to_vec();
        }
    }
    Vec::new()
}

fn stripped_u16(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut block = false;
    for &c in text {
        if c == u16::from(b'{') {
            block = true;
        } else if c == u16::from(b'}') && block {
            block = false;
        } else if !block {
            out.push(c);
        }
    }
    out
}

fn first_tags_block(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut block = false;
    for (i, &c) in text.iter().enumerate() {
        if c == u16::from(b'{') {
            block = true;
        } else if c == u16::from(b'}') {
            out.push(c);
            block = false;
        }
        if block {
            out.push(c);
        } else if i + 1 < text.len() && text[i + 1] != u16::from(b'{') {
            break;
        }
    }
    out
}

fn set_tag_in_first_block(block: &mut Vec<u16>, name: &str, tag_text: &str) {
    let s = from_u16_str(block);
    if s.is_empty() {
        *block = to_u16(format!("{{{tag_text}}}").as_bytes());
        return;
    }
    if !s.starts_with('{') {
        let updated = format!("{{{tag_text}}}{s}");
        *block = to_u16(updated.as_bytes());
        return;
    }
    let bytes = s.as_bytes();
    let close = memchr::memchr(b'}', bytes).unwrap_or(bytes.len());
    let inner = &s[1..close];
    let mut replaced = false;
    let mut new_inner = String::with_capacity(inner.len() + tag_text.len());
    let mut pos = 0usize;
    let ib = inner.as_bytes();
    while pos < ib.len() {
        if ib[pos] != b'\\' {
            new_inner.push(ib[pos] as char);
            pos += 1;
            continue;
        }
        let mut end = pos + 1;
        let mut depth = 0usize;
        while end < ib.len() {
            match ib[end] {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b'\\' if depth == 0 => break,
                _ => {}
            }
            end += 1;
        }
        let tok = &inner[pos..end];
        let matches_target = if name == "an" {
            tok.starts_with("\\an") && !tok.starts_with("\\alpha")
        } else {
            tok.starts_with(&format!("\\{name}("))
        };
        if matches_target && !replaced {
            new_inner.push_str(tag_text);
            replaced = true;
        } else {
            new_inner.push_str(tok);
        }
        pos = end;
    }
    if !replaced {
        new_inner.insert_str(0, tag_text);
    }
    let mut rebuilt = String::with_capacity(new_inner.len() + s.len());
    rebuilt.push('{');
    rebuilt.push_str(&new_inner);
    if close < s.len() {
        rebuilt.push_str(&s[close..]);
    } else {
        rebuilt.push('}');
    }
    *block = to_u16(rebuilt.as_bytes());
}

fn tag_name_u16(tag_with_value: &[u16]) -> Vec<u16> {
    if tag_with_value.starts_with(&[u16::from(b'f'), u16::from(b'n')]) {
        return to_u16(b"fn");
    }
    if tag_with_value.starts_with(&[u16::from(b'\\'), u16::from(b'f'), u16::from(b'n')]) {
        return to_u16(b"\\fn");
    }
    if tag_with_value.is_empty() {
        return Vec::new();
    }
    let mut name = vec![tag_with_value[0]];
    for &c in &tag_with_value[1..] {
        if c < 128 && b"0123456789-.(&".contains(&(c as u8)) {
            break;
        }
        name.push(c);
    }
    name
}

fn starts_with_icase_u16(haystack: &[u16], at: usize, needle: &[u16]) -> bool {
    if at + needle.len() > haystack.len() {
        return false;
    }
    haystack[at..at + needle.len()]
        .iter()
        .zip(needle.iter())
        .all(|(&a, &b)| {
            let la = if a < 128 {
                (a as u8).to_ascii_lowercase() as u16
            } else {
                a
            };
            let lb = if b < 128 {
                (b as u8).to_ascii_lowercase() as u16
            } else {
                b
            };
            la == lb
        })
}

fn merge_tag_blocks_u16(output: &mut Vec<u16>, merged: &[u16]) {
    if merged.is_empty() {
        return;
    }
    if output.len() < 3 {
        *output = merged.to_vec();
        return;
    }
    let inner = if merged.len() >= 2 {
        &merged[1..merged.len() - 1]
    } else {
        &[]
    };
    let bs = u16::from(b'\\');
    let rc = u16::from(b'}');
    let tag_c = to_u16(b"c");
    let tag_1c = to_u16(b"1c");
    let tag_c_amp = to_u16(b"c&");
    let tag_1c_amp = to_u16(b"1c&");
    let tag_fr = to_u16(b"fr");
    let tag_frz = to_u16(b"frz");

    let mut p = 0usize;
    while p < inner.len() {
        let next = inner[p..].iter().position(|&c| c == bs).map(|r| p + r);
        let token = match next {
            Some(pos) => &inner[p..pos],
            None => &inner[p..],
        };
        p = next.map_or(inner.len(), |pos| pos + 1);
        if token.is_empty() {
            continue;
        }
        let tag = tag_name_u16(token);
        let mut at: Option<usize> = None;
        for i in 0..output.len() {
            if output[i] != bs {
                continue;
            }
            let matched = if tag == tag_c || tag == tag_1c {
                starts_with_icase_u16(output, i + 1, &tag_c_amp)
                    || starts_with_icase_u16(output, i + 1, &tag_1c_amp)
            } else if tag == tag_fr || tag == tag_frz {
                starts_with_icase_u16(output, i + 1, &tag_fr)
            } else {
                starts_with_icase_u16(output, i + 1, &tag)
            };
            if matched {
                at = Some(i);
                break;
            }
        }
        let mut prefixed = Vec::with_capacity(token.len() + 1);
        prefixed.push(bs);
        prefixed.extend_from_slice(token);
        if let Some(pos) = at {
            let mut end = pos + 1;
            while end < output.len() && output[end] != bs && output[end] != rc {
                end += 1;
            }
            let mut expected = Vec::with_capacity(tag.len() + 1);
            expected.push(bs);
            expected.extend_from_slice(&tag);
            if tag_name_u16(&output[pos..end]) == expected {
                output.splice(pos..end, prefixed);
            }
        } else {
            let insert_at = output.len() - 1;
            output.splice(insert_at..insert_at, prefixed);
        }
    }
}

fn karaoke_end_u16(body: &[u16], at: usize) -> Option<usize> {
    if at + 2 > body.len()
        || body[at] != u16::from(b'\\')
        || (body[at + 1] != u16::from(b'k') && body[at + 1] != u16::from(b'K'))
    {
        return None;
    }
    let mut end = at + 2;
    if end < body.len() && (body[end] == u16::from(b'f') || body[end] == u16::from(b'o')) {
        end += 1;
    }
    if end >= body.len() || !(u16::from(b'0')..=u16::from(b'9')).contains(&body[end]) {
        return None;
    }
    while end < body.len()
        && ((u16::from(b'0')..=u16::from(b'9')).contains(&body[end])
            || body[end] == u16::from(b'.'))
    {
        end += 1;
    }
    Some(end)
}

#[derive(Default)]
struct BlockTags {
    tags: Vec<u16>,
    karaoke: Vec<u16>,
    centiseconds: i64,
}

fn leading_tags(piece: &[u16]) -> BlockTags {
    let mut out = BlockTags::default();
    let mut i = 0usize;
    while i < piece.len() && piece[i] == u16::from(b'{') {
        let close = piece[i..]
            .iter()
            .position(|&c| c == u16::from(b'}'))
            .map(|r| i + r);
        let body = &piece[i + 1..close.unwrap_or(piece.len())];
        let mut j = 0usize;
        while j < body.len() {
            if let Some(end) = karaoke_end_u16(body, j) {
                let tag = &body[j..end];
                out.karaoke.extend_from_slice(tag);
                let s = from_u16_str(tag);
                if let Some(num_pos) = s.find(|c: char| c.is_ascii_digit()) {
                    out.centiseconds += s[num_pos..].parse::<f64>().unwrap_or(0.0).round() as i64;
                }
                j = end;
                continue;
            }
            let next = body[j + 1..]
                .iter()
                .position(|&c| c == u16::from(b'\\'))
                .map(|r| j + 1 + r)
                .unwrap_or(body.len());
            out.tags.extend_from_slice(&body[j..next]);
            j = next;
        }
        let Some(c) = close else {
            break;
        };
        i = c + 1;
    }
    out
}

fn without_karaoke(block: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(block.len());
    let mut i = 0usize;
    while i < block.len() {
        if let Some(end) = karaoke_end_u16(block, i) {
            i = end;
            continue;
        }
        out.push(block[i]);
        i += 1;
    }
    out
}

fn absorb_tags(effective: &mut Vec<u16>, tags: &[u16]) {
    let r_tag = [u16::from(b'\\'), u16::from(b'r')];
    if let Some(pos) = tags.windows(2).rposition(|w| w == r_tag) {
        *effective = tags[pos..].to_vec();
    } else {
        effective.extend_from_slice(tags);
    }
}

fn effective_text(
    first_block: &[u16],
    effective: &[u16],
    karaoke_before: i64,
    own_karaoke: &[u16],
    text: &[u16],
) -> Vec<u8> {
    let mut block = vec![u16::from(b'{')];
    block.extend_from_slice(effective);
    if karaoke_before > 0 {
        block.extend_from_slice(&to_u16(format!("\\k{karaoke_before}").as_bytes()));
    }
    block.extend_from_slice(own_karaoke);
    block.push(u16::from(b'}'));

    let mut head = first_block.to_vec();
    if block.len() > 2 {
        head.extend_from_slice(&block);
    }
    let merged = merge_blocks(&from_u16(&head));
    let mut out = drop_redundant(&merged);
    out.extend_from_slice(&from_u16(text));
    out
}

fn break_escape_at(text: &[u16], at: usize) -> bool {
    at + 1 < text.len()
        && text[at] == u16::from(b'\\')
        && matches!(
            text[at + 1],
            x if x == u16::from(b'N') || x == u16::from(b'n') || x == u16::from(b'h')
        )
}

fn outside_blocks_and_escapes(text: &[u16], cursor: usize) -> usize {
    let at = cursor.min(text.len());
    if at == 0 {
        return 0;
    }
    if let Some(open) = text[..at].iter().rposition(|&c| c == u16::from(b'{')) {
        let close = text[open..]
            .iter()
            .position(|&c| c == u16::from(b'}'))
            .map(|r| open + r);
        match close {
            None => return text.len(),
            Some(c) if c >= at => return c + 1,
            _ => {}
        }
    }
    if break_escape_at(text, at - 1) {
        at + 1
    } else {
        at
    }
}

fn trimmed_end_u16(mut text: &[u16]) -> &[u16] {
    while !text.is_empty() {
        if is_space16(*text.last().unwrap()) {
            text = &text[..text.len() - 1];
        } else if text.len() >= 2 && break_escape_at(text, text.len() - 2) {
            text = &text[..text.len() - 2];
        } else {
            break;
        }
    }
    text
}

fn trimmed_start_u16(mut text: &[u16]) -> &[u16] {
    while !text.is_empty() {
        if is_space16(text[0]) {
            text = &text[1..];
        } else if break_escape_at(text, 0) {
            text = &text[2..];
        } else {
            break;
        }
    }
    text
}

fn absorb_block(effective: &mut Vec<u16>, karaoke: &mut Vec<u16>, block: &[u16]) {
    let Some(first_tag) = block.iter().position(|&c| c == u16::from(b'\\')) else {
        return;
    };
    let mut wrapped = vec![u16::from(b'{')];
    wrapped.extend_from_slice(&block[first_tag..]);
    let own = leading_tags(&wrapped);
    absorb_tags(effective, &own.tags);
    karaoke.extend_from_slice(&own.karaoke);
}

struct VisibleCount {
    characters: usize,
    has_text: bool,
}

fn count_visible_u16(text: &[u16]) -> VisibleCount {
    let mut count = VisibleCount {
        characters: 0,
        has_text: false,
    };
    let mut i = 0usize;
    let mut in_block = false;
    let mut drawing = false;
    while i < text.len() {
        let ch = text[i];
        if in_block
            && ch == u16::from(b'p')
            && i > 0
            && text[i - 1] == u16::from(b'\\')
            && i + 1 < text.len()
            && (u16::from(b'0')..=u16::from(b'9')).contains(&text[i + 1])
        {
            drawing = text[i + 1] != u16::from(b'0');
        }
        if ch == u16::from(b'{') {
            in_block = true;
            i += 1;
            continue;
        }
        if ch == u16::from(b'}') && in_block {
            in_block = false;
            i += 1;
            continue;
        }
        if in_block || drawing {
            i += 1;
            continue;
        }
        if break_escape_at(text, i) {
            if text[i + 1] == u16::from(b'h') {
                count.characters += 1;
            }
            i += 2;
            continue;
        }
        count.characters += 1;
        if !is_space16(ch) {
            count.has_text = true;
        }
        i = grapheme_end_u16(text, i);
    }
    count
}

pub fn split_text_at(text: &[u16], cursor: usize) -> Option<CursorSplit> {
    let at = outside_blocks_and_escapes(text, cursor);
    let leading = if text.first() == Some(&u16::from(b'{')) {
        first_tags_block(text)
    } else {
        Vec::new()
    };
    let mut effective = Vec::new();
    let mut karaoke = Vec::new();
    let mut search = leading.len();
    while search < at {
        let Some(rel) = text[search..at].iter().position(|&c| c == u16::from(b'{')) else {
            break;
        };
        let open = search + rel;
        let close = text[open..]
            .iter()
            .position(|&c| c == u16::from(b'}'))
            .map(|r| open + r + 1)
            .unwrap_or(text.len());
        let mut dropped = Vec::new();
        absorb_block(&mut effective, &mut dropped, &text[open..close]);
        search = open + 1;
    }
    let mut rest = trimmed_start_u16(&text[at..]);
    while rest.first() == Some(&u16::from(b'{')) {
        let end = rest
            .iter()
            .position(|&c| c == u16::from(b'}'))
            .map(|r| r + 1)
            .unwrap_or(rest.len());
        absorb_block(&mut effective, &mut karaoke, &rest[..end]);
        rest = trimmed_start_u16(&rest[end..]);
    }
    let first = trimmed_end_u16(&text[..at]);
    let second_bytes = effective_text(&without_karaoke(&leading), &effective, 0, &karaoke, rest);
    let second_u16 = to_u16(&second_bytes);
    let first_count = count_visible_u16(first);
    let second_count = count_visible_u16(&second_u16);
    if !first_count.has_text || !second_count.has_text {
        return None;
    }
    Some(CursorSplit {
        first: from_u16(first),
        second: second_bytes,
        first_characters: first_count.characters,
        second_characters: second_count.characters,
    })
}

/// `cursor`, or the start of the syllable's own tags when it is between them and the text.
fn before_syllable_tag(text: &[u16], cursor: usize) -> usize {
    let mut at = outside_blocks_and_escapes(text, cursor);
    while at > 0 && text[at - 1] == u16::from(b'}') {
        let Some(open) = text[..at].iter().rposition(|&c| c == u16::from(b'{')) else {
            break;
        };
        if (open..at).any(|i| karaoke_end_u16(text, i).is_some()) {
            return open;
        }
        at = open;
    }
    cursor
}

pub fn split_at_cursor(
    session: &mut DocumentSession,
    id: LineId,
    cursor: usize,
    times: SplitTimes,
    timebase: &LegacyTimebase,
    video_ms: i64,
) -> Result<(), CommandRefusal> {
    let line = session
        .document()
        .line(id)
        .ok_or(CommandRefusal::Invalid)?
        .clone();
    if times == SplitTimes::Video && timebase.empty() {
        return Err(CommandRefusal::Invalid);
    }
    let text = to_u16(&line.text);
    let is_karaoke_block = session.line_lock(id).is_some();
    let cursor = if is_karaoke_block {
        before_syllable_tag(&text, cursor)
    } else {
        cursor
    };
    let mut split = split_text_at(&text, cursor).ok_or(CommandRefusal::Invalid)?;
    while is_karaoke_block && split.second.starts_with(b"{}") {
        split.second.drain(..2);
    }
    let start_ms = ms_of(line.start.value);
    let end_ms = ms_of(line.end.value);
    let cut_ms: Option<i64> = match times {
        SplitTimes::Estimate => {
            let share = split.first_characters as f64
                / (split.first_characters + split.second_characters) as f64;
            let raw = start_ms + ((end_ms - start_ms) as f64 * share) as i64;
            Some((raw + 5) / 10 * 10)
        }
        SplitTimes::Video => {
            let first_frame = timebase.frame_at(start_ms as i32);
            let last_frame = first_frame.max(timebase.frame_at(end_ms as i32) - 1);
            let frame = timebase
                .frame_at(video_ms as i32)
                .clamp(first_frame, last_frame);
            Some(zero_it(i64::from(timebase.end_time_for(frame))))
        }
        SplitTimes::AtSyllable => Some(video_ms),
        SplitTimes::Keep => None,
    };
    let mut second = (*line).clone();
    second.text = split.second;
    if let Some(cut) = cut_ms {
        second.start.value = ms(cut);
    }
    let first_text = split.first;
    session.run(Command::new(
        b"Splitting lines",
        session.revision(),
        [id].into_iter().collect(),
        true,
        move |doc| {
            if !edit_line(doc, id, |l| {
                l.text = first_text;
                if let Some(cut) = cut_ms {
                    l.end.value = ms(cut);
                }
            }) {
                return false;
            }
            insert_copy_after(doc, id, second).is_some()
        },
    ))
}

struct Placement {
    first_block: Vec<u16>,
    fields: Vec<String>,
    an: i32,
    posx: f32,
    posy: f32,
    distx: f32,
    disty: f32,
    has_move: bool,
    times: String,
}

fn rotates(tags: &[SimpleTag], style_angle: &str) -> bool {
    if style_angle.trim().parse::<f64>().unwrap_or(0.0) != 0.0 {
        return true;
    }
    tags.iter().any(|t| {
        matches!(t.name.as_str(), "frx" | "fry" | "frz" | "fr")
            && t.value.trim().parse::<f64>().unwrap_or(0.0) != 0.0
    })
}

fn placement_of(
    line: &Line,
    text: &[u16],
    mut first_block: Vec<u16>,
    styles: &[StyleValues],
    resolution: Resolution,
) -> Placement {
    let style = style_for(styles, &line.style).cloned().unwrap_or_default();
    let fields = style_fields_of(&style);
    const POS_NAMES: &[&str] = &[
        "pos", "move", "an", "org", "fscx", "fscy", "fsp", "frx", "fry", "frz", "fr", "fs", "fn",
        "b", "i",
    ];
    let tags = parse_named_tags(text, POS_NAMES, false);
    let an = find_simple_tag(&tags, "an")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or_else(|| fields[SF_ALIGNMENT].parse::<i32>().unwrap_or(2));
    let mut posx = 0.0f32;
    let mut posy = 0.0f32;
    let mut distx = 0.0f32;
    let mut disty = 0.0f32;
    let mut has_move = false;
    let mut times = String::new();

    if let Some(v) = find_simple_tag(&tags, "move") {
        let mut values = [0.0f32; 4];
        let mut p = 0usize;
        let mut count = 0usize;
        let vb = v.as_bytes();
        while p < vb.len() {
            if vb[p] == b',' {
                p += 1;
                continue;
            }
            if count == 4 {
                times = v[p..].to_owned();
                break;
            }
            let comma = memchr::memchr(b',', &vb[p..]).map(|r| p + r);
            let slice = &v[p..comma.unwrap_or(vb.len())];
            values[count] = slice.trim().parse::<f32>().unwrap_or(0.0);
            count += 1;
            p = comma.map_or(vb.len(), |c| c + 1);
        }
        posx = values[0];
        posy = values[1];
        distx = values[2] - posx;
        disty = values[3] - posy;
        has_move = true;
    } else if let Some(v) = find_simple_tag(&tags, "pos") {
        if let Some((xs, ys)) = v.split_once(',')
            && let (Ok(x), Ok(y)) = (xs.trim().parse::<f32>(), ys.trim().parse::<f32>())
        {
            posx = x;
            posy = y;
        }
    } else {
        let ml = if line.margin_left.value != 0 {
            line.margin_left.value as i32
        } else {
            fields[SF_MARGIN_L].parse::<i32>().unwrap_or(0)
        };
        let mr = if line.margin_right.value != 0 {
            line.margin_right.value as i32
        } else {
            fields[SF_MARGIN_R].parse::<i32>().unwrap_or(0)
        };
        let mv = if line.margin_vertical.value != 0 {
            line.margin_vertical.value as i32
        } else {
            fields[SF_MARGIN_V].parse::<i32>().unwrap_or(0)
        };
        posx = if an % 3 == 2 {
            (resolution.width + ml - mr) as f32 / 2.0
        } else if an % 3 == 0 {
            (resolution.width - mr) as f32
        } else {
            ml as f32
        };
        posy = if an < 4 {
            (resolution.height - mv) as f32
        } else if an < 7 {
            resolution.height as f32 / 2.0
        } else {
            mv as f32
        };
    }

    set_tag_in_first_block(&mut first_block, "an", &format!("\\an{an}"));
    if find_simple_tag(&tags, "org").is_none() && rotates(&tags, &fields[SF_ANGLE]) {
        let org = format!(
            "\\org({},{})",
            String::from_utf8_lossy(&float_text(posx)),
            String::from_utf8_lossy(&float_text(posy))
        );
        set_tag_in_first_block(&mut first_block, "org", &org);
    }
    Placement {
        first_block,
        fields,
        an,
        posx,
        posy,
        distx,
        disty,
        has_move,
        times,
    }
}

fn place_at(placement: &Placement, block: &mut Vec<u16>, x: f32, y: f32) {
    let sx = String::from_utf8_lossy(&float_text(x)).into_owned();
    let sy = String::from_utf8_lossy(&float_text(y)).into_owned();
    if placement.has_move {
        let ex = String::from_utf8_lossy(&float_text(x + placement.distx)).into_owned();
        let ey = String::from_utf8_lossy(&float_text(y + placement.disty)).into_owned();
        let tag = format!("\\move({sx},{sy},{ex},{ey},{})", placement.times);
        set_tag_in_first_block(block, "move", &tag);
    } else {
        let tag = format!("\\pos({sx},{sy})");
        set_tag_in_first_block(block, "pos", &tag);
    }
}

pub fn split_by_text(
    session: &mut DocumentSession,
    kind: SplitText,
    measure: &mut dyn TextMeasurePort,
    words: WordSegments<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let selected = shown_selected(session, visible);
    if selected.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let resolution = script_resolution(session.document());
    let styles = decode_styles(session.document());
    let by_wraps = kind == SplitText::Wraps;
    let by_blocks = kind == SplitText::TagBlocks;

    let mut plans: Vec<(LineId, Vec<Vec<u8>>)> = Vec::new();
    for line in &selected {
        let src = if line.translation().is_empty() {
            &line.text
        } else {
            line.translation()
        };
        let text = to_u16(src);
        if stripped_u16(&text).is_empty() {
            continue;
        }
        let mut placement = placement_of(line, &text, first_tags_block(&text), &styles, resolution);
        let mut effective = Vec::new();
        let mut karaoke_before = 0i64;
        let wraps_table = legacy_split_by_wrap(&text);
        let wraps = wraps_table.len().saturating_sub(1);
        let mut y = placement.posy;
        let mut sizes: Vec<(f32, f32)> = Vec::with_capacity(wraps_table.len());
        let mut full_height = 0.0f32;
        {
            let mut style_c = placement.fields.clone();
            for wrap in &wraps_table {
                let mut trimmed = wrap.clone();
                while trimmed.last().is_some_and(|&c| is_space16(c)) {
                    trimmed.pop();
                }
                let target = if trimmed.is_empty() {
                    text.as_slice()
                } else {
                    trimmed.as_slice()
                };
                let (w, h) = tagged_extents(measure, &mut style_c, target).unwrap_or((0.0, 0.0));
                sizes.push((w, h));
                full_height += h;
            }
        }
        let mut style_c = placement.fields.clone();
        let mut current = text.clone();
        let mut texts: Vec<Vec<u8>> = Vec::new();

        for (k, wrap_text) in wraps_table.iter().enumerate() {
            let pieces = match kind {
                SplitText::Characters => legacy_split_by_char(wrap_text, true),
                SplitText::Words => legacy_split_by_word(wrap_text, words),
                SplitText::TagBlocks => legacy_split_by_tag_blocks(wrap_text),
                SplitText::Wraps => vec![wrap_text.clone()],
            };
            let mut x = placement.posx;
            let (w_wrap, h_wrap) = sizes[k];
            if !by_wraps {
                if placement.an % 3 == 2 {
                    x -= w_wrap / 2.0;
                } else if placement.an % 3 == 0 {
                    x -= w_wrap;
                }
            }
            if (by_wraps || wraps > 0) && k == 0 {
                if wraps == 0 {
                    continue;
                }
                if placement.an < 4 {
                    y -= full_height - h_wrap;
                } else if placement.an < 7 {
                    y -= (full_height - h_wrap) / 2.0;
                }
            }
            let mut has_wrap = false;
            for (j, raw_piece) in pieces.iter().enumerate() {
                let piece = if raw_piece.is_empty() {
                    &current
                } else {
                    raw_piece
                };
                let mut txt = after_first_block(raw_piece);
                if k > 0 && !by_blocks {
                    merge_tag_blocks_u16(&mut placement.first_block, &first_tags_block(piece));
                }
                let line_start = k == 0 && j == 0;
                let own = leading_tags(raw_piece);
                if by_blocks && !line_start {
                    absorb_tags(&mut effective, &own.tags);
                }
                if j == 0 && k > 0 {
                    has_wrap = true;
                }
                let style_before = style_c.clone();
                let (w, h) = tagged_extents(measure, &mut style_c, piece).unwrap_or((0.0, 0.0));
                while txt.last().is_some_and(|&c| is_space16(c)) {
                    txt.pop();
                }
                let mut anchor = x;
                if by_blocks {
                    let tags_only = first_tags_block(raw_piece);
                    let shown = stripped_u16(raw_piece);
                    let lead = shown
                        .iter()
                        .position(|&c| !is_space16(c))
                        .unwrap_or(shown.len());
                    let end = shown
                        .iter()
                        .rposition(|&c| !is_space16(c))
                        .map_or(lead, |p| p + 1);
                    let mut visible_w = w;
                    let mut leading_w = 0.0f32;
                    if lead > 0 || end < shown.len() {
                        let mut measured = style_before.clone();
                        let mut arg = tags_only.clone();
                        arg.extend_from_slice(&shown[lead..end]);
                        if let Some((vw, _)) = tagged_extents(measure, &mut measured, &arg) {
                            visible_w = vw;
                        }
                    }
                    if lead > 0 {
                        let mut measured = style_before;
                        let mut arg = tags_only;
                        arg.extend_from_slice(&shown[..lead]);
                        if let Some((lw, _)) = tagged_extents(measure, &mut measured, &arg) {
                            leading_w = lw;
                        }
                    }
                    if let Some(ts) = txt.iter().position(|&c| !is_space16(c)) {
                        txt = txt[ts..].to_vec();
                    } else {
                        txt.clear();
                    }
                    let share = if placement.an % 3 == 2 {
                        0.5
                    } else if placement.an % 3 == 0 {
                        1.0
                    } else {
                        0.0
                    };
                    anchor = x + leading_w + visible_w * share;
                }
                if has_wrap {
                    y += h;
                    if !by_wraps {
                        has_wrap = false;
                    }
                }
                if !by_wraps && !by_blocks {
                    if placement.an % 3 == 2 {
                        x += w / 2.0;
                    } else if placement.an % 3 == 0 {
                        x += w;
                    }
                }
                let at = if by_blocks { anchor } else { x };
                if !txt.is_empty() {
                    let mut block_copy = placement.first_block.clone();
                    place_at(&placement, &mut block_copy, at, y);
                    placement.first_block = block_copy;
                    current = placement.first_block.clone();
                    current.extend_from_slice(&txt);
                    let bytes = if by_blocks && !line_start {
                        effective_text(
                            &without_karaoke(&placement.first_block),
                            &effective,
                            karaoke_before,
                            &own.karaoke,
                            &txt,
                        )
                    } else {
                        from_u16(&current)
                    };
                    texts.push(bytes);
                }
                if by_blocks {
                    karaoke_before += own.centiseconds;
                    x += w;
                } else if !by_wraps {
                    if placement.an % 3 == 2 {
                        x += w / 2.0;
                    } else if placement.an % 3 == 1 {
                        x += w;
                    }
                }
            }
        }
        let min_pieces = if by_blocks { 2 } else { 1 };
        if texts.len() >= min_pieces {
            plans.push((line.id, texts));
        }
    }
    if plans.is_empty() {
        return Ok(());
    }
    let touches: BTreeSet<LineId> = plans.iter().map(|(id, _)| *id).collect();
    session.run(Command::new(
        b"Splitting lines",
        session.revision(),
        touches,
        true,
        move |doc| {
            let res = script_resolution(doc);
            stamp_script_resolution(doc, res);
            for (id, texts) in plans {
                let Some(source) = doc.line(id).cloned() else {
                    return false;
                };
                let copy = (*source).clone();
                let translated = !copy.translation().is_empty();
                let first_text = texts[0].clone();
                if !edit_line(doc, id, |l| {
                    if translated {
                        l.set_translation(first_text);
                    } else {
                        l.text = first_text;
                    }
                }) {
                    return false;
                }
                let mut prev = id;
                for t in texts.into_iter().skip(1) {
                    let mut next_line = copy.clone();
                    if translated {
                        next_line.set_translation(t);
                    } else {
                        next_line.text = t;
                    }
                    let Some(added) = insert_copy_after(doc, prev, next_line) else {
                        return false;
                    };
                    prev = added;
                }
            }
            true
        },
    ))
}

struct KaraokeCut {
    start: usize,
    start_ms: i64,
    duration_ms: i64,
}

fn karaoke_cuts(text: &[u16], start_ms: i64, end_ms: i64) -> Vec<KaraokeCut> {
    let mut cuts = vec![KaraokeCut {
        start: 0,
        start_ms,
        duration_ms: 0,
    }];
    let mut has_text = false;
    let mut i = 0usize;
    while i < text.len() {
        if text[i] != u16::from(b'{') {
            has_text = true;
            i += 1;
            continue;
        }
        let close = text[i..]
            .iter()
            .position(|&c| c == u16::from(b'}'))
            .map(|r| i + r);
        let block_end = close.unwrap_or(text.len());
        let block = &text[..block_end];
        let mut j = i + 1;
        while j < block.len() {
            let Some(end) = karaoke_end_u16(block, j) else {
                j += 1;
                continue;
            };
            let last_start = cuts.last().unwrap().start_ms;
            let last_dur = cuts.last().unwrap().duration_ms;
            if last_dur > 0 || has_text {
                cuts.push(KaraokeCut {
                    start: i,
                    start_ms: last_start + last_dur,
                    duration_ms: 0,
                });
                has_text = false;
            }
            let s = from_u16_str(&block[j..end]);
            let cs = s
                .find(|c: char| c.is_ascii_digit())
                .and_then(|p| s[p..].parse::<f64>().ok())
                .unwrap_or(0.0);
            cuts.last_mut().unwrap().duration_ms = cs.round() as i64 * 10;
            j = end;
        }
        i = close.map_or(text.len(), |c| c + 1);
    }
    let last_end = {
        let last = cuts.last().unwrap();
        last.start_ms + last.duration_ms
    };
    if last_end < end_ms {
        cuts.last_mut().unwrap().duration_ms += end_ms - last_end;
    } else if last_end > end_ms {
        for cut in &mut cuts {
            cut.start_ms = cut.start_ms.min(end_ms);
            cut.duration_ms = cut.duration_ms.min(end_ms - cut.start_ms);
        }
    }
    cuts
}

fn absorb_blocks_u16(effective: &mut Vec<u16>, text: &[u16]) {
    let mut karaoke = Vec::new();
    let mut i = 0usize;
    while i < text.len() {
        let Some(rel) = text[i..].iter().position(|&c| c == u16::from(b'{')) else {
            break;
        };
        let open = i + rel;
        let close = text[open..]
            .iter()
            .position(|&c| c == u16::from(b'}'))
            .map(|r| open + r + 1)
            .unwrap_or(text.len());
        absorb_block(effective, &mut karaoke, &text[open..close]);
        i = open + 1;
    }
}

fn wrap_starts_u16(text: &[u16]) -> Vec<usize> {
    let mut starts = vec![0usize];
    let mut in_brackets = false;
    let mut i = 0usize;
    while i < text.len() {
        if text[i] == u16::from(b'{') {
            in_brackets = true;
        } else if text[i] == u16::from(b'}') {
            in_brackets = false;
        } else if !in_brackets && break_escape_at(text, i) && text[i + 1] != u16::from(b'h') {
            starts.push(i + 2);
            i += 2;
            continue;
        }
        i += 1;
    }
    starts
}

fn karaoke_places(
    measure: &mut dyn TextMeasurePort,
    placement: &Placement,
    text: &[u16],
    cuts: &[KaraokeCut],
) -> Vec<(f32, f32)> {
    let share = if placement.an % 3 == 2 {
        0.5
    } else if placement.an % 3 == 0 {
        1.0
    } else {
        0.0
    };
    let mut sizes: Vec<(f32, f32)> = Vec::new();
    let mut full_height = 0.0f32;
    {
        let mut style = placement.fields.clone();
        for wrap in legacy_split_by_wrap(text) {
            let mut trimmed = wrap;
            while trimmed.last().is_some_and(|&c| is_space16(c)) {
                trimmed.pop();
            }
            let target = if trimmed.is_empty() {
                text
            } else {
                trimmed.as_slice()
            };
            let (w, h) = tagged_extents(measure, &mut style, target).unwrap_or((0.0, 0.0));
            sizes.push((w, h));
            full_height += h;
        }
    }
    let mut ys: Vec<f32> = Vec::with_capacity(sizes.len());
    for (k, &(_, h)) in sizes.iter().enumerate() {
        if k > 0 {
            ys.push(ys[k - 1] + h);
        } else if sizes.len() == 1 || placement.an >= 7 {
            ys.push(placement.posy);
        } else {
            let div = if placement.an < 4 { 1.0 } else { 2.0 };
            ys.push(placement.posy - (full_height - sizes[0].1) / div);
        }
    }
    let starts = wrap_starts_u16(text);
    let mut style = placement.fields.clone();
    let mut wrap: Option<usize> = None;
    let mut x = 0.0f32;
    let mut places = Vec::with_capacity(cuts.len());

    for (k, cut) in cuts.iter().enumerate() {
        let end = cuts.get(k + 1).map_or(text.len(), |c| c.start);
        let mut at = cut.start;
        loop {
            let next_idx = starts.partition_point(|&s| s <= at);
            let next_start = starts.get(next_idx).copied();
            let portion_end = match next_start {
                None => end,
                Some(ns) => ns.saturating_sub(2).clamp(at, end),
            };
            let portion = &text[at..portion_end];
            let w_idx = next_idx
                .saturating_sub(1)
                .min(sizes.len().saturating_sub(1));
            if wrap != Some(w_idx) {
                wrap = Some(w_idx);
                x = placement.posx - sizes[w_idx].0 * share;
            }
            let style_before = style.clone();
            let (width, _) = tagged_extents(measure, &mut style, portion).unwrap_or((0.0, 0.0));
            if places.len() == k {
                let tags_only = if portion.first() == Some(&u16::from(b'{')) {
                    first_tags_block(portion)
                } else {
                    Vec::new()
                };
                let shown = stripped_u16(portion);
                let lead = shown
                    .iter()
                    .position(|&c| !is_space16(c))
                    .unwrap_or(shown.len());
                let last = shown
                    .iter()
                    .rposition(|&c| !is_space16(c))
                    .map_or(lead, |p| p + 1);
                let mut visible = width;
                let mut leading = 0.0f32;
                if lead > 0 || last < shown.len() {
                    let mut measured = style_before.clone();
                    let mut arg = tags_only.clone();
                    arg.extend_from_slice(&shown[lead..last]);
                    if let Some((vw, _)) = tagged_extents(measure, &mut measured, &arg) {
                        visible = vw;
                    }
                }
                if lead > 0 {
                    let mut measured = style_before;
                    let mut arg = tags_only;
                    arg.extend_from_slice(&shown[..lead]);
                    if let Some((lw, _)) = tagged_extents(measure, &mut measured, &arg) {
                        leading = lw;
                    }
                }
                places.push((x + leading + visible * share, ys[w_idx]));
            }
            x += width;
            match next_start {
                Some(ns) if ns < end => at = ns,
                _ => break,
            }
        }
    }
    places
}

struct SyllableLine {
    text: Vec<u8>,
    start_ms: i64,
    end_ms: i64,
}

fn syllable_lines<'a>(
    line: &Line,
    text: &[u16],
    layout: Option<&mut (dyn TextMeasurePort + 'a)>,
    styles: &[StyleValues],
    resolution: Resolution,
) -> Vec<SyllableLine> {
    let cuts = karaoke_cuts(text, ms_of(line.start.value), ms_of(line.end.value));
    if cuts.len() < 2 {
        return Vec::new();
    }
    let leading = if text.first() == Some(&u16::from(b'{')) {
        first_tags_block(text)
    } else {
        Vec::new()
    };
    let (placement, places) = match layout {
        Some(port) => {
            let p = placement_of(line, text, leading.clone(), styles, resolution);
            let pl = karaoke_places(port, &p, text, &cuts);
            (Some(p), pl)
        }
        None => (None, Vec::new()),
    };

    let mut out = Vec::with_capacity(cuts.len());
    let mut effective = Vec::new();
    for (k, cut) in cuts.iter().enumerate() {
        let start = cut.start;
        let end = cuts.get(k + 1).map_or(text.len(), |c| c.start);
        let raw = &text[start..end];
        let mut body = if start < leading.len() {
            raw[raw.len().min(leading.len() - start)..].to_vec()
        } else {
            absorb_tags(&mut effective, &leading_tags(raw).tags);
            after_first_block(raw)
        };
        let mut block = placement
            .as_ref()
            .map_or_else(|| leading.clone(), |p| p.first_block.clone());
        if let Some(p) = &placement {
            place_at(p, &mut block, places[k].0, places[k].1);
            body = trimmed_start_u16(trimmed_end_u16(&body)).to_vec();
        }
        let mut line_tags = without_karaoke(&block);
        let empty = [u16::from(b'{'), u16::from(b'}')];
        while let Some(pos) = line_tags.windows(2).position(|w| w == empty) {
            line_tags.drain(pos..pos + 2);
        }
        let syllable = effective_text(&line_tags, &effective, 0, &[], &body);
        absorb_blocks_u16(&mut effective, &body);
        out.push(SyllableLine {
            text: syllable,
            start_ms: cut.start_ms,
            end_ms: cut.start_ms + cut.duration_ms,
        });
    }
    out
}

pub fn split_by_karaoke(
    session: &mut DocumentSession,
    mut layout: Option<&mut dyn TextMeasurePort>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let resolution = script_resolution(session.document());
    let styles = decode_styles(session.document());
    let selected = shown_selected(session, visible);
    let has_layout = layout.is_some();
    let mut plans: Vec<(LineId, Vec<SyllableLine>)> = Vec::new();
    for line in &selected {
        let src = if line.translation().is_empty() {
            &line.text
        } else {
            line.translation()
        };
        let text = to_u16(src);
        let syllables = syllable_lines(line, &text, layout.as_deref_mut(), &styles, resolution);
        if !syllables.is_empty() {
            plans.push((line.id, syllables));
        }
    }
    if plans.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = plans.iter().map(|(id, _)| *id).collect();
    let mut made: Vec<LineId> = Vec::new();
    session.run(Command::new(
        b"Splitting lines by karaoke",
        session.revision(),
        touches,
        true,
        |doc| {
            made.clear();
            if has_layout {
                let res = script_resolution(doc);
                stamp_script_resolution(doc, res);
            }
            for (id, syllables) in &plans {
                let Some(source) = doc.line(*id).cloned() else {
                    return false;
                };
                let copy = (*source).clone();
                let make_line = |s: &SyllableLine| {
                    let mut l = copy.clone();
                    if copy.translation().is_empty() {
                        l.text = s.text.clone();
                    } else {
                        l.set_translation(s.text.clone());
                    }
                    l.start.value = ms(s.start_ms);
                    l.end.value = ms(s.end_ms);
                    l
                };
                let first = make_line(&syllables[0]);
                if !edit_line(doc, *id, |l| *l = first) {
                    return false;
                }
                made.push(*id);
                for s in syllables.iter().skip(1) {
                    let Some(added) = insert_copy_after(doc, *made.last().unwrap(), make_line(s))
                    else {
                        return false;
                    };
                    made.push(added);
                }
            }
            true
        },
    ))?;

    let active = session.selection().active;
    let shown = active
        .filter(|id| made.contains(id))
        .or_else(|| made.first().copied());
    session.set_selection(Selection {
        active: shown,
        selected: made.iter().copied().collect(),
        anchor: shown,
        extent: None,
    });
    Ok(())
}
