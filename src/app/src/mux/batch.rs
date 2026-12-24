use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, SharedString};
use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_fonts::{FontAttachment, FontError, FontServicePort};
use hikari_hss::{HssBlock, IncludeError};
use hikari_hss_session::HssBinding;
use hikari_matroska::mux::picks::PicksLeftOut;
use hikari_matroska::mux::presets::NamePatterns;
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome};
use hikari_matroska::mux::{
    MayReplace, MkvToolNixTools, MuxError, MuxPlan, OutputPlaces, read_input_hashes, read_source,
};
use hikari_shell::OpenProject;
use hikari_subtitle::{Document, SharedLine};

use crate::line_generators::{MuxedVideo, SavedFileGenerators};

use super::fonts::{FontCheck, FontCheckError, FontInputs, FontProof, check_fonts, unchecked};
use super::hashes::input_hash;
use super::hss::NotCompiled;
use super::picks::{FilePicks, PickedVideo};
use super::presets::AllowedPreset;
use super::queue::NewJob;
use super::subset;
use super::{
    LeftOut, NotAdded, NotCopied, Script, Video, open_saved_hss, plan_for_file, text, unreadable,
    video_of,
};

const CRC_TOKEN: &str = "{crc32}";
const CRC_DIGITS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Episodes {
    /// Every episode whose output isn't up to date.
    All,
    /// Only the ones that were muxed before.
    Changed,
}

/// What an episode of the Project needs.
pub(super) enum Looked {
    NoRecipe,
    NeverMade,
    UpToDate,
    ToMux(Box<Ready>),
}

/// A script with its video and the plan that its choices and the preset make.
pub(super) struct Prepared {
    script: Script,
    video: Video,
    plan: MuxPlan,
    preset_left_out: LeftOut,
    picks_left_out: PicksLeftOut,
    confined_to: Option<PathBuf>,
    names: NamePatterns,
    attachments: BTreeMap<String, bool>,
}

/// A mux with its fonts, which only has to run.
pub(super) struct Ready {
    pub plan: MuxPlan,
    pub script: Arc<Script>,
    pub video: Video,
    pub names: NamePatterns,
    pub chosen_fonts: Vec<(String, Option<bool>)>,
    pub all_fonts: Vec<FontAttachment>,
    pub fonts: Option<FontCheck>,
    pub proof: Option<FontProof>,
    pub replaces: MayReplace,
    pub confined_to: Option<PathBuf>,
}

pub(super) enum NotQueued {
    NoVideo,
    VideoOutside,
    VideoMissing(String),
    NotAdded(PathBuf, NotAdded),
    TracksGone(Vec<String>),
    ChoicesLeftOut,
    SameOutput,
    SeriesUnread(IncludeError),
    NotOurs(Vec<PathBuf>),
    NotCompiled(NotCompiled),
    Mux(MuxError),
    Fonts(FontCheckError),
}

impl NotQueued {
    pub(super) fn is_cancelled(&self) -> bool {
        matches!(
            self,
            Self::Mux(MuxError::Cancelled)
                | Self::NotCompiled(NotCompiled::Stopped)
                | Self::NotAdded(_, NotAdded::Hss(NotCompiled::Stopped))
                | Self::Fonts(
                    FontCheckError::Mux(MuxError::Cancelled)
                        | FontCheckError::Renderer(FontError::Cancelled)
                )
        )
    }
}

impl From<MuxError> for NotQueued {
    fn from(why: MuxError) -> Self {
        Self::Mux(why)
    }
}

enum Subtitles {
    Hss(SubtitleDocument),
    Ass(Document<SharedLine>),
}

pub(super) struct Batch {
    pub project: OpenProject,
    pub preset: AllowedPreset,
    pub tools: MkvToolNixTools,
    pub fonts: Option<(Arc<dyn FontServicePort>, Vec<FontAttachment>)>,
    /// Its [`Stop`](hikari_hss_generate::Stop) is the flag that cancels the batch.
    pub lines: SavedFileGenerators,
    /// Files in an output's place that HikariSub didn't mux are replaced too.
    pub force: bool,
    pub made_twice: Vec<OutputPlaces>,
}

