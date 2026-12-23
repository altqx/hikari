use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{self, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crc32fast::Hasher as Crc32Hasher;

use crate::mux::check::check_against_plan;
use crate::mux::error::{not_writable, refuse_redirected_messages, unreadable};
use crate::mux::input_hash::tags_xml;
use crate::mux::output::{
    CRC_TOKEN, FileStamp, Move, OldParts, OutputLock, follow_links, likely_parts, move_all,
    numbered, parts_in_folder, recover_old_parts, refuse_subtitles_as_output,
};
use crate::mux::queue::MuxJobState;
use crate::mux::recipes::build_mkvmerge_options;
use crate::mux::split::keeps_only_some;
use crate::mux::tool::{
    DONE_WITH_WARNINGS, TempFile, path_argument, run_for_lines, run_to_its_end, tool_name,
};
use crate::mux::{
    MayReplace, MkvToolNixTools, MuxError, MuxMismatch, MuxPlan, MuxTrackPlan, TrackFlags,
    is_same_file,
};

/// Parsed line from `mkvmerge --gui-mode` stdout/stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuiMessage {
    Progress(u8),
    Warning(String),
    Error(String),
    Info(String),
}

/// Parses one output line from `mkvmerge --gui-mode`.
pub fn parse_gui_line(line: &str) -> GuiMessage {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("#GUI#progress ") {
        let num = rest
            .trim()
            .trim_end_matches('%')
            .parse::<u8>()
            .unwrap_or(0)
            .min(100);
        return GuiMessage::Progress(num);
    }
    if let Some(rest) = trimmed.strip_prefix("#GUI#warning ") {
        return GuiMessage::Warning(rest.trim().to_owned());
    }
    if let Some(rest) = trimmed.strip_prefix("#GUI#error ") {
        return GuiMessage::Error(rest.trim().to_owned());
    }
    GuiMessage::Info(trimmed.to_owned())
}

/// Outcome of running one `mkvmerge` job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxRunOutcome {
    pub exit_code: i32,
    /// Where the finished file is, or where it would have gone when the job failed.
    pub final_output: PathBuf,
    /// The unfinished file a failed job keeps.
    pub partial_output: Option<PathBuf>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    /// How the muxed file differs from the plan. Any entry means the job failed.
    pub mismatches: Vec<MuxMismatch>,
    pub log_lines: Vec<String>,
    pub crc32: Option<String>,
    /// Every file that was made, in their order. The unfinished ones when the job failed.
    pub outputs: Vec<PathBuf>,
    /// Files with the name of a further part, which this mux didn't make.
    pub other_parts: Vec<PathBuf>,
    /// Files that an earlier mux had moved out of the way before it was cut off.
    pub old_parts: Vec<PathBuf>,
    /// The fonts that are attached whole although the plan asks for subsets.
    pub whole_fonts: Vec<String>,
}

impl MuxRunOutcome {
    pub fn has_tool_warnings(&self) -> bool {
        self.exit_code == DONE_WITH_WARNINGS || !self.warnings.is_empty()
    }

    pub fn state(&self) -> MuxJobState {
        if self.exit_code > DONE_WITH_WARNINGS || !self.mismatches.is_empty() {
            MuxJobState::Failed
        } else if self.has_tool_warnings()
            || !self.other_parts.is_empty()
            || !self.old_parts.is_empty()
        {
            MuxJobState::DoneWithWarnings
        } else {
            MuxJobState::Done
        }
    }
}

const MOST_LOG_LINES: usize = 20_000;

