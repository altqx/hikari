use std::collections::BTreeMap;
use std::num::IntErrorKind;

use hikari_document::SubtitleDocument;
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line as DocLine, LineId, Record, SectionKind, SubtitleFormat};
use unicode_segmentation::UnicodeSegmentation;

/// Video or script pixel resolution (`PlayResX` x `PlayResY`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resolution {
    pub width: i32,
    pub height: i32,
}

/// One `[Script Info]` key/value pair used for snapshot-based layout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroInfoLine {
    pub key: String,
    pub value: String,
}

/// One `[V4+ Styles]` row used for snapshot-based layout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroStyleLine {
    pub fields: Vec<String>,
}

/// One dialogue line normalized for layout and effect evaluation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacroDialogueLine {
    pub id: LineId,
    pub comment: bool,
    pub layer: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub style: String,
    pub actor: String,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub effect: String,
    pub text: String,
    pub extra: Vec<(String, String)>,
}

impl MacroDialogueLine {
    /// Takes the translation as the text where the line has one.
    pub fn from_doc_line(line: &DocLine) -> Self {
        let shown_text = if line.translation().is_empty() {
            &line.text
        } else {
            line.translation()
        };
        Self {
            id: line.id,
            comment: line.comment,
            layer: line.layer.value as i32,
            start_ms: line.start.value.microseconds() / 1000,
            end_ms: line.end.value.microseconds() / 1000,
            style: String::from_utf8_lossy(&line.style).into_owned(),
            actor: String::from_utf8_lossy(&line.actor).into_owned(),
            margin_l: line.margin_left.value as i32,
            margin_r: line.margin_right.value as i32,
            margin_v: line.margin_vertical.value as i32,
            effect: String::from_utf8_lossy(&line.effect).into_owned(),
            text: String::from_utf8_lossy(shown_text).into_owned(),
            extra: line
                .extra()
                .iter()
                .map(|e| {
                    (
                        String::from_utf8_lossy(&e.key).into_owned(),
                        String::from_utf8_lossy(&e.value).into_owned(),
                    )
                })
                .collect(),
        }
    }
}

/// RGB colour extracted from an ASS style field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StyleColour {
    pub r: i32,
    pub g: i32,
    pub b: i32,
}

/// Parsed ASS v4+ style metrics used by karaoke layout and source-tag fallbacks.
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

impl StyleInfo {
    pub fn to_measure_style(&self) -> TextMeasureStyle {
        let f = &self.fields;
        let font_family = f
            .get(1)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Arial".to_owned());
        let flag = |idx: usize| -> bool {
            f.get(idx)
                .map(|s| parse_prefix_i32(s) != 0)
                .unwrap_or(false)
        };
        let encoding = f.get(22).map(|s| parse_prefix_i32(s)).unwrap_or(1);
        TextMeasureStyle {
            font_family,
            font_size: self.fontsize,
            bold: flag(7),
            italic: flag(8),
            underline: flag(9),
            strikeout: flag(10),
            scale_x: self.scale_x,
            scale_y: self.scale_y,
            spacing: self.spacing,
            encoding,
        }
    }
}

/// Cached text measurement result, matching `ExtentsCache` deduplication.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtentsResult {
    pub extents: Option<TextExtents>,
    pub measured_now: bool,
}

/// Per-run `(style_fields, text)` cache over a [`TextMeasurePort`].
pub struct ExtentsCache<'a> {
    port: &'a dyn TextMeasurePort,
    cache: BTreeMap<(Vec<String>, String), Option<TextExtents>>,
    measured_count: usize,
}

impl<'a> ExtentsCache<'a> {
    pub fn new(port: &'a dyn TextMeasurePort) -> Self {
        Self {
            port,
            cache: BTreeMap::new(),
            measured_count: 0,
        }
    }

    pub fn measure(&mut self, style: &StyleInfo, text: &str) -> ExtentsResult {
        let key = (style.fields.clone(), text.to_owned());
        if let Some(&cached) = self.cache.get(&key) {
            return ExtentsResult {
                extents: cached,
                measured_now: false,
            };
        }
        let extents = self.port.measure(&style.to_measure_style(), text);
        self.measured_count += 1;
        self.cache.insert(key, extents);
        ExtentsResult {
            extents,
            measured_now: true,
        }
    }

    pub fn measured(&self) -> usize {
        self.measured_count
    }

    pub fn clear(&mut self) {
        self.cache.clear();
        self.measured_count = 0;
    }
}

