use std::borrow::Borrow;

use hikari_subtitle::{
    Document, DocumentTime, FxHashMap, GroupMarker, Line, LineFields, LineId, LinePayload,
    LineVisibility, SubtitleFormat,
};

use crate::legacy::{actor_markers, atoi};
use crate::line_formats::tmp_time_text;
use crate::srt::srt_time_text;
use crate::text::{
    eq_ignore_ascii_case, find, is_space, trim, trim_left, trim_right, wx_sub_string,
};
use crate::writer::{ass_line_text, ass_time_text};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum LegacyFormat {
    Plain = 0,
    Ass = 1,
    Srt = 2,
    Tmp = 3,
    Mdvd = 4,
    Mpl2 = 5,
    Frame = 10,
}

impl LegacyFormat {
    pub(crate) fn from_subtitle_format(format: SubtitleFormat) -> Self {
        match format {
            SubtitleFormat::PlainText => Self::Plain,
            SubtitleFormat::Ass => Self::Ass,
            SubtitleFormat::Srt => Self::Srt,
            SubtitleFormat::TmPlayer => Self::Tmp,
            SubtitleFormat::MicroDvd => Self::Mdvd,
            SubtitleFormat::Mpl2 => Self::Mpl2,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LegacyTime {
    pub(crate) ms: i64,
    pub(crate) frame: i64,
    pub(crate) form: LegacyFormat,
}

impl Default for LegacyTime {
    fn default() -> Self {
        Self {
            ms: 0,
            frame: 0,
            form: LegacyFormat::Ass,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Dialogue {
    pub(crate) format: LegacyFormat,
    pub(crate) comment: bool,
    pub(crate) non_dialogue: bool,
    pub(crate) layer: i64,
    pub(crate) start: LegacyTime,
    pub(crate) end: LegacyTime,
    pub(crate) style: Vec<u8>,
    pub(crate) actor: Vec<u8>,
    pub(crate) bookmark: bool,
    pub(crate) visibility: LineVisibility,
    pub(crate) group: GroupMarker,
    pub(crate) outer_groups: Vec<GroupMarker>,
    pub(crate) margin_left: i64,
    pub(crate) margin_right: i64,
    pub(crate) margin_vertical: i64,
    pub(crate) effect: Vec<u8>,
    pub(crate) text: Vec<u8>,
    pub(crate) translation: Vec<u8>,
}

impl Default for Dialogue {
    fn default() -> Self {
        Self {
            format: LegacyFormat::Ass,
            comment: false,
            non_dialogue: false,
            layer: 0,
            start: LegacyTime::default(),
            end: LegacyTime {
                ms: 5000,
                frame: 0,
                form: LegacyFormat::Ass,
            },
            style: b"Default".to_vec(),
            actor: Vec::new(),
            bookmark: false,
            visibility: LineVisibility::Visible,
            group: GroupMarker::None,
            outer_groups: Vec::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: Vec::new(),
            text: Vec::new(),
            translation: Vec::new(),
        }
    }
}

fn replace_all(text: &mut Vec<u8>, from: &[u8], to: &[u8]) {
    if from.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(text.len());
    let mut pos = 0;
    while pos < text.len() {
        if let Some(rel) = find(&text[pos..], from) {
            out.extend_from_slice(&text[pos..pos + rel]);
            out.extend_from_slice(to);
            pos += rel + from.len();
        } else {
            out.extend_from_slice(&text[pos..]);
            break;
        }
    }
    *text = out;
}

fn replace_delimited(
    text: &mut Vec<u8>,
    open: u8,
    lead: &[u8],
    close: u8,
    exclude: u8,
    icase: bool,
    mut make: impl FnMut(&[u8]) -> Vec<u8>,
) {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == open && text.len() - i > lead.len() {
            let candidate = &text[i + 1..i + 1 + lead.len()];
            let lead_ok = if icase {
                eq_ignore_ascii_case(candidate, lead)
            } else {
                candidate == lead
            };
            if lead_ok {
                let mut j = i + 1 + lead.len();
                while j < text.len() && text[j] != close && text[j] != exclude {
                    j += 1;
                }
                if j < text.len() && text[j] == close {
                    let capture = &text[i + 1 + lead.len()..j];
                    out.extend_from_slice(&make(capture));
                    i = j + 1;
                    continue;
                }
            }
        }
        out.push(text[i]);
        i += 1;
    }
    *text = out;
}

fn remove_blocks(text: &mut Vec<u8>, open: u8, close: u8) {
    replace_delimited(text, open, b"", close, close, false, |_| Vec::new());
}

fn set_raw_time(t: &mut LegacyTime, raw_text: &[u8], form: LegacyFormat) {
    t.form = form;
    let raw = trim_right(raw_text);
    if raw.is_empty() {
        t.ms = 0;
        t.frame = 0;
        return;
    }
    if (form as i32) < (LegacyFormat::Mdvd as i32) {
        let colon = raw.iter().position(|&b| b == b':').unwrap_or(usize::MAX);
        let hours = atoi(wx_sub_string(raw, 0, colon.wrapping_sub(1)));
        let minutes = atoi(wx_sub_string(
            raw,
            colon.wrapping_add(1),
            colon.wrapping_add(2),
        ));
        let seconds = atoi(wx_sub_string(
            raw,
            colon.wrapping_add(4),
            colon.wrapping_add(5),
        ));
        let fraction = if (form as i32) < (LegacyFormat::Srt as i32) {
            atoi(wx_sub_string(
                raw,
                colon.wrapping_add(7),
                colon.wrapping_add(8),
            )) * 10
        } else if form == LegacyFormat::Srt {
            atoi(wx_sub_string(
                raw,
                colon.wrapping_add(7),
                colon.wrapping_add(9),
            ))
        } else {
            0
        };
        t.ms = hours
            .saturating_mul(3_600_000)
            .saturating_add(minutes.saturating_mul(60_000))
            .saturating_add(seconds.saturating_mul(1_000))
            .saturating_add(fraction);
        return;
    }
    let result = atoi(raw) as i32;
    if form == LegacyFormat::Frame {
        t.frame = i64::from(result);
    } else if form == LegacyFormat::Mdvd {
        t.frame = i64::from(result);
        t.ms = i64::from(((result as f32) / 23.976f32 * 1000.0f32) as i32);
        if t.frame < 0 {
            t.frame = 0;
        }
    } else {
        t.ms = i64::from(result).saturating_mul(100);
    }
}

pub(crate) fn raw_time(t: &mut LegacyTime, mut ft: LegacyFormat) -> Vec<u8> {
    if ft == LegacyFormat::Plain {
        ft = t.form;
    }
    if (ft as i32) < (LegacyFormat::Srt as i32) {
        return ass_time_text(t.ms).into_bytes();
    }
    if ft == LegacyFormat::Tmp {
        return tmp_time_text(t.ms);
    }
    if ft == LegacyFormat::Srt {
        return srt_time_text(t.ms);
    }
    if ft == LegacyFormat::Mdvd && t.frame == 0 && t.ms != 0 {
        t.frame = ((t.ms as f32) * (25.0f32 / 1000.0f32)).ceil() as i64;
    }
    if ft != LegacyFormat::Mpl2 {
        t.frame.to_string().into_bytes()
    } else {
        (((t.ms as f32) * (10.0f32 / 1000.0f32)).ceil() as i64)
            .to_string()
            .into_bytes()
    }
}

fn change_format(t: &mut LegacyTime, format: LegacyFormat, fps: f32) {
    if format == t.form {
        return;
    }
    if format == LegacyFormat::Ass {
        t.ms = (t.ms / 10) * 10;
    }
    if format == LegacyFormat::Mdvd && t.form != LegacyFormat::Frame {
        let rate = if fps.is_finite() && fps > 0.0 {
            fps
        } else {
            23.976
        };
        t.frame = ((t.ms as f32) * (rate / 1000.0f32)).ceil() as i64;
    }
    t.form = format;
}

fn time_digits(s: &[u8], mut pos: usize) -> usize {
    while pos < s.len() && (s[pos].is_ascii_digit() || s[pos] == b'-') {
        pos += 1;
    }
    pos
}

fn match_bracketed(s: &[u8], open: u8, close: u8) -> Option<(&[u8], &[u8], &[u8])> {
    if s.first() != Some(&open) {
        return None;
    }
    let a = time_digits(s, 1);
    if a == 1 || a >= s.len() || s[a] != close || a + 1 >= s.len() || s[a + 1] != open {
        return None;
    }
    let b = time_digits(s, a + 2);
    if b >= s.len() || s[b] != close {
        return None;
    }
    let first = &s[1..a];
    let second = &s[a + 2..b];
    let mut e = b + 1;
    while e < s.len() && s[e] != b'\r' && s[e] != b'\n' {
        e += 1;
    }
    Some((first, second, &s[b + 1..e]))
}

fn match_tmp(s: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut pos = 0;
    let mut out = Vec::new();
    for field in 0..3 {
        let from = pos;
        while pos < s.len() && s[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == from || pos >= s.len() {
            return None;
        }
        let sep = s[pos];
        let ok = if field < 2 {
            matches!(sep, b':' | b';')
        } else {
            matches!(sep, b':' | b';' | b',' | b' ')
        };
        if !ok {
            return None;
        }
        if field > 0 {
            out.push(b':');
        }
        out.extend_from_slice(&s[from..pos]);
        pos += 1;
    }
    let mut e = pos;
    while e < s.len() && s[e] != b'\r' && s[e] != b'\n' {
        e += 1;
    }
    Some((out, &s[pos..e]))
}

pub(crate) fn set_raw(ldial: &[u8]) -> Dialogue {
    let mut d = Dialogue::default();
    if ldial.starts_with(b"Dialogue") || ldial.starts_with(b"Comment") {
        let tokens: Vec<&[u8]> = if ldial.is_empty() {
            Vec::new()
        } else {
            ldial.split(|&b| b == b',').collect()
        };
        if tokens.len() >= 9 {
            d.comment = !tokens[0].starts_with(b"Dialogue");
            let first = tokens[0];
            if find(first, b"arked=").is_none() {
                d.layer = first
                    .iter()
                    .position(|&b| b == b' ')
                    .map_or(0, |space| atoi(&first[space + 1..]));
            } else if let Some(eq) = first.iter().rposition(|&b| b == b'=') {
                d.layer = atoi(&first[eq + 1..]);
            }
            d.format = LegacyFormat::Ass;
            set_raw_time(&mut d.start, tokens[1], LegacyFormat::Ass);
            set_raw_time(&mut d.end, tokens[2], LegacyFormat::Ass);
            d.style = tokens[3].to_vec();
            let mut markers = Line::default();
            d.actor = actor_markers(tokens[4], &mut markers);
            d.bookmark = markers.bookmark;
            d.visibility = markers.visibility;
            d.group = markers.group;
            d.outer_groups = markers.outer_groups().to_vec();
            d.margin_left = atoi(tokens[5]);
            d.margin_right = atoi(tokens[6]);
            d.margin_vertical = atoi(tokens[7]);
            d.effect = trim(tokens[8]).to_vec();
            let mut pos = Some(0usize);
            for _ in 0..9 {
                if let Some(cur) = pos {
                    pos = ldial[cur..]
                        .iter()
                        .position(|&b| b == b',')
                        .map(|off| cur + off + 1);
                }
            }
            d.text = pos.map_or_else(Vec::new, |p| trim(&ldial[p..]).to_vec());
            return d;
        }
    }
    d.layer = 0;
    d.margin_left = 0;
    d.margin_right = 0;
    d.margin_vertical = 0;
    if find(ldial, b" --> ").is_some() {
        d.format = LegacyFormat::Srt;
        let space = ldial.iter().position(|&b| b == b' ').unwrap_or(ldial.len());
        set_raw_time(&mut d.start, &ldial[..space], LegacyFormat::Srt);
        let eend = ldial.get(space + 1..).unwrap_or(&[]);
        let eend = eend
            .iter()
            .position(|&b| b == b' ')
            .and_then(|next| eend.get(next + 1..))
            .unwrap_or(&[]);
        let newline = eend.iter().position(|&b| b == b'\n');
        let end_slice = newline.map_or(eend, |nl| &eend[..nl]);
        set_raw_time(&mut d.end, trim_right(end_slice), LegacyFormat::Srt);
        let mut text = newline.map_or_else(Vec::new, |nl| eend[nl + 1..].to_vec());
        text.retain(|&b| b != b'\r');
        replace_all(&mut text, b"\n", b"\\N");
        d.text = text;
    } else if let Some((first, second, rest)) = match_bracketed(ldial, b'{', b'}') {
        d.format = LegacyFormat::Mdvd;
        set_raw_time(&mut d.start, first, LegacyFormat::Mdvd);
        set_raw_time(&mut d.end, second, LegacyFormat::Mdvd);
        d.text = trim_left(rest).to_vec();
    } else if let Some((first, second, rest)) = match_bracketed(ldial, b'[', b']') {
        d.format = LegacyFormat::Mpl2;
        set_raw_time(&mut d.start, first, LegacyFormat::Mpl2);
        set_raw_time(&mut d.end, second, LegacyFormat::Mpl2);
        d.text = trim_left(rest).to_vec();
    } else if let Some((tmp_time, rest)) = match_tmp(ldial) {
        d.format = LegacyFormat::Tmp;
        set_raw_time(&mut d.start, &tmp_time, LegacyFormat::Tmp);
        d.text = trim_left(rest).to_vec();
    } else if ldial.starts_with(b";")
        || (ldial.starts_with(b"{")
            && ldial.ends_with(b"}")
            && ldial.iter().filter(|&&b| b == b'{').count() == 1
            && ldial.iter().filter(|&&b| b == b'}').count() == 1)
    {
        d.non_dialogue = true;
        d.comment = true;
        d.style = b"Default".to_vec();
        d.text = trim_right(ldial).to_vec();
        d.format = LegacyFormat::Ass;
        d.visibility = LineVisibility::Hidden;
    } else {
        d.format = LegacyFormat::Plain;
        d.style = b"Default".to_vec();
        let mut text = ldial.to_vec();
        text.retain(|&b| b != b'\r');
        replace_all(&mut text, b"\n", b"\\N");
        d.text = trim_right(&text).to_vec();
    }
    d
}

fn starts_with_char(text: &[u8], ch: u8, skip_blocks: bool) -> Option<usize> {
    let mut block = false;
    for (i, &c) in text.iter().enumerate() {
        if skip_blocks && c == b'{' {
            block = true;
        } else if skip_blocks && c == b'}' {
            block = false;
        } else if is_space(c) || block {
            continue;
        } else if c == ch {
            return Some(i);
        } else {
            return None;
        }
    }
    None
}

fn ends_with_char(text: &[u8], pos: usize, ch: u8) -> Option<usize> {
    let mut block = false;
    for i in (0..pos).rev() {
        let c = text[i];
        if c == b'{' {
            block = false;
        } else if c == b'}' {
            block = true;
        } else if is_space(c) || block {
            continue;
        } else if c == ch {
            return Some(i);
        } else {
            return None;
        }
    }
    None
}

fn replace_slashes_to_italics(text: &mut Vec<u8>) {
    let mut copy = text.clone();
    let mut diff: isize = 0;
    loop {
        let text_pos = copy.iter().position(|&b| b == b'|').unwrap_or(copy.len());
        if let Some(slash_pos) = starts_with_char(&copy, b'/', true) {
            let at = (slash_pos as isize + diff) as usize;
            text.splice(at..at + 1, b"{\\i1}".iter().copied());
            diff += 4;
        }
        if let Some(slash_pos) = ends_with_char(&copy, text_pos, b'/') {
            let at = (slash_pos as isize + diff) as usize;
            text.remove(at);
            diff -= 1;
        }
        let next = text_pos + 1;
        if next >= copy.len() {
            break;
        }
        diff += next as isize;
        copy = copy[next..].to_vec();
    }
}

fn add_reset_on_mdvd_wraps(text: &mut Vec<u8>, prefix: &[u8]) {
    let mut copy = text.clone();
    let mut diff = 0usize;
    let mut need_add_prefix = true;
    let add_prefixes = !prefix.is_empty();
    loop {
        let pipe = copy.iter().position(|&b| b == b'|');
        if need_add_prefix && add_prefixes {
            let mut block = Vec::with_capacity(prefix.len() + 2);
            block.push(b'{');
            block.extend_from_slice(prefix);
            block.push(b'}');
            text.splice(diff..diff, block);
            diff += prefix.len() + 2;
            need_add_prefix = false;
        }
        let Some(text_pos) = pipe else {
            break;
        };
        if starts_with_char(&copy, b'{', false).is_some() {
            let at = text_pos + diff;
            text.splice(at..at, b"{\\r}".iter().copied());
            need_add_prefix = true;
            diff += 4;
        }
        let next = text_pos + 1;
        diff += next;
        if next >= copy.len() {
            break;
        }
        copy = copy[next..].to_vec();
    }
}

pub(crate) fn has_drawing(text: &[u8]) -> bool {
    let mut pos = 0;
    while let Some(rel) = find(&text[pos..], b"\\p") {
        let p = pos + rel;
        if text.get(p + 2).is_some_and(u8::is_ascii_digit) {
            return true;
        }
        pos = p + 1;
    }
    false
}

fn replace_sequence(
    text: &mut Vec<u8>,
    classes: &[&[u8]],
    capture: usize,
    icase: bool,
    mut make: impl FnMut(u8) -> Vec<u8>,
) {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let matched = i + classes.len() <= text.len()
            && classes.iter().enumerate().all(|(k, cls)| {
                let c = text[i + k];
                cls.iter().any(|&target| {
                    if icase {
                        c.eq_ignore_ascii_case(&target)
                    } else {
                        c == target
                    }
                })
            });
        if matched {
            out.extend_from_slice(&make(text[i + capture]));
            i += classes.len();
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    *text = out;
}

pub(crate) fn convert_dialogue(
    d: &mut Dialogue,
    target: LegacyFormat,
    conversion: &PasteConversion,
) {
    if d.format == LegacyFormat::Plain && target == LegacyFormat::Ass {
        return;
    }
    if d.format == LegacyFormat::Tmp && d.end.ms == 0 {
        d.end = d.start;
        d.end.ms += 2000;
    }
    change_format(&mut d.start, target, conversion.fps);
    change_format(&mut d.end, target, conversion.fps);
    if (target as i32) < (LegacyFormat::Srt as i32) {
        d.layer = 0;
        d.style = conversion.style.clone();
        d.actor.clear();
        d.margin_left = 0;
        d.margin_right = 0;
        d.margin_vertical = 0;
        d.effect.clear();
        let mut tmp = d.text.clone();
        if d.format != LegacyFormat::Srt {
            replace_sequence(&mut tmp, &[b"{", b"y", b":+", b"ib", b"}"], 3, true, |c| {
                vec![b'{', b'\\', c, b'1', b'}']
            });
            replace_delimited(&mut tmp, b'{', b"f:", b'}', b'}', true, |v| {
                let mut out = b"{\\fn".to_vec();
                out.extend_from_slice(v);
                out.push(b'}');
                out
            });
            replace_delimited(&mut tmp, b'{', b"s:", b'}', b'}', true, |v| {
                let mut out = b"{\\fs".to_vec();
                out.extend_from_slice(v);
                out.push(b'}');
                out
            });
            replace_delimited(&mut tmp, b'{', b"c:$", b'}', b'}', true, |v| {
                let mut out = b"{\\1c&H".to_vec();
                out.extend_from_slice(v);
                out.extend_from_slice(b"&}");
                out
            });
            d.text = tmp;
            replace_slashes_to_italics(&mut d.text);
            add_reset_on_mdvd_wraps(&mut d.text, &conversion.prefix);
            replace_all(&mut d.text, b"|", b"\\N");
            replace_all(&mut d.text, b"}{", b"");
        } else {
            replace_sequence(&mut tmp, &[b"<", b"ibu", b">"], 1, false, |c| {
                vec![b'{', b'\\', c, b'1', b'}']
            });
            replace_sequence(&mut tmp, &[b"<", b"/", b"ibu", b">"], 2, false, |c| {
                vec![b'{', b'\\', c, b'0', b'}']
            });
            replace_all(&mut tmp, b"<br>", b"\\N");
            let mut full = conversion.prefix.clone();
            full.extend_from_slice(&tmp);
            d.text = full;
        }
    } else if (d.format as i32) < (LegacyFormat::Srt as i32) {
        let mut tmp = d.text.clone();
        replace_all(&mut tmp, b"\\h", b" ");
        if has_drawing(&tmp) {
            d.text.clear();
            d.format = target;
            return;
        }
        if target == LegacyFormat::Srt {
            replace_sequence(&mut tmp, &[b"\\", b"ibu", b"1"], 1, false, |c| {
                vec![b'}', b'<', c, b'>', b'{']
            });
            replace_sequence(&mut tmp, &[b"\\", b"ibu", b"0"], 1, false, |c| {
                vec![b'}', b'<', b'/', c, b'>', b'{']
            });
        }
        remove_blocks(&mut tmp, b'{', b'}');
        if target != LegacyFormat::Srt {
            replace_all(&mut tmp, b"\\N", b"|");
        }
        d.text = tmp;
    } else if d.format == LegacyFormat::Srt {
        let mut tmp = d.text.clone();
        replace_all(&mut tmp, b"\\N", b"|");
        replace_all(&mut tmp, b"<br>", b"|");
        if target == LegacyFormat::Mdvd {
            replace_all(&mut tmp, b"<i>", b"{y:i}");
            replace_all(&mut tmp, b"<b>", b"{y:b}");
        } else if target == LegacyFormat::Mpl2 {
            replace_all(&mut tmp, b"<i>", b"/");
        }
        remove_blocks(&mut tmp, b'<', b'>');
        d.text = tmp;
    } else if target == LegacyFormat::Srt {
        replace_all(&mut d.text, b"|", b"\\N");
    } else if d.format == LegacyFormat::Mdvd && target == LegacyFormat::Mpl2 {
        replace_all(&mut d.text, b"{y:i}", b"/");
        remove_blocks(&mut d.text, b'{', b'}');
    } else if d.format == LegacyFormat::Mpl2 && target == LegacyFormat::Mdvd {
        replace_all(&mut d.text, b"/", b"{y:i}");
    } else if d.format == LegacyFormat::Mdvd {
        remove_blocks(&mut d.text, b'{', b'}');
    } else if d.format == LegacyFormat::Mpl2 {
        d.text.retain(|&b| b != b'/');
    }
    d.format = target;
}

pub(crate) fn from_line(line: &Line, format: SubtitleFormat) -> Dialogue {
    let form = LegacyFormat::from_subtitle_format(format);
    Dialogue {
        format: form,
        comment: line.comment,
        non_dialogue: false,
        layer: line.layer.value,
        start: LegacyTime {
            ms: line.start.value.microseconds() / 1000,
            frame: line.start_frame().unwrap_or(0),
            form,
        },
        end: LegacyTime {
            ms: line.end.value.microseconds() / 1000,
            frame: line.end_frame().unwrap_or(0),
            form,
        },
        style: line.style.to_vec(),
        actor: line.actor.clone(),
        bookmark: line.bookmark,
        visibility: line.visibility,
        group: line.group,
        outer_groups: line.outer_groups().to_vec(),
        margin_left: line.margin_left.value,
        margin_right: line.margin_right.value,
        margin_vertical: line.margin_vertical.value,
        effect: line.effect.clone(),
        text: line.text.clone(),
        translation: line.translation().to_vec(),
    }
}

pub(crate) fn to_line(d: &Dialogue, format: SubtitleFormat) -> Line {
    let mut line = Line {
        comment: d.comment,
        style: d.style.clone().into(),
        actor: d.actor.clone(),
        bookmark: d.bookmark,
        visibility: d.visibility,
        group: d.group,
        effect: d.effect.clone(),
        text: d.text.clone(),
        ..Line::default()
    };
    line.set_outer_groups(d.outer_groups.clone());
    line.set_translation(d.translation.clone());
    line.layer.value = d.layer;
    line.start.value = DocumentTime::from_microseconds(d.start.ms.saturating_mul(1000));
    line.end.value = DocumentTime::from_microseconds(d.end.ms.saturating_mul(1000));
    if format == SubtitleFormat::MicroDvd {
        line.set_start_frame(Some(d.start.frame));
        line.set_end_frame(Some(d.end.frame));
    }
    line.margin_left.value = d.margin_left;
    line.margin_right.value = d.margin_right;
    line.margin_vertical.value = d.margin_vertical;
    line
}

pub(crate) fn get_raw(mut d: Dialogue, line: &Line, translation: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if (d.format as i32) < (LegacyFormat::Srt as i32) {
        let mut view = line.view();
        if translation {
            view.text = line.translation();
        }
        ass_line_text(line, &view, b"", &mut out);
    } else if d.format == LegacyFormat::Mdvd {
        out.push(b'{');
        out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Mdvd));
        out.extend_from_slice(b"}{");
        out.extend_from_slice(&raw_time(&mut d.end, LegacyFormat::Mdvd));
        out.push(b'}');
        out.extend_from_slice(&d.text);
    } else if d.format == LegacyFormat::Mpl2 {
        out.push(b'[');
        out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Mpl2));
        out.extend_from_slice(b"][");
        out.extend_from_slice(&raw_time(&mut d.end, LegacyFormat::Mpl2));
        out.push(b']');
        out.extend_from_slice(&d.text);
    } else if d.format == LegacyFormat::Tmp {
        out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Tmp));
        out.push(b':');
        out.extend_from_slice(&d.text);
    } else {
        let mut text = d.text.clone();
        replace_all(&mut text, b"\\N", b"\r\n");
        out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Srt));
        out.extend_from_slice(b" --> ");
        out.extend_from_slice(&raw_time(&mut d.end, LegacyFormat::Srt));
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&text);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

