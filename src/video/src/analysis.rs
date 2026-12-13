use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_motion_data::Track as MotionTrack;
use hikari_subtitle::{Line, LineId};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FramePoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyColour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// Frame time mapper matching Aegisub's `ms_from_frame` / `frame_from_ms` semantics.
#[derive(Clone, Debug)]
pub struct AegisubFrameTimes {
    frame_starts_ms: Vec<i64>,
    default_frame_ms: f64,
}

impl AegisubFrameTimes {
    pub fn cfr(fps_num: i64, fps_den: i64) -> Self {
        let default_frame_ms = if fps_num > 0 && fps_den > 0 {
            1000.0 * (fps_den as f64) / (fps_num as f64)
        } else {
            1000.0 / 23.976
        };
        Self {
            frame_starts_ms: Vec::new(),
            default_frame_ms,
        }
    }

    pub fn vfr(frame_starts_ms: Vec<i64>, default_frame_ms: f64) -> Self {
        Self {
            frame_starts_ms,
            default_frame_ms,
        }
    }

    pub fn ms_from_frame(&self, frame: i64) -> i64 {
        if frame < 0 {
            return (frame as f64 * self.default_frame_ms).round() as i64;
        }
        if let Some(&ms) = self.frame_starts_ms.get(frame as usize) {
            return ms;
        }
        if let Some(&last) = self.frame_starts_ms.last() {
            let extra = frame - (self.frame_starts_ms.len() as i64 - 1);
            return last + (extra as f64 * self.default_frame_ms).round() as i64;
        }
        (frame as f64 * self.default_frame_ms).round() as i64
    }

