use crate::{Inputs, Made, generated_line, source_document};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, GeneratorContext, GeneratorFailure, HssBlock, HssId, MadePlace, MotionBlock,
    MotionFrame, parse_hss_number,
};
use hikari_motion_data::{FrameTimes, MotionFollow, MotionOptions, Track, follow_track, shift_at};
use hikari_subtitle::{DocumentTime, Line};
use std::borrow::Cow;

const VERSION: u32 = 1;
const NOT_COVERED: &str = "tracking-the-data-doesn-t-cover";
const SET_KEY: &str = "a-mo";

fn field(key: &str) -> GeneratorFailure {
    GeneratorFailure::Field(key.to_owned())
}

type Follows<'a> = [(&'static str, &'a mut bool); 7];

fn follows(follow: &mut MotionFollow) -> Follows<'_> {
    [
        ("x", &mut follow.x),
        ("y", &mut follow.y),
        ("scale", &mut follow.scale),
        ("rotation", &mut follow.rotation),
        ("rect-clips", &mut follow.rect_clips),
        ("vector-clips", &mut follow.vector_clips),
        ("rect-to-vector", &mut follow.rect_to_vector),
    ]
}

fn scale_tags(options: &mut MotionOptions) -> [(&'static str, &mut bool); 3] {
    [
        ("border", &mut options.border),
        ("shadow", &mut options.shadow),
        ("blur", &mut options.blur),
    ]
}

/// Turns on exactly the `known` names in `list`; a field left out keeps the defaults.
fn read_names<const N: usize>(
    key: &str,
    list: Option<&[String]>,
    known: [(&'static str, &mut bool); N],
) -> Result<(), GeneratorFailure> {
    let Some(list) = list else {
        return Ok(());
    };
    if list
        .iter()
        .any(|name| !known.iter().any(|(n, _)| n == name))
    {
        return Err(field(key));
    }
    for (name, on) in known {
        *on = list.iter().any(|listed| listed == name);
    }
    Ok(())
}

fn names<const N: usize>(known: [(&'static str, &mut bool); N]) -> Vec<String> {
    let on = known.into_iter().filter(|(_, on)| **on);
    on.map(|(name, _)| name.to_owned()).collect()
}

pub(crate) fn options_of(motion: &MotionBlock) -> Result<MotionOptions, GeneratorFailure> {
    let frames = i64::try_from(motion.track.len()).unwrap_or(i64::MAX);
    let reference = match motion.reference {
        0 => return Err(field("reference")),
        back @ ..0 => frames + 1 + back,
        ahead => ahead,
    };
    if !(1..=frames).contains(&reference) {
        return Err(field("reference"));
    }
    let mut options = MotionOptions {
        absolute: motion.absolute,
        origin: motion.origin,
        clips_only: motion.clips_only,
        linear: motion.linear,
        bake_transforms: !motion.keep_transforms,
        blur_scale: motion.blur_scale.unwrap_or(1.0),
        ..MotionOptions::default()
    };
    options.main.relative_frame = i32::try_from(reference).map_err(|_| field("reference"))?;
    let follow = motion.follow.as_deref();
    read_names("follow", follow, follows(&mut options.main))?;
    options.clip = options.main.clone();
    let clip_follow = motion.clip_follow.as_deref();
    read_names("clip-follow", clip_follow, follows(&mut options.clip))?;
    let scaled = motion.scale_tags.as_deref();
    read_names("scale-tags", scaled, scale_tags(&mut options))?;
    if !motion.clip_track.is_empty() {
        if motion.clip_track.len() != motion.track.len() {
            return Err(field("clip-track"));
        }
        options.clip_track = Some(track_of(motion, &motion.clip_track)?);
    }
    Ok(options)
}

pub(crate) fn track_of(
    motion: &MotionBlock,
    frames: &[MotionFrame],
) -> Result<Track, GeneratorFailure> {
    let (width, height) = motion.size.ok_or_else(|| field("size"))?;
    let side = |side: u32| match i32::try_from(side) {
        Ok(side @ 1..) => Ok(side),
        _ => Err(field("size")),
    };
    let series = |value: fn(&MotionFrame) -> f64| frames.iter().map(value).collect();
    Ok(Track {
        x: series(|f| f.x),
        y: series(|f| f.y),
        scale_x: series(|f| f.scale_x),
        scale_y: series(|f| f.scale_y),
        rotation: series(|f| f.rotation),
        fps: motion.fps.unwrap_or(0.0),
        width: side(width)?,
        height: side(height)?,
    })
}

pub(crate) fn frames_of(track: &Track) -> Vec<MotionFrame> {
    (0..track.x.len())
        .map(|i| MotionFrame {
            x: track.x[i],
            y: track.y[i],
            scale_x: track.scale_x[i],
            scale_y: track.scale_y[i],
            rotation: track.rotation[i],
        })
        .collect()
}

/// The block that makes the Lines Apply motion data makes of `sources` with `track` and `options`.
pub(crate) fn motion_block(
    id: HssId,
    sources: Vec<HssId>,
    first_frame: i64,
    playres: Option<(u32, u32)>,
    track: &Track,
    options: &MotionOptions,
) -> MotionBlock {
    let mut options = options.clone();
    let mut plain = MotionOptions::default();
    let follow = names(follows(&mut options.main));
    let clip_follow = names(follows(&mut options.clip));
    let scaled = names(scale_tags(&mut options));
    let clip_track = options.clip_track.as_ref().map(frames_of);
    let side = |side: i32| u32::try_from(side).unwrap_or(0);
    MotionBlock {
        id,
        sources,
        fps: Some(track.fps),
        size: Some((side(track.width), side(track.height))),
        frames: Some((first_frame, first_frame + i64::from(track.frames()) - 1)),
        reference: i64::from(options.main.relative_frame),
        frame_times: None,
        playres,
        clip_follow: (clip_track.is_some() && clip_follow != follow).then_some(clip_follow),
        follow: (follow != names(follows(&mut plain.main))).then_some(follow),
        absolute: options.absolute,
        origin: options.origin,
        clips_only: options.clips_only,
        linear: options.linear,
        keep_transforms: !options.bake_transforms,
        scale_tags: (scaled != names(scale_tags(&mut plain))).then_some(scaled),
        blur_scale: (options.blur_scale != plain.blur_scale).then_some(options.blur_scale),
        generator: Some(VERSION),
        track: frames_of(track),
        clip_track: clip_track.unwrap_or_default(),
        include_offset: DocumentTime::default(),
        meta: BlockMeta::edited_default(),
    }
}

/// Whether the block follows the frames of the open video and not a rate of its own.
pub(crate) fn takes_video_frame_times(motion: &MotionBlock) -> bool {
    matches!(
        motion.frame_times.as_deref(),
        None | Some("video" | "timecodes")
    )
}

pub(crate) fn frame_times(
    motion: &MotionBlock,
    inputs: &Inputs,
) -> Result<FrameTimes, GeneratorFailure> {
    if takes_video_frame_times(motion) {
        let of_video = inputs.frame_times.clone();
        return of_video.ok_or(GeneratorFailure::NoFrameTimes);
    }
    own_frame_times(motion)
}

fn own_frame_times(motion: &MotionBlock) -> Result<FrameTimes, GeneratorFailure> {
    let fixed = motion.frame_times.as_deref().unwrap_or_default();
    fixed
        .strip_prefix("fps ")
        .and_then(parse_hss_number)
        .and_then(FrameTimes::from_fps)
        .ok_or_else(|| field("frame-times"))
}

fn set_name(seed: u64) -> String {
    let [high, low] = [seed, seed.rotate_left(32) ^ 0x9E37_79B9_7F4A_7C15];
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        high >> 32,
        (high >> 16) & 0xffff,
        high & 0xfff,
        low >> 52,
        low & 0xffff_ffff_ffff
    )
}

/// Whether the track has a place for every frame of `line`. `None` when only the video could tell.
pub(crate) fn covers(
    motion: &MotionBlock,
    document: &SubtitleDocument,
    line: &Line,
    inputs: &Inputs,
) -> Option<bool> {
    let times = frame_times(motion, inputs).ok()?;
    let (first, _) = motion.frames?;
    let track = track_of(motion, &motion.track).ok()?;
    let options = options_of(motion).ok()?;
    Some(follow_track(document, line, first, &times, &track, &options, "").is_some())
}

/// How far the block moves `line` at `ms` of a video with `video` times, in script pixels.
pub(crate) fn shift(
    motion: &MotionBlock,
    document: &SubtitleDocument,
    line: &Line,
    video: &FrameTimes,
    ms: i64,
) -> Option<[f64; 2]> {
    let times = match takes_video_frame_times(motion) {
        true => Cow::Borrowed(video),
        false => Cow::Owned(own_frame_times(motion).ok()?),
    };
    let (first, _) = motion.frames?;
    let track = track_of(motion, &motion.track).ok()?;
    let options = options_of(motion).ok()?;
    shift_at(document, line, first, &times, &track, &options, ms)
}

fn moved(time: DocumentTime, by: i64) -> DocumentTime {
    DocumentTime::from_microseconds(time.microseconds().saturating_add(by).max(0))
}

/// The Lines are made at the times of the block's own file, where its frames count, and an include's offset moves them.
pub(crate) fn lines(
    motion: &MotionBlock,
    source: &HssBlock,
    ctx: &GeneratorContext<'_>,
    inputs: &Inputs,
) -> Made {
    if motion.generator.is_some_and(|version| version > VERSION) {
        return Err(field("generator"));
    }
    if motion.track.is_empty() {
        return Err(field("track"));
    }
    let (first, last) = motion.frames.ok_or_else(|| field("frames"))?;
    let track = track_of(motion, &motion.track)?;
    if last.checked_sub(first) != Some(i64::from(track.frames()) - 1) {
        return Err(field("frames"));
    }
    let options = options_of(motion)?;
    let offset = motion.include_offset.microseconds();
    let mut in_own_file = source.clone();
    let mut is_cut_off = false;
    if let HssBlock::Line(line) = &mut in_own_file
        && offset != 0
    {
        is_cut_off = line.end == DocumentTime::default();
        line.start = moved(line.start, offset.saturating_neg());
        line.end = moved(line.end, offset.saturating_neg());
    }
    let document = source_document([in_own_file], ctx)
        .map_err(|error| GeneratorFailure::Script(error.to_string()))?;
    let Some(line) = document.lines().next() else {
        return Ok(None);
    };
    if line.comment || is_cut_off {
        let mut line = generated_line(line);
        line.start = moved(line.start, offset);
        line.end = moved(line.end, offset);
        return Ok(Some(vec![line]));
    }
    let times = frame_times(motion, inputs)?;
    let set = set_name(ctx.derived_seed);
    let followed = follow_track(&document, line, first, &times, &track, &options, &set)
        .ok_or(GeneratorFailure::Tool(NOT_COVERED))?;
    let number_at = |time: DocumentTime| {
        let number = times.frame_from_ms(time.microseconds() / 1000) - first + 1;
        usize::try_from(number).unwrap_or_default()
    };
    let is_one_line = options.linear && followed.len() == 1;
    let mut made: Vec<_> = followed.iter().map(generated_line).collect();
    for line in &mut made {
        let place = MadePlace::new(motion.id.clone());
        line.place = Some(if is_one_line {
            place
        } else {
            let (from, to) = (number_at(line.start), number_at(line.end));
            place.run("frame", from, to.saturating_sub(1).max(from))
        });
        line.start = moved(line.start, offset);
        line.end = moved(line.end, offset);
    }
    if !ctx.include_sources_for_aegisub {
        for line in &mut made {
            line.extradata.retain(|(key, _)| key != SET_KEY);
        }
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use crate::{Generators, Inputs};
    use hikari_hss::{CompileOptions, HssDiagnosticKind, compile_to_ass, parse_hss};
    use std::path::Path;

    #[test]
    fn changes_are_laid_over_the_lines_and_a_lost_one_is_told() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hss");
        let read = |name| std::fs::read(folder.join(name)).expect("the conformance file");
        let parsed = parse_hss(&read("compile-changes.hss"));
        assert_eq!(parsed.diagnostics, []);
        let generators = Generators {
            inputs: Inputs::default(),
        };
        let options = CompileOptions {
            app_version: "1.0.0-test",
            ..CompileOptions::default()
        };
        let compiled = compile_to_ass(&parsed.document, None, &generators, &options);
        let compiled = compiled.expect("it compiles");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
        assert_eq!(
            text(&compiled.ass_bytes),
            text(&read("compile-changes.ass"))
        );
        let told: Vec<_> = compiled.diagnostics.iter().map(|told| &told.kind).collect();
        assert!(
            matches!(told[..], [HssDiagnosticKind::ChangeWithoutLine { change, .. }] if change.as_str() == "c3p6m2qd"),
            "{told:?}"
        );
    }
}
