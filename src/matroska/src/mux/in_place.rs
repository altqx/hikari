use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::mux::check::{check_against_plan, flag_pairs};
use crate::mux::error::{not_writable, refuse_redirected_messages, unreadable};
use crate::mux::output::{FileStamp, OutputLock, follow_links};
use crate::mux::queue::MuxJobState;
use crate::mux::recipes::{bad_recipe, refuse_hss};
use crate::mux::runner::{MuxRunOutcome, partial_output_path};
use crate::mux::tool::{DONE_WITH_WARNINGS, TempFile, path_argument, run_to_its_end, tool_name};
use crate::mux::{
    ChapterSourceChoice, MkvToolNixTools, MuxAttachmentPlan, MuxError, MuxMismatch, MuxPlan,
    MuxSource, MuxTrackPlan, SourceAttachmentPlan, TrackFlag, TrackFlags, read_source,
};

const MATROSKA: &str = "Matroska";
const ROOM_FOR_HEADERS: u64 = 16 << 20;
const COPIED_AT_ONCE: u64 = 32 << 20;

/// One thing that editing a video in place changes in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoChange {
    /// Empty when the video has no title any more.
    Title(String),
    Track {
        id: u64,
        /// The track's place in the video, from 1.
        number: usize,
        what: TrackChange,
    },
    RemoveChapters,
    ReplaceChapters(PathBuf),
    RemoveAttachment {
        id: u64,
        name: String,
    },
    AddAttachment(MuxAttachmentPlan),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackChange {
    Name(String),
    Language(String),
    Flag(TrackFlag, bool),
}

/// What the user changed from `start` to `now`, as far as `video` isn't so already. `None` when
/// that needs a full mux.
pub fn changes_in_place(
    start: &MuxPlan,
    now: &MuxPlan,
    video: &Path,
    source: &MuxSource,
) -> Option<Vec<VideoChange>> {
    if !fits_in_place(now, video, source) {
        return None;
    }
    let mut changes = Vec::new();
    let title = |plan: &MuxPlan| plan.title.clone().unwrap_or_default();
    if title(now) != title(start) && title(now) != source.title.clone().unwrap_or_default() {
        changes.push(VideoChange::Title(title(now)));
    }
    let of_video = |plan: &MuxPlan| -> Vec<MuxTrackPlan> {
        let tracks = plan.tracks.iter().filter(|track| track.from_source);
        tracks.cloned().collect()
    };
    let before = of_video(start);
    for (at, (track, own)) in of_video(now).iter().zip(&source.tracks).enumerate() {
        let is_it = |other: &&MuxTrackPlan| other.source_track_id == track.source_track_id;
        let before = before.iter().find(is_it)?;
        let mut push = |what| {
            changes.push(VideoChange::Track {
                id: own.id,
                number: at + 1,
                what,
            });
        };
        let name = |track: &MuxTrackPlan| track.name.clone().unwrap_or_default();
        if name(track) != name(before) && name(track) != own.name.clone().unwrap_or_default() {
            push(TrackChange::Name(name(track)));
        }
        let language = |track: &MuxTrackPlan| {
            let set = track.language.clone().filter(|tag| !tag.is_empty());
            set.unwrap_or_else(|| "und".to_owned())
        };
        if language(track) != language(before) && language(track) != own.effective_language() {
            push(TrackChange::Language(language(track)));
        }
        let flags = flag_pairs(&track.flags, &own.flags);
        for ((flag, now, in_video), (_, before, _)) in
            flags.into_iter().zip(flag_pairs(&before.flags, &own.flags))
        {
            if let Some(on) = now.filter(|on| now != before && *on != in_video) {
                push(TrackChange::Flag(flag, on));
            }
        }
    }
    if now.chapters_choice != start.chapters_choice {
        match (now.chapters_choice, &now.chapters_file) {
            (ChapterSourceChoice::Hss, Some(file)) => {
                changes.push(VideoChange::ReplaceChapters(file.clone()));
            }
            (ChapterSourceChoice::None, _) if source.chapter_count > 0 => {
                changes.push(VideoChange::RemoveChapters);
            }
            _ => {}
        }
    }
    let was_kept = |gone: &SourceAttachmentPlan| {
        let mut before = start.source_attachments.iter();
        before.any(|old| old.keep && old.id == gone.id && old.source_file == gone.source_file)
    };
    let left_out = now.source_attachments.iter().filter(|one| !one.keep);
    for gone in left_out.filter(|gone| gone.source_file == video && was_kept(gone)) {
        changes.push(VideoChange::RemoveAttachment {
            id: gone.id,
            name: gone.name.clone(),
        });
    }
    let is_new = |added: &&MuxAttachmentPlan| {
        let mut before = start.attachments.iter();
        added.keep && before.all(|old| old.path != added.path)
    };
    changes.extend(now.attachments.iter().filter(is_new).map(|added| {
        let mime_type = added.written_mime_type(now.legacy_font_types).to_owned();
        VideoChange::AddAttachment(MuxAttachmentPlan {
            mime_type,
            ..added.clone()
        })
    }));
    Some(changes)
}

