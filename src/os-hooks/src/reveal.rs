use std::io;
use std::path::Path;

/// Encodes `path` as a NUL-terminated UTF-16 Windows native path (`/` replaced with `\`).
pub fn wide_native_path(path: &Path) -> Vec<u16> {
    let normalized = path.to_string_lossy().replace('/', "\\");
    let mut wide: Vec<u16> = normalized.encode_utf16().collect();
    wide.push(0);
    wide
}

#[cfg(windows)]
mod win32 {
    use super::wide_native_path;
    use std::ffi::c_void;
    use std::io;
    use std::path::Path;
    use std::ptr;
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::StationsAndDesktops::{
        GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, WSF_VISIBLE};

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const S_OK: i32 = 0;
    const S_FALSE: i32 = 1;
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
        fn SHOpenFolderAndSelectItems(
            pidl_folder: *const c_void,
            cidl: u32,
            apidl: *const *const c_void,
            flags: u32,
        ) -> i32;
        fn ILFree(pidl: *mut c_void);
    }

    struct ComGuard(bool);

    impl ComGuard {
        fn init_sta() -> io::Result<Self> {
            // SAFETY: initializes COM on the current thread before calling Shell32 APIs.
            let hr = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED) };
            let should_uninit = hr == S_OK || hr == S_FALSE;
            if !should_uninit && hr != RPC_E_CHANGED_MODE {
                return Err(io::Error::from_raw_os_error(hr));
            }
            Ok(Self(should_uninit))
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the successful `CoInitializeEx` call on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    struct OwnedPidl(*mut c_void);

    impl OwnedPidl {
        fn from_path(path: &Path) -> Option<Self> {
            let wide = wide_native_path(path);
            // SAFETY: `wide` is NUL-terminated UTF-16; returned PIDL is freed in `Drop`.
            let pidl = unsafe { ILCreateFromPathW(wide.as_ptr()) };
            if pidl.is_null() {
                None
            } else {
                Some(Self(pidl))
            }
        }

        fn as_ptr(&self) -> *const c_void {
            self.0.cast_const()
        }
    }

    impl Drop for OwnedPidl {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: frees the PIDL allocated by `ILCreateFromPathW` exactly once.
                unsafe { ILFree(self.0) };
            }
        }
    }

    pub fn explorer_unavailable_reason() -> Option<&'static str> {
        let mut session: u32 = 0;
        // SAFETY: `GetCurrentProcessId` takes no pointers and `session` is a valid out-parameter.
        let got_session = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
        if got_session != 0 && session == 0 {
            return Some("no interactive desktop: the test runs in a service session (session 0)");
        }
        let mut flags = USEROBJECTFLAGS {
            fInherit: 0,
            fReserved: 0,
            dwFlags: 0,
        };
        // SAFETY: `GetProcessWindowStation` returns the process window station; `flags` matches `UOI_FLAGS`.
        let got_flags = unsafe {
            GetUserObjectInformationW(
                GetProcessWindowStation(),
                UOI_FLAGS,
                (&raw mut flags).cast(),
                std::mem::size_of::<USEROBJECTFLAGS>() as u32,
                ptr::null_mut(),
            )
        };
        if got_flags != 0 && (flags.dwFlags & (WSF_VISIBLE as u32)) == 0 {
            return Some("no interactive desktop: the window station is not visible (a service)");
        }
        // SAFETY: `GetShellWindow` takes no pointers and returns null when Explorer is not the shell.
        let shell = unsafe { GetShellWindow() };
        if shell.is_null() {
            return Some("Explorer is not the desktop's shell, so no folder window can open");
        }
        None
    }

    pub fn can_resolve_shell_item(path: &Path) -> io::Result<bool> {
        let _com = ComGuard::init_sta()?;
        Ok(OwnedPidl::from_path(path).is_some())
    }

    pub fn select_in_folder(path: &Path) -> io::Result<()> {
        let _com = ComGuard::init_sta()?;
        let pidl = OwnedPidl::from_path(path).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "shell could not resolve item path")
        })?;
        // SAFETY: `pidl` is a valid absolute item ID list from `ILCreateFromPathW`.
        let select_hr = unsafe { SHOpenFolderAndSelectItems(pidl.as_ptr(), 0, ptr::null(), 0) };
        if select_hr < 0 {
            return Err(io::Error::from_raw_os_error(select_hr));
        }
        Ok(())
    }
}

/// Reports why Windows Explorer cannot open a folder window in this process, or `None` when usable.
#[cfg(windows)]
pub fn explorer_unavailable_reason() -> Option<&'static str> {
    win32::explorer_unavailable_reason()
}

/// Reports why Windows Explorer cannot open a folder window in this process, or `None` when usable.
#[cfg(not(windows))]
pub fn explorer_unavailable_reason() -> Option<&'static str> {
    Some("Explorer is Windows only")
}

/// Checks whether Windows Shell32 (`ILCreateFromPathW`) resolves `path` to an item ID list.
#[cfg(windows)]
pub fn can_resolve_shell_item(path: &Path) -> io::Result<bool> {
    win32::can_resolve_shell_item(path)
}

/// Reveals and selects `path` in Windows Explorer (`SHOpenFolderAndSelectItems`).
#[cfg(windows)]
pub fn select_in_folder(path: &Path) -> io::Result<()> {
    win32::select_in_folder(path)
}

/// Reveals and selects `path` in the native OS file manager (`Unsupported` outside Windows; Linux uses `hikari-file-port`).
#[cfg(not(windows))]
pub fn select_in_folder(_path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "native Explorer reveal is Windows-only; use hikari-file-port FileManagerBus on Unix",
    ))
}
