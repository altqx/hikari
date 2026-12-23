use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hikari_document::SubtitleDocument;
use hikari_fonts::{FontAttachment, FontServicePort};
use hikari_hss::HssBlock;
use hikari_hss_session::{HssBinding, open_hss_file};

use hikari_matroska::mux::picks::PicksLeftOut;
use hikari_matroska::mux::{MkvToolNixTools, MuxError, MuxPlan, read_input_hashes};
use hikari_shell::OpenProject;

use super::fonts::{FontCheckError, FontInputs, FontTicks, check_fonts, unchecked};
use super::hashes::input_hash;
use super::hss::NotCompiled;
use super::picks::{FilePicks, PickedVideo};
use super::presets::AllowedPreset;
use super::queue::NewJob;
use super::{LeftOut, NotCopied, Planned, Script, plan_for_file, read_video};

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
    ToMux {
        job: Box<NewJob>,
        fonts_differ: bool,
    },
}

pub(super) enum NotQueued {
    NoVideo,
    TracksGone(Vec<String>),
    ChoicesLeftOut,
    /// A file that HikariSub didn't mux is in the output's place.
    NotOurs(PathBuf),
    NotCompiled(NotCompiled),
    Mux(MuxError),
    Fonts(FontCheckError),
}

impl From<MuxError> for NotQueued {
    fn from(why: MuxError) -> Self {
        Self::Mux(why)
    }
}

pub(super) struct Batch {
    pub episodes: Episodes,
    pub project: OpenProject,
    pub preset: AllowedPreset,
    pub tools: MkvToolNixTools,
    pub fonts: Option<(Arc<dyn FontServicePort>, Vec<FontAttachment>)>,
}

impl Batch {
    pub(super) fn look_at(&self, file: &Path, cancel: &AtomicBool) -> Result<Looked, NotQueued> {
        let root = &self.project.root;
        let bytes = fs::read(file).map_err(|error| MuxError::Unreadable {
            file: file.to_path_buf(),
            reason: error.to_string(),
        })?;
        let document = SubtitleDocument::new(open_hss_file(&bytes, file, Some(root)).document);
        let Some(binding) = HssBinding::of(&document) else {
            return Ok(Looked::NoRecipe);
        };
        let hss = binding.hss();
        let has_lines = hss.blocks.iter().any(|b| matches!(b, HssBlock::Line(_)));
        let picks = FilePicks::of_saved_hss(file, hss, &self.project);
        if !has_lines || picks.is_empty() {
            return Ok(Looked::NoRecipe);
        }
        let Some(PickedVideo::Here(video)) = picks.video() else {
            return Err(NotQueued::NoVideo);
        };
        let title = file.file_name().unwrap_or_default().to_string_lossy();
        let script = Script::of_hss(&document, title.into_owned(), Some(file.to_path_buf()));
        let script = script.map_err(|why| match why {
            NotCopied::Hss(why) => NotQueued::NotCompiled(why),
            NotCopied::Io(error) => NotQueued::Mux(MuxError::NotWritable {
                file: std::env::temp_dir(),
                reason: error.to_string(),
            }),
        })?;
        let video = read_video(&self.tools, video, &script)?;
        let Planned {
            mut plan,
            picks_left_out,
            preset_left_out,
            ..
        } = plan_for_file(self.preset.clone(), Some(&picks), &video, &script)?;
        if !picks_left_out.unmatched.is_empty() {
            return Err(NotQueued::TracksGone(picks_left_out.unmatched));
        }
        if picks_left_out != PicksLeftOut::default() || preset_left_out != LeftOut::default() {
            return Err(NotQueued::ChoicesLeftOut);
        }
        let made = made_before(&plan.output_path);
        if made.is_none() && self.episodes == Episodes::Changed {
            return Ok(Looked::NeverMade);
        }
        let ticks = FontTicks::new();
        let check = match &self.fonts {
            None => unchecked(&script),
            Some((service, in_folders)) => {
                let inputs = FontInputs::read(
                    &self.tools,
                    &video.source,
                    &plan,
                    &script.fonts,
                    &script.folder,
                    in_folders.clone(),
                    cancel,
                )?;
                check_fonts(service.as_ref(), &inputs, &plan, cancel).map_err(NotQueued::Fonts)?
            }
        };
        check.apply(&ticks, &mut plan);
        plan.input_hash = Some(input_hash(&plan, cancel)?);
        if let Some(made) = &made
            && self.is_up_to_date(made, &plan, cancel)?
        {
            return Ok(Looked::UpToDate);
        }
        let proves_fonts = self.fonts.is_some() && check.may_be_proven(&ticks);
        Ok(Looked::ToMux {
            fonts_differ: self.fonts.is_some() && !proves_fonts,
            job: Box::new(NewJob {
                plan,
                script: Arc::new(script),
                proves_fonts,
                may_replace: made.is_some(),
            }),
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
        if hashes.is_empty() {
            return Err(NotQueued::NotOurs(made.to_path_buf()));
        }
        Ok(plan
            .input_hash
            .as_ref()
            .is_some_and(|now| hashes.contains(now)))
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