/// Runs `mkvmerge` into `<name>.partial.mkv`, checks that file against the plan, and only then
/// puts it in the output's place (Q939/Q944/Q952).
///
/// A file that is already there stays untouched until that last step. When the output is a link,
/// the file it leads to is written and the link stays. A failed run or check keeps the partial
/// file, and a cancelled one removes it. `check_further` gets the partial file when it is as
/// planned, for checks this crate can't do.
pub fn run_mkvmerge(
    tools: &MkvToolNixTools,
    plan: &MuxPlan,
    may_replace: &MayReplace,
    cancel: Option<&AtomicBool>,
    on_message: impl FnMut(&GuiMessage),
    check_further: impl FnOnce(&Path) -> Result<Vec<MuxMismatch>, MuxError>,
) -> Result<MuxRunOutcome, MuxError> {
    if plan.output_path.as_os_str().is_empty() {
        return Err(MuxError::NoOutput);
    }
    let output = path::absolute(&plan.output_path).map_err(not_writable(&plan.output_path))?;
    refuse_subtitles_as_output(&output)?;
    let is_split = plan.has_numbered_parts();
    if is_split && has_number_pattern(&output) {
        return Err(MuxError::NumberInName { file: output });
    }
    let name_needs_crc = output.to_string_lossy().contains(CRC_TOKEN);
    plan.refuse_linked_parts()?;
    may_replace.refuse_others(tools, existing_files(plan)?, cancel)?;

    let partial = match is_split {
        true => partial_output_path(&output),
        false => partial_output_path(&follow_links(&output)?),
    };
    let mut staged_plan = plan.clone();
    staged_plan.output_path = partial.clone();
    let mut options = build_mkvmerge_options(&staged_plan, tools.version)?;
    refuse_input_as_output(&options, &output)?;
    refuse_input_as_output(&options, &partial)?;
    for file in &plan.existing_outputs() {
        refuse_input_as_output(&options, file)?;
    }

    if let Some(folder) = partial.parent() {
        fs::create_dir_all(folder).map_err(not_writable(folder))?;
    }
    let _only_this_mux = OutputLock::take(&partial, &output)?;
    let old_parts = match is_split {
        true => recover_old_parts(&partial, &output),
        false => OldParts::default(),
    };
    if old_parts.put_back {
        may_replace.refuse_others(tools, existing_files(plan)?, cancel)?;
    }
    let parts = parts_in_folder(&partial).into_iter().map(|(_, part)| part);
    for leftover in std::iter::once(partial.clone()).chain(parts) {
        match fs::remove_file(&leftover) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(not_writable(&leftover)(e)),
            _ => {}
        }
    }
    refuse_without_space(plan, &partial)?;
    let input_hash = plan
        .input_hash
        .as_ref()
        .map(|hash| TempFile::write("xml", tags_xml(hash).as_bytes()))
        .transpose()?;
    if let Some(tags) = &input_hash {
        options.push("--global-tags".to_owned());
        options.push(path_argument(&tags.path));
    }

    let job = StagedMux {
        tools,
        plan,
        options: &options,
        output,
        partial,
        is_split,
        name_needs_crc,
        may_replace,
        cancel,
    };
    let result = job.run(on_message, check_further);
    if matches!(&result, Err(why) if is_split || *why == MuxError::Cancelled) {
        for file in job.made() {
            let _ = fs::remove_file(file);
        }
    }
    result.map(|outcome| MuxRunOutcome {
        old_parts: old_parts.left,
        ..outcome
    })
}

fn existing_files(plan: &MuxPlan) -> Result<Vec<PathBuf>, MuxError> {
    let existing = plan.existing_outputs();
    match existing.iter().find(|file| file.is_dir()) {
        Some(folder) => Err(not_writable(folder)(ErrorKind::IsADirectory.into())),
        None => Ok(existing),
    }
}

struct StagedMux<'a> {
    tools: &'a MkvToolNixTools,
    plan: &'a MuxPlan,
    options: &'a [String],
    output: PathBuf,
    partial: PathBuf,
    is_split: bool,
    name_needs_crc: bool,
    may_replace: &'a MayReplace,
    cancel: Option<&'a AtomicBool>,
}

