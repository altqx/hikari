// Ported from YTSubConverter 1.6.5, Copyright (c) 2018 arcusmaximus, MIT licence (see THIRDPARTY).

use std::collections::BTreeSet;

use super::karaoke::{KaraokeType, animator_expand, emulated_karaoke_lines};
use super::model::{
    AnchorPoint, Animation, AnimationData, AnimationKind, AssStyle, AssStyleOptions,
    HorizontalTextDirection, Line, LineMergeType, OffsetType, RubyPart, Section, ShadowType,
    TIME_BASE, VerticalTextType, add_milliseconds, round_time_to_frame_center,
};
use super::net::{
    Color, ConvResult, PointF, TICKS_PER_MS, Ticks, U16, ascii_u16, change_alpha,
    ends_with_linguistic, eq_ascii, find_override_tags, find_ruby_matches, find_tag_groups,
    find_transform_modifiers, has_karaoke_tag, is_white_space, match_header_item, match_timestamp,
    parse_float, parse_hex, parse_int, replace_all, split, split_max, starts_with_linguistic,
    strip_trailing_line_breaks, to_lower_invariant, trim,
};

const ZWSP: [u16; 1] = [0x200B];

#[derive(Clone, Copy, Debug)]
pub struct VideoSize {
    pub width: i32,
    pub height: i32,
}

impl Default for VideoSize {
    fn default() -> Self {
        Self {
            width: 384,
            height: 288,
        }
    }
}

pub struct AssDocument {
    pub video: VideoSize,
    pub line_merge_type: LineMergeType,
    pub lines: Vec<Line>,
    pub styles: Vec<AssStyle>,
    pub options: Vec<AssStyleOptions>,
    pub default_style_index: usize,
}

impl AssDocument {
    pub fn style_index(&self, name: &[u16]) -> Option<usize> {
        self.styles.iter().position(|s| s.name.as_slice() == name)
    }

    pub fn style_options(&self, name: &[u16]) -> Option<&AssStyleOptions> {
        self.options.iter().find(|o| o.name.as_slice() == name)
    }

    pub fn style_options_index(&self, name: &[u16]) -> Option<usize> {
        self.options.iter().position(|o| o.name.as_slice() == name)
    }

    pub fn default_style(&self) -> &AssStyle {
        &self.styles[self.default_style_index]
    }

    pub fn default_position(&self, anchor: AnchorPoint) -> PointF {
        default_position(self.video, anchor)
    }
}

pub fn default_position(video: VideoSize, anchor: AnchorPoint) -> PointF {
    let w = video.width as f32;
    let h = video.height as f32;
    let left = w * 0.02;
    let center = w / 2.0;
    let right = w * 0.98;
    let top = h * 0.02;
    let middle = h / 2.0;
    let bottom = h * 0.98;
    match anchor {
        AnchorPoint::TopLeft => PointF { x: left, y: top },
        AnchorPoint::TopCenter => PointF { x: center, y: top },
        AnchorPoint::TopRight => PointF { x: right, y: top },
        AnchorPoint::MiddleLeft => PointF { x: left, y: middle },
        AnchorPoint::Center => PointF {
            x: center,
            y: middle,
        },
        AnchorPoint::MiddleRight => PointF {
            x: right,
            y: middle,
        },
        AnchorPoint::BottomLeft => PointF { x: left, y: bottom },
        AnchorPoint::BottomCenter => PointF {
            x: center,
            y: bottom,
        },
        AnchorPoint::BottomRight => PointF {
            x: right,
            y: bottom,
        },
    }
}

pub fn built_in_style_options() -> Vec<AssStyleOptions> {
    const ENTRIES: &[(&str, Option<ShadowType>)] = &[
        ("YTPlain", None),
        ("YTPlainBox", None),
        ("YTGlow", Some(ShadowType::Glow)),
        ("YTGlowBox", Some(ShadowType::Glow)),
        ("YTSoftShadow", Some(ShadowType::SoftShadow)),
        ("YTSoftShadowBox", Some(ShadowType::SoftShadow)),
        ("YTHardShadow", Some(ShadowType::HardShadow)),
        ("YTHardShadowBox", Some(ShadowType::HardShadow)),
        ("YTBevel", Some(ShadowType::Bevel)),
        ("YTBevelBox", Some(ShadowType::Bevel)),
        ("__ytplain", None),
        ("__ytglow", Some(ShadowType::Glow)),
        ("__ytsoftshadow", Some(ShadowType::SoftShadow)),
        ("__ythardshadow", Some(ShadowType::HardShadow)),
        ("__ytbevel", Some(ShadowType::Bevel)),
    ];
    ENTRIES
        .iter()
        .map(|&(name, shadow)| AssStyleOptions {
            name: ascii_u16(name),
            shadow_types: shadow.into_iter().collect(),
            ..AssStyleOptions::default()
        })
        .collect()
}

fn anchor_for_alignment(alignment: i32) -> ConvResult<AnchorPoint> {
    match alignment {
        1 => Ok(AnchorPoint::BottomLeft),
        2 => Ok(AnchorPoint::BottomCenter),
        3 => Ok(AnchorPoint::BottomRight),
        4 => Ok(AnchorPoint::MiddleLeft),
        5 => Ok(AnchorPoint::Center),
        6 => Ok(AnchorPoint::MiddleRight),
        7 => Ok(AnchorPoint::TopLeft),
        8 => Ok(AnchorPoint::TopCenter),
        9 => Ok(AnchorPoint::TopRight),
        _ => Err(format!("{alignment} is not a valid alignment")),
    }
}

struct FileItem {
    kind: U16,
    values: Vec<U16>,
}

#[derive(Default)]
struct FileSection {
    format: Option<Vec<U16>>,
    items: Vec<FileItem>,
}

impl FileSection {
    fn field(&self, name: &str) -> ConvResult<usize> {
        if let Some(format) = &self.format
            && let Some(pos) = format.iter().position(|f| eq_ascii(f, name))
        {
            return Ok(pos);
        }
        Err("The given key was not present in the dictionary.".to_string())
    }

    fn item_string(&self, kind: &str) -> Option<&[u16]> {
        self.items
            .iter()
            .find(|item| eq_ascii(&item.kind, kind))
            .and_then(|item| item.values.first().map(Vec::as_slice))
    }

    fn item_int(&self, kind: &str, fallback: i32) -> i32 {
        self.item_string(kind)
            .and_then(parse_int)
            .unwrap_or(fallback)
    }
}

struct ItemView<'a> {
    section: &'a FileSection,
    values: &'a [U16],
}

