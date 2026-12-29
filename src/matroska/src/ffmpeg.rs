use std::env;
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::ops::ControlFlow;
use std::path::{self, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use hikari_tool_process::{ToolEnd, ToolLimits, ToolStream, run_tool, run_tool_streaming_stdin};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_AUDIO_EXTRACT_MS: i64 = 20 * 60 * 1000;
pub const DEFAULT_BURN_CLIP_MAX_MS: i64 = 60 * 1000;
pub const HARD_BURN_CLIP_MAX_MS: i64 = 180 * 1000;

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const ENCODE_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FfmpegError {
    ToolMissing,
    ToolNotStarted {
        tool: String,
        reason: String,
    },
    ToolFailed {
        tool: String,
        code: i32,
        detail: String,
    },
    ToolTimedOut {
        tool: String,
    },
    Cancelled,
    InvalidInput(String),
    Io {
        path: PathBuf,
        reason: String,
    },
}

impl fmt::Display for FfmpegError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ToolMissing => write!(
                f,
                "ffmpeg was not found on PATH or in the configured folder."
            ),
            Self::ToolNotStarted { tool, reason } => write!(f, "Could not start {tool}: {reason}"),
            Self::ToolFailed { tool, code, detail } => {
                if detail.is_empty() {
                    write!(f, "{tool} exited with code {code}.")
                } else {
                    write!(f, "{tool} exited with code {code}: {detail}")
                }
            }
            Self::ToolTimedOut { tool } => write!(f, "{tool} timed out."),
            Self::Cancelled => write!(f, "Cancelled."),
            Self::InvalidInput(msg) => write!(f, "{msg}"),
            Self::Io { path, reason } => write!(f, "{}: {reason}", path.display()),
        }
    }
}

impl std::error::Error for FfmpegError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegTools {
    pub ffmpeg: PathBuf,
    pub ffprobe: Option<PathBuf>,
    pub version: String,
    pub bundled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioClipFormat {
    Wav,
    Mp3,
    Opus,
}

impl AudioClipFormat {
    pub fn parse(value: &str) -> Result<Self, FfmpegError> {
        match value.to_ascii_lowercase().as_str() {
            "wav" => Ok(Self::Wav),
            "mp3" => Ok(Self::Mp3),
            "opus" => Ok(Self::Opus),
            other => Err(FfmpegError::InvalidInput(format!(
                "Unsupported audio format \"{other}\"; expected wav, mp3, or opus."
            ))),
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
            Self::Opus => "opus",
        }
    }

    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Wav => "audio/wav",
            Self::Mp3 => "audio/mpeg",
            Self::Opus => "audio/opus",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoClipFormat {
    Mp4,
    Webm,
}

impl VideoClipFormat {
    pub fn parse(value: &str) -> Result<Self, FfmpegError> {
        match value.to_ascii_lowercase().as_str() {
            "mp4" => Ok(Self::Mp4),
            "webm" => Ok(Self::Webm),
            other => Err(FfmpegError::InvalidInput(format!(
                "Unsupported video clip format \"{other}\"; expected mp4 or webm."
            ))),
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
        }
    }

    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Mp4 => "video/mp4",
            Self::Webm => "video/webm",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbedStream {
    pub index: u64,
    pub codec_type: String,
    pub codec_name: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub nb_frames: Option<u64>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub bit_rate: Option<u64>,
    pub default: bool,
    pub forced: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbedChapter {
    pub id: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaProbe {
    pub format_name: String,
    pub start_time_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub size_bytes: Option<u64>,
    pub bit_rate: Option<u64>,
    pub title: Option<String>,
    pub streams: Vec<ProbedStream>,
    pub chapters: Vec<ProbedChapter>,
}

/// Rejects arguments that could be interpreted as flags or contain NUL/control characters.
pub fn reject_leading_dash(label: &str, value: &str) -> Result<(), FfmpegError> {
    if value.is_empty() {
        return Err(FfmpegError::InvalidInput(format!(
            "{label} cannot be empty."
        )));
    }
    if value.starts_with('-') {
        return Err(FfmpegError::InvalidInput(format!(
            "{label} cannot start with '-'."
        )));
    }
    if value.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return Err(FfmpegError::InvalidInput(format!(
            "{label} contains forbidden control characters."
        )));
    }
    Ok(())
}

/// Resolves a filesystem path to an absolute argument safe against leading-dash option injection.
pub fn safe_path_arg(file: &Path) -> Result<String, FfmpegError> {
    if file.as_os_str().is_empty() {
        return Err(FfmpegError::InvalidInput(
            "Path cannot be empty.".to_owned(),
        ));
    }
    let abs = path::absolute(file).map_err(|e| FfmpegError::Io {
        path: file.to_path_buf(),
        reason: e.to_string(),
    })?;
    let text = abs.to_string_lossy().into_owned();
    if text.bytes().any(|b| b == 0) {
        return Err(FfmpegError::InvalidInput(
            "Path contains NUL byte.".to_owned(),
        ));
    }
    if text.starts_with('-') {
        return Err(FfmpegError::InvalidInput(
            "Resolved path cannot start with '-'.".to_owned(),
        ));
    }
    Ok(text)
}

/// Validates a `[start_ms, end_ms]` clip window against `max_duration_ms` and returns its duration.
pub fn validate_range(
    start_ms: i64,
    end_ms: i64,
    max_duration_ms: i64,
) -> Result<i64, FfmpegError> {
    if start_ms < 0 {
        return Err(FfmpegError::InvalidInput(format!(
            "startMs ({start_ms}) must be non-negative."
        )));
    }
    if end_ms <= start_ms {
        return Err(FfmpegError::InvalidInput(format!(
            "endMs ({end_ms}) must be greater than startMs ({start_ms})."
        )));
    }
    let duration = end_ms
        .checked_sub(start_ms)
        .ok_or_else(|| FfmpegError::InvalidInput("Time range overflows.".to_owned()))?;
    if duration > max_duration_ms {
        return Err(FfmpegError::InvalidInput(format!(
            "Clip duration {duration} ms exceeds maximum allowed {max_duration_ms} ms."
        )));
    }
    Ok(duration)
}

/// Formats non-negative milliseconds as `HH:MM:SS.mmm` for `ffmpeg` and `mkvmerge --split parts:`.
pub fn format_ms_timestamp(ms: i64) -> Result<String, FfmpegError> {
    if ms < 0 {
        return Err(FfmpegError::InvalidInput(format!(
            "Timestamp ({ms} ms) must be non-negative."
        )));
    }
    let total_seconds = ms / 1000;
    let millis = ms % 1000;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    Ok(format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}"))
}

/// Parses one `-progress pipe:1` line into `0..=100` percent for a clip of `duration_ms`.
pub fn parse_ffmpeg_progress_line(line: &str, duration_ms: i64) -> Option<u8> {
    parse_ffmpeg_progress_line_with_offset(line, 0, duration_ms)
}

fn parse_ffmpeg_progress_line_with_offset(
    line: &str,
    start_offset_ms: i64,
    duration_ms: i64,
) -> Option<u8> {
    let trimmed = line.trim();
    if trimmed == "progress=end" {
        return Some(100);
    }
    let micros = trimmed
        .strip_prefix("out_time_us=")
        .or_else(|| trimmed.strip_prefix("out_time_ms="))?
        .trim()
        .parse::<i64>()
        .ok()?;
    if micros < 0 || duration_ms <= 0 {
        return None;
    }
    let elapsed_ms = (micros / 1000).saturating_sub(start_offset_ms).max(0);
    let pct = ((elapsed_ms.saturating_mul(100)) / duration_ms).clamp(0, 100);
    u8::try_from(pct).ok()
}

/// Finds `ffmpeg` (and optional `ffprobe`) from configured folder, `PATH`, usual dirs, or bundled folder.
pub fn find_ffmpeg(
    configured: Option<&Path>,
    bundled: Option<&Path>,
) -> Result<FfmpegTools, FfmpegError> {
    let configured = configured.map(Path::to_path_buf);
    let path = env::var_os("PATH").unwrap_or_default();
    let system = env::split_paths(&path).chain(usual_folders());
    let candidates = configured
        .into_iter()
        .chain(system)
        .map(|folder| (folder, false))
        .chain(bundled.map(|folder| (folder.to_path_buf(), true)));

    for (folder, is_bundled) in candidates.filter(|(f, _)| f.is_absolute()) {
        let Some(ffmpeg) = program_in(&folder, "ffmpeg") else {
            continue;
        };
        if let Ok(version) = ffmpeg_version(&ffmpeg) {
            return Ok(FfmpegTools {
                ffmpeg,
                ffprobe: program_in(&folder, "ffprobe"),
                version,
                bundled: is_bundled,
            });
        }
    }
    Err(FfmpegError::ToolMissing)
}

fn usual_folders() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        ["/opt/homebrew/bin", "/usr/local/bin"]
            .map(PathBuf::from)
            .to_vec()
    } else {
        Vec::new()
    }
}

fn program_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) { &[".exe"] } else { &[""] };
    endings
        .iter()
        .map(|ending| folder.join(format!("{name}{ending}")))
        .find(|program| program.is_file())
}

