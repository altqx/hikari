use std::collections::{BTreeMap, BTreeSet};

use hikari_document::SubtitleDocument;
use hikari_subtitle::{Colour, LineId, StyleValues, decode_styles};

use crate::flat::{
    Flat, Flattener, PlayRes, Row, StyleMap, WHITE, clock, decimal, hex, identifier_for,
    joined_rows, leading_double, leading_int, look_of, padded, plain_row, play_res, positioned,
    rgb_of, rounded_div, uniform_colour, uniform_flag,
};
use crate::ttml::{ttml_losses, write_ttml};

/// Target subtitle format for [`export_document`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    Srt,
    WebVtt,
    Sbv,
    PlainText,
    MicroDvd,
    Mpl2,
    TMPlayer,
    Ttml,
    Dfxp,
    Srv3,
}

/// TTML export profile (`Netflix` keeps italics only, white centred text, top/bottom, frame timestamps).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TtmlProfile {
    #[default]
    Generic,
    Netflix,
}

/// Format-specific options passed to [`export_document`].
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    pub lines: Option<BTreeSet<LineId>>,
    pub merge_overlaps: bool,
    pub srt_font_colour: bool,
    pub srt_alignment_tags: bool,
    pub vtt_positions: bool,
    pub vtt_styles: bool,
    pub vtt_karaoke: bool,
    pub text_times: bool,
    pub text_actors: bool,
    pub ttml_profile: TtmlProfile,
    pub ttml_frames: bool,
    pub language: Vec<u8>,
    pub fps: f64,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            lines: None,
            merge_overlaps: false,
            srt_font_colour: false,
            srt_alignment_tags: true,
            vtt_positions: true,
            vtt_styles: true,
            vtt_karaoke: false,
            text_times: false,
            text_actors: false,
            ttml_profile: TtmlProfile::Generic,
            ttml_frames: false,
            language: Vec::new(),
            fps: 24_000.0 / 1_001.0,
        }
    }
}

/// Bitflag per kind of ASS feature dropped or approximated during export.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportLoss {
    Drawing = 1 << 0,
    Clip = 1 << 1,
    Transform = 1 << 2,
    Movement = 1 << 3,
    Fade = 1 << 4,
    Rotation = 1 << 5,
    Font = 1 << 6,
    Outline = 1 << 7,
    Colour = 1 << 8,
    Formatting = 1 << 9,
    Position = 1 << 10,
    Karaoke = 1 << 11,
    Effect = 1 << 12,
    Merged = 1 << 13,
}

impl ExportLoss {
    pub const fn bit(self) -> u32 {
        self as u32
    }
}

/// Per-line loss report emitted by [`export_document`] in document order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportLineNote {
    pub line: LineId,
    pub losses: u32,
}

impl ExportLineNote {
    pub const fn has(&self, loss: ExportLoss) -> bool {
        (self.losses & loss.bit()) != 0
    }
}

/// Encoded output, counts, loss report, or SRV3 refusal from [`export_document`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportResult {
    pub bytes: Vec<u8>,
    pub notes: Vec<ExportLineNote>,
    pub lines_written: usize,
    pub comments_skipped: usize,
    pub empty_skipped: usize,
    pub refusal: String,
}

