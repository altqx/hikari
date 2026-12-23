#![forbid(unsafe_code)]

use hikari_tool_process::{ToolEnd, ToolLimits, run_tool};
use serde_json::Value;
use std::io::Read;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const LONGEST_CLIP_MS: i64 = 30 * 60 * 1000;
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

/// Mono 16-bit PCM audio source read by [`run_aligner`].
pub trait AudioSource: Send + Sync {
    fn sample_rate(&self) -> u32;
    fn sample_count(&self) -> usize;
    fn is_finished(&self) -> bool;
    fn read_pcm_i16(&self, start_sample: usize, out: &mut [i16]);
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

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let folder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let folder = {
        let mut private = folder;
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private
    };
    folder.create(path)
}

struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ended(kind: AlignOutcomeKind, message: impl Into<String>) -> AlignOutcome {
    AlignOutcome {
        kind,
        message: message.into(),
        words: Vec::new(),
    }
}

fn arguments(job: &AlignJob) -> (Vec<&str>, &'static str) {
    match job.program {
        AlignProgram::WhisperX => {
            let mut args = vec!["clip.wav", "--output_dir", ".", "--output_format", "json"];
            if !job.language.is_empty() {
                args.extend(["--language", &job.language]);
            }
            (args, "clip.json")
        }
        AlignProgram::Mfa => (
            vec![
                "align_one",
                "clip.wav",
                "clip.txt",
                &job.dictionary,
                &job.acoustic_model,
                "aligned.json",
                "--output_format",
                "json",
            ],
            "aligned.json",
        ),
    }
}

