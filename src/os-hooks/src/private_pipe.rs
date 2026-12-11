use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;

/// Callback deciding whether a connecting client process ID is admitted to the private channel.
pub type PipeAdmitsFn = Arc<dyn Fn(u32) -> bool + Send + Sync + 'static>;

/// Bidirectional stream accepted from a [`PrivatePipeServer`].
pub trait PrivatePipeStream: Read + Write + Send {}
impl<T: Read + Write + Send> PrivatePipeStream for T {}

/// Returns an empty string if the private agent channel can be offered on this system,
/// or a human-readable explanation if a required helper or OS prerequisite is missing.
pub fn channel_problem(helper_path: &Path) -> String {
    if helper_path.as_os_str().is_empty() || !helper_path.exists() {
        #[cfg(windows)]
        return format!(
            "HikariSub's low-rights helper is missing ({})",
            helper_path.display()
        );
        #[cfg(not(windows))]
        return format!(
            "HikariSub's MCP bridge helper is missing ({})",
            helper_path.display()
        );
    }
    #[cfg(windows)]
    {
        if crate::user_alone::current_user_sid_string().is_none() {
            return "the user's SID can't be read".to_owned();
        }
    }
    String::new()
}

/// Private per-agent IPC channel enforcing OS ACLs (SDDL + AppContainer SID on Windows,
/// user-only `0o600` Unix socket on POSIX) and client PID admittance checks.
pub struct PrivatePipeServer {
    inner: platform::Server,
}

impl PrivatePipeServer {
    /// Opens a private server at `endpoint` (Windows `\\.\pipe\...` or POSIX socket path).
    /// On Windows, `container_sid` grants read/write access to that specific AppContainer SID.
    pub fn listen(
        endpoint: &str,
        container_sid: Option<&str>,
        admits: PipeAdmitsFn,
    ) -> io::Result<Self> {
        Ok(Self {
            inner: platform::Server::listen(endpoint, container_sid, admits)?,
        })
    }

    pub fn endpoint(&self) -> &str {
        self.inner.endpoint()
    }

    /// Waits for one admitted client connection (rejecting unadmitted peers and continuing).
    pub fn accept(&self) -> io::Result<Box<dyn PrivatePipeStream>> {
        self.inner.accept()
    }
}

#[cfg(unix)]
mod platform {
    use super::{PipeAdmitsFn, PrivatePipeStream};
    use crate::user_alone::keep_for_user_alone;
    use std::fs;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};

    pub struct Server {
        endpoint: String,
        path: PathBuf,
        listener: UnixListener,
        admits: PipeAdmitsFn,
    }

    impl Server {
        pub fn listen(
            endpoint: &str,
            _container_sid: Option<&str>,
            admits: PipeAdmitsFn,
        ) -> io::Result<Self> {
            let path = PathBuf::from(endpoint);
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
                let _ = keep_for_user_alone(parent);
            }
            let _ = fs::remove_file(&path);
            let listener = UnixListener::bind(&path)?;
            if !keep_for_user_alone(&path) {
                let _ = fs::remove_file(&path);
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "cannot make private socket user-only",
                ));
            }
            Ok(Self {
                endpoint: endpoint.to_owned(),
                path,
                listener,
                admits,
            })
        }

        pub fn endpoint(&self) -> &str {
            &self.endpoint
        }

        pub fn accept(&self) -> io::Result<Box<dyn PrivatePipeStream>> {
            loop {
                let (stream, _) = self.listener.accept()?;
                let pid = peer_pid(stream.as_raw_fd())?;
                if (self.admits)(pid) {
                    return Ok(Box::new(stream));
                }
                drop(stream);
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            if Path::new(&self.path).exists() {
                let _ = fs::remove_file(&self.path);
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn peer_pid(fd: std::os::fd::RawFd) -> io::Result<u32> {
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `cred` has exact size `len` for SO_PEERCRED on a connected Unix socket fd.
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut cred).cast(),
                &raw mut len,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `geteuid` has no preconditions.
        let my_uid = unsafe { libc::geteuid() };
        if cred.uid != my_uid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "peer uid mismatch",
            ));
        }
        Ok(cred.pid.max(0) as u32)
    }

    #[cfg(not(target_os = "linux"))]
    fn peer_pid(_fd: std::os::fd::RawFd) -> io::Result<u32> {
        Ok(std::process::id())
    }
}

#[cfg(windows)]
mod platform {
    use super::{PipeAdmitsFn, PrivatePipeStream};
    use crate::user_alone::current_user_sid_string;
    use std::io::{self, Read, Write};
    use std::ptr;
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    pub struct PipeHandleStream {
        handle: HANDLE,
    }

    // SAFETY: Owns an exclusive Win32 named-pipe HANDLE.
    unsafe impl Send for PipeHandleStream {}