impl Batch {
    /// Finds the outputs that more than one of `files` makes. None of them is muxed: which one
    /// the user wants there isn't known.
    pub(super) fn compare_outputs(
        &mut self,
        files: impl IntoIterator<Item = PathBuf>,
        cancel: &AtomicBool,
    ) {
        let lines = self.lines.without_lines();
        let mut places = Vec::new();
        for file in files {
            if is_cancelled(cancel) {
                return;
            }
            if let Ok(Some(prepared)) = self.prepare_with(&lines, &file, None, true) {
                places.push(OutputPlaces::of(&prepared.plan));
            }
        }
        let is_twice = |place: &&OutputPlaces| {
            let same = places.iter().filter(|other| other.meet(place));
            same.count() > 1
        };
        self.made_twice = places.iter().filter(is_twice).cloned().collect();
    }

    pub(super) fn look_at(
        &self,
        file: &Path,
        episodes: Episodes,
        cancel: &AtomicBool,
    ) -> Result<Looked, NotQueued> {
        let Some(prepared) = self.prepare(file, None, true)? else {
            return Ok(Looked::NoRecipe);
        };
        if prepared.leaves_something_out() {
            return Err(NotQueued::ChoicesLeftOut);
        }
        if self.made_twice.contains(&OutputPlaces::of(&prepared.plan)) {
            return Err(NotQueued::SameOutput);
        }
        let (script, video) = (&prepared.script, Some(&prepared.video));
        script.refuse_wrong_plan(&prepared.plan, video)?;
        let made = self.made_before(&prepared.plan, cancel)?;
        if made.is_empty() && episodes == Episodes::Changed {
            return Ok(Looked::NeverMade);
        }
        let mut ready = self.with_fonts(prepared, cancel)?;
        ready.replaces = match self.force {
            true => MayReplace::anything(),
            false => MayReplace::only_muxed(),
        };
        if is_up_to_date(&made, &ready.plan) {
            return Ok(Looked::UpToDate);
        }
        let there = ready.plan.existing_outputs();
        let refused = ready
            .replaces
            .refuse_others(&self.tools, there, Some(cancel));
        refused.map_err(|why| match why {
            MuxError::OutputExists { files } => NotQueued::NotOurs(files),
            why => why.into(),
        })?;
        Ok(Looked::ToMux(Box::new(ready)))
    }

    /// The plan for `file` with `video`, or with the video that its choices name. `None` for a
    /// `.hss` without lines, or without a recipe when it `needs_recipe`.
    pub(super) fn prepare(
        &self,
        file: &Path,
        video: Option<PathBuf>,
        needs_recipe: bool,
    ) -> Result<Option<Prepared>, NotQueued> {
        self.prepare_with(&self.lines, file, video, needs_recipe)
    }