impl StagedMux<'_> {
    fn run(
        &self,
        mut on_message: impl FnMut(&GuiMessage),
        check_further: impl FnOnce(&Path) -> Result<Vec<MuxMismatch>, MuxError>,
    ) -> Result<MuxRunOutcome, MuxError> {
        let options = serde_json::to_vec_pretty(self.options).map_err(|e| MuxError::BadRecipe {
            reason: e.to_string(),
        })?;
        let options_file = TempFile::write("json", &options)?;
        let args = [
            "--gui-mode".to_owned(),
            "--output-charset".to_owned(),
            "UTF-8".to_owned(),
            format!("@{}", options_file.path.to_string_lossy()),
        ];
        let mut log_lines = Vec::new();
        let mut warnings = Vec::new();
        let mut errors = Vec::new();
        let exit_code = run_for_lines(&self.tools.mkvmerge, &args, self.cancel, |line| {
            if line.trim().is_empty() {
                return;
            }
            let message = parse_gui_line(line);
            if !matches!(message, GuiMessage::Progress(_)) && log_lines.len() < MOST_LOG_LINES {
                log_lines.push(line.to_owned());
                match &message {
                    GuiMessage::Warning(said) => warnings.push(said.clone()),
                    GuiMessage::Error(said) => errors.push(said.clone()),
                    GuiMessage::Progress(_) | GuiMessage::Info(_) => {}
                }
            }
            on_message(&message);
        })?;

        let mut outcome = MuxRunOutcome {
            exit_code,
            final_output: self.output.clone(),
            partial_output: None,
            warnings,
            errors,
            mismatches: Vec::new(),
            log_lines,
            crc32: None,
            outputs: Vec::new(),
            other_parts: Vec::new(),
            old_parts: Vec::new(),
            whole_fonts: Vec::new(),
        };
        let made = self.made();
        if exit_code <= DONE_WITH_WARNINGS {
            if made.is_empty() {
                let gone = unreadable(&self.partial)(ErrorKind::NotFound.into());
                outcome.mismatches.push(MuxMismatch::CouldNotCheck(gone));
            }
            for file in &made {
                let differs = check_against_plan(self.tools, self.plan, file, self.cancel)?;
                outcome.mismatches.extend(differs);
            }
            if let Some(first) = made.first().filter(|_| outcome.mismatches.is_empty()) {
                outcome.mismatches = match check_further(first) {
                    Err(e) if e != MuxError::Cancelled => vec![MuxMismatch::CouldNotCheck(e)],
                    result => result?,
                };
            }
        }
        if outcome.state() == MuxJobState::Failed {
            outcome.partial_output = made.first().cloned();
            outcome.outputs = made;
            return Ok(outcome);
        }

        let mut finished = Vec::with_capacity(made.len());
        for (at, file) in made.into_iter().enumerate() {
            let mut output = self.output.clone();
            if self.name_needs_crc {
                let crc32 = compute_file_crc32_hex(&file, self.cancel)?;
                output = output.to_string_lossy().replace(CRC_TOKEN, &crc32).into();
                outcome.crc32.get_or_insert(crc32);
            }
            if self.is_split {
                output = numbered(&output, at + 1);
            }
            finished.push((file, output));
        }
        self.put_in_place(&finished)?;
        outcome.outputs = finished.into_iter().map(|(_, output)| output).collect();
        if self.is_split {
            let parts = likely_parts(&self.output).into_iter().map(|(_, part)| part);
            let others = parts.filter(|part| !outcome.outputs.contains(part));
            outcome.other_parts = others.collect();
        }
        if let Some(first) = outcome.outputs.first() {
            outcome.final_output.clone_from(first);
        }
        Ok(outcome)
    }

    fn made(&self) -> Vec<PathBuf> {
        match self.is_split {
            true => {
                let parts = parts_in_folder(&self.partial).into_iter();
                parts.map(|(_, part)| part).collect()
            }
            false => self
                .partial
                .is_file()
                .then(|| self.partial.clone())
                .into_iter()
                .collect(),
        }
    }

    fn put_in_place(&self, finished: &[(PathBuf, PathBuf)]) -> Result<(), MuxError> {
        for (_, output) in finished {
            refuse_input_as_output(self.options, output)?;
            refuse_subtitles_as_output(output)?;
            if self.is_split && output.is_symlink() {
                return Err(MuxError::PartIsLink {
                    file: output.clone(),
                });
            }
            if output.is_dir() {
                return Err(not_writable(output)(ErrorKind::IsADirectory.into()));
            }
        }
        let there = || {
            let outputs = finished.iter().map(|(_, output)| output);
            let there = outputs.filter(|output| output.symlink_metadata().is_ok());
            there.cloned().collect::<Vec<PathBuf>>()
        };
        for (made, _) in finished.iter().filter(|_| !there().is_empty()) {
            fs::OpenOptions::new()
                .write(true)
                .open(made)
                .and_then(|file| file.sync_all())
                .map_err(not_writable(made))?;
        }
        let moves = finished.iter().map(|(made, output)| {
            let target = follow_links(output)?;
            Ok(Move {
                made: made.clone(),
                replaced: FileStamp::of(&target),
                target,
            })
        });
        let moves: Vec<Move> = moves.collect::<Result<_, MuxError>>()?;
        self.may_replace
            .refuse_others(self.tools, there(), self.cancel)?;
        if is_cancelled(self.cancel) {
            return Err(MuxError::Cancelled);
        }
        move_all(&moves)
    }
}

