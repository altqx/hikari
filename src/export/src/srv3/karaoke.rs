// Ported from YTSubConverter 1.6.5, Copyright (c) 2018 arcusmaximus, MIT licence (see THIRDPARTY).

use std::collections::BTreeMap;

use super::ass::{AssDocument, cursor_sections};
use super::model::{
    Animation, AnimationData, AnimationKind, CharacterRange, Line, RubyPart, ShadowType,
    add_milliseconds, end_time_to_frame, frame_to_end_time, frame_to_start_time,
    round_time_to_frame_center, section_at_mut, start_time_to_frame, total_milliseconds,
};
use super::net::{Color, ConvResult, Ticks, U16};

const ZWSP: [u16; 1] = [0x200B];

#[derive(Clone, Debug)]
pub enum KaraokeType {
    Simple,
    Fade,
    Glitch,
    Cursor {
        cursors: Vec<U16>,
        interval_ms: i32,
        before_singing: bool,
    },
}

impl KaraokeType {
    pub fn is_plain_simple(&self) -> bool {
        matches!(self, Self::Simple)
    }

    pub fn cursor(cursors: Vec<U16>, interval: Ticks, before_singing: bool) -> Self {
        Self::Cursor {
            cursors,
            interval_ms: total_milliseconds(interval),
            before_singing,
        }
    }
}

struct KaraokeStepContext<'a> {
    document: &'a AssDocument,
    original_line: &'a Line,
    active_sections_per_step: &'a [(Ticks, i32)],
    step_line: Line,
    step_index: usize,
    num_active_sections: i32,
    singing_begin: usize,
    singing_end: usize,
}

fn sing(ctx: &mut KaraokeStepContext<'_>) {
    for i in ctx.singing_begin..ctx.singing_end {
        let s = &mut ctx.step_line.sections[i];
        if !s.current_word_fore_color.is_empty() {
            s.fore_color = s.current_word_fore_color;
            s.animations.remove_kind(AnimationKind::ForeColor);
        }
        if !s.current_word_shadow_color.is_empty() {
            for shadow_type in s.shadow_colors.keys() {
                s.shadow_colors
                    .set(shadow_type, s.current_word_shadow_color);
                s.animations.remove_if(|a| {
                    matches!(
                        a.data,
                        AnimationData::Colour {
                            kind: AnimationKind::ShadowColor,
                            shadow_type: st,
                            ..
                        } if st == shadow_type
                    )
                });
            }
        }
        if !s.current_word_outline_color.is_empty() && s.shadow_colors.contains(ShadowType::Glow) {
            s.shadow_colors
                .set(ShadowType::Glow, s.current_word_outline_color);
            s.animations.remove_if(|a| {
                matches!(
                    a.data,
                    AnimationData::Colour {
                        kind: AnimationKind::ShadowColor,
                        shadow_type: ShadowType::Glow,
                        ..
                    }
                )
            });
        }
    }
}

fn colour_anim(
    kind: AnimationKind,
    start: Ticks,
    from: Color,
    end: Ticks,
    to: Color,
    shadow: ShadowType,
) -> Animation {
    Animation::colour(kind, start, from, end, to, 1.0, shadow)
}