impl<'a> ItemView<'a> {
    fn string(&self, field: &str) -> ConvResult<&'a [u16]> {
        let i = self.section.field(field)?;
        self.values.get(i).map(Vec::as_slice).ok_or_else(|| {
            "Index was out of range. Must be non-negative and less than the size of the collection."
                .to_string()
        })
    }

    fn integer(&self, field: &str) -> ConvResult<i32> {
        Ok(parse_int(self.string(field)?).unwrap_or(0))
    }

    fn number(&self, field: &str) -> ConvResult<f32> {
        Ok(parse_float(self.string(field)?, true).unwrap_or(0.0))
    }

    fn flag(&self, field: &str) -> ConvResult<bool> {
        Ok(self.integer(field)? != 0)
    }

    fn colour(&self, field: &str) -> ConvResult<Color> {
        let value = self.string(field)?;
        let prefix = ascii_u16("&H");
        if value.len() != 10 || !starts_with_linguistic(value, &prefix) {
            return Err("Not a valid color".to_string());
        }
        let abgr = parse_hex(&value[2..], false).ok_or_else(|| "Not a valid color".to_string())?;
        let a = 255 - ((abgr >> 24) as i32);
        Color::from_argb(
            a,
            (abgr & 0xFF) as i32,
            ((abgr >> 8) & 0xFF) as i32,
            ((abgr >> 16) & 0xFF) as i32,
        )
    }

    fn timestamp(&self, field: &str) -> ConvResult<Ticks> {
        let value = self.string(field)?;
        let Some((h_s, m_s, s_s, c_s)) = match_timestamp(value) else {
            return Err("Not a valid timestamp".to_string());
        };
        let part = |s: &[u16]| {
            parse_int(s).ok_or_else(|| "Input string was not in a correct format.".to_string())
        };
        let hours = part(h_s)?;
        let minutes = part(m_s)?;
        let seconds = part(s_s)?;
        let centis = part(c_s)?;
        if minutes > 59 || seconds > 59 {
            return Err(
                "Year, Month, and Day parameters describe an un-representable DateTime."
                    .to_string(),
            );
        }
        Ok(
            (((minutes as Ticks) * 60 + (seconds as Ticks)) * 1000 + (centis as Ticks) * 10)
                * TICKS_PER_MS
                + (hours as Ticks) * 3600 * 1000 * TICKS_PER_MS,
        )
    }
}

fn read_lines(text: &[u16]) -> Vec<U16> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    while start < text.len() {
        let mut end = start;
        while end < text.len() && text[end] != b'\r' as u16 && text[end] != b'\n' as u16 {
            end += 1;
        }
        lines.push(text[start..end].to_vec());
        if end < text.len()
            && text[end] == b'\r' as u16
            && end + 1 < text.len()
            && text[end + 1] == b'\n' as u16
        {
            end += 1;
        }
        start = end + 1;
    }
    lines
}

fn is_null_or_white_space(s: &[u16]) -> bool {
    s.iter().all(|&c| is_white_space(c))
}

fn read_document(text: &[u16]) -> ConvResult<Vec<(U16, FileSection)>> {
    let mut sections: Vec<(U16, FileSection)> = Vec::new();
    let mut current: Option<usize> = None;
    let semi = [b';' as u16];
    let lbrack = [b'[' as u16];
    let rbrack = [b']' as u16];
    let comma = [b',' as u16];
    for line in read_lines(text) {
        if is_null_or_white_space(&line) || starts_with_linguistic(&line, &semi) {
            continue;
        }
        if starts_with_linguistic(&line, &lbrack) && ends_with_linguistic(&line, &rbrack) {
            let name = if line.len() >= 2 {
                line[1..line.len() - 1].to_vec()
            } else {
                Vec::new()
            };
            if sections.iter().any(|(existing, _)| existing == &name) {
                return Err("An item with the same key has already been added.".to_string());
            }
            sections.push((name, FileSection::default()));
            current = Some(sections.len() - 1);
            continue;
        }
        let Some((kind_s, rest)) = match_header_item(&line) else {
            return Err("Unrecognized line in .ass".to_string());
        };
        let Some(sec_idx) = current else {
            return Err("Line is not inside a section".to_string());
        };
        let kind = kind_s.to_vec();
        let max_items = sections[sec_idx].1.format.as_ref().map(Vec::len);
        let values: Vec<U16> = split_max(rest, &comma, max_items)
            .into_iter()
            .map(|v| trim(&v).to_vec())
            .collect();
        if eq_ascii(&kind, "Format") {
            if sections[sec_idx].1.format.is_some() {
                return Err("Section has multiple Format items".to_string());
            }
            for i in 0..values.len() {
                for j in 0..i {
                    if values[i] == values[j] {
                        return Err("An item with the same key has already been added.".to_string());
                    }
                }
            }
            sections[sec_idx].1.format = Some(values);
        } else {
            sections[sec_idx].1.items.push(FileItem { kind, values });
        }
    }
    Ok(sections)
}

fn section_named<'a>(
    sections: &'a [(U16, FileSection)],
    name: &str,
) -> ConvResult<&'a FileSection> {
    sections
        .iter()
        .find(|(n, _)| eq_ascii(n, name))
        .map(|(_, s)| s)
        .ok_or_else(|| "The given key was not present in the dictionary.".to_string())
}

fn style_from(item: &ItemView<'_>) -> ConvResult<AssStyle> {
    Ok(AssStyle {
        name: item.string("Name")?.to_vec(),
        font: item.string("Fontname")?.to_vec(),
        line_height: item.number("Fontsize")?,
        bold: item.flag("Bold")?,
        italic: item.flag("Italic")?,
        underline: item.flag("Underline")?,
        primary_color: item.colour("PrimaryColour")?,
        secondary_color: item.colour("SecondaryColour")?,
        outline_color: item.colour("OutlineColour")?,
        outline_thickness: item.number("Outline")?,
        outline_is_box: item.integer("BorderStyle")? == 3,
        shadow_color: item.colour("BackColour")?,
        shadow_distance: item.number("Shadow")?,
        anchor_point: anchor_for_alignment(item.integer("Alignment")?)?,
    })
}

fn resolve_escape_sequences(text: &[u16]) -> U16 {
    let nbsp = [0x00A0u16];
    let crlf = [b'\r' as u16, b'\n' as u16];
    let s1 = replace_all(text, &ascii_u16("\\h"), &nbsp);
    let s2 = replace_all(&s1, &ascii_u16("\\n"), &nbsp);
    replace_all(&s2, &ascii_u16("\\N"), &crlf)
}

pub fn apply_style(
    section: &mut Section,
    doc: &AssDocument,
    style: &AssStyle,
    options: Option<&AssStyleOptions>,
) {
    section.font = Some(style.font.clone());
    section.scale = style.line_height / doc.default_style().line_height;
    section.bold = style.bold;
    section.italic = style.italic;
    section.underline = style.underline;
    section.fore_color = style.primary_color;
    section.secondary_color = style.secondary_color;
    if let Some(opt) = options
        && opt.is_karaoke
    {
        section.current_word_fore_color = opt.current_word_text_color;
        section.current_word_outline_color = opt.current_word_outline_color;
        section.current_word_shadow_color = opt.current_word_shadow_color;
    } else {
        section.current_word_fore_color = Color::empty();
        section.current_word_outline_color = Color::empty();
        section.current_word_shadow_color = Color::empty();
    }
    section.back_color = Color::empty();
    section.shadow_colors.clear();
    if style.has_shadow() {
        let soft = [ShadowType::SoftShadow];
        let types: &[ShadowType] = match options {
            Some(opt) => &opt.shadow_types,
            None => &soft,
        };
        for &shadow_type in types {
            section.shadow_colors.set(shadow_type, style.shadow_color);
        }
    }
    if style.has_outline() {
        if style.outline_is_box {
            section.back_color = style.outline_color;
        } else {
            section
                .shadow_colors
                .set(ShadowType::Glow, style.outline_color);
        }
    }
    section.blur = 0.0;
}

enum PostProcessor {
    Chroma {
        colours: Vec<Color>,
        alpha: i32,
        max_offset_x: i32,
        max_offset_y: i32,
        in_ms: i32,
        out_ms: i32,
    },
    Shake {
        start: Ticks,
        end: Ticks,
        radius: PointF,
    },
}

struct TagContext<'a> {
    document: &'a AssDocument,
    initial_style: Option<usize>,
    initial_style_options: Option<usize>,
    style: Option<usize>,
    style_options: Option<usize>,
    line: Line,
    section: Section,
    post_processors: Vec<PostProcessor>,
}