/// Whether mkvmerge would number the parts by a `%03d` in the name.
fn has_number_pattern(output: &Path) -> bool {
    let name = output.to_string_lossy();
    let mut after = name.split('%').skip(1);
    after.any(|rest| {
        rest.trim_start_matches(|c: char| c.is_ascii_digit())
            .starts_with('d')
    })
}

/// Stops a mux that can't fit before it fills the disk.
fn refuse_without_space(plan: &MuxPlan, partial: &Path) -> Result<(), MuxError> {
    let needed = least_output_bytes(plan);
    match partial.parent().map(fs4::available_space) {
        Some(Ok(free)) if free < needed => Err(MuxError::NotEnoughSpace { needed, free }),
        _ => Ok(()),
    }
}

/// A file counts whole only when it holds little besides its tracks and the size of everything
/// left out of it is known.
fn least_output_bytes(plan: &MuxPlan) -> u64 {
    if plan.split_or_option().is_some_and(keeps_only_some) {
        return 0;
    }
    let is_from_video =
        |track: &&MuxTrackPlan| Some(track.source_file.as_path()) == plan.video_file();
    let keeps_the_video = plan
        .tracks
        .iter()
        .filter(is_from_video)
        .all(|track| track.keep);
    let appended = plan.appended.iter().filter(|_| keeps_the_video);
    let appended = appended.filter_map(|file| size_when_packed_tightly(file));
    let from_tracks = plan.track_files().into_iter().map(|file| {
        let (kept, left_out): (Vec<_>, Vec<_>) = plan
            .tracks
            .iter()
            .filter(|track| track.source_file == file)
            .partition(|track| track.keep);
        let left_out_tracks: Option<u64> = left_out.iter().map(|track| track.source_bytes).sum();
        let left_out_attachments: u64 = plan
            .source_attachments
            .iter()
            .filter(|attachment| attachment.source_file == file && !attachment.keep)
            .map(|attachment| attachment.size)
            .sum();
        match (left_out_tracks, size_when_packed_tightly(file)) {
            (Some(tracks), Some(size)) => size.saturating_sub(tracks + left_out_attachments),
            _ => kept.iter().filter_map(|track| track.source_bytes).sum(),
        }
    });
    let attached = plan
        .attachments
        .iter()
        .filter(|attachment| attachment.keep)
        .filter_map(|attachment| Some(fs::metadata(&attachment.path).ok()?.len()));
    from_tracks.chain(attached).chain(appended).sum()
}

fn size_when_packed_tightly(file: &Path) -> Option<u64> {
    let mut opened = fs::File::open(file).ok()?;
    let mut start = [0; 8];
    opened.read_exact(&mut start).ok()?;
    let is_matroska = start.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]);
    let is_mp4 = start.ends_with(b"ftyp");
    (is_matroska || is_mp4).then_some(opened.metadata().ok()?.len())
}

const OPTIONS_WITH_FREE_TEXT: [&str; 5] = [
    "--output",
    "--title",
    "--track-name",
    "--attachment-name",
    "--attachment-description",
];

