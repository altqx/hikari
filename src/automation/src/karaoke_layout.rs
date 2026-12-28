use crate::extents_cache::{ExtentsCache, ExtentsCacheResult, TextMeasurePort};
use crate::karaoke_syllables::karaoke_syllables;
use crate::karaoke_templates::number_text;
use crate::script_resolution::{
    Resolution, lacks_script_resolution, layout_resolution, players_script_resolution,
    written_staged_script_resolution,
};
use hikari_document::SubtitleDocument;
use hikari_lua_protocol::{MacroDialogueLine, MacroInfoLine, MacroStyleLine};
use hikari_subtitle::{Record, SectionKind};
use std::collections::BTreeMap;
use unicode_segmentation::UnicodeSegmentation as _;

const FIELD_FONTSIZE: usize = 2;
const FIELD_PRIMARY: usize = 3;
const FIELD_SECONDARY: usize = 4;
const FIELD_OUTLINE_COLOUR: usize = 5;
const FIELD_BACK: usize = 6;
const FIELD_SCALE_X: usize = 11;
const FIELD_SCALE_Y: usize = 12;
const FIELD_SPACING: usize = 13;
const FIELD_ANGLE: usize = 14;
const FIELD_OUTLINE: usize = 16;
const FIELD_SHADOW: usize = 17;
const FIELD_ALIGNMENT: usize = 18;
const FIELD_MARGIN_L: usize = 19;
const FIELD_MARGIN_R: usize = 20;
const FIELD_MARGIN_V: usize = 21;

pub trait LayoutMeasurer {
    fn measure_layout(&mut self, style: &[String], text: &str) -> ExtentsCacheResult;
}

impl<M: TextMeasurePort + ?Sized> LayoutMeasurer for ExtentsCache<'_, M> {
    fn measure_layout(&mut self, style: &[String], text: &str) -> ExtentsCacheResult {
        self.measure(style, text)
    }
}

#[derive(Debug, Default)]
pub struct MeasuresList {
    pub entries: Vec<(Vec<String>, Vec<String>)>,
}

