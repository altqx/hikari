use std::ffi::{c_char, c_void};
use std::ptr;

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
}

pub(crate) fn dup_str(text: &str) -> *mut c_char {
    let bytes = text.as_bytes();
    let Some(size) = bytes.len().checked_add(1) else {
        return ptr::null_mut();
    };
    // SAFETY: `malloc` returns either null or a writable allocation of `size` bytes freed by Lua's `ffi.C.free`.
    let raw = unsafe { malloc(size) }.cast::<u8>();
    if raw.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `raw` is non-null, disjoint from `bytes`, and has `bytes.len() + 1` writable bytes.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), raw, bytes.len());
        *raw.add(bytes.len()) = 0;
    }
    raw.cast::<c_char>()
}

pub(crate) unsafe fn write_err(err_out: *mut *mut c_char, msg: &str) {
    if !err_out.is_null() {
        // SAFETY: Caller guarantees `err_out` is either null or a valid writable `char **` slot.
        unsafe {
            *err_out = dup_str(msg);
        }
    }
}
