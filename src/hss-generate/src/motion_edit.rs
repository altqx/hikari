use crate::Inputs;
use crate::motion::{frame_times, frames_of, motion_block, options_of, shift, track_of};
use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_hss::{HssBlock, HssDocument, HssId, MotionBlock};
use hikari_hss_session::{HssBinding, edit_hss, generator_of, insert_block, release_sources};
use hikari_motion_data::{
    ExtendAt, ExtendFailure, ExtendProblem, FrameTimes, LineVisible, MotionOptions, SeriesFits,
    Track, apply_motion, extend_track, is_animated, motion_target, revert_motion,
};
use hikari_subtitle::{DocumentTime, Line, LineId, LineVisibility, SharedLine};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionRefusal {
    /// An effect or a graph already makes Lines from a selected Line, and a Line has one generator.
    OtherGenerator,
    Command(CommandRefusal),
}

impl From<CommandRefusal> for MotionRefusal {
    fn from(refusal: CommandRefusal) -> Self {
        Self::Command(refusal)
    }
}

fn is_motion(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Motion(_))
}

fn is_shown(line: &Line, visible: LineVisible<'_>) -> bool {
    line.visibility != LineVisibility::Hidden && visible.is_none_or(|visible| visible(line.id))
}

fn edit_blocks(
    session: &mut DocumentSession,
    name: &str,
    lines: &[LineId],
    edit: impl FnOnce(&mut HssDocument),
) -> Result<(), CommandRefusal> {
    let touched: BTreeSet<LineId> = lines.iter().copied().collect();
    let revision = session.revision();
    session.run(Command::new(name, revision, touched, true, |document| {
        let edited = edit_hss(document, |hss| {
            edit(hss);
            Ok::<(), ()>(())
        });
        edited.is_ok()
    }))
}

/// Apply motion data. In a `.hss` the selected Lines stay and a `[motion]` block follows them, in place of an earlier one.
pub fn set_motion(
    session: &mut DocumentSession,
    times: &FrameTimes,
    track: &Track,
    options: &MotionOptions,
    visible: LineVisible<'_>,
) -> Result<(), MotionRefusal> {
    let refused = MotionRefusal::Command(CommandRefusal::Invalid);
    let target = motion_target(session, times, track, options, visible).ok_or(refused)?;
    let any_locked = target
        .lines
        .iter()
        .any(|&line| session.line_lock(line).is_some());
    let Some(binding) = HssBinding::of(session.document()).filter(|_| !any_locked) else {
        return Ok(apply_motion(session, times, track, options, visible)?);
    };
    let ids = target.lines.iter().map(|&line| binding.id_for(line));
    let ids: Vec<HssId> = ids.collect::<Result<_, _>>().map_err(|_| refused)?;
    let made_by = |id: &HssId| generator_of(binding.hss(), id);
    let chosen = binding.hss().lines_chosen_by_graphs();
    let is_others = |id: &HssId| made_by(id).map_or(chosen.contains(id), |by| !is_motion(by));
    if ids.iter().any(is_others) {
        return Err(MotionRefusal::OtherGenerator);
    }
    let (width, height) = target.play_res;
    let play_res = u32::try_from(width).ok().zip(u32::try_from(height).ok());
    let block = motion_block(
        binding.id_for_block().map_err(|_| refused)?,
        ids,
        target.first_frame,
        play_res,
        track,
        options,
    );
    edit_blocks(session, "Apply motion data", &target.lines, |hss| {
        release_sources(hss, &block.sources, is_motion);
        insert_block(hss, HssBlock::Motion(block));
    })?;
    Ok(())
}

/// The `[motion]` block a selected Line follows, as Apply motion data's window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedMotion {
    /// Every Line that follows it.
    pub lines: Vec<LineId>,
    pub track: Track,
    pub options: MotionOptions,
}