fn fade_in(ctx: &mut KaraokeStepContext<'_>) -> ConvResult<()> {
    let step_start = ctx.step_line.start;
    let fade_end = add_milliseconds(step_start, 500.0).min(ctx.step_line.end);
    for i in ctx.singing_begin..ctx.singing_end {
        let s = &mut ctx.step_line.sections[i];
        if s.current_word_fore_color.is_empty() {
            if s.fore_color != s.secondary_color {
                s.animations.add(colour_anim(
                    AnimationKind::ForeColor,
                    step_start,
                    s.secondary_color,
                    fade_end,
                    s.fore_color,
                    ShadowType::Glow,
                ));
            }
        } else if s.current_word_fore_color != s.secondary_color {
            s.animations.add(colour_anim(
                AnimationKind::ForeColor,
                step_start,
                s.secondary_color,
                fade_end,
                s.current_word_fore_color,
                ShadowType::Glow,
            ));
        }
        if !s.current_word_shadow_color.is_empty() {
            for (shadow_type, colour) in s.shadow_colors.entries() {
                if s.current_word_shadow_color != colour {
                    s.animations.add(colour_anim(
                        AnimationKind::ShadowColor,
                        step_start,
                        colour,
                        fade_end,
                        s.current_word_shadow_color,
                        shadow_type,
                    ));
                }
            }
        }
        if !s.current_word_outline_color.is_empty()
            && s.current_word_outline_color != s.shadow_colors.get_or_default(ShadowType::Glow)
        {
            let glow = *s.shadow_colors.at(ShadowType::Glow)?;
            s.animations.add(colour_anim(
                AnimationKind::ShadowColor,
                step_start,
                glow,
                fade_end,
                s.current_word_outline_color,
                ShadowType::Glow,
            ));
        }
    }
    Ok(())
}

fn fade_out(ctx: &mut KaraokeStepContext<'_>) -> ConvResult<()> {
    let steps = ctx.active_sections_per_step;
    let mut first = 0usize;
    for prev in 0..ctx.step_index {
        let fade_start = ctx.original_line.start + steps[prev + 1].0;
        let fade_end = add_milliseconds(fade_start, 1000.0);
        let last = steps[prev].1 - 1;
        let mut idx = first as i32;
        while idx <= last {
            let s = section_at_mut(&mut ctx.step_line, idx as usize)?;
            if !s.current_word_fore_color.is_empty() && s.current_word_fore_color != s.fore_color {
                s.animations.add(colour_anim(
                    AnimationKind::ForeColor,
                    fade_start,
                    s.current_word_fore_color,
                    fade_end,
                    s.fore_color,
                    ShadowType::Glow,
                ));
            }
            if !s.current_word_shadow_color.is_empty() {
                for (shadow_type, colour) in s.shadow_colors.entries() {
                    if s.current_word_shadow_color != colour {
                        s.animations.add(colour_anim(
                            AnimationKind::ShadowColor,
                            fade_start,
                            s.current_word_shadow_color,
                            fade_end,
                            colour,
                            shadow_type,
                        ));
                    }
                }
            }
            if !s.current_word_outline_color.is_empty()
                && s.current_word_outline_color != s.shadow_colors.get_or_default(ShadowType::Glow)
            {
                let glow = *s.shadow_colors.at(ShadowType::Glow)?;
                s.animations.add(colour_anim(
                    AnimationKind::ShadowColor,
                    fade_start,
                    s.current_word_outline_color,
                    fade_end,
                    glow,
                    ShadowType::Glow,
                ));
            }
            idx += 1;
        }
        first = (last + 1) as usize;
    }
    Ok(())
}

fn ranges_for(c: u16) -> Vec<CharacterRange> {
    const LANGUAGES: &[&[CharacterRange]] = &[
        &[
            CharacterRange {
                start: b'A' as u16,
                end: b'Z' as u16,
            },
            CharacterRange {
                start: b'a' as u16,
                end: b'z' as u16,
            },
        ],
        &[
            CharacterRange {
                start: 0x4E00,
                end: 0x9FCC,
            },
            CharacterRange {
                start: 0x3400,
                end: 0x4DB6,
            },
            CharacterRange {
                start: 0xF900,
                end: 0xFA6B,
            },
        ],
        &[CharacterRange {
            start: 0x3041,
            end: 0x3097,
        }],
        &[CharacterRange {
            start: 0x30A0,
            end: 0x3100,
        }],
        &[CharacterRange {
            start: 0xAC00,
            end: 0xD7A4,
        }],
    ];
    for ranges in LANGUAGES {
        if ranges.iter().any(|r| r.contains(c)) {
            return ranges.to_vec();
        }
    }
    vec![
        CharacterRange {
            start: 0x2300,
            end: 0x231A,
        },
        CharacterRange {
            start: 0x231C,
            end: 0x23E1,
        },
    ]
}