/// mkvpropedit replaces tags where mkvmerge adds to them, so tags need a full mux too.
fn fits_in_place(now: &MuxPlan, video: &Path, source: &MuxSource) -> bool {
    let kept = || now.tracks.iter().filter(|track| track.keep);
    let has_every_track = kept()
        .map(|track| (track.from_source, track.source_track_id))
        .eq(source.tracks.iter().map(|track| (true, track.id)));
    let is_header_only = |track: &MuxTrackPlan| {
        let plain = MuxTrackPlan {
            from_source: true,
            name: track.name.clone(),
            language: track.language.clone(),
            flags: track.flags,
            source_bytes: track.source_bytes,
            ..MuxTrackPlan::new(
                &track.source_file,
                track.source_track_id,
                track.track_type,
                &track.codec,
            )
        };
        *track == plain
    };
    let is_webm = video
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"));
    let mut attached = now.source_attachments.iter();
    source.container_type == MATROSKA
        && !is_webm
        && has_every_track
        && kept().all(is_header_only)
        && attached.all(|one| !one.keep || one.source_file == video)
        && now.global_tags_file.is_none()
        && now.segment_info_file.is_none()
        && now.additional_options.is_empty()
        && now.appended.is_empty()
        && now.split.is_none()
        && !now.webm_mode
        && !now.stop_after_video_ends
}

fn flag_property(flag: TrackFlag) -> &'static str {
    match flag {
        TrackFlag::Default => "flag-default",
        TrackFlag::Enabled => "flag-enabled",
        TrackFlag::Forced => "flag-forced",
        TrackFlag::HearingImpaired => "flag-hearing-impaired",
        TrackFlag::VisualImpaired => "flag-visual-impaired",
        TrackFlag::TextDescriptions => "flag-text-descriptions",
        TrackFlag::Original => "flag-original",
        TrackFlag::Commentary => "flag-commentary",
    }
}

fn flag_in(flags: &mut TrackFlags, flag: TrackFlag) -> &mut Option<bool> {
    match flag {
        TrackFlag::Default => &mut flags.default,
        TrackFlag::Enabled => &mut flags.enabled,
        TrackFlag::Forced => &mut flags.forced,
        TrackFlag::HearingImpaired => &mut flags.hearing_impaired,
        TrackFlag::VisualImpaired => &mut flags.visual_impaired,
        TrackFlag::TextDescriptions => &mut flags.text_descriptions,
        TrackFlag::Original => &mut flags.original,
        TrackFlag::Commentary => &mut flags.commentary,
    }
}

fn with_text(property: &str, text: &str) -> [String; 2] {
    if text.is_empty() {
        ["--delete".to_owned(), property.to_owned()]
    } else {
        ["--set".to_owned(), format!("{property}={text}")]
    }
}