    pub fn frame_from_ms(&self, ms: i64) -> i64 {
        if ms <= 0 {
            return 0;
        }
        if !self.frame_starts_ms.is_empty() {
            let idx = self.frame_starts_ms.partition_point(|&t| t < ms);
            if idx < self.frame_starts_ms.len() {
                return idx as i64;
            }
            let last = *self.frame_starts_ms.last().expect("non-empty");
            let extra = ((ms - last) as f64 / self.default_frame_ms).ceil() as i64;
            return (self.frame_starts_ms.len() as i64 - 1) + extra.max(0);
        }
        ((ms as f64) / self.default_frame_ms).ceil() as i64
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineFrames {
    pub first: i64,
    pub count: i64,
}

pub fn line_frames(times: &AegisubFrameTimes, start_ms: i64, end_ms: i64) -> LineFrames {
    let first = times.frame_from_ms(start_ms);
    let count = (times.frame_from_ms(end_ms) - first).max(0);
    LineFrames { first, count }
}

#[derive(Clone, Debug)]
pub struct PointPath {
    picked: FramePoint,
    track: Option<MotionTrack>,
    track_first: i64,
    reference: i64,
}

impl PointPath {
    pub fn fixed(picked: FramePoint) -> Self {
        Self {
            picked,
            track: None,
            track_first: 0,
            reference: 0,
        }
    }

    pub fn tracked(
        picked: FramePoint,
        track: MotionTrack,
        track_first: i64,
        reference: i64,
    ) -> Self {
        Self {
            picked,
            track: Some(track),
            track_first,
            reference,
        }
    }

    pub fn is_tracked(&self) -> bool {
        self.track.is_some()
    }

    pub fn at(&self, frame: i64) -> Option<FramePoint> {
        let Some(ref track) = self.track else {
            return Some(self.picked);
        };
        let rows = track.x.len() as i64;
        let row = frame - self.track_first;
        if rows == 0 || row < 0 || row >= rows {
            return None;
        }
        let ref_idx = (self.reference - self.track_first).clamp(0, rows - 1) as usize;
        let r = row as usize;
        Some(FramePoint {
            x: (f64::from(self.picked.x) + track.x[r] - track.x[ref_idx]).floor() as i32,
            y: (f64::from(self.picked.y) + track.y[r] - track.y[ref_idx]).floor() as i32,
        })
    }
}

pub fn ass_colour(colour: KeyColour) -> String {
    format!("&H{:02X}{:02X}{:02X}&", colour.b, colour.g, colour.r)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColourTrackOptions {
    pub alpha: bool,
    pub colours: [bool; 4],
    pub all_alpha: bool,
    pub alphas: [bool; 4],
    pub sign: KeyColour,
    pub background: KeyColour,
    pub skip_repeats: bool,
}

impl Default for ColourTrackOptions {
    fn default() -> Self {
        Self {
            alpha: false,
            colours: [true, false, false, false],
            all_alpha: true,
            alphas: [true, false, false, false],
            sign: KeyColour::default(),
            background: KeyColour {
                r: 255,
                g: 255,
                b: 255,
            },
            skip_repeats: true,
        }
    }
}

fn brightness(c: KeyColour) -> f64 {
    0.299 * f64::from(c.r) + 0.587 * f64::from(c.g) + 0.114 * f64::from(c.b)
}

pub fn tracked_alpha(sign: KeyColour, background: KeyColour, current: KeyColour) -> String {
    let s = brightness(sign);
    let b = brightness(background);
    let c = brightness(current);
    let alpha = if c == s {
        0
    } else if c == b {
        255
    } else {
        let raw = 255.0 * (b - c) / (b - s);
        let clamped = if raw.is_nan() {
            0.0
        } else {
            raw.clamp(0.0, 255.0)
        };
        (255.0 - clamped) as i32
    };
    format!("{alpha:02X}")
}

const COLOUR_TAGS: [&str; 4] = ["\\c", "\\2c", "\\3c", "\\4c"];
const ALPHA_TAGS: [&str; 4] = ["\\1a", "\\2a", "\\3a", "\\4a"];

fn value_tags(options: &ColourTrackOptions, value: &str) -> String {
    let mut out = String::new();
    if !options.alpha {
        for (i, &enabled) in options.colours.iter().enumerate() {
            if enabled {
                out.push_str(COLOUR_TAGS[i]);
                out.push_str(value);
            }
        }
        return out;
    }
    if options.all_alpha {
        out.push_str("\\alpha&H");
        out.push_str(value);
        out.push('&');
    } else {
        for (i, &enabled) in options.alphas.iter().enumerate() {
            if enabled {
                out.push_str(ALPHA_TAGS[i]);
                out.push_str("&H");
                out.push_str(value);
                out.push('&');
            }
        }
    }
    out
}

pub fn colour_track_tags(
    colours: &[Option<KeyColour>],
    offsets_ms: &[i64],
    options: &ColourTrackOptions,
) -> String {
    let mut out = String::new();
    let mut last: Option<String> = None;
    for (i, (&col_opt, &offset)) in colours.iter().zip(offsets_ms.iter()).enumerate() {
        let Some(col) = col_opt else {
            continue;
        };
        let v = if options.alpha {
            tracked_alpha(options.sign, options.background, col)
        } else {
            ass_colour(col)
        };
        if i == 0 {
            out.push_str(&value_tags(options, &v));
        } else if !(options.skip_repeats && last.as_deref() == Some(v.as_str())) {
            out.push_str(&format!(
                "\\t({offset},{offset},{})",
                value_tags(options, &v)
            ));
        }
        last = Some(v);
    }
    out
}

fn hex_tag_at(text: &str, at: usize, name: &str) -> usize {
    let rest = &text[at..];
    let Some(after_slash) = rest.strip_prefix('\\') else {
        return 0;
    };
    let Some(after_name) = after_slash.strip_prefix(name) else {
        return 0;
    };
    let Some(after_h) = after_name.strip_prefix("&H") else {
        return 0;
    };
    let digits = after_h
        .bytes()
        .take_while(|b| b.is_ascii_hexdigit())
        .count();
    if digits == 0 {
        return 0;
    }
    let tail = &after_h[digits..];
    let amp = usize::from(tail.starts_with('&'));
    1 + name.len() + 2 + digits + amp
}

fn remove_hex_tag(block: &str, name: &str) -> String {
    let mut out = String::with_capacity(block.len());
    let mut i = 0;
    while i < block.len() {
        let n = hex_tag_at(block, i, name);
        if n > 0 {
            i += n;
            continue;
        }
        let ch = block[i..].chars().next().expect("char");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn with_colour_track(text: &str, tags: &str, options: &ColourTrackOptions) -> String {
    let Some(open) = text.find('{') else {
        return format!("{{{tags}}}{text}");
    };
    let Some(rel_close) = text[open..].find('}') else {
        return format!("{{{tags}}}{text}");
    };
    let close = open + rel_close;
    let mut block = text[open..=close].to_owned();
    if !options.alpha {
        if options.colours[0] {
            block = remove_hex_tag(&remove_hex_tag(&block, "1c"), "c");
        }
        for i in 1..4 {
            if options.colours[i] {
                block = remove_hex_tag(&block, &COLOUR_TAGS[i][1..]);
            }
        }
    } else {
        if options.all_alpha {
            block = remove_hex_tag(&block, "alpha");
        }
        for i in 0..4 {
            if options.all_alpha || options.alphas[i] {
                block = remove_hex_tag(&block, &ALPHA_TAGS[i][1..]);
            }
        }
    }
    let mut out = String::with_capacity(text.len() + tags.len());
    out.push_str(&text[..open]);
    let block_close = block.rfind('}').unwrap_or(block.len());
    out.push_str(&block[..block_close]);
    out.push_str(tags);
    out.push_str(&block[block_close..]);
    out.push_str(&text[close + 1..]);
    out
}

pub fn colour_distance(a: KeyColour, b: KeyColour) -> f64 {
    let d = |x: u8, y: u8| {
        let diff = f64::from(i32::from(x) - i32::from(y));
        diff * diff
    };
    (d(a.b, b.b) + d(a.g, b.g) + d(a.r, b.r)).sqrt()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FadeOptions {
    pub fade_in: bool,
    pub fade_out: bool,
    pub tolerance: f64,
}

impl Default for FadeOptions {
    fn default() -> Self {
        Self {
            fade_in: true,
            fade_out: true,
            tolerance: 5.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeProblem {
    InNotFound,
    OutNotFound,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FadeTimes {
    pub in_ms: Option<i64>,
    pub out_ms: Option<i64>,
    pub in_frame: Option<i64>,
    pub out_frame: Option<i64>,
}

pub fn find_fade(
    times: &AegisubFrameTimes,
    distances: &[Option<f64>],
    first: i64,
    current: i64,
    start_ms: i64,
    end_ms: i64,
    options: FadeOptions,
) -> Result<FadeTimes, FadeProblem> {
    let limit = (times.ms_from_frame(2) - times.ms_from_frame(1)) as f64 / 2.0;
    let middle = |a: i64, b: i64| {
        ((times.ms_from_frame(a) + times.ms_from_frame(b)) as f64 / 2.0).floor() as i64
    };
    let distance = |frame: i64| -> Option<f64> {
        let idx = usize::try_from(frame - first).ok()?;
        distances.get(idx).copied().flatten()
    };
    let last = first + distances.len() as i64 - 1;
    let mut out = FadeTimes::default();
    if options.fade_in {
        for f in first..=current.min(last) {
            if let Some(d) = distance(f)
                && d < options.tolerance
            {
                let fade = middle(f + 1, f) - start_ms;
                out.in_ms = Some(if (fade as f64) < limit { 0 } else { fade });
                out.in_frame = Some(f);
                break;
            }
        }
        if out.in_ms.is_none() {
            return Err(FadeProblem::InNotFound);
        }
    }
    if options.fade_out {
        for f in current..=last {
            if let Some(d) = distance(f)
                && d > options.tolerance
            {
                let fade = end_ms - middle(f - 1, f);
                out.out_ms = Some(if (fade as f64) < limit { 0 } else { fade });
                out.out_frame = Some(f);
                break;
            }
        }
        if out.out_ms.is_none() {
            return Err(FadeProblem::OutNotFound);
        }
    }
    Ok(out)
}

fn parse_number_prefix(s: &str) -> Option<(f64, usize)> {
    let trimmed = s.trim_start_matches(' ');
    let lead = s.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut has_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        has_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            has_digit = true;
            i += 1;
        }
    }
    if !has_digit {
        return None;
    }
    let val = trimmed[..i].parse::<f64>().ok()?;
    Some((val, lead + i))
}

fn clip_spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut in_block = false;
    let bytes = text.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'{' {
            in_block = true;
        } else if b == b'}' {
            in_block = false;
        }
        if !in_block || b != b'\\' {
            continue;
        }
        let rest = &text[i + 1..];
        let name_len = if rest.starts_with("clip(") {
            5
        } else if rest.starts_with("iclip(") {
            6
        } else {
            0
        };
        if name_len == 0 {
            continue;
        }
        if let Some(rel_close) = text[i + 1 + name_len..].find(')') {
            let end = i + 1 + name_len + rel_close + 1;
            out.push((i, end - i));
        }
    }
    out
}

pub fn point_clip(text: &str) -> Option<FramePoint> {
    for (at, len) in clip_spans(text) {
        let tag = &text[at..at + len];
        let open = tag.find('(')?;
        let inside = &tag[open + 1..tag.len() - 1];
        let trimmed = inside.trim_start_matches(' ');
        let Some(after_m) = trimmed.strip_prefix('m') else {
            continue;
        };
        let (x, used_x) = parse_number_prefix(after_m)?;
        let rest = &after_m[used_x..];
        let (y, used_y) = parse_number_prefix(rest)?;
        let tail = rest[used_y..].trim_start_matches(' ');
        if tail.is_empty() && x >= 0.0 && y >= 0.0 {
            return Some(FramePoint {
                x: x as i32,
                y: y as i32,
            });
        }
    }
    None
}

fn find_fad_tag(text: &str) -> Option<(usize, usize, i64, i64)> {
    let mut search = 0;
    while let Some(rel) = text[search..].find("\\fad(") {
        let at = search + rel;
        let rest = &text[at + 5..];
        if let Some((in_v, u1)) = parse_number_prefix(rest) {
            let r1 = rest[u1..].trim_start_matches(' ');
            if let Some(after_comma) = r1.strip_prefix(',')
                && let Some((out_v, u2)) = parse_number_prefix(after_comma)
            {
                let r2 = after_comma[u2..].trim_start_matches(' ');
                if r2.starts_with(')') {
                    let consumed = 5
                        + u1
                        + (rest.len() - u1 - r1.len())
                        + 1
                        + u2
                        + (after_comma.len() - u2 - r2.len())
                        + 1;
                    return Some((at, consumed, in_v as i64, out_v as i64));
                }
            }
        }
        search = at + 1;
    }
    None
}

pub fn with_fade(text: &str, in_ms: Option<i64>, out_ms: Option<i64>, drop_clip: bool) -> String {
    let mut out = text.to_owned();
    if drop_clip {
        let clips = clip_spans(&out);
        for (at, len) in clips.into_iter().rev() {
            if !out[at..at + len].contains(',') {
                out.replace_range(at..at + len, "");
            }
        }
        while let Some(empty) = out.find("{}") {
            out.replace_range(empty..empty + 2, "");
        }
    }
    let existing = find_fad_tag(&out);
    let fade_in = in_ms.unwrap_or_else(|| existing.map_or(0, |e| e.2));
    let fade_out = out_ms.unwrap_or_else(|| existing.map_or(0, |e| e.3));
    if fade_in == 0 && fade_out == 0 {
        return out;
    }
    let tag = format!("\\fad({fade_in},{fade_out})");
    if let Some((at, len, _, _)) = existing {
        out.replace_range(at..at + len, &tag);
    } else if out.starts_with('{') && out.contains('}') {
        out.insert_str(1, &tag);
    } else {
        out = format!("{{{tag}}}{out}");
    }
    out
}

pub fn replace_texts(
    session: &mut DocumentSession,
    history: &str,
    texts: &[(LineId, Vec<u8>)],
) -> Result<(), CommandRefusal> {
    if session.draft_line().is_some() {
        session.commit_draft();
    }
    let mut touches = BTreeSet::new();
    for (id, text) in texts {
        if let Some(line) = session.document().line(*id)
            && line.text != *text
        {
            touches.insert(*id);
        }
    }
    if touches.is_empty() {
        return Ok(());
    }
    let selection = session.selection().clone();
    let rev = session.revision();
    let updates: Vec<(LineId, Vec<u8>)> = texts
        .iter()
        .filter(|(id, _)| touches.contains(id))
        .cloned()
        .collect();
    session.run(Command::new(
        history.as_bytes(),
        rev,
        touches,
        true,
        move |doc| {
            let mut changed = false;
            for (id, text) in updates {
                if let Some(existing) = doc.line(id) {
                    let mut updated: Line = (**existing).clone();
                    updated.text = text;
                    if doc.replace_line(Arc::new(updated).into()) {
                        changed = true;
                    }
                }
            }
            changed
        },
    ))?;
    session.set_selection(selection);
    Ok(())
}