fn losses_for(format: ExportFormat, o: &ExportOptions, f: &Flat<'_>) -> u32 {
    let mut l = f.dropped;
    let mut lose = |when: bool, loss: ExportLoss| {
        if when {
            l |= loss.bit();
        }
    };
    let carries_karaoke = format == ExportFormat::WebVtt && o.vtt_karaoke;
    lose(f.karaoke && !carries_karaoke, ExportLoss::Karaoke);
    match format {
        ExportFormat::Srt => {
            lose(f.strike_tag, ExportLoss::Formatting);
            lose(f.colour_tag && !o.srt_font_colour, ExportLoss::Colour);
            lose(
                f.pos.is_some() || (f.alignment != 2 && !o.srt_alignment_tags),
                ExportLoss::Position,
            );
        }
        ExportFormat::WebVtt => {
            lose(f.strike_tag, ExportLoss::Formatting);
            lose(f.colour_tag && !o.vtt_styles, ExportLoss::Colour);
            lose(positioned(f) && !o.vtt_positions, ExportLoss::Position);
        }
        ExportFormat::MicroDvd => {
            lose(
                f.formatting_tag
                    && f.rows.iter().any(|r| {
                        !uniform_flag(r, |lk| lk.italic)
                            || !uniform_flag(r, |lk| lk.bold)
                            || !uniform_flag(r, |lk| lk.underline)
                            || !uniform_flag(r, |lk| lk.strike)
                    }),
                ExportLoss::Formatting,
            );
            lose(
                f.colour_tag && !f.rows.iter().all(uniform_colour),
                ExportLoss::Colour,
            );
            lose(positioned(f), ExportLoss::Position);
        }
        ExportFormat::Mpl2 => {
            lose(
                f.formatting_tag
                    && f.rows.iter().any(|r| {
                        !uniform_flag(r, |lk| lk.italic)
                            || r.iter()
                                .any(|p| p.look.bold || p.look.underline || p.look.strike)
                    }),
                ExportLoss::Formatting,
            );
            lose(f.colour_tag, ExportLoss::Colour);
            lose(positioned(f), ExportLoss::Position);
        }
        ExportFormat::Sbv | ExportFormat::PlainText | ExportFormat::TMPlayer => {
            lose(f.formatting_tag, ExportLoss::Formatting);
            lose(f.colour_tag, ExportLoss::Colour);
            lose(positioned(f), ExportLoss::Position);
        }
        ExportFormat::Ttml | ExportFormat::Dfxp => return ttml_losses(o, f),
        ExportFormat::Srv3 => {}
    }
    l
}

fn band(f: &Flat<'_>) -> i32 {
    if f.alignment >= 7 {
        0
    } else if f.alignment >= 4 {
        1
    } else {
        2
    }
}

fn merged<'a>(cues: Vec<Flat<'a>>, losses: &mut BTreeMap<u64, u32>) -> Vec<Flat<'a>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < cues.len() {
        let mut j = i + 1;
        let mut end = cues[i].end_us;
        while j < cues.len() && cues[j].start_us < end {
            end = end.max(cues[j].end_us);
            j += 1;
        }
        if j == i + 1 {
            out.push(cues[i].clone());
            i += 1;
            continue;
        }
        let mut edges = Vec::with_capacity((j - i) * 2);
        for cue in &cues[i..j] {
            edges.push(cue.start_us);
            edges.push(cue.end_us);
            *losses.entry(cue.line.id.0).or_default() |= ExportLoss::Merged.bit();
        }
        edges.sort_unstable();
        edges.dedup();
        for pair in edges.windows(2) {
            let mut on: Vec<&Flat<'a>> = cues[i..j]
                .iter()
                .filter(|c| c.start_us <= pair[0] && c.end_us >= pair[1])
                .collect();
            if on.is_empty() {
                continue;
            }
            on.sort_by_key(|c| (band(c), c.order));
            let mut cue = on[0].clone();
            cue.start_us = pair[0];
            cue.end_us = pair[1];
            cue.alignment = 2;
            cue.pos = None;
            cue.rows.clear();
            for f in on {
                for row in &f.rows {
                    let mut copy = row.clone();
                    for p in &mut copy {
                        p.syllable_us = -1;
                    }
                    cue.rows.push(copy);
                }
            }
            out.push(cue);
        }
        i = j;
    }
    out
}

fn percent(v: f64) -> Vec<u8> {
    let mut out = decimal(v.clamp(0.0, 100.0));
    out.push(b'%');
    out
}

#[derive(Clone, PartialEq, Eq)]
struct Tag {
    open: Vec<u8>,
    close: Vec<u8>,
}

#[derive(Default)]
struct Markup {
    open: Vec<Tag>,
}

