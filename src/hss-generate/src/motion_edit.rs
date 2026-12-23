use crate::motion::{motion_block, options_of, track_of};
use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_hss::{HssBlock, HssId};
use hikari_hss_session::{HssBinding, edit_hss, generator_of, insert_block, release_sources};
use hikari_motion_data::{
    FrameTimes, LineVisible, MotionOptions, Track, apply_motion, motion_target, revert_motion,
};
use hikari_subtitle::{LineId, LineVisibility};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionRefusal {
    /// A selected Line already is the source of an effect, and a Line has one generator.
    HasEffect,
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

fn edit_blocks(
    session: &mut DocumentSession,
    name: &str,
    lines: &[LineId],
    edit: impl FnOnce(&mut hikari_hss::HssDocument),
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
    if ids
        .iter()
        .filter_map(made_by)
        .any(|block| !is_motion(block))
    {
        return Err(MotionRefusal::HasEffect);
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
    Some(SelectedMotion {
        lines: lines.filter(follows).collect(),
        track: track_of(motion, &motion.track).ok()?,
        options: options_of(motion).ok()?,
    })
}

/// Revert motion data: takes the selected Lines out of their `[motion]` blocks, or puts back the Lines of an `.ass`.
pub fn remove_motion(
    session: &mut DocumentSession,
    visible: LineVisible<'_>,
) -> Result<(), CommandRefusal> {
    let selected = &session.selection().selected;
    let shown = session.document().lines().filter(|line| {
        selected.contains(&line.id)
            && line.visibility != LineVisibility::Hidden
            && visible.is_none_or(|visible| visible(line.id))
    });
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
    use hikari_hss::{CompileError, CompileOptions, GeneratorFailure, compile_to_ass, parse_hss};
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
        assert_eq!(session(&effect).1, Err(MotionRefusal::HasEffect));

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
}
