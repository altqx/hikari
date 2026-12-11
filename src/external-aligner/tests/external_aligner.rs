use hikari_external_aligner::{
    AlignJob, AlignOutcomeKind, AlignProgram, AudioSource, ExternalAligner, mfa_words, wav_bytes,
    whisperx_words,
};
#[cfg(not(unix))]
use hikari_external_aligner::{ProcessResult, ProcessRunner};
use std::path::{Path, PathBuf};
#[cfg(not(unix))]
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

struct SilenceAudio {
    sample_rate: u32,
}

impl AudioSource for SilenceAudio {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn is_finished(&self) -> bool {
        true
    }

    fn read_pcm_i16(&self, _start_sample: usize, out: &mut [i16]) {
        out.fill(0);
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "hikari-aligner-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// parity: ExternalAlignerJson.WhisperXWordSegmentsComeFirst
#[test]
fn whisperx_word_segments_come_first() {
    let json = br#"{"segments": [{"words": [{"word": "no", "start": 9, "end": 9.5}]}],
        "word_segments": [{"word": " twin", "start": 0.25, "end": 0.5}, {"word": "kle"}, {"word": "star", "start": 1, "end": 1.75}]}"#;
    let words = whisperx_words(json, 1000);
    assert_eq!(words.len(), 2);
    assert_eq!(words[0].text, "twin");
    assert_eq!(words[0].start_ms, 1250);
    assert_eq!(words[0].end_ms, 1500);
    assert_eq!(words[1].end_ms, 2750);
}

// parity: ExternalAlignerJson.WhisperXFallsBackToEachSegmentsWords
#[test]
fn whisperx_falls_back_to_each_segments_words() {
    let json = br#"{"segments": [{"words": [{"word": "a", "start": 0, "end": 0.1}]},
        {"words": [{"word": "b", "start": 0.2, "end": 0.3}]}]}"#;
    let words = whisperx_words(json, 0);
    assert_eq!(words.len(), 2);
    assert_eq!(words[1].text, "b");
    assert_eq!(words[1].start_ms, 200);
}

// parity: ExternalAlignerJson.MfaSkipsSilence
#[test]
fn mfa_skips_silence() {
    let json = br#"{"tiers": {"words": {"type": "interval", "entries": [[0, 0.5, ""], [0.5, 0.9, "twinkle"],
        [0.9, 1.4, "star"]]}, "phones": {"entries": [[0, 1, "t"]]}}}"#;
    let words = mfa_words(json, 2000);
    assert_eq!(words.len(), 2);
    assert_eq!(words[0].text, "twinkle");
    assert_eq!(words[0].start_ms, 2500);
    assert_eq!(words[1].end_ms, 3400);
}

// parity: ExternalAlignerJson.TheClipIsAMono16BitWav
#[test]
fn the_clip_is_a_mono_16_bit_wav() {
    let wav = wav_bytes(&[1, -1], 16000);
    assert_eq!(wav.len(), 48);
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(wav[22], 1);
    assert_eq!(u16::from_le_bytes([wav[24], wav[25]]), 16000);
    assert_eq!(wav[46], 0xFF);
}

// parity: ExternalAlignerTest.AMissingProgramIsNamed
#[test]
fn a_missing_program_is_named() {
    let work = TempDir::new("missing");
    let mut aligner = ExternalAligner::new(work.path());
    aligner.set_lookup(|_| None);
    let audio = SilenceAudio { sample_rate: 16000 };
    let job = AlignJob {
        program: AlignProgram::WhisperX,
        start_ms: 0,
        end_ms: 1000,
        text: "twinkle".to_owned(),
        language: String::new(),
        dictionary: String::new(),
        acoustic_model: String::new(),
    };
    let outcome = aligner.run_sync(&job, Some(&audio));
    assert_eq!(outcome.kind, AlignOutcomeKind::Missing);
    assert!(outcome.message.contains("WhisperX"));
}

// parity: ExternalAlignerTest.NoAudioIsNamed
#[test]
fn no_audio_is_named() {
    let work = TempDir::new("noaudio");
    let mut aligner = ExternalAligner::new(work.path());
    aligner.set_lookup(|name| Some(PathBuf::from(name)));
    let job = AlignJob {
        program: AlignProgram::WhisperX,
        start_ms: 0,
        end_ms: 1000,
        text: "twinkle".to_owned(),
        language: String::new(),
        dictionary: String::new(),
        acoustic_model: String::new(),
    };
    let outcome = aligner.run_sync(&job, None);
    assert_eq!(outcome.kind, AlignOutcomeKind::NoAudio);
}

