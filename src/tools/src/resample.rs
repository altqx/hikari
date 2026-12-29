use crate::matrix_conversion::{MatrixConversion, convert_colours};
use crate::perspective::{
    self, LineState, OrgMode, PointF, Reader, StyleCache, TextMeasure, Transform,
};
use crate::script_resolution::{
    Resolution, atoi_bytes, players_script_resolution, written_script_resolution,
};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{
    DocumentTime, IntField, Line, LineId, Record, SharedLine, SubtitleFormat, decode_styles,
    style_raw_fields,
};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Pixels added to (`+`) or cut from (`-`) each edge of the subtitles' picture before scaling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

/// Callback invoked for each unscalable value during resampling (`row` is 1-based).
pub type ResampleWarning<'a> = &'a mut dyn FnMut(i32, &str, &str);

/// Callback invoked for each rotated line that `adjust_rotations` could not preserve (`row` is 1-based).
pub type UnadjustedWarning<'a> = &'a mut dyn FnMut(i32);

pub struct ResampleOptions<'a> {
    pub stretch: bool,
    pub edges: Edges,
    pub matrix: String,
    pub adjust_rotations: bool,
    pub frame_height: i32,
    pub measure: TextMeasure<'a>,
    pub unscaled: Option<ResampleWarning<'a>>,
    pub unadjusted: Option<UnadjustedWarning<'a>>,
    pub layout: Option<Resolution>,
}

