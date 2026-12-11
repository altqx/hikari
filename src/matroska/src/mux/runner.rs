use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use crc32fast::Hasher as Crc32Hasher;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mux::chapters::ChapterSet;
use crate::mux::recipes::build_mkvmerge_options;
use crate::mux::{
    MIN_MKVTOOLNIX_VERSION, MkvToolNixTools, MkvToolNixVersion, MuxError, MuxPlan, MuxProblem,
    MuxSource, TrackFlags, parse_mkvmerge_version,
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
    pub final_output: PathBuf,
    pub partial_output: Option<PathBuf>,
    pub warnings: Vec<String>,
    pub log_lines: Vec<String>,
    pub crc32: Option<String>,
}

/// Checks `mkvmerge --version` and verifies it meets [`MIN_MKVTOOLNIX_VERSION`] (`54.0.0`).
pub fn check_mkvmerge_version(tools: &MkvToolNixTools) -> Result<MkvToolNixVersion, MuxError> {
    let out = Command::new(&tools.mkvmerge)
        .arg("--version")
        .output()
        .map_err(|e| {
            MuxError::new(
                MuxProblem::MissingTool,
                format!("Failed to start mkvmerge: {e}"),
            )
        })?;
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

/// Runs `mkvmerge --gui-mode @options.json` writing `<name>.partial.mkv` first (Q939/Q944).
///
/// Renames the partial file to the final path (substituting `{crc32}` when present) on exit code 0 or 1.
/// Keeps the partial file on failure (exit code 2) for diagnostics.
pub fn run_mkvmerge<F>(
    tools: &MkvToolNixTools,
    plan: &MuxPlan,
    allow_overwrite: bool,
    cancel: Option<Arc<AtomicBool>>,
    mut on_message: F,
) -> Result<MuxRunOutcome, MuxError>
where
    F: FnMut(&GuiMessage),
{
    let has_crc_token = plan.output_path.to_string_lossy().contains("{crc32}");
    if !allow_overwrite && !has_crc_token && plan.output_path.exists() {
        return Err(MuxError::new(
            MuxProblem::OutputExists,
            format!("{} already exists.", plan.output_path.display()),
        ));
    }

    let partial_path = partial_output_path(&plan.output_path);
    if let Some(parent) = partial_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| {
            MuxError::new(
                MuxProblem::ProcessFailed,
                format!("Could not create output folder: {e}"),
            )
        })?;
    }

    let mut staged_plan = plan.clone();
    staged_plan.output_path = partial_path.clone();
    let options = build_mkvmerge_options(&staged_plan)?;

    let options_path = partial_path.with_extension("options.json");
    let options_json = serde_json::to_string_pretty(&options).map_err(|e| {
        MuxError::new(
            MuxProblem::InvalidInput,
            format!("Failed to serialize @options.json: {e}"),
        )
    })?;
    fs::write(&options_path, options_json).map_err(|e| {
        MuxError::new(
            MuxProblem::ProcessFailed,
            format!("Failed to write @options.json: {e}"),
        )
    })?;

    let at_arg = format!("@{}", options_path.to_string_lossy());
    let mut child = Command::new(&tools.mkvmerge)
        .arg("--gui-mode")
        .arg(&at_arg)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let _ = fs::remove_file(&options_path);
            MuxError::new(
                MuxProblem::MissingTool,
                format!("Could not launch mkvmerge: {e}"),
            )
        })?;

    let stdout = child.stdout.take();
    let cancel_out = cancel.clone();
    let stdout_handle =
        thread::spawn(move || read_bounded_output(stdout, 4 << 20, cancel_out.as_deref()));

    let stderr = child.stderr.take();
    let cancel_err = cancel.clone();
    let stderr_handle =
        thread::spawn(move || read_bounded_output(stderr, 256 << 10, cancel_err.as_deref()));

    let mut cancelled = false;
    let exit_code = loop {
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst)) {
            cancelled = true;
            let _ = child.kill();
            let _ = child.wait();
            break -1;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(2),
            Ok(None) => thread::sleep(Duration::from_millis(5)),
            Err(_) => break 2,
        }
    };

    let _ = fs::remove_file(&options_path);
    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    if cancelled {
        let _ = fs::remove_file(&partial_path);
        return Err(MuxError::new(
            MuxProblem::Cancelled,
            "Mux operation was cancelled.",
        ));
    }
    let mut log_lines: Vec<String> = String::from_utf8_lossy(&stdout_bytes)
        .lines()
        .map(str::to_owned)
        .collect();
    if !stderr_bytes.is_empty() {
        log_lines.extend(
            String::from_utf8_lossy(&stderr_bytes)
                .lines()
                .map(str::to_owned),
        );
    }
    let mut warnings = Vec::new();
    for line in &log_lines {
        let msg = parse_gui_line(line);
        if let GuiMessage::Warning(w) = &msg {
            warnings.push(w.clone());
        }
        on_message(&msg);
    }

    if exit_code != 0 && exit_code != 1 {
        return Ok(MuxRunOutcome {
            exit_code,
            final_output: plan.output_path.clone(),
            partial_output: Some(partial_path),
            warnings,
            log_lines,
            crc32: None,
        });
    }

    let crc32 = if has_crc_token && partial_path.is_file() {
        Some(compute_file_crc32_hex(&partial_path)?)
    } else {
        None
    };

    let final_output = match &crc32 {
        Some(hex) => PathBuf::from(plan.output_path.to_string_lossy().replace("{crc32}", hex)),
        None => plan.output_path.clone(),
    };

    if !allow_overwrite && has_crc_token && final_output.exists() {
        return Err(MuxError::new(
            MuxProblem::OutputExists,
            format!("{} already exists.", final_output.display()),
        ));
    }
    if partial_path.exists() {
        if final_output.exists() && allow_overwrite {
            let _ = fs::remove_file(&final_output);
        }
        fs::rename(&partial_path, &final_output).map_err(|e| {
            MuxError::new(
                MuxProblem::ProcessFailed,
                format!("Could not move muxed output into place: {e}"),
            )
        })?;
    }

    Ok(MuxRunOutcome {
        exit_code,
        final_output,
        partial_output: None,
        warnings,
        log_lines,
        crc32,
    })
}

