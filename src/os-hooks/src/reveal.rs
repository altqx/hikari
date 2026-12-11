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

    pub fn select_in_folder(path: &Path) -> io::Result<()> {
        // SAFETY: initializes COM on the current thread before calling Shell32 APIs.
        let hr = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED) };
        let should_uninit = hr == S_OK || hr == S_FALSE;
        if !should_uninit && hr != RPC_E_CHANGED_MODE {
            return Err(io::Error::from_raw_os_error(hr));
        }
        let result = (|| -> io::Result<()> {
            let wide = wide_native_path(path);
            // SAFETY: `wide` is NUL-terminated UTF-16; returned PIDL is freed below if non-null.
            let pidl = unsafe { ILCreateFromPathW(wide.as_ptr()) };
            if pidl.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "shell could not resolve item path",
                ));
            }
            // SAFETY: `pidl` is a valid absolute item ID list from `ILCreateFromPathW`.
            let select_hr = unsafe { SHOpenFolderAndSelectItems(pidl, 0, ptr::null(), 0) };
            // SAFETY: frees the PIDL allocated by `ILCreateFromPathW` exactly once.
            unsafe {
                ILFree(pidl);
            }
            if select_hr < 0 {
                return Err(io::Error::from_raw_os_error(select_hr));
            }
            Ok(())
        })();
        if should_uninit {
            // SAFETY: balances the successful `CoInitializeEx` call on this thread.
            unsafe {
                CoUninitialize();
            }
        }
        result
    }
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
