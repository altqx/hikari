use std::io::{self, ErrorKind, Read, Write};
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED,
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, FILETIME, GENERIC_READ,
    GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetProcessTimes, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};

use crate::user_alone::current_user_sid_string;

const NAME_PREFIX: &str = r"\\.\pipe\hikarisub-ch-";
const NAME_RANDOM_BYTES: usize = 16;
const BUFFER_BYTES: u32 = 64 * 1024;
const BUSY_LIMIT: Duration = Duration::from_secs(20);

struct Owned(HANDLE);

// SAFETY: Win32 handles are process-wide and may be used from any thread.
unsafe impl Send for Owned {}
// SAFETY: The kernel synchronises concurrent calls on one handle.
unsafe impl Sync for Owned {}

impl Owned {
    fn new(raw: HANDLE) -> io::Result<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle that this value owns.
        unsafe { CloseHandle(self.0) };
    }
}

struct Event(Owned);

impl Event {
    fn new(set: bool) -> io::Result<Self> {
        // SAFETY: Creates an unnamed manual-reset event; no pointers are passed.
        Owned::new(unsafe { CreateEventW(ptr::null(), 1, i32::from(set), ptr::null()) }).map(Self)
    }

    fn set(&self) {
        // SAFETY: The event handle is valid while `self` lives.
        unsafe { SetEvent(self.0.0) };
    }

    fn reset(&self) {
        // SAFETY: The event handle is valid while `self` lives.
        unsafe { ResetEvent(self.0.0) };
    }

    fn is_set(&self) -> bool {
        // SAFETY: The event handle is valid while `self` lives.
        unsafe { WaitForSingleObject(self.0.0, 0) == WAIT_OBJECT_0 }
    }
}

fn wait_for_any(events: &[&Event]) -> usize {
    let handles: Vec<HANDLE> = events.iter().map(|event| event.0.0).collect();
    // SAFETY: `handles` holds valid event handles for the whole call.
    let hit =
        unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };
    hit.wrapping_sub(WAIT_OBJECT_0) as usize
}

fn run_until_stopped(
    file: &Owned,
    stops: &[&Event],
    start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
) -> io::Result<usize> {
    if stops.iter().any(|stop| stop.is_set()) {
        return Err(io::Error::from_raw_os_error(ERROR_OPERATION_ABORTED as i32));
    }
    let done = Event::new(false)?;
    let mut overlapped = OVERLAPPED {
        hEvent: done.0.0,
        ..Default::default()
    };
    if start(file.0, &raw mut overlapped) == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(error);
        }
        let mut events = vec![&done];
        events.extend_from_slice(stops);
        if wait_for_any(&events) != 0 {
            // SAFETY: `overlapped` belongs to the operation started above on `file`.
            unsafe { CancelIoEx(file.0, &raw const overlapped) };
        }
    }
    let mut bytes = 0;
    // SAFETY: Waits for the operation to end, so `overlapped` and its buffer outlive it.
    if unsafe { GetOverlappedResult(file.0, &raw const overlapped, &mut bytes, 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bytes as usize)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn random_name() -> io::Result<String> {
    let mut random = [0u8; NAME_RANDOM_BYTES];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let hex: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("{NAME_PREFIX}{hex}"))
}

fn is_agent_pipe_name(name: &str) -> bool {
    name.strip_prefix(NAME_PREFIX).is_some_and(|random| {
        random.len() == NAME_RANDOM_BYTES * 2
            && random
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn is_app_container_sid(sid: &str) -> bool {
    sid.strip_prefix("S-1-15-2-").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|c| c.is_ascii_digit() || c == b'-')
    })
}

