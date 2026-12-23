use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, SharedString};
use hikari_ass::load_ass;
use hikari_fonts::{FontAttachment, FontError, FontServicePort};
use hikari_hss::{HssBlock, IncludeError};
use hikari_hss_session::HssBinding;
use hikari_matroska::mux::picks::PicksLeftOut;
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome, run_mkvmerge};
use hikari_matroska::mux::{MkvToolNixTools, MuxError, MuxPlan, output_place, read_input_hashes};
use hikari_shell::OpenProject;
use hikari_subtitle::Document;

use super::fonts::{
    FontCheck, FontCheckError, FontInputs, FontProof, FontTicks, check_fonts, unchecked,
};
use super::hashes::input_hash;
use super::hss::NotCompiled;
use super::picks::{FilePicks, PickedVideo};
use super::presets::AllowedPreset;
use super::queue::NewJob;
use super::{
    LeftOut, NotCopied, Script, Video, open_saved_hss, plan_for_file, read_video, text, unreadable,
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
}

/// A mux with its fonts, which only has to run.
pub(super) struct Ready {
    pub plan: MuxPlan,
    pub script: Arc<Script>,
    pub all_fonts: Vec<FontAttachment>,
    pub fonts: Option<FontCheck>,
    pub proof: Option<FontProof>,
    pub may_replace: bool,
    /// The folder of an untrusted Project, which its files may not lead out of.
    pub confined_to: Option<PathBuf>,
}

pub(super) enum NotQueued {
    NoVideo,
    TracksGone(Vec<String>),
    ChoicesLeftOut,
    /// The names of the files with effects that don't run here.
    EffectsLeftOut(Vec<String>),
    /// Another episode makes the same file.
    SameOutput,
    SeriesUnread(IncludeError),
    /// A file that HikariSub didn't mux is in the output's place.
    NotOurs(PathBuf),
    NotCompiled(NotCompiled),
    Mux(MuxError),
    Fonts(FontCheckError),
}