impl<'a> TagContext<'a> {
    fn current_style(&self) -> ConvResult<&'a AssStyle> {
        self.style
            .map(|i| &self.document.styles[i])
            .ok_or_else(|| "Object reference not set to an instance of an object.".to_string())
    }

    fn first_style(&self) -> ConvResult<&'a AssStyle> {
        self.initial_style
            .map(|i| &self.document.styles[i])
            .ok_or_else(|| "Object reference not set to an instance of an object.".to_string())
    }
}

fn strip_parens_and_spaces(arg: &[u16]) -> U16 {
    arg.iter()
        .copied()
        .filter(|&c| c != b'(' as u16 && c != b')' as u16 && c != b' ' as u16)
        .collect()
}

fn try_parse_int_arg(arg: &[u16]) -> Option<i32> {
    parse_int(&strip_parens_and_spaces(arg))
}

fn parse_int_arg(arg: &[u16]) -> i32 {
    try_parse_int_arg(arg).unwrap_or(0)
}

fn try_parse_float_arg(arg: &[u16]) -> Option<f32> {
    parse_float(&strip_parens_and_spaces(arg), false)
}

fn parse_hex_arg(arg: &[u16]) -> i32 {
    let cleaned: U16 = arg
        .iter()
        .copied()
        .filter(|&c| c != b'&' as u16 && c != b'H' as u16 && c != b'(' as u16 && c != b')' as u16)
        .collect();
    parse_hex(&cleaned, true).unwrap_or(0) as i32
}

fn parse_string_list(arg: &[u16]) -> Option<Vec<U16>> {
    if is_null_or_white_space(arg) {
        return Some(Vec::new());
    }
    let arg = trim(arg);
    if !starts_with_linguistic(arg, &[b'(' as u16]) {
        return None;
    }
    let cleaned: U16 = arg
        .iter()
        .copied()
        .filter(|&c| c != b'(' as u16 && c != b')' as u16)
        .collect();
    Some(
        split(&cleaned, b',' as u16)
            .into_iter()
            .map(|item| trim(&item).to_vec())
            .collect(),
    )
}

fn parse_float_list(arg: &[u16]) -> Option<Vec<f32>> {
    let items = parse_string_list(arg)?;
    Some(
        items
            .into_iter()
            .map(|item| {
                let no_spaces: U16 = item.into_iter().filter(|&c| c != b' ' as u16).collect();
                parse_float(&no_spaces, false).unwrap_or(0.0)
            })
            .collect(),
    )
}

fn parse_colour_arg(arg: &[u16], alpha: i32) -> ConvResult<Color> {
    let bgr = parse_hex_arg(arg);
    Color::from_argb(alpha, bgr & 0xFF, (bgr >> 8) & 0xFF, (bgr >> 16) & 0xFF)
}

fn alpha_arg(arg: &[u16]) -> i32 {
    255 - (parse_hex_arg(arg) & 255)
}

struct TransformTiming {
    start: Ticks,
    end: Ticks,
    accel: f32,
}

fn fetch_colour_animation_idx<F>(
    section: &mut Section,
    kind: AnimationKind,
    timing: TransformTiming,
    shadow_type: ShadowType,
    mut pred: F,
    section_colour: impl FnOnce(&Section) -> ConvResult<Color>,
) -> ConvResult<usize>
where
    F: FnMut(ShadowType) -> bool,
{
    section
        .animations
        .remove_if(|a| a.kind() == kind && a.start_time > timing.start);
    for (idx, a) in section.animations.items.iter().enumerate() {
        if let AnimationData::Colour {
            kind: k,
            shadow_type: st,
            ..
        } = a.data
            && k == kind
            && a.start_time == timing.start
            && a.end_time == timing.end
            && pred(st)
        {
            return Ok(idx);
        }
    }
    let mut previous = None;
    for a in &section.animations.items {
        if let AnimationData::Colour {
            kind: k,
            end_color,
            shadow_type: st,
            ..
        } = a.data
            && k == kind
            && pred(st)
        {
            previous = Some(end_color);
        }
    }
    let initial = match previous {
        Some(c) => c,
        None => section_colour(section)?,
    };
    section.animations.add(Animation::colour(
        kind,
        timing.start,
        initial,
        timing.end,
        initial,
        timing.accel,
        shadow_type,
    ));
    Ok(section.animations.items.len() - 1)
}

fn end_color_mut(section: &mut Section, idx: usize) -> &mut Color {
    match &mut section.animations.items[idx].data {
        AnimationData::Colour { end_color, .. } => end_color,
        _ => unreachable!(),
    }
}

fn fetch_plain(
    section: &mut Section,
    kind: AnimationKind,
    start: Ticks,
    end: Ticks,
    accel: f32,
    section_colour: Color,
) -> ConvResult<usize> {
    fetch_colour_animation_idx(
        section,
        kind,
        TransformTiming { start, end, accel },
        ShadowType::Glow,
        |_| true,
        |_| Ok(section_colour),
    )
}

fn fetch_shadow(
    section: &mut Section,
    shadow_type: ShadowType,
    start: Ticks,
    end: Ticks,
    accel: f32,
) -> ConvResult<usize> {
    fetch_colour_animation_idx(
        section,
        AnimationKind::ShadowColor,
        TransformTiming { start, end, accel },
        shadow_type,
        |st| st == shadow_type,
        |s| s.shadow_colors.at(shadow_type).copied(),
    )
}

fn shadow_tag_applies(ctx: &TagContext<'_>, shadow_type: ShadowType) -> ConvResult<bool> {
    let s = ctx.current_style()?;
    Ok(shadow_type != ShadowType::Glow || !s.has_outline() || s.has_outline_box())
}

fn transform_shadow_colour(
    ctx: &mut TagContext<'_>,
    shadow_type: ShadowType,
    start: Ticks,
    end: Ticks,
    accel: f32,
    arg: &[u16],
) -> ConvResult<()> {
    let idx = fetch_shadow(&mut ctx.section, shadow_type, start, end, accel)?;
    let a = end_color_mut(&mut ctx.section, idx).a();
    *end_color_mut(&mut ctx.section, idx) = parse_colour_arg(arg, a)?;
    Ok(())
}

fn transform_shadow_alpha(
    ctx: &mut TagContext<'_>,
    shadow_type: ShadowType,
    start: Ticks,
    end: Ticks,
    accel: f32,
    arg: &[u16],
) -> ConvResult<()> {
    let idx = fetch_shadow(&mut ctx.section, shadow_type, start, end, accel)?;
    let c = *end_color_mut(&mut ctx.section, idx);
    *end_color_mut(&mut ctx.section, idx) = change_alpha(c, alpha_arg(arg));
    Ok(())
}

fn transform_fore_alpha(
    ctx: &mut TagContext<'_>,
    start: Ticks,
    end: Ticks,
    accel: f32,
    arg: &[u16],
) -> ConvResult<()> {
    let fc = ctx.section.fore_color;
    let idx = fetch_plain(
        &mut ctx.section,
        AnimationKind::ForeColor,
        start,
        end,
        accel,
        fc,
    )?;
    let c = *end_color_mut(&mut ctx.section, idx);
    *end_color_mut(&mut ctx.section, idx) = change_alpha(c, alpha_arg(arg));
    Ok(())
}

fn transform_secondary_alpha(
    ctx: &mut TagContext<'_>,
    start: Ticks,
    end: Ticks,
    accel: f32,
    arg: &[u16],
) -> ConvResult<()> {
    let sc = ctx.section.secondary_color;
    let idx = fetch_plain(
        &mut ctx.section,
        AnimationKind::SecondaryColor,
        start,
        end,
        accel,
        sc,
    )?;
    let c = *end_color_mut(&mut ctx.section, idx);
    *end_color_mut(&mut ctx.section, idx) = change_alpha(c, alpha_arg(arg));
    Ok(())
}