fn create_pipe(name: &str, container_sid: Option<&str>) -> io::Result<Owned> {
    let user = current_user_sid_string().ok_or(ErrorKind::PermissionDenied)?;
    let container = match container_sid {
        Some(sid) if is_app_container_sid(sid) => format!("(A;;GRGW;;;{sid})"),
        Some(_) => return Err(ErrorKind::InvalidInput.into()),
        None => String::new(),
    };
    let sddl = wide(&format!("D:P(A;;GA;;;{user}){container}S:(ML;;NW;;;LW)"));
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `sddl` ends in NUL and `descriptor` is a valid out-pointer.
    let parsed = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    };
    if parsed == 0 {
        return Err(io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name = wide(name);
    // SAFETY: `name` and `attributes`, with its descriptor, are valid for the call.
    let pipe = Owned::new(unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER_BYTES,
            BUFFER_BYTES,
            0,
            &attributes,
        )
    });
    // SAFETY: The descriptor was allocated by the conversion above and is no longer used.
    unsafe { LocalFree(descriptor) };
    pipe
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

fn now() -> u64 {
    let mut time = FILETIME::default();
    // SAFETY: `time` is a valid out-pointer.
    unsafe { GetSystemTimePreciseAsFileTime(&mut time) };
    ticks(time)
}

fn created_at(process: &Owned) -> Option<u64> {
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: `process` allows limited queries and all four out-pointers are valid.
    let known =
        unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) };
    (known != 0).then(|| ticks(created))
}

struct Server {
    pipe: Owned,
    closed: Event,
    idle: Event,
}

impl Server {
    fn disconnect(&self) {
        // SAFETY: The pipe handle is valid while `self` lives.
        unsafe { DisconnectNamedPipe(self.pipe.0) };
    }

    fn wait_for_client(&self) -> io::Result<u64> {
        loop {
            let connected = run_until_stopped(&self.pipe, &[&self.closed], |pipe, overlapped| {
                // SAFETY: `overlapped` stays valid until the operation has ended.
                unsafe { ConnectNamedPipe(pipe, overlapped) }
            });
            let connected_at = now();
            let Err(error) = connected else {
                return Ok(connected_at);
            };
            if self.closed.is_set() {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_PIPE_CONNECTED) => return Ok(connected_at),
                Some(ERROR_NO_DATA | ERROR_BROKEN_PIPE) => self.disconnect(),
                _ => return Err(error),
            }
        }
    }

    fn admitted_client(&self, connected_at: u64, admits: &dyn Fn(u32) -> bool) -> Option<Owned> {
        let mut pid = 0;
        // SAFETY: The pipe handle and the out-pointer are valid for the call.
        if unsafe { GetNamedPipeClientProcessId(self.pipe.0, &mut pid) } == 0 {
            return None;
        }
        // SAFETY: Opens a process by id and takes no pointers.
        let client =
            Owned::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }).ok()?;
        (created_at(&client)? <= connected_at && admits(pid)).then_some(client)
    }
}

/// A named pipe for one agent, open to the current user and, if given, one AppContainer.
/// It serves one connection at a time, and only processes `accept`'s caller admits.
pub struct AgentPipe {
    name: String,
    server: Arc<Server>,
    accepting: Mutex<()>,
}

