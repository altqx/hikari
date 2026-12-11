use std::ffi::c_int;
use std::io::{self, Write};

/// Dedicated binary protocol channel detached from standard output.
pub struct ProtocolWriter {
    fd: c_int,
}

#[cfg(unix)]
mod sys {
    use std::ffi::{c_int, c_void};

    unsafe extern "C" {
        pub fn dup(oldfd: c_int) -> c_int;
        pub fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
        pub fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        pub fn close(fd: c_int) -> c_int;
    }
}

#[cfg(windows)]
mod sys {
    use std::ffi::{c_int, c_uint, c_void};

    pub const O_BINARY: c_int = 0x8000;
    pub const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    pub const STD_ERROR_HANDLE: u32 = (-12i32) as u32;

    unsafe extern "C" {
        pub fn _dup(fd: c_int) -> c_int;
        pub fn _dup2(fd1: c_int, fd2: c_int) -> c_int;
        pub fn _setmode(fd: c_int, mode: c_int) -> c_int;
        pub fn _write(fd: c_int, buf: *const c_void, count: c_uint) -> c_int;
        pub fn _close(fd: c_int) -> c_int;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        pub fn SetStdHandle(n_std_handle: u32, h_handle: *mut c_void) -> c_int;
    }
}

/// Duplicates stdout onto a private descriptor and redirects stdout to stderr so accidental writes never corrupt HKRI.
pub fn protect_protocol_channel() -> io::Result<ProtocolWriter> {
    let _ = io::stdout().flush();

    #[cfg(unix)]
    {
        // SAFETY: fd 1 is the process stdout descriptor.
        let proto = unsafe { sys::dup(1) };
        if proto < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: redirects fd 1 (stdout) to fd 2 (stderr) so later writes to stdout become diagnostics.
        if unsafe { sys::dup2(2, 1) } < 0 {
            let err = io::Error::last_os_error();
            // SAFETY: `proto` is a newly duplicated open descriptor owned by this function.
            unsafe {
                sys::close(proto);
            }
            return Err(err);
        }
        Ok(ProtocolWriter { fd: proto })
    }

    #[cfg(windows)]
    {
        // SAFETY: sets CRT stdin (fd 0) to binary mode so CRLF translation does not corrupt frames.
        unsafe {
            sys::_setmode(0, sys::O_BINARY);
        }
        // SAFETY: duplicates CRT stdout (fd 1) onto a private descriptor for HKRI frames.
        let proto = unsafe { sys::_dup(1) };
        if proto < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: sets the private protocol descriptor to binary mode.
        unsafe {
            sys::_setmode(proto, sys::O_BINARY);
        }
        // SAFETY: redirects CRT stdout (fd 1) to stderr (fd 2).
        if unsafe { sys::_dup2(2, 1) } < 0 {
            let err = io::Error::last_os_error();
            // SAFETY: `proto` is a newly duplicated open CRT descriptor owned by this function.
            unsafe {
                sys::_close(proto);
            }
            return Err(err);
        }
        // SAFETY: redirects Win32 STD_OUTPUT_HANDLE to STD_ERROR_HANDLE so Rust stdout also reaches stderr.
        unsafe {
            let stderr_handle = sys::GetStdHandle(sys::STD_ERROR_HANDLE);
            sys::SetStdHandle(sys::STD_OUTPUT_HANDLE, stderr_handle);
        }
        Ok(ProtocolWriter { fd: proto })
    }
}

impl Write for ProtocolWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        #[cfg(unix)]
        {
            // SAFETY: `buf` is valid for `buf.len()` bytes and `self.fd` is an open descriptor owned by `self`.
            let written = unsafe { sys::write(self.fd, buf.as_ptr().cast(), buf.len()) };
            if written < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(written as usize)
        }
        #[cfg(windows)]
        {
            let chunk = buf.len().min(i32::MAX as usize) as u32;
            // SAFETY: `buf` is valid for `chunk` bytes and `self.fd` is an open CRT descriptor owned by `self`.
            let written = unsafe { sys::_write(self.fd, buf.as_ptr().cast(), chunk) };
            if written < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(written as usize)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for ProtocolWriter {
    fn drop(&mut self) {
        #[cfg(unix)]
        // SAFETY: `self.fd` is owned exclusively by `self` and closed once on drop.
        unsafe {
            sys::close(self.fd);
        }
        #[cfg(windows)]
        // SAFETY: `self.fd` is owned exclusively by `self` and closed once on drop.
        unsafe {
            sys::_close(self.fd);
        }
    }
}