impl Markup {
    fn to(&mut self, out: &mut Vec<u8>, want: Vec<Tag>) {
        let mut same = 0usize;
        while same < self.open.len() && same < want.len() && self.open[same] == want[same] {
            same += 1;
        }
        for k in (same..self.open.len()).rev() {
            out.extend_from_slice(&self.open[k].close);
        }
        for tag in &want[same..] {
            out.extend_from_slice(&tag.open);
        }
        self.open = want;
    }

    fn close(&mut self, out: &mut Vec<u8>) {
        self.to(out, Vec::new());
    }
}

fn escaped_vtt(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for &c in text {
        match c {
            b'&' => out.extend_from_slice(b"&amp;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn write_srt(out: &mut Vec<u8>, cues: &[Flat<'_>], o: &ExportOptions) {
    for (idx, cue) in cues.iter().enumerate() {
        out.extend_from_slice((idx + 1).to_string().as_bytes());
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&clock(cue.start_us, 2, b','));
        out.extend_from_slice(b" --> ");
        out.extend_from_slice(&clock(cue.end_us, 2, b','));
        out.extend_from_slice(b"\r\n");
        if o.srt_alignment_tags && cue.alignment != 2 {
            out.extend_from_slice(b"{\\an");
            out.extend_from_slice(cue.alignment.to_string().as_bytes());
            out.push(b'}');
        }
        out.extend_from_slice(&joined_rows(cue, b"\r\n", |row| {
            let mut text = Vec::new();
            let mut markup = Markup::default();
            for p in row {
                let mut want = Vec::new();
                if p.look.bold {
                    want.push(Tag {
                        open: b"<b>".to_vec(),
                        close: b"</b>".to_vec(),
                    });
                }
                if p.look.italic {
                    want.push(Tag {
                        open: b"<i>".to_vec(),
                        close: b"</i>".to_vec(),
                    });
                }
                if p.look.underline {
                    want.push(Tag {
                        open: b"<u>".to_vec(),
                        close: b"</u>".to_vec(),
                    });
                }
                if o.srt_font_colour && p.look.colour != WHITE {
                    let mut open = b"<font color=\"#".to_vec();
                    open.extend_from_slice(&hex(p.look.colour, true));
                    open.extend_from_slice(b"\">");
                    want.push(Tag {
                        open,
                        close: b"</font>".to_vec(),
                    });
                }
                markup.to(&mut text, want);
                text.extend_from_slice(&p.text);
            }
            markup.close(&mut text);
            text
        }));
        out.extend_from_slice(b"\r\n\r\n");
    }
}

fn vtt_settings(f: &Flat<'_>, res: PlayRes) -> Vec<u8> {
    let h = ((f.alignment - 1) % 3) as usize;
    let v = ((f.alignment - 1) / 3) as usize;
    if let Some((px, py)) = f.pos {
        const LINE: [&[u8]; 3] = [b"end", b"center", b"start"];
        const POSITION: [&[u8]; 3] = [b"line-left", b"center", b"line-right"];
        const ALIGN: [&[u8]; 3] = [b"left", b"center", b"right"];
        let mut s = b" line:".to_vec();
        s.extend_from_slice(&percent(py * 100.0 / res.y));
        s.push(b',');
        s.extend_from_slice(LINE[v]);
        s.extend_from_slice(b" position:");
        s.extend_from_slice(&percent(px * 100.0 / res.x));
        s.push(b',');
        s.extend_from_slice(POSITION[h]);
        s.extend_from_slice(b" align:");
        s.extend_from_slice(ALIGN[h]);
        return s;
    }
    if f.alignment == 2 {
        return Vec::new();
    }
    let mut s = Vec::new();
    match v {
        0 => {
            s.extend_from_slice(b" line:");
            s.extend_from_slice(&percent(100.0 - f64::from(f.margin_v) * 100.0 / res.y));
            s.extend_from_slice(b",end");
        }
        1 => s.extend_from_slice(b" line:50%,center"),
        _ => {
            s.extend_from_slice(b" line:");
            s.extend_from_slice(&percent(f64::from(f.margin_v) * 100.0 / res.y));
            s.extend_from_slice(b",start");
        }
    }
    if h == 0 {
        s.extend_from_slice(b" position:");
        s.extend_from_slice(&percent(f64::from(f.margin_l) * 100.0 / res.x));
        s.extend_from_slice(b",line-left align:left");
    } else if h == 2 {
        s.extend_from_slice(b" position:");
        s.extend_from_slice(&percent(100.0 - f64::from(f.margin_r) * 100.0 / res.x));
        s.extend_from_slice(b",line-right align:right");
    }
    s
}

fn css_colour(c: Colour) -> Vec<u8> {
    if (c.a & 0xFF) == 0 {
        let mut out = vec![b'#'];
        out.extend_from_slice(&hex(rgb_of(c), true));
        return out;
    }
    let alpha = (255 - (c.a & 0xFF)) as f64 / 255.0;
    format!(
        "rgba({}, {}, {}, {:.2})",
        c.r & 0xFF,
        c.g & 0xFF,
        c.b & 0xFF,
        alpha
    )
    .into_bytes()
}

fn css_string(text: &[u8]) -> Vec<u8> {
    let mut out = vec![b'"'];
    for &c in text {
        if c == b'"' || c == b'\\' {
            out.push(b'\\');
        }
        out.push(c);
    }
    out.push(b'"');
    out
}

fn vtt_classes<'a>(cues: &[Flat<'a>]) -> BTreeMap<usize, (Vec<u8>, &'a StyleValues)> {
    let mut classes = BTreeMap::new();
    let mut taken: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
    for cue in cues {
        let Some(style) = cue.style else {
            continue;
        };
        let key = style as *const StyleValues as usize;
        if classes.contains_key(&key) {
            continue;
        }
        let mut name = identifier_for(&style.name);
        let count = taken.entry(name.clone()).or_insert(0);
        if *count > 0 {
            name.push(b'_');
            name.extend_from_slice((*count + 1).to_string().as_bytes());
        }
        *count += 1;
        classes.insert(key, (name, style));
    }
    classes
}

