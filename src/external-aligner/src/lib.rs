#![forbid(unsafe_code)]

use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_MESSAGE_CHARS: usize = 2000;
const MAX_CAPTURED_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_JSON_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
static JOB_SEQ: AtomicU64 = AtomicU64::new(0);

/// Supported external forced-alignment programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignProgram {
    WhisperX,
    Mfa,
}

impl AlignProgram {
    pub fn binary_name(self) -> &'static str {
        match self {
            Self::WhisperX => "whisperx",
            Self::Mfa => "mfa",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::WhisperX => "WhisperX",
            Self::Mfa => "the Montreal Forced Aligner (mfa)",
        }
    }
}

/// A forced-alignment job for WhisperX or the Montreal Forced Aligner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignJob {
    pub program: AlignProgram,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub language: String,
    pub dictionary: String,
    pub acoustic_model: String,
}

/// One aligned word timed in milliseconds from the audio start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignedSpan {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignOutcomeKind {
    Aligned,
    Missing,
    NoAudio,
    Failed,
}

/// Outcome of an alignment job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignOutcome {
    pub kind: AlignOutcomeKind,
    pub message: String,
    pub words: Vec<AlignedSpan>,
}

/// Mono 16-bit PCM audio source read by [`ExternalAligner`].
pub trait AudioSource: Send + Sync {
    fn sample_rate(&self) -> u32;
    fn is_finished(&self) -> bool;
    fn read_pcm_i16(&self, start_sample: usize, out: &mut [i16]);
}

/// Output captured from a single aligner subprocess invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessResult {
    pub exit_code: Option<i32>,
    pub output: String,
}

/// Subprocess execution port allowing tests to stub or run real CLI tools.
pub trait ProcessRunner: Send + Sync {
    fn run(
        &self,
        program: &Path,
        args: &[String],
        work_dir: &Path,
    ) -> Result<ProcessResult, String>;
}

/// Standard `std::process::Command` runner capturing combined stdout and stderr.
#[derive(Debug, Default, Clone, Copy)]
pub struct StdProcessRunner;

fn read_bounded_tail(mut reader: impl Read, max_bytes: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > max_bytes {
                    let drop_n = buf.len() - max_bytes;
                    buf.drain(..drop_n);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    buf
}

fn read_bounded_file(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut data = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut data)
        .ok()?;
    if (data.len() as u64) > max_bytes {
        return None;
    }
    Some(data)
}

