#![forbid(unsafe_code)]

use std::hash::{BuildHasher as _, RandomState};
use std::io::{self, PipeWriter, Read, Write as _};
use std::ops::ControlFlow;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(10);
const QUICK_POLL: Duration = Duration::from_millis(2);
const QUICK_TOOL: Duration = Duration::from_millis(200);
const DRAIN_AFTER_EXIT: Duration = Duration::from_millis(500);
#[cfg(unix)]
const CLEAN_UP_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolEnd {
    Exited(ExitStatus),
    Cancelled,
    TimedOut,
    /// The output callback returned [`ControlFlow::Break`].
    Stopped,
}

/// When [`run_tool`] ends a tool early.
#[derive(Default, Clone, Copy)]
pub struct ToolLimits<'a> {
    pub total: Option<Duration>,
    /// The longest time without output. It doesn't run while `prompts_open` is above zero.
    pub quiet: Option<Duration>,
    pub prompts_open: Option<&'a AtomicUsize>,
    pub cancel: Option<&'a AtomicBool>,
    /// Asked while the tool runs: false cancels it.
    pub wanted: Option<&'a dyn Fn() -> bool>,
}

/// Runs `command` to its end and hands its output to `on_output` as it arrives.
///
/// Ending early ends every process the tool started. On Unix the tool is asked first, so it can
/// remove its lock and partial files. A background process that outlives the tool and keeps its
/// pipes open doesn't hold this call up.
pub fn run_tool(
    mut command: Command,
    stdin: Vec<u8>,
    limits: ToolLimits<'_>,
    on_output: impl FnMut(ToolStream, &[u8]) -> ControlFlow<()>,
) -> io::Result<ToolEnd> {
    lead_own_process_tree(&mut command);
    let ((stdout, to_stdout), (stderr, to_stderr)) = (io::pipe()?, io::pipe()?);
    let from_tool = (to_stdout.try_clone()?, to_stderr.try_clone()?);
    let marker = Marker::new();
    let own_ends = Some([to_stdout, to_stderr]);
    command
        .stdin(if stdin.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(from_tool.0)
        .stderr(from_tool.1);
    let mut child = command.spawn()?;
    drop(command);

    if let Some(mut pipe) = child.stdin.take() {
        thread::spawn(move || {
            let _ = pipe.write_all(&stdin);
        });
    }
    drive_child(
        &mut child, stdout, stderr, own_ends, marker, limits, None, on_output,
    )
}

/// Runs `command` while `feed_stdin` streams bytes into its stdin pipe on a scoped worker thread.
///
/// Cancellation or timeout sets `stop` and terminates the entire child process tree before returning,
/// so `feed_stdin` unblocks cleanly even when piping raw frames to a long-running encoder.
pub fn run_tool_streaming_stdin<E: Send>(
    mut command: Command,
    limits: ToolLimits<'_>,
    feed_stdin: impl FnOnce(ChildStdin, &AtomicBool) -> Result<(), E> + Send,
    on_output: impl FnMut(ToolStream, &[u8]) -> ControlFlow<()>,
) -> io::Result<(ToolEnd, Result<(), E>)> {
    lead_own_process_tree(&mut command);
    let ((stdout, to_stdout), (stderr, to_stderr)) = (io::pipe()?, io::pipe()?);
    let from_tool = (to_stdout.try_clone()?, to_stderr.try_clone()?);
    let marker = Marker::new();
    let own_ends = Some([to_stdout, to_stderr]);
    command
        .stdin(Stdio::piped())
        .stdout(from_tool.0)
        .stderr(from_tool.1);
    let mut child = command.spawn()?;
    drop(command);

    let stdin_pipe = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("child stdin pipe unavailable"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_feeder = Arc::clone(&stop);

    thread::scope(|scope| {
        let feeder = scope.spawn(move || feed_stdin(stdin_pipe, &stop_for_feeder));
        let drive_res = drive_child(
            &mut child,
            stdout,
            stderr,
            own_ends,
            marker,
            limits,
            Some(&stop),
            on_output,
        );
        stop.store(true, Ordering::SeqCst);
        if drive_res.is_err() {
            end_process_tree(&mut child);
        }
        let feed_result = match feeder.join() {
            Ok(res) => res,
            Err(_) => {
                return Err(io::Error::other("stdin feeder thread panicked"));
            }
        };
        let end = drive_res?;
        Ok((end, feed_result))
    })
}

#[allow(clippy::too_many_arguments)]
fn drive_child(
    child: &mut Child,
    stdout: io::PipeReader,
    stderr: io::PipeReader,
    mut own_ends: Option<[PipeWriter; 2]>,
    marker: Marker,
    limits: ToolLimits<'_>,
    stop_stdin: Option<&AtomicBool>,
    mut on_output: impl FnMut(ToolStream, &[u8]) -> ControlFlow<()>,
) -> io::Result<ToolEnd> {
    let (sender, output) = sync_channel(16);
    forward(stdout, ToolStream::Stdout, marker, sender.clone());
    forward(stderr, ToolStream::Stderr, marker, sender);

    let started = Instant::now();
    let mut last_output = started;
    let mut exited: Option<(ExitStatus, Instant)> = None;
    let mut to_read_out = 2;
    loop {
        let poll = if started.elapsed() < QUICK_TOOL {
            QUICK_POLL
        } else {
            POLL
        };
        let pipes_open = match output.recv_timeout(poll) {
            Ok(FromPipe::ReadOut) => {
                to_read_out -= 1;
                true
            }
            Ok(FromPipe::Output(stream, bytes)) => {
                last_output = Instant::now();
                if on_output(stream, &bytes).is_break() {
                    if let Some(stop) = stop_stdin {
                        stop.store(true, Ordering::SeqCst);
                    }
                    end_process_tree(child);
                    return Ok(ToolEnd::Stopped);
                }
                true
            }
            Err(RecvTimeoutError::Timeout) => true,
            Err(RecvTimeoutError::Disconnected) => false,
        };

        if let Some((status, at)) = exited {
            let is_quiet = last_output.max(at).elapsed() >= DRAIN_AFTER_EXIT;
            if !pipes_open || (to_read_out == 0 && is_quiet) {
                return Ok(ToolEnd::Exited(status));
            }
            continue;
        }
        if limits.cancel.is_some_and(|c| c.load(Ordering::SeqCst))
            || limits.wanted.is_some_and(|wanted| !wanted())
        {
            if let Some(stop) = stop_stdin {
                stop.store(true, Ordering::SeqCst);
            }
            end_process_tree(child);
            return Ok(ToolEnd::Cancelled);
        }
        if limits
            .prompts_open
            .is_some_and(|open| open.load(Ordering::SeqCst) > 0)
        {
            last_output = Instant::now();
        }
        if limits.total.is_some_and(|most| started.elapsed() >= most)
            || limits
                .quiet
                .is_some_and(|most| last_output.elapsed() >= most)
        {
            if let Some(stop) = stop_stdin {
                stop.store(true, Ordering::SeqCst);
            }
            end_process_tree(child);
            return Ok(ToolEnd::TimedOut);
        }
        match child.try_wait()? {
            Some(status) => {
                exited = Some((status, Instant::now()));
                if let Some(own_ends) = own_ends.take() {
                    thread::spawn(move || mark_ends(own_ends, marker));
                }
            }
            None if !pipes_open => thread::sleep(QUICK_POLL),
            None => {}
        }
    }
}

enum FromPipe {
    Output(ToolStream, Vec<u8>),
    /// All that the tool wrote before it exited came before this.
    ReadOut,
}

const NEVER_IN_TEXT: u8 = 0xFF;

/// Written into a tool's pipes once it exited, to tell its last output from output still to come.
#[derive(Debug, Clone, Copy)]
struct Marker([u8; 16]);

impl Marker {
    fn new() -> Self {
        let random = || RandomState::new().hash_one(0).to_ne_bytes();
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&random());
        bytes[8..].copy_from_slice(&random());
        bytes[0] = NEVER_IN_TEXT;
        Self(bytes)
    }

    /// Takes the marker out of `read`. Without one, gives how many bytes at the end may start it.
    fn take_out(&self, read: &mut Vec<u8>) -> Result<(), usize> {
        let mut windows = read.windows(self.0.len());
        if let Some(at) = windows.position(|bytes| bytes == self.0) {
            read.drain(at..at + self.0.len());
            return Ok(());
        }
        let longest = read.len().min(self.0.len() - 1);
        let starts = |length: &usize| read.ends_with(&self.0[..*length]);
        Err((0..=longest).rev().find(starts).unwrap_or(0))
    }
}

fn mark_ends(own_ends: [PipeWriter; 2], marker: Marker) {
    for mut end in own_ends {
        let _ = end.write_all(&marker.0);
    }
}

fn forward(
    mut pipe: impl Read + Send + 'static,
    stream: ToolStream,
    marker: Marker,
    sender: SyncSender<FromPipe>,
) {
    thread::spawn(move || {
        let mut chunk = [0u8; 16 * 1024];
        let mut read = Vec::new();
        let mut is_read_out = false;
        loop {
            let has_ended = match pipe.read(&mut chunk) {
                Ok(0) => true,
                Ok(n) => {
                    read.extend_from_slice(&chunk[..n]);
                    false
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => true,
            };
            let mut held_back = 0;
            let was_read_out = is_read_out;
            if !is_read_out {
                match marker.take_out(&mut read) {
                    Ok(()) => is_read_out = true,
                    Err(may_be_marker) if !has_ended => held_back = may_be_marker,
                    Err(_) => {}
                }
            }
            let output: Vec<u8> = read.drain(..read.len() - held_back).collect();
            if !output.is_empty() && sender.send(FromPipe::Output(stream, output)).is_err() {
                return;
            }
            let is_new = is_read_out && !was_read_out;
            if is_new && sender.send(FromPipe::ReadOut).is_err() {
                return;
            }
            if has_ended {
                return;
            }
        }
    });
}

#[cfg(unix)]
fn lead_own_process_tree(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(windows)]
fn lead_own_process_tree(command: &mut Command) {
    without_console(command);
}

/// Keeps a command-line program from opening a console window of its own: the app has none to share on Windows.
/// Replaces other creation flags. Does nothing on other systems.
pub fn without_console(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW);
    command
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(unix)]
fn end_process_tree(child: &mut Child) {
    use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};

    let leader = Pid::from_child(child);
    let _ = kill_process_group(leader, Signal::TERM);
    let asked = Instant::now();
    // Not reaping the leader keeps its process group id from being reused before the last signal.
    let peek = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
    while asked.elapsed() < CLEAN_UP_GRACE && matches!(waitid(WaitId::Pid(leader), peek), Ok(None))
    {
        thread::sleep(POLL);
    }
    let _ = kill_process_group(leader, Signal::KILL);
    let _ = child.wait();
}