fn vtt_style_rule(style: &StyleValues, name: &[u8]) -> Vec<u8> {
    let mut rule = b"::cue(.".to_vec();
    rule.extend_from_slice(name);
    rule.extend_from_slice(b") { color: ");
    rule.extend_from_slice(&css_colour(style.primary));
    rule.push(b';');
    if !style.fontname.is_empty() {
        rule.extend_from_slice(b" font-family: ");
        rule.extend_from_slice(&css_string(&style.fontname));
        rule.push(b';');
    }
    if style.bold {
        rule.extend_from_slice(b" font-weight: bold;");
    }
    if style.italic {
        rule.extend_from_slice(b" font-style: italic;");
    }
    if style.underline || style.strike_out {
        rule.extend_from_slice(b" text-decoration:");
        if style.underline {
            rule.extend_from_slice(b" underline");
        }
        if style.strike_out {
            rule.extend_from_slice(b" line-through");
        }
        rule.push(b';');
    }
    if style.border_style == 3 || style.border_style == 4 {
        rule.extend_from_slice(b" background-color: ");
        rule.extend_from_slice(&css_colour(style.outline));
        rule.push(b';');
    } else {
        rule.extend_from_slice(b" background-color: transparent;");
        if leading_double(&style.outline_width) > 0.0 {
            let c = css_colour(style.outline);
            rule.extend_from_slice(b" text-shadow: -1px -1px 0 ");
            rule.extend_from_slice(&c);
            rule.extend_from_slice(b", 1px -1px 0 ");
            rule.extend_from_slice(&c);
            rule.extend_from_slice(b", -1px 1px 0 ");
            rule.extend_from_slice(&c);
            rule.extend_from_slice(b", 1px 1px 0 ");
            rule.extend_from_slice(&c);
            rule.push(b';');
        }
    }
    rule.extend_from_slice(b" }");
    rule
}