fn get_cols(mut d: Dialogue, mut cols: u32, translation: bool) -> Vec<u8> {
    let mut text = if translation {
        d.translation.clone()
    } else {
        d.text.clone()
    };
    if cols & column::TEXT_WITHOUT_TAGS != 0 {
        replace_delimited(&mut text, b'{', b"", b'}', b'{', false, |_| Vec::new());
        cols |= column::TEXT;
    }
    let mut out = Vec::new();
    if (d.format as i32) < (LegacyFormat::Srt as i32) {
        if cols & column::LAYER != 0 {
            out.extend_from_slice(d.layer.to_string().as_bytes());
            out.push(b',');
        }
        if cols & column::START != 0 {
            out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Plain));
            out.push(b',');
        }
        if cols & column::END != 0 {
            out.extend_from_slice(&raw_time(&mut d.end, LegacyFormat::Plain));
            out.push(b',');
        }
        if cols & column::STYLE != 0 {
            out.extend_from_slice(&d.style);
            out.push(b',');
        }
        if cols & column::ACTOR != 0 {
            out.extend_from_slice(&d.actor);
            out.push(b',');
        }
        if cols & column::MARGIN_LEFT != 0 {
            out.extend_from_slice(d.margin_left.to_string().as_bytes());
            out.push(b',');
        }
        if cols & column::MARGIN_RIGHT != 0 {
            out.extend_from_slice(d.margin_right.to_string().as_bytes());
            out.push(b',');
        }
        if cols & column::MARGIN_VERTICAL != 0 {
            out.extend_from_slice(d.margin_vertical.to_string().as_bytes());
            out.push(b',');
        }
        if cols & column::EFFECT != 0 {
            out.extend_from_slice(&d.effect);
            out.push(b',');
        }
        if cols & column::TEXT != 0 {
            out.extend_from_slice(&text);
        }
    } else if d.format == LegacyFormat::Mdvd || d.format == LegacyFormat::Mpl2 {
        let (open, close) = if d.format == LegacyFormat::Mdvd {
            (b'{', b'}')
        } else {
            (b'[', b']')
        };
        if cols & column::START != 0 {
            out.push(open);
            out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Plain));
            out.push(close);
        }
        if cols & column::END != 0 {
            out.push(open);
            out.extend_from_slice(&raw_time(&mut d.end, LegacyFormat::Plain));
            out.push(close);
        }
        if cols & column::TEXT != 0 {
            out.extend_from_slice(&text);
        }
    } else if d.format == LegacyFormat::Tmp {
        if cols & column::START != 0 {
            out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Plain));
            out.push(b':');
        }
        if cols & column::TEXT != 0 {
            out.extend_from_slice(&text);
        }
    } else {
        replace_all(&mut text, b"\\N", b"\r\n");
        if cols & column::START != 0 {
            out.extend_from_slice(&raw_time(&mut d.start, LegacyFormat::Plain));
        }
        if cols & column::END != 0 {
            if cols & column::START != 0 {
                out.extend_from_slice(b" --> ");
            }
            out.extend_from_slice(&raw_time(&mut d.end, LegacyFormat::Plain));
            if cols & column::TEXT != 0 {
                out.extend_from_slice(b"\r\n");
            }
        }
        if cols & column::TEXT != 0 {
            out.extend_from_slice(&text);
        }
    }
    out.extend_from_slice(b"\r\n");
    out
}

