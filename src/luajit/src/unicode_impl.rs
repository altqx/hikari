#[cfg(feature = "vcpkg")]
use crate::c_alloc::{dup_str, write_err};
#[cfg(feature = "vcpkg")]
use std::ffi::{CStr, c_char, c_int};
use unicode_segmentation::UnicodeSegmentation;

fn utf8_width(lead: u8) -> usize {
    if lead < 0x80 {
        1
    } else if lead < 0xE0 {
        2
    } else if lead < 0xF0 {
        3
    } else {
        4
    }
}

pub fn grapheme_end_bytes(bytes: &[u8], at: usize) -> usize {
    if at >= bytes.len() {
        return bytes.len();
    }
    let tail = &bytes[at..];
    if tail[0] < 0x80 && (tail.len() == 1 || (tail[1] < 0x80 && tail[0] != b'\r')) {
        return at + 1;
    }
    match std::str::from_utf8(tail) {
        Ok(valid) => {
            if let Some(cluster) = valid.graphemes(true).next() {
                at + cluster.len()
            } else {
                bytes.len()
            }
        }
        Err(err) => {
            let valid_len = err.valid_up_to();
            if valid_len == 0 {
                return (at + utf8_width(tail[0])).min(bytes.len());
            }
            let valid = std::str::from_utf8(&tail[..valid_len]).unwrap_or("");
            if let Some(cluster) = valid.graphemes(true).next() {
                at + cluster.len()
            } else {
                at + valid_len
            }
        }
    }
}

pub fn fold_case_str(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{00DF}' | '\u{1E9E}' => out.push_str("ss"),
            '\u{0130}' => out.push_str("i\u{0307}"),
            '\u{0149}' => out.push_str("\u{02BC}n"),
            '\u{01F0}' => out.push_str("j\u{030C}"),
            '\u{0390}' => out.push_str("\u{03B9}\u{0308}\u{0301}"),
            '\u{03B0}' => out.push_str("\u{03C5}\u{0308}\u{0301}"),
            '\u{03C2}' => out.push('\u{03C3}'),
            '\u{00B5}' => out.push('\u{03BC}'),
            '\u{017F}' => out.push('s'),
            '\u{0345}' => out.push('\u{03B9}'),
            '\u{03D0}' => out.push('\u{03B2}'),
            '\u{03D1}' => out.push('\u{03B8}'),
            '\u{03D5}' => out.push('\u{03C6}'),
            '\u{03D6}' => out.push('\u{03C0}'),
            '\u{03F0}' => out.push('\u{03BA}'),
            '\u{03F1}' => out.push('\u{03C1}'),
            '\u{03F5}' => out.push('\u{03B5}'),
            '\u{1E9B}' => out.push('\u{1E61}'),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            _ => {
                for lower in ch.to_lowercase() {
                    if lower == '\u{03C2}' {
                        out.push('\u{03C3}');
                    } else {
                        out.push(lower);
                    }
                }
            }
        }
    }
    out
}

#[cfg(feature = "vcpkg")]
pub(crate) unsafe extern "C" fn grapheme_end_utf8(
    str_ptr: *const c_char,
    length: c_int,
    at: c_int,
) -> c_int {
    if str_ptr.is_null() || length <= 0 {
        return 0;
    }
    let len = length as usize;
    let start = at.max(0) as usize;
    if start >= len {
        return length;
    }
    // SAFETY: Caller passes a valid pointer to at least `length` readable bytes.
    let bytes = unsafe { std::slice::from_raw_parts(str_ptr.cast::<u8>(), len) };
    grapheme_end_bytes(bytes, start) as c_int
}

#[cfg(feature = "vcpkg")]
unsafe fn read_input_lossy<'a>(ptr: *const c_char) -> Option<std::borrow::Cow<'a, str>> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Lua's `aegisub.unicode` passes a NUL-terminated C string.
    Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy())
}

#[cfg(feature = "vcpkg")]
pub(crate) unsafe extern "C" fn to_upper(
    str_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> *mut c_char {
    // SAFETY: `str_ptr` is a NUL-terminated C string from Lua FFI.
    let Some(text) = (unsafe { read_input_lossy(str_ptr) }) else {
        // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
        unsafe { write_err(err_out, "null string") };
        return std::ptr::null_mut();
    };
    dup_str(&text.to_uppercase())
}

#[cfg(feature = "vcpkg")]
pub(crate) unsafe extern "C" fn to_lower(
    str_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> *mut c_char {
    // SAFETY: `str_ptr` is a NUL-terminated C string from Lua FFI.
    let Some(text) = (unsafe { read_input_lossy(str_ptr) }) else {
        // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
        unsafe { write_err(err_out, "null string") };
        return std::ptr::null_mut();
    };
    dup_str(&text.to_lowercase())
}

#[cfg(feature = "vcpkg")]
pub(crate) unsafe extern "C" fn to_fold_case(
    str_ptr: *const c_char,
    err_out: *mut *mut c_char,
) -> *mut c_char {
    // SAFETY: `str_ptr` is a NUL-terminated C string from Lua FFI.
    let Some(text) = (unsafe { read_input_lossy(str_ptr) }) else {
        // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
        unsafe { write_err(err_out, "null string") };
        return std::ptr::null_mut();
    };
    dup_str(&fold_case_str(&text))
}