fn apply_karaoke_type(
    kind: &KaraokeType,
    mut ctx: KaraokeStepContext<'_>,
) -> ConvResult<Vec<Line>> {
    match kind {
        KaraokeType::Simple => {
            sing(&mut ctx);
            Ok(vec![ctx.step_line])
        }
        KaraokeType::Fade => {
            fade_in(&mut ctx)?;
            fade_out(&mut ctx)?;
            Ok(vec![ctx.step_line])
        }
        KaraokeType::Glitch => {
            let mut singing = None;
            for (i, sec) in ctx
                .step_line
                .sections
                .iter()
                .enumerate()
                .take(ctx.singing_end)
                .skip(ctx.singing_begin)
            {
                let rp = sec.ruby_part;
                if rp == RubyPart::None || rp == RubyPart::Base {
                    singing = Some(i);
                }
            }
            let Some(singing_idx) = singing else {
                return Ok(vec![ctx.step_line]);
            };
            if ctx.step_line.sections[singing_idx].text.is_empty() {
                return Ok(vec![ctx.step_line]);
            }
            sing(&mut ctx);
            let step_start = ctx.step_line.start;
            let glitch_end = frame_to_end_time(start_time_to_frame(step_start) + 1);
            let s = &mut ctx.step_line.sections[singing_idx];
            let ranges = ranges_for(s.text[0]);
            s.animations
                .add(Animation::glitching_char(step_start, glitch_end, ranges));
            Ok(vec![ctx.step_line])
        }
        KaraokeType::Cursor {
            cursors,
            interval_ms,
            before_singing,
        } => {
            sing(&mut ctx);
            if *interval_ms == 0 {
                return Err("Attempted to divide by zero.".to_string());
            }
            let original_start = ctx.original_line.start;
            let start_idx = total_milliseconds(ctx.step_line.start - original_start) / *interval_ms;
            let end_idx = total_milliseconds(ctx.step_line.end - original_start) / *interval_ms;
            let mut out = Vec::new();
            for c in start_idx..=end_idx {
                let mut line = ctx.step_line.clone();
                if c > start_idx {
                    line.start = round_time_to_frame_center(add_milliseconds(
                        original_start,
                        c.wrapping_mul(*interval_ms) as f64,
                    ));
                }
                if c < end_idx {
                    line.end = round_time_to_frame_center(add_milliseconds(
                        original_start,
                        c.wrapping_add(1).wrapping_mul(*interval_ms) as f64,
                    ));
                }
                if line.start == line.end {
                    continue;
                }
                let singing_count = (ctx.singing_end - ctx.singing_begin) as i32;
                let cursor_idx = if *before_singing {
                    ctx.num_active_sections - singing_count
                } else {
                    ctx.num_active_sections
                };
                let init_idx = (cursor_idx - 1).max(0) as usize;
                let initial = section_at_mut(&mut line, init_idx)?.clone();
                let cursor_text = &cursors[(c as usize) % cursors.len()];
                let cursor = cursor_sections(ctx.document, &initial, cursor_text)?;
                if cursor_idx < 0 || (cursor_idx as usize) > line.sections.len() {
                    return Err("Index must be within the bounds of the List.".to_string());
                }
                let pos = cursor_idx as usize;
                line.sections.splice(pos..pos, cursor);
                out.push(line);
            }
            Ok(out)
        }
    }
}

fn karaoke_steps(line: &Line) -> Vec<(Ticks, i32)> {
    let mut steps: BTreeMap<Ticks, i32> = BTreeMap::new();
    let mut offset: Ticks = 0;
    let mut active = 0i32;
    for s in &line.sections {
        active += 1;
        if s.duration > 0 {
            steps.insert(offset, active);
            offset += s.duration;
        } else {
            let previous = steps.keys().next_back().copied().unwrap_or(0);
            steps.insert(previous, active);
        }
    }
    steps.into_iter().collect()
}