fn is_number(s: &[u8]) -> bool {
    s.iter().all(u8::is_ascii_digit)
}

pub fn clipboard_rows<L: Borrow<Line> + Clone + LinePayload>(
    document: &Document<L>,
    lines: &[LineId],
    translation_mode: bool,
    number_srt_cues: bool,
) -> Vec<u8> {
    let mut rows: FxHashMap<u64, usize> = FxHashMap::default();
    for (idx, line) in document.lines().enumerate() {
        rows.insert(line.borrow().id.0, idx);
    }
    let format = document.parts().format;
    let mut out = Vec::new();
    for &id in lines {
        let Some(entry) = document.line(id) else {
            continue;
        };
        let line = entry.borrow();
        if number_srt_cues
            && format == SubtitleFormat::Srt
            && let Some(&row) = rows.get(&id.0)
        {
            out.extend_from_slice((row + 1).to_string().as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        let translation = translation_mode && !line.translation().is_empty();
        out.extend_from_slice(&get_raw(from_line(line, format), line, translation));
    }
    out
}

pub fn clipboard_columns<L: Borrow<Line> + Clone + LinePayload>(
    document: &Document<L>,
    lines: &[LineId],
    columns: u32,
    translation_mode: bool,
) -> Vec<u8> {
    let format = document.parts().format;
    let mut out = Vec::new();
    for &id in lines {
        let Some(entry) = document.line(id) else {
            continue;
        };
        let line = entry.borrow();
        let translation = translation_mode && !line.translation().is_empty();
        out.extend_from_slice(&get_cols(from_line(line, format), columns, translation));
    }
    out
}

/// One line of `format` from a raw row of any subtitle format.
pub fn line_from_raw(raw: &[u8], format: SubtitleFormat, conversion: &PasteConversion) -> Line {
    let mut d = set_raw(raw);
    let target = LegacyFormat::from_subtitle_format(format);
    if d.format != target {
        convert_dialogue(&mut d, target, conversion);
    }
    to_line(&d, format)
}

pub fn parse_clipboard_rows(
    text: &[u8],
    format: SubtitleFormat,
    conversion: &PasteConversion,
    into_translation: bool,
) -> Vec<Line> {
    let mut tokens: Vec<&[u8]> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let mut j = i;
        while j < text.len() && text[j] != b'\n' && text[j] != b'\r' {
            j += 1;
        }
        if j > i {
            tokens.push(&text[i..j]);
        }
        i = j + 1;
    }
    let mut out = Vec::new();
    let mut next = 0usize;
    let mut pending: Vec<u8> = Vec::new();
    let target = LegacyFormat::from_subtitle_format(format);
    while next < tokens.len() {
        let mut token = if pending.is_empty() {
            let t = trim(tokens[next]).to_vec();
            next += 1;
            t
        } else {
            pending.clone()
        };
        if is_number(&token) {
            token.clear();
            while next < tokens.len() {
                pending = trim(tokens[next]).to_vec();
                next += 1;
                if is_number(&pending) {
                    break;
                }
                token.extend_from_slice(b"\r\n");
                token.extend_from_slice(&pending);
            }
        }
        let mut d = set_raw(&token);
        if d.format == LegacyFormat::Plain {
            d.end = d.start;
        }
        if into_translation {
            d.translation = d.text.clone();
        }
        if d.format != target {
            convert_dialogue(&mut d, target, conversion);
        }
        if d.non_dialogue {
            d.non_dialogue = false;
            d.comment = false;
        }
        out.push(to_line(&d, format));
    }
    out
}