fn transform_outline_alpha(
    ctx: &mut TagContext<'_>,
    start: Ticks,
    end: Ticks,
    accel: f32,
    arg: &[u16],
) -> ConvResult<()> {
    let s = ctx.current_style()?;
    if !s.has_outline() {
        return Ok(());
    }
    if s.outline_is_box {
        let bc = ctx.section.back_color;
        let idx = fetch_plain(
            &mut ctx.section,
            AnimationKind::BackColor,
            start,
            end,
            accel,
            bc,
        )?;
        let c = *end_color_mut(&mut ctx.section, idx);
        *end_color_mut(&mut ctx.section, idx) = change_alpha(c, alpha_arg(arg));
        Ok(())
    } else {
        transform_shadow_alpha(ctx, ShadowType::Glow, start, end, accel, arg)
    }
}

fn transform_all_shadow_alpha(
    ctx: &mut TagContext<'_>,
    start: Ticks,
    end: Ticks,
    accel: f32,
    arg: &[u16],
) -> ConvResult<()> {
    for shadow_type in ctx.section.shadow_colors.keys() {
        if shadow_tag_applies(ctx, shadow_type)? {
            transform_shadow_alpha(ctx, shadow_type, start, end, accel, arg)?;
        }
    }
    Ok(())
}

fn handle_transform_tag(
    ctx: &mut TagContext<'_>,
    tag: &[u16],
    start: Ticks,
    end: Ticks,
    accel: f32,
    arg: &[u16],
) -> ConvResult<()> {
    if eq_ascii(tag, "c") || eq_ascii(tag, "1c") {
        let fc = ctx.section.fore_color;
        let idx = fetch_plain(
            &mut ctx.section,
            AnimationKind::ForeColor,
            start,
            end,
            accel,
            fc,
        )?;
        let a = end_color_mut(&mut ctx.section, idx).a();
        *end_color_mut(&mut ctx.section, idx) = parse_colour_arg(arg, a)?;
    } else if eq_ascii(tag, "2c") {
        let sc = ctx.section.secondary_color;
        let idx = fetch_plain(
            &mut ctx.section,
            AnimationKind::SecondaryColor,
            start,
            end,
            accel,
            sc,
        )?;
        let a = end_color_mut(&mut ctx.section, idx).a();
        *end_color_mut(&mut ctx.section, idx) = parse_colour_arg(arg, a)?;
    } else if eq_ascii(tag, "3c") {
        let s = ctx.current_style()?;
        if !s.has_outline() {
            return Ok(());
        }
        if s.outline_is_box {
            let bc = ctx.section.back_color;
            let idx = fetch_plain(
                &mut ctx.section,
                AnimationKind::BackColor,
                start,
                end,
                accel,
                bc,
            )?;
            let a = end_color_mut(&mut ctx.section, idx).a();
            *end_color_mut(&mut ctx.section, idx) = parse_colour_arg(arg, a)?;
        } else {
            transform_shadow_colour(ctx, ShadowType::Glow, start, end, accel, arg)?;
        }
    } else if eq_ascii(tag, "4c") {
        for shadow_type in ctx.section.shadow_colors.keys() {
            if shadow_tag_applies(ctx, shadow_type)? {
                transform_shadow_colour(ctx, shadow_type, start, end, accel, arg)?;
            }
        }
    } else if eq_ascii(tag, "alpha") {
        transform_fore_alpha(ctx, start, end, accel, arg)?;
        transform_secondary_alpha(ctx, start, end, accel, arg)?;
        transform_outline_alpha(ctx, start, end, accel, arg)?;
        transform_all_shadow_alpha(ctx, start, end, accel, arg)?;
    } else if eq_ascii(tag, "1a") {
        transform_fore_alpha(ctx, start, end, accel, arg)?;
    } else if eq_ascii(tag, "2a") {
        transform_secondary_alpha(ctx, start, end, accel, arg)?;
    } else if eq_ascii(tag, "3a") {
        transform_outline_alpha(ctx, start, end, accel, arg)?;
    } else if eq_ascii(tag, "4a") {
        transform_all_shadow_alpha(ctx, start, end, accel, arg)?;
    } else if eq_ascii(tag, "fs") {
        let Some(line_height) = try_parse_float_arg(arg) else {
            return Ok(());
        };
        ctx.section
            .animations
            .remove_if(|a| a.kind() == AnimationKind::Scale && a.start_time >= start);
        let mut previous = None;
        for a in &ctx.section.animations.items {
            if let AnimationData::Scale { end_scale, .. } = a.data {
                previous = Some(end_scale);
            }
        }
        let start_scale = previous.unwrap_or(ctx.section.scale);
        let end_scale = line_height / ctx.document.default_style().line_height;
        ctx.section
            .animations
            .add(Animation::scale(start, start_scale, end, end_scale, accel));
    }
    Ok(())
}

fn handle_transform(ctx: &mut TagContext<'_>, arg: &[u16]) -> ConvResult<()> {
    let mut start = ctx.line.start;
    let mut end = ctx.line.end;
    let mut accel = 1.0f32;
    let Some(args) = parse_string_list(arg) else {
        return Ok(());
    };
    let modifiers = match args.len() {
        1 => &args[0],
        2 => {
            let Some(a) = try_parse_float_arg(&args[0]) else {
                return Ok(());
            };
            accel = a;
            &args[1]
        }
        3 => {
            let (Some(t1), Some(t2)) = (try_parse_int_arg(&args[0]), try_parse_int_arg(&args[1]))
            else {
                return Ok(());
            };
            start = add_milliseconds(ctx.line.start, t1 as f64);
            end = add_milliseconds(ctx.line.start, t2 as f64);
            &args[2]
        }
        4 => {
            let (Some(t1), Some(t2), Some(a)) = (
                try_parse_int_arg(&args[0]),
                try_parse_int_arg(&args[1]),
                try_parse_float_arg(&args[2]),
            ) else {
                return Ok(());
            };
            start = add_milliseconds(ctx.line.start, t1 as f64);
            end = add_milliseconds(ctx.line.start, t2 as f64);
            accel = a;
            &args[3]
        }
        _ => return Ok(()),
    };
    ctx.line.android_dark_text_hack_allowed = false;
    for (tag, mod_arg) in find_transform_modifiers(modifiers) {
        handle_transform_tag(ctx, tag, start, end, accel, trim(mod_arg))?;
    }
    Ok(())
}

fn style_flag_value(arg: &[u16], initial: bool) -> bool {
    if arg.is_empty() {
        return initial;
    }
    match try_parse_int_arg(arg) {
        None => false,
        Some(0) => false,
        Some(1) => true,
        Some(_) => initial,
    }
}

