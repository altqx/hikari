use std::collections::{BTreeMap, BTreeSet};

use hikari_document::SubtitleDocument;
use hikari_subtitle::{Colour, Line, LineId, StyleValues, decode_styles};

use crate::flat::{
    Flat, Flattener, PlayRes, Row, StyleMap, WHITE, clock, decimal, hex, identifier_for,
    joined_rows, leading_double, leading_int, look_of, padded, plain_row, play_res, positioned,
    push_clock, push_hex_upper, push_i32, push_usize, rgb_of, rounded_div, uniform_colour,
    uniform_flag,
};
use crate::ttml::{ttml_losses, write_ttml};

/// Target subtitle format for [`export_document`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    Ass,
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

/// The direction and writing mode of a style's text, which ASS styles can't say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextLayout {
    pub right_to_left: Option<bool>,
    pub vertical: bool,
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
    /// Writes comment Lines as `NOTE` blocks.
    pub vtt_notes: bool,
    /// By style name, for WebVTT and TTML.
    pub text_layouts: BTreeMap<Vec<u8>, TextLayout>,
    pub text_times: bool,
    pub text_actors: bool,
    pub ttml_profile: TtmlProfile,
    pub ttml_frames: bool,
    pub language: Vec<u8>,
    pub fps: f64,
}

impl ExportOptions {
    pub(crate) fn layout_of(&self, cue: &Flat<'_>) -> TextLayout {
        self.text_layouts
            .get(cue.line.style.as_slice())
            .copied()
            .unwrap_or_default()
    }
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
            vtt_notes: false,
            text_layouts: BTreeMap::new(),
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
        ExportFormat::Ass | ExportFormat::Srv3 => {}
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum SrtTag {
    Bold,
    Italic,
    Underline,
    Colour(u32),
}

impl SrtTag {
    fn write_open(self, out: &mut Vec<u8>) {
        match self {
            Self::Bold => out.extend_from_slice(b"<b>"),
            Self::Italic => out.extend_from_slice(b"<i>"),
            Self::Underline => out.extend_from_slice(b"<u>"),
            Self::Colour(rgb) => {
                out.extend_from_slice(b"<font color=\"#");
                push_hex_upper(out, rgb);
                out.extend_from_slice(b"\">");
            }
        }
    }