impl ProcessRunner for StdProcessRunner {
    fn run(
        &self,
        program: &Path,
        args: &[String],
        work_dir: &Path,
    ) -> Result<ProcessResult, String> {
        let mut child = hikari_tool_process::without_console(&mut Command::new(program))
            .args(args)
            .current_dir(work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (out_bytes, err_bytes) = std::thread::scope(|scope| {
            let out_handle = scope.spawn(move || {
                stdout.map_or_else(Vec::new, |r| {
                    read_bounded_tail(r, MAX_CAPTURED_OUTPUT_BYTES)
                })
            });
            let err_bytes = stderr.map_or_else(Vec::new, |r| {
                read_bounded_tail(r, MAX_CAPTURED_OUTPUT_BYTES)
            });
            let out_bytes = out_handle.join().unwrap_or_default();
            (out_bytes, err_bytes)
        });
        let status = child.wait().map_err(|e| e.to_string())?;
        let mut combined = Vec::with_capacity(out_bytes.len() + err_bytes.len());
        combined.extend_from_slice(&out_bytes);
        combined.extend_from_slice(&err_bytes);
        Ok(ProcessResult {
            exit_code: status.code(),
            output: String::from_utf8_lossy(&combined).into_owned(),
        })
    }
}

pub type ExecutableLookup = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

fn ms_of(seconds: f64, offset_ms: i64) -> i64 {
    offset_ms.saturating_add((seconds * 1000.0).round() as i64)
}

fn tail_chars(text: &str, max_chars: usize) -> &str {
    let mut start = text.len();
    for (count, (idx, _)) in text.char_indices().rev().enumerate() {
        start = idx;
        if count + 1 >= max_chars {
            break;
        }
    }
    &text[start..]
}

/// Parses WhisperX JSON (`word_segments`, or else each segment's `words`) into millisecond spans.
pub fn whisperx_words(json: &[u8], offset_ms: i64) -> Vec<AlignedSpan> {
    let Ok(root) = serde_json::from_slice::<Value>(json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut take = |words: &[Value]| {
        for value in words {
            let Some(obj) = value.as_object() else {
                continue;
            };
            let (Some(start), Some(end)) = (
                obj.get("start").and_then(Value::as_f64),
                obj.get("end").and_then(Value::as_f64),
            ) else {
                continue;
            };
            let text = obj
                .get("word")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            out.push(AlignedSpan {
                text,
                start_ms: ms_of(start, offset_ms),
                end_ms: ms_of(end, offset_ms),
            });
        }
    };

    if let Some(word_segments) = root.get("word_segments").and_then(Value::as_array) {
        take(word_segments);
        return out;
    }
    if let Some(segments) = root.get("segments").and_then(Value::as_array) {
        for seg in segments {
            if let Some(words) = seg.get("words").and_then(Value::as_array) {
                take(words);
            }
        }
    }
    out
}

/// Parses MFA JSON (`tiers.words.entries` as `[start, end, label]`), skipping empty silence entries.
pub fn mfa_words(json: &[u8], offset_ms: i64) -> Vec<AlignedSpan> {
    let Ok(root) = serde_json::from_slice::<Value>(json) else {
        return Vec::new();
    };
    let Some(entries) = root
        .get("tiers")
        .and_then(|v| v.get("words"))
        .and_then(|v| v.get("entries"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for value in entries {
        let Some(entry) = value.as_array() else {
            continue;
        };
        if entry.len() < 3 {
            continue;
        }
        let label = entry[2].as_str().unwrap_or("").trim();
        if label.is_empty() {
            continue;
        }
        let start = entry[0].as_f64().unwrap_or(0.0);
        let end = entry[1].as_f64().unwrap_or(0.0);
        out.push(AlignedSpan {
            text: label.to_owned(),
            start_ms: ms_of(start, offset_ms),
            end_ms: ms_of(end, offset_ms),
        });
    }
    out
}

/// Encodes mono 16-bit PCM samples as a canonical RIFF/WAVE file.
pub fn wav_bytes(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32.wrapping_add(data_bytes)).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate.saturating_mul(2)).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let with_exe = dir.join(format!("{name}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs WhisperX or MFA inside an isolated temporary folder and cleans it up on completion.
pub struct ExternalAligner {
    work_root: PathBuf,
    lookup: Option<ExecutableLookup>,
    runner: Arc<dyn ProcessRunner>,
}

impl ExternalAligner {
    pub fn new(work_root: impl Into<PathBuf>) -> Self {
        Self {
            work_root: work_root.into(),
            lookup: None,
            runner: Arc::new(StdProcessRunner),
        }
    }

    pub fn set_lookup(&mut self, lookup: impl Fn(&str) -> Option<PathBuf> + Send + Sync + 'static) {
        self.lookup = Some(Arc::new(lookup));
    }

    pub fn set_runner(&mut self, runner: Arc<dyn ProcessRunner>) {
        self.runner = runner;
    }

    /// Executes `job` synchronously in an isolated directory under `work_root`.
    pub fn run_sync(&self, job: &AlignJob, audio: Option<&dyn AudioSource>) -> AlignOutcome {
        let name = job.program.binary_name();
        let program = match &self.lookup {
            Some(lookup) => lookup(name),
            None => find_in_path(name),
        };
        let Some(program) = program.filter(|p| !p.as_os_str().is_empty()) else {
            return AlignOutcome {
                kind: AlignOutcomeKind::Missing,
                message: format!(
                    "{} is not installed, or \"{name}\" is not on the PATH. Install it, then ask again.",
                    job.program.display_name()
                ),
                words: Vec::new(),
            };
        };

        let Some(audio) = audio.filter(|a| a.sample_rate() > 0 && a.is_finished()) else {
            return AlignOutcome {
                kind: AlignOutcomeKind::NoAudio,
                message: "No audio is open, or it is still loading.".to_owned(),
                words: Vec::new(),
            };
        };

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
        let work_dir = self
            .work_root
            .join(format!("align-{}-{stamp}-{seq}", std::process::id()));
        if std::fs::create_dir_all(&self.work_root).is_err()
            || std::fs::create_dir(&work_dir).is_err()
        {
            return AlignOutcome {
                kind: AlignOutcomeKind::Failed,
                message: "The aligner's work folder could not be made.".to_owned(),
                words: Vec::new(),
            };
        }
        let _guard = DirGuard(work_dir.clone());

        let rate = audio.sample_rate();
        let first = (job.start_ms.max(0) as u128 * rate as u128 / 1000) as usize;
        let count = ((job.end_ms - job.start_ms).max(0) as u128 * rate as u128 / 1000) as usize;
        let mut samples = vec![0i16; count];
        if count > 0 {
            audio.read_pcm_i16(first, &mut samples);
        }

        if std::fs::write(work_dir.join("clip.wav"), wav_bytes(&samples, rate)).is_err()
            || std::fs::write(work_dir.join("clip.txt"), job.text.as_bytes()).is_err()
        {
            return AlignOutcome {
                kind: AlignOutcomeKind::Failed,
                message: "The audio clip could not be written.".to_owned(),
                words: Vec::new(),
            };
        }

        let (args, output_file) = match job.program {
            AlignProgram::WhisperX => {
                let mut args = vec![
                    "clip.wav".to_owned(),
                    "--output_dir".to_owned(),
                    ".".to_owned(),
                    "--output_format".to_owned(),
                    "json".to_owned(),
                ];
                if !job.language.is_empty() {
                    args.push("--language".to_owned());
                    args.push(job.language.clone());
                }
                (args, "clip.json")
            }
            AlignProgram::Mfa => (
                vec![
                    "align_one".to_owned(),
                    "clip.wav".to_owned(),
                    "clip.txt".to_owned(),
                    job.dictionary.clone(),
                    job.acoustic_model.clone(),
                    "aligned.json".to_owned(),
                    "--output_format".to_owned(),
                    "json".to_owned(),
                ],
                "aligned.json",
            ),
        };

        let result = match self.runner.run(&program, &args, &work_dir) {
            Ok(res) => res,
            Err(err) => {
                return AlignOutcome {
                    kind: AlignOutcomeKind::Failed,
                    message: format!("{name} could not be started: {err}"),
                    words: Vec::new(),
                };
            }
        };

        let log = tail_chars(&result.output, MAX_MESSAGE_CHARS);
        match result.exit_code {
            Some(0) => {}
            Some(code) => {
                return AlignOutcome {
                    kind: AlignOutcomeKind::Failed,
                    message: format!("{name} stopped with exit code {code}: {log}"),
                    words: Vec::new(),
                };
            }
            None => {
                return AlignOutcome {
                    kind: AlignOutcomeKind::Failed,
                    message: format!("{name} stopped with exit code -1: {log}"),
                    words: Vec::new(),
                };
            }
        }

        let Some(json) = read_bounded_file(&work_dir.join(output_file), MAX_JSON_OUTPUT_BYTES)
        else {
            return AlignOutcome {
                kind: AlignOutcomeKind::Failed,
                message: format!("{name} wrote no {output_file}"),
                words: Vec::new(),
            };
        };

        let words = match job.program {
            AlignProgram::WhisperX => whisperx_words(&json, job.start_ms),
            AlignProgram::Mfa => mfa_words(&json, job.start_ms),
        };
        if words.is_empty() {
            return AlignOutcome {
                kind: AlignOutcomeKind::Failed,
                message: format!("{name} found no words."),
                words: Vec::new(),
            };
        }

        AlignOutcome {
            kind: AlignOutcomeKind::Aligned,
            message: String::new(),
            words,
        }
    }

    /// Runs `job` on a background thread and invokes `done` once finished.
    pub fn run_async(
        &self,
        job: AlignJob,
        audio: Option<Arc<dyn AudioSource>>,
        done: impl FnOnce(AlignOutcome) + Send + 'static,
    ) -> std::thread::JoinHandle<()> {
        let aligner = Self {
            work_root: self.work_root.clone(),
            lookup: self.lookup.clone(),
            runner: Arc::clone(&self.runner),
        };
        std::thread::spawn(move || {
            let outcome = aligner.run_sync(&job, audio.as_deref());
            done(outcome);
        })
    }
}