    fn prepare_with(
        &self,
        lines: &SavedFileGenerators,
        file: &Path,
        video: Option<PathBuf>,
        needs_recipe: bool,
    ) -> Result<Option<Prepared>, NotQueued> {
        let bytes = fs::read(file).map_err(unreadable(file))?;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let not_copied = |why| match why {
            NotCopied::Hss(why) => NotQueued::NotCompiled(why),
            NotCopied::Io(error) => NotQueued::Mux(MuxError::NotWritable {
                file: std::env::temp_dir(),
                reason: error.to_string(),
            }),
        };
        let (subtitles, picks) = if is_hss(file) {
            let document = open_saved_hss(&bytes, file);
            let Some(binding) = HssBinding::of(&document) else {
                return Ok(None);
            };
            let hss = binding.hss();
            let is_shown = |b: &HssBlock| matches!(b, HssBlock::Line(_) | HssBlock::Karaoke(_));
            if !hss.blocks.iter().any(is_shown) {
                return Ok(None);
            }
            let picks = FilePicks::of_saved_hss(file, hss, &self.project);
            if needs_recipe && picks.is_empty() {
                let unread = picks.series_unread;
                return unread.map_or(Ok(None), |why| Err(NotQueued::SeriesUnread(why)));
            }
            (Subtitles::Hss(document), picks)
        } else {
            let picks = FilePicks::of_saved_file(file, &self.project)
                .map_err(|reason| MuxError::BadRecipe { reason })?;
            let ass = Document::new(load_ass(&bytes).document);
            (Subtitles::Ass(ass), picks)
        };
        let video = match (video, picks.video().or_else(|| picks.header_video())) {
            (Some(video), _) | (None, Some(PickedVideo::Here(video))) => video,
            (None, Some(PickedVideo::Outside)) => return Err(NotQueued::VideoOutside),
            (None, Some(PickedVideo::Missing(video))) => {
                return Err(NotQueued::VideoMissing(video));
            }
            (None, None) => return Err(NotQueued::NoVideo),
        };
        let source = read_source(&self.tools, &video, None)?;
        let (title, place) = (name.into_owned(), Some(file.to_path_buf()));
        let script = match subtitles {
            Subtitles::Hss(document) => {
                let muxed = MuxedVideo {
                    file: &video,
                    size: source.video_size(),
                };
                let generators = lines.of(file, Some(muxed));
                Script::of_hss(&document, title, place, &generators)
            }
            Subtitles::Ass(ass) => Script::write(ass, title, place).map_err(NotCopied::Io),
        };
        let script = script.map_err(not_copied)?;
        let other = picks.other_files();
        let mut video = video_of(&self.tools, video, source, other, &script, lines)?;
        if let Some((file, why)) = video.not_added.pop() {
            return Err(NotQueued::NotAdded(file, why));
        }
        let planned = plan_for_file(self.preset.clone(), Some(&picks), &video, &script)?;
        if !planned.picks_left_out.unmatched.is_empty() {
            return Err(NotQueued::TracksGone(planned.picks_left_out.unmatched));
        }
        let mut names = NamePatterns::default();
        picks.add_names_to(&mut names);
        self.preset.add_names_to(&mut names);
        Ok(Some(Prepared {
            script,
            video,
            names,
            plan: planned.plan,
            preset_left_out: planned.preset_left_out,
            picks_left_out: planned.picks_left_out,
            attachments: picks.chosen_attachments(),
            confined_to: picks.confined_to,
        }))
    }

    pub(super) fn with_fonts(
        &self,
        prepared: Prepared,
        cancel: &AtomicBool,
    ) -> Result<Ready, NotQueued> {
        let Prepared {
            script,
            video,
            mut plan,
            confined_to,
            names,
            attachments,
            ..
        } = prepared;
        script.refuse_wrong_plan(&plan, Some(&video))?;
        let all_fonts = video.fonts_with(&script);
        let mut proof = None;
        let mut fonts = None;
        let mut chosen_fonts = Vec::new();
        if let Some((service, in_folders)) = &self.fonts {
            let inputs = FontInputs::read(
                &self.tools,
                &video.source,
                &plan,
                &all_fonts,
                &script.folder,
                in_folders.clone(),
                cancel,
            )?;
            let check = check_fonts(service.as_ref(), &inputs, &plan, cancel);
            let check = check.map_err(NotQueued::Fonts)?;
            let ticks = check.ticks_of(&attachments);
            check.apply(&ticks, &mut plan);
            chosen_fonts = check.against_the_check(&ticks);
            plan.input_hash = Some(input_hash(&plan, cancel)?);
            proof = FontProof::new(service, &Arc::new(inputs), &check, &ticks, &plan);
            fonts = Some(check);
        } else {
            let attached = unchecked(&all_fonts, &script.folder);
            attached.apply(&attached.ticks_of(&attachments), &mut plan);
            plan.input_hash = Some(input_hash(&plan, cancel)?);
        }
        Ok(Ready {
            plan,
            script: Arc::new(script),
            video,
            names,
            chosen_fonts,
            all_fonts,
            fonts,
            proof,
            replaces: MayReplace::default(),
            confined_to,
        })
    }

