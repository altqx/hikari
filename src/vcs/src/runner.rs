use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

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
    pub stall_timeout_ms: Option<u64>,
    pub cancel: Option<Arc<AtomicBool>>,
}

/// Runs `git` with bounded stdout/stderr, hard or stall timeout, and optional cooperative cancellation.
pub fn run_git_command(opts: RunOptions<'_>) -> GitCommandOutput {
    if opts.program.as_os_str().is_empty() {
        return GitCommandOutput {
            started: false,
            exit_code: -1,
            ..Default::default()
        };
    }
    if !opts.cwd.is_dir() {
        return GitCommandOutput {
            started: true,
            exit_code: 128,
            stderr: b"fatal: not a git repository".to_vec(),
            ..Default::default()
        };
    }
    if opts
        .cancel
        .as_ref()
        .is_some_and(|c| c.load(Ordering::SeqCst))
    {
        return GitCommandOutput {
            started: true,
            cancelled: true,
            exit_code: -1,
            ..Default::default()
        };
    }

    let mut cmd = Command::new(opts.program);
    cmd.args(opts.args)
        .current_dir(opts.cwd)
        .env_clear()
        .envs(opts.env.iter().map(|(k, v)| (k, v)))
        .stdin(if opts.stdin.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let Ok(mut child) = cmd.spawn() else {
        return GitCommandOutput {
            started: false,
            exit_code: -1,
            ..Default::default()
        };
    };

    if !opts.stdin.is_empty()
        && let Some(mut stdin_pipe) = child.stdin.take()
    {
        let input = opts.stdin.to_vec();
        thread::spawn(move || {
            let _ = stdin_pipe.write_all(&input);
        });
    }

    let epoch = Instant::now();
    let last_activity_ms = Arc::new(AtomicU64::new(0));
    let too_large = Arc::new(AtomicBool::new(false));

    let stdout_pipe = child.stdout.take();
    let stdout_cap = opts.stdout_cap;
    let out_activity = Arc::clone(&last_activity_ms);
    let out_too_large = Arc::clone(&too_large);
    let stdout_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        out_activity.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
                        if buf.len().saturating_add(n) > stdout_cap {
                            let take = stdout_cap.saturating_sub(buf.len());
                            buf.extend_from_slice(&chunk[..take]);
                            out_too_large.store(true, Ordering::SeqCst);
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    Err(_) => break,
                }
            }
        }
        buf
    });

    let stderr_pipe = child.stderr.take();
    let stderr_cap = opts.stderr_cap;
    let err_activity = Arc::clone(&last_activity_ms);
    let stderr_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        err_activity.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
                        if buf.len() < stderr_cap {
                            let take = (stderr_cap - buf.len()).min(n);
                            buf.extend_from_slice(&chunk[..take]);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        buf
    });

    let mut timed_out = false;
    let mut cancelled = false;
    let exit_code = loop {
        if opts
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::SeqCst))
        {
            cancelled = true;
            let _ = child.kill();
            let _ = child.wait();
            break -1;
        }
        if too_large.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            break -1;
        }
        let elapsed_ms = epoch.elapsed().as_millis() as u64;
        let hit_hard = opts.stall_timeout_ms.is_none() && elapsed_ms >= opts.timeout_ms;
        let hit_stall = opts.stall_timeout_ms.is_some_and(|stall| {
            elapsed_ms.saturating_sub(last_activity_ms.load(Ordering::Relaxed)) >= stall
        });
        if hit_hard || hit_stall {
            timed_out = true;
            let _ = child.kill();
            let _ = child.wait();
            break -1;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) => thread::sleep(Duration::from_millis(2)),
            Err(_) => break -1,
        }
    };

    let exceeded = too_large.load(Ordering::SeqCst);
    let (stdout, stderr) = if timed_out || cancelled || exceeded {
        (Vec::new(), Vec::new())
    } else {
        (
            stdout_handle.join().unwrap_or_default(),
            stderr_handle.join().unwrap_or_default(),
        )
    };
    GitCommandOutput {
        started: true,
        timed_out,
        cancelled,
        too_large: exceeded,
        exit_code,
        stdout,
        stderr,
    }
}