impl AgentPipe {
    /// Creates the pipe under a new random name. Fails if `container_sid` isn't an AppContainer's.
    pub fn open(container_sid: Option<&str>) -> io::Result<Self> {
        let name = random_name()?;
        let server = Server {
            pipe: create_pipe(&name, container_sid)?,
            closed: Event::new(false)?,
            idle: Event::new(true)?,
        };
        // MUST KILL: a new pipe takes a client before `accept`, which would hide when it connected.
        // SAFETY: The pipe handle is valid while `server` lives.
        if unsafe { DisconnectNamedPipe(server.pipe.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            name,
            server: Arc::new(server),
            accepting: Mutex::new(()),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Waits for a client whose process id `admits` allows; others are disconnected.
    /// While an earlier stream or a clone of it is alive, waits for that to be dropped first.
    /// `admits` may block, and `close` still returns meanwhile.
    pub fn accept(&self, admits: &dyn Fn(u32) -> bool) -> io::Result<AgentPipeStream> {
        let _accepting = self
            .accepting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let server = &self.server;
        if wait_for_any(&[&server.closed, &server.idle]) != 1 {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        loop {
            let ended = Event::new(false)?;
            let connected_at = server.wait_for_client()?;
            let client = server.admitted_client(connected_at, admits);
            if server.closed.is_set() {
                server.disconnect();
                return Err(ErrorKind::ConnectionAborted.into());
            }
            if let Some(client) = client {
                server.idle.reset();
                return Ok(AgentPipeStream(Arc::new(Connection {
                    end: End::App {
                        server: Arc::clone(server),
                        _client: client,
                    },
                    ended,
                })));
            }
            server.disconnect();
        }
    }

    /// Ends a waiting `accept` and the open connection. The pipe can't be used again.
    pub fn close(&self) {
        self.server.closed.set();
        self.server.disconnect();
    }
}

impl Drop for AgentPipe {
    fn drop(&mut self) {
        self.close();
    }
}

enum End {
    App { server: Arc<Server>, _client: Owned },
    Agent(Owned),
}

struct Connection {
    end: End,
    ended: Event,
}

impl Connection {
    fn run(&self, start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32) -> io::Result<usize> {
        match &self.end {
            End::App { server, .. } => {
                run_until_stopped(&server.pipe, &[&self.ended, &server.closed], start)
            }
            End::Agent(pipe) => run_until_stopped(pipe, &[&self.ended], start),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let End::App { server, .. } = &self.end {
            server.disconnect();
            server.idle.set();
        }
    }
}

fn is_end_of_connection(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error().map(|code| code as u32),
        Some(
            ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED
        )
    )
}

/// One end of an agent's connection. Clones can read and write at the same time.
/// Dropping the last clone disconnects, and bytes the other end hasn't read yet may be lost.
pub struct AgentPipeStream(Arc<Connection>);

impl AgentPipeStream {
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self(Arc::clone(&self.0)))
    }

    /// Ends waiting reads and writes on every clone.
    pub fn close(&self) {
        self.0.ended.set();
    }
}

impl Read for AgentPipeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        loop {
            let read = self.0.run(|pipe, overlapped| {
                // SAFETY: `buf` holds `len` bytes and outlives the operation, as does `overlapped`.
                unsafe { ReadFile(pipe, buf.as_mut_ptr(), len, ptr::null_mut(), overlapped) }
            });
            match read {
                // An empty write by the other end completes a read with no bytes.
                Ok(0) => {}
                Err(error) if is_end_of_connection(&error) => return Ok(0),
                read => return read,
            }
        }
    }
}

impl Write for AgentPipeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        self.0
            .run(|pipe, overlapped| {
                // SAFETY: `buf` holds `len` bytes and outlives the operation, as does `overlapped`.
                unsafe { WriteFile(pipe, buf.as_ptr(), len, ptr::null_mut(), overlapped) }
            })
            .map_err(|error| {
                if is_end_of_connection(&error) {
                    ErrorKind::BrokenPipe.into()
                } else {
                    error
                }
            })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Connects to an [`AgentPipe`] by its name, waiting a limited time while it serves another client.