    /// The files that HikariSub muxed for this output, by part, with their input hashes.
    fn made_before(
        &self,
        plan: &MuxPlan,
        cancel: &AtomicBool,
    ) -> Result<Vec<(usize, Vec<String>)>, NotQueued> {
        let files = match plan.has_numbered_parts() {
            true => plan.earlier_parts(),
            false => {
                let made = made_before(&plan.first_output());
                made.into_iter().map(|file| (1, file)).collect()
            }
        };
        let mut made = Vec::new();
        for (number, file) in files {
            match read_input_hashes(&self.tools, &file, Some(cancel)) {
                Err(MuxError::Cancelled) => return Err(MuxError::Cancelled.into()),
                Ok(hashes) if !hashes.is_empty() => made.push((number, hashes)),
                _ if self.force => made.push((number, Vec::new())),
                _ if plan.has_numbered_parts() => {}
                _ => return Err(NotQueued::NotOurs(vec![file])),
            }
        }
        Ok(made)
    }
}

/// Whether every part is there up to the highest that was made from the same as `plan`.
fn is_up_to_date(made: &[(usize, Vec<String>)], plan: &MuxPlan) -> bool {
    let Some(now) = &plan.input_hash else {
        return false;
    };
    let same = made.iter().filter(|(_, hashes)| hashes.contains(now));
    let numbers: BTreeSet<usize> = same.map(|(number, _)| *number).collect();
    numbers.last().is_some_and(|last| *last == numbers.len())
}

impl Prepared {
    pub(super) fn leaves_something_out(&self) -> bool {
        self.picks_left_out != PicksLeftOut::default() || self.preset_left_out != LeftOut::default()
    }

    pub(super) fn left_out(&self, cx: &App) -> Vec<SharedString> {
        let mut notes = text::left_out(self.preset_left_out, &self.picks_left_out, cx);
        notes.extend(text::hss_left_out(self.script.hss.as_ref(), cx));
        notes
    }

    pub(super) fn set_output(&mut self, output: PathBuf) {
        self.plan.output_path = output;
    }
}

impl Ready {
    /// Whether the fonts were checked and the tracks will look different.
    pub(super) fn fonts_differ(&self) -> bool {
        self.fonts.is_some() && self.proof.is_none()
    }

    pub(super) fn leaves_chapters_out(&self) -> bool {
        let hss = self.script.hss.as_ref();
        hss.is_some_and(|hss| hss.included_chapters_left_out)
    }

    pub(super) fn measures_with_other_fonts(&self) -> bool {
        let hss = self.script.hss.as_ref();
        hss.is_some_and(|hss| !hss.missing_fonts.is_empty())
    }

    pub(super) fn run(
        &self,
        tools: &MkvToolNixTools,
        cancel: &AtomicBool,
        report: impl FnMut(&GuiMessage),
    ) -> Result<MuxRunOutcome, MuxError> {
        let (plan, proof) = (self.plan.clone(), self.proof.clone());
        subset::run(tools, plan, proof, &self.replaces, cancel, report)
    }
}

impl From<Ready> for NewJob {
    fn from(ready: Ready) -> Self {
        Self {
            proves_fonts: ready.proof.is_some(),
            plan: ready.plan,
            script: ready.script,
            fonts: ready.all_fonts,
            replaces: ready.replaces,
            replaces_outputs_of: Vec::new(),
            confined_to: ready.confined_to,
        }
    }
}

pub(super) fn is_hss(file: &Path) -> bool {
    let ending = file.extension();
    ending.is_some_and(|ending| ending.eq_ignore_ascii_case("hss"))
}

pub(super) fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::SeqCst)
}