fn karaoke_type_for(arg: &[u16]) -> KaraokeType {
    let args = parse_string_list(arg);
    let type_name = to_lower_invariant(
        args.as_ref()
            .and_then(|v| v.first().map(Vec::as_slice))
            .unwrap_or(arg),
    );
    if eq_ascii(&type_name, "fade") {
        return KaraokeType::Fade;
    }
    if eq_ascii(&type_name, "glitch") {
        return KaraokeType::Glitch;
    }
    if eq_ascii(&type_name, "cursor") || eq_ascii(&type_name, "lcursor") {
        let before = eq_ascii(&type_name, "lcursor");
        let mut interval: Ticks = 3600 * 1000 * TICKS_PER_MS;
        let mut cursors = Vec::new();
        match &args {
            None => cursors.push(ascii_u16("_")),
            Some(a) if a.len() <= 1 => cursors.push(ascii_u16("_")),
            Some(a) if a.len() == 2 => cursors.push(a[1].clone()),
            Some(a) if a.len() == 3 => {
                let mut c = vec![b'{' as u16];
                c.extend_from_slice(&a[1]);
                c.push(b'}' as u16);
                c.extend_from_slice(&a[2]);
                cursors.push(c);
            }
            Some(a) => {
                let ms = parse_int(&a[1]).unwrap_or(i32::MAX);
                interval = (ms as Ticks) * TICKS_PER_MS;
                let mut i = 2usize;
                while i < a.len() {
                    let mut c = vec![b'{' as u16];
                    c.extend_from_slice(&a[i]);
                    c.push(b'}' as u16);
                    if i + 1 < a.len() {
                        c.extend_from_slice(&a[i + 1]);
                    } else {
                        c.push(b'_' as u16);
                    }
                    cursors.push(c);
                    i += 2;
                }
            }
        }
        return KaraokeType::cursor(cursors, interval, before);
    }
    KaraokeType::Simple
}

fn chroma_lines(
    original: &Line,
    colours: &[Color],
    center: PointF,
    max_offset_x: i32,
    max_offset_y: i32,
    duration_ms: i32,
    move_in: bool,
) -> ConvResult<Vec<Line>> {
    let mut out = Vec::new();
    if original.sections.is_empty() {
        return Ok(out);
    }
    for (i, &colour) in colours.iter().enumerate() {
        if colour.a() == 0 {
            continue;
        }
        let mut line = original.clone();
        for section in &mut line.sections {
            let alpha = ((section.fore_color.a() as f32) * ((colour.a() as f32) / 255.0)) as i32;
            section.fore_color = Color::from_argb(alpha, colour.r(), colour.g(), colour.b())?;
            section.back_color = Color::empty();
            section.shadow_colors.clear();
        }
        let factor = if colours.len() > 1 {
            (i as f32) / ((colours.len() - 1) as f32)
        } else {
            0.5
        };
        let offset_x = factor * ((-max_offset_x * 2) as f32) + (max_offset_x as f32);
        let offset_y = factor * ((-max_offset_y * 2) as f32) + (max_offset_y as f32);
        let far = PointF {
            x: center.x + offset_x,
            y: center.y + offset_y,
        };
        let near = PointF {
            x: center.x + offset_x / 5.0,
            y: center.y + offset_y / 5.0,
        };
        if move_in {
            line.end =
                round_time_to_frame_center(add_milliseconds(original.start, duration_ms as f64));
            line.animations
                .add(Animation::move_anim(line.start, far, line.end, near));
        } else {
            line.start =
                round_time_to_frame_center(add_milliseconds(original.end, (-duration_ms) as f64));
            line.animations
                .add(Animation::move_anim(line.start, near, line.end, far));
        }
        out.push(line);
    }
    Ok(out)
}

fn handle_chroma(ctx: &mut TagContext<'_>, arg: &[u16]) -> ConvResult<()> {
    let mut alpha = 128i32;
    let mut max_offset_x = 20i32;
    let mut max_offset_y = 0i32;
    let mut in_ms = 270i32;
    let mut out_ms = 270i32;
    let Some(args) = parse_string_list(arg) else {
        return Ok(());
    };
    let n = args.len();
    if n >= 5 {
        alpha = parse_hex_arg(&args[n - 5]) & 255;
    }
    if n >= 4 {
        let Some(v) = parse_int(&args[n - 4]) else {
            return Ok(());
        };
        max_offset_x = v;
    }
    if n >= 3 {
        let Some(v) = parse_int(&args[n - 3]) else {
            return Ok(());
        };
        max_offset_y = v;
    }
    if n >= 2 {
        let Some(v) = parse_int(&args[n - 2]) else {
            return Ok(());
        };
        in_ms = v;
    }
    if n >= 1 {
        let Some(v) = parse_int(&args[n - 1]) else {
            return Ok(());
        };
        out_ms = v;
    }
    alpha = 255 - alpha;
    let mut colours = Vec::new();
    for item in args.iter().take(n.saturating_sub(5)) {
        colours.push(parse_colour_arg(item, alpha)?);
    }
    ctx.post_processors.push(PostProcessor::Chroma {
        colours,
        alpha,
        max_offset_x,
        max_offset_y,
        in_ms,
        out_ms,
    });
    Ok(())
}

fn handle_shake(ctx: &mut TagContext<'_>, arg: &[u16]) {
    let mut radius = PointF { x: 20.0, y: 20.0 };
    let mut start = ctx.line.start;
    let mut end = ctx.line.end;
    if !is_null_or_white_space(arg) {
        let Some(args) = parse_float_list(arg) else {
            return;
        };
        match args.len() {
            0 => {}
            1 => {
                radius = PointF {
                    x: args[0],
                    y: args[0],
                }
            }
            2 => {
                radius = PointF {
                    x: args[0],
                    y: args[1],
                }
            }
            3 => {
                radius = PointF {
                    x: args[0],
                    y: args[0],
                };
                start = add_milliseconds(ctx.line.start, args[1] as f64);
                end = add_milliseconds(ctx.line.start, args[2] as f64);
            }
            4 => {
                radius = PointF {
                    x: args[0],
                    y: args[1],
                };
                start = add_milliseconds(ctx.line.start, args[2] as f64);
                end = add_milliseconds(ctx.line.start, args[3] as f64);
            }
            _ => return,
        }
    }
    ctx.post_processors
        .push(PostProcessor::Shake { start, end, radius });
}

