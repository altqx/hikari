use hikari_seams::{ProcessHandle, StartedProcess};
use std::io;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) enum Launch {
    Program(Command),
    Started(StartedProcess),
}

impl Launch {
    pub(crate) fn start(self) -> io::Result<StartedProcess> {
        match self {
            Self::Program(command) => spawn(command),
            Self::Started(process) => Ok(process),
        }
    }
}

fn spawn(mut command: Command) -> io::Result<StartedProcess> {
    let mut child = hikari_tool_process::without_console(&mut command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    Ok(StartedProcess {
        handle: Box::new(PlainChild(child)),
        stdin: Box::new(stdin),
        stdout: Box::new(stdout),
        stderr: Box::new(stderr),
    })
}

struct PlainChild(Child);

impl ProcessHandle for PlainChild {
    fn id(&self) -> u32 {
        self.0.id()
    }

    fn wait(&mut self) -> io::Result<i32> {
        Ok(self.0.wait()?.code().unwrap_or(-1))
    }

    fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(Some(status.code().unwrap_or(-1)));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn kill_tree(&mut self) {
        let _ = self.0.kill();
    }
}
