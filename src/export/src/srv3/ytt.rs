// Ported from YTSubConverter 1.6.5, Copyright (c) 2018 arcusmaximus, MIT licence (see THIRDPARTY).

use crate::srv3_options::{
    SRV3_BEVEL, SRV3_GLOW, SRV3_HARD_SHADOW, SRV3_SOFT_SHADOW, Srv3StyleOptions,
};

use super::ass::{AssDocument, VideoSize, built_in_style_options, default_position, read_ass};
use super::model::{
    AnchorPoint, AssStyleOptions, HorizontalTextDirection, Line, LineMergeType, OffsetType,
    RubyPart, Section, ShadowType, TIME_BASE, VerticalTextType, add_milliseconds,
    is_bottom_aligned, is_center_aligned, is_left_aligned, round_time_to_frame_center,
    total_milliseconds,
};
use super::net::{
    Color, ConvResult, PointF, TICKS_PER_MS, Ticks, U16, ascii_u16, brighten, change_alpha,
    decimal_string, ends_with_linguistic, eq_ascii, find_subslice, is_dark, replace_multi_spaces,
    starts_with_linguistic, to_html, to_lower_invariant, u16_to_utf8, utf8_to_u16,
};

const ZWSP: [u16; 1] = [0x200B];
const PADDING_SPACE: [u16; 3] = [0x200B, b' ' as u16, 0x200B];
const CRLF: [u16; 2] = [b'\r' as u16, b'\n' as u16];

fn font_style_id(font: Option<&[u16]>) -> i32 {
    let Some(font) = font else {
        return 0;
    };
    let f = to_lower_invariant(font);
    if ["courier new", "courier", "nimbus mono l", "cutive mono"]
        .iter()
        .any(|&n| eq_ascii(&f, n))
    {
        return 1;
    }
    if [
        "times new roman",
        "times",
        "georgia",
        "cambria",
        "pt serif caption",
    ]
    .iter()
    .any(|&n| eq_ascii(&f, n))
    {
        return 2;
    }
    if [
        "deja vu sans mono",
        "dejavu sans mono",
        "lucida console",
        "monaco",
        "consolas",
        "pt mono",
    ]
    .iter()
    .any(|&n| eq_ascii(&f, n))
    {
        return 3;
    }
    if ["comic sans ms", "impact", "handlee"]
        .iter()
        .any(|&n| eq_ascii(&f, n))
    {
        return 5;
    }
    if [
        "monotype corsiva",
        "urw chancery l",
        "apple chancery",
        "dancing script",
    ]
    .iter()
    .any(|&n| eq_ascii(&f, n))
    {
        return 6;
    }
    if eq_ascii(&f, "carrois gothic sc") {
        return 7;
    }
    0
}

pub fn font_name(id: i32) -> U16 {
    ascii_u16(match id {
        1 => "Courier New",
        2 => "Times New Roman",
        3 => "Lucida Console",
        5 => "Comic Sans Ms",
        6 => "Monotype Corsiva",
        7 => "Carrois Gothic Sc",
        _ => "Roboto",
    })
}

pub fn real_font_scale(ytt_scale: i32) -> f32 {
    1.0 + (((ytt_scale as f32) / 100.0) - 1.0) / 4.0
}

fn youtube_font_scale(real_scale: f32) -> i32 {
    let ytt_scale = (1.0 + (real_scale - 1.0) * 4.0).max(0.0);
    ((ytt_scale * 100.0) as f64).round_ties_even() as i32
}

fn youtube_coord(pixel: f32, max_value: f32) -> i32 {
    let mut percentage = pixel / max_value * 100.0;
    percentage = (percentage - 2.0) / 0.96;
    if !percentage.is_nan() {
        percentage = percentage.clamp(0.0, 100.0);
    }
    let rounded = (percentage as f64).round_ties_even();
    if rounded.is_nan() {
        i32::MIN
    } else {
        rounded as i32
    }
}

fn justification_id(p: AnchorPoint) -> i32 {
    if is_left_aligned(p) {
        0
    } else if is_center_aligned(p) {
        2
    } else {
        1
    }
}

fn print_and_scroll_direction_ids(
    hor: HorizontalTextDirection,
    ver: VerticalTextType,
) -> (i32, i32) {
    match ver {
        VerticalTextType::Positioned => (
            2,
            if hor == HorizontalTextDirection::RightToLeft {
                0
            } else {
                1
            },
        ),
        VerticalTextType::Rotated => (
            3,
            if hor == HorizontalTextDirection::LeftToRight {
                0
            } else {
                1
            },
        ),
        VerticalTextType::None => (
            if hor == HorizontalTextDirection::LeftToRight {
                0
            } else {
                1
            },
            0,
        ),
    }
}