fn karaoke_step_lines(
    doc: &AssDocument,
    original: &Line,
    steps: &[(Ticks, i32)],
    idx: usize,
) -> ConvResult<Vec<Line>> {
    let (offset, active) = steps[idx];
    let start = round_time_to_frame_center(original.start + offset);
    if start >= original.end {
        return Ok(Vec::new());
    }
    let mut end = original.end;
    if idx + 1 < steps.len() {
        end = round_time_to_frame_center(original.start + steps[idx + 1].0);
        if end > original.end {
            end = original.end;
        }
    }

    let mut step = original.clone();
    step.start = start;
    step.end = end;
    for (i, s) in step.sections.iter_mut().enumerate() {
        s.duration = 0;
        s.start_offset = 0;
        if (i as i32) < active {
            s.animations.remove_kind(AnimationKind::SecondaryColor);
            continue;
        }
        s.fore_color = s.secondary_color;
        s.animations.remove_kind(AnimationKind::ForeColor);
        let mut secondary = Vec::new();
        let mut kept = Vec::with_capacity(s.animations.items.len());
        for a in s.animations.items.drain(..) {
            if a.kind() == AnimationKind::SecondaryColor {
                secondary.push(a);
            } else {
                kept.push(a);
            }
        }
        s.animations.items = kept;
        for a in secondary {
            if let AnimationData::Colour {
                start_color,
                end_color,
                ..
            } = a.data
            {
                s.animations.add(Animation::colour(
                    AnimationKind::ForeColor,
                    a.start_time,
                    start_color,
                    a.end_time,
                    end_color,
                    a.acceleration,
                    ShadowType::Glow,
                ));
            }
        }
        if s.fore_color.a() == 0 && !s.animations.has_kind(AnimationKind::ForeColor) {
            s.fore_color = Color::from_argb_u32(0);
            s.back_color = Color::from_argb_u32(0);
            s.shadow_colors.clear();
        }
    }

    let count = step.sections.len();
    let previous_active = if idx > 0 { steps[idx - 1].1 } else { 0 };
    let singing_begin = (previous_active as usize).min(count);
    let singing_end = (singing_begin + (active - previous_active).max(0) as usize).min(count);
    let kind = step.karaoke_type.clone();
    let ctx = KaraokeStepContext {
        document: doc,
        original_line: original,
        active_sections_per_step: steps,
        step_line: step,
        step_index: idx,
        num_active_sections: active,
        singing_begin,
        singing_end,
    };
    apply_karaoke_type(&kind, ctx)
}

pub fn emulated_karaoke_lines(doc: &AssDocument, line: &Line) -> ConvResult<Vec<Line>> {
    let steps = karaoke_steps(line);
    let mut out = Vec::new();
    for i in 0..steps.len() {
        for mut step in karaoke_step_lines(doc, line, &steps, i)? {
            step.sections.retain(|s| s.text.as_slice() != ZWSP);
            out.push(step);
        }
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct TimeRange {
    start: Ticks,
    end: Ticks,
}

impl TimeRange {
    fn contains(self, t: Ticks) -> bool {
        t >= self.start && t < self.end
    }

    fn overlaps(self, o: TimeRange) -> bool {
        self.start < o.end && self.end > o.start
    }
}

struct AnimAt {
    animation: Animation,
    section: Option<usize>,
}

fn reset_text(frame: &mut Line, original: &Line) -> ConvResult<()> {
    for (i, sec) in frame.sections.iter_mut().enumerate() {
        let orig = original.sections.get(i).ok_or_else(|| {
            "Index was out of range. Must be non-negative and less than the size of the collection."
                .to_string()
        })?;
        sec.text = orig.text.clone();
    }
    Ok(())
}

fn animations_of(line: &Line) -> Vec<AnimAt> {
    let mut out = Vec::new();
    for a in &line.animations.items {
        if a.kind() == AnimationKind::Move {
            out.push(AnimAt {
                animation: a.clone(),
                section: None,
            });
        }
    }
    for a in &line.animations.items {
        if a.kind() != AnimationKind::Move {
            out.push(AnimAt {
                animation: a.clone(),
                section: None,
            });
        }
    }
    for (i, sec) in line.sections.iter().enumerate() {
        for a in &sec.animations.items {
            out.push(AnimAt {
                animation: a.clone(),
                section: Some(i),
            });
        }
    }
    out
}

fn clusters(line: &Line, anims: &[AnimAt]) -> Vec<(TimeRange, Vec<usize>)> {
    let mut ranges: Vec<TimeRange> = Vec::new();
    for a in anims {
        let mut range = TimeRange {
            start: a.animation.start_time,
            end: a.animation.end_time,
        };
        for i in (0..ranges.len()).rev() {
            if ranges[i].overlaps(range) {
                range.start = range.start.min(ranges[i].start);
                range.end = range.end.max(ranges[i].end);
                ranges.remove(i);
            }
        }
        ranges.push(range);
    }

    let line_range = TimeRange {
        start: line.start,
        end: line.end,
    };
    let mut out: Vec<(TimeRange, Vec<usize>)> = Vec::new();
    for mut range in ranges {
        if !range.overlaps(line_range) {
            continue;
        }
        let members: Vec<usize> = anims
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                range.contains(a.animation.start_time)
                    && a.animation.end_time > a.animation.start_time
            })
            .map(|(idx, _)| idx)
            .collect();
        range.start = round_time_to_frame_center(range.start.max(line_range.start));
        range.end = round_time_to_frame_center(range.end.min(line_range.end));
        let pos = out.partition_point(|(entry, _)| entry.start < range.start);
        if pos == out.len() || out[pos].0.start != range.start {
            out.insert(pos, (range, Vec::new()));
        }
        out[pos].1.extend(members);
    }
    out
}