/// Compares every file the options can name, so tags, timestamps and free options count as inputs.
fn refuse_input_as_output(options: &[String], output: &Path) -> Result<(), MuxError> {
    let mut previous = "";
    for option in options {
        if !OPTIONS_WITH_FREE_TEXT.contains(&previous)
            && files_named_by(option).any(|file| is_same_file(file, output))
        {
            return Err(MuxError::OutputReplacesInput);
        }
        previous = option;
    }
    Ok(())
}

/// What an option can mean as a file: itself, after a track id, or after an append mark.
pub(super) fn files_named_by(option: &str) -> impl Iterator<Item = &Path> {
    let after_track_id = option.split_once(':').map_or("", |(_, rest)| rest);
    let after_mark = option.trim_start_matches(['=', '+']);
    [option, after_track_id, after_mark]
        .into_iter()
        .filter(|file| !file.is_empty())
        .map(Path::new)
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::SeqCst))
}

const STREAM_HASH_CHUNK_BYTES: usize = 64 * 1024;

/// Computes uppercase 8-hex-digit CRC-32 for a file (`{crc32}` output token).
pub fn compute_file_crc32_hex(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<String, MuxError> {
    let mut hasher = Crc32Hasher::new();
    read_in_chunks(path, cancel, |bytes| hasher.update(bytes))?;
    Ok(format!("{:08X}", hasher.finalize()))
}

pub(super) fn read_in_chunks(
    path: &Path,
    cancel: Option<&AtomicBool>,
    mut on_bytes: impl FnMut(&[u8]),
) -> Result<(), MuxError> {
    let mut file = fs::File::open(path).map_err(unreadable(path))?;
    let mut buf = vec![0u8; STREAM_HASH_CHUNK_BYTES];
    loop {
        if is_cancelled(cancel) {
            return Err(MuxError::Cancelled);
        }
        match file.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => on_bytes(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(unreadable(path)(e)),
        }
    }
}

/// Two outputs that differ only in their ending have an unfinished file each.
fn partial_output_path(output: &Path) -> PathBuf {
    let raw = output.to_string_lossy().replace(CRC_TOKEN, "PENDING");
    let raw = Path::new(&raw);
    let is_mkv = raw.extension().is_some_and(|ending| ending == "mkv");
    let stem = if is_mkv {
        raw.file_stem()
    } else {
        raw.file_name()
    };
    let stem = stem.map_or_else(|| "output".into(), |stem| stem.to_string_lossy());
    let file_name = format!("{stem}.partial.mkv");
    match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

/// One attachment mutation executed in place via `mkvpropedit` (used by B9 Edit-in-place and B7 #1660).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentEdit {
    Add {
        file_path: PathBuf,
        name: String,
        mime_type: String,
        description: Option<String>,
    },
    Replace {
        uid: u64,
        file_path: PathBuf,
        name: String,
        mime_type: String,
        description: Option<String>,
    },
    Delete {
        uid: u64,
    },
}

/// Builds the `mkvpropedit` argument list for [`AttachmentEdit`] mutations.
pub fn build_attachment_propedit_args(mkv_path: &Path, edits: &[AttachmentEdit]) -> Vec<String> {
    let mut args = vec![path_argument(mkv_path)];
    for edit in edits {
        match edit {
            AttachmentEdit::Add {
                file_path,
                name,
                mime_type,
                description,
            } => {
                args.push("--attachment-name".to_owned());
                args.push(name.clone());
                args.push("--attachment-mime-type".to_owned());
                args.push(mime_type.clone());
                if let Some(desc) = description {
                    args.push("--attachment-description".to_owned());
                    args.push(desc.clone());
                }
                args.push("--add-attachment".to_owned());
                args.push(file_path.to_string_lossy().into_owned());
            }
            AttachmentEdit::Replace {
                uid,
                file_path,
                name,
                mime_type,
                description,
            } => {
                args.push("--attachment-name".to_owned());
                args.push(name.clone());
                args.push("--attachment-mime-type".to_owned());
                args.push(mime_type.clone());
                if let Some(desc) = description {
                    args.push("--attachment-description".to_owned());
                    args.push(desc.clone());
                }
                args.push("--replace-attachment".to_owned());
                args.push(format!("={uid}:{}", file_path.to_string_lossy()));
            }
            AttachmentEdit::Delete { uid } => {
                args.push("--delete-attachment".to_owned());
                args.push(format!("={uid}"));
            }
        }
    }
    args
}

/// Applies attachment additions, replacements, or deletions in place via `mkvpropedit`.
pub fn edit_attachments_in_place(
    tools: &MkvToolNixTools,
    mkv_path: &Path,
    edits: &[AttachmentEdit],
) -> Result<(), MuxError> {
    if edits.is_empty() {
        return Ok(());
    }
    let args = build_attachment_propedit_args(mkv_path, edits);
    run_propedit(tools, &args)
}

/// Track header edits applied in place via `mkvpropedit` (Q943).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InPlaceTrackEdit {
    pub track_number_1based: u64,
    pub name: Option<String>,
    pub language_bcp47: Option<String>,
    pub flags: TrackFlags,
}

