use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{self, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use crc32fast::Hasher as Crc32Hasher;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mux::chapters::{ChapterAtom, ChapterSet, parse_chapters_xml};
use crate::mux::recipes::build_mkvmerge_options;
use crate::mux::tool::{
    DONE_WITH_WARNINGS, OptionsFile, ask, cancelled, path_argument, run_for_lines, run_to_its_end,
};
use crate::mux::{
    ChapterSourceChoice, MIN_MKVTOOLNIX_VERSION, MkvToolNixTools, MkvToolNixVersion,
    MuxAttachmentPlan, MuxError, MuxPlan, MuxProblem, MuxSource, SourceAttachment, SourceTrack,
    TrackFlags, is_same_file, parse_mkvmerge_version, read_chapters, read_source,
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
    /// How the muxed file differs from the plan. Any entry means the job failed.
    pub mismatches: Vec<String>,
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

/// Checks `mkvmerge --version` and verifies it meets [`MIN_MKVTOOLNIX_VERSION`] (`54.0.0`).
pub fn check_mkvmerge_version(tools: &MkvToolNixTools) -> Result<MkvToolNixVersion, MuxError> {
    let out = ask(&tools.mkvmerge, &["--version".to_owned()], None)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let version = parse_mkvmerge_version(&text).ok_or_else(|| {
        MuxError::new(
            MuxProblem::ProcessFailed,
            format!("Could not parse mkvmerge version from: {}", text.trim()),
        )
    })?;
    if version < MIN_MKVTOOLNIX_VERSION {
        return Err(MuxError::new(
            MuxProblem::ToolTooOld,
            format!(
                "MKVToolNix {version} is too old; HikariSub requires MKVToolNix {MIN_MKVTOOLNIX_VERSION} or newer."
            ),
        ));
    }
    Ok(version)
}

const MOST_LOG_LINES: usize = 20_000;

/// Runs `mkvmerge` into `<name>.partial.mkv`, checks that file against the plan, and only then
/// puts it in the output's place (Q939/Q944/Q952).
///
/// A file that is already there stays untouched until that last step. A failed run or check keeps
/// the partial file, and a cancelled one removes it.
pub fn run_mkvmerge(
    tools: &MkvToolNixTools,
    plan: &MuxPlan,
    allow_overwrite: bool,
    cancel: Option<&AtomicBool>,
    on_message: impl FnMut(&GuiMessage),
) -> Result<MuxRunOutcome, MuxError> {
    let output = path::absolute(&plan.output_path).map_err(|e| {
        MuxError::new(
            MuxProblem::InvalidInput,
            format!("Can't write to {}: {e}", plan.output_path.display()),
        )
    })?;
    let name_needs_crc = output.to_string_lossy().contains(CRC_TOKEN);
    if !allow_overwrite && !name_needs_crc {
        refuse_existing(&output)?;
    }

    let partial = partial_output_path(&output);
    let mut staged_plan = plan.clone();
    staged_plan.output_path = partial.clone();
    let options = build_mkvmerge_options(&staged_plan)?;
    if options.iter().any(|o| o == "--split") {
        return Err(MuxError::new(
            MuxProblem::InvalidInput,
            "Splitting the output isn't supported yet.",
        ));
    }
    refuse_input_as_output(&options, &output)?;
    refuse_input_as_output(&options, &partial)?;

    if let Some(folder) = partial.parent() {
        fs::create_dir_all(folder).map_err(failed("Could not create the output folder"))?;
    }
    match fs::remove_file(&partial) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(failed("Could not remove the old partial file")(e));
        }
        _ => {}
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
    let result = job.run(on_message);
    if matches!(&result, Err(e) if e.problem == MuxProblem::Cancelled) {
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
    fn run(&self, mut on_message: impl FnMut(&GuiMessage)) -> Result<MuxRunOutcome, MuxError> {
        let options_file = OptionsFile::write(self.options)
            .map_err(failed("Could not write mkvmerge's options"))?;
        let args = [
            "--gui-mode".to_owned(),
            "--output-charset".to_owned(),
            "UTF-8".to_owned(),
            format!("@{}", options_file.path.to_string_lossy()),
        ];
        let mut log_lines = Vec::new();
        let mut warnings = Vec::new();
        let exit_code = run_for_lines(&self.tools.mkvmerge, &args, self.cancel, |line| {
            if line.trim().is_empty() {
                return;
            }
            let message = parse_gui_line(line);
            if !matches!(message, GuiMessage::Progress(_)) && log_lines.len() < MOST_LOG_LINES {
                log_lines.push(line.to_owned());
                if let GuiMessage::Warning(warning) = &message {
                    warnings.push(warning.clone());
                }
            }
            on_message(&message);
        })?;

        let mut outcome = MuxRunOutcome {
            exit_code,
            final_output: self.output.clone(),
            partial_output: None,
            warnings,
            mismatches: Vec::new(),
            log_lines,
            crc32: None,
        };
        if exit_code <= DONE_WITH_WARNINGS {
            outcome.mismatches = self.check()?;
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

    fn check(&self) -> Result<Vec<String>, MuxError> {
        let read_back = || -> Result<Vec<String>, MuxError> {
            let actual = read_source(self.tools, &self.partial, self.cancel)?;
            let expected_chapters = expected_chapters(self.tools, self.plan, self.cancel)?;
            let actual_chapters = expected_chapters
                .is_some()
                .then(|| read_chapters(self.tools, &self.partial, self.cancel))
                .transpose()?;
            Ok(verify_muxed_output(
                self.plan,
                &actual,
                expected_chapters.as_ref(),
                actual_chapters.as_ref(),
            ))
        };
        match read_back() {
            Err(e) if e.problem != MuxProblem::Cancelled => {
                Ok(vec![format!("The muxed file could not be checked: {e}")])
            }
            result => result,
        }
    }

    fn put_in_place(&self, output: &Path) -> Result<(), MuxError> {
        if is_cancelled(self.cancel) {
            return Err(cancelled());
        }
        refuse_input_as_output(self.options, output)?;
        if !self.allow_overwrite {
            refuse_existing(output)?;
        }
        if output.exists() {
            fs::OpenOptions::new()
                .write(true)
                .open(&self.partial)
                .and_then(|file| file.sync_all())
                .map_err(failed("Could not finish writing the muxed file"))?;
        }
        fs::rename(&self.partial, output).map_err(|e| {
            MuxError::new(
                MuxProblem::ProcessFailed,
                format!(
                    "Could not move {} to {}: {e}",
                    self.partial.display(),
                    output.display()
                ),
            )
        })
    }
}

fn refuse_existing(output: &Path) -> Result<(), MuxError> {
    if fs::symlink_metadata(output).is_err() {
        return Ok(());
    }
    Err(MuxError::new(
        MuxProblem::OutputExists,
        format!("{} already exists.", output.display()),
    ))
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
        let after_track_id = option.split_once(':').map_or("", |(_, rest)| rest);
        let after_marker = option.trim_start_matches(['=', '+']);
        if !OPTIONS_WITH_FREE_TEXT.contains(&previous)
            && [option.as_str(), after_track_id, after_marker]
                .iter()
                .any(|file| !file.is_empty() && is_same_file(Path::new(file), output))
        {
            return Err(MuxError::new(
                MuxProblem::OutputReplacesInput,
                "The output would replace an input.",
            ));
        }
        previous = option;
    }
    Ok(())
}

/// The chapters the muxed file must have, or `None` when the plan alone can't tell.
fn expected_chapters(
    tools: &MkvToolNixTools,
    plan: &MuxPlan,
    cancel: Option<&AtomicBool>,
) -> Result<Option<ChapterSet>, MuxError> {
    let set_by_hand = plan
        .additional_options
        .iter()
        .chain(plan.tracks.iter().flat_map(|t| &t.additional_options))
        .any(|o| o.contains("chapter"));
    if set_by_hand {
        return Ok(None);
    }
    match (plan.chapters_choice, &plan.chapters_file) {
        (ChapterSourceChoice::None, _) | (ChapterSourceChoice::Hss, None) => {
            Ok(Some(ChapterSet::default()))
        }
        (ChapterSourceChoice::Hss, Some(file)) => {
            let written = fs::read(file).map_err(failed("Could not read the chapters file"))?;
            let is_xml = String::from_utf8_lossy(&written)
                .trim_start_matches('\u{FEFF}')
                .trim_start()
                .starts_with('<');
            is_xml.then(|| parse_chapters_xml(&written)).transpose()
        }
        (ChapterSourceChoice::Video, _) => match plan.tracks.first() {
            Some(video) if is_matroska(&video.source_file) => {
                read_chapters(tools, &video.source_file, cancel).map(Some)
            }
            _ => Ok(None),
        },
    }
}

fn is_matroska(file: &Path) -> bool {
    const EBML_MAGIC: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
    let mut start = [0; 4];
    fs::File::open(file)
        .and_then(|mut f| f.read_exact(&mut start))
        .is_ok_and(|()| start == EBML_MAGIC)
}

fn failed(what: &str) -> impl Fn(std::io::Error) -> MuxError + '_ {
    move |e| MuxError::new(MuxProblem::ProcessFailed, format!("{what}: {e}"))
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

fn read_in_chunks(
    path: &Path,
    cancel: Option<&AtomicBool>,
    mut on_bytes: impl FnMut(&[u8]),
) -> Result<(), MuxError> {
    let unreadable = |e| {
        MuxError::new(
            MuxProblem::InvalidInput,
            format!("Could not read {}: {e}", path.display()),
        )
    };
    let mut file = fs::File::open(path).map_err(unreadable)?;
    let mut buf = vec![0u8; STREAM_HASH_CHUNK_BYTES];
    loop {
        if is_cancelled(cancel) {
            return Err(cancelled());
        }
        match file.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => on_bytes(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(unreadable(e)),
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
    let out = run_to_its_end(&tools.mkvpropedit, args)?;
    if out.exit_code > DONE_WITH_WARNINGS {
        return Err(MuxError::new(
            MuxProblem::ProcessFailed,
            format!("mkvpropedit failed: {}", out.text()),
        ));
    }
    Ok(())
}

/// Compares read-back [`MuxSource`] (from `mkvmerge -J`) and optional [`ChapterSet`] against `plan` (Q944).
///
/// Returns an empty vector when everything matches, or one human-readable message per mismatch.
pub fn verify_muxed_output(
    plan: &MuxPlan,
    actual: &MuxSource,
    expected_chapters: Option<&ChapterSet>,
    actual_chapters: Option<&ChapterSet>,
) -> Vec<String> {
    let mut mismatches = Vec::new();

    if let Some(expected_title) = &plan.title
        && !expected_title.is_empty()
        && !plan.additional_options.iter().any(|o| o == "--title")
        && actual.title.as_deref() != Some(expected_title.as_str())
    {
        mismatches.push(format!(
            "Title: expected `{expected_title}`, found `{}`.",
            actual.title.as_deref().unwrap_or("")
        ));
    }

    let kept_tracks: Vec<_> = plan.tracks.iter().filter(|t| t.keep).collect();
    if kept_tracks.len() != actual.tracks.len() {
        mismatches.push(format!(
            "Track count: expected {}, found {}.",
            kept_tracks.len(),
            actual.tracks.len()
        ));
    }
    for (idx, (exp, got)) in kept_tracks.iter().zip(actual.tracks.iter()).enumerate() {
        let n = idx + 1;
        if exp.track_type != got.track_type {
            mismatches.push(format!(
                "Track {n}: type expected {:?}, found {:?}.",
                exp.track_type, got.track_type
            ));
        }
        if let Some(exp_name) = &exp.name
            && got.name.as_deref().unwrap_or_default() != exp_name
        {
            mismatches.push(format!(
                "Track {n}: name expected `{exp_name}`, found `{}`.",
                got.name.as_deref().unwrap_or("")
            ));
        }
        if let Some(exp_lang) = &exp.language
            && !exp_lang.is_empty()
            && !language_fits(exp_lang, got)
        {
            mismatches.push(format!(
                "Track {n}: language expected `{exp_lang}`, found `{}`.",
                got.effective_language()
            ));
        }
        for (flag, wanted, found) in flag_pairs(&exp.flags, &got.flags) {
            if let Some(wanted) = wanted
                && wanted != found
            {
                mismatches.push(format!(
                    "Track {n}: {flag} flag expected `{wanted}`, found `{found}`."
                ));
            }
        }
    }

    for att in plan.attachments.iter().filter(|a| a.keep) {
        if !actual.attachments.iter().any(|a| a.file_name == att.name) {
            mismatches.push(format!("Attachment `{}` missing from output.", att.name));
        } else if !actual
            .attachments
            .iter()
            .any(|got| attachment_fits(att, plan.legacy_font_types, got))
        {
            mismatches.push(format!(
                "Attachment `{}`: another type or size than planned.",
                att.name
            ));
        }
    }

    if let (Some(expected), Some(found)) = (expected_chapters, actual_chapters) {
        let (expected, found) = (chapter_outline(expected), chapter_outline(found));
        if expected.len() != found.len() {
            mismatches.push(format!(
                "Chapters: expected {} editions, found {}.",
                expected.len(),
                found.len()
            ));
        } else {
            for (idx, (expected, found)) in expected.iter().zip(&found).enumerate() {
                if expected != found {
                    mismatches.push(format!(
                        "Chapters: edition {} has other times or titles than planned.",
                        idx + 1
                    ));
                }
            }
        }
    }

    mismatches
}

/// mkvmerge writes the canonical tag, so `zh-yue` becomes `yue`, and `fra` becomes `fr` with the
/// legacy code `fre`.
fn language_fits(expected: &str, got: &SourceTrack) -> bool {
    let expected = expected.to_ascii_lowercase();
    let found = got.effective_language().to_ascii_lowercase();
    let primary = expected.split('-').next().unwrap_or_default();
    let legacy = BIBLIOGRAPHIC_CODES
        .iter()
        .find(|(terminology, _)| *terminology == primary)
        .map_or(primary, |(_, bibliographic)| bibliographic);
    found == expected
        || expected.ends_with(&format!("-{found}"))
        || got.language_legacy.as_deref() == Some(legacy)
}

/// ISO 639-2 languages with two codes. Matroska's legacy language element has the second one.
const BIBLIOGRAPHIC_CODES: [(&str, &str); 20] = [
    ("bod", "tib"),
    ("ces", "cze"),
    ("cym", "wel"),
    ("deu", "ger"),
    ("ell", "gre"),
    ("eus", "baq"),
    ("fas", "per"),
    ("fra", "fre"),
    ("hye", "arm"),
    ("isl", "ice"),
    ("kat", "geo"),
    ("mkd", "mac"),
    ("mri", "mao"),
    ("msa", "may"),
    ("mya", "bur"),
    ("nld", "dut"),
    ("ron", "rum"),
    ("slk", "slo"),
    ("sqi", "alb"),
    ("zho", "chi"),
];

/// Flags absent from the file have Matroska's default: on for default and enabled, else off.
fn flag_pairs(wanted: &TrackFlags, found: &TrackFlags) -> [(&'static str, Option<bool>, bool); 8] {
    let off = |flag: Option<bool>| flag.unwrap_or(false);
    let on = |flag: Option<bool>| flag.unwrap_or(true);
    [
        ("default", wanted.default, on(found.default)),
        ("enabled", wanted.enabled, on(found.enabled)),
        ("forced", wanted.forced, off(found.forced)),
        (
            "hearing impaired",
            wanted.hearing_impaired,
            off(found.hearing_impaired),
        ),
        (
            "visual impaired",
            wanted.visual_impaired,
            off(found.visual_impaired),
        ),
        (
            "text descriptions",
            wanted.text_descriptions,
            off(found.text_descriptions),
        ),
        ("original", wanted.original, off(found.original)),
        ("commentary", wanted.commentary, off(found.commentary)),
    ]
}

fn attachment_fits(planned: &MuxAttachmentPlan, legacy: bool, got: &SourceAttachment) -> bool {
    got.file_name == planned.name
        && got.content_type == planned.written_mime_type(legacy)
        && fs::metadata(&planned.path).is_ok_and(|file| file.len() == got.size)
}

type ChapterOutline<'a> = Vec<(u64, usize, Vec<&'a str>)>;

fn chapter_outline(chapters: &ChapterSet) -> Vec<ChapterOutline<'_>> {
    fn visit<'a>(atoms: &'a [ChapterAtom], depth: usize, outline: &mut ChapterOutline<'a>) {
        for atom in atoms {
            let titles = atom.displays.iter().map(|d| d.title.as_str()).collect();
            outline.push((atom.start_ns, depth, titles));
            visit(&atom.children, depth + 1, outline);
        }
    }
    chapters
        .editions
        .iter()
        .filter(|edition| !edition.atoms.is_empty())
        .map(|edition| {
            let mut outline = Vec::new();
            visit(&edition.atoms, 0, &mut outline);
            outline.sort();
            outline
        })
        .collect()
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
        let json = serde_json::to_string_pretty(self).map_err(|e| {
            MuxError::new(MuxProblem::InvalidInput, format!("Queue encode error: {e}"))
        })?;
        let staged = path.with_extension("json.new");
        fs::write(&staged, json)
            .and_then(|()| fs::rename(&staged, path))
            .map_err(failed("Queue write error"))
    }

    /// Loads a persisted queue, resetting any `Running` job back to `Pending` per Q925.
    pub fn load_from_path(path: &Path) -> Result<Self, MuxError> {
        let file = fs::File::open(path).map_err(|e| {
            MuxError::new(MuxProblem::ProcessFailed, format!("Queue read error: {e}"))
        })?;
        let mut bytes = Vec::new();
        file.take(MAX_QUEUE_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| {
                MuxError::new(MuxProblem::ProcessFailed, format!("Queue read error: {e}"))
            })?;
        if bytes.len() as u64 > MAX_QUEUE_FILE_BYTES {
            return Err(MuxError::new(
                MuxProblem::InvalidInput,
                format!("Queue file exceeds {MAX_QUEUE_FILE_BYTES} bytes."),
            ));
        }
        let mut q: Self = serde_json::from_slice(&bytes).map_err(|e| {
            MuxError::new(MuxProblem::InvalidInput, format!("Queue decode error: {e}"))
        })?;
        for job in &mut q.jobs {
            if job.state == MuxJobState::Running {
                job.state = MuxJobState::Pending;
                job.progress = 0;
            }
        }
        Ok(q)
    }
}

/// Cached SHA-256 entry keyed by `(size, mtime_ns)` so `Mux changed` skips hashing unchanged videos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedFileHash {
    pub size: u64,
    pub mtime_ns: u128,
    pub sha256_hex: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoHashCache {
    pub entries: BTreeMap<String, CachedFileHash>,
}

impl VideoHashCache {
    pub fn hash_file(
        &mut self,
        path: &Path,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, MuxError> {
        let meta = fs::metadata(path).map_err(|e| {
            MuxError::new(
                MuxProblem::InvalidInput,
                format!("Could not stat {}: {e}", path.display()),
            )
        })?;
        let size = meta.len();
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = path.to_string_lossy().into_owned();
        if let Some(cached) = self.entries.get(&key)
            && cached.size == size
            && cached.mtime_ns == mtime_ns
        {
            return Ok(cached.sha256_hex.clone());
        }
        let mut hasher = Sha256::new();
        read_in_chunks(path, cancel, |bytes| hasher.update(bytes))?;
        let digest = hasher.finalize();
        let hex = encode_hex(&digest);
        self.entries.insert(
            key,
            CachedFileHash {
                size,
                mtime_ns,
                sha256_hex: hex.clone(),
            },
        );
        Ok(hex)
    }
}

/// Computes `HIKARISUB_MUX_INPUT` SHA-256 over the resolved recipe JSON and all input files (Q928).
pub fn compute_mux_input_hash(
    plan: &MuxPlan,
    input_files: &[&Path],
    cache: &mut VideoHashCache,
    cancel: Option<&AtomicBool>,
) -> Result<String, MuxError> {
    let mut hasher = Sha256::new();
    let recipe_json = serde_json::to_string(plan)
        .map_err(|e| MuxError::new(MuxProblem::InvalidInput, format!("Plan encode error: {e}")))?;
    hasher.update(recipe_json.as_bytes());
    for path in input_files {
        hasher.update([0u8]);
        hasher.update(cache.hash_file(path, cancel)?.as_bytes());
    }
    Ok(encode_hex(&hasher.finalize()))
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
            "-o" | "--output" => {
                i += 1;
                let val = args.get(i).ok_or_else(|| {
                    MuxError::new(MuxProblem::InvalidInput, "-o requires an output path")
                })?;
                output = Some(PathBuf::from(val));
            }
            "--preset" => {
                i += 1;
                let val = args.get(i).ok_or_else(|| {
                    MuxError::new(MuxProblem::InvalidInput, "--preset requires a preset name")
                })?;
                preset = Some(val.clone());
            }
            "--jobs" => {
                i += 1;
                let val = args.get(i).ok_or_else(|| {
                    MuxError::new(MuxProblem::InvalidInput, "--jobs requires 1..=4")
                })?;
                let n: u8 = val.parse().map_err(|_| {
                    MuxError::new(MuxProblem::InvalidInput, "--jobs must be an integer 1..=4")
                })?;
                if !(1..=4).contains(&n) {
                    return Err(MuxError::new(
                        MuxProblem::InvalidInput,
                        "--jobs must be between 1 and 4",
                    ));
                }
                jobs = n;
            }
            other if other.starts_with('-') => {
                return Err(MuxError::new(
                    MuxProblem::InvalidInput,
                    format!("Unknown option: {other}"),
                ));
            }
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
        let input = positional.first().map(PathBuf::from).ok_or_else(|| {
            MuxError::new(
                MuxProblem::InvalidInput,
                "--export-recipe requires an input file",
            )
        })?;
        return Ok(MuxCliCommand::ExportRecipe { input, output });
    }
    if import_mtxcfg {
        let input = positional.first().map(PathBuf::from).ok_or_else(|| {
            MuxError::new(
                MuxProblem::InvalidInput,
                "--import-mtxcfg requires a .mtxcfg input file",
            )
        })?;
        let out = output.ok_or_else(|| {
            MuxError::new(
                MuxProblem::InvalidInput,
                "--import-mtxcfg requires -o <recipe.mux.hss>",
            )
        })?;
        return Ok(MuxCliCommand::ImportMtxcfg { input, output: out });
    }
    let input = positional.first().map(PathBuf::from).ok_or_else(|| {
        MuxError::new(
            MuxProblem::InvalidInput,
            "Expected an input .hss or .ass file.",
        )
    })?;
    Ok(MuxCliCommand::Single {
        input,
        output,
        preset,
        force,
        dry_run,
        trust,
    })
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}
