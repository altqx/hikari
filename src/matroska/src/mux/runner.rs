use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{self, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crc32fast::Hasher as Crc32Hasher;
use serde::{Deserialize, Serialize};

use crate::mux::check::check_against_plan;
use crate::mux::error::{not_writable, refuse_redirected_messages, unreadable};
use crate::mux::input_hash::tags_xml;
use crate::mux::recipes::build_mkvmerge_options;
use crate::mux::tool::{
    DONE_WITH_WARNINGS, TempFile, path_argument, run_for_lines, run_to_its_end, tool_name,
};
use crate::mux::{MkvToolNixTools, MuxError, MuxMismatch, MuxPlan, TrackFlags, is_same_file};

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
}

impl MuxRunOutcome {
    pub fn state(&self) -> MuxJobState {
        if self.exit_code > DONE_WITH_WARNINGS || !self.mismatches.is_empty() {
            MuxJobState::Failed
        } else if self.exit_code == DONE_WITH_WARNINGS || !self.warnings.is_empty() {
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
    allow_overwrite: bool,
    cancel: Option<&AtomicBool>,
    on_message: impl FnMut(&GuiMessage),
    check_further: impl FnOnce(&Path) -> Result<Vec<MuxMismatch>, MuxError>,
) -> Result<MuxRunOutcome, MuxError> {
    if plan.output_path.as_os_str().is_empty() {
        return Err(MuxError::NoOutput);
    }
    let output = path::absolute(&plan.output_path).map_err(not_writable(&plan.output_path))?;
    let name_needs_crc = output.to_string_lossy().contains(CRC_TOKEN);
    if !allow_overwrite && !name_needs_crc {
        refuse_existing(&output)?;
    }

    let partial = partial_output_path(&follow_links(&output)?);
    let mut staged_plan = plan.clone();
    staged_plan.output_path = partial.clone();
    let mut options = build_mkvmerge_options(&staged_plan, tools.version)?;
    if options.iter().any(|o| o == "--split") {
        return Err(MuxError::SplittingUnsupported);
    }
    refuse_input_as_output(&options, &output)?;
    refuse_input_as_output(&options, &partial)?;

    if let Some(folder) = partial.parent() {
        fs::create_dir_all(folder).map_err(not_writable(folder))?;
    }
    match fs::remove_file(&partial) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(not_writable(&partial)(e));
        }
        _ => {}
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
        name_needs_crc,
        allow_overwrite,
        cancel,
    };
    let result = job.run(on_message, check_further);
    if matches!(&result, Err(MuxError::Cancelled)) {
        let _ = fs::remove_file(&job.partial);
    }
    result
}

struct StagedMux<'a> {
    tools: &'a MkvToolNixTools,
    plan: &'a MuxPlan,
    options: &'a [String],
    output: PathBuf,
    partial: PathBuf,
    name_needs_crc: bool,
    allow_overwrite: bool,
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
        };
        if exit_code <= DONE_WITH_WARNINGS {
            outcome.mismatches =
                check_against_plan(self.tools, self.plan, &self.partial, self.cancel)?;
            if outcome.mismatches.is_empty() {
                outcome.mismatches = match check_further(&self.partial) {
                    Err(e) if e != MuxError::Cancelled => vec![MuxMismatch::CouldNotCheck(e)],
                    result => result?,
                };
            }
        }
        if outcome.state() == MuxJobState::Failed {
            outcome.partial_output = self.partial.is_file().then(|| self.partial.clone());
            return Ok(outcome);
        }

        if self.name_needs_crc {
            let crc32 = compute_file_crc32_hex(&self.partial, self.cancel)?;
            let name = self.output.to_string_lossy().replace(CRC_TOKEN, &crc32);
            outcome.final_output = PathBuf::from(name);
            outcome.crc32 = Some(crc32);
        }
        self.put_in_place(&outcome.final_output)?;
        Ok(outcome)
    }

    fn put_in_place(&self, output: &Path) -> Result<(), MuxError> {
        if is_cancelled(self.cancel) {
            return Err(MuxError::Cancelled);
        }
        refuse_input_as_output(self.options, output)?;
        if !self.allow_overwrite {
            refuse_existing(output)?;
        }
        let target = follow_links(output)?;
        if target.exists() {
            fs::OpenOptions::new()
                .write(true)
                .open(&self.partial)
                .and_then(|file| file.sync_all())
                .map_err(not_writable(&self.partial))?;
        }
        fs::rename(&self.partial, &target).map_err(not_writable(&target))
    }
}

