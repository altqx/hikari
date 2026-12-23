use std::ffi::OsString;
use std::ops::ControlFlow;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Duration;

use hikari_tool_process::{ToolEnd, ToolLimits, ToolStream, run_tool};

use crate::progress::{GitProgress, ProgressReader};

/// Raw outcome of running one Git subprocess.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitCommandOutput {
    pub started: bool,
    pub timed_out: bool,
    pub cancelled: bool,
    pub too_large: bool,
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Execution options for [`run_git_command`].
pub struct RunOptions<'a> {
    pub program: &'a Path,
    pub cwd: &'a Path,
    pub args: &'a [String],
    pub env: &'a [(OsString, OsString)],
    pub stdin: &'a [u8],
    pub stdout_cap: usize,
    pub stderr_cap: usize,
    pub timeout_ms: u64,
    /// Replaces `timeout_ms` with a limit on the time without output.
    pub stall_timeout_ms: Option<u64>,
    pub prompts_open: Option<&'a AtomicUsize>,
    pub cancel: Option<&'a AtomicBool>,
    pub on_progress: Option<&'a (dyn Fn(GitProgress) + Send + Sync)>,
}

/// Runs `git` with bounded stdout/stderr, a hard or stall timeout, progress, and cancellation.
pub fn run_git_command(opts: RunOptions<'_>) -> GitCommandOutput {
    let not_started = GitCommandOutput {
        exit_code: -1,
        ..Default::default()
    };
    if opts.program.as_os_str().is_empty() {
        return not_started;
    }
    if !opts.cwd.is_dir() {
        return GitCommandOutput {
            started: true,
            exit_code: 128,
            stderr: b"fatal: not a git repository".to_vec(),
            ..Default::default()
        };
    }

    let mut command = Command::new(opts.program);
    command
        .args(opts.args)
        .current_dir(opts.cwd)
        .env_clear()
        .envs(opts.env.iter().map(|(k, v)| (k, v)));
    let stall = opts.stall_timeout_ms.map(Duration::from_millis);
    let limits = ToolLimits {
        total: stall
            .is_none()
            .then(|| Duration::from_millis(opts.timeout_ms)),
        quiet: stall,
        prompts_open: opts.prompts_open,
        cancel: opts.cancel,
        wanted: None,
    };

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut progress = ProgressReader::default();
    let end = run_tool(command, opts.stdin.to_vec(), limits, |stream, bytes| {
        match stream {
            ToolStream::Stdout => {
                if stdout.len() + bytes.len() > opts.stdout_cap {
                    return ControlFlow::Break(());
                }
                stdout.extend_from_slice(bytes);
            }
            ToolStream::Stderr => {
                if let Some(on_progress) = opts.on_progress {
                    progress.read(bytes, on_progress);
                }
                let room = opts.stderr_cap.saturating_sub(stderr.len());
                stderr.extend_from_slice(&bytes[..room.min(bytes.len())]);
            }
        }
        ControlFlow::Continue(())
    });

    let ended_early = GitCommandOutput {
        started: true,
        exit_code: -1,
        ..Default::default()
    };
    match end {
        Err(_) => not_started,
        Ok(ToolEnd::Exited(status)) => GitCommandOutput {
            started: true,
            exit_code: status.code().unwrap_or(-1),
            stdout,
            stderr,
            ..Default::default()
        },
        Ok(ToolEnd::Cancelled) => GitCommandOutput {
            cancelled: true,
            ..ended_early
        },
        Ok(ToolEnd::TimedOut) => GitCommandOutput {
            timed_out: true,
            ..ended_early
        },
        Ok(ToolEnd::Stopped) => GitCommandOutput {
            too_large: true,
            ..ended_early
        },
    }
}