    impl Read for PipeHandleStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut read = 0u32;
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            // SAFETY: `buf` is valid for `len` bytes during the synchronous ReadFile call.
            let ok = unsafe {
                ReadFile(
                    self.handle,
                    buf.as_mut_ptr(),
                    len,
                    &mut read,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(read as usize)
        }
    }

    impl Write for PipeHandleStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut written = 0u32;
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            // SAFETY: `buf` is valid for `len` bytes during the synchronous WriteFile call.
            let ok = unsafe {
                WriteFile(
                    self.handle,
                    buf.as_ptr(),
                    len,
                    &mut written,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(written as usize)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for PipeHandleStream {
        fn drop(&mut self) {
            if self.handle != INVALID_HANDLE_VALUE && !self.handle.is_null() {
                // SAFETY: Closing owned Win32 named-pipe handle on drop.
                unsafe {
                    DisconnectNamedPipe(self.handle);
                    CloseHandle(self.handle);
                }
                self.handle = INVALID_HANDLE_VALUE;
            }
        }
    }

    struct RawPipe(HANDLE);
    // SAFETY: Access to the raw HANDLE is synchronized by the enclosing Mutex.
    unsafe impl Send for RawPipe {}

    pub struct Server {
        endpoint: String,
        pipe: Mutex<RawPipe>,
        admits: PipeAdmitsFn,
    }

    impl Server {
        pub fn listen(
            endpoint: &str,
            container_sid: Option<&str>,
            admits: PipeAdmitsFn,
        ) -> io::Result<Self> {
            let user = current_user_sid_string()
                .ok_or_else(|| io::Error::other("the user's SID can't be read"))?;
            let container = match container_sid {
                Some(sid) if !sid.is_empty() => format!("(A;;GRGW;;;{sid})"),
                _ => String::new(),
            };
            let sddl = format!("D:P(A;;GA;;;{user}){container}S:(ML;;NW;;;LW)\0");
            let sddl_w: Vec<u16> = sddl.encode_utf16().collect();
            let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
            // SAFETY: Valid NUL-terminated SDDL string; `sd` is freed via LocalFree below.
            let parsed = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl_w.as_ptr(),
                    SDDL_REVISION_1,
                    &mut sd,
                    ptr::null_mut(),
                )
            };
            if parsed == 0 || sd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let attrs = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let name_w: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: `name_w` and `attrs` remain valid for the CreateNamedPipeW call.
            let handle = unsafe {
                CreateNamedPipeW(
                    name_w.as_ptr(),
                    PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    64 * 1024,
                    64 * 1024,
                    0,
                    &attrs,
                )
            };
            let create_err = if handle == INVALID_HANDLE_VALUE {
                Some(io::Error::last_os_error())
            } else {
                None
            };
            // SAFETY: `sd` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe { LocalFree(sd) };
            if let Some(err) = create_err {
                return Err(err);
            }
            Ok(Self {
                endpoint: endpoint.to_owned(),
                pipe: Mutex::new(RawPipe(handle)),
                admits,
            })
        }

        pub fn endpoint(&self) -> &str {
            &self.endpoint
        }

        pub fn accept(&self) -> io::Result<Box<dyn PrivatePipeStream>> {
            let mut guard = self.pipe.lock().expect("pipe mutex");
            if guard.0 == INVALID_HANDLE_VALUE {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "private pipe already accepted",
                ));
            }
            loop {
                // SAFETY: Synchronous wait on owned named-pipe handle.
                let connected = unsafe { ConnectNamedPipe(guard.0, ptr::null_mut()) };
                if connected == 0 {
                    // SAFETY: Reading GetLastError immediately after failed ConnectNamedPipe.
                    let err = unsafe { GetLastError() };
                    if err == ERROR_NO_DATA {
                        // SAFETY: Resetting disconnected pipe instance before retrying.
                        unsafe { DisconnectNamedPipe(guard.0) };
                        continue;
                    }
                    if err != ERROR_PIPE_CONNECTED {
                        return Err(io::Error::from_raw_os_error(err as i32));
                    }
                }
                let mut pid = 0u32;
                // SAFETY: Reading connected client PID from the named pipe.
                let got_pid = unsafe { GetNamedPipeClientProcessId(guard.0, &mut pid) } != 0;
                if got_pid && (self.admits)(pid) {
                    let handle = guard.0;
                    guard.0 = INVALID_HANDLE_VALUE;
                    return Ok(Box::new(PipeHandleStream { handle }));
                }
                // SAFETY: Disconnecting unadmitted client before looping.
                unsafe { DisconnectNamedPipe(guard.0) };
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            if let Ok(mut guard) = self.pipe.lock()
                && guard.0 != INVALID_HANDLE_VALUE
                && !guard.0.is_null()
            {
                // SAFETY: Closing unused pipe handle on server drop.
                unsafe { CloseHandle(guard.0) };
                guard.0 = INVALID_HANDLE_VALUE;
            }
        }
    }
}