/// The motion of the active Line, else of the first selected one. `None` when the block has fields the tool can't use.
pub fn selected_motion(session: &DocumentSession) -> Option<SelectedMotion> {
    let (motion, lines) = followed_block(session)?;
    Some(SelectedMotion {
        lines,
        track: track_of(motion, &motion.track).ok()?,
        options: options_of(motion).ok()?,
    })
}

/// How far a `[motion]` block moves `line` of `document` at `ms` of the video, in script pixels. `None` when no block
/// moves it.
pub fn motion_shift(
    document: &SubtitleDocument,
    line: &Line,
    video: &FrameTimes,
    ms: i64,
) -> Option<[f64; 2]> {
    let binding = HssBinding::of(document)?;
    let HssBlock::Motion(motion) = generator_of(binding.hss(), &binding.hss_id(line.id)?)? else {
        return None;
    };
    shift(motion, document, line, video, ms).filter(|_| !line.comment)
}

fn followed_block(session: &DocumentSession) -> Option<(&MotionBlock, Vec<LineId>)> {
    let binding = HssBinding::of(session.document())?;
    let selection = session.selection();
    let line = selection
        .active
        .or_else(|| selection.selected.first().copied())?;
    let HssBlock::Motion(motion) = generator_of(binding.hss(), &binding.hss_id(line)?)? else {
        return None;
    };
    let follows = |line: &LineId| {
        let id = binding.hss_id(*line);
        id.is_some_and(|id| motion.sources.contains(&id))
    };
    let lines = session.document().lines().map(|line| line.id);
    Some((motion, lines.filter(follows).collect()))
}

/// Extend tracked lines on the source Lines of a `[motion]` block: how well the added frames fit the track.
#[derive(Debug, Clone, PartialEq)]
pub struct MotionExtension {
    pub fits: SeriesFits,
    /// How many frames the track has now.
    pub track_frames: i32,
    /// Whether the block moves the origin.
    pub origin: bool,
    grown: Vec<Line>,
    block: MotionBlock,
}

fn row_of(session: &DocumentSession, line: LineId) -> i32 {
    let row = session.document().lines().position(|l| l.id == line);
    row.map_or(0, |row| i32::try_from(row + 1).unwrap_or(i32::MAX))
}

/// `None` unless every selected Line follows the same `[motion]` block.
pub fn check_extend_motion(
    session: &DocumentSession,
    video_times: &FrameTimes,
    frames: i32,
    at: ExtendAt,
    visible: LineVisible<'_>,
) -> Option<Result<MotionExtension, ExtendFailure>> {
    let (motion, followers) = followed_block(session)?;
    let options = options_of(motion).ok()?;
    let track = track_of(motion, &motion.track).ok()?;
    let clip = &options.clip_track;
    let (first, last) = motion.frames?;
    let inputs = Inputs {
        frame_times: Some(video_times.clone()),
        ..Inputs::default()
    };
    let times = frame_times(motion, &inputs).ok()?;
    let selected = &session.selection().selected;
    let lines: Vec<&SharedLine> = session
        .document()
        .lines()
        .filter(|line| selected.contains(&line.id) && !line.comment && is_shown(line, visible))
        .collect();
    if frames < 1 || lines.is_empty() || !lines.iter().all(|line| followers.contains(&line.id)) {
        return None;
    }

    let mut missing = 0;
    let mut grown = Vec::with_capacity(lines.len());
    for line in lines {
        let refused = |problem| {
            let row = row_of(session, line.id);
            Some(Err(ExtendFailure { problem, row }))
        };
        if is_animated(&String::from_utf8_lossy(&line.text)) {
            return refused(ExtendProblem::Animated);
        }
        let mut line = Line::clone(line);
        let edge = match at {
            ExtendAt::Start => &mut line.start.value,
            ExtendAt::End => &mut line.end.value,
        };
        let frame = times.frame_from_ms(edge.microseconds() / 1000);
        let (frame, beyond) = match at {
            ExtendAt::Start => {
                let frame = frame - i64::from(frames);
                (frame, first - frame)
            }
            ExtendAt::End => {
                let frame = frame + i64::from(frames);
                (frame, frame - (last + 1))
            }
        };
        *edge = DocumentTime::from_microseconds(times.ms_from_frame(frame).max(0) * 1000);
        missing = missing.max(beyond);
        if frame < 0 {
            return refused(ExtendProblem::BeforeVideo);
        }
        grown.push(line);
    }

    let missing = i32::try_from(missing).ok()?;
    let sides = |by: i32| match at {
        ExtendAt::Start => (by, 0),
        ExtendAt::End => (0, by),
    };
    let (before, after) = sides(missing);
    let mut block = motion.clone();
    block.frames = Some((first - i64::from(before), last + i64::from(after)));
    block.reference = i64::from(options.main.relative_frame + before);
    block.track = frames_of(&extend_track(&track, before, after).track);
    if let Some(clip) = clip {
        block.clip_track = frames_of(&extend_track(clip, before, after).track);
    }
    let (before, after) = sides(missing.max(1));
    let fitted = extend_track(&track, before, after);
    Some(Ok(MotionExtension {
        fits: fitted.before.or(fitted.after)?,
        track_frames: track.frames(),
        origin: options.origin,
        grown,
        block,
    }))
}