impl LayoutMeasurer for MeasuresList {
    fn measure_layout(&mut self, style: &[String], text: &str) -> ExtentsCacheResult {
        if let Some((_, texts)) = self.entries.iter_mut().find(|(s, _)| s.as_slice() == style) {
            texts.push(text.to_string());
        } else {
            self.entries.push((style.to_vec(), vec![text.to_string()]));
        }
        ExtentsCacheResult::default()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StyleColour {
    pub r: i32,
    pub g: i32,
    pub b: i32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StyleInfo {
    pub name: String,
    pub fields: Vec<String>,
    pub fontsize: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
    pub angle: f64,
    pub outline: f64,
    pub shadow: f64,
    pub align: i32,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub primary: StyleColour,
    pub secondary: StyleColour,
    pub outline_colour: StyleColour,
    pub back: StyleColour,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Unit {
    pub text: String,
    pub raw: String,
    pub space_stripped: String,
    pub prespace: String,
    pub postspace: String,
    pub start: f64,
    pub end: f64,
    pub duration: f64,
    pub kdur: f64,
    pub mid: f64,
    pub rel_start: f64,
    pub rel_end: f64,
    pub i: f64,
    pub left: f64,
    pub center: f64,
    pub right: f64,
    pub width: f64,
    pub top: f64,
    pub middle: f64,
    pub bottom: f64,
    pub height: f64,
    pub x: f64,
    pub y: f64,
    pub prespace_width: f64,
    pub postspace_width: f64,
    pub blank: bool,
    pub style: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CharSplit {
    #[default]
    Graphemes,
    CodePoints,
}

fn push_plain_units(slice: &str, split: CharSplit, out: &mut Vec<String>) {
    match split {
        CharSplit::CodePoints => out.extend(slice.chars().map(|c| c.to_string())),
        CharSplit::Graphemes => out.extend(slice.graphemes(true).map(str::to_string)),
    }
}

pub fn chars_of(text: &str, split: CharSplit) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && matches!(bytes.get(i + 1), Some(b'N' | b'n' | b'h')) {
            if i > start {
                push_plain_units(&text[start..i], split, &mut out);
            }
            out.push(text[i..i + 2].to_owned());
            i += 2;
            start = i;
        } else {
            i += 1;
        }
    }
    if start < bytes.len() {
        push_plain_units(&text[start..], split, &mut out);
    }
    out
}

pub fn is_blank_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(b"\xE3\x80\x80") {
            at += 3;
            continue;
        }
        if bytes[at] == b'\\' && matches!(bytes.get(at + 1), Some(b'N' | b'n' | b'h')) {
            at += 2;
            continue;
        }
        if !matches!(bytes[at], b' ' | b'\t' | b'\n' | b'\r') {
            return false;
        }
        at += 1;
    }
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineOptions {
    pub chars: bool,
    pub split: CharSplit,
    pub kara_ok: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Highlight {
    pub start: f64,
    pub end: f64,
    pub duration: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraSyllable {
    pub text: String,
    pub stripped: String,
    pub space_stripped: String,
    pub prespace: String,
    pub postspace: String,
    pub tag: String,
    pub inline_fx: String,
    pub start: f64,
    pub end: f64,
    pub duration: f64,
    pub kdur: f64,
    pub i: i32,
    pub highlights: Vec<Highlight>,
    pub furi: Vec<usize>,
    pub width: f64,
    pub height: f64,
    pub prespace_width: f64,
    pub postspace_width: f64,
    pub left: f64,
    pub center: f64,
    pub right: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraFuri {
    pub text: String,
    pub tag: String,
    pub inline_fx: String,
    pub start: f64,
    pub end: f64,
    pub duration: f64,
    pub kdur: f64,
    pub i: i32,
    pub highlight: usize,
    pub is_break: bool,
    pub spillback: bool,
    pub width: f64,
    pub height: f64,
    pub left: f64,
    pub center: f64,
    pub right: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraLine {
    pub text_stripped: String,
    pub duration: f64,
    pub width: f64,
    pub height: f64,
    pub descent: f64,
    pub extlead: f64,
    pub left: f64,
    pub center: f64,
    pub right: f64,
    pub x: f64,
    pub top: f64,
    pub middle: f64,
    pub bottom: f64,
    pub y: f64,
    pub eff_margin_l: i32,
    pub eff_margin_r: i32,
    pub eff_margin_t: i32,
    pub eff_margin_b: i32,
    pub eff_margin_v: i32,
    pub halign: String,
    pub valign: String,
    pub has_furi_style: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraUnit {
    pub i: i32,
    pub ci: i32,
    pub length: i32,
    pub tags: String,
    pub text: String,
    pub stripped: String,
    pub space_stripped: String,
    pub prespace: String,
    pub postspace: String,
    pub inline_fx: String,
    pub start: f64,
    pub end: f64,
    pub duration: f64,
    pub width: f64,
    pub left: f64,
    pub center: f64,
    pub right: f64,
    pub prespace_width: f64,
    pub postspace_width: f64,
    pub timed: bool,
    pub highlights: Vec<Highlight>,
    pub word: i32,
    pub syl: i32,
    pub kara: Vec<i32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraOkUnits {
    pub syl_ci: Vec<i32>,
    pub syl_word: Vec<i32>,
    pub syl_chars: Vec<Vec<i32>>,
    pub words: Vec<KaraUnit>,
    pub chars: Vec<KaraUnit>,
    pub fchars: Vec<KaraUnit>,
    pub length: i32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub macro_line: MacroDialogueLine,
    pub style: StyleInfo,
    pub line: Unit,
    pub syls: Vec<Unit>,
    pub chars: Vec<Vec<Unit>>,
    pub furi: Vec<Unit>,
    pub kara: KaraLine,
    pub kara_syllables: Vec<KaraSyllable>,
    pub kara_furi: Vec<KaraFuri>,
    pub syln: i32,
    pub li: f64,
    pub kara_ok: bool,
    pub signature: String,
}

#[derive(Debug, Clone, Copy, Default)]
struct MeasuredExtents {
    width: f64,
    height: f64,
    descent: f64,
    extlead: f64,
}

#[derive(Debug, Clone, Default)]
struct Work {
    has_text: bool,
    text: String,
    stripped: String,
    space_stripped: String,
    prespace: String,
    postspace: String,
    tag: String,
    inline_fx: String,
    highlights: Vec<Highlight>,
    start: f64,
    end: f64,
    duration: f64,
    kdur: f64,
    i: i32,
    furi: Vec<usize>,
    width: f64,
    height: f64,
    pre_width: f64,
    post_width: f64,
    left: f64,
    center: f64,
    right: f64,
}

#[derive(Debug, Clone, Default)]
struct Furi {
    text: String,
    tag: String,
    inline_fx: String,
    start: f64,
    end: f64,
    duration: f64,
    kdur: f64,
    i: i32,
    highlight: usize,
    is_break: bool,
    spillback: bool,
    width: f64,
    height: f64,
    left: f64,
    center: f64,
    right: f64,
}

#[derive(Debug, Clone, Default)]
struct Group {
    basewidth: f64,
    furiwidth: f64,
    syls: Vec<usize>,
    furi: Vec<usize>,
    spillback: bool,
    left: f64,
    right: f64,
    leftspill: Option<f64>,
    rightspill: Option<f64>,
}

fn trimmed_spaces(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

fn parse_number_prefix(s: &str) -> f64 {
    let text = trimmed_spaces(s);
    if text.is_empty() {
        return 0.0;
    }
    if let Ok(v) = text.parse::<f64>() {
        return v;
    }
    let bytes = text.as_bytes();
    let mut end = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end += 1;
    }
    let mut saw_digit = false;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        saw_digit = true;
        end += 1;
    }
    if end < bytes.len() && bytes[end] == b'.' {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            saw_digit = true;
            end += 1;
        }
    }
    if saw_digit && end < bytes.len() && matches!(bytes[end], b'e' | b'E') {
        let exp_start = end;
        end += 1;
        if end < bytes.len() && matches!(bytes[end], b'+' | b'-') {
            end += 1;
        }
        let digit_start = end;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end == digit_start {
            end = exp_start;
        }
    }
    if !saw_digit {
        return 0.0;
    }
    text[..end].parse::<f64>().unwrap_or(0.0)
}

fn field_number(fields: &[String], at: usize) -> f64 {
    fields.get(at).map_or(0.0, |s| parse_number_prefix(s))
}

fn field_colour(fields: &[String], at: usize) -> StyleColour {
    let mut text = fields.get(at).map_or("", |s| trimmed_spaces(s));
    if text.starts_with("&H") || text.starts_with("&h") {
        text = &text[2..];
    }
    let hex_len = text.bytes().take_while(|b| b.is_ascii_hexdigit()).count();
    let v = if hex_len == 0 {
        0u64
    } else {
        u64::from_str_radix(&text[..hex_len], 16).unwrap_or(0)
    };
    StyleColour {
        r: (v & 0xFF) as i32,
        g: ((v >> 8) & 0xFF) as i32,
        b: ((v >> 16) & 0xFF) as i32,
    }
}

fn style_of(name: String, mut fields: Vec<String>) -> StyleInfo {
    if let Some(first) = fields.first_mut() {
        *first = name.clone();
    }
    let fontsize = field_number(&fields, FIELD_FONTSIZE);
    let scale_x = field_number(&fields, FIELD_SCALE_X);
    let scale_y = field_number(&fields, FIELD_SCALE_Y);
    let spacing = field_number(&fields, FIELD_SPACING);
    let angle = field_number(&fields, FIELD_ANGLE);
    let outline = field_number(&fields, FIELD_OUTLINE);
    let shadow = field_number(&fields, FIELD_SHADOW);
    let align = field_number(&fields, FIELD_ALIGNMENT) as i32;
    let margin_l = field_number(&fields, FIELD_MARGIN_L) as i32;
    let margin_r = field_number(&fields, FIELD_MARGIN_R) as i32;
    let margin_v = field_number(&fields, FIELD_MARGIN_V) as i32;
    let primary = field_colour(&fields, FIELD_PRIMARY);
    let secondary = field_colour(&fields, FIELD_SECONDARY);
    let outline_colour = field_colour(&fields, FIELD_OUTLINE_COLOUR);
    let back = field_colour(&fields, FIELD_BACK);
    StyleInfo {
        name,
        fields,
        fontsize,
        scale_x,
        scale_y,
        spacing,
        angle,
        outline,
        shadow,
        align,
        margin_l,
        margin_r,
        margin_v,
        primary,
        secondary,
        outline_colour,
        back,
    }
}

fn furigana_of(base: &StyleInfo) -> StyleInfo {
    let mut fields = base.fields.clone();
    if fields.len() < FIELD_MARGIN_V + 2 {
        fields.resize(FIELD_MARGIN_V + 2, String::new());
    }
    fields[FIELD_FONTSIZE] = number_text(base.fontsize * 0.5);
    fields[FIELD_OUTLINE] = number_text(base.outline * 0.5);
    fields[FIELD_SHADOW] = number_text(base.shadow * 0.5);
    style_of(format!("{}-furigana", base.name), fields)
}

fn rounded(v: f64, tenths: bool) -> f64 {
    if tenths {
        (v * 10.0 + 0.5).floor() / 10.0
    } else {
        (v + 0.5).floor()
    }
}

fn first_char_bytes(s: &str) -> usize {
    let Some(&c) = s.as_bytes().first() else {
        return 0;
    };
    let n = if c < 0x80 {
        1
    } else if c < 0xE0 {
        2
    } else if c < 0xF0 {
        3
    } else {
        4
    };
    n.min(s.len())
}

fn inline_fx(text: &str) -> String {
    let bytes = text.as_bytes();
    let Some(open) = bytes.iter().position(|&b| b == b'{') else {
        return String::new();
    };
    let mut at = bytes.len();
    while at > open + 1 {
        at -= 1;
        if bytes[at] != b'-' || at < open + 2 || bytes[at - 1] != b'\\' {
            continue;
        }
        let from = at + 1;
        let mut to = from;
        while to < bytes.len() && bytes[to] != b'}' && bytes[to] != b'\\' {
            to += 1;
        }
        if to > from {
            return text[from..to].to_string();
        }
    }
    String::new()
}

fn is_blank(text: &str, duration: f64, kara_ok: bool) -> bool {
    if duration <= 0.0 && !kara_ok {
        return true;
    }
    is_blank_text(text)
}

fn furigana_layout(syls: &mut [Work], furi: &mut [Furi], mut line_width: f64) -> f64 {
    let mut groups = vec![Group::default()];
    let mut last_had_furi = false;
    let mut lg = Group::default();
    for (s, syl) in syls.iter().enumerate() {
        let syl_break = syl.furi.first().is_some_and(|&f| furi[f].is_break);
        if (syl.furi.is_empty() || syl_break || !last_had_furi) && lg.basewidth > 0.0 {
            groups.push(lg);
            lg = Group::default();
            last_had_furi = false;
        }
        lg.basewidth = lg.basewidth + syl.pre_width + syl.width + syl.post_width;
        lg.syls.push(s);
        for &f in &syl.furi {
            lg.furiwidth += furi[f].width;
            lg.spillback = lg.spillback || furi[f].spillback;
            lg.furi.push(f);
            last_had_furi = true;
        }
    }
    groups.push(lg);
    groups.push(Group::default());

    let mut curx = 0.0;
    for i in 1..(groups.len() - 1) {
        let prev_rightspill = groups[i - 1].rightspill;
        let g = &mut groups[i];
        let mut clear_prev = false;
        if g.furiwidth == 0.0 {
            g.left = curx;
            g.right = g.left + g.basewidth;
            if let Some(rs) = prev_rightspill
                && rs > 0.0
            {
                g.leftspill = Some(0.0);
                g.rightspill = Some(rs - g.basewidth);
                clear_prev = true;
            }
            curx += g.basewidth;
        } else if g.furiwidth <= g.basewidth {
            if let Some(rs) = prev_rightspill
                && rs > 0.0
            {
                curx += rs;
                clear_prev = true;
            }
            g.left = curx;
            g.right = g.left + g.basewidth;
            curx += g.basewidth;
            g.leftspill = Some((g.furiwidth - g.basewidth) / 2.0);
            g.rightspill = g.leftspill;
        } else {
            let mut effective_prev = prev_rightspill;
            if let Some(rs) = prev_rightspill
                && rs > 0.0
            {
                curx += rs;
                clear_prev = true;
                effective_prev = Some(0.0);
            }
            if g.spillback {
                g.leftspill = Some((g.furiwidth - g.basewidth) / 2.0);
                g.rightspill = g.leftspill;
                g.left = if effective_prev.is_some() {
                    curx + g.leftspill.unwrap_or(0.0)
                } else {
                    curx
                };
            } else {
                g.leftspill = Some(0.0);
                g.rightspill = Some(g.furiwidth - g.basewidth);
                g.left = curx;
            }
            g.right = g.left + g.basewidth;
            curx = g.right;
        }
        if clear_prev {
            groups[i - 1].rightspill = Some(0.0);
        }
    }

    for g in &groups {
        let mut x = g.left;
        for &s in &g.syls {
            let syl = &mut syls[s];
            syl.left = x + syl.pre_width;
            syl.center = syl.left + syl.width / 2.0;
            syl.right = syl.left + syl.width;
            x = syl.right + syl.post_width;
        }
        if x > line_width {
            line_width = x;
        }
        x = if g.furiwidth < g.basewidth || g.spillback {
            g.left + (g.basewidth - g.furiwidth) / 2.0
        } else {
            g.left
        };
        for &f in &g.furi {
            furi[f].left = x;
            furi[f].center = furi[f].left + furi[f].width / 2.0;
            furi[f].right = furi[f].left + furi[f].width;
            x = furi[f].right;
        }
    }
    line_width
}

fn basic_layout(syls: &mut [Work]) {
    let mut curx = 0.0;
    for syl in syls {
        syl.left = curx + syl.pre_width;
        syl.center = syl.left + syl.width / 2.0;
        syl.right = syl.left + syl.width;
        curx = curx + syl.pre_width + syl.width + syl.post_width;
    }
}

fn is_lua_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn tags_of(text: &str, split: CharSplit) -> Vec<(String, i32)> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut depth = 0i32;
            let mut j = i;
            while j < bytes.len() {
                if bytes[j] == b'{' {
                    depth += 1;
                } else if bytes[j] == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if j < bytes.len() {
                let pos = chars_of(&plain, split).len() as i32 + 1;
                out.push((text[i..=j].to_string(), pos));
                i = j + 1;
                continue;
            }
        }
        let ch_len = first_char_bytes(&text[i..]);
        plain.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn without_karaoke_tags(tag: &str) -> String {
    let bytes = tag.as_bytes();
    let mut out = String::with_capacity(tag.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'k' | b'K') {
            let mut j = i + 2;
            if j < bytes.len() && matches!(bytes[j], b'o' | b'f') {
                j += 1;
            }
            let digits = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > digits {
                i = j;
                continue;
            }
        }
        let ch_len = first_char_bytes(&tag[i..]);
        out.push_str(&tag[i..i + ch_len]);
        i += ch_len;
    }
    let out_bytes = out.as_bytes();
    let mut squeezed = String::with_capacity(out.len());
    let mut i = 0;
    while i < out_bytes.len() {
        if out_bytes[i] == b'{' && i + 1 < out_bytes.len() && out_bytes[i + 1] == b'}' {
            i += 2;
            continue;
        }
        let ch_len = first_char_bytes(&out[i..]);
        squeezed.push_str(&out[i..i + ch_len]);
        i += ch_len;
    }
    squeezed
}

pub struct Layout {
    styles: BTreeMap<String, StyleInfo>,
    added_styles: BTreeMap<String, StyleInfo>,
    first_style: Option<String>,
    added: usize,
    res_x: f64,
    res_y: f64,
    factor: f64,
}

impl Layout {
    pub fn from_document(document: &SubtitleDocument, video: Option<Resolution>) -> Self {
        let mut styles = Vec::new();
        for section in &document.parts().sections {
            if section.kind != SectionKind::Styles {
                continue;
            }
            for record in section.records.iter() {
                if let Record::Style(st) = record {
                    let name = String::from_utf8_lossy(&st.name).into_owned();
                    let fields = st
                        .fields
                        .iter()
                        .map(|f| String::from_utf8_lossy(f).into_owned())
                        .collect();
                    styles.push((name, fields));
                }
            }
        }
        let mut layout = Self {
            styles: BTreeMap::new(),
            added_styles: BTreeMap::new(),
            first_style: None,
            added: 0,
            res_x: 0.0,
            res_y: 0.0,
            factor: 1.0,
        };
        layout.add_styles(styles, layout_resolution(document, video), video);
        layout
    }

    pub fn from_macro_snapshot(
        info: &[MacroInfoLine],
        styles: &[MacroStyleLine],
        video: Option<Resolution>,
    ) -> Self {
        let named = styles
            .iter()
            .map(|st| {
                let name = st.fields.first().cloned().unwrap_or_default();
                (name, st.fields.clone())
            })
            .collect();
        let mut layout = Self {
            styles: BTreeMap::new(),
            added_styles: BTreeMap::new(),
            first_style: None,
            added: 0,
            res_x: 0.0,
            res_y: 0.0,
            factor: 1.0,
        };
        layout.add_styles(named, written_staged_script_resolution(info), video);
        layout
    }

    pub fn from_tables(
        styles: Vec<(String, Vec<String>)>,
        res_x: f64,
        res_y: f64,
        x_factor: f64,
    ) -> Self {
        let mut map = BTreeMap::new();
        let mut first = None;
        for (name, fields) in styles {
            if first.is_none() {
                first = Some(name.clone());
            }
            let info = style_of(name.clone(), fields);
            map.insert(name, info);
        }
        Self {
            styles: map,
            added_styles: BTreeMap::new(),
            first_style: first,
            added: 0,
            res_x,
            res_y,
            factor: x_factor,
        }
    }

    fn add_styles(
        &mut self,
        styles: Vec<(String, Vec<String>)>,
        written: Resolution,
        video: Option<Resolution>,
    ) {
        let mut order = Vec::with_capacity(styles.len());
        for (name, fields) in styles {
            let info = style_of(name.clone(), fields);
            order.push(name.clone());
            self.styles.insert(name, info);
        }
        if let Some(first) = order.first() {
            self.first_style = Some(first.clone());
        }
        for base_name in order {
            if base_name.contains("furigana") {
                continue;
            }
            let furi_name = format!("{base_name}-furigana");
            if self.styles.contains_key(&furi_name) || self.added_styles.contains_key(&furi_name) {
                continue;
            }
            if let Some(base) = self.styles.get(&base_name) {
                self.added_styles.insert(furi_name, furigana_of(base));
                self.added += 1;
            }
        }
        let res = if lacks_script_resolution(written) {
            players_script_resolution(written)
        } else {
            written
        };
        self.res_x = f64::from(res.width);
        self.res_y = f64::from(res.height);
        if let Some(v) = video
            && v.width > 0
            && v.height > 0
            && res.width > 0
            && res.height > 0
        {
            self.factor = (f64::from(v.height) / f64::from(v.width)) / (self.res_y / self.res_x);
        }
    }

    pub fn furigana_styles_added(&self) -> usize {
        self.added
    }

    pub fn without_added_styles(&mut self) {
        self.added_styles.clear();
        self.added = 0;
    }

    pub fn style(&self, name: &str) -> Option<&StyleInfo> {
        self.styles
            .get(name)
            .or_else(|| self.added_styles.get(name))
    }

    pub fn added_style(&self, name: &str) -> Option<Vec<String>> {
        self.added_styles.get(name).map(|s| s.fields.clone())
    }

    pub fn res_x(&self) -> f64 {
        self.res_x
    }

    pub fn res_y(&self) -> f64 {
        self.res_y
    }

    pub fn x_factor(&self) -> f64 {
        self.factor
    }

    fn measure(
        measurer: &mut impl LayoutMeasurer,
        style: &StyleInfo,
        text: &str,
        problems: &mut Vec<String>,
    ) -> MeasuredExtents {
        let r = measurer.measure_layout(&style.fields, text);
        if let Some(ext) = r.extents {
            return MeasuredExtents {
                width: ext.width,
                height: ext.height,
                descent: ext.descent,
                extlead: ext.ext_lead,
            };
        }
        if r.measured_now {
            problems.push(format!(
                "could not measure text in the Style \"{}\"",
                style.name
            ));
        }
        MeasuredExtents::default()
    }

    pub fn line(
        &self,
        source: &MacroDialogueLine,
        li: f64,
        options: LineOptions,
        measurer: &mut impl LayoutMeasurer,
        problems: &mut Vec<String>,
    ) -> Line {
        let kara = karaoke_syllables(&source.text, source.start_ms, source.end_ms);
        let mut syls: Vec<Work> = Vec::new();
        let mut furi: Vec<Furi> = Vec::new();
        let mut line_stripped = String::new();
        let mut inline_effect = String::new();
        let mut work = Work::default();

        for (i, syl) in kara.iter().enumerate() {
            let fx = inline_fx(&syl.text);
            if !fx.is_empty() {
                inline_effect = fx;
            }
            let st = &syl.stripped;
            let pre = st
                .bytes()
                .position(|b| !matches!(b, b' ' | b'\t'))
                .unwrap_or(st.len());
            let post = if pre == st.len() {
                st.len()
            } else {
                st.bytes()
                    .rposition(|b| !matches!(b, b' ' | b'\t'))
                    .map_or(pre, |idx| idx + 1)
            };
            let prespace = &st[..pre];
            let postspace = &st[post..];
            let mut text = st[pre..post].to_string();
            let prefix = &text[..first_char_bytes(&text)];
            let hash = prefix == "#" || prefix == "\u{FF03}";
            if !hash && i > 0 {
                work.i = syls.len() as i32;
                syls.push(work);
                work = Work::default();
            }
            work.highlights.push(Highlight {
                start: syl.start as f64,
                end: syl.end as f64,
                duration: syl.duration as f64,
            });
            if text.contains('|') || text.contains('\u{FF5C}') {
                if text.contains('\u{FF5C}') {
                    text = text.replace('\u{FF5C}', "|");
                }
                if let Some(bar) = text.find('|') {
                    let mut furi_text = text[bar + 1..].to_string();
                    text.truncate(bar);
                    let mut f = Furi::default();
                    let first_len = first_char_bytes(&furi_text);
                    let first = &furi_text[..first_len];
                    if first == "!" || first == "\u{FF01}" {
                        f.is_break = true;
                    } else if first == "<" || first == "\u{FF1C}" {
                        f.is_break = true;
                        f.spillback = true;
                    }
                    if f.is_break {
                        furi_text = furi_text[first_len..].to_string();
                    }
                    f.text = furi_text;
                    f.start = syl.start as f64;
                    f.end = syl.end as f64;
                    f.duration = syl.duration as f64;
                    f.kdur = syl.duration as f64 / 10.0;
                    f.i = syls.len() as i32;
                    f.tag = syl.tag.clone();
                    f.inline_fx = inline_effect.clone();
                    f.highlight = work.highlights.len() - 1;
                    work.furi.push(furi.len());
                    furi.push(f);
                }
            }
            if !work.has_text || !hash {
                let stripped = format!("{prespace}{text}{postspace}");
                line_stripped.push_str(&stripped);
                work.has_text = true;
                work.text = syl.text.clone();
                work.duration = syl.duration as f64;
                work.kdur = syl.duration as f64 / 10.0;
                work.start = syl.start as f64;
                work.end = syl.end as f64;
                work.tag = syl.tag.clone();
                work.inline_fx = inline_effect.clone();
                work.stripped = stripped;
                work.space_stripped = text;
                work.prespace = prespace.to_string();
                work.postspace = postspace.to_string();
            } else {
                work.duration += syl.duration as f64;
                work.kdur += syl.duration as f64 / 10.0;
                work.end = syl.end as f64;
            }
        }
        work.i = syls.len() as i32;
        syls.push(work);
        let syln = syls.len() as i32 - 1;

        let fallback_style;
        let styleref: &StyleInfo = if let Some(s) = self.style(&source.style) {
            s
        } else {
            problems.push(format!(
                "has the Style \"{}\", which the Document lacks",
                source.style
            ));
            if let Some(first_name) = &self.first_style
                && let Some(first) = self.styles.get(first_name)
            {
                first
            } else {
                fallback_style = style_of("Default".to_string(), Vec::new());
                &fallback_style
            }
        };
        let furi_style_name = format!("{}-furigana", source.style);
        let furi_style = self.style(&furi_style_name);

        let whole = Self::measure(measurer, styleref, &line_stripped, problems);
        let mut width = whole.width * self.factor;
        let height = whole.height;
        for s in &mut syls {
            let e = Self::measure(measurer, styleref, &s.space_stripped, problems);
            s.width = e.width * self.factor;
            s.height = e.height;
            s.pre_width =
                Self::measure(measurer, styleref, &s.prespace, problems).width * self.factor;
            s.post_width =
                Self::measure(measurer, styleref, &s.postspace, problems).width * self.factor;
        }
        if let Some(fs) = furi_style {
            for f in &mut furi {
                let e = Self::measure(measurer, fs, &f.text, problems);
                f.width = e.width * self.factor;
                f.height = e.height;
            }
            width = furigana_layout(&mut syls, &mut furi, width);
        } else {
            basic_layout(&mut syls);
        }

        let margin_l = if source.margin_l > 0 {
            source.margin_l
        } else {
            styleref.margin_l
        };
        let margin_r = if source.margin_r > 0 {
            source.margin_r
        } else {
            styleref.margin_r
        };
        let margin_v = if source.margin_v > 0 {
            source.margin_v
        } else {
            styleref.margin_v
        };
        let mut align = styleref.align;
        if !(1..=9).contains(&align) {
            problems.push("has a Style alignment outside 1 to 9".to_string());
            align = 2;
        }
        let column = (align - 1) % 3;
        let (left, x) = if column == 0 {
            let left = f64::from(margin_l);
            (left, left)
        } else if column == 1 {
            let left = (self.res_x - f64::from(margin_l) - f64::from(margin_r) - width) / 2.0
                + f64::from(margin_l);
            (left, left + width / 2.0)
        } else {
            let left = self.res_x - f64::from(margin_r) - width;
            (left, left + width)
        };
        let (top, middle, bottom, y) = if align <= 3 {
            let bottom = self.res_y - f64::from(margin_v);
            let middle = bottom - height / 2.0;
            let top = bottom - height;
            (top, middle, bottom, bottom)
        } else if align <= 6 {
            let top = (self.res_y - f64::from(margin_v) - f64::from(margin_v) - height) / 2.0
                + f64::from(margin_v);
            let middle = top + height / 2.0;
            let bottom = top + height;
            (top, middle, bottom, middle)
        } else {
            let top = f64::from(margin_v);
            let middle = top + height / 2.0;
            let bottom = top + height;
            (top, middle, bottom, top)
        };

        let mut kara_line = KaraLine {
            text_stripped: line_stripped.clone(),
            duration: (source.end_ms - source.start_ms) as f64,
            width,
            height,
            descent: whole.descent,
            extlead: whole.extlead,
            eff_margin_l: margin_l,
            eff_margin_r: margin_r,
            eff_margin_t: margin_v,
            eff_margin_b: margin_v,
            eff_margin_v: margin_v,
            has_furi_style: furi_style.is_some(),
            ..KaraLine::default()
        };
        if (1..=9).contains(&styleref.align) {
            kara_line.left = left;
            kara_line.center = left + width / 2.0;
            kara_line.right = left + width;
            kara_line.x = x;
            kara_line.top = top;
            kara_line.middle = middle;
            kara_line.bottom = bottom;
            kara_line.y = y;
            kara_line.halign = match column {
                0 => "left",
                1 => "center",
                _ => "right",
            }
            .to_string();
            kara_line.valign = if align <= 3 {
                "bottom"
            } else if align <= 6 {
                "middle"
            } else {
                "top"
            }
            .to_string();
        }

        let kara_syllables: Vec<KaraSyllable> = syls
            .iter()
            .map(|w| KaraSyllable {
                text: w.text.clone(),
                stripped: w.stripped.clone(),
                space_stripped: w.space_stripped.clone(),
                prespace: w.prespace.clone(),
                postspace: w.postspace.clone(),
                tag: w.tag.clone(),
                inline_fx: w.inline_fx.clone(),
                start: w.start,
                end: w.end,
                duration: w.duration,
                kdur: w.kdur,
                i: w.i,
                highlights: w.highlights.clone(),
                furi: w.furi.clone(),
                width: w.width,
                height: w.height,
                prespace_width: w.pre_width,
                postspace_width: w.post_width,
                left: w.left,
                center: w.center,
                right: w.right,
            })
            .collect();

        let kara_furi: Vec<KaraFuri> = furi
            .iter()
            .map(|f| KaraFuri {
                text: f.text.clone(),
                tag: f.tag.clone(),
                inline_fx: f.inline_fx.clone(),
                start: f.start,
                end: f.end,
                duration: f.duration,
                kdur: f.kdur,
                i: f.i,
                highlight: f.highlight,
                is_break: f.is_break,
                spillback: f.spillback,
                width: f.width,
                height: f.height,
                left: f.left,
                center: f.center,
                right: f.right,
            })
            .collect();

        let tenths = options.kara_ok;
        let lstart = source.start_ms as f64;
        let lend = source.end_ms as f64;
        let ldur = lend - lstart;
        let line_unit = Unit {
            text: line_stripped,
            raw: source.text.clone(),
            start: lstart,
            end: lend,
            duration: ldur,
            kdur: (ldur / 10.0).floor(),
            mid: lstart + ldur / 2.0,
            rel_start: 0.0,
            rel_end: ldur,
            i: li,
            left: rounded(left, tenths),
            center: rounded(left + width / 2.0, tenths),
            right: rounded(left + width, tenths),
            width: rounded(width, tenths),
            top: rounded(top, tenths),
            middle: rounded(middle, tenths),
            bottom: rounded(bottom, tenths),
            height: rounded(height, tenths),
            x: rounded(x, tenths),
            y: rounded(y, tenths),
            style: source.style.clone(),
            ..Unit::default()
        };

        let place = |u: &mut Unit,
                     syl_left: f64,
                     syl_center: f64,
                     syl_right: f64,
                     syl_width: f64,
                     syl_height: f64,
                     is_furi: bool| {
            u.left = rounded(left + syl_left, tenths);
            u.center = rounded(left + syl_center, tenths);
            u.right = rounded(left + syl_right, tenths);
            u.width = rounded(syl_width, tenths);
            if is_furi {
                u.bottom = line_unit.top;
                u.top = rounded(line_unit.top - syl_height, tenths);
                u.middle = rounded(line_unit.top - syl_height / 2.0, tenths);
            } else {
                u.top = line_unit.top;
                u.middle = line_unit.middle;
                u.bottom = line_unit.bottom;
            }
            u.height = syl_height;
            u.x = match column {
                0 => rounded(left + syl_left, tenths),
                1 => rounded(left + syl_center, tenths),
                _ => rounded(left + syl_right, tenths),
            };
            u.y = if align >= 7 {
                u.top
            } else if align >= 4 {
                u.middle
            } else {
                u.bottom
            };
        };
        let timed = |u: &mut Unit, start: f64, end: f64, duration: f64, kdur: f64| {
            u.start = start;
            u.end = end;
            u.duration = duration;
            u.kdur = kdur;
            u.mid = start + duration / 2.0;
            u.rel_start = start;
            u.rel_end = end;
        };

        let mut out_syls = Vec::with_capacity(syls.len());
        for s in &syls {
            let mut u = Unit {
                text: s.stripped.clone(),
                raw: s.text.clone(),
                space_stripped: s.space_stripped.clone(),
                prespace: s.prespace.clone(),
                postspace: s.postspace.clone(),
                prespace_width: s.pre_width,
                postspace_width: s.post_width,
                i: f64::from(s.i),
                style: source.style.clone(),
                ..Unit::default()
            };
            timed(&mut u, s.start, s.end, s.duration, s.kdur);
            place(&mut u, s.left, s.center, s.right, s.width, s.height, false);
            u.blank = is_blank(&u.text, s.duration, options.kara_ok);
            out_syls.push(u);
        }

        let mut out_chars = Vec::new();
        if options.chars {
            out_chars.reserve(syls.len());
            for s in &syls {
                let mut list = Vec::new();
                let mut at = s.left;
                for c in chars_of(&s.stripped, options.split) {
                    let w = if matches!(c.as_str(), "\\N" | "\\n") {
                        0.0
                    } else {
                        Self::measure(measurer, styleref, &c, problems).width
                    };
                    let mut u = Unit {
                        text: c.clone(),
                        raw: c.clone(),
                        space_stripped: c,
                        i: f64::from(s.i),
                        style: source.style.clone(),
                        ..Unit::default()
                    };
                    timed(&mut u, s.start, s.end, s.duration, s.kdur);
                    place(&mut u, at, at + w / 2.0, at + w, w, s.height, false);
                    u.blank = is_blank(&u.text, s.duration, options.kara_ok);
                    at += w;
                    list.push(u);
                }
                out_chars.push(list);
            }
        }

        let mut out_furi = Vec::new();
        if let Some(fs) = furi_style {
            out_furi.reserve(furi.len());
            for f in &furi {
                let mut u = Unit {
                    text: f.text.clone(),
                    raw: f.text.clone(),
                    i: f64::from(f.i),
                    style: fs.name.clone(),
                    ..Unit::default()
                };
                timed(&mut u, f.start, f.end, f.duration, f.kdur);
                place(&mut u, f.left, f.center, f.right, f.width, f.height, true);
                u.blank = is_blank(&u.text, f.duration, options.kara_ok);
                out_furi.push(u);
            }
        }

        let mut sig = format!(
            "{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{},{},{}\x1f{}\x1f{}\x1f{}x{}\x1f{}{}{}\x1f",
            source.text,
            source.start_ms,
            source.end_ms,
            source.layer,
            source.style,
            source.actor,
            source.margin_l,
            source.margin_r,
            source.margin_v,
            source.effect,
            number_text(li),
            number_text(self.res_x),
            number_text(self.res_y),
            number_text(self.factor),
            if options.kara_ok { "k" } else { "" },
            if options.chars {
                match options.split {
                    CharSplit::Graphemes => "g",
                    CharSplit::CodePoints => "c",
                }
            } else {
                ""
            },
        );
        for s in [Some(styleref), furi_style].into_iter().flatten() {
            for f in &s.fields {
                sig.push_str(f);
                sig.push(',');
            }
        }
        for (k, v) in &source.extra {
            sig.push('\x1f');
            sig.push_str(k);
            sig.push('=');
            sig.push_str(v);
        }

        Line {
            macro_line: source.clone(),
            style: styleref.clone(),
            line: line_unit,
            syls: out_syls,
            chars: out_chars,
            furi: out_furi,
            kara: kara_line,
            kara_syllables,
            kara_furi,
            syln,
            li,
            kara_ok: options.kara_ok,
            signature: sig,
        }
    }

    pub fn kara_ok_units(
        &self,
        line: &Line,
        split: CharSplit,
        measurer: &mut impl LayoutMeasurer,
        problems: &mut Vec<String>,
    ) -> KaraOkUnits {
        let mut out = KaraOkUnits::default();
        let length = |s: &str| chars_of(s, split).len() as i32;
        let styleref = &line.style;
        let kara = &line.kara_syllables;
        let syln = kara.len() as i32 - 1;
        let tags = tags_of(&line.macro_line.text, split);
        let stripped = &line.kara.text_stripped;
        out.length = length(stripped);

        out.syl_ci = vec![1; kara.len()];
        out.syl_word = vec![0; kara.len()];
        out.syl_chars = vec![Vec::new(); kara.len()];
        let mut ci = 1 + kara.first().map_or(0, |k0| length(&k0.stripped));
        for i in 1..=syln {
            out.syl_ci[i as usize] = ci;
            ci += length(&kara[i as usize].stripped);
        }

        let mut lastci = 0i32;
        let mut lastpost = 0i32;
        let mut lf = 0.0f64;
        let bytes = stripped.as_bytes();
        let mut at = 0usize;
        while at < bytes.len() {
            let start = at;
            while at < bytes.len() && is_lua_space(bytes[at]) {
                at += 1;
            }
            let word_at = at;
            while at < bytes.len() && !is_lua_space(bytes[at]) {
                at += 1;
            }
            if at == word_at {
                break;
            }
            let post_at = at;
            while at < bytes.len() && is_lua_space(bytes[at]) {
                at += 1;
            }
            let prespace = &stripped[start..word_at];
            let space_stripped = &stripped[word_at..post_at];
            let postspace = &stripped[post_at..at];
            let w_ci = length(&stripped[..start]) + 1;
            let mut w_tags = String::new();
            for (tag_text, tag_ci) in &tags {
                if *tag_ci > lastci && *tag_ci <= w_ci {
                    w_tags.push_str(&without_karaoke_tags(tag_text));
                }
            }
            let w_i = out.words.len() as i32 + 1;
            let w_stripped = format!("{prespace}{space_stripped}{postspace}");
            let w_text = format!("{w_tags}{w_stripped}");
            let w_width = Self::measure(measurer, styleref, space_stripped, problems).width;
            let w_pre_width = Self::measure(measurer, styleref, prespace, problems).width;
            let w_post_width = Self::measure(measurer, styleref, postspace, problems).width;
            let w_length = length(&w_stripped);

            let mut w = KaraUnit {
                i: w_i,
                ci: w_ci,
                length: w_length,
                tags: w_tags,
                text: w_text,
                stripped: w_stripped,
                space_stripped: space_stripped.to_string(),
                prespace: prespace.to_string(),
                postspace: postspace.to_string(),
                start: line.line.start,
                end: line.line.end,
                duration: line.line.duration,
                width: w_width,
                left: lf,
                center: lf + w_width / 2.0,
                right: lf + w_width,
                prespace_width: w_pre_width,
                postspace_width: w_post_width,
                ..KaraUnit::default()
            };

            let pre = length(prespace);
            let word_len = length(space_stripped);
            for i in 1..=syln {
                let sci = out.syl_ci[i as usize];
                if sci >= w.ci - pre - lastpost && sci < w.ci + word_len {
                    out.syl_word[i as usize] = w.i;
                    w.kara.push(i);
                }
            }
            if !w.kara.is_empty() {
                w.timed = true;
                let mut hltime = 0.0;
                for &i in &w.kara {
                    let s = &kara[i as usize];
                    for h in &s.highlights {
                        w.highlights.push(Highlight {
                            start: h.start + hltime,
                            end: h.end + hltime,
                            duration: h.duration,
                        });
                    }
                    hltime += s.duration;
                }
                let first = &kara[w.kara[0] as usize];
                let last = &kara[*w.kara.last().unwrap() as usize];
                w.start = first.start;
                w.end = last.end;
                w.duration = w.end - w.start;
                w.inline_fx = first.inline_fx.clone();
            }
            lf += w.prespace_width + w.width + w.postspace_width;
            lastci = w.ci;
            lastpost = length(&w.postspace);
            out.words.push(w);
        }

        lf = 0.0;
        let mut cci = 0i32;
        for c in chars_of(stripped, split) {
            cci += 1;
            let mut ch_tags = String::new();
            for (tag_text, tag_ci) in &tags {
                if *tag_ci == cci {
                    ch_tags.push_str(&without_karaoke_tags(tag_text));
                }
            }
            let ch_width = if matches!(c.as_str(), "\\N" | "\\n") {
                0.0
            } else {
                Self::measure(measurer, styleref, &c, problems).width
            };
            let mut ch_word = out.words.len() as i32;
            for (idx, w) in out.words.iter().enumerate() {
                if w.ci > cci {
                    ch_word = idx as i32;
                    break;
                }
            }
            let mut ch_syl = syln.max(0);
            for i in 1..=syln {
                if out.syl_ci[i as usize] > cci {
                    ch_syl = i - 1;
                    break;
                }
            }
            let mut ch = KaraUnit {
                i: cci,
                ci: cci,
                length: 1,
                tags: ch_tags.clone(),
                text: format!("{ch_tags}{c}"),
                stripped: c.clone(),
                space_stripped: c,
                width: ch_width,
                left: lf,
                center: lf + ch_width / 2.0,
                right: lf + ch_width,
                word: ch_word,
                syl: ch_syl,
                ..KaraUnit::default()
            };
            if !kara.is_empty() {
                let s = &kara[ch.syl as usize];
                ch.timed = true;
                ch.start = s.start;
                ch.end = s.end;
                ch.duration = s.duration;
                ch.inline_fx = s.inline_fx.clone();
                if out.syl_chars[ch.syl as usize].is_empty() && lf != s.left {
                    lf = s.left;
                    ch.left = lf;
                    ch.center = lf + ch.width / 2.0;
                    ch.right = lf + ch.width;
                }
                out.syl_chars[ch.syl as usize].push(cci);
            }
            lf += ch.width;
            out.chars.push(ch);
        }

        let furi_style_name = format!("{}-furigana", line.style.name);
        let furi_style = self.style(&furi_style_name);
        lf = 0.0;
        for (fi, f) in line.kara_furi.iter().enumerate() {
            let mut syl_tags = String::new();
            if f.i >= 0 && (f.i as usize) < kara.len() {
                for (block, _) in tags_of(&kara[f.i as usize].text, split) {
                    syl_tags.push_str(&without_karaoke_tags(&block));
                }
            }
            let mut fci = 0i32;
            for c in chars_of(&f.text, split) {
                fci += 1;
                let fc_width = if matches!(c.as_str(), "\\N" | "\\n") {
                    0.0
                } else {
                    furi_style.map_or(0.0, |fs| Self::measure(measurer, fs, &c, problems).width)
                };
                if fci == 1 {
                    lf = f.left;
                }
                let fc = KaraUnit {
                    length: 1,
                    tags: syl_tags.clone(),
                    text: format!("{syl_tags}{c}"),
                    stripped: c.clone(),
                    space_stripped: c,
                    inline_fx: f.inline_fx.clone(),
                    start: f.start,
                    end: f.end,
                    duration: f.duration,
                    width: fc_width,
                    left: lf,
                    center: lf + fc_width / 2.0,
                    right: lf + fc_width,
                    timed: true,
                    syl: fi as i32,
                    ..KaraUnit::default()
                };
                lf += fc.width;
                out.fchars.push(fc);
            }
        }
        out
    }
}