/// The file an earlier mux put at `output`, whose name can hold the checksum it had then.
fn made_before(output: &Path) -> Option<PathBuf> {
    let name = output.file_name()?.to_str()?;
    let Some((start, end)) = name.split_once(CRC_TOKEN) else {
        return output.is_file().then(|| output.to_path_buf());
    };
    let is_it = |name: &str| {
        let checksum = name
            .strip_prefix(start)
            .and_then(|rest| rest.strip_suffix(end));
        checksum.is_some_and(|checksum| {
            checksum.len() == CRC_DIGITS && checksum.bytes().all(|b| b.is_ascii_hexdigit())
        })
    };
    let made = fs::read_dir(output.parent()?).ok()?.flatten();
    made.filter(|entry| entry.file_name().to_str().is_some_and(is_it))
        .max_by_key(|entry| entry.metadata().and_then(|meta| meta.modified()).ok())
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use hikari_hss::GeneratorFailure;
    #[cfg(unix)]
    use hikari_hss_compile::ProblemKind;
    #[cfg(unix)]
    use hikari_matroska::mux::MkvToolNixVersion;

    use super::*;
    #[cfg(unix)]
    use crate::line_generators::LineGenerators;

    /// Reads any video as the same one, and says when a mux starts.
    #[cfg(unix)]
    const FAKE_MKVMERGE: &str = r#"#!/bin/sh
here=$(dirname "$0")
if [ "$1" = "-J" ]; then exec cat "$here/identify.json"; fi
touch "$here/started"
exit 2
"#;
    #[cfg(unix)]
    const IDENTIFY: &str = r#"{
  "container": { "type": "Matroska", "supported": true, "properties": {} },
  "tracks": [ { "id": 0, "type": "video", "codec": "HEVC", "properties": {} } ]
}"#;

    /// A folder with a video, and a batch that muxes in it.
    #[cfg(unix)]
    fn batch_in(name: &str, lines: SavedFileGenerators) -> (PathBuf, Batch) {
        use std::os::unix::fs::PermissionsExt as _;

        let folder = std::env::temp_dir().join(format!("hikari-mux-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for inner in ["en", "mux"] {
            fs::create_dir_all(folder.join(inner)).unwrap();
        }
        let folder = folder.canonicalize().unwrap();
        let mkvmerge = folder.join("mkvmerge");
        // Linux doesn't run a file that a process started by another test inherited for writing.
        let written = folder.join("mkvmerge.sh");
        fs::write(&written, FAKE_MKVMERGE).unwrap();
        let copied = std::process::Command::new("cp")
            .arg(written)
            .arg(&mkvmerge)
            .status();
        assert!(copied.unwrap().success());
        fs::set_permissions(&mkvmerge, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(folder.join("identify.json"), IDENTIFY).unwrap();
        fs::write(folder.join("raw.mkv"), "raw").unwrap();
        let batch = Batch {
            project: OpenProject {
                name: String::new(),
                root: folder.clone(),
                trusted: true,
            },
            preset: AllowedPreset::default(),
            tools: MkvToolNixTools {
                mkvextract: mkvmerge.clone(),
                mkvmerge,
                mkvpropedit: None,
                version: MkvToolNixVersion::new(104, 0),
                bundled: false,
            },
            fonts: None,
            lines,
            force: true,
            made_twice: Vec::new(),
        };
        (folder, batch)
    }

    #[cfg(unix)]
    #[gpui::test]
    fn an_episode_has_the_lines_that_its_blocks_make(cx: &mut gpui::TestAppContext) {
        if !hikari_font_sys::is_vcpkg_enabled() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let lines =
            cx.update(|cx| SavedFileGenerators::for_command(false, Arc::clone(&stop).into(), cx));
        let (folder, batch) = batch_in("made", lines);
        let file = folder.join("ep04.hss");
        let look_at = |blocks: &str| {
            let source = format!(
                "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n\
                 [mux]\nsource: raw.mkv\n\n[style Default]\nfont: 72 Arial\n\n\
                 [style Song]\nfont: 72 Arial\n\n@aaaaaaaa 0 1\nstyle: Default\n> iiiW\n\n\
                 [karaoke cccccccc] 1 2\nstyle: Song\n~ 0 ka\n~ 50 ra\n\n{blocks}"
            );
            fs::write(&file, source).unwrap();
            batch.look_at(&file, Episodes::All, &stop)
        };
        let gradient = "[effect eeeeeeee] gradient\nsource: aaaaaaaa\nmode: by-char\n\
            tag: 1c &H000000FF &H00FF0000\nmeasured\n\n";
        let graph = r#"[graph gggggggg] Soft
style: Song
body:
  {"format": 1, "nodes": [{"id": "syl", "type": "units.for_each"},
  {"id": "blur", "type": "tags.tag", "fields": {"tag": "blur", "value": 3}},
  {"id": "emit", "type": "output.emit"}], "wires": [
  {"from": "syl.units", "to": "emit.units"}, {"from": "blur.tags", "to": "emit.tags"}]}
"#;
        let Ok(Looked::ToMux(ready)) = look_at(&format!("{gradient}{graph}")) else {
            panic!("the blocks don't run");
        };
        let made = fs::read_to_string(&ready.script.ass).unwrap();
        assert!(made.contains("\\blur3"), "{made}");
        let colours = |ass: &str| {
            let line = ass.lines().find(|line| line.ends_with('W')).unwrap();
            let (_, colours) = line.split_once("c&H").unwrap();
            colours.to_owned()
        };
        look_at(gradient).ok().unwrap();
        let document = open_saved_hss(&fs::read(&file).unwrap(), &file);
        let (unmeasured, _) =
            super::super::hss::compile(&document, &file, &LineGenerators::default()).unwrap();
        assert_ne!(
            colours(&made),
            colours(&String::from_utf8(unmeasured).unwrap())
        );

        let template = "[template tttttttt]\ntemplater: aegisub\nclass: syl\nstyle: Song\n\
            body:\n  {\\frz!syl.i!}\n";
        let refused = look_at(template).err();
        let Some(NotQueued::NotCompiled(NotCompiled::Refused(problem))) = refused else {
            panic!("it isn't refused");
        };
        let lua = ProblemKind::Generator(GeneratorFailure::LuaNotAllowed);
        assert_eq!(problem.kind, lua);
        stop.store(true, Ordering::SeqCst);
        assert!(
            look_at(gradient)
                .err()
                .is_some_and(|why| why.is_cancelled())
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_episode_is_refused_before_a_mux_starts_that_would_lose_something() {
        use std::os::unix::fs::symlink;

        let (folder, mut batch) = batch_in("refuse", SavedFileGenerators::default());
        let script = |name: &str, more: &str| {
            let source = format!(
                "HikariSub Source 1\n\n[style Default]\nfont: 72 Arial\n\n\
                 @aaaaaaaa 0 1\nstyle: Default\n> Abc\n\n{more}"
            );
            let file = folder.join(name);
            fs::write(&file, source).unwrap();
            file
        };
        let never = AtomicBool::new(false);

        let twice = [
            script(
                "ep03.hss",
                "[mux]\nsource: raw.mkv\noutput: mux/twice.mkv\n",
            ),
            script(
                "en/ep03.hss",
                "[mux]\nsource: ../raw.mkv\noutput: ../mux/new/../twice.mkv\n",
            ),
        ];
        batch.compare_outputs(twice.clone(), &never);
        for file in twice {
            let looked = batch.look_at(&file, Episodes::All, &never);
            assert!(matches!(looked, Err(NotQueued::SameOutput)));
        }

        let look_at = |file: &Path| batch.look_at(file, Episodes::All, &never);
        let to = |output: &str| format!("[mux]\nsource: raw.mkv\noutput: {output}\n");
        symlink("../ep03.hss", folder.join("mux/linked.mkv")).unwrap();
        for output in ["{hss}.hss", "ep03.hss", "mux/linked.mkv"] {
            let looked = look_at(&script("ep04.hss", &to(output)));
            let why = looked.err();
            let is_refused = matches!(
                why,
                Some(NotQueued::Mux(MuxError::OutputIsSubtitles { .. }))
            );
            assert!(is_refused, "{output}");
        }
        let looked = look_at(&script("ep04.hss", &to("raw.mkv")));
        let why = looked.err();
        assert!(matches!(
            why,
            Some(NotQueued::Mux(MuxError::OutputReplacesInput))
        ));

        let effect = "[effect e2a3b4c5] gradient\nsource: aaaaaaaa\nmode: rect\n\n";
        let effect = script("ep04.hss", &format!("{effect}{}", to("mux/ep04.mkv")));
        let Err(NotQueued::NotCompiled(NotCompiled::Refused(problem))) = look_at(&effect) else {
            panic!("the effect is not named");
        };
        assert_eq!(problem.file.file_name().unwrap_or_default(), "ep04.hss");

        let plain = look_at(&script("ep04.hss", &to("mux/ep04.mkv")));
        assert!(matches!(plain, Ok(Looked::ToMux(_))));
        assert!(!folder.join("started").exists());

        let split = to("mux/ep04.mkv") + "split: size:1G\n";
        fs::write(folder.join("mux/ep04-002.mkv"), "not ours").unwrap();
        batch.force = false;
        let looked = batch.look_at(&script("ep04.hss", &split), Episodes::All, &never);
        let Err(NotQueued::NotOurs(files)) = looked else {
            panic!("a file in the place of the second part is not named");
        };
        assert_eq!(files, [folder.join("mux/ep04-002.mkv")]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_split_episode_is_up_to_date_only_with_all_its_parts() {
        let plan = MuxPlan {
            input_hash: Some("now".into()),
            ..MuxPlan::default()
        };
        let is_up_to_date = |parts: &[(usize, &str)]| {
            let made = parts.iter().map(|(n, hash)| (*n, vec![(*hash).to_owned()]));
            is_up_to_date(&made.collect::<Vec<_>>(), &plan)
        };
        assert!(is_up_to_date(&[(1, "now"), (2, "now")]));
        assert!(is_up_to_date(&[(1, "now"), (2, "now"), (3, "old")]));
        for parts in [
            &[(1, "now"), (3, "now")][..],
            &[(1, "now"), (2, "old"), (3, "now")],
            &[(2, "now")],
            &[(1, "old")],
            &[],
        ] {
            assert!(!is_up_to_date(parts), "{parts:?}");
        }
    }

    #[test]
    fn an_earlier_output_is_found_under_the_checksum_it_had() {
        let folder = std::env::temp_dir().join(format!("hikari-mux-made-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for name in [
            "ep04 [draft].mkv",
            "ep04 [0A1B2C3D].mkv",
            "ep05 [0A1B2C3E].mkv",
        ] {
            fs::write(folder.join(name), "").unwrap();
        }
        let made = |name: &str| made_before(&folder.join(name));
        assert_eq!(
            made("ep04 [{crc32}].mkv"),
            Some(folder.join("ep04 [0A1B2C3D].mkv"))
        );
        assert_eq!(made("ep06 [{crc32}].mkv"), None);
        assert!(made("ep04 [draft].mkv").is_some() && made("ep04.mkv").is_none());
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_recipe_without_a_source_muxes_the_video_of_the_header() {
        let (folder, batch) = batch_in("header-video", SavedFileGenerators::default());
        let file = folder.join("ep04.hss");
        let prepare = |mux: &str, needs_recipe| {
            let source = format!(
                "HikariSub Source 1\nvideo: raw.mkv\n\n{mux}[style Default]\n\
                 font: 72 Arial\n\n@aaaaaaaa 0 1\nstyle: Default\n> Abc\n"
            );
            fs::write(&file, source).unwrap();
            let prepared = batch.prepare(&file, None, needs_recipe);
            prepared.map(|prepared| prepared.map(|prepared| prepared.video.file))
        };
        let raw = Some(folder.join("raw.mkv"));
        assert!(matches!(prepare("[mux]\ntitle: Show\n\n", true), Ok(video) if video == raw));
        assert!(matches!(prepare("", false), Ok(video) if video == raw));
        assert!(matches!(prepare("", true), Ok(None)));
        let other = prepare("[mux]\nsource: gone.mkv\n\n", true);
        assert!(matches!(other, Err(NotQueued::VideoMissing(name)) if name == "gone.mkv"));
        fs::remove_dir_all(folder).unwrap();
    }
}