/// Makes the selected Lines `frames` longer and gives their `[motion]` block the frames it doesn't have yet.
/// `None` as in [`check_extend_motion`].
pub fn extend_motion(
    session: &mut DocumentSession,
    video_times: &FrameTimes,
    frames: i32,
    at: ExtendAt,
    visible: LineVisible<'_>,
) -> Option<Result<(), ExtendFailure>> {
    let extension = match check_extend_motion(session, video_times, frames, at, visible)? {
        Ok(extension) => extension,
        Err(failure) => return Some(Err(failure)),
    };
    let MotionExtension { grown, block, .. } = extension;
    let row = grown.first().map_or(0, |line| row_of(session, line.id));
    let touched: BTreeSet<LineId> = grown.iter().map(|line| line.id).collect();
    let name = "Extend tracked lines";
    let revision = session.revision();
    let done = session.run(Command::new(name, revision, touched, true, |document| {
        let mut lines = grown.into_iter().map(SharedLine::new);
        let edited = |hss: &mut HssDocument| {
            let mut blocks = hss.blocks.iter_mut();
            let kept = blocks.find(|kept| kept.id() == Some(&block.id)).ok_or(())?;
            *kept = HssBlock::Motion(block);
            Ok::<(), ()>(())
        };
        lines.all(|line| document.replace_line(line)) && edit_hss(document, edited).is_ok()
    }));
    Some(done.map_err(|_| ExtendFailure {
        problem: ExtendProblem::Refused,
        row,
    }))
}