fn initial_line(original: &Line, anims: &mut [AnimAt]) -> ConvResult<Line> {
    let mut line = original.clone();
    line.start = round_time_to_frame_center(line.start);
    let mut ended: Vec<usize> = anims
        .iter()
        .enumerate()
        .filter(|(_, a)| a.animation.end_time < original.start)
        .map(|(i, _)| i)
        .collect();
    ended.sort_by_key(|&i| anims[i].animation.end_time);
    for idx in ended {
        let sec = anims[idx].section;
        anims[idx].animation.apply(&mut line, sec, 1.0)?;
    }
    let mut future: Vec<usize> = anims
        .iter()
        .enumerate()
        .filter(|(_, a)| a.animation.affects_past() && a.animation.start_time >= original.start)
        .map(|(i, _)| i)
        .collect();
    future.sort_by_key(|&i| std::cmp::Reverse(anims[i].animation.start_time));
    for idx in future {
        let sec = anims[idx].section;
        anims[idx].animation.apply(&mut line, sec, 0.0)?;
    }
    Ok(line)
}

fn post_cluster_line(
    original: &Line,
    last: &Line,
    start: Ticks,
    end: Ticks,
    mut member_indices: Vec<usize>,
    anims: &mut [AnimAt],
) -> ConvResult<Line> {
    let mut line = last.clone();
    line.start = start;
    line.end = end;
    member_indices.sort_by_key(|&i| anims[i].animation.end_time);
    for idx in member_indices {
        if anims[idx].animation.affects_text() {
            reset_text(&mut line, original)?;
        }
        let sec = anims[idx].section;
        anims[idx].animation.apply(&mut line, sec, 1.0)?;
    }
    Ok(line)
}