fn handle_tag(ctx: &mut TagContext<'_>, tag: &[u16], arg: &[u16]) -> ConvResult<()> {
    if eq_ascii(tag, "an") {
        let alignment = parse_int_arg(arg);
        if (1..=9).contains(&alignment) {
            ctx.line.anchor_point = anchor_for_alignment(alignment)?;
        }
    } else if eq_ascii(tag, "alpha") {
        let alpha = alpha_arg(arg);
        let has_box = ctx.current_style()?.has_outline_box();
        ctx.section.fore_color = change_alpha(ctx.section.fore_color, alpha);
        ctx.section.secondary_color = change_alpha(ctx.section.secondary_color, alpha);
        if has_box {
            ctx.section.back_color = change_alpha(ctx.section.back_color, alpha);
        }
        for shadow_type in ctx.section.shadow_colors.keys() {
            let cur = *ctx.section.shadow_colors.at(shadow_type)?;
            ctx.section
                .shadow_colors
                .set(shadow_type, change_alpha(cur, alpha));
        }
        ctx.section.animations.remove_if(|a| a.kind().is_colour());
    } else if eq_ascii(tag, "b") {
        let initial = ctx.first_style()?.bold;
        ctx.section.bold = style_flag_value(arg, initial);
    } else if eq_ascii(tag, "ytchroma") {
        handle_chroma(ctx, arg)?;
    } else if eq_ascii(tag, "fade") {
        let Some(a) = parse_float_list(arg) else {
            return Ok(());
        };
        if a.len() != 7 {
            return Ok(());
        }
        let initial = 255 - (a[0] as i32);
        let mid = 255 - (a[1] as i32);
        let final_alpha = 255 - (a[2] as i32);
        let in_start = add_milliseconds(ctx.line.start, a[3] as f64);
        let in_end = add_milliseconds(ctx.line.start, a[4] as f64);
        let out_start = add_milliseconds(ctx.line.start, a[5] as f64);
        let out_end = add_milliseconds(ctx.line.start, a[6] as f64);
        if in_end > in_start {
            ctx.line
                .animations
                .add(Animation::fade(in_start, initial, in_end, mid));
        }
        if out_end > out_start {
            ctx.line
                .animations
                .add(Animation::fade(out_start, mid, out_end, final_alpha));
        }
    } else if eq_ascii(tag, "fs") {
        let line_height = match try_parse_float_arg(arg) {
            Some(v) => v,
            None => ctx.current_style()?.line_height,
        };
        ctx.section.scale = line_height / ctx.document.default_style().line_height;
    } else if eq_ascii(tag, "fn") {
        ctx.section.font = Some(if !arg.is_empty() {
            arg.to_vec()
        } else {
            ctx.current_style()?.font.clone()
        });
    } else if eq_ascii(tag, "1a") {
        let alpha = if !arg.is_empty() {
            alpha_arg(arg)
        } else {
            ctx.current_style()?.primary_color.a()
        };
        ctx.section.fore_color = change_alpha(ctx.section.fore_color, alpha);
        ctx.section.animations.remove_kind(AnimationKind::ForeColor);
    } else if eq_ascii(tag, "c") || eq_ascii(tag, "1c") {
        ctx.section.fore_color = if !arg.is_empty() {
            parse_colour_arg(arg, ctx.section.fore_color.a())?
        } else {
            ctx.current_style()?.primary_color
        };
        ctx.section.animations.remove_kind(AnimationKind::ForeColor);
    } else if eq_ascii(tag, "ytdir") {
        let direction = parse_int(arg).unwrap_or(6);
        ctx.line.horizontal_text_direction = if direction == 4 {
            HorizontalTextDirection::RightToLeft
        } else {
            HorizontalTextDirection::LeftToRight
        };
    } else if eq_ascii(tag, "i") {
        let initial = ctx.first_style()?.italic;
        ctx.section.italic = style_flag_value(arg, initial);
    } else if eq_ascii(tag, "k") {
        let centis = parse_int(arg).unwrap_or(0);
        ctx.section.duration = (centis as Ticks) * 10 * TICKS_PER_MS;
    } else if eq_ascii(tag, "ytkt") {
        ctx.line.karaoke_type = karaoke_type_for(arg);
    } else if eq_ascii(tag, "move") {
        let Some(a) = parse_float_list(arg) else {
            return Ok(());
        };
        if a.len() < 4 {
            return Ok(());
        }
        let (start, end) = if a.len() >= 6 {
            (
                add_milliseconds(ctx.line.start, a[4] as f64),
                add_milliseconds(ctx.line.start, a[5] as f64),
            )
        } else {
            (ctx.line.start, ctx.line.end)
        };
        if end > start {
            ctx.line.animations.add(Animation::move_anim(
                start,
                PointF { x: a[0], y: a[1] },
                end,
                PointF { x: a[2], y: a[3] },
            ));
        }
    } else if eq_ascii(tag, "3a") {
        let st = ctx.current_style()?;
        if !st.has_outline() {
            return Ok(());
        }
        let alpha = if !arg.is_empty() {
            alpha_arg(arg)
        } else {
            st.outline_color.a()
        };
        if st.outline_is_box {
            ctx.section.back_color = change_alpha(ctx.section.back_color, alpha);
            ctx.section.animations.remove_kind(AnimationKind::BackColor);
        } else {
            let glow = *ctx.section.shadow_colors.at(ShadowType::Glow)?;
            ctx.section
                .shadow_colors
                .set(ShadowType::Glow, change_alpha(glow, alpha));
            ctx.section
                .animations
                .remove_kind(AnimationKind::ShadowColor);
        }
    } else if eq_ascii(tag, "3c") {
        let st = ctx.current_style()?;
        if !st.has_outline() {
            return Ok(());
        }
        if st.outline_is_box {
            ctx.section.back_color = if !arg.is_empty() {
                parse_colour_arg(arg, ctx.section.back_color.a())?
            } else {
                st.outline_color
            };
            ctx.section.animations.remove_kind(AnimationKind::BackColor);
        } else {
            let colour = if !arg.is_empty() {
                let glow_a = ctx.section.shadow_colors.at(ShadowType::Glow)?.a();
                parse_colour_arg(arg, glow_a)?
            } else {
                st.outline_color
            };
            ctx.section.shadow_colors.set(ShadowType::Glow, colour);
            ctx.section
                .animations
                .remove_kind(AnimationKind::ShadowColor);
        }
    } else if eq_ascii(tag, "ytpack") {
        ctx.section.packed = !eq_ascii(arg, "0");
    } else if eq_ascii(tag, "pos") {
        let Some(coords) = parse_float_list(arg) else {
            return Ok(());
        };
        if coords.len() != 2 || ctx.line.position.is_some() {
            return Ok(());
        }
        ctx.line.position = Some(PointF {
            x: coords[0],
            y: coords[1],
        });
    } else if eq_ascii(tag, "ytsur") {
        ctx.section.offset = OffsetType::Regular;
    } else if eq_ascii(tag, "r") {
        ctx.style = ctx.document.style_index(arg).or(ctx.initial_style);
        ctx.style_options = ctx
            .document
            .style_options_index(arg)
            .or(ctx.initial_style_options);
        let style = ctx.current_style()?;
        let opt = ctx.style_options.map(|i| &ctx.document.options[i]);
        apply_style(&mut ctx.section, ctx.document, style, opt);
        ctx.section.offset = OffsetType::Regular;
        ctx.section.ruby_part = RubyPart::None;
        ctx.section.animations.clear();
    } else if eq_ascii(tag, "ytruby") {
        let position = parse_int(arg).unwrap_or(0);
        ctx.section.ruby_part = if position == 2 {
            RubyPart::TextAfter
        } else {
            RubyPart::TextBefore
        };
    } else if eq_ascii(tag, "2a") {
        let alpha = if !arg.is_empty() {
            alpha_arg(arg)
        } else {
            ctx.current_style()?.secondary_color.a()
        };
        ctx.section.secondary_color = change_alpha(ctx.section.secondary_color, alpha);
        ctx.section
            .animations
            .remove_kind(AnimationKind::SecondaryColor);
    } else if eq_ascii(tag, "2c") {
        ctx.section.secondary_color = if !arg.is_empty() {
            parse_colour_arg(arg, ctx.section.secondary_color.a())?
        } else {
            ctx.current_style()?.secondary_color
        };
        ctx.section
            .animations
            .remove_kind(AnimationKind::SecondaryColor);
    } else if eq_ascii(tag, "4a") {
        let st = ctx.current_style()?;
        if !st.has_shadow() {
            return Ok(());
        }
        let alpha = if !arg.is_empty() {
            alpha_arg(arg)
        } else {
            st.shadow_color.a()
        };
        for (shadow_type, colour) in ctx.section.shadow_colors.entries() {
            if shadow_tag_applies(ctx, shadow_type)? {
                ctx.section
                    .shadow_colors
                    .set(shadow_type, change_alpha(colour, alpha));
            }
        }
        ctx.section
            .animations
            .remove_kind(AnimationKind::ShadowColor);
    } else if eq_ascii(tag, "4c") {
        let st = ctx.current_style()?;
        if !st.has_shadow() {
            return Ok(());
        }
        let shadow_color = st.shadow_color;
        for (shadow_type, colour) in ctx.section.shadow_colors.entries() {
            if shadow_tag_applies(ctx, shadow_type)? {
                let next = if !arg.is_empty() {
                    parse_colour_arg(arg, colour.a())?
                } else {
                    shadow_color
                };
                ctx.section.shadow_colors.set(shadow_type, next);
            }
        }
        ctx.section
            .animations
            .remove_kind(AnimationKind::ShadowColor);
    } else if eq_ascii(tag, "ytshake") {
        handle_shake(ctx, arg);
    } else if eq_ascii(tag, "fad") {
        let Some(times) = parse_float_list(arg) else {
            return Ok(());
        };
        if times.len() != 2 {
            return Ok(());
        }
        let in_start = ctx.line.start;
        let in_end = add_milliseconds(ctx.line.start, times[0] as f64);
        let out_start = add_milliseconds(ctx.line.end, -(times[1] as f64));
        let out_end = ctx.line.end;
        if in_end > in_start {
            ctx.line
                .animations
                .add(Animation::fade(in_start, 0, in_end, 255));
        }
        if out_end > out_start {
            ctx.line
                .animations
                .add(Animation::fade(out_start, 255, out_end, 0));
        }
    } else if eq_ascii(tag, "ytsub") {
        ctx.section.offset = OffsetType::Subscript;
    } else if eq_ascii(tag, "ytsup") {
        ctx.section.offset = OffsetType::Superscript;
    } else if eq_ascii(tag, "t") {
        handle_transform(ctx, arg)?;
    } else if eq_ascii(tag, "u") {
        let initial = ctx.first_style()?.underline;
        ctx.section.underline = style_flag_value(arg, initial);
    } else if eq_ascii(tag, "ytvert") {
        let id = parse_int(arg).unwrap_or(9);
        match id {
            9 => {
                ctx.line.horizontal_text_direction = HorizontalTextDirection::RightToLeft;
                ctx.line.vertical_text_type = VerticalTextType::Positioned;
            }
            7 => {
                ctx.line.horizontal_text_direction = HorizontalTextDirection::LeftToRight;
                ctx.line.vertical_text_type = VerticalTextType::Positioned;
            }
            1 => {
                ctx.line.horizontal_text_direction = HorizontalTextDirection::LeftToRight;
                ctx.line.vertical_text_type = VerticalTextType::Rotated;
            }
            3 => {
                ctx.line.horizontal_text_direction = HorizontalTextDirection::RightToLeft;
                ctx.line.vertical_text_type = VerticalTextType::Rotated;
            }
            _ => {
                ctx.line.horizontal_text_direction = HorizontalTextDirection::LeftToRight;
                ctx.line.vertical_text_type = VerticalTextType::None;
            }
        }
    }
    Ok(())
}