/// `taskkill` follows parent process ids, so it misses a process whose parent has already exited.
#[cfg(windows)]
fn end_process_tree(child: &mut Child) {
    use std::os::windows::process::CommandExt;
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let _ = Command::new(std::path::Path::new(&windows).join(r"System32\taskkill.exe"))
        .args(["/F", "/T", "/PID", &child.id().to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use rustix::process::{Pid, test_kill_process};

    #[test]
    fn the_marker_after_the_last_output_is_found_however_the_pipe_is_read() {
        let marker = Marker::new();
        let written = [&b"last line"[..], &marker.0, b"from a child"].concat();
        for first in 0..=written.len() {
            let mut read = written[..first].to_vec();
            let mut output = Vec::new();
            if let Err(may_be_marker) = marker.take_out(&mut read) {
                output.extend(read.drain(..read.len() - may_be_marker));
                read.extend_from_slice(&written[first..]);
                assert_eq!(marker.take_out(&mut read), Ok(()), "{first}");
            } else {
                read.extend_from_slice(&written[first..]);
            }
            output.append(&mut read);
            assert_eq!(output, b"last linefrom a child", "{first}");
        }
    }

    #[test]
    fn a_finished_line_is_never_held_back() {
        for _ in 0..4096 {
            let mut read = b"#GUI#progress 50%\n".to_vec();
            assert_eq!(Marker::new().take_out(&mut read), Err(0));
        }
    }

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    fn is_running(pid: i32) -> bool {
        Pid::from_raw(pid).is_some_and(|pid| test_kill_process(pid).is_ok())
    }

    #[test]
    fn cancelling_lets_the_tool_clean_up_and_ends_its_children() {
        let lock = std::env::temp_dir().join(format!("hikari-tool-lock-{}", std::process::id()));
        std::fs::write(&lock, "").unwrap();
        let mut command = shell("trap 'rm \"$LOCK\"; exit 0' TERM; sleep 60 & echo $!; wait");
        command.env("LOCK", &lock);
        let cancel = AtomicBool::new(false);
        let mut seen = String::new();
        let end = run_tool(
            command,
            Vec::new(),
            ToolLimits {
                cancel: Some(&cancel),
                ..ToolLimits::default()
            },
            |_, bytes| {
                seen.push_str(&String::from_utf8_lossy(bytes));
                cancel.store(true, Ordering::SeqCst);
                ControlFlow::Continue(())
            },
        )
        .unwrap();

        assert_eq!(end, ToolEnd::Cancelled);
        assert!(!lock.exists());
        let child: i32 = seen.trim().parse().unwrap();
        let ended = Instant::now();
        while is_running(child) && ended.elapsed() < Duration::from_secs(5) {
            thread::sleep(POLL);
        }
        assert!(!is_running(child));
    }

    #[test]
    fn a_background_process_holding_the_pipes_does_not_block_the_result() {
        let mut background = String::new();
        let end = run_tool(
            shell("sleep 60 & echo $!; exit 3"),
            Vec::new(),
            ToolLimits::default(),
            |_, bytes| {
                background.push_str(&String::from_utf8_lossy(bytes));
                ControlFlow::Continue(())
            },
        )
        .unwrap();
        let _ = rustix::process::kill_process(
            Pid::from_raw(background.trim().parse().unwrap()).unwrap(),
            rustix::process::Signal::KILL,
        );
        assert!(matches!(end, ToolEnd::Exited(status) if status.code() == Some(3)));
    }

    #[test]
    fn an_open_prompt_pauses_the_quiet_limit() {
        let prompts = AtomicUsize::new(1);
        let limits = ToolLimits {
            quiet: Some(Duration::from_millis(100)),
            prompts_open: Some(&prompts),
            ..ToolLimits::default()
        };
        let answered = run_tool(shell("sleep 0.4"), Vec::new(), limits, |_, _| {
            ControlFlow::Continue(())
        })
        .unwrap();
        assert!(matches!(answered, ToolEnd::Exited(status) if status.success()));

        prompts.store(0, Ordering::SeqCst);
        let stalled = run_tool(shell("sleep 60"), Vec::new(), limits, |_, _| {
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(stalled, ToolEnd::TimedOut);
    }

    #[test]
    fn streaming_stdin_unwinds_cleanly_when_cancelled_against_stalled_reader() {
        let cancel = AtomicBool::new(false);
        let limits = ToolLimits {
            cancel: Some(&cancel),
            ..ToolLimits::default()
        };
        let (end, feed_result) = run_tool_streaming_stdin(
            shell("echo ready; exec sleep 60"),
            limits,
            |mut stdin, stop| -> Result<(), io::Error> {
                let chunk = [0xABu8; 4096];
                while !stop.load(Ordering::SeqCst) {
                    if let Err(err) = stdin.write_all(&chunk) {
                        if stop.load(Ordering::SeqCst) || err.kind() == io::ErrorKind::BrokenPipe {
                            return Ok(());
                        }
                        return Err(err);
                    }
                }
                Ok(())
            },
            |_, bytes| {
                if bytes.windows(5).any(|w| w == b"ready") {
                    cancel.store(true, Ordering::SeqCst);
                }
                ControlFlow::Continue(())
            },
        )
        .unwrap();
        assert_eq!(end, ToolEnd::Cancelled);
        assert!(feed_result.is_ok());
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    fn is_running(pid: &str) -> bool {
        let listed = Command::new("tasklist")
            .args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")])
            .output()
            .unwrap();
        String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
    }

    #[test]
    fn cancelling_ends_a_grandchild() {
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$p = Start-Process ping -ArgumentList '-n 600 127.0.0.1' -NoNewWindow -PassThru; \
             'pid ' + $p.Id + '.'; $p.WaitForExit()",
        ]);
        let cancel = AtomicBool::new(false);
        let limits = ToolLimits {
            cancel: Some(&cancel),
            ..ToolLimits::default()
        };
        let mut seen = String::new();
        let mut grandchild = String::new();
        let end = run_tool(command, Vec::new(), limits, |_, bytes| {
            seen.push_str(&String::from_utf8_lossy(bytes));
            let printed = seen
                .split_once("pid ")
                .and_then(|(_, rest)| rest.split_once('.'));
            if let Some((pid, _)) = printed
                && grandchild.is_empty()
            {
                assert!(is_running(pid));
                grandchild = pid.to_owned();
                cancel.store(true, Ordering::SeqCst);
            }
            ControlFlow::Continue(())
        })
        .unwrap();

        assert_eq!(end, ToolEnd::Cancelled, "{seen}");
        let ended = Instant::now();
        while is_running(&grandchild) && ended.elapsed() < Duration::from_secs(5) {
            thread::sleep(POLL);
        }
        assert!(!is_running(&grandchild));
    }
}
