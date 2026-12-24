use crate::fields::{field, read, source_alone};
use crate::{Inputs, Made, generated_line};
use hikari_document::{DocumentSession, DocumentTime, Selection};
use hikari_grid_core::{FrameAnimations, LegacyTimebase, split_into_frames};
use hikari_hss::{EffectBlock, ExtraItem, GeneratorContext, GeneratorFailure, HssBlock, MadePlace};
use hikari_motion_data::FrameTimes;

const ANIMATIONS: &str = "animations";
const MOST_FRAMES: i64 = 20_000;

/// The fields of a `frames` block, without its source.
pub fn frames_items(animations: FrameAnimations) -> Vec<ExtraItem> {
    let value = match animations {
        FrameAnimations::Keep => "keep",
        FrameAnimations::Bake => "bake",
    };
    vec![field(ANIMATIONS, value.to_owned())]
}

/// What a `frames` block does with `\t`, `\move` and `\fad`.
pub fn frames_animations(items: &[ExtraItem]) -> Result<FrameAnimations, GeneratorFailure> {
    let animations = read(items, ANIMATIONS, |value| match value {
        "keep" => Some(FrameAnimations::Keep),
        "bake" => Some(FrameAnimations::Bake),
        _ => None,
    })?;
    animations.ok_or_else(|| GeneratorFailure::Field(ANIMATIONS.to_owned()))
}

/// The frame times around a Line, as the frame tools take them. `None` when it has too many
/// frames, or ends later than those tools can count.
fn timebase(times: &FrameTimes, start_ms: i64, end_ms: i64) -> Option<LegacyTimebase> {
    if i32::try_from(end_ms).is_err() {
        return None;
    }
    let first = times.frame_from_ms(start_ms.max(0));
    let last = times.frame_from_ms(end_ms.max(0));
    if last - first > MOST_FRAMES {
        return None;
    }
    let around = (first.min(last) - 2).max(0)..=last + 2;
    let starts = around.map(|frame| times.start_of(frame).clamp(0, i64::from(i32::MAX)) as i32);
    Some(LegacyTimebase::new(starts.collect(), times.fps()))
}

pub(crate) fn lines(
    effect: &EffectBlock,
    source: &HssBlock,
    ctx: &GeneratorContext<'_>,
    inputs: &Inputs,
) -> Made {
    let animations = frames_animations(&effect.items)?;
    let times = inputs
        .frame_times
        .as_ref()
        .ok_or(GeneratorFailure::NoFrameTimes)?;
    let mut session = DocumentSession::new(source_alone(source, ctx)?, false);
    let line = session.document().lines().next().cloned();
    let line = line.ok_or_else(|| GeneratorFailure::Field("source".to_owned()))?;
    let ms_of = |time: DocumentTime| time.microseconds() / 1000;
    let timebase = timebase(times, ms_of(line.start.value), ms_of(line.end.value))
        .ok_or(GeneratorFailure::Tool("hss-failure-too-many-frames"))?;
    session.set_selection(Selection::single(line.id));
    split_into_frames(&mut session, &timebase, animations, None)
        .map_err(|_| GeneratorFailure::Field("source".to_owned()))?;
    let from_start = |time: i64| time - line.start.value.microseconds();
    let made = session.document().lines().map(|made| {
        let (start, end) = (made.start.value, made.end.value);
        let (start, end) = (start.microseconds(), end.microseconds());
        let place = MadePlace::new(effect.id.clone());
        generated_line(made).at(place.stretch("time", from_start(start), from_start(end)))
    });
    Ok(Some(made.collect()))
}