fn edge_type_id(shadow_type: ShadowType) -> i32 {
    match shadow_type {
        ShadowType::HardShadow => 1,
        ShadowType::Bevel => 2,
        ShadowType::Glow => 3,
        ShadowType::SoftShadow => 4,
    }
}

fn offset_type_id(offset: OffsetType) -> i32 {
    match offset {
        OffsetType::Subscript => 0,
        OffsetType::Regular => 1,
        OffsetType::Superscript => 2,
    }
}

fn ruby_part_id(part: RubyPart) -> i32 {
    match part {
        RubyPart::None => 0,
        RubyPart::Base => 1,
        RubyPart::Parenthesis => 2,
        RubyPart::TextBefore => 4,
        RubyPart::TextAfter => 5,
    }
}

fn is_right_to_left(c: u16) -> bool {
    (0x600..0x6FF).contains(&c) || (0x590..0x5FF).contains(&c)
}

struct OpenElem {
    name: U16,
    has_content: bool,
}

struct XmlOut {
    out: U16,
    open: bool,
    elements: Vec<OpenElem>,
}

impl XmlOut {
    fn new() -> Self {
        let mut out = vec![0xFEFFu16];
        out.extend(ascii_u16("<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
        Self {
            out,
            open: false,
            elements: Vec::new(),
        }
    }

    fn close_start(&mut self) {
        if self.open {
            self.out.push(b'>' as u16);
            self.open = false;
        }
        if let Some(last) = self.elements.last_mut() {
            last.has_content = true;
        }
    }

    fn check(c: u16, whole: &[u16], i: usize) -> ConvResult<()> {
        let high = (0xD800..=0xDBFF).contains(&c);
        let low = (0xDC00..=0xDFFF).contains(&c);
        if high && i + 1 < whole.len() && (0xDC00..=0xDFFF).contains(&whole[i + 1]) {
            return Ok(());
        }
        if low && i > 0 && (0xD800..=0xDBFF).contains(&whole[i - 1]) {
            return Ok(());
        }
        if (c < 0x20 && c != b'\t' as u16 && c != b'\n' as u16 && c != b'\r' as u16)
            || high
            || low
            || c == 0xFFFE
            || c == 0xFFFF
        {
            return Err(format!(
                "'{}', hexadecimal value, is an invalid character.",
                c as i32
            ));
        }
        Ok(())
    }

    fn start(&mut self, name: &str) {
        self.close_start();
        let name_u16 = ascii_u16(name);
        self.out.push(b'<' as u16);
        self.out.extend_from_slice(&name_u16);
        self.open = true;
        self.elements.push(OpenElem {
            name: name_u16,
            has_content: false,
        });
    }

    fn attribute(&mut self, name: &str, value: &[u16]) -> ConvResult<()> {
        self.out.push(b' ' as u16);
        self.out.extend(name.bytes().map(u16::from));
        self.out.push(b'=' as u16);
        self.out.push(b'"' as u16);
        for &c in value {
            Self::check(c, &[], 0)?;
            match c {
                x if x == b'&' as u16 => self.out.extend(ascii_u16("&amp;")),
                x if x == b'<' as u16 => self.out.extend(ascii_u16("&lt;")),
                x if x == b'>' as u16 => self.out.extend(ascii_u16("&gt;")),
                x if x == b'"' as u16 => self.out.extend(ascii_u16("&quot;")),
                x if x == b'\t' as u16 => self.out.extend(ascii_u16("&#x9;")),
                x if x == b'\n' as u16 => self.out.extend(ascii_u16("&#xA;")),
                x if x == b'\r' as u16 => self.out.extend(ascii_u16("&#xD;")),
                _ => self.out.push(c),
            }
        }
        self.out.push(b'"' as u16);
        Ok(())
    }

    fn attribute_ascii(&mut self, name: &str, value: &str) -> ConvResult<()> {
        self.attribute(name, &ascii_u16(value))
    }

    fn attribute_int(&mut self, name: &str, value: i64) -> ConvResult<()> {
        self.attribute(name, &decimal_string(value))
    }

    fn text(&mut self, value: &[u16]) -> ConvResult<()> {
        self.close_start();
        let mut i = 0usize;
        while i < value.len() {
            let c = value[i];
            Self::check(c, value, i)?;
            match c {
                x if x == b'&' as u16 => self.out.extend(ascii_u16("&amp;")),
                x if x == b'<' as u16 => self.out.extend(ascii_u16("&lt;")),
                x if x == b'>' as u16 => self.out.extend(ascii_u16("&gt;")),
                x if x == b'\r' as u16 => {
                    if i + 1 < value.len() && value[i + 1] == b'\n' as u16 {
                        i += 1;
                    }
                    self.out.push(b'\n' as u16);
                }
                _ => self.out.push(c),
            }
            i += 1;
        }
        Ok(())
    }

    fn end(&mut self) {
        let elem = self.elements.pop().unwrap();
        if self.open && !elem.has_content {
            self.out.extend(ascii_u16(" />"));
            self.open = false;
        } else {
            self.close_start();
            self.out.push(b'<' as u16);
            self.out.push(b'/' as u16);
            self.out.extend_from_slice(&elem.name);
            self.out.push(b'>' as u16);
        }
    }
}

pub fn same_format(x: &Section, y: &Section, normalized: bool) -> bool {
    let font_eq = if normalized {
        font_name(font_style_id(x.font.as_deref())) == font_name(font_style_id(y.font.as_deref()))
    } else {
        x.font == y.font
    };
    let scale = |s: &Section| {
        if normalized {
            real_font_scale(youtube_font_scale(s.scale))
        } else {
            s.scale
        }
    };
    if x.bold != y.bold
        || x.italic != y.italic
        || x.underline != y.underline
        || !font_eq
        || ((scale(x) - scale(y)) as f64).abs() > 0.001
        || x.offset != y.offset
        || x.fore_color.to_argb() != y.fore_color.to_argb()
        || x.back_color.to_argb() != y.back_color.to_argb()
        || x.ruby_part != y.ruby_part
        || x.packed != y.packed
        || x.shadow_colors.len() != y.shadow_colors.len()
    {
        return false;
    }
    for (shadow_type, colour) in x.shadow_colors.entries() {
        let Some(other) = y.shadow_colors.find(shadow_type) else {
            return false;
        };
        if other.to_argb() != colour.to_argb() {
            return false;
        }
    }
    true
}

struct YttDocument {
    video: VideoSize,
    merge_type: LineMergeType,
    lines: Vec<Line>,
    positions: Vec<(AnchorPoint, (i32, i32))>,
    window_styles: Vec<(i32, HorizontalTextDirection, VerticalTextType)>,
    pens: Vec<Section>,
}

impl YttDocument {
    fn new(ass: AssDocument) -> Self {
        let lines = ass
            .lines
            .into_iter()
            .filter(|line| line.sections.iter().any(|s| !s.text.is_empty()))
            .collect();
        Self {
            video: ass.video,
            merge_type: ass.line_merge_type,
            lines,
            positions: Vec::new(),
            window_styles: Vec::new(),
            pens: Vec::new(),
        }
    }

    fn youtube_position(&self, line: &Line) -> (i32, i32) {
        let pixel = line
            .position
            .unwrap_or_else(|| default_position(self.video, line.anchor_point));
        (
            youtube_coord(pixel.x, self.video.width as f32),
            youtube_coord(pixel.y, self.video.height as f32),
        )
    }

    fn save(&mut self) -> ConvResult<U16> {
        self.close_gaps();
        self.merge_simultaneous_lines();
        self.merge_identically_formatted_sections();
        self.apply_enhancements()?;
        self.merge_identically_formatted_sections();
        self.extract_attributes();

        let mut xml = XmlOut::new();
        xml.start("timedtext");
        xml.attribute_ascii("format", "3")?;
        self.write_head(&mut xml)?;
        self.write_body(&mut xml)?;
        xml.end();
        Ok(xml.out)
    }

    fn close_gaps(&mut self) {
        let mut starts: Vec<Ticks> = self.lines.iter().map(|l| l.start).collect();
        starts.sort_unstable();
        starts.dedup();
        for line in &mut self.lines {
            let mut idx = starts.partition_point(|&s| s < line.end);
            let before = if idx > 0 {
                total_milliseconds(line.end - starts[idx - 1])
            } else {
                i32::MAX
            };
            let after = if idx < starts.len() {
                total_milliseconds(starts[idx] - line.end)
            } else {
                i32::MAX
            };
            if before < 50 && before < after {
                idx -= 1;
            } else if !(after < 50 && after <= before) {
                continue;
            }
            line.end = starts[idx];
        }
    }

    fn insert_concatenated(
        target: &mut Vec<Line>,
        base: usize,
        start: Ticks,
        end: Ticks,
        after_equal_start: bool,
        sources: &[&Line],
    ) {
        let mut line = sources[0].clone();
        for &src in &sources[1..] {
            if src.sections.is_empty() {
                continue;
            }
            let first = line.sections.len();
            line.sections.extend(src.sections.iter().cloned());
            let mut prefixed = CRLF.to_vec();
            prefixed.extend_from_slice(&line.sections[first].text);
            line.sections[first].text = prefixed;
        }
        line.start = start;
        line.end = end;
        let mut index = base;
        while index < target.len()
            && if after_equal_start {
                target[index].start <= start
            } else {
                target[index].start < start
            }
        {
            index += 1;
        }
        target.insert(index, line);
    }

    fn merge_simultaneous_lines(&mut self) {
        let mut lines: Vec<Line> = std::mem::take(&mut self.lines)
            .into_iter()
            .filter(|l| l.start < l.end)
            .collect();
        lines.sort_by_key(|l| l.start);

        let mut i = 0usize;
        while i < lines.len() {
            if lines[i].position.is_some() {
                i += 1;
                continue;
            }
            let anchor = lines[i].anchor_point;
            let first_end = lines[i].end;
            let mut j = i + 1;
            let mut found = None;
            while j < lines.len() && lines[j].start < first_end {
                if lines[j].position.is_none() && lines[j].anchor_point == anchor {
                    found = Some(j);
                    break;
                }
                j += 1;
            }
            let Some(second_idx) = found else {
                i += 1;
                continue;
            };
            let second = lines.remove(second_idx);
            let first = lines.remove(i);
            if first.start < second.start {
                Self::insert_concatenated(
                    &mut lines,
                    i,
                    first.start,
                    second.start,
                    false,
                    &[&first],
                );
            }
            let overlap_end = first.end.min(second.end);
            if is_bottom_aligned(first.anchor_point)
                ^ (self.merge_type == LineMergeType::MoveExisting)
            {
                Self::insert_concatenated(
                    &mut lines,
                    i,
                    second.start,
                    overlap_end,
                    false,
                    &[&second, &first],
                );
            } else {
                Self::insert_concatenated(
                    &mut lines,
                    i,
                    second.start,
                    overlap_end,
                    false,
                    &[&first, &second],
                );
            }
            if first.end < second.end {
                Self::insert_concatenated(&mut lines, i, first.end, second.end, true, &[&second]);
            } else if second.end < first.end {
                Self::insert_concatenated(&mut lines, i, second.end, first.end, false, &[&first]);
            }
        }
        self.lines = lines;
    }

    fn merge_identically_formatted_sections(&mut self) {
        for line in &mut self.lines {
            let mut i = 0usize;
            while i + 1 < line.sections.len() {
                if same_format(&line.sections[i], &line.sections[i + 1], false)
                    && line.sections[i].start_offset == line.sections[i + 1].start_offset
                {
                    let next_text = line.sections.remove(i + 1).text;
                    line.sections[i].text.extend_from_slice(&next_text);
                } else {
                    i += 1;
                }
            }
        }
    }

    fn apply_enhancements(&mut self) -> ConvResult<()> {
        self.add_italic_prefetch()?;
        let mut i = 0usize;
        while i < self.lines.len() {
            Self::make_invisible_text_black(&mut self.lines[i]);
            Self::prevent_shadow_clipping(&mut self.lines[i]);
            Self::harden_spaces(&mut self.lines[i]);
            Self::limit_colors(&mut self.lines[i])?;
            i += self.expand_line_for_multi_shadows(i)? - 1;
            i += self.expand_line_for_dark_text(i)? - 1;
            i += 1;
        }
        for line in &mut self.lines {
            Self::apply_manual_line_padding(line)?;
            Self::avoid_zero_duration_karaoke(line);
        }
        Ok(())
    }

    fn add_italic_prefetch(&mut self) -> ConvResult<()> {
        let italic = self
            .lines
            .iter()
            .any(|l| l.sections.iter().any(|s| s.italic));
        if !italic {
            return Ok(());
        }
        let mut line = Line::new(
            round_time_to_frame_center(add_milliseconds(TIME_BASE, 5000.0)),
            round_time_to_frame_center(add_milliseconds(TIME_BASE, 5100.0)),
        );
        line.position = Some(PointF { x: 0.0, y: 0.0 });
        line.anchor_point = AnchorPoint::BottomRight;
        let mut section = Section::with_text(ZWSP.to_vec());
        section.fore_color = Color::from_argb(1, 255, 255, 255)?;
        section.back_color = Color::empty();
        section.italic = true;
        line.sections.push(section);
        self.lines.push(line);
        Ok(())
    }

    fn make_invisible_text_black(line: &mut Line) {
        for s in &mut line.sections {
            if s.fore_color.a() == 0 {
                s.fore_color = Color::from_argb_u32(0);
            }
        }
    }

    fn prevent_shadow_clipping(line: &mut Line) {
        let space = [b' ' as u16];
        let mut i = 0usize;
        while i < line.sections.len() {
            if line.sections[i].ruby_part == RubyPart::Base {
                i += 4;
                continue;
            }
            if line.sections[i].shadow_colors.is_empty() || line.sections[i].underline {
                i += 1;
                continue;
            }
            if line.sections[i].text.iter().copied().any(is_right_to_left) {
                if starts_with_linguistic(&line.sections[i].text, &space) || i == 0 {
                    i += 1;
                    continue;
                }
                if line.sections[i - 1].ruby_part == RubyPart::Parenthesis
                    || !ends_with_linguistic(&line.sections[i - 1].text, &space)
                {
                    i += 1;
                    continue;
                }
                line.sections[i - 1].text.pop();
                line.sections[i].text.insert(0, b' ' as u16);
            } else {
                if ends_with_linguistic(&line.sections[i].text, &space)
                    || i + 1 == line.sections.len()
                {
                    i += 1;
                    continue;
                }
                if line.sections[i + 1].ruby_part == RubyPart::Base
                    || !starts_with_linguistic(&line.sections[i + 1].text, &space)
                {
                    i += 1;
                    continue;
                }
                line.sections[i].text.push(b' ' as u16);
                line.sections[i + 1].text.remove(0);
            }
            i += 1;
        }
    }

    fn harden_spaces(line: &mut Line) {
        for s in &mut line.sections {
            s.text = replace_multi_spaces(&s.text);
        }
    }

    fn limit_colors(line: &mut Line) -> ConvResult<()> {
        for s in &mut line.sections {
            if (s.fore_color.to_argb() & 0x00FF_FFFF) == 0x00FF_FFFF {
                s.fore_color =
                    Color::from_argb_u32(((s.fore_color.a() as u32) << 24) | 0x00FE_FEFE);
            }
            if s.fore_color.a() == 255 {
                s.fore_color = change_alpha(s.fore_color, 254);
            }
            if s.back_color.a() == 255 {
                s.back_color = change_alpha(s.back_color, 254);
            }
            s.shadow_colors.remove_if(|_, c| c.a() == 0);
            let change: Vec<ShadowType> = s
                .shadow_colors
                .entries()
                .into_iter()
                .filter(|&(_, colour)| {
                    colour.a() != 254
                        && ((colour.to_argb() & 0x00FF_FFFF) != 0x0022_2222
                            || colour.a() != s.fore_color.a())
                })
                .map(|(st, _)| st)
                .collect();
            for shadow_type in change {
                let c = *s.shadow_colors.at(shadow_type)?;
                s.shadow_colors.set(shadow_type, change_alpha(c, 254));
            }
        }
        Ok(())
    }

    fn expand_line_for_multi_shadows(&mut self, index: usize) -> ConvResult<usize> {
        if self.lines[index].sections.is_empty() {
            return Err("Sequence contains no elements".to_string());
        }
        let max_shadows = self.lines[index]
            .sections
            .iter()
            .map(|s| s.shadow_colors.len())
            .max()
            .unwrap_or(0);
        if max_shadows <= 1 {
            return Ok(1);
        }
        const ORDER: [ShadowType; 4] = [
            ShadowType::SoftShadow,
            ShadowType::HardShadow,
            ShadowType::Bevel,
            ShadowType::Glow,
        ];
        let line = self.lines.remove(index);
        let layers: Vec<Vec<ShadowType>> = line
            .sections
            .iter()
            .map(|s| {
                ORDER
                    .iter()
                    .copied()
                    .filter(|&t| s.shadow_colors.contains(t))
                    .collect()
            })
            .collect();
        for layer in 0..max_shadows {
            let mut shadow_line = line.clone();
            for (si, s) in shadow_line.sections.iter_mut().enumerate() {
                if layer > 0 {
                    s.back_color = Color::empty();
                }
                if layer < layers[si].len() {
                    let keep = layers[si][layer];
                    s.shadow_colors.remove_if(|t, _| t != keep);
                } else {
                    s.shadow_colors.clear();
                }
            }
            self.lines.insert(index + layer, shadow_line);
        }
        Ok(max_shadows)
    }

    fn expand_line_for_dark_text(&mut self, index: usize) -> ConvResult<usize> {
        let dark = self.lines[index]
            .sections
            .iter()
            .any(|s| s.fore_color.a() > 0 && is_dark(s.fore_color));
        if !self.lines[index].android_dark_text_hack_allowed || !dark {
            return Ok(1);
        }
        let mut bright = self.lines[index].clone();
        for s in &mut bright.sections {
            if s.fore_color.a() > 0 && is_dark(s.fore_color) {
                s.fore_color = brighten(s.fore_color)?;
            }
            s.fore_color = change_alpha(s.fore_color, 0);
            s.back_color = change_alpha(s.back_color, 0);
            s.shadow_colors.clear();
        }
        self.lines.insert(index + 1, bright);
        Ok(2)
    }

    fn move_line_breaks_to_separate_sections(line: &mut Line) {
        for idx in (0..line.sections.len()).rev() {
            let text = &line.sections[idx].text;
            let mut runs: Vec<U16> = Vec::new();
            let mut i = 0usize;
            while i < text.len() {
                let is_break = text[i] == b'\r' as u16 || text[i] == b'\n' as u16;
                let mut j = i;
                while j < text.len()
                    && ((text[j] == b'\r' as u16 || text[j] == b'\n' as u16) == is_break)
                {
                    j += 1;
                }
                runs.push(text[i..j].to_vec());
                i = j;
            }
            if runs.len() <= 1 {
                continue;
            }
            let template = line.sections.remove(idx);
            let subs: Vec<Section> = runs
                .into_iter()
                .map(|run| {
                    let mut sub = template.clone();
                    sub.text = run;
                    sub
                })
                .collect();
            line.sections.splice(idx..idx, subs);
        }
    }

    fn padding_section(template: &Section, text: &[u16], start_offset: Ticks) -> Section {
        let mut s = template.clone();
        s.text = text.to_vec();
        s.ruby_part = RubyPart::None;
        s.underline = false;
        s.start_offset = start_offset;
        s
    }

    fn apply_manual_line_padding(line: &mut Line) -> ConvResult<()> {
        if line.vertical_text_type == VerticalTextType::Positioned {
            return Ok(());
        }
        Self::move_line_breaks_to_separate_sections(line);
        let mut hidden = Section {
            back_color: Color::from_argb(0, 130, 140, 150)?,
            fore_color: Color::from_argb(0, 160, 170, 180)?,
            ..Section::default()
        };
        let sections = &mut line.sections;
        let mut i = 0usize;
        while i < sections.len() {
            let section = sections[i].clone();
            let mut next = i + if section.ruby_part == RubyPart::Base {
                4
            } else {
                1
            };
            hidden.scale = section.scale;
            if find_subslice(&section.text, &CRLF, 0).is_some() {
                sections[i] = Self::padding_section(&hidden, &section.text, section.start_offset);
                i = next;
                continue;
            }
            if i == 0 || ends_with_linguistic(&sections[i - 1].text, &CRLF) {
                sections.insert(
                    i,
                    Self::padding_section(&hidden, &ZWSP, section.start_offset),
                );
                sections.insert(
                    i + 1,
                    Self::padding_section(&section, &PADDING_SPACE, section.start_offset),
                );
                next += 2;
            }
            let at_end = if next == sections.len() {
                true
            } else {
                let next_sec = sections.get(next).ok_or_else(|| {
                    "Index was out of range. Must be non-negative and less than the size of the collection."
                        .to_string()
                })?;
                starts_with_linguistic(&next_sec.text, &CRLF)
            };
            if at_end {
                if next > sections.len() {
                    return Err("Index must be within the bounds of the List.".to_string());
                }
                sections.insert(
                    next,
                    Self::padding_section(&section, &PADDING_SPACE, section.start_offset),
                );
                sections.insert(
                    next + 1,
                    Self::padding_section(&hidden, &ZWSP, section.start_offset),
                );
                next += 2;
            }
            i = next;
        }
        Ok(())
    }

    fn avoid_zero_duration_karaoke(line: &mut Line) {
        for i in 1..line.sections.len() {
            let prev_offset = line.sections[i - 1].start_offset;
            let section = &mut line.sections[i];
            if section.start_offset > 0 && prev_offset >= section.start_offset {
                section.start_offset = prev_offset + TICKS_PER_MS;
            }
        }
    }

    fn position_id(&self, line: &Line) -> usize {
        let key = (line.anchor_point, self.youtube_position(line));
        self.positions
            .iter()
            .position(|&p| p == key)
            .map_or(0, |i| i + 1)
    }

    fn window_style_id(&self, line: &Line) -> usize {
        let key = (
            justification_id(line.anchor_point),
            line.horizontal_text_direction,
            line.vertical_text_type,
        );
        self.window_styles
            .iter()
            .position(|&w| w == key)
            .map_or(0, |i| i + 1)
    }

    fn pen_id(&self, section: &Section) -> usize {
        self.pens
            .iter()
            .position(|p| same_format(p, section, true))
            .map_or(0, |i| i + 1)
    }

    fn extract_attributes(&mut self) {
        let line_count = self.lines.len();
        for idx in 0..line_count {
            let pos_key = (
                self.lines[idx].anchor_point,
                self.youtube_position(&self.lines[idx]),
            );
            if !self.positions.contains(&pos_key) {
                self.positions.push(pos_key);
            }
            let ws_key = (
                justification_id(self.lines[idx].anchor_point),
                self.lines[idx].horizontal_text_direction,
                self.lines[idx].vertical_text_type,
            );
            if !self.window_styles.contains(&ws_key) {
                self.window_styles.push(ws_key);
            }
            let sec_count = self.lines[idx].sections.len();
            for s_idx in 0..sec_count {
                if self.pen_id(&self.lines[idx].sections[s_idx]) == 0 {
                    self.pens.push(self.lines[idx].sections[s_idx].clone());
                }
            }
        }
    }

    fn write_window_position(
        xml: &mut XmlOut,
        id: usize,
        anchor: AnchorPoint,
        ah: i32,
        av: i32,
    ) -> ConvResult<()> {
        xml.start("wp");
        xml.attribute_int("id", id as i64)?;
        xml.attribute_int("ap", anchor as i64)?;
        xml.attribute_int("ah", ah as i64)?;
        xml.attribute_int("av", av as i64)?;
        xml.end();
        Ok(())
    }

    fn write_window_style(
        xml: &mut XmlOut,
        id: usize,
        ju: i32,
        hor: HorizontalTextDirection,
        ver: VerticalTextType,
    ) -> ConvResult<()> {
        xml.start("ws");
        xml.attribute_int("id", id as i64)?;
        xml.attribute_int("ju", ju as i64)?;
        let (pd, sd) = print_and_scroll_direction_ids(hor, ver);
        xml.attribute_int("pd", pd as i64)?;
        xml.attribute_int("sd", sd as i64)?;
        xml.attribute_ascii("wfo", "0")?;
        xml.end();
        Ok(())
    }

    fn write_pen(xml: &mut XmlOut, id: usize, format: &Section) -> ConvResult<()> {
        xml.start("pen");
        xml.attribute_int("id", id as i64)?;
        let fs = font_style_id(format.font.as_deref());
        if fs != 0 {
            xml.attribute_int("fs", fs as i64)?;
        }
        xml.attribute_int("sz", youtube_font_scale(format.scale) as i64)?;
        if format.offset != OffsetType::Regular {
            xml.attribute_int("of", offset_type_id(format.offset) as i64)?;
        }
        if format.bold {
            xml.attribute_ascii("b", "1")?;
        }
        if format.italic {
            xml.attribute_ascii("i", "1")?;
        }
        if format.underline {
            xml.attribute_ascii("u", "1")?;
        }
        let fc = if format.fore_color.is_empty() {
            Color::from_argb_u32(0xFF00_0000)
        } else {
            format.fore_color
        };
        xml.attribute("fc", &to_html(fc))?;
        xml.attribute_int("fo", format.fore_color.a() as i64)?;
        if format.back_color.a() > 0 {
            xml.attribute("bc", &to_html(format.back_color))?;
        }
        xml.attribute_int("bo", format.back_color.a() as i64)?;
        if !format.shadow_colors.is_empty() {
            if format.shadow_colors.len() > 1 {
                return Err(
                    "YTT lines must be reduced to one shadow color before saving".to_string(),
                );
            }
            let (shadow_type, colour) = format.shadow_colors.entries()[0];
            if colour.a() > 0 {
                xml.attribute_int("et", edge_type_id(shadow_type) as i64)?;
                if (colour.to_argb() & 0x00FF_FFFF) != 0x0022_2222
                    || colour.a() != format.fore_color.a()
                {
                    xml.attribute("ec", &to_html(colour))?;
                }
            }
        }
        if format.ruby_part != RubyPart::None {
            xml.attribute_int("rb", ruby_part_id(format.ruby_part) as i64)?;
        }
        if format.packed {
            xml.attribute_ascii("hg", "1")?;
        }
        xml.end();
        Ok(())
    }

    fn write_head(&self, xml: &mut XmlOut) -> ConvResult<()> {
        xml.start("head");
        let mut dummy = Line::new(TIME_BASE, TIME_BASE);
        dummy.position = Some(PointF::default());
        let (dah, dav) = self.youtube_position(&dummy);
        Self::write_window_position(xml, 0, dummy.anchor_point, dah, dav)?;
        for (i, &(anchor, (ah, av))) in self.positions.iter().enumerate() {
            Self::write_window_position(xml, i + 1, anchor, ah, av)?;
        }
        Self::write_window_style(
            xml,
            0,
            justification_id(AnchorPoint::BottomCenter),
            HorizontalTextDirection::LeftToRight,
            VerticalTextType::None,
        )?;
        for (i, &(ju, hor, ver)) in self.window_styles.iter().enumerate() {
            Self::write_window_style(xml, i + 1, ju, hor, ver)?;
        }
        Self::write_pen(xml, 0, &Section::default())?;
        for (i, pen) in self.pens.iter().enumerate() {
            Self::write_pen(xml, i + 1, pen)?;
        }
        xml.end();
        Ok(())
    }

    fn write_body(&self, xml: &mut XmlOut) -> ConvResult<()> {
        xml.start("body");
        for line in &self.lines {
            self.write_line(xml, line)?;
        }
        xml.end();
        Ok(())
    }

    fn write_line(&self, xml: &mut XmlOut, line: &Line) -> ConvResult<()> {
        if line.sections.is_empty() {
            return Ok(());
        }
        let mut start_ms = total_milliseconds(line.start - TIME_BASE);
        let mut duration_ms = total_milliseconds(line.end - line.start);
        if start_ms <= 0 {
            duration_ms -= -start_ms + 1;
            start_ms = 1;
        }
        if duration_ms <= 0 {
            return Ok(());
        }
        xml.start("p");
        xml.attribute_int("t", start_ms as i64)?;
        xml.attribute_int("d", duration_ms as i64)?;
        if line.sections.len() == 1 {
            xml.attribute_int("p", self.pen_id(&line.sections[0]) as i64)?;
        }
        xml.attribute_int("wp", self.position_id(line) as i64)?;
        xml.attribute_int("ws", self.window_style_id(line) as i64)?;
        if line.sections.len() == 1 {
            xml.text(&line.sections[0].text)?;
        } else {
            let workaround = if line.sections[0].ruby_part == RubyPart::None {
                0
            } else {
                3
            };
            for (i, s) in line.sections.iter().enumerate() {
                xml.start("s");
                xml.attribute_int("p", self.pen_id(s) as i64)?;
                if s.start_offset > 0 {
                    xml.attribute_int("t", total_milliseconds(s.start_offset) as i64)?;
                }
                xml.text(&s.text)?;
                xml.end();
                if i == workaround {
                    xml.text(&ZWSP)?;
                }
            }
        }
        xml.end();
        Ok(())
    }
}

/// Converts an ASS script (UTF-16 code units) to YouTube timed text (SRV3 / `.ytt`) matching YTSubConverter 1.6.5.
pub fn srv3_from_ass(script: &[u16], options: &[Srv3StyleOptions]) -> ConvResult<Vec<u8>> {
    let mut all = built_in_style_options();
    const ORDER: [(u8, ShadowType); 4] = [
        (SRV3_GLOW, ShadowType::Glow),
        (SRV3_BEVEL, ShadowType::Bevel),
        (SRV3_SOFT_SHADOW, ShadowType::SoftShadow),
        (SRV3_HARD_SHADOW, ShadowType::HardShadow),
    ];
    let to_colour = |rgb: Option<u32>| match rgb {
        Some(v) => Color::from_argb_u32(0xFF00_0000 | (v & 0x00FF_FFFF)),
        None => Color::empty(),
    };
    for o in options {
        let mut converted = AssStyleOptions {
            name: utf8_to_u16(&o.style),
            is_karaoke: o.karaoke,
            current_word_text_color: to_colour(o.current_word_text),
            current_word_outline_color: to_colour(o.current_word_outline),
            current_word_shadow_color: to_colour(o.current_word_shadow),
            shadow_types: Vec::new(),
        };
        for &(bit, shadow_type) in &ORDER {
            if o.shadows & bit != 0 {
                converted.shadow_types.push(shadow_type);
            }
        }
        all.push(converted);
    }
    let trimmed = script.strip_prefix(&[0xFEFF]).unwrap_or(script);
    let ass = read_ass(trimmed, all)?;
    let xml = YttDocument::new(ass).save()?;
    Ok(u16_to_utf8(&xml))
}
