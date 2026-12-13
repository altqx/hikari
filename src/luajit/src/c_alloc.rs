use std::ffi::{c_char, c_int, c_void};
use std::ptr;

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
}

pub(crate) fn dup_bytes(bytes: &[u8]) -> *mut c_char {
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

pub(crate) fn dup_str(text: &str) -> *mut c_char {
    dup_bytes(text.as_bytes())
}

pub(crate) fn alloc_int_pair(first: c_int, second: c_int) -> *mut c_int {
    let size = std::mem::size_of::<[c_int; 2]>();
    // SAFETY: `malloc` returns either null or a writable buffer of `2 * sizeof(c_int)` freed by Lua's `ffi.C.free`.
    let raw = unsafe { malloc(size) }.cast::<c_int>();
    if raw.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `raw` holds two aligned writable `c_int` slots.
    unsafe {
        *raw = first;
        *raw.add(1) = second;
    }
    raw
}

pub(crate) unsafe fn write_err(err_out: *mut *mut c_char, msg: &str) {
    if !err_out.is_null() {
        // SAFETY: Caller guarantees `err_out` is either null or a valid writable `char **` slot.
        unsafe {
            *err_out = dup_str(msg);
        }
    }
}