/// An edit of `video`, which is as `source` says.
#[derive(Clone, Copy)]
pub struct InPlaceEdit<'a> {
    pub tools: &'a MkvToolNixTools,
    pub video: &'a Path,
    pub source: &'a MuxSource,
    pub changes: &'a [VideoChange],
}

impl InPlaceEdit<'_> {
    /// Makes the changes in a copy and checks it. Only then the copy takes the video's place.
    /// `on_copied` gets the copy's percentage, and until it is in place `cancel` leaves the video
    /// alone.
    pub fn run(
        &self,
        on_copied: impl FnMut(u8),
        cancel: &AtomicBool,
    ) -> Result<MuxRunOutcome, MuxError> {
        let file = follow_links(self.video)?;
        refuse_unless_replaceable(&file)?;
        let _only_this_edit = OutputLock::take(&partial_output_path(&file), self.video)?;
        let stamp = FileStamp::of(&file);
        let now = MuxSource {
            file_name: self.source.file_name.clone(),
            ..read_source(self.tools, &file, Some(cancel))?
        };
        let Some(stamp) = stamp.filter(|_| now == *self.source) else {
            return Err(self.video_changed());
        };
        let needed = room_for_edit(&file, self.changes)?;
        if let Some(Ok(free)) = file.parent().map(fs4::available_space)
            && free < needed
        {
            return Err(MuxError::NotEnoughSpace { needed, free });
        }
        let copy = Copy::of(&file, stamp.size, on_copied, cancel)?;
        let edited = self.edit_and_check(&copy.path)?;
        if edited.state() == MuxJobState::Failed {
            return Ok(edited);
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(MuxError::Cancelled);
        }
        if FileStamp::of(&file) != Some(stamp) {
            return Err(self.video_changed());
        }
        copy.take_the_place_of(&file)?;
        Ok(edited)
    }

    fn video_changed(&self) -> MuxError {
        MuxError::VideoChanged {
            file: self.video.to_path_buf(),
        }
    }

    fn edit_and_check(&self, file: &Path) -> Result<MuxRunOutcome, MuxError> {
        let program = self.tools.mkvpropedit.as_deref();
        let program = program.ok_or(MuxError::ToolMissing)?;
        let options = self.options(file)?;
        let options = serde_json::to_vec_pretty(&options).map_err(bad_recipe)?;
        let options = TempFile::write("json", &options)?;
        let answer = run_to_its_end(program, &[format!("@{}", path_argument(&options.path))])?;
        let said = answer.text();
        if answer.exit_code > DONE_WITH_WARNINGS {
            return Err(MuxError::ToolFailed {
                tool: tool_name(program),
                said,
            });
        }
        let has_warnings = answer.exit_code == DONE_WITH_WARNINGS;
        let warnings = said.lines().filter(|_| has_warnings);
        Ok(MuxRunOutcome {
            exit_code: answer.exit_code,
            final_output: self.video.to_path_buf(),
            partial_output: None,
            warnings: warnings.map(str::to_owned).collect(),
            errors: Vec::new(),
            mismatches: self.check(file)?,
            log_lines: Vec::new(),
            crc32: None,
            outputs: vec![self.video.to_path_buf()],
            other_parts: Vec::new(),
            old_parts: Vec::new(),
            whole_fonts: Vec::new(),
        })
    }

    fn options(&self, file: &Path) -> Result<Vec<String>, MuxError> {
        let mut options = ["--output-charset", "UTF-8"].map(str::to_owned).to_vec();
        options.push(path_argument(file));
        let mut gives_legacy_types = false;
        for change in self.changes {
            match change {
                VideoChange::Title(title) => {
                    options.extend(["--edit", "info"].map(str::to_owned));
                    options.extend(with_text("title", title));
                }
                VideoChange::Track { id, what, .. } => {
                    // mkvmerge's list leaves out tracks it can't read, but its ids count them.
                    options.extend(["--edit".to_owned(), format!("track:{}", id + 1)]);
                    options.extend(match what {
                        TrackChange::Name(name) => with_text("name", name),
                        TrackChange::Language(tag) => with_text("language", tag),
                        TrackChange::Flag(flag, on) => {
                            with_text(flag_property(*flag), if *on { "1" } else { "0" })
                        }
                    });
                }
                VideoChange::RemoveChapters => {
                    options.extend(["--chapters", ""].map(str::to_owned));
                }
                VideoChange::ReplaceChapters(chapters) => {
                    options.extend(["--chapters".to_owned(), path_argument(chapters)]);
                }
                VideoChange::RemoveAttachment { id, .. } => {
                    let mut own = self.source.attachments.iter();
                    let uid = own.find(|own| own.id == *id).and_then(|own| own.uid);
                    let selector = uid.map_or(id.to_string(), |uid| format!("={uid}"));
                    options.extend(["--delete-attachment".to_owned(), selector]);
                }
                VideoChange::AddAttachment(added) => {
                    refuse_hss(&added.path)?;
                    gives_legacy_types |= added.is_font && !added.mime_type.starts_with("font/");
                    options.extend(["--attachment-name".to_owned(), added.name.clone()]);
                    let mime_type = added.mime_type.clone();
                    options.extend(["--attachment-mime-type".to_owned(), mime_type]);
                    if let Some(description) = &added.description {
                        let description = description.clone();
                        options.extend(["--attachment-description".to_owned(), description]);
                    }
                    options.extend(["--add-attachment".to_owned(), path_argument(&added.path)]);
                }
            }
        }
        if gives_legacy_types {
            options.push("--enable-legacy-font-mime-types".to_owned());
        }
        refuse_redirected_messages(&options)?;
        Ok(options)
    }

    fn check(&self, file: &Path) -> Result<Vec<MuxMismatch>, MuxError> {
        let wanted = self.wanted();
        let mut mismatches = check_against_plan(self.tools, &wanted, file, None)?;
        if mismatches.is_empty() && wanted.title.as_deref() == Some("") {
            let found = read_source(self.tools, file, None)?.title;
            mismatches.extend(found.map(|found| MuxMismatch::Title {
                expected: String::new(),
                found,
            }));
        }
        Ok(mismatches)
    }

    fn wanted(&self) -> MuxPlan {
        let tracks = self.source.tracks.iter().map(|own| MuxTrackPlan {
            from_source: true,
            name: Some(own.name.clone().unwrap_or_default()),
            language: Some(own.effective_language().to_owned()),
            flags: own.flags,
            ..MuxTrackPlan::new(self.video, own.id, own.track_type, &own.codec)
        });
        let attachments = self.source.attachments.iter();
        let attachments = attachments.map(|own| SourceAttachmentPlan {
            source_file: self.video.to_path_buf(),
            id: own.id,
            name: own.file_name.clone(),
            size: own.size,
            keep: true,
        });
        let mut plan = MuxPlan {
            title: Some(self.source.title.clone().unwrap_or_default()),
            tracks: tracks.collect(),
            source_attachments: attachments.collect(),
            chapters_choice: ChapterSourceChoice::Video,
            ..MuxPlan::default()
        };
        for change in self.changes {
            match change {
                VideoChange::Title(title) => plan.title = Some(title.clone()),
                VideoChange::Track { id, what, .. } => {
                    let mut tracks = plan.tracks.iter_mut();
                    let Some(track) = tracks.find(|track| track.source_track_id == *id) else {
                        continue;
                    };
                    match what {
                        TrackChange::Name(name) => track.name = Some(name.clone()),
                        TrackChange::Language(tag) => track.language = Some(tag.clone()),
                        TrackChange::Flag(flag, on) => {
                            *flag_in(&mut track.flags, *flag) = Some(*on)
                        }
                    }
                }
                VideoChange::RemoveChapters => plan.chapters_choice = ChapterSourceChoice::None,
                VideoChange::ReplaceChapters(chapters) => {
                    plan.chapters_choice = ChapterSourceChoice::Hss;
                    plan.chapters_file = Some(chapters.clone());
                }
                VideoChange::RemoveAttachment { id, .. } => {
                    let own = plan.source_attachments.iter_mut();
                    own.filter(|own| own.id == *id)
                        .for_each(|own| own.keep = false);
                }
                VideoChange::AddAttachment(added) => plan.attachments.push(added.clone()),
            }
        }
        plan
    }
}