pub fn animator_expand(doc: &AssDocument, original: Line) -> ConvResult<Vec<Line>> {
    let mut anims = animations_of(&original);
    if anims.is_empty() {
        return Ok(vec![original]);
    }

    let anim_clusters = clusters(&original, &anims);
    let initial = initial_line(&original, &mut anims)?;
    let mut out: Vec<Line> = Vec::new();
    let mut last_unpushed = Some(initial.clone());
    if anim_clusters.is_empty() || anim_clusters[0].0.start > initial.start {
        out.push(initial);
        last_unpushed = None;
    }

    const STEP: i64 = 2;
    const MAX_ANIMATION_FRAMES: usize = 50_000;
    for (i, (range, members)) in anim_clusters.iter().enumerate() {
        let base = out
            .last()
            .cloned()
            .unwrap_or_else(|| last_unpushed.clone().unwrap());
        let start_frame = i64::from(start_time_to_frame(range.start));
        let end_frame = i64::from(end_time_to_frame(range.end));
        let span = end_frame
            .checked_add(1)
            .and_then(|v| v.checked_sub(start_frame))
            .ok_or_else(|| "Animation frame range overflow.".to_string())?;
        let sub_step = span % STEP;
        let last_iteration = end_frame
            .checked_add(1)
            .and_then(|v| v.checked_sub(sub_step))
            .and_then(|v| v.checked_sub(STEP))
            .ok_or_else(|| "Animation frame range overflow.".to_string())?;
        if last_iteration >= start_frame {
            let steps = (last_iteration - start_frame) / STEP;
            let frames_to_emit = usize::try_from(steps)
                .ok()
                .and_then(|n| n.checked_add(1))
                .ok_or_else(|| "Animation exceeds maximum frame count.".to_string())?;
            if out.len().saturating_add(frames_to_emit) > MAX_ANIMATION_FRAMES {
                return Err("Animation exceeds maximum frame count.".to_string());
            }
        }
        let need_text_reset = members
            .iter()
            .any(|&idx| anims[idx].animation.affects_text());
        let mut frame_line = base.clone();
        let mut base_position = base
            .position
            .unwrap_or_else(|| doc.default_position(base.anchor_point));
        let mut frame = start_frame;
        while frame <= last_iteration {
            if out.len() >= MAX_ANIMATION_FRAMES {
                return Err("Animation exceeds maximum frame count.".to_string());
            }
            let frame_i32 =
                i32::try_from(frame).map_err(|_| "Animation frame range overflow.".to_string())?;
            let end_step_i32 = frame
                .checked_add(STEP - 1)
                .and_then(|v| i32::try_from(v).ok())
                .ok_or_else(|| "Animation frame range overflow.".to_string())?;
            let mut next_frame = frame_line.clone();
            next_frame.start = frame_to_start_time(frame_i32);
            next_frame.end = if frame < last_iteration {
                frame_to_end_time(end_step_i32)
            } else {
                range.end
            };
            next_frame.position = Some(base_position);
            if need_text_reset {
                reset_text(&mut next_frame, &base)?;
            }
            let interp_frame = (frame as f32) + ((STEP - 1) as f32) / 2.0;
            for &idx in members {
                let anim_start = i64::from(start_time_to_frame(anims[idx].animation.start_time));
                let anim_end = i64::from(end_time_to_frame(anims[idx].animation.end_time));
                let sec = anims[idx].section;
                if interp_frame >= (anim_start as f32) && interp_frame < (anim_end as f32) {
                    let t = (interp_frame - (anim_start as f32)) / ((anim_end - anim_start) as f32);
                    anims[idx].animation.apply(&mut next_frame, sec, t)?;
                } else if interp_frame >= (anim_end as f32)
                    && interp_frame < ((anim_end + STEP) as f32)
                {
                    anims[idx].animation.apply(&mut next_frame, sec, 1.0)?;
                    if anims[idx].animation.kind() == AnimationKind::Move
                        && let Some(pos) = next_frame.position
                    {
                        base_position = pos;
                    }
                }
            }
            if let Some(prev) = out.last_mut() {
                prev.end = next_frame.start;
            }
            frame_line = next_frame.clone();
            out.push(next_frame);
            last_unpushed = None;
            frame = frame
                .checked_add(STEP)
                .ok_or_else(|| "Animation frame range overflow.".to_string())?;
        }

        let inter_start = range.end;
        let inter_end = if i + 1 < anim_clusters.len() {
            anim_clusters[i + 1].0.start
        } else {
            original.end
        };
        if inter_end > inter_start {
            let prev = out
                .last()
                .unwrap_or_else(|| last_unpushed.as_ref().unwrap());
            let post = post_cluster_line(
                &original,
                prev,
                inter_start,
                inter_end,
                members.clone(),
                &mut anims,
            )?;
            out.push(post);
            last_unpushed = None;
        }
    }
    if let Some(last) = out.last_mut() {
        last.end = original.end;
    }
    Ok(out)
}