fn follow_links(output: &Path) -> Result<PathBuf, MuxError> {
    const MOST_LINKS: usize = 40;
    let mut target = output.to_path_buf();
    for _ in 0..MOST_LINKS {
        let Ok(link) = fs::read_link(&target) else {
            return Ok(target);
        };
        target = target.parent().unwrap_or(Path::new("")).join(link);
    }
    Err(not_writable(output)(io::Error::from(
        ErrorKind::InvalidInput,
    )))
}

fn refuse_existing(output: &Path) -> Result<(), MuxError> {
    if fs::symlink_metadata(output).is_err() {
        return Ok(());
    }
    Err(MuxError::OutputExists {
        file: output.to_path_buf(),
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
    from_tracks.chain(attached).sum()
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

const CRC_TOKEN: &str = "{crc32}";
const STREAM_HASH_CHUNK_BYTES: usize = 64 * 1024;
const MAX_QUEUE_FILE_BYTES: u64 = 16 << 20;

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

fn partial_output_path(output: &Path) -> PathBuf {
    let raw = output.to_string_lossy().replace(CRC_TOKEN, "PENDING");
    let stem = Path::new(&raw)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_owned());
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

/// Lifecycle state of one job in [`MuxQueue`] (Q925/Q938).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuxJobState {
    Pending,
    Running,
    Done,
    DoneWithWarnings,
    Failed,
    Cancelled,
}

/// One queued mux job persisted across app restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxJob {
    pub id: u64,
    pub label: String,
    pub plan: MuxPlan,
    pub state: MuxJobState,
    pub progress: u8,
    pub warnings: Vec<String>,
    pub log: Vec<String>,
}

/// Persistent mux queue (saves across restarts and resets `Running` → `Pending`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxQueue {
    pub next_id: u64,
    pub jobs: Vec<MuxJob>,
}

impl MuxQueue {
    pub fn enqueue(&mut self, label: impl Into<String>, plan: MuxPlan) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.push(MuxJob {
            id,
            label: label.into(),
            plan,
            state: MuxJobState::Pending,
            progress: 0,
            warnings: Vec::new(),
            log: Vec::new(),
        });
        id
    }

    pub fn active_count(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| matches!(j.state, MuxJobState::Pending | MuxJobState::Running))
            .count()
    }

    pub fn clear_finished(&mut self) {
        self.jobs.retain(|j| {
            !matches!(
                j.state,
                MuxJobState::Done | MuxJobState::DoneWithWarnings | MuxJobState::Cancelled
            )
        });
    }

    /// Removes and returns a job so the Mux window can edit it again.
    pub fn take_for_edit(&mut self, id: u64) -> Option<MuxJob> {
        let pos = self.jobs.iter().position(|j| j.id == id)?;
        Some(self.jobs.remove(pos))
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), MuxError> {
        let json = serde_json::to_vec_pretty(self).map_err(bad_queue_file)?;
        let staged = path.with_extension("json.new");
        fs::write(&staged, json)
            .and_then(|()| fs::rename(&staged, path))
            .map_err(not_writable(path))
    }

    /// Loads a persisted queue, resetting any `Running` job back to `Pending` per Q925.
    pub fn load_from_path(path: &Path) -> Result<Self, MuxError> {
        let file = fs::File::open(path).map_err(unreadable(path))?;
        let mut bytes = Vec::new();
        file.take(MAX_QUEUE_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(unreadable(path))?;
        if bytes.len() as u64 > MAX_QUEUE_FILE_BYTES {
            return Err(bad_queue_file("too large"));
        }
        let mut q: Self = serde_json::from_slice(&bytes).map_err(bad_queue_file)?;
        for job in &mut q.jobs {
            if job.state == MuxJobState::Running {
                job.state = MuxJobState::Pending;
                job.progress = 0;
            }
        }
        Ok(q)
    }
}