/// Builds `mkvpropedit` arguments for header-only in-place edits (sets explicit `flag-default` per Q943).
pub fn build_header_propedit_args(
    mkv_path: &Path,
    title: Option<&str>,
    tracks: &[InPlaceTrackEdit],
    chapters_file: Option<&Path>,
    attachments: &[AttachmentEdit],
) -> Vec<String> {
    let mut args = vec![path_argument(mkv_path)];
    if let Some(t) = title {
        args.push("--edit".to_owned());
        args.push("info".to_owned());
        args.push("--set".to_owned());
        args.push(format!("title={t}"));
    }
    for tr in tracks {
        args.push("--edit".to_owned());
        args.push(format!("track:{}", tr.track_number_1based));
        if let Some(name) = &tr.name {
            args.push("--set".to_owned());
            args.push(format!("name={name}"));
        }
        if let Some(lang) = &tr.language_bcp47 {
            args.push("--set".to_owned());
            args.push(format!("language={lang}"));
        }
        let def = if tr.flags.default.unwrap_or(false) {
            "1"
        } else {
            "0"
        };
        args.push("--set".to_owned());
        args.push(format!("flag-default={def}"));
        if let Some(e) = tr.flags.enabled {
            args.push("--set".to_owned());
            args.push(format!("flag-enabled={}", if e { "1" } else { "0" }));
        }
        if let Some(f) = tr.flags.forced {
            args.push("--set".to_owned());
            args.push(format!("flag-forced={}", if f { "1" } else { "0" }));
        }
    }
    if let Some(ch) = chapters_file {
        args.push("--chapters".to_owned());
        args.push(ch.to_string_lossy().into_owned());
    }
    if !attachments.is_empty() {
        let att_args = build_attachment_propedit_args(mkv_path, attachments);
        args.extend(att_args.into_iter().skip(1));
    }
    args
}

/// Runs `mkvpropedit` with header, chapter, and attachment mutations in place.
pub fn run_mkvpropedit_in_place(
    tools: &MkvToolNixTools,
    mkv_path: &Path,
    title: Option<&str>,
    tracks: &[InPlaceTrackEdit],
    chapters_file: Option<&Path>,
    attachments: &[AttachmentEdit],
) -> Result<(), MuxError> {
    let args = build_header_propedit_args(mkv_path, title, tracks, chapters_file, attachments);
    run_propedit(tools, &args)
}

fn run_propedit(tools: &MkvToolNixTools, args: &[String]) -> Result<(), MuxError> {
    let program = tools.mkvpropedit.as_deref().ok_or(MuxError::ToolMissing)?;
    refuse_redirected_messages(args)?;
    let out = run_to_its_end(program, args)?;
    if out.exit_code > DONE_WITH_WARNINGS {
        return Err(MuxError::ToolFailed {
            tool: tool_name(program),
            said: out.text(),
        });
    }
    Ok(())
}