/// Formats a double as LuaJIT's `tostring` (`%.14g`), locale-independently.
pub fn number_text(v: f64) -> String {
    if v.is_nan() {
        return "nan".to_owned();
    }
    if v.is_infinite() {
        return if v.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let scientific = format!("{v:.13e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-4..14).contains(&exponent) {
        let decimals = (13 - exponent) as usize;
        return without_trailing_zeros(&format!("{v:.decimals$}")).to_owned();
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!(
        "{}e{sign}{:02}",
        without_trailing_zeros(mantissa),
        exponent.unsigned_abs()
    )
}

fn without_trailing_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

/// Whether `char` units split into Unicode grapheme clusters or scalar values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CharSplit {
    #[default]
    Graphemes,
    CodePoints,
}

fn push_plain_chars(text: &str, split: CharSplit, out: &mut Vec<String>) {
    match split {
        CharSplit::CodePoints => out.extend(text.chars().map(|c| c.to_string())),
        CharSplit::Graphemes => out.extend(text.graphemes(true).map(str::to_owned)),
    }
}

pub fn chars_of(text: &str, split: CharSplit) -> Vec<String> {
    let mut out = Vec::new();
    let mut plain_from = 0;
    let mut at = 0;
    while let Some(found) = text[at..].find('\\') {
        let slash = at + found;
        at = slash + 1;
        if text[at..].starts_with(['N', 'n', 'h']) {
            at += 1;
            push_plain_chars(&text[plain_from..slash], split, &mut out);
            out.push(text[slash..at].to_owned());
            plain_from = at;
        }
    }
    push_plain_chars(&text[plain_from..], split, &mut out);
    out
}

/// Options controlling karaoke line layout.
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

/// One laid-out karaoke unit (line, syllable, char, or furigana).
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

/// Unrounded syllable layout as karaskel leaves it in `line.kara`.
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
    pub furi: Vec<i32>,
    pub width: f64,
    pub height: f64,
    pub prespace_width: f64,
    pub postspace_width: f64,
    pub left: f64,
    pub center: f64,
    pub right: f64,
}

/// Unrounded furigana entry as `line.furi` holds it.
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

/// Unrounded line-level karaskel metrics.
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

/// Laid-out dialogue line with syllables, chars, furigana, and deterministic cache signature.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaidLine {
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

/// Raw karaoke syllable parsed from ASS `\k`/`\K`/`\kf`/`\ko` tags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawKaraokeSyllable {
    pub duration: i32,
    pub start: i32,
    pub end: i32,
    pub tag: String,
    pub text: String,
    pub stripped: String,
}

/// Splits ASS dialogue text into karaoke syllables matching `aegisub.parse_karaoke_data`.
pub fn parse_karaoke_syllables(raw: &str, start_ms: i64, end_ms: i64) -> Vec<RawKaraokeSyllable> {
    let text: Vec<u16> = raw.encode_utf16().collect();
    let mut out = vec![RawKaraokeSyllable::default()];
    let tags = find_karaoke_tags(&text);
    let mut ktime: i32 = 0;
    let mut last_position: usize = 0;
    let tag_count = tags.len();

    for i in 0..tag_count {
        let tdata = &tags[i];
        let next_kstart: i64 = if i + 1 < tag_count {
            let mut nk = tags[i + 1].start_text_pos as i64;
            let newtxt = utf16_mid(
                &text,
                last_position,
                (nk as usize).saturating_sub(last_position),
            );
            if let Some(bracket_start) = newtxt.iter().rposition(|&c| c == b'{' as u16) {
                nk = (last_position + bracket_start) as i64 - 1;
            } else {
                let bracket_end = newtxt
                    .iter()
                    .rposition(|&c| c == b'}' as u16)
                    .map(|p| p + 1)
                    .unwrap_or(0);
                if let Some(rel_slash) = newtxt[bracket_end.min(newtxt.len())..]
                    .iter()
                    .position(|&c| c == b'\\' as u16)
                {
                    let first_slash = bracket_end + rel_slash;
                    nk = first_slash as i64 - 1;
                }
            }
            nk
        } else {
            text.len() as i64
        };

        let val_str = String::from_utf16_lossy(&tdata.value);
        let kdur = parse_prefix_i32(&val_str).saturating_mul(10);
        let mut ktext = Vec::new();
        if next_kstart >= 0 {
            let before_len = (tdata.start_text_pos as usize)
                .saturating_sub(last_position)
                .saturating_sub(tdata.name.len())
                .saturating_sub(1);
            ktext.extend_from_slice(utf16_mid(&text, last_position, before_len));
            let new_start = tdata.start_text_pos as usize + tdata.value.len();
            let tail_len = (next_kstart as usize + 1).saturating_sub(new_start);
            ktext.extend_from_slice(utf16_mid(&text, new_start, tail_len));
            ktext = utf16_replace_empty_braces(&ktext);
        }
        let start = ktime;
        ktime = ktime.saturating_add(kdur);
        let ktext_str = String::from_utf16_lossy(&ktext);
        let stripped = String::from_utf16_lossy(&utf16_without_blocks(&ktext));
        out.push(RawKaraokeSyllable {
            duration: kdur,
            start,
            end: ktime,
            tag: String::from_utf16_lossy(&tdata.name),
            text: ktext_str,
            stripped,
        });
        last_position = (next_kstart + 1).max(0) as usize;
    }

    if out.len() < 2 {
        let duration = (end_ms - start_ms) as i32;
        out.push(RawKaraokeSyllable {
            duration,
            start: 0,
            end: duration,
            tag: "k".to_owned(),
            text: String::from_utf16_lossy(&text),
            stripped: String::from_utf16_lossy(&utf16_without_blocks(&text)),
        });
    }
    out
}

