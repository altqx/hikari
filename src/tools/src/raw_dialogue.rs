use hikari_ass::{ass_line_text, ass_time_text};
use hikari_document::SubtitleDocument;
use hikari_subtitle::{
    DocumentTime, GroupMarker, IntField, Line, LineFields, LineId, LineVisibility, SharedLine,
    SubtitleFormat, TimeField,
};

pub const COLUMN_STYLE: u32 = 8;
pub const COLUMN_ACTOR: u32 = 16;
pub const COLUMN_EFFECT: u32 = 256;
pub const COLUMN_TEXT: u32 = 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RawDialogueFields {
    pub comment: bool,
    pub style: Vec<u8>,
    pub actor: Vec<u8>,
    pub effect: Vec<u8>,
    pub text: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawFormat {
    Plain = 0,
    Ass = 1,
    Srt = 2,
    Tmp = 3,
    Mdvd = 4,
    Mpl2 = 5,
}

#[derive(Debug, Clone, Copy)]
struct LegacyTime {
    ms: i64,
    frame: i64,
    form: RawFormat,
}

impl Default for LegacyTime {
    fn default() -> Self {
        Self {
            ms: 0,
            frame: 0,
            form: RawFormat::Ass,
        }
    }
}

struct Dialogue {
    format: RawFormat,
    non_dialogue: bool,
    comment: bool,
    layer: i64,
    start: LegacyTime,
    end: LegacyTime,
    style: Vec<u8>,
    actor: Vec<u8>,
    bookmark: bool,
    visibility: LineVisibility,
    group: GroupMarker,
    outer_groups: Vec<GroupMarker>,
    margin_left: i64,
    margin_right: i64,
    margin_vertical: i64,
    effect: Vec<u8>,
    text: Vec<u8>,
    translation: Vec<u8>,
}

impl Default for Dialogue {
    fn default() -> Self {
        Self {
            format: RawFormat::Ass,
            non_dialogue: false,
            comment: false,
            layer: 0,
            start: LegacyTime::default(),
            end: LegacyTime {
                ms: 5000,
                frame: 0,
                form: RawFormat::Ass,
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

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
}

fn trim_left(s: &[u8]) -> &[u8] {
    let i = s.iter().position(|&b| !is_space(b)).unwrap_or(s.len());
    &s[i..]
}

fn trim_right(s: &[u8]) -> &[u8] {
    let end = s
        .iter()
        .rposition(|&b| !is_space(b))
        .map_or(0, |idx| idx + 1);
    &s[..end]
}

fn trim(s: &[u8]) -> &[u8] {
    trim_right(trim_left(s))
}

fn atoi_legacy(s: &[u8]) -> i64 {
    let s = trim_left(s);
    if s.is_empty() {
        return 0;
    }
    let (neg, rest) = match s[0] {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let mut value: i64 = 0;
    for &b in rest {
        if !b.is_ascii_digit() {
            break;
        }
        value = value.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    let signed = if neg { value.saturating_neg() } else { value };
    i64::from(signed as i32)
}

fn wx_substring(s: &[u8], from: usize, to: usize) -> &[u8] {
    if from >= s.len() || to < from {
        return &[];
    }
    let end = (to + 1).min(s.len());
    &s[from..end]
}

pub(crate) fn srt_time_text(ms: i64) -> Vec<u8> {
    let ms = ms.max(0);
    let hours = ms / 3_600_000;
    let minutes = (ms / 60_000) % 60;
    let seconds = (ms / 1_000) % 60;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}").into_bytes()
}

pub(crate) fn tmp_time_text(ms: i64) -> Vec<u8> {
    let ms = ms.max(0);
    let hours = ms / 3_600_000;
    let minutes = (ms / 60_000) % 60;
    let seconds = (ms / 1_000) % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}").into_bytes()
}

pub(crate) fn raw_time_field(
    time: &TimeField,
    frame: Option<i64>,
    format: SubtitleFormat,
) -> Vec<u8> {
    let ms = time.value.microseconds() / 1000;
    match format {
        SubtitleFormat::Srt => srt_time_text(ms),
        SubtitleFormat::TmPlayer => tmp_time_text(ms),
        SubtitleFormat::MicroDvd => {
            let mut f = frame.unwrap_or(0);
            if f == 0 && ms != 0 {
                f = ((ms as f32) * (25.0_f32 / 1000.0_f32)).ceil() as i64;
            }
            f.to_string().into_bytes()
        }
        SubtitleFormat::Mpl2 => (((ms as f32) * (10.0_f32 / 1000.0_f32)).ceil() as i64)
            .to_string()
            .into_bytes(),
        SubtitleFormat::Ass | SubtitleFormat::PlainText => ass_time_text(ms).into_bytes(),
    }
}

fn set_raw_time(t: &mut LegacyTime, raw_text: &[u8], form: RawFormat) {
    t.form = form;
    let raw = trim_right(raw_text);
    if raw.is_empty() {
        t.ms = 0;
        t.frame = 0;
        return;
    }
    if (form as i32) < (RawFormat::Mdvd as i32) {
        let Some(colon) = raw.iter().position(|&b| b == b':') else {
            t.ms = 0;
            return;
        };
        let hours = if colon == 0 {
            0
        } else {
            atoi_legacy(wx_substring(raw, 0, colon - 1))
        };
        let minutes = atoi_legacy(wx_substring(raw, colon + 1, colon + 2));
        let seconds = atoi_legacy(wx_substring(raw, colon + 4, colon + 5));
        let fraction = if (form as i32) < (RawFormat::Srt as i32) {
            atoi_legacy(wx_substring(raw, colon + 7, colon + 8)) * 10
        } else if form == RawFormat::Srt {
            atoi_legacy(wx_substring(raw, colon + 7, colon + 9))
        } else {
            0
        };
        t.ms = hours * 3_600_000 + minutes * 60_000 + seconds * 1_000 + fraction;
        return;
    }
    let result = atoi_legacy(raw);
    if form == RawFormat::Mdvd {
        t.frame = result.max(0);
        t.ms = i64::from(((result as f32 / 23.976_f32) * 1000.0_f32) as i32);
    } else {
        t.ms = result * 100;
    }
}

fn format_legacy_time(t: &mut LegacyTime, ft: RawFormat) -> Vec<u8> {
    let ft = if ft == RawFormat::Plain { t.form } else { ft };
    match ft {
        RawFormat::Plain | RawFormat::Ass => ass_time_text(t.ms).into_bytes(),
        RawFormat::Tmp => tmp_time_text(t.ms),
        RawFormat::Srt => srt_time_text(t.ms),
        RawFormat::Mdvd => {
            if t.frame == 0 && t.ms != 0 {
                t.frame = ((t.ms as f32) * (25.0_f32 / 1000.0_f32)).ceil() as i64;
            }
            t.frame.to_string().into_bytes()
        }
        RawFormat::Mpl2 => (((t.ms as f32) * (10.0_f32 / 1000.0_f32)).ceil() as i64)
            .to_string()
            .into_bytes(),
    }
}

fn parse_actor_markers(mut raw: &[u8], out: &mut Dialogue) -> Vec<u8> {
    if let Some(rest) = raw.strip_prefix(b"[bookmark]") {
        out.bookmark = true;
        raw = rest;
    }
    if let Some(rest) = raw.strip_prefix(b"[hidden]") {
        out.visibility = LineVisibility::Hidden;
        raw = rest;
    } else if let Some(rest) = raw.strip_prefix(b"[visible]") {
        out.visibility = LineVisibility::Visible;
        raw = rest;
    }
    loop {
        let marker = if let Some(rest) = raw.strip_prefix(b"[tree_description]") {
            raw = rest;
            Some(GroupMarker::Description)
        } else if let Some(rest) = raw.strip_prefix(b"[tree_opened]") {
            raw = rest;
            Some(GroupMarker::Opened)
        } else if let Some(rest) = raw.strip_prefix(b"[tree_closed]") {
            raw = rest;
            Some(GroupMarker::Closed)
        } else {
            None
        };
        let Some(marker) = marker else {
            break;
        };
        if out.group != GroupMarker::None {
            out.outer_groups.push(out.group);
        }
        out.group = marker;
    }
    raw.to_vec()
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
    let mut e = b + 1;
    while e < s.len() && s[e] != b'\r' && s[e] != b'\n' {
        e += 1;
    }
    Some((&s[1..a], &s[a + 2..b], &s[b + 1..e]))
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

fn replace_bytes(haystack: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn set_raw(ldial: &[u8]) -> Dialogue {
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
            if find_subslice(first, b"arked=").is_none() {
                d.layer = first
                    .iter()
                    .position(|&b| b == b' ')
                    .map_or(0, |sp| atoi_legacy(&first[sp + 1..]));
            } else if let Some(eq) = first.iter().rposition(|&b| b == b'=') {
                d.layer = atoi_legacy(&first[eq + 1..]);
            }
            d.format = RawFormat::Ass;
            set_raw_time(&mut d.start, tokens[1], RawFormat::Ass);
            set_raw_time(&mut d.end, tokens[2], RawFormat::Ass);
            d.style = tokens[3].to_vec();
            d.actor = parse_actor_markers(tokens[4], &mut d);
            d.margin_left = atoi_legacy(tokens[5]);
            d.margin_right = atoi_legacy(tokens[6]);
            d.margin_vertical = atoi_legacy(tokens[7]);
            d.effect = trim(tokens[8]).to_vec();
            let mut pos = 0;
            let mut found_all = true;
            for _ in 0..9 {
                if let Some(rel) = ldial[pos..].iter().position(|&b| b == b',') {
                    pos += rel + 1;
                } else {
                    found_all = false;
                    break;
                }
            }
            d.text = if found_all {
                trim(&ldial[pos..]).to_vec()
            } else {
                Vec::new()
            };
            return d;
        }
    }
    d.layer = 0;
    d.margin_left = 0;
    d.margin_right = 0;
    d.margin_vertical = 0;
    if find_subslice(ldial, b" --> ").is_some() {
        d.format = RawFormat::Srt;
        let space = ldial.iter().position(|&b| b == b' ').unwrap_or(ldial.len());
        set_raw_time(&mut d.start, &ldial[..space], RawFormat::Srt);
        let rest = if space < ldial.len() {
            &ldial[space + 1..]
        } else {
            &[]
        };
        let eend = rest
            .iter()
            .position(|&b| b == b' ')
            .map_or(&[][..], |next| &rest[next + 1..]);
        let newline = eend.iter().position(|&b| b == b'\n');
        let end_slice = newline.map_or(eend, |nl| &eend[..nl]);
        set_raw_time(&mut d.end, trim_right(end_slice), RawFormat::Srt);
        let text = newline.map_or(&[][..], |nl| &eend[nl + 1..]);
        let no_cr: Vec<u8> = text.iter().copied().filter(|&b| b != b'\r').collect();
        d.text = replace_bytes(&no_cr, b"\n", b"\\N");
    } else if let Some((first, second, rest)) = match_bracketed(ldial, b'{', b'}') {
        d.format = RawFormat::Mdvd;
        set_raw_time(&mut d.start, first, RawFormat::Mdvd);
        set_raw_time(&mut d.end, second, RawFormat::Mdvd);
        d.text = trim_left(rest).to_vec();
    } else if let Some((first, second, rest)) = match_bracketed(ldial, b'[', b']') {
        d.format = RawFormat::Mpl2;
        set_raw_time(&mut d.start, first, RawFormat::Mpl2);
        set_raw_time(&mut d.end, second, RawFormat::Mpl2);
        d.text = trim_left(rest).to_vec();
    } else if let Some((tmp_time, rest)) = match_tmp(ldial) {
        d.format = RawFormat::Tmp;
        set_raw_time(&mut d.start, &tmp_time, RawFormat::Tmp);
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
        d.format = RawFormat::Ass;
        d.visibility = LineVisibility::Hidden;
    } else {
        d.format = RawFormat::Plain;
        d.style = b"Default".to_vec();
        let no_cr: Vec<u8> = ldial.iter().copied().filter(|&b| b != b'\r').collect();
        let replaced = replace_bytes(&no_cr, b"\n", b"\\N");
        d.text = trim_right(&replaced).to_vec();
    }
    d
}

fn raw_format_from(format: SubtitleFormat) -> RawFormat {
    match format {
        SubtitleFormat::PlainText => RawFormat::Plain,
        SubtitleFormat::Ass => RawFormat::Ass,
        SubtitleFormat::Srt => RawFormat::Srt,
        SubtitleFormat::TmPlayer => RawFormat::Tmp,
        SubtitleFormat::MicroDvd => RawFormat::Mdvd,
        SubtitleFormat::Mpl2 => RawFormat::Mpl2,
    }
}

fn from_line(line: &Line, format: SubtitleFormat) -> Dialogue {
    let raw_fmt = raw_format_from(format);
    Dialogue {
        format: raw_fmt,
        non_dialogue: false,
        comment: line.comment,
        layer: line.layer.value,
        start: LegacyTime {
            ms: line.start.value.microseconds() / 1000,
            frame: line.start_frame.unwrap_or(0),
            form: raw_fmt,
        },
        end: LegacyTime {
            ms: line.end.value.microseconds() / 1000,
            frame: line.end_frame.unwrap_or(0),
            form: raw_fmt,
        },
        style: line.style.clone(),
        actor: line.actor.clone(),
        bookmark: line.bookmark,
        visibility: line.visibility,
        group: line.group,
        outer_groups: line.outer_groups.clone(),
        margin_left: line.margin_left.value,
        margin_right: line.margin_right.value,
        margin_vertical: line.margin_vertical.value,
        effect: line.effect.clone(),
        text: line.text.clone(),
        translation: line.translation.clone(),
    }
}

fn to_line(d: &Dialogue) -> Line {
    Line {
        comment: d.comment,
        layer: IntField {
            lexeme: Vec::new(),
            value: d.layer,
        },
        start: TimeField {
            lexeme: Vec::new(),
            value: DocumentTime::from_microseconds(d.start.ms * 1000),
        },
        end: TimeField {
            lexeme: Vec::new(),
            value: DocumentTime::from_microseconds(d.end.ms * 1000),
        },
        start_frame: (d.format == RawFormat::Mdvd).then_some(d.start.frame),
        end_frame: (d.format == RawFormat::Mdvd).then_some(d.end.frame),
        style: d.style.clone(),
        actor: d.actor.clone(),
        bookmark: d.bookmark,
        visibility: d.visibility,
        group: d.group,
        outer_groups: d.outer_groups.clone(),
        margin_left: IntField {
            lexeme: Vec::new(),
            value: d.margin_left,
        },
        margin_right: IntField {
            lexeme: Vec::new(),
            value: d.margin_right,
        },
        margin_vertical: IntField {
            lexeme: Vec::new(),
            value: d.margin_vertical,
        },
        effect: d.effect.clone(),
        text: d.text.clone(),
        translation: d.translation.clone(),
        ..Line::default()
    }
}

fn get_raw(mut d: Dialogue, line: &SharedLine, translation: bool) -> Vec<u8> {
    let mut out = Vec::new();
    match d.format {
        RawFormat::Plain | RawFormat::Ass => {
            let mut view = line.view();
            if translation {
                view.text = &line.translation;
            }
            ass_line_text(line, &view, b"", &mut out);
        }
        RawFormat::Mdvd => {
            out.push(b'{');
            out.extend_from_slice(&format_legacy_time(&mut d.start, RawFormat::Mdvd));
            out.extend_from_slice(b"}{");
            out.extend_from_slice(&format_legacy_time(&mut d.end, RawFormat::Mdvd));
            out.push(b'}');
            out.extend_from_slice(&d.text);
        }
        RawFormat::Mpl2 => {
            out.push(b'[');
            out.extend_from_slice(&format_legacy_time(&mut d.start, RawFormat::Mpl2));
            out.extend_from_slice(b"][");
            out.extend_from_slice(&format_legacy_time(&mut d.end, RawFormat::Mpl2));
            out.push(b']');
            out.extend_from_slice(&d.text);
        }
        RawFormat::Tmp => {
            out.extend_from_slice(&format_legacy_time(&mut d.start, RawFormat::Tmp));
            out.push(b':');
            out.extend_from_slice(&d.text);
        }
        RawFormat::Srt => {
            let text = replace_bytes(&d.text, b"\\N", b"\r\n");
            out.extend_from_slice(&format_legacy_time(&mut d.start, RawFormat::Srt));
            out.extend_from_slice(b" --> ");
            out.extend_from_slice(&format_legacy_time(&mut d.end, RawFormat::Srt));
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(&text);
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(b"\r\n");
    out
}

pub(crate) fn clipboard_rows_unnumbered(
    document: &SubtitleDocument,
    ids: &[LineId],
    translation_mode: bool,
) -> Vec<u8> {
    let format = document.parts().format;
    let mut out = Vec::new();
    for &id in ids {
        let Some(line) = document.line(id) else {
            continue;
        };
        let use_tl = translation_mode && !line.translation.is_empty();
        let d = from_line(line, format);
        out.extend_from_slice(&get_raw(d, line, use_tl));
    }
    out
}

pub(crate) fn raw_dialogue_fields(raw: &[u8]) -> RawDialogueFields {
    let d = set_raw(raw);
    RawDialogueFields {
        comment: d.comment,
        style: d.style,
        actor: d.actor,
        effect: d.effect,
        text: d.text,
    }
}

pub(crate) fn raw_dialogue_with_field(raw: &[u8], column: u32, value: &[u8]) -> Vec<u8> {
    let mut d = set_raw(raw);
    match column {
        COLUMN_STYLE => d.style = value.to_vec(),
        COLUMN_ACTOR => d.actor = value.to_vec(),
        COLUMN_EFFECT => d.effect = value.to_vec(),
        _ => d.text = value.to_vec(),
    }
    if d.non_dialogue {
        let mut out = d.text;
        out.extend_from_slice(b"\r\n");
        return out;
    }
    let line = SharedLine::new(to_line(&d));
    get_raw(d, &line, false)
}