impl NotQueued {
    pub(super) fn is_cancelled(&self) -> bool {
        matches!(
            self,
            Self::Mux(MuxError::Cancelled)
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

pub(super) struct Batch {
    pub project: OpenProject,
    pub preset: AllowedPreset,
    pub tools: MkvToolNixTools,
    pub fonts: Option<(Arc<dyn FontServicePort>, Vec<FontAttachment>)>,
    /// Files in an output's place that HikariSub didn't mux are replaced too.
    pub force: bool,
    /// See [`compare_outputs`](Self::compare_outputs).
    pub made_twice: HashSet<PathBuf>,
}

impl Batch {
    /// Finds the outputs that more than one of `files` makes. None of them is muxed: which one
    /// the user wants there isn't known.
    pub(super) fn compare_outputs(&mut self, files: &[PathBuf], cancel: &AtomicBool) {
        let mut makers: HashMap<PathBuf, usize> = HashMap::new();
        for file in files {
            if is_cancelled(cancel) {
                return;
            }
            if let Ok(Some(prepared)) = self.prepare(file, None, true) {
                let place = output_place(&prepared.plan.output_path);
                *makers.entry(place).or_default() += 1;
            }
        }
        let twice = makers.into_iter().filter(|(_, count)| *count > 1);
        self.made_twice = twice.map(|(place, _)| place).collect();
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
        let effects = prepared.files_with_effects();
        if !effects.is_empty() {
            return Err(NotQueued::EffectsLeftOut(effects));
        }
        let output = &prepared.plan.output_path;
        if self.made_twice.contains(&output_place(output)) {
            return Err(NotQueued::SameOutput);
        }
        let made = made_before(&prepared.plan.output_path);
        if made.is_none() && episodes == Episodes::Changed {
            return Ok(Looked::NeverMade);
        }
        let mut ready = self.with_fonts(prepared, cancel)?;
        ready.may_replace = made.is_some();
        if let Some(made) = &made
            && self.is_up_to_date(made, &ready.plan, cancel)?
        {
            return Ok(Looked::UpToDate);
        }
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
        let bytes = fs::read(file).map_err(unreadable(file))?;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let not_copied = |why| match why {
            NotCopied::Hss(why) => NotQueued::NotCompiled(why),
            NotCopied::Io(error) => NotQueued::Mux(MuxError::NotWritable {
                file: std::env::temp_dir(),
                reason: error.to_string(),
            }),
        };
        let (script, picks) = if is_hss(file) {
            let document = open_saved_hss(&bytes, file);
            let Some(binding) = HssBinding::of(&document) else {
                return Ok(None);
            };
            let hss = binding.hss();
            if !hss.blocks.iter().any(|b| matches!(b, HssBlock::Line(_))) {
                return Ok(None);
            }
            let picks = FilePicks::of_saved_hss(file, hss, &self.project);
            if needs_recipe && picks.is_empty() {
                let unread = picks.series_unread;
                return unread.map_or(Ok(None), |why| Err(NotQueued::SeriesUnread(why)));
            }
            let script = Script::of_hss(&document, name.into_owned(), Some(file.to_path_buf()));
            (script.map_err(not_copied)?, picks)
        } else {
            let picks = FilePicks::of_saved_file(file, &self.project)
                .map_err(|reason| MuxError::BadRecipe { reason })?;
            let subtitles = Document::new(load_ass(&bytes).document);
            let script = Script::write(subtitles, name.into_owned(), Some(file.to_path_buf()));
            let script = script.map_err(|error| not_copied(NotCopied::Io(error)))?;
            (script, picks)
        };
        let video = match (video, picks.video()) {
            (Some(video), _) | (None, Some(PickedVideo::Here(video))) => video,
            _ => return Err(NotQueued::NoVideo),
        };
        let video = read_video(&self.tools, video, &picks.other_files(), &script)?;
        let planned = plan_for_file(self.preset.clone(), Some(&picks), &video, &script)?;
        if !planned.picks_left_out.unmatched.is_empty() {
            return Err(NotQueued::TracksGone(planned.picks_left_out.unmatched));
        }
        Ok(Some(Prepared {
            script,
            video,
            plan: planned.plan,
            preset_left_out: planned.preset_left_out,
            picks_left_out: planned.picks_left_out,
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
            ..
        } = prepared;
        script.refuse_own_files(&plan.output_path, Some(&video))?;
        let all_fonts = video.fonts_with(&script);
        let ticks = FontTicks::new();
        let mut proof = None;
        let mut fonts = None;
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
            check.apply(&ticks, &mut plan);
            plan.input_hash = Some(input_hash(&plan, cancel)?);
            proof = FontProof::new(service, &Arc::new(inputs), &check, &ticks, &plan);
            fonts = Some(check);
        } else {
            unchecked(&all_fonts, &script.folder).apply(&ticks, &mut plan);
            plan.input_hash = Some(input_hash(&plan, cancel)?);
        }
        Ok(Ready {
            plan,
            script: Arc::new(script),
            all_fonts,
            fonts,
            proof,
            may_replace: false,
            confined_to,
        })
    }

    fn is_up_to_date(
        &self,
        made: &Path,
        plan: &MuxPlan,
        cancel: &AtomicBool,
    ) -> Result<bool, NotQueued> {
        let hashes = match read_input_hashes(&self.tools, made, Some(cancel)) {
            Err(MuxError::Cancelled) => return Err(MuxError::Cancelled.into()),
            hashes => hashes.unwrap_or_default(),
        };
        if hashes.is_empty() && !self.force {
            return Err(NotQueued::NotOurs(made.to_path_buf()));
        }
        Ok(plan
            .input_hash
            .as_ref()
            .is_some_and(|now| hashes.contains(now)))
    }
}

impl Prepared {
    pub(super) fn leaves_something_out(&self) -> bool {
        self.picks_left_out != PicksLeftOut::default() || self.preset_left_out != LeftOut::default()
    }

    pub(super) fn left_out(&self, cx: &App) -> Vec<SharedString> {
        let mut notes = text::left_out(self.preset_left_out, &self.picks_left_out, cx);
        let effects = &self.video.effects_left_out;
        notes.extend(text::hss_left_out(self.script.hss.as_ref(), effects, cx));
        notes
    }

    fn files_with_effects(&self) -> Vec<String> {
        let hss = self.script.hss.as_ref();
        let own = hss.filter(|hss| hss.effects_left_out > 0);
        let own = own.map(|_| self.script.title.clone());
        let others = self.video.effects_left_out.iter();
        let others = others.map(|(file, _)| text::name(file));
        own.into_iter().chain(others).collect()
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

    pub(super) fn run(
        &self,
        tools: &MkvToolNixTools,
        cancel: &AtomicBool,
        report: impl FnMut(&GuiMessage),
    ) -> Result<MuxRunOutcome, MuxError> {
        let check_the_fonts = |muxed: &Path| match &self.proof {
            Some(proof) => proof.check(tools, muxed, cancel),
            None => Ok(Vec::new()),
        };
        run_mkvmerge(
            tools,
            &self.plan,
            self.may_replace,
            Some(cancel),
            report,
            check_the_fonts,
        )
    }
}

impl From<Ready> for NewJob {
    fn from(ready: Ready) -> Self {
        Self {
            proves_fonts: ready.proof.is_some(),
            plan: ready.plan,
            script: ready.script,
            fonts: ready.all_fonts,
            may_replace: ready.may_replace,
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
    use super::*;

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
}