/// Written `PlayResX`/`PlayResY` in a [`SubtitleDocument`].
pub fn written_script_resolution_doc(document: &SubtitleDocument) -> Resolution {
    let read = |key: &[u8]| -> i32 {
        document
            .script_info(key)
            .map(|v| parse_prefix_i32(&String::from_utf8_lossy(v)))
            .unwrap_or(0)
    };
    Resolution {
        width: read(b"PlayResX"),
        height: read(b"PlayResY"),
    }
}

/// Written `PlayResX`/`PlayResY` in a snapshot info list.
pub fn written_script_resolution_info(info: &[MacroInfoLine]) -> Resolution {
    let mut r = Resolution::default();
    for entry in info {
        if entry.key == "PlayResX" {
            r.width = parse_prefix_i32(&entry.value);
        } else if entry.key == "PlayResY" {
            r.height = parse_prefix_i32(&entry.value);
        }
    }
    r
}

pub fn lacks_script_resolution(written: Resolution) -> bool {
    written.width < 1 || written.height < 1
}

pub fn legacy_script_resolution(written: Resolution) -> Resolution {
    let (mut x, mut y) = (written.width, written.height);
    if x < 1 && y < 1 {
        return Resolution {
            width: 1280,
            height: 720,
        };
    }
    if x < 1 {
        x = ((y as f32) as f64 * (16.0 / 9.0)) as i32;
    } else if y < 1 {
        y = ((x as f32) as f64 * (9.0 / 16.0)) as i32;
    }
    Resolution {
        width: x,
        height: y,
    }
}

pub fn players_script_resolution(written: Resolution) -> Resolution {
    let (mut x, mut y) = (written.width, written.height);
    if x < 1 && y < 1 {
        return Resolution {
            width: 384,
            height: 288,
        };
    }
    if x < 1 {
        x = if y == 1024 {
            1280
        } else {
            ((i64::from(y) * 4 / 3) as i32).max(1)
        };
    } else if y < 1 {
        y = if x == 1280 {
            1024
        } else {
            ((i64::from(x) * 3 / 4) as i32).max(1)
        };
    }
    Resolution {
        width: x,
        height: y,
    }
}

pub fn suggested_script_resolution(written: Resolution, video: Option<Resolution>) -> Resolution {
    if let Some(v) = video
        && v.width > 0
        && v.height > 0
    {
        return v;
    }
    legacy_script_resolution(written)
}

pub fn layout_resolution_doc(document: &SubtitleDocument, video: Option<Resolution>) -> Resolution {
    let has_dialogue = document.lines().any(|l| !l.comment);
    let written = written_script_resolution_doc(document);
    if !lacks_script_resolution(written) {
        return written;
    }
    if has_dialogue {
        players_script_resolution(written)
    } else {
        suggested_script_resolution(written, video)
    }
}

/// Stamps `PlayResX`/`PlayResY` on an ASS document when it lacks a script resolution.
pub fn stamp_script_resolution(document: &mut SubtitleDocument, resolution: Resolution) -> bool {
    if document.parts().format != SubtitleFormat::Ass
        || resolution.width < 1
        || resolution.height < 1
        || !lacks_script_resolution(written_script_resolution_doc(document))
    {
        return false;
    }
    document.set_script_info(b"PlayResX", resolution.width.to_string().into_bytes());
    document.set_script_info(b"PlayResY", resolution.height.to_string().into_bytes());
    true
}

/// Karaskel-compatible karaoke layout engine over a cached [`TextMeasurePort`].
pub struct Layout<'a, 'b> {
    extents: &'a mut ExtentsCache<'b>,
    styles: BTreeMap<String, StyleInfo>,
    added_styles: BTreeMap<String, StyleInfo>,
    first_style_name: Option<String>,
    added_count: usize,
    res_x: f64,
    res_y: f64,
    x_factor: f64,
}