/// The free space that the edit's copy needs.
pub fn room_for_edit(video: &Path, changes: &[VideoChange]) -> Result<u64, MuxError> {
    let added = changes.iter().filter_map(|change| match change {
        VideoChange::AddAttachment(added) => Some(added.path.as_path()),
        VideoChange::ReplaceChapters(chapters) => Some(chapters.as_path()),
        _ => None,
    });
    let sizes = added.chain([video]).map(|file| {
        let meta = fs::metadata(file).map_err(unreadable(file))?;
        Ok(meta.len())
    });
    Ok(sizes.sum::<Result<u64, MuxError>>()? + ROOM_FOR_HEADERS)
}

/// Whether the video is also somewhere else under another name, which an edit doesn't change.
pub fn has_other_names(video: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        fs::metadata(video).is_ok_and(|meta| meta.nlink() > 1)
    }
    #[cfg(not(unix))]
    {
        let _ = video;
        false
    }
}

fn blocked(file: &Path, error: io::Error) -> MuxError {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    if cfg!(windows) && error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
        return MuxError::VideoInUse {
            file: file.to_path_buf(),
        };
    }
    not_writable(file)(error)
}

fn refuse_unless_replaceable(file: &Path) -> Result<(), MuxError> {
    let open = |options: &mut fs::OpenOptions| options.open(file).map(drop);
    open(File::options().write(true)).map_err(|error| blocked(file, error))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const DELETE: u32 = 0x0001_0000;
        open(File::options().access_mode(DELETE)).map_err(|error| blocked(file, error))?;
    }
    Ok(())
}

