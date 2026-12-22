use std::io::Write;
use std::ops::ControlFlow;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use std::{env, fs, io, path};

use hikari_tool_process::{ToolEnd, ToolLimits, ToolStream, run_tool};

use crate::mux::chapters::{ChapterSet, parse_chapters_xml};
use crate::mux::identify::parse_mkvmerge_identify_json;
use crate::mux::{MkvToolNixTools, MuxError, MuxProblem, MuxSource};

const MOST_ANSWER_BYTES: usize = 64 << 20;
const LONGEST_ANSWER: Duration = Duration::from_secs(120);
const LONGEST_LINE: usize = 64 << 10;

pub(super) struct Answer {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Answer {
    pub(super) fn text(&self) -> String {
        let stderr = String::from_utf8_lossy(&self.stderr);
        let stdout = String::from_utf8_lossy(&self.stdout);
        if stderr.trim().is_empty() {
            stdout.trim().to_owned()
        } else {
            stderr.trim().to_owned()
        }
    }
}

/// Runs a tool that only reads and returns everything it printed.
pub(super) fn ask(
    program: &Path,
    args: &[String],
    cancel: Option<&AtomicBool>,
) -> Result<Answer, MuxError> {
    let limits = ToolLimits {
        total: Some(LONGEST_ANSWER),
        cancel,
        ..ToolLimits::default()
    };
    run_for_answer(program, args, limits)
}

/// Runs a tool that changes a file in place, so it is never ended early.
pub(super) fn run_to_its_end(program: &Path, args: &[String]) -> Result<Answer, MuxError> {
    run_for_answer(program, args, ToolLimits::default())
}

fn run_for_answer(
    program: &Path,
    args: &[String],
    limits: ToolLimits<'_>,
) -> Result<Answer, MuxError> {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit_code = run(program, args, limits, |stream, bytes| {
        let kept = match stream {
            ToolStream::Stdout => &mut stdout,
            ToolStream::Stderr => &mut stderr,
        };
        let room = MOST_ANSWER_BYTES.saturating_sub(kept.len());
        kept.extend_from_slice(&bytes[..room.min(bytes.len())]);
    })?;
    Ok(Answer {
        exit_code,
        stdout,
        stderr,
    })
}

/// Runs a tool and hands each line to `on_line` as it is printed.
pub(super) fn run_for_lines(
    program: &Path,
    args: &[String],
    cancel: Option<&AtomicBool>,
    mut on_line: impl FnMut(&str),
) -> Result<i32, MuxError> {
    let limits = ToolLimits {
        cancel,
        ..ToolLimits::default()
    };
    let mut partial = [Vec::new(), Vec::new()];
    let exit_code = run(program, args, limits, |stream, bytes| {
        let line = &mut partial[usize::from(stream == ToolStream::Stderr)];
        for &byte in bytes {
            if byte == b'\n' || byte == b'\r' {
                on_line(&String::from_utf8_lossy(line));
                line.clear();
            } else if line.len() < LONGEST_LINE {
                line.push(byte);
            }
        }
    })?;
    for line in partial {
        on_line(&String::from_utf8_lossy(&line));
    }
    Ok(exit_code)
}

fn run(
    program: &Path,
    args: &[String],
    limits: ToolLimits<'_>,
    mut on_output: impl FnMut(ToolStream, &[u8]),
) -> Result<i32, MuxError> {
    let name = program.file_stem().unwrap_or_default().to_string_lossy();
    let mut command = Command::new(program);
    command.args(args);
    let end = run_tool(command, Vec::new(), limits, |stream, bytes| {
        on_output(stream, bytes);
        ControlFlow::Continue(())
    })
    .map_err(|e| {
        MuxError::new(
            MuxProblem::MissingTool,
            format!("Could not launch {name}: {e}"),
        )
    })?;
    match end {
        ToolEnd::Exited(status) => Ok(status.code().unwrap_or(FAILED)),
        ToolEnd::Cancelled => Err(cancelled()),
        ToolEnd::TimedOut | ToolEnd::Stopped => Err(MuxError::new(
            MuxProblem::ProcessFailed,
            format!("{name} didn't answer in time."),
        )),
    }
}

/// MKVToolNix exits with 0 when done, 1 when done with warnings, and 2 when it failed.
pub(super) const DONE_WITH_WARNINGS: i32 = 1;
const FAILED: i32 = 2;

pub(super) fn cancelled() -> MuxError {
    MuxError::new(MuxProblem::Cancelled, "Mux operation was cancelled.")
}

/// Reads tracks, attachments and the title of any file mkvmerge can take (`mkvmerge -J`).
pub fn read_source(
    tools: &MkvToolNixTools,
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<MuxSource, MuxError> {
    let answer = ask(
        &tools.mkvmerge,
        &["-J".to_owned(), path_argument(path)],
        cancel,
    )?;
    let source = parse_mkvmerge_identify_json(&answer.stdout);
    match source {
        Ok(source) if source.supported => Ok(source),
        _ => Err(MuxError::new(
            MuxProblem::InvalidInput,
            format!("MKVToolNix can't read {}.", path.display()),
        )),
    }
}

/// Reads every edition and chapter of a Matroska file (`mkvextract … chapters`).
pub fn read_chapters(
    tools: &MkvToolNixTools,
    matroska: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<ChapterSet, MuxError> {
    let args = [path_argument(matroska), "chapters".to_owned()];
    let answer = ask(&tools.mkvextract, &args, cancel)?;
    if answer.exit_code > DONE_WITH_WARNINGS {
        return Err(MuxError::new(
            MuxProblem::ProcessFailed,
            format!("mkvextract failed: {}", answer.text()),
        ));
    }
    if answer.stdout.trim_ascii().is_empty() {
        return Ok(ChapterSet::default());
    }
    parse_chapters_xml(&answer.stdout)
}

/// MKVToolNix takes an argument that starts with `@` as an options file, so paths go in whole.
pub(super) fn path_argument(file: &Path) -> String {
    path::absolute(file)
        .unwrap_or_else(|_| file.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Whether both paths lead to one file, through any link, spelling or relative form.
pub fn is_same_file(a: &Path, b: &Path) -> bool {
    a == b || same_file::is_same_file(a, b).unwrap_or(false)
}

/// An mkvmerge options file that goes away with this value.
pub(super) struct OptionsFile {
    pub path: path::PathBuf,
}

impl OptionsFile {
    pub(super) fn write(options: &[String]) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("hikarisub-mux-{}-{number}.json", std::process::id());
            let path = env::temp_dir().join(name);
            match fs::File::create_new(&path) {
                Ok(mut file) => {
                    let created = Self { path };
                    file.write_all(&serde_json::to_vec_pretty(options)?)?;
                    return Ok(created);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for OptionsFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