impl Default for ResampleOptions<'_> {
    fn default() -> Self {
        Self {
            stretch: false,
            edges: Edges::default(),
            matrix: String::new(),
            adjust_rotations: true,
            frame_height: 0,
            measure: TextMeasure::default(),
            unscaled: None,
            unadjusted: None,
            layout: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionChoice {
    AsMade,
    Resample,
    Keep,
    Stretch,
    SizeOnly,
}

/// `PlayResX/Y` as players render them; see [`players_script_resolution`].
pub fn script_resolution(document: &SubtitleDocument) -> Resolution {
    players_script_resolution(written_script_resolution(document))
}

/// True when the two axes' scale factors differ by less than 1%.
pub fn same_shape(subs: Resolution, video: Resolution) -> bool {
    if subs.width < 1 || subs.height < 1 || video.width < 1 || video.height < 1 {
        return true;
    }
    let x = video.width as f64 / subs.width as f64;
    let y = video.height as f64 / subs.height as f64;
    (x / y - 1.0).abs() < 0.01
}

/// Aegisub's add borders, or remove borders when `crop`: edges giving `from` the shape of `to`.
pub fn fitting_edges(from: Resolution, to: Resolution, crop: bool) -> Edges {
    if from.width < 1 || from.height < 1 || to.width < 1 || to.height < 1 {
        return Edges::default();
    }
    let from_aspect = from.width as f64 / from.height as f64;
    let to_aspect = to.width as f64 / to.height as f64;
    if (from_aspect - to_aspect).abs() / to_aspect <= 0.01 {
        return Edges::default();
    }
    let crossed = from.height as i64 * to.width as i64 - from.width as i64 * to.height as i64;
    let mut edges = Edges::default();
    if (to_aspect > from_aspect) != crop {
        let side = (crossed / (2 * to.height as i64)) as i32;
        edges.left = side;
        edges.right = side;
    } else {
        let side = (-crossed / (2 * to.width as i64)) as i32;
        edges.top = side;
        edges.bottom = side;
    }
    edges
}

#[inline]
pub(crate) fn append_i64(out: &mut Vec<u8>, value: i64) {
    let mut buf = [0u8; 24];
    let mut n = value.unsigned_abs();
    let mut pos = buf.len();
    if n == 0 {
        out.push(b'0');
        return;
    }
    while n > 0 {
        pos -= 1;
        buf[pos] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    if value < 0 {
        pos -= 1;
        buf[pos] = b'-';
    }
    out.extend_from_slice(&buf[pos..]);
}

/// Appends `value` formatted to 3 decimal places with trailing zeros and point stripped (matching C++ `legacy::appendFloatText`).
#[inline]
pub fn append_float_text(out: &mut Vec<u8>, value: f32) {
    let v = value as f64;
    if v.is_finite() && v.abs() < 1e12 {
        let scaled = (v * 1000.0).round_ties_even() as i64;
        if scaled == 0 {
            if v.is_sign_negative() && value < 0.0 {
                out.extend_from_slice(b"-0");
            } else {
                out.push(b'0');
            }
            return;
        }
        let neg = scaled < 0;
        let abs = scaled.unsigned_abs();
        let whole = abs / 1000;
        let frac = (abs % 1000) as u32;
        if neg {
            out.push(b'-');
        }
        append_u64(out, whole);
        if frac != 0 {
            out.push(b'.');
            let d1 = (frac / 100) as u8;
            let d2 = ((frac / 10) % 10) as u8;
            let d3 = (frac % 10) as u8;
            out.push(b'0' + d1);
            if d2 != 0 || d3 != 0 {
                out.push(b'0' + d2);
                if d3 != 0 {
                    out.push(b'0' + d3);
                }
            }
        }
        return;
    }
    let mut s = String::new();
    let _ = write!(s, "{v:.3}");
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    if bytes.contains(&b'.') {
        while end > 0 && bytes[end - 1] == b'0' {
            end -= 1;
        }
        if end > 0 && bytes[end - 1] == b'.' {
            end -= 1;
        }
    }
    out.extend_from_slice(&bytes[..end]);
}

#[inline]
fn append_u64(out: &mut Vec<u8>, mut n: u64) {
    if n == 0 {
        out.push(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    while n > 0 {
        pos -= 1;
        buf[pos] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    out.extend_from_slice(&buf[pos..]);
}

pub fn float_text(value: f32) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    append_float_text(&mut out, value);
    out
}

#[inline]
fn to_c_double(bytes: &[u8]) -> Option<f64> {
    if bytes.is_empty() {
        return None;
    }
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let neg = if bytes[i] == b'-' {
        i += 1;
        true
    } else if bytes[i] == b'+' {
        i += 1;
        false
    } else {
        false
    };
    let mut int_val: u64 = 0;
    let mut int_digits = 0u32;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        if int_digits < 15 {
            int_val = int_val * 10 + (bytes[i] - b'0') as u64;
        }
        int_digits += 1;
        i += 1;
    }
    if i == bytes.len() && int_digits > 0 && int_digits <= 15 {
        let v = int_val as f64;
        return Some(if neg { -v } else { v });
    }
    if i < bytes.len() && bytes[i] == b'.' && int_digits <= 15 {
        i += 1;
        let mut frac_val: u64 = 0;
        let mut frac_digits = 0u32;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            if frac_digits < 9 {
                frac_val = frac_val * 10 + (bytes[i] - b'0') as u64;
            }
            frac_digits += 1;
            i += 1;
        }
        if i == bytes.len()
            && (int_digits > 0 || frac_digits > 0)
            && int_digits + frac_digits <= 15
            && frac_digits <= 9
        {
            const POW10: [f64; 10] = [1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9];
            let v = int_val as f64 + (frac_val as f64) / POW10[frac_digits as usize];
            return Some(if neg { -v } else { v });
        }
    }
    if bytes.iter().any(|&b| b > 0x7F) {
        return None;
    }
    let s = std::str::from_utf8(bytes).ok()?;
    let trimmed = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    if trimmed.is_empty() {
        return None;
    }
    let v = trimmed.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

#[inline]
fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if matches!(first, b' ' | b'\t' | b'\r' | b'\n') {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if matches!(last, b' ' | b'\t' | b'\r' | b'\n') {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResampleTagKind {
    Pos,
    Move,
    Bord,
    Shad,
    Org,
    Fscx,
    Fscy,
    Fsp,
    Fs,
    Clip,
    Iclip,
    Xbord,
    Xshad,
    Ybord,
    Yshad,
    P,
    PVector,
}

impl ResampleTagKind {
    const fn name(self) -> &'static str {
        match self {
            Self::Pos => "pos",
            Self::Move => "move",
            Self::Bord => "bord",
            Self::Shad => "shad",
            Self::Org => "org",
            Self::Fscx => "fscx",
            Self::Fscy => "fscy",
            Self::Fsp => "fsp",
            Self::Fs => "fs",
            Self::Clip => "clip",
            Self::Iclip => "iclip",
            Self::Xbord => "xbord",
            Self::Xshad => "xshad",
            Self::Ybord => "ybord",
            Self::Yshad => "yshad",
            Self::P => "p",
            Self::PVector => "pvector",
        }
    }

    const fn name_len(self) -> usize {
        self.name().len()
    }
}

#[inline]
fn match_resample_tag(tag: &[u8]) -> Option<ResampleTagKind> {
    if tag.len() < 2 {
        return None;
    }
    match tag[0] {
        b'p' => {
            if tag.len() > 3 && tag.starts_with(b"pos") {
                Some(ResampleTagKind::Pos)
            } else {
                Some(ResampleTagKind::P)
            }
        }
        b'm' => (tag.len() > 4 && tag.starts_with(b"move")).then_some(ResampleTagKind::Move),
        b'b' => (tag.len() > 4 && tag.starts_with(b"bord")).then_some(ResampleTagKind::Bord),
        b's' => (tag.len() > 4 && tag.starts_with(b"shad")).then_some(ResampleTagKind::Shad),
        b'o' => (tag.len() > 3 && tag.starts_with(b"org")).then_some(ResampleTagKind::Org),
        b'f' => {
            if tag.len() > 4 && tag.starts_with(b"fscx") {
                Some(ResampleTagKind::Fscx)
            } else if tag.len() > 4 && tag.starts_with(b"fscy") {
                Some(ResampleTagKind::Fscy)
            } else if tag.len() > 3 && tag.starts_with(b"fsp") {
                Some(ResampleTagKind::Fsp)
            } else if tag.len() > 2 && tag.starts_with(b"fs") {
                Some(ResampleTagKind::Fs)
            } else {
                None
            }
        }
        b'c' => (tag.len() > 4 && tag.starts_with(b"clip")).then_some(ResampleTagKind::Clip),
        b'i' => (tag.len() > 5 && tag.starts_with(b"iclip")).then_some(ResampleTagKind::Iclip),
        b'x' => {
            if tag.len() > 5 && tag.starts_with(b"xbord") {
                Some(ResampleTagKind::Xbord)
            } else if tag.len() > 5 && tag.starts_with(b"xshad") {
                Some(ResampleTagKind::Xshad)
            } else {
                None
            }
        }
        b'y' => {
            if tag.len() > 5 && tag.starts_with(b"ybord") {
                Some(ResampleTagKind::Ybord)
            } else if tag.len() > 5 && tag.starts_with(b"yshad") {
                Some(ResampleTagKind::Yshad)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct TagData {
    kind: ResampleTagKind,
    start: usize,
    len: usize,
    multi_value: bool,
}

fn parse_tags(txt: &[u8], out: &mut Vec<TagData>) {
    out.clear();
    let len = txt.len();
    if len == 0 {
        return;
    }
    let mut pos = 0usize;
    let mut plain_start = 0usize;
    let mut tags_block = false;
    let mut drawing = false;
    while pos < len {
        if !tags_block {
            if let Some(rel) = memchr::memchr2(b'{', b'}', &txt[pos..]) {
                pos += rel;
            } else {
                if drawing && plain_start < len {
                    out.push(TagData {
                        kind: ResampleTagKind::PVector,
                        start: plain_start,
                        len: len - plain_start,
                        multi_value: false,
                    });
                }
                break;
            }
        }
        let ch = txt[pos];
        if ch == b'}' {
            tags_block = false;
            plain_start = pos + 1;
        } else if ch == b'{' || pos >= len - 1 {
            tags_block = true;
            if pos >= len - 1 {
                pos += 1;
            }
            if drawing && plain_start < pos {
                out.push(TagData {
                    kind: ResampleTagKind::PVector,
                    start: plain_start,
                    len: pos - plain_start,
                    multi_value: false,
                });
            }
        } else if tags_block && ch == b'\\' {
            pos += 1;
            let tag_end = match memchr::memchr2(b'\\', b'}', &txt[pos..]) {
                Some(rel) => pos + rel,
                None => len,
            };
            let mut tag = &txt[pos..tag_end];
            if tag.last() == Some(&b')') {
                tag = &tag[..tag.len() - 1];
            }
            if let Some(kind) = match_resample_tag(tag) {
                let nlen = kind.name_len();
                let first = tag[nlen];
                if first == b'(' || first.is_ascii_digit() || matches!(first, b'.' | b'-' | b'+') {
                    let value = &tag[nlen..];
                    if kind == ResampleTagKind::P {
                        drawing = trim_ascii(value) != b"0";
                    } else if first == b'(' {
                        let inner = &value[1..];
                        let close = memchr::memchr(b')', inner).unwrap_or(inner.len());
                        out.push(TagData {
                            kind,
                            start: pos + nlen + 1,
                            len: close,
                            multi_value: true,
                        });
                    } else {
                        let val_len = if to_c_double(value).is_some() {
                            value.len()
                        } else {
                            let mut vl = 0;
                            while vl < value.len() {
                                let c = value[vl];
                                if !c.is_ascii_digit() && !matches!(c, b'.' | b'-' | b'+') {
                                    break;
                                }
                                vl += 1;
                            }
                            vl
                        };
                        out.push(TagData {
                            kind,
                            start: pos + nlen,
                            len: val_len,
                            multi_value: false,
                        });
                    }
                    pos = tag_end - 1;
                }
            }
        }
        pos += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn append_resized_tag(
    out: &mut Vec<u8>,
    tag: TagData,
    tag_value: &[u8],
    xnsize: f32,
    ynsize: f32,
    val: f32,
    val1: f32,
    val_fscx: f32,
    val_fscy: f32,
    vector_x_scale: f32,
    vector_y_scale: f32,
    edges: Edges,
    row: i32,
    warn: &mut Option<ResampleWarning<'_>>,
) {
    let clip_like = matches!(
        tag.kind,
        ResampleTagKind::Clip | ResampleTagKind::Iclip | ResampleTagKind::PVector
    );
    if clip_like && let Some(m_pos) = memchr::memchr(b'm', tag_value) {
        let start_out = out.len();
        out.extend_from_slice(&tag_value[..m_pos]);
        out.extend_from_slice(b"m ");
        let drawing = tag.kind == ResampleTagKind::PVector;
        let (xscale, yscale) = if drawing {
            (vector_x_scale, vector_y_scale)
        } else {
            (xnsize, ynsize)
        };
        let (xshift, yshift) = if drawing {
            (0, 0)
        } else {
            (edges.left, edges.top)
        };
        let mut ii = 0usize;
        let rest = &tag_value[m_pos + 1..];
        let mut i = 0;
        while i < rest.len() {
            let j = memchr::memchr(b' ', &rest[i..])
                .map(|r| i + r)
                .unwrap_or(rest.len());
            if j > i {
                let mut tkn = &rest[i..j];
                if matches!(tkn, b"m" | b"l" | b"b" | b"s" | b"c") {
                    out.extend_from_slice(tkn);
                    out.push(b' ');
                } else {
                    let has_c = tkn.ends_with(b"c");
                    if has_c {
                        tkn = &tkn[..tkn.len() - 1];
                    }
                    if let Some(mut v) = to_c_double(tkn) {
                        v = if ii.is_multiple_of(2) {
                            (v + xshift as f64) * xscale as f64
                        } else {
                            (v + yshift as f64) * yscale as f64
                        };
                        append_float_text(out, v as f32);
                    } else {
                        if let Some(cb) = warn.as_deref_mut() {
                            cb(row, &String::from_utf8_lossy(tkn), tag.kind.name());
                        }
                        out.extend_from_slice(tkn);
                    }
                    if has_c {
                        out.push(b'c');
                    }
                    out.push(b' ');
                    ii += 1;
                }
            }
            i = j + 1;
        }
        while out.len() > start_out && matches!(out.last(), Some(b' ' | b'\t')) {
            out.pop();
        }
        return;
    }

    if tag.multi_value {
        let mut ii = 0usize;
        let mut i = 0;
        let mut any = false;
        while i < tag_value.len() {
            let j = memchr::memchr(b',', &tag_value[i..])
                .map(|r| i + r)
                .unwrap_or(tag_value.len());
            if j > i {
                let tkn = trim_ascii(&tag_value[i..j]);
                if ii < 4
                    && let Some(mut v) = to_c_double(tkn)
                {
                    v = if ii.is_multiple_of(2) {
                        (v + edges.left as f64) * xnsize as f64
                    } else {
                        (v + edges.top as f64) * ynsize as f64
                    };
                    append_float_text(out, v as f32);
                } else {
                    if ii < 4
                        && let Some(cb) = warn.as_deref_mut()
                    {
                        cb(row, &String::from_utf8_lossy(tkn), tag.kind.name());
                    }
                    out.extend_from_slice(tkn);
                }
                out.push(b',');
                any = true;
                ii += 1;
            }
            i = j + 1;
        }
        if any {
            out.pop();
        }
        return;
    }

    if let Some(mut v) = to_c_double(tag_value) {
        let factor = match tag.kind {
            ResampleTagKind::Fscx => val_fscx,
            ResampleTagKind::Fscy => val_fscy,
            ResampleTagKind::Fs => val1,
            ResampleTagKind::Xbord | ResampleTagKind::Xshad => xnsize,
            ResampleTagKind::Ybord | ResampleTagKind::Yshad => ynsize,
            _ => val,
        };
        v *= factor as f64;
        append_float_text(out, v as f32);
    } else {
        if let Some(cb) = warn.as_deref_mut() {
            cb(row, &String::from_utf8_lossy(tag_value), tag.kind.name());
        }
        out.extend_from_slice(tag_value);
    }
}

/// Scales styles, non-comment line margins, positioning, clip, border, shadow, font tags, and drawings.
pub fn resize_subtitles(
    document: &mut SubtitleDocument,
    xnsize: f32,
    ynsize: f32,
    stretch: bool,
    warn: Option<ResampleWarning<'_>>,
    edges: Edges,
) {
    resize_subtitles_versioned(document, xnsize, ynsize, stretch, warn, edges, 0);
}

fn resize_subtitles_versioned(
    document: &mut SubtitleDocument,
    xnsize: f32,
    ynsize: f32,
    stretch: bool,
    mut warn: Option<ResampleWarning<'_>>,
    edges: Edges,
    change_version: u64,
) {
    let val = xnsize.min(ynsize);
    let val1 = xnsize.max(ynsize);
    let stretched = if stretch { val1 / val } else { 1.0 };
    let taller = ynsize > xnsize;
    let val_fscx = if taller { 1.0 } else { stretched };
    let val_fscy = if taller { stretched } else { 1.0 };
    let vector_x_scale = xnsize / val_fscx;
    let vector_y_scale = ynsize / val_fscy;

    let styles = decode_styles(document);
    for (i, original) in styles.iter().enumerate() {
        let mut s = original.clone();
        s.margin_left = (((atoi_bytes(&s.margin_left) + edges.left) as f32 * xnsize) as i32)
            .to_string()
            .into_bytes();
        s.margin_right = (((atoi_bytes(&s.margin_right) + edges.right) as f32 * xnsize) as i32)
            .to_string()
            .into_bytes();
        s.margin_vertical = (((atoi_bytes(&s.margin_vertical) + edges.top) as f32 * ynsize) as i32)
            .to_string()
            .into_bytes();
        let stretch_scale = |field: &mut Vec<u8>, by: f32| {
            if by == 1.0 {
                return;
            }
            let scale = to_c_double(field).unwrap_or(100.0);
            *field = float_text((scale * by as f64) as f32);
        };
        stretch_scale(&mut s.scale_x, val_fscx);
        stretch_scale(&mut s.scale_y, val_fscy);
        let fs =
            to_c_double(&s.fontsize).unwrap_or_else(|| atoi_bytes(&s.fontsize) as f64) * val as f64;
        s.fontsize = float_text(fs as f32);
        let ol = to_c_double(&s.outline_width).unwrap_or(0.0);
        s.outline_width = float_text((ol * val as f64) as f32);
        let sh = to_c_double(&s.shadow).unwrap_or(0.0);
        s.shadow = float_text((sh * val as f64) as f32);
        let fsp = to_c_double(&s.spacing).unwrap_or(0.0);
        s.spacing = float_text((fsp * val as f64) as f32);
        document.edit_style(i, style_raw_fields(&s));
    }

    let mut any_candidate = false;
    'scan: for section in document.parts().sections.iter() {
        for chunk in section.records.chunks() {
            for record in chunk.iter() {
                let Record::Line(line) = record else {
                    continue;
                };
                if line.comment {
                    continue;
                }
                if line.margin_left.value != 0
                    || line.margin_right.value != 0
                    || line.margin_vertical.value != 0
                {
                    any_candidate = true;
                    break 'scan;
                }
                let raw = if line.translation().is_empty() {
                    &line.text
                } else {
                    line.translation()
                };
                if memchr::memchr(b'{', raw).is_some() {
                    any_candidate = true;
                    break 'scan;
                }
            }
        }
    }
    if !any_candidate {
        return;
    }

    let mut tags: Vec<TagData> = Vec::with_capacity(16);
    let mut row = 0i32;
    let mut warn_scratch: Vec<u8> = Vec::new();
    document.update_lines(|line| {
        row += 1;
        if line.comment {
            return None;
        }
        let scale_margin = |field: &IntField, shift: i32, scale: f32| -> Option<IntField> {
            let v = field.value as i32;
            if v == 0 {
                return None;
            }
            let nv = ((v + shift) as f32 * scale) as i32;
            let mut lex = Vec::with_capacity(12);
            append_i64(&mut lex, nv as i64);
            Some(IntField::new(nv as i64, lex))
        };
        let ml = scale_margin(&line.margin_left, edges.left, xnsize);
        let mr = scale_margin(&line.margin_right, edges.right, xnsize);
        let mv = scale_margin(&line.margin_vertical, edges.top, ynsize);
        let margin_changed = ml.is_some() || mr.is_some() || mv.is_some();

        let is_translation = !line.translation().is_empty();
        let target: &[u8] = if is_translation {
            line.translation()
        } else {
            &line.text
        };
        let mut rebuilt_text: Option<Vec<u8>> = None;
        if memchr::memchr(b'{', target).is_some() {
            parse_tags(target, &mut tags);
            let has_effective = tags
                .iter()
                .any(|t| !(t.kind == ResampleTagKind::Fscy && val_fscy == 1.0));
            if has_effective {
                if warn.is_some() {
                    for &tag in tags.iter().rev() {
                        if tag.kind == ResampleTagKind::Fscy && val_fscy == 1.0 {
                            continue;
                        }
                        warn_scratch.clear();
                        append_resized_tag(
                            &mut warn_scratch,
                            tag,
                            &target[tag.start..tag.start + tag.len],
                            xnsize,
                            ynsize,
                            val,
                            val1,
                            val_fscx,
                            val_fscy,
                            vector_x_scale,
                            vector_y_scale,
                            edges,
                            row,
                            &mut warn,
                        );
                    }
                }
                let mut rebuilt = Vec::with_capacity(target.len() + 16);
                let mut pos = 0usize;
                let mut no_warn: Option<ResampleWarning<'_>> = None;
                for &tag in &tags {
                    if tag.kind == ResampleTagKind::Fscy && val_fscy == 1.0 {
                        continue;
                    }
                    rebuilt.extend_from_slice(&target[pos..tag.start]);
                    append_resized_tag(
                        &mut rebuilt,
                        tag,
                        &target[tag.start..tag.start + tag.len],
                        xnsize,
                        ynsize,
                        val,
                        val1,
                        val_fscx,
                        val_fscy,
                        vector_x_scale,
                        vector_y_scale,
                        edges,
                        row,
                        &mut no_warn,
                    );
                    pos = tag.start + tag.len;
                }
                rebuilt.extend_from_slice(&target[pos..]);
                rebuilt_text = Some(rebuilt);
            }
        }

        if !margin_changed && rebuilt_text.is_none() {
            return None;
        }
        let mut next = (**line).clone();
        if let Some(f) = ml {
            next.margin_left = f;
        }
        if let Some(f) = mr {
            next.margin_right = f;
        }
        if let Some(f) = mv {
            next.margin_vertical = f;
        }
        if let Some(rebuilt) = rebuilt_text {
            if is_translation {
                next.set_translation(rebuilt);
            } else {
                next.text = rebuilt;
            }
        }
        next.edited = true;
        if change_version != 0 {
            next.change_version = change_version;
        } else {
            next.change_version = next.change_version.wrapping_add(1).max(1);
        }
        Some(SharedLine::new(next))
    });
}

fn info_number(d: &SubtitleDocument, key: &[u8]) -> i32 {
    d.script_info(key).map(atoi_bytes).unwrap_or(0)
}

fn remainder_360(x: f64) -> f64 {
    let q = (x / 360.0).round_ties_even();
    x - q * 360.0
}

struct Rotation {
    rx: f64,
    ry: f64,
    z0: f64,
    z1: f64,
    stretch: bool,
    shift_x: f64,
    shift_y: f64,
}

impl Rotation {
    fn anamorphic(&self) -> bool {
        self.rx != self.ry
    }

    fn reaches(&self, s: &LineState) -> bool {
        let t = &s.transform;
        if t.frx != 0.0 || t.fry != 0.0 {
            return self.anamorphic() || (self.z1 - self.z0 * self.ry).abs() > 1e-9 * self.z1;
        }
        let turned = remainder_360(t.frz) != 0.0;
        if !self.anamorphic() {
            return false;
        }
        if self.stretch {
            turned || t.fax != 0.0 || t.fay != 0.0
        } else {
            turned && s.own_org
        }
    }
}

struct Turned {
    id: LineId,
    row: i32,
    before: LineState,
}

#[derive(Clone, Copy)]
struct Stacking {
    id: LineId,
    layer: i64,
    band: i32,
    start: DocumentTime,
    end: DocumentTime,
}

impl Stacking {
    fn of(line: &Line, tags: &LineState) -> Option<Self> {
        (tags.stacks && line.start.value < line.end.value).then(|| Self {
            id: line.id,
            layer: line.layer.value,
            band: (tags.transform.an - 1) / 3,
            start: line.start.value,
            end: line.end.value,
        })
    }

    fn may_push(&self, other: &Self) -> bool {
        self.id != other.id
            && self.layer == other.layer
            && self.band == other.band
            && self.start < other.end
            && other.start < self.end
    }
}

fn turned_lines(
    d: &SubtitleDocument,
    from: Resolution,
    rotation: &Rotation,
    options: &mut ResampleOptions<'_>,
) -> Vec<Turned> {
    let styles = StyleCache::from_document(Some(d));
    let mut reader = Reader {
        document: Some(d),
        width: from.width,
        height: from.height,
        time_ms: None,
        measure: Some(&mut options.measure),
    };
    let mut stacking = Vec::new();
    let mut reached = Vec::new();
    let mut row = 0i32;
    for line in d.lines() {
        row += 1;
        if line.comment {
            continue;
        }
        let tags = perspective::read_tags(&reader, line, &styles);
        let own = Stacking::of(line, &tags);
        stacking.extend(own);
        if rotation.reaches(&tags) {
            reached.push((row, line, tags.has_move, own));
        }
    }
    let mut out = Vec::new();
    for (row, line, has_move, own) in reached {
        let pushed = own.is_some_and(|own| stacking.iter().any(|other| own.may_push(other)));
        let read = if has_move || pushed {
            None
        } else {
            perspective::read_line(&mut reader, line, &styles)
        };
        if let Some(state) = read {
            out.push(Turned {
                id: line.id,
                row,
                before: state,
            });
        } else if let Some(cb) = options.unadjusted.as_deref_mut() {
            cb(row);
        }
    }
    out
}

fn kept_shape(before: &LineState, after: &LineState, rotation: &Rotation) -> Option<Transform> {
    let mut dx = rotation.rx;
    let mut dy = rotation.ry;
    if rotation.anamorphic() && !rotation.stretch {
        let w0 = before.bounds.width() * before.transform.fscx;
        let h0 = before.bounds.layout_height() * before.transform.fscy;
        if !w0.is_finite() || !h0.is_finite() || w0 <= 0.0 || h0 <= 0.0 {
            return None;
        }
        dx = after.bounds.width() * after.transform.fscx / w0;
        dy = after.bounds.layout_height() * after.transform.fscy / h0;
    }
    let c0 = perspective::shown_position(&before.transform, rotation.z0);
    let map = |p: PointF| PointF {
        x: ((c0.x as f64 + rotation.shift_x) * rotation.rx + dx * (p.x as f64 - c0.x as f64))
            as f32,
        y: ((c0.y as f64 + rotation.shift_y) * rotation.ry + dy * (p.y as f64 - c0.y as f64))
            as f32,
    };
    let mut quad = perspective::text_to_quad(&before.transform, before.bounds, rotation.z0);
    for p in &mut quad {
        *p = map(*p);
    }
    let mut from = after.transform;
    from.org = map(before.transform.org);
    from.bord = PointF {
        x: (before.transform.bord.x as f64 * dx) as f32,
        y: (before.transform.bord.y as f64 * dy) as f32,
    };
    from.shad = PointF {
        x: (before.transform.shad.x as f64 * dx) as f32,
        y: (before.transform.shad.y as f64 * dy) as f32,
    };
    perspective::quad_to_transform(&quad, after.bounds, OrgMode::Keep, &from, rotation.z1)
}

fn keep_shapes(
    d: &mut SubtitleDocument,
    to: Resolution,
    turned: &[Turned],
    rotation: &Rotation,
    options: &mut ResampleOptions<'_>,
    change_version: u64,
) {
    if turned.is_empty() {
        return;
    }
    let styles = StyleCache::from_document(Some(d));
    let mut edits: Vec<(LineId, Vec<u8>)> = Vec::new();
    {
        let mut reader = Reader {
            document: Some(d),
            width: to.width,
            height: to.height,
            time_ms: None,
            measure: Some(&mut options.measure),
        };
        for line in turned {
            let now = d.line(line.id);
            let after = now.and_then(|l| perspective::read_line(&mut reader, l, &styles));
            let transform = after
                .as_ref()
                .and_then(|a| kept_shape(&line.before, a, rotation));
            let Some(t) = transform else {
                if let Some(cb) = options.unadjusted.as_deref_mut() {
                    cb(line.row);
                }
                continue;
            };
            let now = now.unwrap();
            let text = perspective::write_transform_for_line(&styles, now, &t).into_bytes();
            edits.push((line.id, text));
        }
    }
    for (id, text) in edits {
        if let Some(existing) = d.line(id) {
            let mut next = (**existing).clone();
            if next.translation().is_empty() {
                next.text = text;
            } else {
                next.set_translation(text);
            }
            next.edited = true;
            if change_version != 0 {
                next.change_version = change_version;
            }
            d.replace_line(SharedLine::new(next));
        }
    }
}

/// Sets `PlayResX/Y` to `to`, optionally resampling styles, tags, drawings, 3D rotations, layout resolution, and YCbCr matrix in one undo step.
pub fn change_resolution(
    session: &mut DocumentSession,
    from: Resolution,
    to: Resolution,
    resample: bool,
    mut options: ResampleOptions<'_>,
) -> Result<(), CommandRefusal> {
    let format = session.document().parts().format;
    if format != SubtitleFormat::Ass && format != SubtitleFormat::PlainText {
        return Err(CommandRefusal::Invalid);
    }
    let conversion = if resample && !options.matrix.is_empty() {
        let written = session.document().script_info(b"YCbCr Matrix");
        let conv = written
            .and_then(|w| std::str::from_utf8(w).ok())
            .and_then(|w| MatrixConversion::between(w, &options.matrix));
        if conv.is_none() {
            return Err(CommandRefusal::Invalid);
        }
        conv
    } else {
        None
    };
    let edges = if resample {
        options.edges
    } else {
        Edges::default()
    };
    let edged = Resolution {
        width: from.width + edges.left + edges.right,
        height: from.height + edges.top + edges.bottom,
    };
    if edged.width < 1 || edged.height < 1 {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = session.document().lines().map(|l| l.id).collect();
    let revision = session.revision();
    let change_version = session.next_change_version();
    session.run(Command {
        name: b"Changing subtitles resolution".to_vec(),
        expected_revision: revision,
        touches,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            let layout_x = info_number(d, b"LayoutResX");
            let layout_y = info_number(d, b"LayoutResY");
            let has_layout = layout_x > 0 && layout_y > 0;
            let new_layout_y = if has_layout {
                layout_y
                    + (layout_y as f64 * (edges.top + edges.bottom) as f64 / from.height as f64)
                        .round() as i32
            } else {
                0
            };
            let layout_height = |script_height: i32, layout_value: i32| -> i32 {
                if has_layout {
                    layout_value
                } else if options.frame_height > 0 {
                    options.frame_height
                } else {
                    script_height
                }
            };
            let rotation = Rotation {
                rx: to.width as f64 / edged.width as f64,
                ry: to.height as f64 / edged.height as f64,
                z0: perspective::screen_z(edged.height, layout_height(edged.height, layout_y)),
                z1: perspective::screen_z(to.height, layout_height(to.height, new_layout_y)),
                stretch: options.stretch,
                shift_x: edges.left as f64,
                shift_y: edges.top as f64,
            };
            let turned = if resample && options.adjust_rotations {
                turned_lines(d, from, &rotation, &mut options)
            } else {
                Vec::new()
            };

            let set_layout = |d: &mut SubtitleDocument, layout_opt: Option<Resolution>| {
                if let Some(l) = layout_opt {
                    d.set_script_info(b"LayoutResX", l.width.to_string().into_bytes());
                    d.set_script_info(b"LayoutResY", l.height.to_string().into_bytes());
                }
                true
            };

            d.set_script_info(b"PlayResX", to.width.to_string().into_bytes());
            d.set_script_info(b"PlayResY", to.height.to_string().into_bytes());
            if !resample {
                return set_layout(d, options.layout);
            }
            if has_layout {
                let aspect_change =
                    (to.width as f64 / to.height as f64) / (from.width as f64 / from.height as f64);
                let new_layout_x =
                    (layout_x as f64 * (new_layout_y as f64 / layout_y as f64) * aspect_change)
                        .round() as i64;
                d.set_script_info(b"LayoutResX", new_layout_x.to_string().into_bytes());
                d.set_script_info(b"LayoutResY", new_layout_y.to_string().into_bytes());
            }
            resize_subtitles_versioned(
                d,
                to.width as f32 / edged.width as f32,
                to.height as f32 / edged.height as f32,
                options.stretch,
                options.unscaled.take(),
                edges,
                change_version,
            );
            keep_shapes(d, to, &turned, &rotation, &mut options, change_version);
            if let Some(conv) = conversion {
                convert_colours(d, &conv, change_version);
                d.set_script_info(b"YCbCr Matrix", options.matrix.as_bytes().to_vec());
            }
            set_layout(d, options.layout)
        },
    })
}

fn plain_preview_text(text: &[u8]) -> Vec<u8> {
    text.iter()
        .copied()
        .filter(|&c| !matches!(c, b'{' | b'}' | b'\n' | b'\r' | b'\\'))
        .collect()
}

fn rectangle_drawing(x0: i64, y0: i64, x1: i64, y1: i64) -> String {
    format!("m {x0} {y0} l {x1} {y0} {x1} {y1} {x0} {y1} ")
}

fn dashed_box(left: f64, top: f64, right: f64, bottom: f64, canvas: Resolution) -> String {
    let dash = 4i64.max((canvas.width as f64 * 0.012).round() as i64);
    let thick = 2i64.max((canvas.height as f64 / 360.0).round() as i64);
    let (l, t, r, b) = (
        left.round() as i64,
        top.round() as i64,
        right.round() as i64,
        bottom.round() as i64,
    );
    let mut shape = String::new();
    let mut x = l;
    while x < r {
        let end = (x + dash).min(r);
        shape.push_str(&rectangle_drawing(x, t, end, t + thick));
        shape.push_str(&rectangle_drawing(x, b - thick, end, b));
        x += 2 * dash;
    }
    let mut y = t;
    while y < b {
        let end = (y + dash).min(b);
        shape.push_str(&rectangle_drawing(l, y, l + thick, end));
        shape.push_str(&rectangle_drawing(r - thick, y, r, end));
        y += 2 * dash;
    }
    format!(
        "Dialogue: 2,0:00:00.00,0:00:10.00,Sign,,0,0,0,,{{\\an7\\pos(0,0)\\bord0\\shad0\\1c&HFFFFFF&\\p1}}{shape}\r\n"
    )
}

/// Builds a preview ASS script laid out at `subs` showing how `choice` transforms a dialogue line and a sign for `video`.
pub fn resolution_preview_script(
    subs: Resolution,
    video: Resolution,
    choice: ResolutionChoice,
    line: &[u8],
    sign: &[u8],
) -> Vec<u8> {
    if subs.width < 1 || subs.height < 1 || video.width < 1 || video.height < 1 {
        return Vec::new();
    }
    let w = subs.width as i64;
    let h = subs.height as i64;
    let box_left = (w as f64 * 0.6).round() as i64;
    let box_top = (h as f64 * 0.14).round() as i64;
    let box_width = (w as f64 * 0.28).round() as i64;
    let box_height = (h as f64 * 0.12).round() as i64;
    let default_fs = (h as f64 * 0.065).round() as i64;
    let default_bord = 1i64.max((h as f64 / 360.0).round() as i64);
    let default_mv = (h as f64 * 0.05).round() as i64;
    let sign_fs = (h as f64 * 0.05).round() as i64;
    let sign_rect = rectangle_drawing(0, 0, box_width, box_height);
    let sign_cx = box_left + box_width / 2;
    let sign_cy = box_top + box_height / 2;

    let mut script = format!(
        "[Script Info]\r\nScriptType: v4.00+\r\nWrapStyle: 2\r\nScaledBorderAndShadow: Yes\r\n\
         PlayResX: {w}\r\nPlayResY: {h}\r\n\r\n\
         [V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, \
         Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
         Style: Default,Arial,{default_fs},&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,{default_bord},0,2,10,10,{default_mv},1\r\n\
         Style: Sign,Arial,{sign_fs},&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,0,0,5,0,0,0,1\r\n\r\n\
         [Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
         Dialogue: 0,0:00:00.00,0:00:10.00,Sign,,0,0,0,,{{\\an7\\pos({box_left},{box_top})\\1c&H327D2E&\\p1}}{sign_rect}\r\n\
         Dialogue: 1,0:00:00.00,0:00:10.00,Sign,,0,0,0,,{{\\an5\\pos({sign_cx},{sign_cy})}}"
    )
    .into_bytes();
    script.extend_from_slice(&plain_preview_text(sign));
    script.extend_from_slice(b"\r\nDialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,,");
    script.extend_from_slice(&plain_preview_text(line));
    script.extend_from_slice(b"\r\n");

    let do_resample = matches!(
        choice,
        ResolutionChoice::Resample | ResolutionChoice::Stretch
    );
    let size_only = choice == ResolutionChoice::SizeOnly;
    if !do_resample && !size_only {
        return script;
    }
    if size_only {
        let bx = dashed_box(
            box_left as f64 * video.width as f64 / w as f64,
            box_top as f64 * video.height as f64 / h as f64,
            (box_left + box_width) as f64 * video.width as f64 / w as f64,
            (box_top + box_height) as f64 * video.height as f64 / h as f64,
            video,
        );
        script.extend_from_slice(bx.as_bytes());
    }
    let loaded = load_ass(&script);
    let mut doc = SubtitleDocument::new(loaded.document);
    if do_resample {
        resize_subtitles(
            &mut doc,
            video.width as f32 / w as f32,
            video.height as f32 / h as f32,
            choice == ResolutionChoice::Stretch,
            None,
            Edges::default(),
        );
    }
    doc.set_script_info(b"PlayResX", video.width.to_string().into_bytes());
    doc.set_script_info(b"PlayResY", video.height.to_string().into_bytes());
    encode_ass(doc.parts(), SaveOptions::default())
}