impl<'a, 'b> Layout<'a, 'b> {
    pub fn from_document(
        document: &SubtitleDocument,
        extents: &'a mut ExtentsCache<'b>,
        video: Option<Resolution>,
    ) -> Self {
        let mut raw_styles = Vec::new();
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
                    raw_styles.push((name, fields));
                }
            }
        }
        let mut this = Self {
            extents,
            styles: BTreeMap::new(),
            added_styles: BTreeMap::new(),
            first_style_name: None,
            added_count: 0,
            res_x: 0.0,
            res_y: 0.0,
            x_factor: 1.0,
        };
        this.add_styles(raw_styles, layout_resolution_doc(document, video), video);
        this
    }

    pub fn from_snapshot(
        info: &[MacroInfoLine],
        styles: &[MacroStyleLine],
        extents: &'a mut ExtentsCache<'b>,
        video: Option<Resolution>,
    ) -> Self {
        let raw_styles = styles
            .iter()
            .map(|st| {
                let name = st
                    .fields
                    .first()
                    .map(|f| f.trim().to_owned())
                    .unwrap_or_default();
                (name, st.fields.clone())
            })
            .collect();
        let mut this = Self {
            extents,
            styles: BTreeMap::new(),
            added_styles: BTreeMap::new(),
            first_style_name: None,
            added_count: 0,
            res_x: 0.0,
            res_y: 0.0,
            x_factor: 1.0,
        };
        this.add_styles(raw_styles, written_script_resolution_info(info), video);
        this
    }

    pub fn from_explicit(
        styles: Vec<(String, Vec<String>)>,
        res_x: f64,
        res_y: f64,
        x_factor: f64,
        extents: &'a mut ExtentsCache<'b>,
    ) -> Self {
        let mut this = Self {
            extents,
            styles: BTreeMap::new(),
            added_styles: BTreeMap::new(),
            first_style_name: None,
            added_count: 0,
            res_x,
            res_y,
            x_factor,
        };
        for (name, fields) in styles {
            if this.first_style_name.is_none() {
                this.first_style_name = Some(name.clone());
            }
            let info = style_of(name.clone(), fields);
            this.styles.insert(name, info);
        }
        this
    }

    fn add_styles(
        &mut self,
        styles: Vec<(String, Vec<String>)>,
        written: Resolution,
        video: Option<Resolution>,
    ) {
        let mut order = Vec::new();
        for (name, fields) in styles {
            let info = style_of(name.clone(), fields);
            self.styles.insert(name.clone(), info);
            order.push(name);
        }
        self.first_style_name = order.first().cloned();
        for base_name in &order {
            if base_name.contains("furigana") {
                continue;
            }
            let furi_name = format!("{base_name}-furigana");
            if self.styles.contains_key(&furi_name) || self.added_styles.contains_key(&furi_name) {
                continue;
            }
            if let Some(base) = self.styles.get(base_name) {
                let furi = furigana_of(base);
                self.added_styles.insert(furi_name, furi);
                self.added_count += 1;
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
            self.x_factor = (f64::from(v.height) / f64::from(v.width)) / (self.res_y / self.res_x);
        }
    }

    pub fn furigana_styles_added(&self) -> usize {
        self.added_count
    }

    pub fn without_added_styles(&mut self) {
        self.added_styles.clear();
        self.added_count = 0;
    }

    pub fn style(&self, name: &str) -> Option<&StyleInfo> {
        self.styles
            .get(name)
            .or_else(|| self.added_styles.get(name))
    }

    pub fn added_style(&self, name: &str) -> Option<&[String]> {
        self.added_styles.get(name).map(|s| s.fields.as_slice())
    }

    pub fn res_x(&self) -> f64 {
        self.res_x
    }

    pub fn res_y(&self) -> f64 {
        self.res_y
    }

    pub fn x_factor(&self) -> f64 {
        self.x_factor
    }

    fn measure(
        &mut self,
        style: &StyleInfo,
        text: &str,
        problems: &mut Vec<String>,
    ) -> TextExtents {
        let r = self.extents.measure(style, text);
        if let Some(e) = r.extents {
            return e;
        }
        if r.measured_now {
            problems.push(format!(
                "could not measure text in the Style \"{}\"",
                style.name
            ));
        }
        TextExtents::default()
    }

    pub fn line(
        &mut self,
        source: &MacroDialogueLine,
        li: f64,
        options: LineOptions,
        problems: &mut Vec<String>,
    ) -> LaidLine {
        let kara = parse_karaoke_syllables(&source.text, source.start_ms, source.end_ms);
        let mut syls: Vec<Work> = Vec::new();
        let mut furi: Vec<FuriWork> = Vec::new();
        let mut line_stripped = String::new();
        let mut inline_effect = String::new();
        let mut work = Work::default();

        for (i, syl) in kara.iter().enumerate() {
            let fx = inline_fx(&syl.text);
            if !fx.is_empty() {
                inline_effect = fx;
            }
            let st = &syl.stripped;
            let pre = st.find(|c: char| c != ' ' && c != '\t').unwrap_or(st.len());
            let post = if pre == st.len() {
                st.len()
            } else {
                st.rfind(|c: char| c != ' ' && c != '\t')
                    .map(|p| p + st[p..].chars().next().map_or(1, char::len_utf8))
                    .unwrap_or(st.len())
            };
            let prespace = st[..pre].to_owned();
            let postspace = st[post..].to_owned();
            let mut text = st[pre..post].to_owned();
            let prefix = first_char_slice(&text);
            let hash = prefix == "#" || prefix == "\u{FF03}";
            if !hash && i > 0 {
                work.i = syls.len() as i32;
                syls.push(work);
                work = Work::default();
            }
            work.highlights.push(Highlight {
                start: f64::from(syl.start),
                end: f64::from(syl.end),
                duration: f64::from(syl.duration),
            });
            if text.contains('|') || text.contains('\u{FF5C}') {
                text = text.replace('\u{FF5C}', "|");
                if let Some(bar) = text.find('|') {
                    let mut furi_text = text[bar + 1..].to_owned();
                    text.truncate(bar);
                    let first = first_char_slice(&furi_text).to_owned();
                    let (is_break, spillback) = if first == "!" || first == "\u{FF01}" {
                        (true, false)
                    } else if first == "<" || first == "\u{FF1C}" {
                        (true, true)
                    } else {
                        (false, false)
                    };
                    if is_break {
                        furi_text = furi_text[first.len()..].to_owned();
                    }
                    let f = FuriWork {
                        text: furi_text,
                        tag: syl.tag.clone(),
                        inline_fx: inline_effect.clone(),
                        start: f64::from(syl.start),
                        end: f64::from(syl.end),
                        duration: f64::from(syl.duration),
                        kdur: f64::from(syl.duration) / 10.0,
                        i: syls.len() as i32,
                        highlight: work.highlights.len() - 1,
                        is_break,
                        spillback,
                        ..FuriWork::default()
                    };
                    work.furi.push(furi.len() as i32);
                    furi.push(f);
                }
            }
            if !work.has_text || !hash {
                let combined = format!("{prespace}{text}{postspace}");
                line_stripped.push_str(&combined);
                work.has_text = true;
                work.text = syl.text.clone();
                work.duration = f64::from(syl.duration);
                work.kdur = f64::from(syl.duration) / 10.0;
                work.start = f64::from(syl.start);
                work.end = f64::from(syl.end);
                work.tag = syl.tag.clone();
                work.inline_fx = inline_effect.clone();
                work.stripped = combined;
                work.space_stripped = text;
                work.prespace = prespace;
                work.postspace = postspace;
            } else {
                work.duration += f64::from(syl.duration);
                work.kdur += f64::from(syl.duration) / 10.0;
                work.end = f64::from(syl.end);
            }
        }
        work.i = syls.len() as i32;
        syls.push(work);
        let syln = syls.len() as i32 - 1;

        let styleref = match self.style(&source.style).cloned() {
            Some(s) => s,
            None => {
                problems.push(format!(
                    "has the Style \"{}\", which the Document lacks",
                    source.style
                ));
                self.first_style_name
                    .as_deref()
                    .and_then(|n| self.style(n).cloned())
                    .unwrap_or_else(|| style_of("Default".to_owned(), Vec::new()))
            }
        };
        let furi_style_name = format!("{}-furigana", source.style);
        let furi_style = self.style(&furi_style_name).cloned();

        let whole = self.measure(&styleref, &line_stripped, problems);
        let mut width = whole.width * self.x_factor;
        let height = whole.height;
        for s in &mut syls {
            let e = self.measure(&styleref, &s.space_stripped, problems);
            s.width = e.width * self.x_factor;
            s.height = e.height;
            s.pre_width = self.measure(&styleref, &s.prespace, problems).width * self.x_factor;
            s.post_width = self.measure(&styleref, &s.postspace, problems).width * self.x_factor;
        }
        if let Some(fs) = &furi_style {
            for f in &mut furi {
                let e = self.measure(fs, &f.text, problems);
                f.width = e.width * self.x_factor;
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
            problems.push("has a Style alignment outside 1 to 9".to_owned());
            align = 2;
        }
        let column = (align - 1) % 3;
        let (left, x) = if column == 0 {
            (f64::from(margin_l), f64::from(margin_l))
        } else if column == 1 {
            let l = (self.res_x - f64::from(margin_l) - f64::from(margin_r) - width) / 2.0
                + f64::from(margin_l);
            (l, l + width / 2.0)
        } else {
            let l = self.res_x - f64::from(margin_r) - width;
            (l, l + width)
        };
        let (top, middle, bottom, y) = if align <= 3 {
            let b = self.res_y - f64::from(margin_v);
            let m = b - height / 2.0;
            let t = b - height;
            (t, m, b, b)
        } else if align <= 6 {
            let t = (self.res_y - f64::from(margin_v) - f64::from(margin_v) - height) / 2.0
                + f64::from(margin_v);
            let m = t + height / 2.0;
            let b = t + height;
            (t, m, b, m)
        } else {
            let t = f64::from(margin_v);
            let m = t + height / 2.0;
            let b = t + height;
            (t, m, b, t)
        };

        let mut kara_line = KaraLine {
            text_stripped: line_stripped.clone(),
            duration: (source.end_ms - source.start_ms) as f64,
            width,
            height,
            descent: whole.descent,
            extlead: whole.ext_lead,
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
            .to_owned();
            kara_line.valign = if align <= 3 {
                "bottom"
            } else if align <= 6 {
                "middle"
            } else {
                "top"
            }
            .to_owned();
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
                start: s.start,
                end: s.end,
                duration: s.duration,
                kdur: s.kdur,
                mid: s.start + s.duration / 2.0,
                rel_start: s.start,
                rel_end: s.end,
                i: f64::from(s.i),
                style: source.style.clone(),
                ..Unit::default()
            };
            place(&mut u, s.left, s.center, s.right, s.width, s.height, false);
            u.blank = is_blank(&u.text, s.duration, options.kara_ok);
            out_syls.push(u);
        }

        let mut out_chars = Vec::new();
        if options.chars {
            for s in &syls {
                let mut list = Vec::new();
                let mut at = s.left;
                for c in chars_of(&s.stripped, options.split) {
                    let w = if matches!(c.as_str(), "\\N" | "\\n") {
                        0.0
                    } else {
                        self.measure(&styleref, &c, problems).width
                    };
                    let mut u = Unit {
                        text: c.clone(),
                        raw: c.clone(),
                        space_stripped: c,
                        start: s.start,
                        end: s.end,
                        duration: s.duration,
                        kdur: s.kdur,
                        mid: s.start + s.duration / 2.0,
                        rel_start: s.start,
                        rel_end: s.end,
                        i: f64::from(s.i),
                        style: source.style.clone(),
                        ..Unit::default()
                    };
                    place(&mut u, at, at + w / 2.0, at + w, w, s.height, false);
                    u.blank = is_blank(&u.text, s.duration, options.kara_ok);
                    at += w;
                    list.push(u);
                }
                out_chars.push(list);
            }
        }

        let mut out_furi = Vec::new();
        if let Some(fs) = &furi_style {
            for f in &furi {
                let mut u = Unit {
                    text: f.text.clone(),
                    raw: f.text.clone(),
                    start: f.start,
                    end: f.end,
                    duration: f.duration,
                    kdur: f.kdur,
                    mid: f.start + f.duration / 2.0,
                    rel_start: f.start,
                    rel_end: f.end,
                    i: f64::from(f.i),
                    style: fs.name.clone(),
                    ..Unit::default()
                };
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
            number_text(self.x_factor),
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
        for f in &styleref.fields {
            sig.push_str(f);
            sig.push(',');
        }
        if let Some(fs) = &furi_style {
            for f in &fs.fields {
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

        LaidLine {
            macro_line: source.clone(),
            style: styleref,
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
}

fn parse_prefix_i32(text: &str) -> i32 {
    let trimmed = text.trim_start_matches([' ', '\t']);
    let mut end = 0usize;
    for (idx, b) in trimmed.bytes().enumerate() {
        if idx == 0 && (b == b'+' || b == b'-') {
            end = 1;
        } else if b.is_ascii_digit() {
            end = idx + 1;
        } else {
            break;
        }
    }
    trimmed[..end]
        .parse::<i32>()
        .unwrap_or_else(|e| match e.kind() {
            IntErrorKind::PosOverflow => i32::MAX,
            IntErrorKind::NegOverflow => i32::MIN,
            _ => 0,
        })
}

fn parse_field_f64(fields: &[String], at: usize) -> f64 {
    let text = fields.get(at).map(|s| s.trim()).unwrap_or("");
    let text = text.strip_prefix('+').unwrap_or(text);
    text.parse::<f64>().unwrap_or(0.0)
}

fn parse_style_colour(fields: &[String], at: usize) -> StyleColour {
    let raw = fields.get(at).map(|s| s.trim()).unwrap_or("");
    let hex = raw
        .strip_prefix("&H")
        .or_else(|| raw.strip_prefix("&h"))
        .unwrap_or(raw);
    let end = hex.bytes().take_while(u8::is_ascii_hexdigit).count();
    let v = u64::from_str_radix(&hex[..end], 16).unwrap_or(0);
    StyleColour {
        r: (v & 0xFF) as i32,
        g: ((v >> 8) & 0xFF) as i32,
        b: ((v >> 16) & 0xFF) as i32,
    }
}

pub(crate) fn style_of(name: String, mut fields: Vec<String>) -> StyleInfo {
    if let Some(first) = fields.first_mut() {
        *first = name.clone();
    }
    let fontsize = parse_field_f64(&fields, 2);
    let scale_x = parse_field_f64(&fields, 11);
    let scale_y = parse_field_f64(&fields, 12);
    let spacing = parse_field_f64(&fields, 13);
    let angle = parse_field_f64(&fields, 14);
    let outline = parse_field_f64(&fields, 16);
    let shadow = parse_field_f64(&fields, 17);
    let align = parse_field_f64(&fields, 18) as i32;
    let margin_l = parse_field_f64(&fields, 19) as i32;
    let margin_r = parse_field_f64(&fields, 20) as i32;
    let margin_v = parse_field_f64(&fields, 21) as i32;
    let primary = parse_style_colour(&fields, 3);
    let secondary = parse_style_colour(&fields, 4);
    let outline_colour = parse_style_colour(&fields, 5);
    let back = parse_style_colour(&fields, 6);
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
    if fields.len() < 23 {
        fields.resize(23, String::new());
    }
    fields[2] = number_text(base.fontsize * 0.5);
    fields[16] = number_text(base.outline * 0.5);
    fields[17] = number_text(base.shadow * 0.5);
    style_of(format!("{}-furigana", base.name), fields)
}

fn rounded(v: f64, tenths: bool) -> f64 {
    if tenths {
        (v * 10.0 + 0.5).floor() / 10.0
    } else {
        (v + 0.5).floor()
    }
}

fn first_char_slice(s: &str) -> &str {
    match s.chars().next() {
        Some(c) => &s[..c.len_utf8()],
        None => "",
    }
}

fn inline_fx(text: &str) -> String {
    let Some(open) = text.find('{') else {
        return String::new();
    };
    let bytes = text.as_bytes();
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
            return text[from..to].to_owned();
        }
    }
    String::new()
}

fn is_blank(text: &str, duration: f64, kara_ok: bool) -> bool {
    (duration <= 0.0 && !kara_ok) || is_blank_text(text)
}

pub(crate) fn is_blank_text(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        let blank = match ch {
            ' ' | '\t' | '\n' | '\r' | '\u{3000}' => true,
            '\\' => matches!(chars.next(), Some('N' | 'n' | 'h')),
            _ => false,
        };
        if !blank {
            return false;
        }
    }
    true
}

#[derive(Default)]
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
    furi: Vec<i32>,
    width: f64,
    height: f64,
    pre_width: f64,
    post_width: f64,
    left: f64,
    center: f64,
    right: f64,
}

#[derive(Default)]
struct FuriWork {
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

#[derive(Default)]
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

fn furigana_layout(syls: &mut [Work], furi: &mut [FuriWork], mut line_width: f64) -> f64 {
    let mut groups = vec![Group::default()];
    let mut last_had_furi = false;
    let mut lg = Group::default();
    for (s, syl) in syls.iter().enumerate() {
        let syl_break = syl.furi.first().is_some_and(|&f| furi[f as usize].is_break);
        if (syl.furi.is_empty() || syl_break || !last_had_furi) && lg.basewidth > 0.0 {
            groups.push(lg);
            lg = Group::default();
            last_had_furi = false;
        }
        lg.basewidth += syl.pre_width + syl.width + syl.post_width;
        lg.syls.push(s);
        for &f in &syl.furi {
            let fi = f as usize;
            lg.furiwidth += furi[fi].width;
            lg.spillback = lg.spillback || furi[fi].spillback;
            lg.furi.push(fi);
            last_had_furi = true;
        }
    }
    groups.push(lg);
    groups.push(Group::default());

    let mut curx = 0.0;
    for i in 1..groups.len().saturating_sub(1) {
        let prev_rightspill = groups[i - 1].rightspill;
        let furiwidth = groups[i].furiwidth;
        let basewidth = groups[i].basewidth;
        let spillback = groups[i].spillback;
        if furiwidth == 0.0 {
            let left = curx;
            groups[i].left = left;
            groups[i].right = left + basewidth;
            if let Some(prs) = prev_rightspill
                && prs > 0.0
            {
                groups[i].leftspill = Some(0.0);
                groups[i].rightspill = Some(prs - basewidth);
                groups[i - 1].rightspill = Some(0.0);
            }
            curx += basewidth;
        } else if furiwidth <= basewidth {
            if let Some(prs) = prev_rightspill
                && prs > 0.0
            {
                curx += prs;
                groups[i - 1].rightspill = Some(0.0);
            }
            groups[i].left = curx;
            groups[i].right = curx + basewidth;
            curx += basewidth;
            let spill = (furiwidth - basewidth) / 2.0;
            groups[i].leftspill = Some(spill);
            groups[i].rightspill = Some(spill);
        } else {
            if let Some(prs) = prev_rightspill
                && prs > 0.0
            {
                curx += prs;
                groups[i - 1].rightspill = Some(0.0);
            }
            let prev_has_rs = groups[i - 1].rightspill.is_some();
            if spillback {
                let spill = (furiwidth - basewidth) / 2.0;
                groups[i].leftspill = Some(spill);
                groups[i].rightspill = Some(spill);
                groups[i].left = if prev_has_rs { curx + spill } else { curx };
            } else {
                groups[i].leftspill = Some(0.0);
                groups[i].rightspill = Some(furiwidth - basewidth);
                groups[i].left = curx;
            }
            groups[i].right = groups[i].left + basewidth;
            curx = groups[i].right;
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
        let mut fx = if g.furiwidth < g.basewidth || g.spillback {
            g.left + (g.basewidth - g.furiwidth) / 2.0
        } else {
            g.left
        };
        for &fi in &g.furi {
            furi[fi].left = fx;
            furi[fi].center = fx + furi[fi].width / 2.0;
            furi[fi].right = fx + furi[fi].width;
            fx = furi[fi].right;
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
        curx += syl.pre_width + syl.width + syl.post_width;
    }
}

struct KaraokeTag {
    name: Vec<u16>,
    value: Vec<u16>,
    start_text_pos: u32,
}

fn utf16_mid(s: &[u16], first: usize, count: usize) -> &[u16] {
    if first > s.len() {
        return &[];
    }
    let count = count.min(s.len() - first);
    &s[first..first + count]
}

fn utf16_replace_empty_braces(s: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'{' as u16 && i + 1 < s.len() && s[i + 1] == b'}' as u16 {
            i += 2;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

fn utf16_without_blocks(s: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut at = 0;
    while at < s.len() {
        let Some(open_rel) = s[at..].iter().position(|&c| c == b'{' as u16) else {
            out.extend_from_slice(&s[at..]);
            break;
        };
        let open = at + open_rel;
        let Some(close_rel) = s[open..].iter().position(|&c| c == b'}' as u16) else {
            out.extend_from_slice(&s[at..]);
            break;
        };
        out.extend_from_slice(&s[at..open]);
        at = open + close_rel + 1;
    }
    out
}

fn is_c_double_u16(s: &[u16]) -> bool {
    if s.is_empty() || s.iter().any(|&c| c > 0x7F) {
        return false;
    }
    let ascii: String = s.iter().map(|&c| c as u8 as char).collect();
    ascii.parse::<f64>().is_ok()
}

fn find_karaoke_tags(txt: &[u16]) -> Vec<KaraokeTag> {
    const NAMES: &[&[u16]] = &[
        &[b'k' as u16, b'f' as u16],
        &[b'k' as u16, b'o' as u16],
        &[b'k' as u16],
        &[b'K' as u16],
    ];
    let mut out = Vec::new();
    let len = txt.len();
    if len == 0 {
        return out;
    }
    let mut pos = 0;
    let mut tags_block = false;
    while pos < len {
        let ch = txt[pos];
        if ch == b'}' as u16 {
            tags_block = false;
        } else if ch == b'{' as u16 || pos >= len - 1 {
            tags_block = true;
            if pos >= len - 1 {
                pos += 1;
            }
        } else if tags_block && ch == b'\\' as u16 {
            pos += 1;
            let slash = txt[pos..]
                .iter()
                .position(|&c| c == b'\\' as u16)
                .map(|p| pos + p);
            let bracket = txt[pos..]
                .iter()
                .position(|&c| c == b'}' as u16)
                .map(|p| pos + p);
            let tag_end = match (slash, bracket) {
                (None, None) => len,
                (None, Some(b)) => b,
                (Some(s), None) => s,
                (Some(s), Some(b)) => s.min(b),
            };
            let mut tag = txt[pos..tag_end].to_vec();
            if tag.last() == Some(&(b')' as u16)) {
                tag.pop();
            }
            for &name in NAMES {
                if tag.len() <= name.len() || &tag[..name.len()] != name {
                    continue;
                }
                let first = tag[name.len()];
                let is_num_start = first == b'(' as u16
                    || (first >= b'0' as u16 && first <= b'9' as u16)
                    || first == b'.' as u16
                    || first == b'-' as u16
                    || first == b'+' as u16;
                if !is_num_start {
                    continue;
                }
                let mut start_text_pos = (pos + name.len()) as u32;
                let value_slice = &tag[name.len()..];
                let value = if first == b'(' as u16 {
                    start_text_pos += 1;
                    let after_open = value_slice
                        .iter()
                        .position(|&c| c == b'(' as u16)
                        .map(|p| &value_slice[p + 1..])
                        .unwrap_or(&[]);
                    let end = after_open
                        .iter()
                        .position(|&c| c == b')' as u16)
                        .unwrap_or(after_open.len());
                    after_open[..end].to_vec()
                } else if is_c_double_u16(value_slice) {
                    value_slice.to_vec()
                } else {
                    value_slice
                        .iter()
                        .copied()
                        .take_while(|&c| {
                            (c >= b'0' as u16 && c <= b'9' as u16)
                                || c == b'.' as u16
                                || c == b'-' as u16
                                || c == b'+' as u16
                        })
                        .collect()
                };
                out.push(KaraokeTag {
                    name: name.to_vec(),
                    value,
                    start_text_pos,
                });
                pos = tag_end - 1;
                break;
            }
        }
        pos += 1;
    }
    out
}
