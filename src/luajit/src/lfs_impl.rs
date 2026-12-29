use crate::c_alloc::{dup_str, write_err};
use std::ffi::{CStr, c_char, c_longlong, c_ulonglong};
use std::fs::{self, OpenOptions, ReadDir};
use std::io;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) struct DirectoryIterator {
    iter: Option<ReadDir>,
}

unsafe fn cstr_path(ptr: *const c_char, err_out: *mut *mut c_char) -> Option<PathBuf> {
    if ptr.is_null() {
        // SAFETY: Caller passes a Lua FFI `char *[1]` output slot.
        unsafe { write_err(err_out, "null path") };
        return None;
    }
    // SAFETY: Lua FFI passes a NUL-terminated UTF-8 path string.
    let text = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
    Some(PathBuf::from(text.as_ref()))
}

unsafe fn ok_or_report<T>(result: io::Result<T>, err_out: *mut *mut c_char) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(err) => {
            // SAFETY: Caller passes a Lua FFI `char *[1]` output slot.
            unsafe { write_err(err_out, &err.to_string()) };
            None
        }
    }
}

pub(crate) unsafe extern "C" fn lfs_chdir(dir: *const c_char, err_out: *mut *mut c_char) -> bool {
    // SAFETY: `dir` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(dir, err_out) }) else {
        return false;
    };
    // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
    unsafe { ok_or_report(std::env::set_current_dir(&path), err_out) }.is_some()
}

pub(crate) unsafe extern "C" fn lfs_currentdir(err_out: *mut *mut c_char) -> *mut c_char {
    // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
    unsafe { ok_or_report(std::env::current_dir(), err_out) }
        .map_or(ptr::null_mut(), |path| dup_str(&path.to_string_lossy()))
}

pub(crate) unsafe extern "C" fn lfs_mkdir(dir: *const c_char, err_out: *mut *mut c_char) -> bool {
    // SAFETY: `dir` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(dir, err_out) }) else {
        return false;
    };
    // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
    unsafe { ok_or_report(fs::create_dir_all(&path), err_out) }.is_some()
}

pub(crate) unsafe extern "C" fn lfs_rmdir(dir: *const c_char, err_out: *mut *mut c_char) -> bool {
    // SAFETY: `dir` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(dir, err_out) }) else {
        return false;
    };
    let result = match fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir(&path),
        Ok(_) => fs::remove_file(&path),
        Err(err) => Err(err),
    };
    // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
    unsafe { ok_or_report(result, err_out) }.is_some()
}

fn touch(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    file.set_modified(SystemTime::now())
}

pub(crate) unsafe extern "C" fn lfs_touch(
    path_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> bool {
    // SAFETY: `path_ptr` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(path_ptr, err_out) }) else {
        return false;
    };
    // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
    unsafe { ok_or_report(touch(&path), err_out) }.is_some()
}

pub(crate) unsafe extern "C" fn lfs_dir_new(
    path_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> *mut DirectoryIterator {
    // SAFETY: `path_ptr` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(path_ptr, err_out) }) else {
        return ptr::null_mut();
    };
    let iter = fs::read_dir(&path).ok();
    Box::into_raw(Box::new(DirectoryIterator { iter }))
}

pub(crate) unsafe extern "C" fn lfs_dir_next(
    dir: *mut DirectoryIterator,
    err_out: *mut *mut c_char,
) -> *mut c_char {
    if dir.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `dir` is a live `DirectoryIterator` created by `lfs_dir_new` and owned by Lua FFI GC.
    let dir_ref = unsafe { &mut *dir };
    let Some(iter) = dir_ref.iter.as_mut() else {
        return ptr::null_mut();
    };
    let Some(result) = iter.next() else {
        return ptr::null_mut();
    };
    // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
    unsafe { ok_or_report(result, err_out) }.map_or(ptr::null_mut(), |entry| {
        dup_str(&entry.file_name().to_string_lossy())
    })
}

pub(crate) unsafe extern "C" fn lfs_dir_close(dir: *mut DirectoryIterator) {
    if dir.is_null() {
        return;
    }
    // SAFETY: `dir` is a live `DirectoryIterator` created by `lfs_dir_new`.
    unsafe {
        (*dir).iter = None;
    }
}

pub(crate) unsafe extern "C" fn lfs_dir_free(dir: *mut DirectoryIterator) {
    if dir.is_null() {
        return;
    }
    // SAFETY: `dir` was created by `Box::into_raw` in `lfs_dir_new` and freed once by Lua FFI GC.
    unsafe {
        drop(Box::from_raw(dir));
    }
}

pub(crate) unsafe extern "C" fn lfs_get_mode(
    path_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> *mut c_char {
    // SAFETY: `path_ptr` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(path_ptr, err_out) }) else {
        return ptr::null_mut();
    };
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ptr::null_mut(),
        Err(err) => {
            // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
            unsafe { write_err(err_out, &err.to_string()) };
            return ptr::null_mut();
        }
    };
    let kind = meta.file_type();
    let mode = if kind.is_file() {
        "file"
    } else if kind.is_dir() {
        "directory"
    } else if kind.is_symlink() {
        "link"
    } else {
        "other"
    };
    dup_str(mode)
}

pub(crate) unsafe extern "C" fn lfs_get_mtime(
    path_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> c_longlong {
    // SAFETY: `path_ptr` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(path_ptr, err_out) }) else {
        return 0;
    };
    let modified = fs::metadata(&path).and_then(|m| m.modified());
    // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
    let Some(time) = (unsafe { ok_or_report(modified, err_out) }) else {
        return 0;
    };
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => dur.as_secs() as c_longlong,
        Err(err) => -(err.duration().as_secs() as c_longlong),
    }
}

pub(crate) unsafe extern "C" fn lfs_get_size(
    path_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> c_ulonglong {
    // SAFETY: `path_ptr` and `err_out` come from Lua FFI `aegisub/lfs.moon`.
    let Some(path) = (unsafe { cstr_path(path_ptr, err_out) }) else {
        return 0;
    };
    match fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => {
            // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
            unsafe { write_err(err_out, "Unknown error") };
            0
        }
        Ok(meta) => meta.len() as c_ulonglong,
        Err(err) => {
            // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
            unsafe { write_err(err_out, &err.to_string()) };
            0
        }
    }
}