fn bad_queue_file(reason: impl std::fmt::Display) -> MuxError {
    MuxError::BadQueueFile {
        reason: reason.to_string(),
    }
}

/// Parsed `hikarisub mux` CLI arguments (ADR 0037 / docs/ux/mkv-mux.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxCliCommand {
    Single {
        input: PathBuf,
        output: Option<PathBuf>,
        preset: Option<String>,
        force: bool,
        dry_run: bool,
        trust: bool,
    },
    All {
        folder: Option<PathBuf>,
        force: bool,
        jobs: u8,
        dry_run: bool,
    },
    Changed {
        folder: Option<PathBuf>,
        jobs: u8,
        dry_run: bool,
    },
    ExportRecipe {
        input: PathBuf,
        output: Option<PathBuf>,
    },
    ImportMtxcfg {
        input: PathBuf,
        output: PathBuf,
    },
}

/// Parses arguments after `hikarisub mux`.
pub fn parse_mux_cli_args(args: &[String]) -> Result<MuxCliCommand, MuxError> {
    let mut all = false;
    let mut changed = false;
    let mut export_recipe = false;
    let mut import_mtxcfg = false;
    let mut force = false;
    let mut dry_run = false;
    let mut trust = false;
    let mut jobs: u8 = 1;
    let mut output: Option<PathBuf> = None;
    let mut preset: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--all" => all = true,
            "--changed" => changed = true,
            "--export-recipe" => export_recipe = true,
            "--import-mtxcfg" => import_mtxcfg = true,
            "--force" => force = true,
            "--dry-run" => dry_run = true,
            "--trust" => trust = true,
            option @ ("-o" | "--output" | "--preset" | "--jobs") => {
                i += 1;
                let value = args.get(i).ok_or_else(|| missing_after(option))?;
                match option {
                    "--preset" => preset = Some(value.clone()),
                    "--jobs" => {
                        jobs = value
                            .parse()
                            .ok()
                            .filter(|jobs| (1..=4).contains(jobs))
                            .ok_or_else(|| bad_argument(value))?;
                    }
                    _ => output = Some(PathBuf::from(value)),
                }
            }
            other if other.starts_with('-') => return Err(bad_argument(other)),
            other => positional.push(other.to_owned()),
        }
        i += 1;
    }

    if all {
        return Ok(MuxCliCommand::All {
            folder: positional.first().map(PathBuf::from),
            force,
            jobs,
            dry_run,
        });
    }
    if changed {
        return Ok(MuxCliCommand::Changed {
            folder: positional.first().map(PathBuf::from),
            jobs,
            dry_run,
        });
    }
    if export_recipe {
        let input = positional
            .first()
            .map(PathBuf::from)
            .ok_or_else(|| missing_after("--export-recipe"))?;
        return Ok(MuxCliCommand::ExportRecipe { input, output });
    }
    if import_mtxcfg {
        let input = positional
            .first()
            .map(PathBuf::from)
            .ok_or_else(|| missing_after("--import-mtxcfg"))?;
        let out = output.ok_or_else(|| missing_after("-o"))?;
        return Ok(MuxCliCommand::ImportMtxcfg { input, output: out });
    }
    let input = positional
        .first()
        .map(PathBuf::from)
        .ok_or_else(|| missing_after("mux"))?;
    Ok(MuxCliCommand::Single {
        input,
        output,
        preset,
        force,
        dry_run,
        trust,
    })
}

fn missing_after(argument: &str) -> MuxError {
    MuxError::MissingArgument {
        after: argument.to_owned(),
    }
}

fn bad_argument(argument: &str) -> MuxError {
    MuxError::BadArgument {
        argument: argument.to_owned(),
    }
}