const STREAM_HASH_CHUNK_BYTES: usize = 64 * 1024;
const MAX_QUEUE_FILE_BYTES: u64 = 16 << 20;

/// Computes uppercase 8-hex-digit CRC-32 for a file (`{crc32}` output token).
pub fn compute_file_crc32_hex(path: &Path) -> Result<String, MuxError> {
    let mut file = fs::File::open(path).map_err(|e| {
        MuxError::new(
            MuxProblem::ProcessFailed,
            format!("Could not read {} for CRC-32: {e}", path.display()),
        )
    })?;
    let mut hasher = Crc32Hasher::new();
    let mut buf = vec![0u8; STREAM_HASH_CHUNK_BYTES];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(MuxError::new(
                    MuxProblem::ProcessFailed,
                    format!("Could not read {} for CRC-32: {e}", path.display()),
                ));
            }
        }
    }
    Ok(format!("{:08X}", hasher.finalize()))
}

fn partial_output_path(output: &Path) -> PathBuf {
    let raw = output.to_string_lossy().replace("{crc32}", "PENDING");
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
    let mut args = vec![mkv_path.to_string_lossy().into_owned()];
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
    let mut args = vec![mkv_path.to_string_lossy().into_owned()];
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
    let out = Command::new(&tools.mkvpropedit)
        .args(args)
        .output()
        .map_err(|e| {
            MuxError::new(
                MuxProblem::MissingTool,
                format!("Could not launch mkvpropedit: {e}"),
            )
        })?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        let fallback = String::from_utf8_lossy(&out.stdout);
        let detail = if msg.trim().is_empty() {
            fallback.trim()
        } else {
            msg.trim()
        };
        return Err(MuxError::new(
            MuxProblem::ProcessFailed,
            format!("mkvpropedit failed: {detail}"),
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
            && got.name.as_deref() != Some(exp_name.as_str())
        {
            mismatches.push(format!(
                "Track {n}: name expected `{exp_name}`, found `{}`.",
                got.name.as_deref().unwrap_or("")
            ));
        }
        if let Some(exp_lang) = &exp.language
            && !exp_lang.is_empty()
            && !got.effective_language().eq_ignore_ascii_case(exp_lang)
        {
            mismatches.push(format!(
                "Track {n}: language expected `{exp_lang}`, found `{}`.",
                got.effective_language()
            ));
        }
        if let Some(def) = exp.flags.default
            && got.flags.default != Some(def)
        {
            mismatches.push(format!(
                "Track {n}: default flag expected `{def}`, found `{:?}`.",
                got.flags.default
            ));
        }
    }

    for att in plan.attachments.iter().filter(|a| a.keep) {
        if !actual.attachments.iter().any(|a| a.file_name == att.name) {
            mismatches.push(format!("Attachment `{}` missing from output.", att.name));
        }
    }

    if let (Some(exp_ch), Some(got_ch)) = (expected_chapters, actual_chapters)
        && exp_ch.editions.len() != got_ch.editions.len()
    {
        mismatches.push(format!(
            "Chapters: expected {} editions, found {}.",
            exp_ch.editions.len(),
            got_ch.editions.len()
        ));
    }

    mismatches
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
        fs::write(path, json).map_err(|e| {
            MuxError::new(MuxProblem::ProcessFailed, format!("Queue write error: {e}"))
        })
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
    pub fn hash_file(&mut self, path: &Path) -> Result<String, MuxError> {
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
        let mut file = fs::File::open(path).map_err(|e| {
            MuxError::new(
                MuxProblem::InvalidInput,
                format!("Could not read {}: {e}", path.display()),
            )
        })?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; STREAM_HASH_CHUNK_BYTES];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => hasher.update(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(MuxError::new(
                        MuxProblem::InvalidInput,
                        format!("Could not read {}: {e}", path.display()),
                    ));
                }
            }
        }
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
) -> Result<String, MuxError> {
    let mut hasher = Sha256::new();
    let recipe_json = serde_json::to_string(plan)
        .map_err(|e| MuxError::new(MuxProblem::InvalidInput, format!("Plan encode error: {e}")))?;
    hasher.update(recipe_json.as_bytes());
    for path in input_files {
        hasher.update([0u8]);
        hasher.update(cache.hash_file(path)?.as_bytes());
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

fn read_bounded_output<R: Read>(
    pipe: Option<R>,
    cap: usize,
    cancel: Option<&AtomicBool>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let Some(mut reader) = pipe else {
        return out;
    };
    let mut chunk = [0u8; 8192];
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            break;
        }
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() < cap {
                    let take = (cap - out.len()).min(n);
                    out.extend_from_slice(&chunk[..take]);
                }
            }
            Err(_) => break,
        }
    }
    out
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}