struct Copy {
    path: PathBuf,
}

impl Copy {
    fn of(
        file: &Path,
        size: u64,
        mut on_copied: impl FnMut(u8),
        cancel: &AtomicBool,
    ) -> Result<Self, MuxError> {
        let path = partial_output_path(&file.with_extension("edited.mkv"));
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(not_writable(&path)(error));
            }
            _ => {}
        }
        let mut video = File::open(file).map_err(unreadable(file))?;
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut written = options.open(&path).map_err(not_writable(&path))?;
        let copy = Self { path };
        let mut copied = 0;
        on_copied(0);
        while copied < size {
            if cancel.load(Ordering::SeqCst) {
                return Err(MuxError::Cancelled);
            }
            let mut piece = io::Read::take(&mut video, COPIED_AT_ONCE.min(size - copied));
            let read = io::copy(&mut piece, &mut written).map_err(not_writable(&copy.path))?;
            if read == 0 {
                return Err(unreadable(file)(ErrorKind::UnexpectedEof.into()));
            }
            copied += read;
            on_copied(u8::try_from(copied * 100 / size).unwrap_or(100));
        }
        Ok(copy)
    }

    fn take_the_place_of(&self, file: &Path) -> Result<(), MuxError> {
        let permissions = fs::metadata(file).map(|meta| meta.permissions());
        let permissions = permissions.map_err(unreadable(file))?;
        let written = File::options().write(true).open(&self.path);
        written
            .and_then(|written| {
                written.set_permissions(permissions)?;
                written.sync_all()
            })
            .map_err(not_writable(&self.path))?;
        fs::rename(&self.path, file).map_err(|error| blocked(file, error))?;
        let folder = file.parent().map(File::open);
        if let Some(Ok(folder)) = folder {
            let _ = folder.sync_all();
        }
        Ok(())
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::{SourceAttachment, SourceTrack, TrackType};

    #[test]
    fn a_copy_that_ends_early_is_not_used() {
        let name = format!("hikari-short-copy-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        let video = folder.join("ep04.mkv");
        fs::write(&video, "whole").unwrap();
        let copied = |size| Copy::of(&video, size, |_| {}, &AtomicBool::new(false)).map(drop);
        let (whole, short) = (copied(5), copied(6));
        let files = fs::read_dir(&folder).unwrap().count();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!((whole, files), (Ok(()), 1));
        assert!(short.is_err());
    }

    #[test]
    fn only_what_the_user_changed_is_written_into_the_video() {
        let video = Path::new("ep04.mkv");
        let other = Path::new("other.mkv");
        let track = |id, track_type| SourceTrack {
            id,
            track_type,
            codec: "any".into(),
            name: None,
            language_bcp47: Some("ja".into()),
            language_legacy: None,
            flags: TrackFlags {
                default: Some(true),
                ..TrackFlags::default()
            },
            pixel_width: None,
            pixel_height: None,
            bytes: None,
            minimum_timestamp_ns: None,
            from_earlier_hikarisub_mux: false,
        };
        let attachment = |id, name: &str| SourceAttachment {
            id,
            file_name: name.into(),
            content_type: "font/ttf".into(),
            description: None,
            size: 0,
            uid: None,
        };
        let source = MuxSource {
            supported: true,
            container_type: MATROSKA.into(),
            title: Some("Release".into()),
            tracks: vec![track(0, TrackType::Video), track(2, TrackType::Subtitles)],
            attachments: vec![attachment(1, "a.ttf"), attachment(2, "b.ttf")],
            chapter_count: 1,
            ..MuxSource::default()
        };
        let planned = |file: &Path, id, name: &str, keep| SourceAttachmentPlan {
            source_file: file.to_path_buf(),
            id,
            name: name.into(),
            size: 0,
            keep,
        };
        let start = MuxPlan {
            title: Some("From a template".into()),
            tracks: source
                .tracks
                .iter()
                .map(|own| MuxTrackPlan {
                    from_source: true,
                    language: Some("ja".into()),
                    flags: TrackFlags {
                        default: Some(own.id == 0),
                        ..TrackFlags::default()
                    },
                    ..MuxTrackPlan::new(video, own.id, own.track_type, &own.codec)
                })
                .collect(),
            source_attachments: vec![
                planned(video, 1, "a.ttf", true),
                planned(video, 2, "b.ttf", false),
            ],
            chapters_choice: ChapterSourceChoice::Video,
            ..MuxPlan::default()
        };
        let changes = |now: &MuxPlan| changes_in_place(&start, now, video, &source);
        assert_eq!(changes(&start), Some(Vec::new()));

        let mut now = start.clone();
        let of_other = planned(other, 1, "cover.jpg", false);
        now.source_attachments.push(of_other);
        assert_eq!(changes(&now), Some(Vec::new()));
        now.source_attachments[2].keep = true;
        assert_eq!(changes(&now), None);

        now.source_attachments[2].keep = false;
        now.source_attachments[0].keep = false;
        now.tracks[1].name = Some("Signs".into());
        now.tracks[1].flags.forced = Some(true);
        now.chapters_choice = ChapterSourceChoice::None;
        let track = |what| VideoChange::Track {
            id: 2,
            number: 2,
            what,
        };
        let expected = vec![
            track(TrackChange::Name("Signs".into())),
            track(TrackChange::Flag(TrackFlag::Forced, true)),
            VideoChange::RemoveChapters,
            VideoChange::RemoveAttachment {
                id: 1,
                name: "a.ttf".into(),
            },
        ];
        assert_eq!(changes(&now), Some(expected));

        let full_muxes: [fn(&mut MuxPlan); 5] = [
            |plan| plan.tracks[1].delay_ms = Some(40),
            |plan| plan.tracks[1].keep = false,
            |plan| plan.split = Some("size:1G".into()),
            |plan| plan.appended = vec!["ep04b.mkv".into()],
            |plan| plan.additional_options = vec!["--no-date".into()],
        ];
        for change in full_muxes {
            let mut now = start.clone();
            change(&mut now);
            assert_eq!(changes(&now), None, "{now:?}");
        }
    }
}