pub fn ffmpeg_version(ffmpeg: &Path) -> Result<String, FfmpegError> {
    let mut cmd = Command::new(ffmpeg);
    cmd.arg("-version");
    let limits = ToolLimits {
        total: Some(PROBE_TIMEOUT),
        ..ToolLimits::default()
    };
    let mut stdout = Vec::new();
    let end = run_tool(cmd, Vec::new(), limits, |stream, bytes| {
        if stream == ToolStream::Stdout && stdout.len() < 4096 {
            let room = 4096 - stdout.len();
            stdout.extend_from_slice(&bytes[..room.min(bytes.len())]);
        }
        ControlFlow::Continue(())
    })
    .map_err(|e| FfmpegError::ToolNotStarted {
        tool: "ffmpeg".to_owned(),
        reason: e.to_string(),
    })?;
    match end {
        ToolEnd::Exited(status) if status.success() => {
            let text = String::from_utf8_lossy(&stdout);
            let first = text.lines().next().unwrap_or("").trim().to_owned();
            if first.is_empty() {
                return Err(FfmpegError::ToolFailed {
                    tool: "ffmpeg".to_owned(),
                    code: 0,
                    detail: "empty version output".to_owned(),
                });
            }
            Ok(first)
        }
        ToolEnd::Exited(status) => Err(FfmpegError::ToolFailed {
            tool: "ffmpeg".to_owned(),
            code: status.code().unwrap_or(1),
            detail: String::new(),
        }),
        ToolEnd::Cancelled => Err(FfmpegError::Cancelled),
        ToolEnd::TimedOut | ToolEnd::Stopped => Err(FfmpegError::ToolTimedOut {
            tool: "ffmpeg".to_owned(),
        }),
    }
}

/// Probes streams, format metadata, and chapters via `ffprobe` (argv-only).
pub fn probe_media(
    tools: &FfmpegTools,
    input: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<MediaProbe, FfmpegError> {
    let ffprobe = tools
        .ffprobe
        .as_ref()
        .ok_or_else(|| FfmpegError::ToolNotStarted {
            tool: "ffprobe".to_owned(),
            reason: "ffprobe binary was not found alongside ffmpeg.".to_owned(),
        })?;
    let input_arg = safe_path_arg(input)?;
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-show_chapters",
        &input_arg,
    ]);
    let limits = ToolLimits {
        total: Some(PROBE_TIMEOUT),
        cancel,
        ..ToolLimits::default()
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let end = run_tool(cmd, Vec::new(), limits, |stream, bytes| {
        let target = match stream {
            ToolStream::Stdout => &mut stdout,
            ToolStream::Stderr => &mut stderr,
        };
        let room = MAX_CAPTURE_BYTES.saturating_sub(target.len());
        target.extend_from_slice(&bytes[..room.min(bytes.len())]);
        ControlFlow::Continue(())
    })
    .map_err(|e| FfmpegError::ToolNotStarted {
        tool: "ffprobe".to_owned(),
        reason: e.to_string(),
    })?;
    match end {
        ToolEnd::Exited(status) if status.success() => parse_ffprobe_json(&stdout),
        ToolEnd::Exited(status) => Err(FfmpegError::ToolFailed {
            tool: "ffprobe".to_owned(),
            code: status.code().unwrap_or(1),
            detail: String::from_utf8_lossy(&stderr).trim().to_owned(),
        }),
        ToolEnd::Cancelled => Err(FfmpegError::Cancelled),
        ToolEnd::TimedOut | ToolEnd::Stopped => Err(FfmpegError::ToolTimedOut {
            tool: "ffprobe".to_owned(),
        }),
    }
}