/// Revert motion data: takes the selected Lines out of their `[motion]` blocks, or puts back the Lines of an `.ass`.
pub fn remove_motion(
    session: &mut DocumentSession,
    visible: LineVisible<'_>,
) -> Result<(), CommandRefusal> {
    let selected = &session.selection().selected;
    let shown = session
        .document()
        .lines()
        .filter(|line| selected.contains(&line.id) && is_shown(line, visible));
    let followed: Vec<(LineId, HssId)> = HssBinding::of(session.document())
        .map(|binding| {
            let blocks = binding.hss().blocks.iter();
            let moved: BTreeSet<&HssId> = blocks
                .filter_map(|block| match block {
                    HssBlock::Motion(motion) => Some(&motion.sources),
                    _ => None,
                })
                .flatten()
                .collect();
            shown
                .filter_map(|line| Some((line.id, binding.hss_id(line.id)?)))
                .filter(|(_, id)| moved.contains(id))
                .collect()
        })
        .unwrap_or_default();
    if followed.is_empty() {
        return revert_motion(session, visible);
    }
    let (lines, ids): (Vec<LineId>, Vec<HssId>) = followed.into_iter().unzip();
    edit_blocks(session, "Revert motion data", &lines, |hss| {
        release_sources(hss, &ids, is_motion);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Generators, Inputs};
    use hikari_ass::load_ass;
    use hikari_document::{Selection, SubtitleDocument};
    use hikari_hss::{
        CompileError, CompileOptions, GeneratorFailure, IncludeError, IncludeResolver,
        compile_to_ass, parse_hss,
    };
    use hikari_hss_session::open_hss;
    use hikari_motion_data::{MotionFollow, check_motion};
    use hikari_subtitle::{Line, SharedLine};

    const SOURCE: &str = "HikariSub Source 1
seed: a2b3c4d5
playres: 1280 720

[style Sign]
font: 60 Arial
border: 1 3 2

@p7d4n2ce 1:00 1:00.5
style: Sign
> {\\pos(300,200)\\blur2\\t(\\fscx150)\\clip(100,100,400,300)}one{\\i1} two

@p7d4n2cf 1:00.2 1:00.8
style: Sign
layer: 3
> {\\move(10,20,500,400)\\org(5,5)\\frz10\\clip(m 0 0 l 50 0 50 50)}three

@p7d4n2cg 1:05 1:06
style: Sign
> still
";

    fn times() -> FrameTimes {
        FrameTimes::from_fps(23.976).expect("a rate")
    }

    fn track(frames: i32, step: f64) -> Track {
        let series = |from: f64, by: f64| (0..frames).map(|i| from + f64::from(i) * by).collect();
        Track {
            x: series(812.5, step),
            y: series(640.25, -step / 3.0),
            scale_x: series(100.0, 0.7),
            scale_y: series(100.0, 0.7),
            rotation: series(0.0, 0.1),
            fps: 23.976,
            width: 1920,
            height: 1080,
        }
    }

    fn select(session: &mut DocumentSession, texts: &[&[u8]]) {
        let holds = |line: &Line| {
            let holds = |text: &&[u8]| line.text.windows(text.len()).any(|part| part == *text);
            texts.iter().any(holds)
        };
        let lines = session.document().lines();
        let selected: BTreeSet<LineId> = lines
            .filter(|line| holds(line))
            .map(|line| line.id)
            .collect();
        session.set_selection(Selection {
            active: selected.first().copied(),
            selected,
            ..Selection::default()
        });
    }

    fn saved(session: &DocumentSession) -> String {
        let binding = HssBinding::of(session.document()).expect("a .hss");
        let save = binding.encode(session.document()).expect("it saves");
        String::from_utf8(save.bytes).expect("text")
    }

    fn compiled(source: &str, for_aegisub: bool) -> Result<SubtitleDocument, CompileError> {
        let generators = Generators {
            inputs: Inputs {
                frame_times: Some(times()),
                ..Inputs::default()
            },
        };
        let options = CompileOptions {
            include_sources_for_aegisub: for_aegisub,
            ..CompileOptions::default()
        };
        let parsed = parse_hss(source.as_bytes()).document;
        let compile = || compile_to_ass(&parsed, None, &generators, &options);
        let ass = compile()?.ass_bytes;
        assert_eq!(ass, compile()?.ass_bytes, "the same bytes every run");
        Ok(SubtitleDocument::new(load_ass(&ass).document))
    }

    fn shown(document: &SubtitleDocument) -> Vec<String> {
        let line = |line: &SharedLine| {
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let time = line.start.value.microseconds()..line.end.value.microseconds();
            let style = text(&line.style);
            format!("{} {time:?} {style} {}", line.layer.value, text(&line.text))
        };
        document.lines().map(line).collect()
    }

    fn assert_shift_leads_to(made: &SubtitleDocument, document: &SubtitleDocument) {
        let is_sign = |line: &&SharedLine| line.text.ends_with(b"two");
        let sign = document.lines().find(is_sign).expect("the sign");
        for line in made.lines().filter(is_sign) {
            let text = String::from_utf8_lossy(&line.text);
            let Some((_, place)) = text.split_once("\\pos(") else {
                continue;
            };
            let (place, _) = place.split_once(')').expect("a place");
            let place = place
                .split(',')
                .map(|n| n.parse::<f64>().expect("a number"));
            let frame = times().frame_from_ms(line.start.value.microseconds() / 1000);
            let shift = motion_shift(document, sign, &times(), times().start_of(frame));
            let shift = shift.expect("the block moves it");
            for ((own, by), wanted) in [300.0, 200.0].into_iter().zip(shift).zip(place) {
                assert!((own + by - wanted).abs() < 1e-6, "{own} {by} {wanted}");
            }
        }
    }

    #[test]
    fn a_motion_block_makes_the_lines_apply_motion_data_makes_in_an_ass() {
        let options = |change: fn(&mut MotionOptions)| {
            let mut options = MotionOptions::default();
            change(&mut options);
            options
        };
        let cases = [
            options(|_| {}),
            options(|o| {
                o.main.relative_frame = 7;
                o.main.rotation = true;
                o.main.rect_to_vector = true;
                (o.absolute, o.origin, o.border, o.blur_scale) = (true, true, false, 0.5);
            }),
            options(|o| {
                o.main.x = false;
                o.linear = true;
                o.bake_transforms = false;
            }),
            options(|o| {
                o.clip = MotionFollow {
                    scale: false,
                    ..MotionFollow::default()
                };
                o.clip_track = Some(Track::default());
            }),
            options(|o| o.clips_only = true),
        ];
        for mut options in cases {
            let mut hss = DocumentSession::new(
                SubtitleDocument::new(open_hss(SOURCE.as_bytes(), None).document),
                false,
            );
            let revision = hss.revision();
            let add = Command::new(
                "Add",
                revision,
                BTreeSet::new(),
                true,
                |document: &mut SubtitleDocument| {
                    let mut line = Line::clone(document.lines().next().expect("a Line"));
                    line.text = b"{\\fscx80}three, unsaved".to_vec();
                    document.append_line(&SharedLine::new(line)).is_some()
                },
            );
            hss.run(add).expect("it adds a Line");
            let before = saved(&hss);
            let mut ass =
                DocumentSession::new(compiled(&before, false).expect("it compiles"), false);
            for session in [&mut hss, &mut ass] {
                select(session, &[b"one", b"three"]);
            }
            let frames = check_motion(&ass, &times(), 0, None).frames;
            if let Some(clip) = &mut options.clip_track {
                *clip = track(frames, 5.0);
            }
            let track = track(frames, 1.25);

            apply_motion(&mut ass, &times(), &track, &options, None).expect("the .ass takes it");
            for _ in 0..2 {
                set_motion(&mut hss, &times(), &track, &options, None).expect("the .hss takes it");
            }
            let shown_again = selected_motion(&hss).expect("the window can show it");
            assert_eq!(shown_again.lines.len(), 3);
            assert_eq!(shown_again.track, track);
            assert_eq!(shown_again.options.main, options.main);
            assert_eq!(shown_again.options.clip_track, options.clip_track);

            let with_motion = saved(&hss);
            assert_eq!(with_motion.matches("[motion ").count(), 1, "{with_motion}");
            let made = compiled(&with_motion, false).expect("it compiles");
            assert_shift_leads_to(&made, hss.document());
            let mut wanted = shown(ass.document());
            let mut got = shown(&made);
            assert!(got.len() > 20 || options.linear, "{got:#?}");
            wanted.sort();
            got.sort();
            assert_eq!(got, wanted, "{options:?}");

            let mut again =
                DocumentSession::new(compiled(&with_motion, true).expect("it compiles"), false);
            let every: Vec<&[u8]> = vec![b"one", b"three"];
            select(&mut again, &every);
            revert_motion(&mut again, None).expect("Aegisub-Motion's sets are there");
            assert_eq!(again.document().lines().count(), 4);

            remove_motion(&mut hss, None).expect("it reverts");
            assert_eq!(saved(&hss), before);
            assert!(hss.undo());
            assert_eq!(saved(&hss), with_motion);
        }
    }

    struct Files<'a>(&'a [(&'a str, &'a str)]);

    impl IncludeResolver for Files<'_> {
        fn load(&self, path: &str) -> Result<Vec<u8>, IncludeError> {
            let mut files = self.0.iter();
            let found = files.find(|(name, _)| *name == path);
            let (_, text) = found.ok_or_else(|| IncludeError::NotFound(path.to_owned()))?;
            Ok(text.as_bytes().to_vec())
        }
    }

    #[test]
    fn an_include_with_an_offset_moves_the_lines_its_motion_makes() {
        let still = SOURCE
            .replace("\\t(\\fscx150)", "")
            .replace("\\move(10,20,500,400)", "\\pos(10,20)");
        let document = SubtitleDocument::new(open_hss(still.as_bytes(), None).document);
        let mut session = DocumentSession::new(document, false);
        select(&mut session, &[b"one", b"three"]);
        let frames = check_motion(&session, &times(), 0, None).frames;
        let track = track(frames, 1.25);
        let options = MotionOptions::default();
        set_motion(&mut session, &times(), &track, &options, None).expect("the .hss takes it");
        let opening = saved(&session);

        let generators = Generators {
            inputs: Inputs {
                frame_times: Some(times()),
                ..Inputs::default()
            },
        };
        let compile = |source: &str, files: &[(&str, &str)]| {
            let parsed = parse_hss(source.as_bytes()).document;
            let options = CompileOptions::default();
            compile_to_ass(&parsed, Some(&Files(files)), &generators, &options)
                .expect("the track covers its Lines")
        };
        let lines = |ass: &[u8], moved_ms: i64| {
            let document = SubtitleDocument::new(load_ass(ass).document);
            let line = |line: &SharedLine| {
                let moved = |time: DocumentTime| (time.microseconds() / 1000 + moved_ms).max(0);
                let text = String::from_utf8_lossy(&line.text).into_owned();
                (moved(line.start.value), moved(line.end.value), text)
            };
            let lines: Vec<_> = document.lines().map(line).collect();
            lines
                .into_iter()
                .filter(|(start, end, _)| start < end)
                .collect::<Vec<_>>()
        };
        let own = compile(&opening, &[]).ass_bytes;
        for (offset, moved_ms) in [
            ("1:30.2", 90_200),
            ("-1:00.2", -60_200),
            ("-1:00.6", -60_600),
        ] {
            let episode =
                format!("HikariSub Source 1\nplayres: 1280 720\ninclude: op.hss {offset}\n");
            let made = compile(&episode, &[("op.hss", &opening)]).ass_bytes;
            assert_eq!(lines(&made, 0), lines(&own, moved_ms), "{offset}");
        }

        let nested = |offset: &str, opening: &str| {
            let songs = format!("HikariSub Source 1\ninclude: op.hss {offset}\n");
            let episode = "HikariSub Source 1\ninclude: songs.hss\n";
            compile(episode, &[("songs.hss", &songs), ("op.hss", opening)]).input_hash
        };
        let earlier = opening.replace("1:00 1:00.5", "0:59.99 1:00.49");
        let earlier = earlier.replace("1:00.2 1:00.8", "1:00.19 1:00.79");
        let earlier = earlier.replace("1:05 1:06", "1:04.99 1:05.99");
        assert_ne!(earlier, opening);
        assert_ne!(nested("1", &opening), nested("1.01", &earlier));
    }

    #[test]
    fn a_line_the_data_does_not_cover_and_a_second_generator_are_refused() {
        let session = |source: &str| {
            let document = SubtitleDocument::new(open_hss(source.as_bytes(), None).document);
            let mut session = DocumentSession::new(document, false);
            select(&mut session, &[b"one"]);
            let frames = check_motion(&session, &times(), 0, None).frames;
            let track = track(frames, 1.0);
            let set = set_motion(
                &mut session,
                &times(),
                &track,
                &MotionOptions::default(),
                None,
            );
            (session, set)
        };
        let effect = format!("{SOURCE}\n[effect p7d4n2ch] frames\nsource: p7d4n2ce\n");
        assert_eq!(session(&effect).1, Err(MotionRefusal::OtherGenerator));
        let graph = |line: &str| {
            let body = format!(r#"{{"target":"lines","sources":[{{"id":"{line}"}}]}}"#);
            format!("{SOURCE}\n[graph g2b3c4d5] Sparkles\nbody:\n  {body}\n")
        };
        assert_eq!(
            session(&graph("p7d4n2ce")).1,
            Err(MotionRefusal::OtherGenerator)
        );
        assert_eq!(session(&graph("p7d4n2cg")).1, Ok(()));

        let (session, set) = session(SOURCE);
        assert_eq!(set, Ok(()));
        let longer = saved(&session).replace("1:00 1:00.5", "1:00 1:00.7");
        let Err(CompileError::Generator {
            source, failure, ..
        }) = compiled(&longer, false)
        else {
            panic!("the Line's last frames have no motion");
        };
        assert_eq!(source.as_str(), "p7d4n2ce");
        assert_eq!(
            failure,
            GeneratorFailure::Tool("tracking-the-data-doesn-t-cover")
        );
    }

    #[test]
    fn extending_grows_the_line_and_its_track_and_keeps_the_frames_it_had() {
        let still = SOURCE
            .replace("\\t(\\fscx150)", "")
            .replace("\\move(10,20,500,400)", "\\pos(10,20)");
        let document = SubtitleDocument::new(open_hss(still.as_bytes(), None).document);
        let mut session = DocumentSession::new(document, false);
        select(&mut session, &[b"one", b"three"]);
        let frames = check_motion(&session, &times(), 0, None).frames;
        let track = track(frames, 1.25);
        let options = MotionOptions {
            clip_track: Some(track.clone()),
            ..MotionOptions::default()
        };
        set_motion(&mut session, &times(), &track, &options, None).expect("the .hss takes it");
        let before = saved(&session);
        let made = |source: &str| shown(&compiled(source, false).expect("it compiles"));

        for (text, at, added) in [("one", ExtendAt::Start, 3), ("three", ExtendAt::End, 5)] {
            select(&mut session, &[text.as_bytes()]);
            extend_motion(&mut session, &times(), added, at, None)
                .expect("it follows a block")
                .expect("the track can go on");
            let motion = selected_motion(&session).expect("the window can show it");
            assert_eq!(motion.track.frames(), frames + added);
            let got = made(&saved(&session));
            let had = made(&before);
            assert_eq!(got.len(), had.len() + usize::try_from(added).unwrap_or(0));
            assert!(had.iter().all(|line| got.contains(line)), "{got:#?}");
            assert!(session.undo());
            assert_eq!(saved(&session), before);
        }

        select(&mut session, &[b"one"]);
        extend_motion(&mut session, &times(), 2, ExtendAt::End, None)
            .expect("it follows a block")
            .expect("the track already goes on");
        let motion = selected_motion(&session).expect("the window can show it");
        assert_eq!(motion.track, track);
        let before_it = i32::try_from(times().frame_from_ms(60_000)).expect("a frame");
        let from_the_first =
            check_extend_motion(&session, &times(), before_it, ExtendAt::Start, None)
                .expect("it follows a block")
                .expect("the video has these frames");
        assert_eq!(from_the_first.grown[0].start.value.microseconds(), 0);
        let too_far = check_extend_motion(&session, &times(), before_it + 1, ExtendAt::Start, None);
        assert!(matches!(
            too_far,
            Some(Err(ExtendFailure {
                problem: ExtendProblem::BeforeVideo,
                ..
            }))
        ));
        select(&mut session, &[b"one", b"still"]);
        assert_eq!(
            check_extend_motion(&session, &times(), 2, ExtendAt::End, None),
            None
        );
    }
}