pub fn connect_agent_pipe(name: &str) -> io::Result<AgentPipeStream> {
    if !is_agent_pipe_name(name) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let name = wide(name);
    let deadline = Instant::now() + BUSY_LIMIT;
    loop {
        // SAFETY: `name` ends in NUL and is valid for the call.
        let opened = Owned::new(unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                ptr::null_mut(),
            )
        });
        let error = match opened {
            Ok(pipe) => {
                return Ok(AgentPipeStream(Arc::new(Connection {
                    end: End::Agent(pipe),
                    ended: Event::new(false)?,
                })));
            }
            Err(error) => error,
        };
        let left = deadline.saturating_duration_since(Instant::now());
        if error.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) || left.is_zero() {
            return Err(error);
        }
        // SAFETY: `name` ends in NUL and is valid for the call.
        unsafe { WaitNamedPipeW(name.as_ptr(), (left.as_millis() as u32).max(1)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::thread;

    #[test]
    fn a_refused_client_does_not_use_up_the_agents_connection() {
        let pipe = AgentPipe::open(None).unwrap();
        thread::scope(|scope| {
            let agent = scope.spawn(|| {
                let mut end = [0u8; 1];
                let mut refused = connect_agent_pipe(pipe.name()).unwrap();
                assert_eq!(refused.read(&mut end).unwrap(), 0);
                for _ in 0..2 {
                    let mut admitted = connect_agent_pipe(pipe.name()).unwrap();
                    admitted.write_all(b"token").unwrap();
                    assert_eq!(admitted.read(&mut end).unwrap(), 0);
                }
            });
            let asked = Cell::new(0);
            let admits = |pid| {
                asked.set(asked.get() + 1);
                pid == std::process::id() && asked.get() > 1
            };
            for _ in 0..2 {
                let mut token = [0u8; 5];
                let mut stream = pipe.accept(&admits).unwrap();
                stream.read_exact(&mut token).unwrap();
                assert_eq!(&token, b"token");
            }
            agent.join().unwrap();
            assert_eq!(asked.get(), 3);
        });
    }

    #[test]
    fn a_waiting_read_does_not_hold_up_a_write() {
        let pipe = AgentPipe::open(None).unwrap();
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut agent = connect_agent_pipe(pipe.name()).unwrap();
                let mut request = [0u8; 7];
                agent.read_exact(&mut request).unwrap();
                agent.write_all(&request).unwrap();
            });
            let mut writer = pipe.accept(&|_| true).unwrap();
            let mut reader = writer.try_clone().unwrap();
            let (reading, started) = mpsc::channel();
            let answer = scope.spawn(move || {
                let mut answer = Vec::new();
                reading.send(()).unwrap();
                reader.read_to_end(&mut answer).unwrap();
                answer
            });
            started.recv().unwrap();
            writer.write_all(b"request").unwrap();
            assert_eq!(answer.join().unwrap(), b"request");
        });
    }

    #[test]
    fn close_ends_every_wait() {
        let pipe = AgentPipe::open(None).unwrap();
        thread::scope(|scope| {
            let waiting = scope.spawn(|| pipe.accept(&|_| true).map(drop));
            pipe.close();
            assert!(waiting.join().unwrap().is_err());
        });

        let pipe = AgentPipe::open(None).unwrap();
        let (asked, was_asked) = mpsc::channel();
        let (agent_started, starts) = mpsc::channel::<()>();
        thread::scope(|scope| {
            let agent = scope.spawn(|| {
                let mut stream = connect_agent_pipe(pipe.name()).unwrap();
                stream.read(&mut [0u8; 1]).unwrap()
            });
            let pipe = &pipe;
            let waiting = scope.spawn(move || {
                pipe.accept(&|_| {
                    asked.send(()).unwrap();
                    starts.recv().unwrap();
                    true
                })
                .map(drop)
            });
            was_asked.recv().unwrap();
            pipe.close();
            agent_started.send(()).unwrap();
            assert!(waiting.join().unwrap().is_err());
            assert_eq!(agent.join().unwrap(), 0);
        });
    }

    #[test]
    fn only_one_owner_and_only_an_app_container() {
        let pipe = AgentPipe::open(None).unwrap();
        assert!(create_pipe(pipe.name(), None).is_err());
        assert!(connect_agent_pipe(r"\\.\pipe\hikarisub-ch-other").is_err());
        assert!(AgentPipe::open(Some("S-1-1-0")).is_err());
        assert!(AgentPipe::open(Some("S-1-15-2-1)(A;;GA;;;WD")).is_err());
    }
}