pub fn parse_ffprobe_json(bytes: &[u8]) -> Result<MediaProbe, FfmpegError> {
    let root: Value = serde_json::from_slice(bytes).map_err(|e| FfmpegError::ToolFailed {
        tool: "ffprobe".to_owned(),
        code: 0,
        detail: format!("invalid JSON: {e}"),
    })?;
    let format = root.get("format");
    let format_name = format
        .and_then(|f| f.get("format_name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let start_time_ms = format
        .and_then(|f| f.get("start_time"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite())
        .map(|s| (s * 1000.0).round() as i64);
    let duration_ms = format
        .and_then(|f| f.get("duration"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|s| (s * 1000.0).round() as i64);
    let size_bytes = format
        .and_then(|f| f.get("size"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok());
    let bit_rate = format
        .and_then(|f| f.get("bit_rate"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok());
    let title = format
        .and_then(|f| f.get("tags"))
        .and_then(|t| t.get("title").or_else(|| t.get("TITLE")))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut streams = Vec::new();
    for s in root
        .get("streams")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let tags = s.get("tags");
        let disp = s.get("disposition");
        let fps = s
            .get("avg_frame_rate")
            .and_then(Value::as_str)
            .and_then(parse_fraction)
            .or_else(|| {
                s.get("r_frame_rate")
                    .and_then(Value::as_str)
                    .and_then(parse_fraction)
            });
        streams.push(ProbedStream {
            index: s.get("index").and_then(Value::as_u64).unwrap_or(0),
            codec_type: s
                .get("codec_type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            codec_name: s
                .get("codec_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            language: tags
                .and_then(|t| t.get("language").or_else(|| t.get("LANGUAGE")))
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            title: tags
                .and_then(|t| t.get("title").or_else(|| t.get("TITLE")))
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            width: s
                .get("width")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            height: s
                .get("height")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            fps,
            nb_frames: s
                .get("nb_frames")
                .and_then(Value::as_str)
                .and_then(|v| v.parse::<u64>().ok()),
            sample_rate: s
                .get("sample_rate")
                .and_then(Value::as_str)
                .and_then(|v| v.parse::<u32>().ok()),
            channels: s
                .get("channels")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            bit_rate: s
                .get("bit_rate")
                .and_then(Value::as_str)
                .and_then(|v| v.parse::<u64>().ok()),
            default: disp
                .and_then(|d| d.get("default"))
                .and_then(Value::as_i64)
                .unwrap_or(0)
                != 0,
            forced: disp
                .and_then(|d| d.get("forced"))
                .and_then(Value::as_i64)
                .unwrap_or(0)
                != 0,
        });
    }

    let mut chapters = Vec::new();
    for c in root
        .get("chapters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let start_ms = c
            .get("start_time")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map(|s| (s * 1000.0).round() as i64)
            .unwrap_or(0);
        let end_ms = c
            .get("end_time")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map(|s| (s * 1000.0).round() as i64)
            .unwrap_or(start_ms);
        chapters.push(ProbedChapter {
            id: c.get("id").and_then(Value::as_i64).unwrap_or(0),
            start_ms,
            end_ms,
            title: c
                .get("tags")
                .and_then(|t| t.get("title").or_else(|| t.get("TITLE")))
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
        });
    }

    Ok(MediaProbe {
        format_name,
        start_time_ms,
        duration_ms,
        size_bytes,
        bit_rate,
        title,
        streams,
        chapters,
    })
}

fn parse_fraction(raw: &str) -> Option<f64> {
    let (num, den) = raw.split_once('/')?;
    let n = num.parse::<f64>().ok()?;
    let d = den.parse::<f64>().ok()?;
    (d > 0.0 && n > 0.0 && n.is_finite() && d.is_finite()).then_some(n / d)
}

#[derive(Debug, Clone)]
pub struct AudioExtractParams {
    pub input: PathBuf,
    pub output: PathBuf,
    pub start_ms: i64,
    pub end_ms: i64,
    pub format: AudioClipFormat,
    pub audio_track: Option<u32>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioExtractOutcome {
    pub output: PathBuf,
    pub bytes: u64,
    pub duration_ms: i64,
    pub format: AudioClipFormat,
}

pub fn build_audio_extract_args(
    params: &AudioExtractParams,
    staged_output: &Path,
) -> Result<(Vec<String>, i64), FfmpegError> {
    let duration_ms = validate_range(params.start_ms, params.end_ms, MAX_AUDIO_EXTRACT_MS)?;
    if let Some(sr) = params.sample_rate
        && !(8_000..=192_000).contains(&sr)
    {
        return Err(FfmpegError::InvalidInput(format!(
            "sampleRate ({sr}) must be between 8000 and 192000."
        )));
    }
    if let Some(ch) = params.channels
        && !(1..=2).contains(&ch)
    {
        return Err(FfmpegError::InvalidInput(format!(
            "channels ({ch}) must be 1 or 2."
        )));
    }
    let input_arg = safe_path_arg(&params.input)?;
    let out_arg = safe_path_arg(staged_output)?;
    let start_ts = format_ms_timestamp(params.start_ms)?;
    let dur_ts = format_ms_timestamp(duration_ms)?;

    let mut args = vec![
        "-hide_banner".to_owned(),
        "-nostdin".to_owned(),
        "-y".to_owned(),
        "-ss".to_owned(),
        start_ts,
        "-t".to_owned(),
        dur_ts,
        "-i".to_owned(),
        input_arg,
        "-vn".to_owned(),
        "-sn".to_owned(),
        "-dn".to_owned(),
    ];
    if let Some(track) = params.audio_track {
        args.push("-map".to_owned());
        args.push(format!("0:a:{track}"));
    } else {
        args.push("-map".to_owned());
        args.push("0:a:0".to_owned());
    }
    if let Some(sr) = params.sample_rate {
        args.push("-ar".to_owned());
        args.push(sr.to_string());
    }
    if let Some(ch) = params.channels {
        args.push("-ac".to_owned());
        args.push(ch.to_string());
    }
    match params.format {
        AudioClipFormat::Wav => {
            args.extend([
                "-c:a".to_owned(),
                "pcm_s16le".to_owned(),
                "-f".to_owned(),
                "wav".to_owned(),
            ]);
        }
        AudioClipFormat::Mp3 => {
            args.extend([
                "-c:a".to_owned(),
                "libmp3lame".to_owned(),
                "-q:a".to_owned(),
                "4".to_owned(),
                "-f".to_owned(),
                "mp3".to_owned(),
            ]);
        }
        AudioClipFormat::Opus => {
            args.extend([
                "-c:a".to_owned(),
                "libopus".to_owned(),
                "-b:a".to_owned(),
                "96k".to_owned(),
                "-f".to_owned(),
                "ogg".to_owned(),
            ]);
        }
    }
    args.extend([
        "-progress".to_owned(),
        "pipe:1".to_owned(),
        "-nostats".to_owned(),
        out_arg,
    ]);
    Ok((args, duration_ms))
}

/// Extracts a bounded audio range into `params.output` via `ffmpeg` (argv-only, atomic temp-then-rename).
pub fn extract_audio_clip(
    tools: &FfmpegTools,
    params: &AudioExtractParams,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(u8),
) -> Result<AudioExtractOutcome, FfmpegError> {
    let staged = StagedOutput::for_target(&params.output, params.format.extension())?;
    let (args, duration_ms) = build_audio_extract_args(params, &staged.path)?;
    run_ffmpeg_progress(
        &tools.ffmpeg,
        None,
        &args,
        duration_ms,
        cancel,
        &mut on_progress,
    )?;
    let bytes = staged.commit(&params.output)?;
    Ok(AudioExtractOutcome {
        output: params.output.clone(),
        bytes,
        duration_ms,
        format: params.format,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutSegmentParams {
    pub input: PathBuf,
    pub output: PathBuf,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Type-relative stream specifiers to stream-copy in order (e.g. `0:v:0`, `0:a:0`).
    pub stream_maps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutSegmentOutcome {
    pub output: PathBuf,
    pub bytes: u64,
    pub duration_ms: i64,
}

fn validate_stream_map(spec: &str) -> Result<(), FfmpegError> {
    let mut parts = spec.split(':');
    let ok = parts.next() == Some("0")
        && matches!(parts.next(), Some("v" | "a" | "s"))
        && parts
            .next()
            .is_some_and(|idx| !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit()))
        && parts.next().is_none();
    if !ok {
        return Err(FfmpegError::InvalidInput(format!(
            "Invalid ffmpeg stream map \"{spec}\"."
        )));
    }
    Ok(())
}

/// Builds argv for lossless Matroska segment cutting via `ffmpeg -c copy` while preserving source PTS (`-copyts`).
pub fn build_cut_segment_args(
    params: &CutSegmentParams,
    staged_output: &Path,
) -> Result<(Vec<String>, i64), FfmpegError> {
    let duration_ms = validate_range(params.start_ms, params.end_ms, i64::MAX / 2)?;
    if params.stream_maps.is_empty() {
        return Err(FfmpegError::InvalidInput(
            "At least one stream map is required to cut a segment.".to_owned(),
        ));
    }
    for spec in &params.stream_maps {
        validate_stream_map(spec)?;
    }
    let input_arg = safe_path_arg(&params.input)?;
    let out_arg = safe_path_arg(staged_output)?;
    let start_ts = format_ms_timestamp(params.start_ms)?;
    let end_ts = format_ms_timestamp(params.end_ms)?;

    // `-copyts` preserves exact source PTS across video/audio so downstream mkvmerge `--sync` keeps A/V and subtitles aligned even when `-ss` snaps to an earlier IDR keyframe.
    let mut args = vec![
        "-hide_banner".to_owned(),
        "-nostdin".to_owned(),
        "-y".to_owned(),
        "-ss".to_owned(),
        start_ts,
        "-i".to_owned(),
        input_arg,
        "-to".to_owned(),
        end_ts,
        "-copyts".to_owned(),
    ];
    for spec in &params.stream_maps {
        args.push("-map".to_owned());
        args.push(spec.clone());
    }
    args.extend([
        "-map_chapters".to_owned(),
        "-1".to_owned(),
        "-dn".to_owned(),
        "-c".to_owned(),
        "copy".to_owned(),
        "-f".to_owned(),
        "matroska".to_owned(),
        "-progress".to_owned(),
        "pipe:1".to_owned(),
        "-nostats".to_owned(),
        out_arg,
    ]);
    Ok((args, duration_ms))
}

/// Cuts a Matroska segment via `ffmpeg -c copy` into `params.output` (atomic temp-then-rename, argv-only).
pub fn cut_segment_ffmpeg(
    tools: &FfmpegTools,
    params: &CutSegmentParams,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(u8),
) -> Result<CutSegmentOutcome, FfmpegError> {
    if crate::mux::is_same_file(&params.input, &params.output) {
        return Err(FfmpegError::InvalidInput(
            "Segment cut output cannot overwrite the input file.".to_owned(),
        ));
    }
    let staged = StagedOutput::for_target(&params.output, "mkv")?;
    let (args, duration_ms) = build_cut_segment_args(params, &staged.path)?;
    run_ffmpeg_progress_with_offset(
        &tools.ffmpeg,
        None,
        &args,
        params.start_ms,
        duration_ms,
        cancel,
        &mut on_progress,
    )?;
    let bytes = staged.commit(&params.output)?;
    Ok(CutSegmentOutcome {
        output: params.output.clone(),
        bytes,
        duration_ms,
    })
}

#[derive(Debug, Clone)]
pub struct StagedFont {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FastBurnParams {
    pub input: PathBuf,
    pub output: PathBuf,
    pub start_ms: i64,
    pub end_ms: i64,
    pub max_duration_ms: i64,
    pub ass_bytes: Vec<u8>,
    pub fonts: Vec<StagedFont>,
    pub format: VideoClipFormat,
    pub max_height: Option<u32>,
    pub include_audio: bool,
}

#[derive(Debug, Clone)]
pub struct PipedBurnParams {
    pub output: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_ms: i64,
    pub audio_input: Option<PathBuf>,
    pub audio_start_ms: i64,
    pub format: VideoClipFormat,
    pub max_height: Option<u32>,
    pub include_audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurnClipOutcome {
    pub output: PathBuf,
    pub bytes: u64,
    pub duration_ms: i64,
    pub format: VideoClipFormat,
}

fn validate_max_height(max_height: Option<u32>) -> Result<Option<u32>, FfmpegError> {
    let Some(h) = max_height else {
        return Ok(None);
    };
    if !(64..=4320).contains(&h) {
        return Err(FfmpegError::InvalidInput(format!(
            "maxHeight ({h}) must be between 64 and 4320."
        )));
    }
    Ok(Some(h & !1))
}

fn push_video_codec_args(args: &mut Vec<String>, format: VideoClipFormat, include_audio: bool) {
    match format {
        VideoClipFormat::Mp4 => {
            args.extend([
                "-c:v".to_owned(),
                "libx264".to_owned(),
                "-preset".to_owned(),
                "veryfast".to_owned(),
                "-crf".to_owned(),
                "23".to_owned(),
                "-pix_fmt".to_owned(),
                "yuv420p".to_owned(),
                "-movflags".to_owned(),
                "+faststart".to_owned(),
            ]);
            if include_audio {
                args.extend([
                    "-c:a".to_owned(),
                    "aac".to_owned(),
                    "-b:a".to_owned(),
                    "128k".to_owned(),
                ]);
            } else {
                args.push("-an".to_owned());
            }
            args.extend(["-f".to_owned(), "mp4".to_owned()]);
        }
        VideoClipFormat::Webm => {
            args.extend([
                "-c:v".to_owned(),
                "libvpx-vp9".to_owned(),
                "-deadline".to_owned(),
                "realtime".to_owned(),
                "-cpu-used".to_owned(),
                "6".to_owned(),
                "-crf".to_owned(),
                "32".to_owned(),
                "-b:v".to_owned(),
                "0".to_owned(),
                "-pix_fmt".to_owned(),
                "yuv420p".to_owned(),
            ]);
            if include_audio {
                args.extend([
                    "-c:a".to_owned(),
                    "libopus".to_owned(),
                    "-b:a".to_owned(),
                    "96k".to_owned(),
                ]);
            } else {
                args.push("-an".to_owned());
            }
            args.extend(["-f".to_owned(), "webm".to_owned()]);
        }
    }
}

fn even_scale_filter(max_height: Option<u32>) -> String {
    match max_height {
        Some(h) => format!("scale=-2:'trunc(min(ih,{h})/2)*2'"),
        None => "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_owned(),
    }
}

/// Builds the fast-path `ffmpeg` argv using constant ASCII-relative `ass=filename=sub.ass:fontsdir=fonts`.
pub fn build_fast_burn_args(
    params: &FastBurnParams,
    staged_output: &Path,
) -> Result<(Vec<String>, i64), FfmpegError> {
    let cap = params.max_duration_ms.clamp(1, HARD_BURN_CLIP_MAX_MS);
    let duration_ms = validate_range(params.start_ms, params.end_ms, cap)?;
    let max_h = validate_max_height(params.max_height)?;
    let input_arg = safe_path_arg(&params.input)?;
    let out_arg = safe_path_arg(staged_output)?;
    let start_ts = format_ms_timestamp(params.start_ms)?;
    let dur_ts = format_ms_timestamp(duration_ms)?;
    let start_secs = format!("{}.{:03}", params.start_ms / 1000, params.start_ms % 1000);

    // Offset filtergraph PTS into episode timeline for `ass`, then zero-base output PTS.
    let mut vf = format!(
        "setpts=PTS+{start_secs}/TB,ass=filename=sub.ass:fontsdir=fonts,setpts=PTS-STARTPTS"
    );
    vf.push(',');
    vf.push_str(&even_scale_filter(max_h));

    let mut args = vec![
        "-hide_banner".to_owned(),
        "-nostdin".to_owned(),
        "-y".to_owned(),
        "-ss".to_owned(),
        start_ts,
        "-t".to_owned(),
        dur_ts,
        "-i".to_owned(),
        input_arg,
        "-map".to_owned(),
        "0:v:0".to_owned(),
    ];
    if params.include_audio {
        args.extend(["-map".to_owned(), "0:a:0?".to_owned()]);
    }
    args.extend(["-sn".to_owned(), "-dn".to_owned(), "-vf".to_owned(), vf]);
    push_video_codec_args(&mut args, params.format, params.include_audio);
    args.extend([
        "-progress".to_owned(),
        "pipe:1".to_owned(),
        "-nostats".to_owned(),
        out_arg,
    ]);
    Ok((args, duration_ms))
}

/// Hardsubs a clip using `ffmpeg`'s `ass` filter staged in a clean ASCII temp directory.
pub fn burn_clip_fast_ffmpeg(
    tools: &FfmpegTools,
    params: &FastBurnParams,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(u8),
) -> Result<BurnClipOutcome, FfmpegError> {
    let stage_dir = TempDir::create("hikarisub-burn")?;
    let fonts_dir = stage_dir.path.join("fonts");
    fs::create_dir_all(&fonts_dir).map_err(|e| FfmpegError::Io {
        path: fonts_dir.clone(),
        reason: e.to_string(),
    })?;
    let sub_path = stage_dir.path.join("sub.ass");
    fs::write(&sub_path, &params.ass_bytes).map_err(|e| FfmpegError::Io {
        path: sub_path,
        reason: e.to_string(),
    })?;
    for (idx, font) in params.fonts.iter().enumerate() {
        let safe_name = sanitize_ascii_filename(&font.name, idx);
        let dest = fonts_dir.join(safe_name);
        fs::write(&dest, &font.bytes).map_err(|e| FfmpegError::Io {
            path: dest,
            reason: e.to_string(),
        })?;
    }

    let staged = StagedOutput::for_target(&params.output, params.format.extension())?;
    let (args, duration_ms) = build_fast_burn_args(params, &staged.path)?;
    run_ffmpeg_progress(
        &tools.ffmpeg,
        Some(&stage_dir.path),
        &args,
        duration_ms,
        cancel,
        &mut on_progress,
    )?;
    let bytes = staged.commit(&params.output)?;
    Ok(BurnClipOutcome {
        output: params.output.clone(),
        bytes,
        duration_ms,
        format: params.format,
    })
}

/// Builds argv for piping already-composited raw BGRA frames (exact viewport parity) into `ffmpeg`.
pub fn build_piped_burn_args(
    params: &PipedBurnParams,
    staged_output: &Path,
) -> Result<Vec<String>, FfmpegError> {
    if params.width == 0 || params.height == 0 || params.width > 16384 || params.height > 16384 {
        return Err(FfmpegError::InvalidInput(format!(
            "Invalid frame dimensions {}x{}.",
            params.width, params.height
        )));
    }
    if params.fps_num == 0 || params.fps_den == 0 {
        return Err(FfmpegError::InvalidInput(
            "Invalid frame rate fraction.".to_owned(),
        ));
    }
    if params.duration_ms <= 0 || params.duration_ms > HARD_BURN_CLIP_MAX_MS {
        return Err(FfmpegError::InvalidInput(format!(
            "Duration {} ms out of bounds (1..={HARD_BURN_CLIP_MAX_MS}).",
            params.duration_ms
        )));
    }
    let max_h = validate_max_height(params.max_height)?;
    let out_arg = safe_path_arg(staged_output)?;

    let mut args = vec![
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "bgra".to_owned(),
        "-s".to_owned(),
        format!("{}x{}", params.width, params.height),
        "-r".to_owned(),
        format!("{}/{}", params.fps_num, params.fps_den),
        "-i".to_owned(),
        "pipe:0".to_owned(),
    ];

    let has_audio_input = params.include_audio && params.audio_input.is_some();
    if let Some(audio_path) = params.audio_input.as_ref().filter(|_| params.include_audio) {
        let audio_arg = safe_path_arg(audio_path)?;
        let start_ts = format_ms_timestamp(params.audio_start_ms)?;
        let dur_ts = format_ms_timestamp(params.duration_ms)?;
        args.extend([
            "-ss".to_owned(),
            start_ts,
            "-t".to_owned(),
            dur_ts,
            "-i".to_owned(),
            audio_arg,
            "-map".to_owned(),
            "0:v:0".to_owned(),
            "-map".to_owned(),
            "1:a:0?".to_owned(),
            "-shortest".to_owned(),
        ]);
    } else {
        args.extend(["-map".to_owned(), "0:v:0".to_owned()]);
    }

    if max_h.is_some() || !params.width.is_multiple_of(2) || !params.height.is_multiple_of(2) {
        args.extend(["-vf".to_owned(), even_scale_filter(max_h)]);
    }

    push_video_codec_args(&mut args, params.format, has_audio_input);
    args.extend([
        "-progress".to_owned(),
        "pipe:1".to_owned(),
        "-nostats".to_owned(),
        out_arg,
    ]);
    Ok(args)
}

/// Encodes exact-parity BGRA frames streamed from `produce_frame` into `params.output`.
///
/// `produce_frame` fills `frame_buf` with `width * height * 4` packed BGRA bytes for each frame
/// index (`0..`) and returns `Ok(true)` if a frame was produced or `Ok(false)` at end of range.
pub fn burn_clip_piped_bgra(
    tools: &FfmpegTools,
    params: &PipedBurnParams,
    mut produce_frame: impl FnMut(usize, &mut Vec<u8>) -> Result<bool, FfmpegError> + Send,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(u8),
) -> Result<BurnClipOutcome, FfmpegError> {
    let staged = StagedOutput::for_target(&params.output, params.format.extension())?;
    let args = build_piped_burn_args(params, &staged.path)?;
    let expected_bytes = (params.width as usize)
        .checked_mul(params.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| FfmpegError::InvalidInput("Frame byte size overflows.".to_owned()))?;

    let mut cmd = Command::new(&tools.ffmpeg);
    cmd.args(&args);
    let limits = ToolLimits {
        total: Some(ENCODE_TIMEOUT),
        cancel,
        ..ToolLimits::default()
    };

    let mut partial_stdout = Vec::new();
    let mut stderr_tail = Vec::new();
    let duration_ms = params.duration_ms;

    let (end, feed_result) = run_tool_streaming_stdin(
        cmd,
        limits,
        move |mut stdin, stop| -> Result<(), FfmpegError> {
            let mut frame_buf = Vec::with_capacity(expected_bytes);
            let mut idx = 0usize;
            while !stop.load(Ordering::SeqCst) {
                frame_buf.clear();
                if !produce_frame(idx, &mut frame_buf)? {
                    break;
                }
                if frame_buf.len() != expected_bytes {
                    return Err(FfmpegError::InvalidInput(format!(
                        "Frame {idx} produced {} bytes, expected {expected_bytes}.",
                        frame_buf.len()
                    )));
                }
                if let Err(err) = stdin.write_all(&frame_buf) {
                    if stop.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    if err.kind() == io::ErrorKind::BrokenPipe {
                        break;
                    }
                    return Err(FfmpegError::Io {
                        path: PathBuf::from("pipe:0"),
                        reason: err.to_string(),
                    });
                }
                idx += 1;
            }
            let _ = stdin.flush();
            Ok(())
        },
        |stream, bytes| {
            handle_progress_chunk(
                stream,
                bytes,
                duration_ms,
                &mut partial_stdout,
                &mut stderr_tail,
                &mut on_progress,
            );
            ControlFlow::Continue(())
        },
    )
    .map_err(|e| FfmpegError::ToolNotStarted {
        tool: "ffmpeg".to_owned(),
        reason: e.to_string(),
    })?;

    match end {
        ToolEnd::Cancelled => return Err(FfmpegError::Cancelled),
        ToolEnd::TimedOut | ToolEnd::Stopped => {
            return Err(FfmpegError::ToolTimedOut {
                tool: "ffmpeg".to_owned(),
            });
        }
        ToolEnd::Exited(status) => {
            feed_result?;
            if !status.success() {
                return Err(FfmpegError::ToolFailed {
                    tool: "ffmpeg".to_owned(),
                    code: status.code().unwrap_or(1),
                    detail: String::from_utf8_lossy(&stderr_tail).trim().to_owned(),
                });
            }
        }
    }

    let bytes = staged.commit(&params.output)?;
    Ok(BurnClipOutcome {
        output: params.output.clone(),
        bytes,
        duration_ms: params.duration_ms,
        format: params.format,
    })
}

fn run_ffmpeg_progress(
    ffmpeg: &Path,
    cwd: Option<&Path>,
    args: &[String],
    duration_ms: i64,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(u8),
) -> Result<(), FfmpegError> {
    run_ffmpeg_progress_with_offset(ffmpeg, cwd, args, 0, duration_ms, cancel, on_progress)
}

fn run_ffmpeg_progress_with_offset(
    ffmpeg: &Path,
    cwd: Option<&Path>,
    args: &[String],
    start_offset_ms: i64,
    duration_ms: i64,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(u8),
) -> Result<(), FfmpegError> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let limits = ToolLimits {
        total: Some(ENCODE_TIMEOUT),
        cancel,
        ..ToolLimits::default()
    };
    let mut partial_stdout = Vec::new();
    let mut stderr_tail = Vec::new();
    let end = run_tool(cmd, Vec::new(), limits, |stream, bytes| {
        handle_progress_chunk_with_offset(
            stream,
            bytes,
            start_offset_ms,
            duration_ms,
            &mut partial_stdout,
            &mut stderr_tail,
            on_progress,
        );
        ControlFlow::Continue(())
    })
    .map_err(|e| FfmpegError::ToolNotStarted {
        tool: "ffmpeg".to_owned(),
        reason: e.to_string(),
    })?;

    match end {
        ToolEnd::Exited(status) if status.success() => Ok(()),
        ToolEnd::Exited(status) => Err(FfmpegError::ToolFailed {
            tool: "ffmpeg".to_owned(),
            code: status.code().unwrap_or(1),
            detail: String::from_utf8_lossy(&stderr_tail).trim().to_owned(),
        }),
        ToolEnd::Cancelled => Err(FfmpegError::Cancelled),
        ToolEnd::TimedOut | ToolEnd::Stopped => Err(FfmpegError::ToolTimedOut {
            tool: "ffmpeg".to_owned(),
        }),
    }
}

fn handle_progress_chunk(
    stream: ToolStream,
    bytes: &[u8],
    duration_ms: i64,
    partial_stdout: &mut Vec<u8>,
    stderr_tail: &mut Vec<u8>,
    on_progress: &mut impl FnMut(u8),
) {
    handle_progress_chunk_with_offset(
        stream,
        bytes,
        0,
        duration_ms,
        partial_stdout,
        stderr_tail,
        on_progress,
    );
}

fn handle_progress_chunk_with_offset(
    stream: ToolStream,
    bytes: &[u8],
    start_offset_ms: i64,
    duration_ms: i64,
    partial_stdout: &mut Vec<u8>,
    stderr_tail: &mut Vec<u8>,
    on_progress: &mut impl FnMut(u8),
) {
    match stream {
        ToolStream::Stdout => {
            for &b in bytes {
                if b == b'\n' || b == b'\r' {
                    if !partial_stdout.is_empty() {
                        let line = String::from_utf8_lossy(partial_stdout);
                        if let Some(pct) = parse_ffmpeg_progress_line_with_offset(
                            &line,
                            start_offset_ms,
                            duration_ms,
                        ) {
                            on_progress(pct);
                        }
                        partial_stdout.clear();
                    }
                } else if partial_stdout.len() < MAX_LINE_BYTES {
                    partial_stdout.push(b);
                }
            }
        }
        ToolStream::Stderr => {
            const MAX_STDERR: usize = 16 * 1024;
            stderr_tail.extend_from_slice(bytes);
            if stderr_tail.len() > MAX_STDERR {
                let drop = stderr_tail.len() - MAX_STDERR;
                stderr_tail.drain(..drop);
            }
        }
    }
}

fn sanitize_ascii_filename(raw: &str, idx: usize) -> String {
    let ext = Path::new(raw)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            e.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|e| matches!(e.as_str(), "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2"))
        .unwrap_or_else(|| "ttf".to_owned());
    let stem: String = Path::new(raw)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("font")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .collect();
    let stem = stem.trim_start_matches('-');
    if stem.is_empty() {
        format!("font_{idx}.{ext}")
    } else {
        format!("{idx}_{stem}.{ext}")
    }
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create(prefix: &str) -> Result<Self, FfmpegError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..1000 {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!("{prefix}-{}-{seq}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(FfmpegError::Io {
                        path,
                        reason: e.to_string(),
                    });
                }
            }
        }
        Err(FfmpegError::Io {
            path: env::temp_dir(),
            reason: "Could not allocate temporary staging directory.".to_owned(),
        })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct StagedOutput {
    path: PathBuf,
    committed: bool,
}

impl StagedOutput {
    fn for_target(target: &Path, ext: &str) -> Result<Self, FfmpegError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| FfmpegError::Io {
                path: parent.to_path_buf(),
                reason: e.to_string(),
            })?;
        }
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".hikari-tmp-{}-{seq}.{ext}", std::process::id()));
        Ok(Self {
            path,
            committed: false,
        })
    }

    fn commit(mut self, target: &Path) -> Result<u64, FfmpegError> {
        let bytes = fs::metadata(&self.path)
            .map_err(|e| FfmpegError::Io {
                path: self.path.clone(),
                reason: e.to_string(),
            })?
            .len();
        fs::rename(&self.path, target).map_err(|e| FfmpegError::Io {
            path: target.to_path_buf(),
            reason: e.to_string(),
        })?;
        self.committed = true;
        Ok(bytes)
    }
}

impl Drop for StagedOutput {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_timestamps_ranges_and_rejects_injection() {
        assert_eq!(format_ms_timestamp(0).unwrap(), "00:00:00.000");
        assert_eq!(format_ms_timestamp(3_723_456).unwrap(), "01:02:03.456");
        assert!(format_ms_timestamp(-1).is_err());

        assert_eq!(validate_range(1000, 6000, 60_000).unwrap(), 5000);
        assert!(validate_range(-10, 1000, 60_000).is_err());
        assert!(validate_range(5000, 5000, 60_000).is_err());
        assert!(validate_range(5000, 4000, 60_000).is_err());
        assert!(validate_range(0, 61_000, 60_000).is_err());

        assert!(reject_leading_dash("name", "-v").is_err());
        assert!(reject_leading_dash("name", "--output").is_err());
        assert!(reject_leading_dash("name", "a\0b").is_err());
        assert!(reject_leading_dash("name", "a\nb").is_err());
        assert!(reject_leading_dash("name", "clip_01").is_ok());

        assert_eq!(
            parse_ffmpeg_progress_line("out_time_us=5000000", 10_000),
            Some(50)
        );
        assert_eq!(
            parse_ffmpeg_progress_line("progress=end", 10_000),
            Some(100)
        );
        assert_eq!(parse_ffmpeg_progress_line("fps=24.0", 10_000), None);
    }

    #[test]
    fn cut_segment_args_validate_maps_paths_and_copyts_contract() {
        let dir = TempDir::create("hikari-cut-args-test").unwrap();
        let input = dir.path.join("bd_flac.mkv");
        let output = dir.path.join("cut.mkv");
        let params = CutSegmentParams {
            input: input.clone(),
            output: output.clone(),
            start_ms: 90_000,
            end_ms: 180_000,
            stream_maps: vec!["0:v:0".to_owned(), "0:a:0".to_owned()],
        };
        let (args, dur) = build_cut_segment_args(&params, &output).unwrap();
        assert_eq!(dur, 90_000);
        let ss_pos = args.iter().position(|a| a == "-ss").unwrap();
        let i_pos = args.iter().position(|a| a == "-i").unwrap();
        let to_pos = args.iter().position(|a| a == "-to").unwrap();
        assert!(ss_pos < i_pos && i_pos < to_pos);
        assert_eq!(args[ss_pos + 1], "00:01:30.000");
        assert_eq!(args[to_pos + 1], "00:03:00.000");
        assert!(args.iter().any(|a| a == "-copyts"));
        assert!(args.windows(2).any(|w| w == ["-c", "copy"]));
        assert!(args.windows(2).any(|w| w == ["-map", "0:v:0"]));
        assert!(args.windows(2).any(|w| w == ["-map", "0:a:0"]));
        assert!(args.windows(2).any(|w| w == ["-map_chapters", "-1"]));

        for bad_map in ["", "-v", "1:v:0", "0:a:0;rm", "0:t:0", "0:v:"] {
            let bad = CutSegmentParams {
                stream_maps: vec![bad_map.to_owned()],
                ..params.clone()
            };
            assert!(build_cut_segment_args(&bad, &output).is_err());
        }
        assert!(
            build_cut_segment_args(
                &CutSegmentParams {
                    stream_maps: Vec::new(),
                    ..params.clone()
                },
                &output,
            )
            .is_err()
        );
        assert!(
            build_cut_segment_args(
                &CutSegmentParams {
                    start_ms: 5000,
                    end_ms: 5000,
                    ..params
                },
                &output,
            )
            .is_err()
        );
        assert_eq!(
            parse_ffmpeg_progress_line_with_offset("out_time_us=135000000", 90_000, 90_000),
            Some(50)
        );
        assert!(crate::mux::split::is_unsplittable_split_codec("FLAC"));
        assert!(crate::mux::split::is_unsplittable_split_codec("A_FLAC"));
        assert!(!crate::mux::split::is_unsplittable_split_codec("AAC"));
        assert_eq!(
            crate::mux::split::parse_single_part_range_ms("parts:00:01:30.000-00:03:00.500"),
            Some((90_000, 180_500))
        );
        assert_eq!(
            crate::mux::split::parse_single_part_range_ms(
                "parts:00:01:00-00:02:00,+00:03:00-00:04:00"
            ),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn staging_folder_is_closed_to_other_users() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::create("hikari-ffmpeg-private").unwrap();
        let mode = fs::metadata(&dir.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[test]
    fn fast_burn_filtergraph_never_interpolates_user_paths() {
        let dir = TempDir::create("hikari-ffmpeg-test").unwrap();
        let weird_input = dir.path.join("show;rm -rf ':[]\\.mkv");
        let output = dir.path.join("out.mp4");
        let params = FastBurnParams {
            input: weird_input,
            output: output.clone(),
            start_ms: 1000,
            end_ms: 4000,
            max_duration_ms: DEFAULT_BURN_CLIP_MAX_MS,
            ass_bytes: b"[Script Info]\n".to_vec(),
            fonts: vec![StagedFont {
                name: "../evil:font;name.ttf".to_owned(),
                bytes: vec![0; 4],
            }],
            format: VideoClipFormat::Mp4,
            max_height: Some(720),
            include_audio: true,
        };
        let (args, dur) = build_fast_burn_args(&params, &output).unwrap();
        assert_eq!(dur, 3000);
        let vf_pos = args.iter().position(|a| a == "-vf").unwrap();
        assert_eq!(
            args[vf_pos + 1],
            "setpts=PTS+1.000/TB,ass=filename=sub.ass:fontsdir=fonts,setpts=PTS-STARTPTS,scale=-2:'trunc(min(ih,720)/2)*2'"
        );
        assert!(!args.iter().any(|a| a == "-copyts" || a == "-start_at_zero"));
        let mut unscaled = params;
        unscaled.max_height = None;
        let (unscaled_args, _) = build_fast_burn_args(&unscaled, &output).unwrap();
        let unscaled_vf = unscaled_args.iter().position(|a| a == "-vf").unwrap();
        assert_eq!(
            unscaled_args[unscaled_vf + 1],
            "setpts=PTS+1.000/TB,ass=filename=sub.ass:fontsdir=fonts,setpts=PTS-STARTPTS,scale=trunc(iw/2)*2:trunc(ih/2)*2"
        );
        let safe_font = sanitize_ascii_filename("../evil:font;name.ttf", 0);
        assert_eq!(safe_font, "0_evilfontname.ttf");
    }

    #[test]
    fn real_ffmpeg_extract_fast_burn_and_piped_bgra_burn_produce_playable_clips() {
        let Ok(tools) = find_ffmpeg(None, None) else {
            return;
        };
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/webm/vp9-opus.webm");
        if !fixture.is_file() {
            return;
        }
        let work = TempDir::create("hikari-ffmpeg-e2e").unwrap();

        let probe = probe_media(&tools, &fixture, None).unwrap();
        assert!(probe.streams.iter().any(|s| s.codec_type == "video"));
        assert!(probe.streams.iter().any(|s| s.codec_type == "audio"));

        let wav_out = work.path.join("slice.wav");
        let audio = extract_audio_clip(
            &tools,
            &AudioExtractParams {
                input: fixture.clone(),
                output: wav_out.clone(),
                start_ms: 0,
                end_ms: 500,
                format: AudioClipFormat::Wav,
                audio_track: None,
                sample_rate: Some(16_000),
                channels: Some(1),
            },
            None,
            |_| {},
        )
        .unwrap();
        assert!(audio.bytes > 44);
        assert_eq!(&fs::read(&wav_out).unwrap()[..4], b"RIFF");

        let ass = concat!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n",
            "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
            "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, ",
            "MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,DejaVu Sans,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n",
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:00.50,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(0,0)\\p1}m 0 0 l 320 0 320 180 0 180{\\p0}\n"
        );
        let fast_out = work.path.join("fast-offset.mp4");
        let fast = burn_clip_fast_ffmpeg(
            &tools,
            &FastBurnParams {
                input: fixture.clone(),
                output: fast_out.clone(),
                start_ms: 500,
                end_ms: 1000,
                max_duration_ms: DEFAULT_BURN_CLIP_MAX_MS,
                ass_bytes: ass.as_bytes().to_vec(),
                fonts: Vec::new(),
                format: VideoClipFormat::Mp4,
                max_height: None,
                include_audio: true,
            },
            None,
            |_| {},
        )
        .unwrap();
        assert!(fast.bytes > 0);
        let fast_probe = probe_media(&tools, &fast_out, None).unwrap();
        let fast_video = fast_probe
            .streams
            .iter()
            .find(|s| s.codec_type == "video")
            .unwrap();
        assert!(fast_video.nb_frames.unwrap_or(0) > 0);
        assert!(fast_probe.streams.iter().any(|s| s.codec_type == "audio"));
        assert!(fast_probe.duration_ms.unwrap_or(0) >= 350);
        assert!(fast_probe.start_time_ms.unwrap_or(0).abs() <= 100);

        let unburned_out = work.path.join("unburned-offset.mp4");
        let unburned = burn_clip_fast_ffmpeg(
            &tools,
            &FastBurnParams {
                input: fixture.clone(),
                output: unburned_out.clone(),
                start_ms: 500,
                end_ms: 1000,
                max_duration_ms: DEFAULT_BURN_CLIP_MAX_MS,
                ass_bytes: b"[Script Info]\nScriptType: v4.00+\n[Events]\n".to_vec(),
                fonts: Vec::new(),
                format: VideoClipFormat::Mp4,
                max_height: None,
                include_audio: true,
            },
            None,
            |_| {},
        )
        .unwrap();
        assert_ne!(
            fs::read(&fast_out).unwrap(),
            fs::read(&unburned_out).unwrap()
        );
        assert!(unburned.bytes > 0);

        let piped_out = work.path.join("piped.webm");
        let piped = burn_clip_piped_bgra(
            &tools,
            &PipedBurnParams {
                output: piped_out.clone(),
                width: 160,
                height: 90,
                fps_num: 24,
                fps_den: 1,
                duration_ms: 500,
                audio_input: Some(fixture.clone()),
                audio_start_ms: 0,
                format: VideoClipFormat::Webm,
                max_height: None,
                include_audio: true,
            },
            |idx, buf| {
                if idx >= 12 {
                    return Ok(false);
                }
                buf.resize(160 * 90 * 4, 0);
                for px in buf.as_chunks_mut::<4>().0 {
                    px[0] = (idx as u8).wrapping_mul(17);
                    px[1] = 80;
                    px[2] = 200;
                    px[3] = 255;
                }
                Ok(true)
            },
            None,
            |_| {},
        )
        .unwrap();
        assert!(piped.bytes > 0);
        let piped_probe = probe_media(&tools, &piped_out, None).unwrap();
        assert!(piped_probe.streams.iter().any(|s| s.codec_type == "video"));
        assert!(piped_probe.streams.iter().any(|s| s.codec_type == "audio"));

        let odd_out = work.path.join("odd.mp4");
        burn_clip_piped_bgra(
            &tools,
            &PipedBurnParams {
                output: odd_out.clone(),
                width: 161,
                height: 91,
                fps_num: 24,
                fps_den: 1,
                duration_ms: 500,
                audio_input: None,
                audio_start_ms: 0,
                format: VideoClipFormat::Mp4,
                max_height: Some(720),
                include_audio: false,
            },
            |idx, buf| {
                buf.resize(161 * 91 * 4, 0);
                Ok(idx < 12)
            },
            None,
            |_| {},
        )
        .unwrap();
        let odd_probe = probe_media(&tools, &odd_out, None).unwrap();
        assert_eq!(odd_probe.streams[0].height, Some(90));

        let cancel = AtomicBool::new(true);
        let cancelled = burn_clip_piped_bgra(
            &tools,
            &PipedBurnParams {
                output: work.path.join("cancelled.mp4"),
                width: 160,
                height: 90,
                fps_num: 24,
                fps_den: 1,
                duration_ms: 1000,
                audio_input: None,
                audio_start_ms: 0,
                format: VideoClipFormat::Mp4,
                max_height: None,
                include_audio: false,
            },
            |idx, buf| {
                if idx >= 24 {
                    return Ok(false);
                }
                buf.resize(160 * 90 * 4, 0);
                Ok(true)
            },
            Some(&cancel),
            |_| {},
        );
        assert_eq!(cancelled.unwrap_err(), FfmpegError::Cancelled);
        assert!(!work.path.join("cancelled.mp4").exists());
    }
}