/// Runs `job` with `program`, the found WhisperX or MFA, in its own folder under `work_root`.
///
/// It returns when the program ends. Setting `cancel` ends the program and its children.
pub fn run_aligner(
    work_root: &Path,
    program: Option<&Path>,
    job: &AlignJob,
    audio: Option<&dyn AudioSource>,
    cancel: &AtomicBool,
) -> AlignOutcome {
    let name = job.program.binary_name();
    let Some(program) = program else {
        return ended(
            AlignOutcomeKind::Missing,
            format!(
                "{} is not installed, or \"{name}\" is not on the PATH. Install it, then ask again.",
                job.program.display_name()
            ),
        );
    };
    let Some(audio) = audio.filter(|a| a.sample_rate() > 0 && a.is_finished()) else {
        return ended(
            AlignOutcomeKind::NoAudio,
            "No audio is open, or it is still loading.",
        );
    };
    let rate = audio.sample_rate();
    let audio_ms = audio.sample_count() as u128 * 1000 / u128::from(rate);
    let audio_ms = i64::try_from(audio_ms).unwrap_or(i64::MAX);
    let start_ms = job.start_ms.clamp(0, audio_ms);
    let clip_ms = job.end_ms.clamp(start_ms, audio_ms) - start_ms;
    if clip_ms == 0 {
        return ended(
            AlignOutcomeKind::Failed,
            "The audio has nothing at the Lines' times.",
        );
    }
    if clip_ms > LONGEST_CLIP_MS {
        return ended(
            AlignOutcomeKind::Failed,
            "The Lines cover more than 30 minutes of the audio. Check their times, or ask for fewer Lines.",
        );
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
    let work_dir = work_root.join(format!("align-{}-{stamp}-{seq}", std::process::id()));
    if std::fs::create_dir_all(work_root).is_err() || create_private_dir(&work_dir).is_err() {
        return ended(
            AlignOutcomeKind::Failed,
            "The aligner's work folder could not be made.",
        );
    }
    let _guard = DirGuard(work_dir.clone());

    let samples_in = |ms: i64| (ms as u128 * u128::from(rate) / 1000) as usize;
    let mut samples = vec![0i16; samples_in(clip_ms)];
    audio.read_pcm_i16(samples_in(start_ms), &mut samples);
    if std::fs::write(work_dir.join("clip.wav"), wav_bytes(&samples, rate)).is_err()
        || std::fs::write(work_dir.join("clip.txt"), job.text.as_bytes()).is_err()
    {
        return ended(
            AlignOutcomeKind::Failed,
            "The audio clip could not be written.",
        );
    }

    let (args, output_file) = arguments(job);
    let mut command = Command::new(program);
    command.args(args).current_dir(&work_dir);
    let mut output = Vec::new();
    let limits = ToolLimits {
        cancel: Some(cancel),
        ..ToolLimits::default()
    };
    let end = run_tool(command, Vec::new(), limits, |_, bytes| {
        output.extend_from_slice(bytes);
        let extra = output.len().saturating_sub(MAX_CAPTURED_OUTPUT_BYTES);
        output.drain(..extra);
        ControlFlow::Continue(())
    });
    match end {
        Ok(ToolEnd::Exited(status)) if status.success() => {}
        Ok(ToolEnd::Exited(status)) => {
            let code = status.code().unwrap_or(-1);
            let output = String::from_utf8_lossy(&output);
            let log = tail_chars(&output, MAX_MESSAGE_CHARS);
            return ended(
                AlignOutcomeKind::Failed,
                format!("{name} stopped with exit code {code}: {log}"),
            );
        }
        Ok(ToolEnd::Cancelled | ToolEnd::TimedOut | ToolEnd::Stopped) => {
            return ended(AlignOutcomeKind::Failed, format!("{name} was stopped."));
        }
        Err(err) => {
            return ended(
                AlignOutcomeKind::Failed,
                format!("{name} could not be started: {err}"),
            );
        }
    }

    let Some(json) = read_bounded_file(&work_dir.join(output_file), MAX_JSON_OUTPUT_BYTES) else {
        return ended(
            AlignOutcomeKind::Failed,
            format!("{name} wrote no {output_file}"),
        );
    };
    let words = match job.program {
        AlignProgram::WhisperX => whisperx_words(&json, start_ms),
        AlignProgram::Mfa => mfa_words(&json, start_ms),
    };
    if words.is_empty() {
        return ended(AlignOutcomeKind::Failed, format!("{name} found no words."));
    }
    AlignOutcome {
        kind: AlignOutcomeKind::Aligned,
        message: String::new(),
        words,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Seconds of silence.
    struct Silence(usize);

    impl AudioSource for Silence {
        fn sample_rate(&self) -> u32 {
            16_000
        }

        fn sample_count(&self) -> usize {
            self.0 * 16_000
        }

        fn is_finished(&self) -> bool {
            true
        }

        fn read_pcm_i16(&self, _: usize, out: &mut [i16]) {
            out.fill(0);
        }
    }

    const FAKE_ALIGNER: &str = r#"#!/bin/sh
[ "$(cat clip.txt)" = "twinkle star" ] && [ -z "$(find . -maxdepth 0 -perm /077)" ] && [ "$(wc -c < clip.wav)" -eq 64044 ] || exit 3
case "$*" in
"clip.wav --output_dir . --output_format json --language en")
    echo '{"word_segments": [{"word": " twinkle", "start": 0.1, "end": 0.6}, {"word": "star"}]}' > clip.json ;;
"align_one clip.wav clip.txt words model aligned.json --output_format json")
    echo '{"tiers": {"words": {"entries": [[0, 0.5, ""], [0.5, 0.9, "star"]]}}}' > aligned.json ;;
*"--language sleepy") sleep 60 ;;
*) echo "args: $*"; exit 2 ;;
esac
"#;

    #[test]
    fn an_aligner_runs_in_its_own_folder_and_leaves_nothing_behind() {
        let root = std::env::temp_dir().join(format!("hikari-aligner-{}", std::process::id()));
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let program = root.join("aligner");
        std::fs::write(&program, FAKE_ALIGNER).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

        let run_at = |(start_ms, end_ms), seconds, kind, language: &str, cancelled| {
            let job = AlignJob {
                program: kind,
                start_ms,
                end_ms,
                text: "twinkle star".to_owned(),
                language: language.to_owned(),
                dictionary: "words".to_owned(),
                acoustic_model: "model".to_owned(),
            };
            let cancel = AtomicBool::new(cancelled);
            let outcome = run_aligner(
                &work,
                Some(&program),
                &job,
                Some(&Silence(seconds)),
                &cancel,
            );
            assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
            outcome
        };
        let run =
            |kind, language: &str, cancelled| run_at((1000, 3000), 10, kind, language, cancelled);
        let word = |text: &str, start_ms, end_ms| {
            vec![AlignedSpan {
                text: text.to_owned(),
                start_ms,
                end_ms,
            }]
        };

        let whisperx = run(AlignProgram::WhisperX, "en", false);
        assert_eq!(whisperx.words, word("twinkle", 1100, 1600), "{whisperx:?}");
        let mfa = run(AlignProgram::Mfa, "", false);
        assert_eq!(mfa.words, word("star", 1500, 1900), "{mfa:?}");
        let failed = run(AlignProgram::WhisperX, "xx", false);
        assert_eq!(
            failed.message.trim_end(),
            "whisperx stopped with exit code 2: args: clip.wav --output_dir . --output_format json --language xx"
        );
        let stopped = run(AlignProgram::WhisperX, "sleepy", true);
        assert_eq!(stopped.message, "whisperx was stopped.");

        let hour = 3_600_000;
        let whisperx = |times, seconds| run_at(times, seconds, AlignProgram::WhisperX, "en", false);
        let mistyped_end = whisperx((8000, 100 * hour), 10);
        assert_eq!(mistyped_end.words, word("twinkle", 8100, 8600));
        assert_eq!(
            whisperx((11_000, 100 * hour), 10).kind,
            AlignOutcomeKind::Failed
        );
        let too_long = whisperx((0, 100 * hour), 100 * 3600);
        assert!(too_long.message.contains("30 minutes"), "{too_long:?}");

        std::fs::remove_dir_all(&root).unwrap();
    }
}