    fn write_close(self, out: &mut Vec<u8>) {
        match self {
            Self::Bold => out.extend_from_slice(b"</b>"),
            Self::Italic => out.extend_from_slice(b"</i>"),
            Self::Underline => out.extend_from_slice(b"</u>"),
            Self::Colour(_) => out.extend_from_slice(b"</font>"),
        }
    }
}

fn write_srt(out: &mut Vec<u8>, cues: &[Flat<'_>], o: &ExportOptions) {
    out.reserve(cues.len().saturating_mul(SRT_BYTES_PER_CUE));
    for (idx, cue) in cues.iter().enumerate() {
        write_srt_cue(out, idx + 1, cue, o);
    }
}

const SRT_BYTES_PER_CUE: usize = 112;

fn write_srt_cue(out: &mut Vec<u8>, number: usize, cue: &Flat<'_>, o: &ExportOptions) {
    push_usize(out, number);
    out.extend_from_slice(b"\r\n");
    write_srt_cue_body(out, cue, o);
}

fn write_srt_cue_body(out: &mut Vec<u8>, cue: &Flat<'_>, o: &ExportOptions) {
    push_clock(out, cue.start_us, 2, b',');
    out.extend_from_slice(b" --> ");
    push_clock(out, cue.end_us, 2, b',');
    out.extend_from_slice(b"\r\n");
    if o.srt_alignment_tags && cue.alignment != 2 {
        out.extend_from_slice(b"{\\an");
        push_i32(out, cue.alignment);
        out.push(b'}');
    }
    for (r, row) in cue.rows.iter().enumerate() {
        if r > 0 {
            out.extend_from_slice(b"\r\n");
        }
        let mut open = [SrtTag::Bold; 4];
        let mut open_len = 0usize;
        for p in row {
            let mut want = [SrtTag::Bold; 4];
            let mut want_len = 0usize;
            if p.look.bold {
                want[want_len] = SrtTag::Bold;
                want_len += 1;
            }
            if p.look.italic {
                want[want_len] = SrtTag::Italic;
                want_len += 1;
            }
            if p.look.underline {
                want[want_len] = SrtTag::Underline;
                want_len += 1;
            }
            if o.srt_font_colour && p.look.colour != WHITE {
                want[want_len] = SrtTag::Colour(p.look.colour);
                want_len += 1;
            }
            let mut same = 0usize;
            while same < open_len && same < want_len && open[same] == want[same] {
                same += 1;
            }
            for tag in open[same..open_len].iter().rev() {
                tag.write_close(out);
            }
            for tag in &want[same..want_len] {
                tag.write_open(out);
            }
            open[..want_len].copy_from_slice(&want[..want_len]);
            open_len = want_len;
            out.extend_from_slice(&p.text);
        }
        for tag in open[..open_len].iter().rev() {
            tag.write_close(out);
        }
    }
    out.extend_from_slice(b"\r\n\r\n");
}

fn stream_srt(
    document: &SubtitleDocument,
    options: &ExportOptions,
    flattener: &Flattener<'_>,
    result: &mut ExportResult,
    max_workers: usize,
) {
    let lines: Vec<&Line> = document.lines().map(|line| &**line).collect();
    let mut cues: Vec<(i64, u32, u32)> = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        if let Some(only) = &options.lines
            && !only.contains(&line.id)
        {
            continue;
        }
        if line.comment || line.unparsed {
            result.comments_skipped += 1;
            continue;
        }
        let start_us = line.start.value.microseconds().max(0);
        cues.push((start_us, cues.len() as u32, index as u32));
    }
    if !cues.is_sorted_by_key(|cue| cue.0) {
        cues.sort_by_key(|cue| cue.0);
    }

    let workers = if cues.len() < PARALLEL_SRT_MIN_CUES {
        1
    } else {
        max_workers.max(1)
    };
    let chunk_len = cues.len().div_ceil(workers).max(1);
    let chunks: Vec<SrtChunk> = if workers == 1 {
        vec![srt_chunk(&cues, &lines, options, flattener)]
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = cues
                .chunks(chunk_len)
                .map(|part| scope.spawn(|| srt_chunk(part, &lines, options, flattener)))
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .collect()
        })
    };

    let bodies: usize = chunks.iter().map(|chunk| chunk.bodies.len()).sum();
    let mut out =
        Vec::with_capacity(bodies + chunks.iter().map(|c| c.ends.len() * 8).sum::<usize>());
    let mut notes: Vec<(u32, ExportLineNote)> = Vec::new();
    for chunk in chunks {
        let mut start = 0usize;
        for end in chunk.ends {
            result.lines_written += 1;
            push_usize(&mut out, result.lines_written);
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(&chunk.bodies[start..end]);
            start = end;
        }
        result.empty_skipped += chunk.empty_skipped;
        notes.extend(chunk.notes);
    }
    if !notes.is_sorted_by_key(|note| note.0) {
        notes.sort_by_key(|note| note.0);
    }
    result.notes = notes.into_iter().map(|(_, note)| note).collect();
    result.bytes = out;
}

const PARALLEL_SRT_MIN_CUES: usize = 4096;

#[derive(Default)]
struct SrtChunk {
    bodies: Vec<u8>,
    ends: Vec<usize>,
    notes: Vec<(u32, ExportLineNote)>,
    empty_skipped: usize,
}

