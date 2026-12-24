use crate::fields::{field, read, source_alone};
use crate::{Inputs, Made, generated_line};
use hikari_document::{DocumentSession, Selection};
use hikari_grid_core::{FrameAnimations, LegacyTimebase, split_into_frames};
use hikari_hss::{EffectBlock, ExtraItem, GeneratorContext, GeneratorFailure, HssBlock, MadePlace};
use hikari_motion_data::FrameTimes;

const ANIMATIONS: &str = "animations";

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

/// The frame times up to and past `end_ms`, as the frame tools take them.
fn timebase(times: &FrameTimes, end_ms: i64) -> LegacyTimebase {
    let last = times.frame_from_ms(end_ms.max(0)) + 2;
    let starts = (0..=last).map(|frame| times.start_of(frame).clamp(0, i64::from(i32::MAX)) as i32);
    LegacyTimebase::new(starts.collect(), times.fps())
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
    let end_ms = line.end.value.microseconds() / 1000;
    session.set_selection(Selection::single(line.id));
    split_into_frames(&mut session, &timebase(times, end_ms), animations, None)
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
