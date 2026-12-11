// Ported from YTSubConverter 1.6.5, Copyright (c) 2018 arcusmaximus, MIT licence (see THIRDPARTY).

use super::karaoke::KaraokeType;
use super::net::{
    Color, ConvResult, NetDict, NetRandom, PointF, TICKS_PER_MS, Ticks, U16, change_alpha,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnchorPoint {
    TopLeft = 0,
    TopCenter = 1,
    TopRight = 2,
    MiddleLeft = 3,
    Center = 4,
    MiddleRight = 5,
    BottomLeft = 6,
    BottomCenter = 7,
    BottomRight = 8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShadowType {
    Glow,
    Bevel,
    HardShadow,
    SoftShadow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetType {
    Regular,
    Subscript,
    Superscript,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RubyPart {
    None,
    Base,
    Parenthesis,
    TextBefore,
    TextAfter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HorizontalTextDirection {
    LeftToRight,
    RightToLeft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalTextType {
    None,
    Positioned,
    Rotated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMergeType {
    MoveNew,
    MoveExisting,
}

pub fn is_left_aligned(p: AnchorPoint) -> bool {
    matches!(
        p,
        AnchorPoint::TopLeft | AnchorPoint::MiddleLeft | AnchorPoint::BottomLeft
    )
}

pub fn is_center_aligned(p: AnchorPoint) -> bool {
    matches!(
        p,
        AnchorPoint::TopCenter | AnchorPoint::Center | AnchorPoint::BottomCenter
    )
}

pub fn is_bottom_aligned(p: AnchorPoint) -> bool {
    matches!(
        p,
        AnchorPoint::BottomLeft | AnchorPoint::BottomCenter | AnchorPoint::BottomRight
    )
}

pub const TIME_BASE: Ticks = 0;
const FRAME_MS: f64 = 33.36666666666667;

fn total_ms(span: Ticks) -> f64 {
    (span as f64) / (TICKS_PER_MS as f64)
}

fn frame_to_time(frame: i32) -> Ticks {
    if frame == 0 {
        return TIME_BASE;
    }
    let ms = ((frame as f64) * FRAME_MS) as i32;
    TIME_BASE + (ms as Ticks) * TICKS_PER_MS
}

pub fn total_milliseconds(span: Ticks) -> i32 {
    total_ms(span) as i32
}

pub fn add_milliseconds(time: Ticks, ms: f64) -> Ticks {
    let integral = ms.trunc();
    let fraction = ms - integral;
    time + (integral as Ticks) * TICKS_PER_MS + (fraction * (TICKS_PER_MS as f64)) as Ticks
}

pub fn end_time_to_frame(time: Ticks) -> i32 {
    ((total_ms(time - TIME_BASE) + 1.0) / FRAME_MS) as i32
}

pub fn start_time_to_frame(time: Ticks) -> i32 {
    if time <= TIME_BASE {
        return 0;
    }
    end_time_to_frame(time) + 1
}

pub fn frame_to_start_time(frame: i32) -> Ticks {
    if frame <= 0 {
        return TIME_BASE;
    }
    add_milliseconds(frame_to_time(frame), -16.0)
}

pub fn frame_to_end_time(frame: i32) -> Ticks {
    add_milliseconds(frame_to_time(frame), 16.0)
}

pub fn round_time_to_frame_center(time: Ticks) -> Ticks {
    if time <= TIME_BASE {
        return TIME_BASE;
    }
    frame_to_start_time(start_time_to_frame(time))
}

#[derive(Clone, Copy, Debug)]
pub struct CharacterRange {
    pub start: u16,
    pub end: u16,
}

impl CharacterRange {
    pub fn contains(self, c: u16) -> bool {
        c >= self.start && c < self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationKind {
    ForeColor,
    BackColor,
    SecondaryColor,
    ShadowColor,
    Fade,
    Move,
    Scale,
    Shake,
    GlitchingChar,
}

impl AnimationKind {
    pub fn is_colour(self) -> bool {
        matches!(
            self,
            Self::ForeColor | Self::BackColor | Self::SecondaryColor | Self::ShadowColor
        )
    }
}

#[derive(Debug)]
pub struct Animation {
    pub start_time: Ticks,
    pub end_time: Ticks,
    pub acceleration: f32,
    pub data: AnimationData,
}

#[derive(Debug)]
pub enum AnimationData {
    Colour {
        kind: AnimationKind,
        start_color: Color,
        end_color: Color,
        shadow_type: ShadowType,
    },
    Fade {
        start_alpha: i32,
        end_alpha: i32,
    },
    Move {
        start_position: PointF,
        end_position: PointF,
    },
    Scale {
        start_scale: f32,
        end_scale: f32,
    },
    Shake {
        radius: PointF,
        random: NetRandom,
    },
    GlitchingChar {
        ranges: Vec<CharacterRange>,
        random: NetRandom,
    },
}

impl Clone for Animation {
    fn clone(&self) -> Self {
        let data = match &self.data {
            AnimationData::Colour {
                kind,
                start_color,
                end_color,
                shadow_type,
            } => AnimationData::Colour {
                kind: *kind,
                start_color: *start_color,
                end_color: *end_color,
                shadow_type: *shadow_type,
            },
            AnimationData::Fade {
                start_alpha,
                end_alpha,
            } => AnimationData::Fade {
                start_alpha: *start_alpha,
                end_alpha: *end_alpha,
            },
            AnimationData::Move {
                start_position,
                end_position,
            } => AnimationData::Move {
                start_position: *start_position,
                end_position: *end_position,
            },
            AnimationData::Scale {
                start_scale,
                end_scale,
            } => AnimationData::Scale {
                start_scale: *start_scale,
                end_scale: *end_scale,
            },
            AnimationData::Shake { radius, .. } => AnimationData::Shake {
                radius: *radius,
                random: NetRandom::new(total_milliseconds(self.start_time - TIME_BASE)),
            },
            AnimationData::GlitchingChar { ranges, .. } => AnimationData::GlitchingChar {
                ranges: ranges.clone(),
                random: NetRandom::new(total_milliseconds(self.start_time - TIME_BASE)),
            },
        };
        Self {
            start_time: self.start_time,
            end_time: self.end_time,
            acceleration: self.acceleration,
            data,
        }
    }
}

impl Animation {
    pub fn colour(
        kind: AnimationKind,
        start_time: Ticks,
        start_color: Color,
        end_time: Ticks,
        end_color: Color,
        acceleration: f32,
        shadow_type: ShadowType,
    ) -> Self {
        Self {
            start_time,
            end_time,
            acceleration,
            data: AnimationData::Colour {
                kind,
                start_color,
                end_color,
                shadow_type,
            },
        }
    }

    pub fn fade(start_time: Ticks, start_alpha: i32, end_time: Ticks, end_alpha: i32) -> Self {
        Self {
            start_time,
            end_time,
            acceleration: 1.0,
            data: AnimationData::Fade {
                start_alpha,
                end_alpha,
            },
        }
    }

    pub fn move_anim(
        start_time: Ticks,
        start_position: PointF,
        end_time: Ticks,
        end_position: PointF,
    ) -> Self {
        Self {
            start_time,
            end_time,
            acceleration: 1.0,
            data: AnimationData::Move {
                start_position,
                end_position,
            },
        }
    }

    pub fn scale(
        start_time: Ticks,
        start_scale: f32,
        end_time: Ticks,
        end_scale: f32,
        acceleration: f32,
    ) -> Self {
        Self {
            start_time,
            end_time,
            acceleration,
            data: AnimationData::Scale {
                start_scale,
                end_scale,
            },
        }
    }

    pub fn shake(start_time: Ticks, end_time: Ticks, radius: PointF) -> Self {
        Self {
            start_time,
            end_time,
            acceleration: 1.0,
            data: AnimationData::Shake {
                radius,
                random: NetRandom::new(total_milliseconds(start_time - TIME_BASE)),
            },
        }
    }

    pub fn glitching_char(start_time: Ticks, end_time: Ticks, ranges: Vec<CharacterRange>) -> Self {
        Self {
            start_time,
            end_time,
            acceleration: 1.0,
            data: AnimationData::GlitchingChar {
                ranges,
                random: NetRandom::new(total_milliseconds(start_time - TIME_BASE)),
            },
        }
    }

    pub fn kind(&self) -> AnimationKind {
        match self.data {
            AnimationData::Colour { kind, .. } => kind,
            AnimationData::Fade { .. } => AnimationKind::Fade,
            AnimationData::Move { .. } => AnimationKind::Move,
            AnimationData::Scale { .. } => AnimationKind::Scale,
            AnimationData::Shake { .. } => AnimationKind::Shake,
            AnimationData::GlitchingChar { .. } => AnimationKind::GlitchingChar,
        }
    }

    pub fn affects_past(&self) -> bool {
        matches!(
            self.data,
            AnimationData::Fade { .. } | AnimationData::Move { .. }
        )
    }

    pub fn affects_text(&self) -> bool {
        matches!(self.data, AnimationData::GlitchingChar { .. })
    }

    pub fn apply(&mut self, line: &mut Line, section_idx: Option<usize>, t: f32) -> ConvResult<()> {
        let accel = self.acceleration;
        let interp_i = |from: i32, to: i32| {
            from + (((to - from) as f64) * (t as f64).powf(accel as f64)) as i32
        };
        let interp_f =
            |from: f32, to: f32| from + (to - from) * ((t as f64).powf(accel as f64) as f32);
        match &mut self.data {
            AnimationData::Colour {
                kind,
                start_color,
                end_color,
                shadow_type,
            } => {
                let c = Color::from_argb(
                    interp_i(start_color.a(), end_color.a()),
                    interp_i(start_color.r(), end_color.r()),
                    interp_i(start_color.g(), end_color.g()),
                    interp_i(start_color.b(), end_color.b()),
                )?;
                let section = section_at_mut(line, section_idx.unwrap())?;
                match kind {
                    AnimationKind::ForeColor => section.fore_color = c,
                    AnimationKind::BackColor => section.back_color = c,
                    AnimationKind::SecondaryColor => section.secondary_color = c,
                    _ => section.shadow_colors.set(*shadow_type, c),
                }
            }
            AnimationData::Fade {
                start_alpha,
                end_alpha,
            } => {
                line.alpha = interp_i(*start_alpha, *end_alpha);
            }
            AnimationData::Move {
                start_position,
                end_position,
            } => {
                let x = interp_f(start_position.x, end_position.x);
                let y = interp_f(start_position.y, end_position.y);
                line.position = Some(PointF { x, y });
            }
            AnimationData::Scale {
                start_scale,
                end_scale,
            } => {
                let scale = interp_f(*start_scale, *end_scale);
                let section = section_at_mut(line, section_idx.unwrap())?;
                section.scale = scale;
            }
            AnimationData::Shake { radius, random } => {
                if t <= 0.0 || t >= 1.0 {
                    return Ok(());
                }
                let Some(pos) = line.position else {
                    return Ok(());
                };
                let x = pos.x + radius.x * ((random.next_double() as f32) * 2.0 - 1.0);
                let y = pos.y + radius.y * ((random.next_double() as f32) * 2.0 - 1.0);
                line.position = Some(PointF { x, y });
            }
            AnimationData::GlitchingChar { ranges, random } => {
                if !(t > 0.0 && t < 1.0) {
                    return Ok(());
                }
                let range = ranges[random.next(ranges.len() as i32) as usize];
                let ch = range.start + (random.next((range.end - range.start) as i32) as u16);
                let section = section_at_mut(line, section_idx.unwrap())?;
                section.text = vec![ch];
            }
        }
        Ok(())
    }
}

pub fn section_at_mut(line: &mut Line, idx: usize) -> ConvResult<&mut Section> {
    line.sections.get_mut(idx).ok_or_else(|| {
        "Index was out of range. Must be non-negative and less than the size of the collection."
            .to_string()
    })
}

#[derive(Clone, Debug, Default)]
pub struct Animations {
    pub items: Vec<Animation>,
}

impl Animations {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn add(&mut self, a: Animation) {
        self.items.push(a);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn remove_if(&mut self, mut pred: impl FnMut(&Animation) -> bool) {
        self.items.retain(|a| !pred(a));
    }

    pub fn remove_kind(&mut self, kind: AnimationKind) {
        self.remove_if(|a| a.kind() == kind);
    }

    pub fn has_kind(&self, kind: AnimationKind) -> bool {
        self.items.iter().any(|a| a.kind() == kind)
    }
}

#[derive(Clone, Debug)]
pub struct Section {
    pub text: U16,
    pub font: Option<U16>,
    pub scale: f32,
    pub offset: OffsetType,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub fore_color: Color,
    pub back_color: Color,
    pub shadow_colors: NetDict<ShadowType, Color>,
    pub ruby_part: RubyPart,
    pub packed: bool,
    pub start_offset: Ticks,

    pub secondary_color: Color,
    pub blur: f32,
    pub current_word_fore_color: Color,
    pub current_word_outline_color: Color,
    pub current_word_shadow_color: Color,
    pub duration: Ticks,
    pub animations: Animations,
}

impl Default for Section {
    fn default() -> Self {
        Self {
            text: Vec::new(),
            font: None,
            scale: 1.0,
            offset: OffsetType::Regular,
            bold: false,
            italic: false,
            underline: false,
            fore_color: Color::empty(),
            back_color: Color::empty(),
            shadow_colors: NetDict::default(),
            ruby_part: RubyPart::None,
            packed: false,
            start_offset: 0,
            secondary_color: Color::empty(),
            blur: 0.0,
            current_word_fore_color: Color::empty(),
            current_word_outline_color: Color::empty(),
            current_word_shadow_color: Color::empty(),
            duration: 0,
            animations: Animations::default(),
        }
    }
}

impl Section {
    pub fn with_text(text: U16) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug)]
pub struct Line {
    pub start: Ticks,
    pub end: Ticks,
    pub sections: Vec<Section>,
    pub anchor_point: AnchorPoint,
    pub position: Option<PointF>,
    pub horizontal_text_direction: HorizontalTextDirection,
    pub vertical_text_type: VerticalTextType,
    pub android_dark_text_hack_allowed: bool,

    pub layer: i32,
    pub alpha: i32,
    pub animations: Animations,
    pub karaoke_type: KaraokeType,
}

impl Line {
    pub fn new(start: Ticks, end: Ticks) -> Self {
        Self {
            start,
            end,
            sections: Vec::new(),
            anchor_point: AnchorPoint::BottomCenter,
            position: None,
            horizontal_text_direction: HorizontalTextDirection::LeftToRight,
            vertical_text_type: VerticalTextType::None,
            android_dark_text_hack_allowed: true,
            layer: 0,
            alpha: 255,
            animations: Animations::default(),
            karaoke_type: KaraokeType::Simple,
        }
    }

    pub fn text(&self) -> U16 {
        let mut out = Vec::new();
        for s in &self.sections {
            out.extend_from_slice(&s.text);
        }
        out
    }

    pub fn normalize_alpha(&mut self) {
        if self.alpha == 255 {
            return;
        }
        let factor = (self.alpha as f32) / 255.0;
        let multiply = |c: Color| {
            if c.is_empty() {
                c
            } else {
                change_alpha(c, ((c.a() as f32) * factor) as i32)
            }
        };
        for section in &mut self.sections {
            section.fore_color = multiply(section.fore_color);
            section.back_color = multiply(section.back_color);
            for (shadow_type, colour) in section.shadow_colors.entries() {
                section.shadow_colors.set(shadow_type, multiply(colour));
            }
        }
        self.alpha = 255;
    }
}

#[derive(Clone, Debug)]
pub struct AssStyle {
    pub name: U16,
    pub font: U16,
    pub line_height: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub primary_color: Color,
    pub secondary_color: Color,
    pub outline_color: Color,
    pub outline_thickness: f32,
    pub outline_is_box: bool,
    pub shadow_color: Color,
    pub shadow_distance: f32,
    pub anchor_point: AnchorPoint,
}

impl AssStyle {
    pub fn has_outline(&self) -> bool {
        self.outline_thickness > 0.0
    }

    pub fn has_outline_box(&self) -> bool {
        self.has_outline() && self.outline_is_box
    }

    pub fn has_shadow(&self) -> bool {
        self.shadow_distance > 0.0
    }
}

#[derive(Clone, Debug, Default)]
pub struct AssStyleOptions {
    pub name: U16,
    pub shadow_types: Vec<ShadowType>,
    pub is_karaoke: bool,
    pub current_word_text_color: Color,
    pub current_word_outline_color: Color,
    pub current_word_shadow_color: Color,
}