fn write_vtt(out: &mut Vec<u8>, cues: &[Flat<'_>], o: &ExportOptions, res: PlayRes) {
    let classes = vtt_classes(cues);
    let mut colours: BTreeSet<u32> = BTreeSet::new();
    let mut body = Vec::new();
    for cue in cues {
        body.push(b'\n');
        body.extend_from_slice(&clock(cue.start_us, 2, b'.'));
        body.extend_from_slice(b" --> ");
        body.extend_from_slice(&clock(cue.end_us, 2, b'.'));
        if o.vtt_positions {
            body.extend_from_slice(&vtt_settings(cue, res));
        }
        body.push(b'\n');
        let base = look_of(cue.style);
        let style_class = cue
            .style
            .and_then(|s| classes.get(&(s as *const StyleValues as usize)));
        let mut last_stamp = cue.start_us;
        body.extend_from_slice(&joined_rows(cue, b"\n", |row| {
            let mut text = Vec::new();
            let wrap = o.vtt_styles && style_class.is_some();
            if let Some((name, _)) = style_class
                && wrap
            {
                text.extend_from_slice(b"<c.");
                text.extend_from_slice(name);
                text.push(b'>');
            }
            let mut markup = Markup::default();
            for p in row {
                if o.vtt_karaoke && p.syllable_us >= 0 {
                    let at = cue.start_us + p.syllable_us;
                    if at > last_stamp && at < cue.end_us {
                        markup.close(&mut text);
                        text.push(b'<');
                        text.extend_from_slice(&clock(at, 2, b'.'));
                        text.push(b'>');
                        last_stamp = at;
                    }
                }
                let mut want = Vec::new();
                let styled = |on: bool, in_style: bool| if wrap { on && !in_style } else { on };
                if styled(p.look.bold, base.bold) {
                    want.push(Tag {
                        open: b"<b>".to_vec(),
                        close: b"</b>".to_vec(),
                    });
                }
                if styled(p.look.italic, base.italic) {
                    want.push(Tag {
                        open: b"<i>".to_vec(),
                        close: b"</i>".to_vec(),
                    });
                }
                if styled(p.look.underline, base.underline) {
                    want.push(Tag {
                        open: b"<u>".to_vec(),
                        close: b"</u>".to_vec(),
                    });
                }
                if o.vtt_styles && p.look.colour != base.colour {
                    colours.insert(p.look.colour);
                    let mut open = b"<c.c".to_vec();
                    open.extend_from_slice(&hex(p.look.colour, false));
                    open.push(b'>');
                    want.push(Tag {
                        open,
                        close: b"</c>".to_vec(),
                    });
                }
                markup.to(&mut text, want);
                text.extend_from_slice(&escaped_vtt(&p.text));
            }
            markup.close(&mut text);
            if wrap {
                text.extend_from_slice(b"</c>");
            }
            text
        }));
        body.push(b'\n');
    }
    out.extend_from_slice(b"WEBVTT\n");
    if o.vtt_styles && (!classes.is_empty() || !colours.is_empty()) {
        out.extend_from_slice(b"\nSTYLE\n");
        let mut sorted: Vec<(&[u8], &StyleValues)> = classes
            .values()
            .map(|(name, style)| (name.as_slice(), *style))
            .collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        for (name, style) in sorted {
            out.extend_from_slice(&vtt_style_rule(style, name));
            out.push(b'\n');
        }
        for colour in colours {
            out.extend_from_slice(b"::cue(.c");
            out.extend_from_slice(&hex(colour, false));
            out.extend_from_slice(b") { color: #");
            out.extend_from_slice(&hex(colour, true));
            out.extend_from_slice(b"; }\n");
        }
    }
    out.extend_from_slice(&body);
}

fn write_sbv(out: &mut Vec<u8>, cues: &[Flat<'_>]) {
    for (i, cue) in cues.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(&clock(cue.start_us, 1, b'.'));
        out.push(b',');
        out.extend_from_slice(&clock(cue.end_us, 1, b'.'));
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&joined_rows(cue, b"\r\n", plain_row));
        out.extend_from_slice(b"\r\n");
    }
}