fn affects_whole_line(tag: &[u16]) -> bool {
    const WHOLE_LINE: &[&str] = &[
        "an", "ytchroma", "fade", "ytdir", "ytkt", "move", "pos", "ytshake", "fad", "ytvert",
    ];
    WHOLE_LINE.iter().any(|&name| eq_ascii(tag, name))
}

fn is_known_tag(tag: &[u16]) -> bool {
    const TAGS: &[&str] = &[
        "an", "alpha", "b", "ytchroma", "fade", "fs", "fn", "1a", "c", "1c", "ytdir", "i", "k",
        "ytkt", "move", "3a", "3c", "ytpack", "pos", "ytsur", "r", "ytruby", "2a", "2c", "4a",
        "4c", "ytshake", "fad", "ytsub", "ytsup", "t", "u", "ytvert",
    ];
    TAGS.iter().any(|&name| eq_ascii(tag, name))
}

fn create_tag_sections(source_text: &[u16], ctx: &mut TagContext<'_>) -> ConvResult<()> {
    let text = strip_trailing_line_breaks(source_text);
    let mut handled_whole_line_tags: BTreeSet<U16> = BTreeSet::new();
    let mut start = 0usize;
    for (group_index, group_len, inner) in find_tag_groups(text) {
        let end = group_index;
        if end > start || (ctx.section.duration > 0 && has_karaoke_tag(inner)) {
            ctx.section.text = if end == start {
                ZWSP.to_vec()
            } else {
                resolve_escape_sequences(&text[start..end])
            };
            ctx.line.sections.push(ctx.section.clone());
            ctx.section.text.clear();
            ctx.section.duration = 0;
        }
        for (name, arg) in find_override_tags(inner) {
            if !is_known_tag(name) {
                continue;
            }
            if affects_whole_line(name) && !handled_whole_line_tags.insert(name.to_vec()) {
                continue;
            }
            handle_tag(ctx, name, trim(arg))?;
        }
        start = group_index + group_len;
    }
    if start < text.len() {
        ctx.section.text = resolve_escape_sequences(&text[start..]);
        ctx.line.sections.push(ctx.section.clone());
    }
    Ok(())
}

pub fn cursor_sections(
    doc: &AssDocument,
    initial_formatting: &Section,
    cursor: &[u16],
) -> ConvResult<Vec<Section>> {
    let mut section = initial_formatting.clone();
    section.text.clear();
    let mut ctx = TagContext {
        document: doc,
        initial_style: None,
        initial_style_options: None,
        style: None,
        style_options: None,
        line: Line::new(TIME_BASE, TIME_BASE),
        section,
        post_processors: Vec::new(),
    };
    create_tag_sections(cursor, &mut ctx)?;
    Ok(ctx.line.sections)
}

fn make_ruby_section(format: &Section, text: &[u16], part: RubyPart) -> Section {
    let mut section = format.clone();
    section.text = text.to_vec();
    section.ruby_part = part;
    section.duration = 0;
    section
}

fn create_ruby_sections(line: &mut Line) {
    let lparen = [b'(' as u16];
    let rparen = [b')' as u16];
    for idx in (0..line.sections.len()).rev() {
        if line.sections[idx].ruby_part == RubyPart::None {
            continue;
        }
        let section = line.sections[idx].clone();
        let found: Vec<(usize, usize, U16, U16)> = find_ruby_matches(&section.text)
            .into_iter()
            .map(|(i, len, t, r)| (i, len, t.to_vec(), r.to_vec()))
            .collect();
        if found.is_empty() {
            line.sections[idx].ruby_part = RubyPart::None;
            continue;
        }
        line.sections.remove(idx);
        let mut inter = 0usize;
        let mut inserted = Vec::new();
        for (m_idx, m_len, m_text, m_ruby) in found {
            if m_idx > inter {
                inserted.push(make_ruby_section(
                    &section,
                    &section.text[inter..m_idx],
                    RubyPart::None,
                ));
            }
            inserted.push(make_ruby_section(&section, &m_text, RubyPart::Base));
            inserted.push(make_ruby_section(&section, &lparen, RubyPart::Parenthesis));
            inserted.push(make_ruby_section(&section, &m_ruby, section.ruby_part));
            inserted.push(make_ruby_section(&section, &rparen, RubyPart::Parenthesis));
            inter = m_idx + m_len;
        }
        if inter < section.text.len() {
            inserted.push(make_ruby_section(
                &section,
                &section.text[inter..],
                RubyPart::None,
            ));
        }
        let orig_duration = section.duration;
        line.sections.splice(idx..idx, inserted);
        line.sections[idx].duration = orig_duration;
    }
}