#[cfg(unix)]
fn write_script(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("aligner");
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

// parity: ExternalAlignerTest.WhisperXRunsInItsOwnFolderAndItsWordsAreRead
#[test]
fn whisperx_runs_in_its_own_folder_and_its_words_are_read() {
    let work = TempDir::new("whisperx-work");
    let mut aligner = ExternalAligner::new(work.path());
    let audio = SilenceAudio { sample_rate: 16000 };

    #[cfg(unix)]
    let _bin = {
        let bin = TempDir::new("whisperx-bin");
        let path = write_script(
            bin.path(),
            r#"
[ "$1" = clip.wav ] && [ -s clip.wav ] && [ "$(cat clip.txt)" = "twinkle star" ] || exit 3
[ "$6" = --language ] && [ "$7" = en ] || exit 4
echo '{"word_segments": [{"word": "twinkle", "start": 0.1, "end": 0.6}, {"word": "star", "start": 0.7, "end": 1.2}]}' > clip.json
"#,
        );
        aligner.set_lookup(move |name| (name == "whisperx").then(|| path.clone()));
        bin
    };

    #[cfg(not(unix))]
    {
        struct FakeWhisperX;
        impl ProcessRunner for FakeWhisperX {
            fn run(
                &self,
                _program: &Path,
                args: &[String],
                work_dir: &Path,
            ) -> Result<ProcessResult, String> {
                assert_eq!(args.first().map(String::as_str), Some("clip.wav"));
                assert!(std::fs::metadata(work_dir.join("clip.wav")).unwrap().len() > 0);
                assert_eq!(
                    std::fs::read_to_string(work_dir.join("clip.txt")).unwrap(),
                    "twinkle star"
                );
                assert_eq!(args.get(5).map(String::as_str), Some("--language"));
                assert_eq!(args.get(6).map(String::as_str), Some("en"));
                std::fs::write(
                    work_dir.join("clip.json"),
                    r#"{"word_segments": [{"word": "twinkle", "start": 0.1, "end": 0.6}, {"word": "star", "start": 0.7, "end": 1.2}]}"#,
                )
                .unwrap();
                Ok(ProcessResult {
                    exit_code: Some(0),
                    output: String::new(),
                })
            }
        }
        aligner.set_lookup(|name| (name == "whisperx").then(|| PathBuf::from("whisperx")));
        aligner.set_runner(Arc::new(FakeWhisperX));
    }

    let job = AlignJob {
        program: AlignProgram::WhisperX,
        start_ms: 1000,
        end_ms: 3000,
        text: "twinkle star".to_owned(),
        language: "en".to_owned(),
        dictionary: String::new(),
        acoustic_model: String::new(),
    };
    let outcome = aligner.run_sync(&job, Some(&audio));
    assert_eq!(
        outcome.kind,
        AlignOutcomeKind::Aligned,
        "{}",
        outcome.message
    );
    assert_eq!(outcome.words.len(), 2);
    assert_eq!(outcome.words[0].start_ms, 1100);
    assert_eq!(outcome.words[1].end_ms, 2200);
    assert!(std::fs::read_dir(work.path()).unwrap().next().is_none());
}

// parity: ExternalAlignerTest.MfaGetsTheModelsAndAFailureKeepsItsOutput
#[test]
fn mfa_gets_the_models_and_a_failure_keeps_its_output() {
    let work = TempDir::new("mfa-work");
    let mut aligner = ExternalAligner::new(work.path());
    let audio = SilenceAudio { sample_rate: 16000 };

    #[cfg(unix)]
    let _bin = {
        let bin = TempDir::new("mfa-bin");
        let path = write_script(bin.path(), "echo \"args: $1 $4 $5\" ; exit 2\n");
        aligner.set_lookup(move |name| (name == "mfa").then(|| path.clone()));
        bin
    };

    #[cfg(not(unix))]
    {
        struct FakeMfa;
        impl ProcessRunner for FakeMfa {
            fn run(
                &self,
                _program: &Path,
                args: &[String],
                _work_dir: &Path,
            ) -> Result<ProcessResult, String> {
                Ok(ProcessResult {
                    exit_code: Some(2),
                    output: format!("args: {} {} {}", args[0], args[3], args[4]),
                })
            }
        }
        aligner.set_lookup(|name| (name == "mfa").then(|| PathBuf::from("mfa")));
        aligner.set_runner(Arc::new(FakeMfa));
    }

    let job = AlignJob {
        program: AlignProgram::Mfa,
        start_ms: 0,
        end_ms: 1000,
        text: "star".to_owned(),
        language: String::new(),
        dictionary: "english_mfa".to_owned(),
        acoustic_model: "english_us_arpa".to_owned(),
    };
    let outcome = aligner.run_sync(&job, Some(&audio));
    assert_eq!(outcome.kind, AlignOutcomeKind::Failed);
    assert!(
        outcome.message.contains("exit code 2"),
        "{}",
        outcome.message
    );
    assert!(
        outcome
            .message
            .contains("args: align_one english_mfa english_us_arpa"),
        "{}",
        outcome.message
    );
}