fn write_plain_text(out: &mut Vec<u8>, lines: &[Flat<'_>], o: &ExportOptions) {
    for f in lines {
        if o.text_times {
            out.extend_from_slice(&clock(f.start_us, 1, b'.'));
            out.push(b'\t');
            out.extend_from_slice(&clock(f.end_us, 1, b'.'));
            out.push(b'\t');
        }
        if o.text_actors && !f.line.actor.is_empty() {
            out.extend_from_slice(&f.line.actor);
            out.extend_from_slice(b": ");
        }
        out.extend_from_slice(&joined_rows(f, b" ", plain_row));
        out.push(b'\n');
    }
}

fn microdvd_row(row: &Row) -> Vec<u8> {
    let first = row[0].look;
    let mut out = Vec::new();
    if uniform_flag(row, |lk| lk.italic) && first.italic {
        out.extend_from_slice(b"{y:i}");
    }
    if uniform_flag(row, |lk| lk.bold) && first.bold {
        out.extend_from_slice(b"{y:b}");
    }
    if uniform_flag(row, |lk| lk.underline) && first.underline {
        out.extend_from_slice(b"{y:u}");
    }
    if uniform_flag(row, |lk| lk.strike) && first.strike {
        out.extend_from_slice(b"{y:s}");
    }
    if uniform_colour(row) && first.colour != WHITE {
        let c = first.colour;
        let bgr = ((c & 0xFF) << 16) | (c & 0xFF00) | (c >> 16);
        out.extend_from_slice(b"{c:$");
        out.extend_from_slice(&hex(bgr, true));
        out.push(b'}');
    }
    out.extend_from_slice(&plain_row(row));
    out
}

fn write_microdvd(out: &mut Vec<u8>, cues: &[Flat<'_>], fps: f64) {
    let frame = |us: i64| (us as f64 * fps / 1e6).round() as i64;
    for cue in cues {
        out.push(b'{');
        out.extend_from_slice(frame(cue.start_us).to_string().as_bytes());
        out.extend_from_slice(b"}{");
        out.extend_from_slice(frame(cue.end_us).to_string().as_bytes());
        out.push(b'}');
        out.extend_from_slice(&joined_rows(cue, b"|", microdvd_row));
        out.extend_from_slice(b"\r\n");
    }
}

fn write_mpl2(out: &mut Vec<u8>, cues: &[Flat<'_>]) {
    for cue in cues {
        out.push(b'[');
        out.extend_from_slice(rounded_div(cue.start_us, 100_000).to_string().as_bytes());
        out.extend_from_slice(b"][");
        out.extend_from_slice(rounded_div(cue.end_us, 100_000).to_string().as_bytes());
        out.push(b']');
        out.extend_from_slice(&joined_rows(cue, b"|", |row| {
            let mut r = Vec::new();
            if uniform_flag(row, |lk| lk.italic) && row[0].look.italic {
                r.push(b'/');
            }
            r.extend_from_slice(&plain_row(row));
            r
        }));
        out.extend_from_slice(b"\r\n");
    }
}

fn tmp_clock(seconds: i64) -> Vec<u8> {
    let mut out = padded(seconds / 3600, 2);
    out.push(b':');
    out.extend_from_slice(&padded((seconds / 60) % 60, 2));
    out.push(b':');
    out.extend_from_slice(&padded(seconds % 60, 2));
    out.push(b':');
    out
}

fn write_tmplayer(out: &mut Vec<u8>, cues: &[Flat<'_>]) {
    for (i, cue) in cues.iter().enumerate() {
        let start = rounded_div(cue.start_us, 1_000_000);
        let end = rounded_div(cue.end_us, 1_000_000);
        out.extend_from_slice(&tmp_clock(start));
        out.extend_from_slice(&joined_rows(cue, b"|", plain_row));
        out.extend_from_slice(b"\r\n");
        let followed = i + 1 < cues.len() && rounded_div(cues[i + 1].start_us, 1_000_000) <= end;
        if !followed && end > start {
            out.extend_from_slice(&tmp_clock(end));
            out.extend_from_slice(b"\r\n");
        }
    }
}

fn merges(format: ExportFormat, o: &ExportOptions) -> bool {
    match format {
        ExportFormat::TMPlayer => true,
        ExportFormat::Srt | ExportFormat::Sbv | ExportFormat::MicroDvd | ExportFormat::Mpl2 => {
            o.merge_overlaps
        }
        _ => false,
    }
}

/// Exports `document` into `format` without mutating `document`, returning encoded bytes and loss notes.
pub fn export_document(
    document: &SubtitleDocument,
    format: ExportFormat,
    options: &ExportOptions,
) -> ExportResult {
    if format == ExportFormat::Srv3 {
        return crate::srv3::export_srv3(document, options);
    }
    let mut result = ExportResult::default();
    let mut styles: StyleMap = StyleMap::new();
    for style in decode_styles(document) {
        styles.entry(style.name.clone()).or_insert(style);
    }
    let soft_breaks = document
        .script_info(b"WrapStyle")
        .is_some_and(|w| leading_int(w) == 2);
    let flattener = Flattener::new(&styles, soft_breaks);

    let mut flats = Vec::new();
    let mut losses: BTreeMap<u64, u32> = BTreeMap::new();
    let mut order = 0usize;
    for line in document.lines() {
        if let Some(only) = &options.lines
            && !only.contains(&line.id)
        {
            continue;
        }
        if line.comment || line.unparsed {
            result.comments_skipped += 1;
            continue;
        }
        let flat = flattener.flatten(line, order);
        order += 1;
        let timed = format != ExportFormat::PlainText;
        if flat.rows.is_empty() || (timed && flat.end_us <= flat.start_us) {
            result.empty_skipped += 1;
            if flat.dropped != 0 {
                *losses.entry(line.id.0).or_default() |= flat.dropped;
            }
            continue;
        }
        let l = losses_for(format, options, &flat);
        if l != 0 {
            *losses.entry(line.id.0).or_default() |= l;
        }
        flats.push(flat);
    }
    result.lines_written = flats.len();
    if format != ExportFormat::PlainText {
        flats.sort_by_key(|f| f.start_us);
    }
    if merges(format, options) {
        flats = merged(flats, &mut losses);
    }

    let mut out = Vec::new();
    match format {
        ExportFormat::Srt => write_srt(&mut out, &flats, options),
        ExportFormat::WebVtt => write_vtt(&mut out, &flats, options, play_res(document)),
        ExportFormat::Sbv => write_sbv(&mut out, &flats),
        ExportFormat::PlainText => write_plain_text(&mut out, &flats, options),
        ExportFormat::MicroDvd => {
            let fps = if options.fps.is_finite() && options.fps >= 1.0 {
                options.fps
            } else {
                24_000.0 / 1_001.0
            };
            write_microdvd(&mut out, &flats, fps);
        }
        ExportFormat::Mpl2 => write_mpl2(&mut out, &flats),
        ExportFormat::TMPlayer => write_tmplayer(&mut out, &flats),
        ExportFormat::Ttml | ExportFormat::Dfxp => write_ttml(
            &mut out,
            &flats,
            options,
            play_res(document),
            format == ExportFormat::Ttml,
            &mut losses,
        ),
        ExportFormat::Srv3 => {}
    }
    result.bytes = out;
    for line in document.lines() {
        if let Some(&l) = losses.get(&line.id.0) {
            result.notes.push(ExportLineNote {
                line: line.id,
                losses: l,
            });
        }
    }
    result
}