fn parse_line(
    doc: &AssDocument,
    dialogue: &ItemView<'_>,
    style_idx: usize,
    options_idx: Option<usize>,
) -> ConvResult<Vec<Line>> {
    let start = dialogue.timestamp("Start")?;
    let end = dialogue.timestamp("End")?;
    let mut line = Line::new(
        round_time_to_frame_center(start),
        round_time_to_frame_center(end),
    );
    line.layer = dialogue.integer("Layer")?;
    let style = &doc.styles[style_idx];
    line.anchor_point = style.anchor_point;
    line.karaoke_type = KaraokeType::Simple;
    for effect in split(dialogue.string("Effect")?, b';' as u16) {
        if eq_ascii(&effect, "no_android_dark_text_hack") {
            line.android_dark_text_hack_allowed = false;
        }
    }

    let mut section = Section::default();
    let options = options_idx.map(|i| &doc.options[i]);
    apply_style(&mut section, doc, style, options);
    let mut ctx = TagContext {
        document: doc,
        initial_style: Some(style_idx),
        initial_style_options: options_idx,
        style: Some(style_idx),
        style_options: options_idx,
        line,
        section,
        post_processors: Vec::new(),
    };
    create_tag_sections(dialogue.string("Text")?, &mut ctx)?;
    create_ruby_sections(&mut ctx.line);

    let mut line = ctx.line;
    let mut extra_lines = Vec::new();
    for post in ctx.post_processors {
        match post {
            PostProcessor::Chroma {
                mut colours,
                alpha,
                max_offset_x,
                max_offset_y,
                in_ms,
                out_ms,
            } => {
                let center = line
                    .position
                    .unwrap_or_else(|| doc.default_position(line.anchor_point));
                if colours.is_empty() {
                    let base = line
                        .sections
                        .first()
                        .map_or(Color::from_argb_u32(0xFFFF_FFFF), |s| s.fore_color);
                    let part = |component: i32| ((component * alpha) as f32 / 255.0) as i32;
                    colours.push(Color::from_argb(part(base.r()), 255, 0, 0)?);
                    colours.push(Color::from_argb(part(base.g()), 0, 255, 0)?);
                    colours.push(Color::from_argb(part(base.b()), 0, 0, 255)?);
                }
                if in_ms > 0 {
                    extra_lines.extend(chroma_lines(
                        &line,
                        &colours,
                        center,
                        max_offset_x,
                        max_offset_y,
                        in_ms,
                        true,
                    )?);
                    line.start =
                        round_time_to_frame_center(add_milliseconds(line.start, in_ms as f64));
                }
                if out_ms > 0 {
                    extra_lines.extend(chroma_lines(
                        &line,
                        &colours,
                        center,
                        max_offset_x,
                        max_offset_y,
                        out_ms,
                        false,
                    )?);
                    line.end =
                        round_time_to_frame_center(add_milliseconds(line.end, (-out_ms) as f64));
                }
            }
            PostProcessor::Shake { start, end, radius } => {
                line.animations.add(Animation::shake(start, end, radius));
            }
        }
    }
    let mut lines = Vec::with_capacity(1 + extra_lines.len());
    lines.push(line);
    lines.extend(extra_lines);
    Ok(lines)
}

fn can_use_native_karaoke(line: &Line) -> bool {
    if !line.karaoke_type.is_plain_simple() || !line.animations.is_empty() {
        return false;
    }
    line.sections.iter().all(|s| {
        s.secondary_color.a() == 0
            && s.current_word_fore_color.is_empty()
            && s.current_word_outline_color.is_empty()
            && s.current_word_shadow_color.is_empty()
            && s.animations.is_empty()
            && s.duration != 0
    })
}

fn expand_line_for_karaoke(doc: &AssDocument, mut line: Line) -> ConvResult<Vec<Line>> {
    if line.sections.iter().all(|s| s.duration == 0) {
        return Ok(vec![line]);
    }
    if can_use_native_karaoke(&line) {
        let mut offset: Ticks = 0;
        for s in &mut line.sections {
            s.start_offset = offset;
            offset += s.duration;
        }
        return Ok(vec![line]);
    }
    emulated_karaoke_lines(doc, &line)
}

fn emulate_karaoke_for_simultaneous_lines(doc: &mut AssDocument) -> ConvResult<()> {
    let mut i = 0usize;
    while i < doc.lines.len() {
        let has_native = doc.lines[i].position.is_none()
            && doc.lines[i].sections.iter().any(|s| s.start_offset > 0);
        if !has_native {
            i += 1;
            continue;
        }
        let line_start = doc.lines[i].start;
        let line_end = doc.lines[i].end;
        let line_anchor = doc.lines[i].anchor_point;
        let overlaps = doc.lines.iter().any(|l| {
            l.start < line_end
                && l.end > line_start
                && l.position.is_none()
                && l.anchor_point == line_anchor
        });
        if !overlaps {
            i += 1;
            continue;
        }
        let line = doc.lines.remove(i);
        let emulated = emulated_karaoke_lines(doc, &line)?;
        doc.lines.splice(i..i, emulated);
        i += 1;
    }
    Ok(())
}

pub fn read_ass(script: &[u16], options: Vec<AssStyleOptions>) -> ConvResult<AssDocument> {
    let sections = read_document(script)?;
    let info = section_named(&sections, "Script Info")?;
    let video = VideoSize {
        width: info.item_int("PlayResX", 384),
        height: info.item_int("PlayResY", 288),
    };
    let line_merge_type = match info.item_string("Collisions") {
        Some(c) if eq_ascii(c, "Reverse") => LineMergeType::MoveExisting,
        _ => LineMergeType::MoveNew,
    };

    let mut styles_vec: Vec<AssStyle> = Vec::new();
    let styles_sec = section_named(&sections, "V4+ Styles")?;
    for item in &styles_sec.items {
        if !eq_ascii(&item.kind, "Style") {
            continue;
        }
        let style = style_from(&ItemView {
            section: styles_sec,
            values: &item.values,
        })?;
        if let Some(existing) = styles_vec.iter_mut().find(|s| s.name == style.name) {
            *existing = style;
        } else {
            styles_vec.push(style);
        }
    }

    let mut options_vec: Vec<AssStyleOptions> = Vec::new();
    for opt in options {
        if let Some(existing) = options_vec.iter_mut().find(|e| e.name == opt.name) {
            *existing = opt;
        } else {
            options_vec.push(opt);
        }
    }

    let default_style_index = match styles_vec.iter().position(|s| eq_ascii(&s.name, "Default")) {
        Some(idx) => idx,
        None => {
            if styles_vec.is_empty() {
                return Err("Sequence contains no elements".to_string());
            }
            0
        }
    };

    let mut doc = AssDocument {
        video,
        line_merge_type,
        lines: Vec::new(),
        styles: styles_vec,
        options: options_vec,
        default_style_index,
    };

    let events = section_named(&sections, "Events")?;
    for item in &events.items {
        if !eq_ascii(&item.kind, "Dialogue") {
            continue;
        }
        let dialogue = ItemView {
            section: events,
            values: &item.values,
        };
        let style_name = dialogue.string("Style")?;
        let _ = dialogue.integer("Layer")?;
        let _ = dialogue.timestamp("Start")?;
        let _ = dialogue.timestamp("End")?;
        let _ = dialogue.string("Effect")?;
        let _ = dialogue.string("Text")?;
        let style_idx = doc
            .style_index(style_name)
            .ok_or_else(|| "A Line refers to a style which doesn't exist.".to_string())?;
        let options_idx = doc.style_options_index(style_name);
        for line in parse_line(&doc, &dialogue, style_idx, options_idx)? {
            for karaoke in expand_line_for_karaoke(&doc, line)? {
                for frame in animator_expand(&doc, karaoke)? {
                    doc.lines.push(frame);
                }
            }
        }
    }

    emulate_karaoke_for_simultaneous_lines(&mut doc)?;
    for line in &mut doc.lines {
        line.normalize_alpha();
    }
    Ok(doc)
}