fn srt_chunk(
    cues: &[(i64, u32, u32)],
    lines: &[&Line],
    options: &ExportOptions,
    flattener: &Flattener<'_>,
) -> SrtChunk {
    let mut chunk = SrtChunk {
        bodies: Vec::with_capacity(cues.len().saturating_mul(SRT_BYTES_PER_CUE)),
        ends: Vec::with_capacity(cues.len()),
        ..SrtChunk::default()
    };
    for &(_, order, index) in cues {
        let line = lines[index as usize];
        let flat = flattener.flatten(line, order as usize);
        let losses = if flat.rows.is_empty() || flat.end_us <= flat.start_us {
            chunk.empty_skipped += 1;
            flat.dropped
        } else {
            write_srt_cue_body(&mut chunk.bodies, &flat, options);
            chunk.ends.push(chunk.bodies.len());
            losses_for(ExportFormat::Srt, options, &flat)
        };
        if losses != 0 {
            chunk.notes.push((
                order,
                ExportLineNote {
                    line: line.id,
                    losses,
                },
            ));
        }
    }
    chunk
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

fn write_vtt(
    out: &mut Vec<u8>,
    cues: &[Flat<'_>],
    mut notes: Vec<Flat<'_>>,
    o: &ExportOptions,
    res: PlayRes,
) {
    notes.sort_by_key(|note| note.start_us);
    let mut notes = notes.iter().peekable();
    let classes = vtt_classes(cues);
    let mut colours: BTreeSet<u32> = BTreeSet::new();
    let mut body = Vec::new();
    for cue in cues {
        while let Some(note) = notes.next_if(|note| note.start_us <= cue.start_us) {
            push_vtt_note(&mut body, note);
        }
        body.push(b'\n');
        body.extend_from_slice(&clock(cue.start_us, 2, b'.'));
        body.extend_from_slice(b" --> ");
        body.extend_from_slice(&clock(cue.end_us, 2, b'.'));
        if o.layout_of(cue).vertical {
            body.extend_from_slice(b" vertical:rl");
        } else if o.vtt_positions {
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
    notes.for_each(|note| push_vtt_note(&mut body, note));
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

fn push_vtt_note(out: &mut Vec<u8>, note: &Flat<'_>) {
    let rows: Vec<String> = note
        .rows
        .iter()
        .map(|row| String::from_utf8_lossy(&plain_row(row)).replace("-->", "-- >"))
        .filter(|row| !row.trim().is_empty())
        .collect();
    if !rows.is_empty() {
        out.extend_from_slice(format!("\nNOTE\n{}\n", rows.join("\n")).as_bytes());
    }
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

fn microdvd_row(row: &Row<'_>) -> Vec<u8> {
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
    match format {
        ExportFormat::Ass => return crate::ass::export_ass(document, options),
        ExportFormat::Srv3 => return crate::srv3::export_srv3(document, options),
        _ => {}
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
    if format == ExportFormat::Srt && !merges(format, options) {
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        stream_srt(document, options, &flattener, &mut result, workers);
        return result;
    }

    let direct_notes =
        !merges(format, options) && !matches!(format, ExportFormat::Ttml | ExportFormat::Dfxp);
    let mut flats = Vec::with_capacity(document.lines().size_hint().0);
    let mut notes = Vec::new();
    let mut losses: BTreeMap<u64, u32> = BTreeMap::new();
    let mut order = 0usize;
    let mut already_sorted = true;
    let mut prev_start_us = i64::MIN;
    for line in document.lines() {
        if let Some(only) = &options.lines
            && !only.contains(&line.id)
        {
            continue;
        }
        if line.comment && format == ExportFormat::WebVtt && options.vtt_notes {
            notes.push(flattener.flatten(line, order));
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
                if direct_notes {
                    result.notes.push(ExportLineNote {
                        line: line.id,
                        losses: flat.dropped,
                    });
                } else {
                    *losses.entry(line.id.0).or_default() |= flat.dropped;
                }
            }
            continue;
        }
        let l = losses_for(format, options, &flat);
        if l != 0 {
            if direct_notes {
                result.notes.push(ExportLineNote {
                    line: line.id,
                    losses: l,
                });
            } else {
                *losses.entry(line.id.0).or_default() |= l;
            }
        }
        if flat.start_us < prev_start_us {
            already_sorted = false;
        }
        prev_start_us = flat.start_us;
        flats.push(flat);
    }
    result.lines_written = flats.len();
    if format != ExportFormat::PlainText && !already_sorted {
        flats.sort_by_key(|f| f.start_us);
    }
    if merges(format, options) {
        flats = merged(flats, &mut losses);
    }

    let mut out = Vec::new();
    match format {
        ExportFormat::Srt => write_srt(&mut out, &flats, options),
        ExportFormat::WebVtt => write_vtt(&mut out, &flats, notes, options, play_res(document)),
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
        ExportFormat::Ass | ExportFormat::Srv3 => {}
    }
    result.bytes = out;
    if !direct_notes && !losses.is_empty() {
        for line in document.lines() {
            if let Some(&l) = losses.get(&line.id.0) {
                result.notes.push(ExportLineNote {
                    line: line.id,
                    losses: l,
                });
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;

    use super::{ExportFormat, ExportLoss, ExportOptions, export_document};

    #[test]
    fn srt_direct_writer_and_tag_dispatch_preserve_prefix_precedence_and_losses() {
        let ass = concat!(
            "[Script Info]\n",
            "PlayResX: 1280\n",
            "PlayResY: 720\n",
            "[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
            "[Events]\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:00.00,0:00:01.50,Default,,0,0,0,,{\\an8\\bord2\\blur1\\be1\\b1}Bold {\\b0\\iclip(0,0,10,10)\\i1}Ital{\\i0}\n",
            "Dialogue: 0,0:00:02.00,0:00:03.50,Default,,0,0,0,,{\\clip(0,0,5,5)\\c&H0000FF&\\u1\\pos(100,200)\\pbo1}Red\\N{\\fnArial\\fs24\\fad(10,20)}Next\n",
            "Dialogue: 0,0:00:04.00,0:00:05.50,Default,,0,0,0,,{\\p1}m 0 0 l 10 10{\\p0}\n",
        );
        let doc = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
        let line_ids: Vec<_> = doc.lines().map(|l| l.id).collect();
        let opts = ExportOptions {
            srt_font_colour: true,
            srt_alignment_tags: true,
            ..ExportOptions::default()
        };
        let res = export_document(&doc, ExportFormat::Srt, &opts);
        let text = String::from_utf8(res.bytes).unwrap();
        assert_eq!(res.lines_written, 2);
        assert_eq!(res.empty_skipped, 1);
        assert!(text.contains(
            "1\r\n00:00:00,000 --> 00:00:01,500\r\n{\\an8}<b>Bold </b><i>Ital</i>\r\n\r\n"
        ));
        assert!(text.contains(
            "2\r\n00:00:02,000 --> 00:00:03,500\r\n<u><font color=\"#FF0000\">Red</font></u>\r\n<u><font color=\"#FF0000\">Next</font></u>\r\n\r\n"
        ));

        assert_eq!(res.notes.len(), 3);
        assert_eq!(res.notes[0].line, line_ids[0]);
        assert_ne!(res.notes[0].losses & ExportLoss::Outline.bit(), 0);
        assert_ne!(res.notes[0].losses & ExportLoss::Clip.bit(), 0);

        assert_eq!(res.notes[1].line, line_ids[1]);
        assert_ne!(res.notes[1].losses & ExportLoss::Clip.bit(), 0);
        assert_ne!(res.notes[1].losses & ExportLoss::Drawing.bit(), 0);
        assert_ne!(res.notes[1].losses & ExportLoss::Font.bit(), 0);
        assert_ne!(res.notes[1].losses & ExportLoss::Fade.bit(), 0);
        assert_ne!(res.notes[1].losses & ExportLoss::Position.bit(), 0);

        assert_eq!(res.notes[2].line, line_ids[2]);
        assert_eq!(res.notes[2].losses, ExportLoss::Drawing.bit());
    }

    #[test]
    fn parallel_srt_export_is_byte_identical_to_single_threaded() {
        let mut ass = String::from(concat!(
            "[Script Info]\n[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        ));
        for i in 0..6_000u32 {
            let start = (i * 7) % 600;
            let end = if i % 97 == 0 { start } else { start + 1 };
            let kind = if i % 50 == 0 { "Comment" } else { "Dialogue" };
            let tags = ["{\\i1}", "{\\fad(1,1)}", "{\\an8}", ""][(i % 4) as usize];
            ass += &format!(
                "{kind}: 0,0:{:02}:{:02}.00,0:{:02}:{:02}.00,Default,,0,0,0,,{tags}Line {i}\\Nrow\n",
                start / 60,
                start % 60,
                end / 60,
                end % 60
            );
        }
        let doc = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
        let options = ExportOptions::default();
        let mut styles = super::StyleMap::new();
        for style in super::decode_styles(&doc) {
            styles.entry(style.name.clone()).or_insert(style);
        }
        let flattener = super::Flattener::new(&styles, false);
        let run = |workers| {
            let mut result = super::ExportResult::default();
            super::stream_srt(&doc, &options, &flattener, &mut result, workers);
            result
        };
        let (one, four) = (run(1), run(4));
        assert!(one.lines_written > super::PARALLEL_SRT_MIN_CUES);
        assert_eq!(one, four);
    }

    #[test]
    fn srt_orders_cues_by_start_and_keeps_notes_in_document_order() {
        let ass = concat!(
            "[Script Info]\n",
            "[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
            "[Events]\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\fad(1,1)}Late\n",
            "Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Note\n",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\clip(0,0,1,1)}Early\n",
            "Dialogue: 0,0:00:03.00,0:00:03.00,Default,,0,0,0,,Empty\n",
            "Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,Tie\n",
        );
        let doc = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
        let ids: Vec<_> = doc.lines().map(|l| l.id).collect();
        let res = export_document(&doc, ExportFormat::Srt, &ExportOptions::default());
        assert_eq!(
            String::from_utf8(res.bytes).unwrap(),
            concat!(
                "1\r\n00:00:01,000 --> 00:00:02,000\r\nEarly\r\n\r\n",
                "2\r\n00:00:01,000 --> 00:00:02,500\r\nTie\r\n\r\n",
                "3\r\n00:00:05,000 --> 00:00:06,000\r\nLate\r\n\r\n",
            )
        );
        assert_eq!(
            (res.lines_written, res.comments_skipped, res.empty_skipped),
            (3, 1, 1)
        );
        let noted: Vec<_> = res.notes.iter().map(|n| n.line).collect();
        assert_eq!(noted, vec![ids[0], ids[2]]);
        assert_eq!(res.notes[0].losses, ExportLoss::Fade.bit());
        assert_eq!(res.notes[1].losses, ExportLoss::Clip.bit());
    }
}
