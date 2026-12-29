use crate::extents_cache::{ExtentsCache, TextMeasurePort};
use crate::script_resolution::{Resolution, written_staged_script_resolution};
use hikari_lua_protocol::{MacroDialogueLine, MacroInfoLine, MacroStyleLine};
use hikari_node_effects::karaoke_layout::measure_text;
pub use hikari_node_effects::karaoke_layout::{
    CharSplit, ExtentsResult, Highlight, KaraFuri, LaidLine, Layout, LayoutMeasurer, LineOptions,
    MacroDialogueLine as LayoutLine, StyleInfo, Unit, chars_of, is_blank_text,
};
use hikari_subtitle::LineId;

impl<M: TextMeasurePort + ?Sized> LayoutMeasurer for ExtentsCache<'_, M> {
    fn measure_layout(&mut self, style: &StyleInfo, text: &str) -> ExtentsResult {
        self.measure(&style.fields, text)
    }
}

#[derive(Debug, Default)]
pub struct MeasuresList {
    pub entries: Vec<(Vec<String>, Vec<String>)>,
}

impl LayoutMeasurer for MeasuresList {
    fn measure_layout(&mut self, style: &StyleInfo, text: &str) -> ExtentsResult {
        if let Some((_, texts)) = self.entries.iter_mut().find(|(s, _)| *s == style.fields) {
            texts.push(text.to_string());
        } else {
            self.entries
                .push((style.fields.clone(), vec![text.to_string()]));
        }
        ExtentsResult::default()
    }
}

pub fn layout_line(line: &MacroDialogueLine) -> LayoutLine {
    let text = if line.text.is_empty() {
        &line.translation
    } else {
        &line.text
    };
    LayoutLine {
        id: LineId(line.id),
        comment: line.comment,
        layer: line.layer,
        start_ms: line.start_ms,
        end_ms: line.end_ms,
        style: line.style.clone(),
        actor: line.actor.clone(),
        margin_l: line.margin_l,
        margin_r: line.margin_r,
        margin_v: line.margin_v,
        effect: line.effect.clone(),
        text: text.clone(),
        extra: line.extra.clone(),
    }
}

pub fn layout_of_snapshot(
    info: &[MacroInfoLine],
    styles: &[MacroStyleLine],
    video: Option<Resolution>,
) -> Layout {
    let named = styles
        .iter()
        .map(|st| {
            let name = st.fields.first().cloned().unwrap_or_default();
            (name, st.fields.clone())
        })
        .collect();
    Layout::new(named, written_staged_script_resolution(info), video)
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
    out.replace("{}", "")
}

pub fn kara_ok_units(
    layout: &Layout,
    line: &LaidLine,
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
        let w_width = measure_text(measurer, styleref, space_stripped, problems).width;
        let w_pre_width = measure_text(measurer, styleref, prespace, problems).width;
        let w_post_width = measure_text(measurer, styleref, postspace, problems).width;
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
            measure_text(measurer, styleref, &c, problems).width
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
    let furi_style = layout.style(&furi_style_name);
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
                furi_style.map_or(0.0, |fs| measure_text(measurer, fs, &c, problems).width)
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
