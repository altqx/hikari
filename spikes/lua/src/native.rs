use std::ffi::{CStr, c_char, c_int, c_longlong, c_ulonglong, c_void};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use mlua::Lua;
use pcre2::bytes::{Regex, RegexBuilder};
use unicode_segmentation::UnicodeSegmentation;

unsafe fn dup_bytes(bytes: &[u8]) -> *mut c_char {
    // SAFETY: libc::malloc matches LuaJIT FFI's ffi.C.free on both Linux and Windows MSVC.
    let ptr = unsafe { libc::malloc(bytes.len() + 1) } as *mut u8;
    if ptr.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: ptr is freshly allocated with bytes.len() + 1 bytes and does not overlap bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        *ptr.add(bytes.len()) = 0;
    }
    ptr as *mut c_char
}

unsafe fn set_err(err: *mut *mut c_char, msg: &str) {
    if !err.is_null() {
        // SAFETY: caller provides a valid writable char** slot.
        unsafe { *err = dup_bytes(msg.as_bytes()) };
    }
}

unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    // SAFETY: LuaJIT FFI passes NUL-terminated strings for const char* arguments.
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

unsafe extern "C" fn unicode_to_upper(s: *const c_char, err: *mut *mut c_char) -> *mut c_char {
    let _ = err;
    // SAFETY: s is a NUL-terminated UTF-8 string from LuaJIT FFI.
    let text = unsafe { cstr_to_str(s) };
    // SAFETY: returned buffer is freed by LuaJIT ffi.C.free.
    unsafe { dup_bytes(text.to_uppercase().as_bytes()) }
}

unsafe extern "C" fn unicode_to_lower(s: *const c_char, err: *mut *mut c_char) -> *mut c_char {
    let _ = err;
    // SAFETY: s is a NUL-terminated UTF-8 string from LuaJIT FFI.
    let text = unsafe { cstr_to_str(s) };
    // SAFETY: returned buffer is freed by LuaJIT ffi.C.free.
    unsafe { dup_bytes(text.to_lowercase().as_bytes()) }
}

unsafe extern "C" fn unicode_to_fold(s: *const c_char, err: *mut *mut c_char) -> *mut c_char {
    let _ = err;
    // SAFETY: s is a NUL-terminated UTF-8 string from LuaJIT FFI.
    let text = unsafe { cstr_to_str(s) };
    let folded = text.replace(['\u{00DF}', '\u{1E9E}'], "ss").to_lowercase();
    // SAFETY: returned buffer is freed by LuaJIT ffi.C.free.
    unsafe { dup_bytes(folded.as_bytes()) }
}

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

unsafe extern "C" fn unicode_grapheme_end(s: *const c_char, length: c_int, at: c_int) -> c_int {
    if s.is_null() || length <= 0 {
        return 0;
    }
    let len = length as usize;
    let start = at.max(0) as usize;
    if start >= len {
        return length;
    }
    // SAFETY: LuaJIT passes string data with at least `len` bytes.
    let bytes = unsafe { std::slice::from_raw_parts(s as *const u8, len) };
    let tail = &bytes[start..];
    let valid_len = match std::str::from_utf8(tail) {
        Ok(valid) => valid.len(),
        Err(e) => e.valid_up_to(),
    };
    if valid_len == 0 {
        return (start + utf8_width(tail[0]).min(tail.len())) as c_int;
    }
    // SAFETY: valid_len was computed by std::str::from_utf8 on tail.
    let valid = unsafe { std::str::from_utf8_unchecked(&tail[..valid_len]) };
    match valid.graphemes(true).next() {
        Some(g) => (start + g.len()) as c_int,
        None => length,
    }
}

struct DirIter {
    entries: Vec<String>,
    index: usize,
    closed: bool,
}

unsafe extern "C" fn lfs_chdir(path: *const c_char, err: *mut *mut c_char) -> bool {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = unsafe { cstr_to_str(path) };
    match std::env::set_current_dir(p) {
        Ok(()) => true,
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            false
        }
    }
}

unsafe extern "C" fn lfs_currentdir(err: *mut *mut c_char) -> *mut c_char {
    match std::env::current_dir() {
        Ok(p) => {
            // SAFETY: returned buffer is freed by LuaJIT ffi.C.free.
            unsafe { dup_bytes(p.to_string_lossy().as_bytes()) }
        }
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            std::ptr::null_mut()
        }
    }
}

unsafe extern "C" fn lfs_mkdir(path: *const c_char, err: *mut *mut c_char) -> bool {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = unsafe { cstr_to_str(path) };
    match fs::create_dir_all(p) {
        Ok(()) => true,
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            false
        }
    }
}

unsafe extern "C" fn lfs_rmdir(path: *const c_char, err: *mut *mut c_char) -> bool {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = unsafe { cstr_to_str(path) };
    match fs::remove_dir(p) {
        Ok(()) => true,
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            false
        }
    }
}

unsafe extern "C" fn lfs_touch(path: *const c_char, err: *mut *mut c_char) -> bool {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = Path::new(unsafe { cstr_to_str(path) });
    if let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = fs::create_dir_all(parent)
    {
        // SAFETY: err is a valid char** out-parameter.
        unsafe { set_err(err, &e.to_string()) };
        return false;
    }
    match fs::OpenOptions::new().create(true).append(true).open(p) {
        Ok(_) => true,
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            false
        }
    }
}

unsafe extern "C" fn lfs_get_mode(path: *const c_char, err: *mut *mut c_char) -> *mut c_char {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = Path::new(unsafe { cstr_to_str(path) });
    match fs::metadata(p) {
        Ok(m) => {
            let mode = if m.is_file() {
                "file"
            } else if m.is_dir() {
                "directory"
            } else {
                "other"
            };
            // SAFETY: returned buffer is freed by LuaJIT ffi.C.free.
            unsafe { dup_bytes(mode.as_bytes()) }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::ptr::null_mut(),
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            std::ptr::null_mut()
        }
    }
}

unsafe extern "C" fn lfs_get_mtime(path: *const c_char, err: *mut *mut c_char) -> c_longlong {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = Path::new(unsafe { cstr_to_str(path) });
    match fs::metadata(p).and_then(|m| m.modified()) {
        Ok(t) => t
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as c_longlong)
            .unwrap_or(0),
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            0
        }
    }
}

unsafe extern "C" fn lfs_get_size(path: *const c_char, err: *mut *mut c_char) -> c_ulonglong {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = Path::new(unsafe { cstr_to_str(path) });
    match fs::metadata(p) {
        Ok(m) if !m.is_dir() => m.len() as c_ulonglong,
        Ok(_) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, "Unknown error") };
            0
        }
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            0
        }
    }
}

unsafe extern "C" fn lfs_dir_new(path: *const c_char, _err: *mut *mut c_char) -> *mut DirIter {
    // SAFETY: path is a NUL-terminated C string from LuaJIT FFI.
    let p = Path::new(unsafe { cstr_to_str(path) });
    match fs::read_dir(p) {
        Ok(rd) => {
            let mut entries = Vec::new();
            for e in rd.flatten() {
                entries.push(e.file_name().to_string_lossy().into_owned());
            }
            Box::into_raw(Box::new(DirIter {
                entries,
                index: 0,
                closed: false,
            }))
        }
        Err(_) => Box::into_raw(Box::new(DirIter {
            entries: Vec::new(),
            index: 0,
            closed: true,
        })),
    }
}

unsafe extern "C" fn lfs_dir_free(iter: *mut DirIter) {
    if !iter.is_null() {
        // SAFETY: iter came from Box::into_raw in lfs_dir_new.
        let _ = unsafe { Box::from_raw(iter) };
    }
}

unsafe extern "C" fn lfs_dir_next(iter: *mut DirIter, _err: *mut *mut c_char) -> *mut c_char {
    if iter.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: iter is a valid live DirIter pointer owned by LuaJIT ffi.gc.
    let it = unsafe { &mut *iter };
    if it.closed || it.index >= it.entries.len() {
        return std::ptr::null_mut();
    }
    let name = &it.entries[it.index];
    it.index += 1;
    // SAFETY: returned buffer is freed by LuaJIT ffi.C.free.
    unsafe { dup_bytes(name.as_bytes()) }
}

unsafe extern "C" fn lfs_dir_close(iter: *mut DirIter) {
    if !iter.is_null() {
        // SAFETY: iter is a valid live DirIter pointer.
        unsafe { (*iter).closed = true };
    }
}

const FLAG_ICASE: c_int = 1 << 0;
const FLAG_NOSUB: c_int = 1 << 1;
const FLAG_COLLATE: c_int = 1 << 2;
const FLAG_NEWLINE_ALT: c_int = 1 << 3;
const FLAG_NO_MOD_M: c_int = 1 << 4;
const FLAG_NO_MOD_S: c_int = 1 << 5;
const FLAG_MOD_S: c_int = 1 << 6;
const FLAG_MOD_X: c_int = 1 << 7;
const FLAG_NO_EMPTY_SUBEXPRESSIONS: c_int = 1 << 8;

#[repr(C)]
struct AgiReFlag {
    name: *const c_char,
    value: c_int,
}

// SAFETY: AgiReFlag holds only static C string literals and integer constants.
unsafe impl Sync for AgiReFlag {}

static RE_FLAGS: [AgiReFlag; 10] = [
    AgiReFlag {
        name: c"ICASE".as_ptr(),
        value: FLAG_ICASE,
    },
    AgiReFlag {
        name: c"NOSUB".as_ptr(),
        value: FLAG_NOSUB,
    },
    AgiReFlag {
        name: c"COLLATE".as_ptr(),
        value: FLAG_COLLATE,
    },
    AgiReFlag {
        name: c"NEWLINE_ALT".as_ptr(),
        value: FLAG_NEWLINE_ALT,
    },
    AgiReFlag {
        name: c"NO_MOD_M".as_ptr(),
        value: FLAG_NO_MOD_M,
    },
    AgiReFlag {
        name: c"NO_MOD_S".as_ptr(),
        value: FLAG_NO_MOD_S,
    },
    AgiReFlag {
        name: c"MOD_S".as_ptr(),
        value: FLAG_MOD_S,
    },
    AgiReFlag {
        name: c"MOD_X".as_ptr(),
        value: FLAG_MOD_X,
    },
    AgiReFlag {
        name: c"NO_EMPTY_SUBEXPRESSIONS".as_ptr(),
        value: FLAG_NO_EMPTY_SUBEXPRESSIONS,
    },
    AgiReFlag {
        name: std::ptr::null(),
        value: 0,
    },
];

struct CompiledRe {
    regex: Regex,
}

struct ReMatch {
    groups: Vec<Option<(c_int, c_int)>>,
    pair: [c_int; 2],
}

unsafe extern "C" fn re_flags() -> *const AgiReFlag {
    RE_FLAGS.as_ptr()
}

unsafe extern "C" fn re_compile(
    pattern: *const c_char,
    flags: c_int,
    err: *mut *mut c_char,
) -> *mut CompiledRe {
    // SAFETY: pattern is a NUL-terminated UTF-8 string from LuaJIT FFI.
    let pat = unsafe { cstr_to_str(pattern) };
    let mut builder = RegexBuilder::new();
    builder.utf(true).ucp(true);
    builder.caseless((flags & FLAG_ICASE) != 0);
    builder.multi_line((flags & FLAG_NO_MOD_M) == 0);
    builder.dotall((flags & FLAG_MOD_S) != 0 && (flags & FLAG_NO_MOD_S) == 0);
    builder.extended((flags & FLAG_MOD_X) != 0);
    match builder.build(pat) {
        Ok(regex) => Box::into_raw(Box::new(CompiledRe { regex })),
        Err(e) => {
            // SAFETY: err is a valid char** out-parameter.
            unsafe { set_err(err, &e.to_string()) };
            std::ptr::null_mut()
        }
    }
}

unsafe extern "C" fn re_free(re: *mut CompiledRe) {
    if !re.is_null() {
        // SAFETY: re came from Box::into_raw in re_compile.
        let _ = unsafe { Box::from_raw(re) };
    }
}

unsafe extern "C" fn re_match_free(m: *mut ReMatch) {
    if !m.is_null() {
        // SAFETY: m came from Box::into_raw in re_match.
        let _ = unsafe { Box::from_raw(m) };
    }
}

unsafe extern "C" fn re_search(
    re: *mut CompiledRe,
    s: *const c_char,
    len: usize,
    start: usize,
) -> *mut c_int {
    if re.is_null() || s.is_null() || start > len {
        return std::ptr::null_mut();
    }
    // SAFETY: re is a valid CompiledRe; s has at least len bytes.
    let (regex, hay) = unsafe {
        (
            &(*re).regex,
            std::slice::from_raw_parts(s as *const u8, len),
        )
    };
    let Ok(Some(m)) = regex.find_at(hay, start) else {
        return std::ptr::null_mut();
    };
    // SAFETY: freed by LuaJIT ffi.C.free in aegisub/re.moon.
    let out = unsafe { libc::malloc(std::mem::size_of::<c_int>() * 2) } as *mut c_int;
    if out.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: out holds 2 c_ints.
    unsafe {
        *out = (m.start() + 1) as c_int;
        *out.add(1) = m.end() as c_int;
    }
    out
}

unsafe extern "C" fn re_match(
    re: *mut CompiledRe,
    s: *const c_char,
    len: usize,
    start: c_int,
) -> *mut ReMatch {
    let start_idx = start.max(0) as usize;
    if re.is_null() || s.is_null() || start_idx > len {
        return std::ptr::null_mut();
    }
    // SAFETY: re is valid and s has at least len bytes.
    let (regex, hay) = unsafe {
        (
            &(*re).regex,
            std::slice::from_raw_parts(s as *const u8, len),
        )
    };
    let slice = &hay[start_idx..];
    let Ok(Some(caps)) = regex.captures(slice) else {
        return std::ptr::null_mut();
    };
    let mut groups = Vec::with_capacity(caps.len());
    for i in 0..caps.len() {
        groups.push(
            caps.get(i)
                .map(|m| ((m.start() + 1) as c_int, m.end() as c_int)),
        );
    }
    Box::into_raw(Box::new(ReMatch {
        groups,
        pair: [0, 0],
    }))
}

unsafe extern "C" fn re_get_match(m: *mut ReMatch, idx: usize) -> *mut c_int {
    if m.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: m is a valid live ReMatch pointer.
    let mat = unsafe { &mut *m };
    let Some(Some((first, last))) = mat.groups.get(idx).copied() else {
        return std::ptr::null_mut();
    };
    mat.pair = [first, last];
    mat.pair.as_mut_ptr()
}

fn expand_replacement(
    repl: &[u8],
    hay: &[u8],
    caps: &pcre2::bytes::Captures<'_>,
    out: &mut Vec<u8>,
) {
    let mut i = 0;
    while i < repl.len() {
        if (repl[i] == b'\\' || repl[i] == b'$') && i + 1 < repl.len() {
            let next = repl[i + 1];
            if next == b'\\' || next == b'$' {
                out.push(next);
                i += 2;
                continue;
            }
            if next == b'&' {
                if let Some(m) = caps.get(0) {
                    out.extend_from_slice(&hay[m.start()..m.end()]);
                }
                i += 2;
                continue;
            }
            if next.is_ascii_digit() {
                let idx = (next - b'0') as usize;
                if let Some(m) = caps.get(idx) {
                    out.extend_from_slice(&hay[m.start()..m.end()]);
                }
                i += 2;
                continue;
            }
        }
        out.push(repl[i]);
        i += 1;
    }
}

unsafe extern "C" fn re_replace(
    re: *mut CompiledRe,
    replacement: *const c_char,
    s: *const c_char,
    len: usize,
    mut max_count: c_int,
) -> *mut c_char {
    if re.is_null() || s.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: re is valid, replacement is NUL-terminated, s has len bytes.
    let (regex, repl, hay) = unsafe {
        (
            &(*re).regex,
            if replacement.is_null() {
                &[][..]
            } else {
                CStr::from_ptr(replacement).to_bytes()
            },
            std::slice::from_raw_parts(s as *const u8, len),
        )
    };
    let mut out = Vec::with_capacity(len);
    let mut last_end = 0usize;
    for caps_res in regex.captures_iter(hay) {
        if max_count <= 0 {
            break;
        }
        let Ok(caps) = caps_res else {
            break;
        };
        let Some(m) = caps.get(0) else {
            break;
        };
        out.extend_from_slice(&hay[last_end..m.start()]);
        expand_replacement(repl, hay, &caps, &mut out);
        last_end = m.end();
        max_count -= 1;
    }
    if last_end <= hay.len() {
        out.extend_from_slice(&hay[last_end..]);
    }
    // SAFETY: returned buffer is freed by LuaJIT ffi.C.free.
    unsafe { dup_bytes(&out) }
}

unsafe fn install_ffi_preload(
    lua: &Lua,
    module_name: &str,
    cdefs: &[&str],
    entries: &[(&str, &str, *const c_void)],
) -> mlua::Result<()> {
    let cdefs_vec: Vec<String> = cdefs.iter().map(|s| (*s).to_owned()).collect();
    let entries_vec: Vec<(String, String, usize)> = entries
        .iter()
        .map(|(n, sig, p)| ((*n).to_owned(), (*sig).to_owned(), *p as usize))
        .collect();
    let loader = lua.create_function(move |lua, ()| {
        let require: mlua::Function = lua.globals().get("require")?;
        let ffi: mlua::Table = require.call("ffi")?;
        let cdef: mlua::Function = ffi.get("cdef")?;
        let cast: mlua::Function = ffi.get("cast")?;
        for def in &cdefs_vec {
            cdef.call::<()>(def.as_str())?;
        }
        let tbl = lua.create_table()?;
        for (name, sig, ptr) in &entries_vec {
            let lud = mlua::Value::LightUserData(mlua::LightUserData(*ptr as *mut c_void));
            let fn_val: mlua::Value = cast.call((sig.as_str(), lud))?;
            tbl.set(name.as_str(), fn_val)?;
        }
        Ok(tbl)
    })?;
    let package: mlua::Table = lua.globals().get("package")?;
    let preload: mlua::Table = package.get("preload")?;
    preload.set(module_name, loader)?;
    Ok(())
}

pub fn preload_native_modules(lua: &Lua) -> mlua::Result<()> {
    // SAFETY: function pointers live for 'static and match the LuaJIT FFI signatures.
    unsafe {
        install_ffi_preload(
            lua,
            "aegisub.__unicode_impl",
            &[],
            &[
                (
                    "grapheme_end",
                    "int (*)(const char *, int, int)",
                    unicode_grapheme_end as *const c_void,
                ),
                (
                    "to_upper_case",
                    "char * (*)(const char *, char **)",
                    unicode_to_upper as *const c_void,
                ),
                (
                    "to_lower_case",
                    "char * (*)(const char *, char **)",
                    unicode_to_lower as *const c_void,
                ),
                (
                    "to_fold_case",
                    "char * (*)(const char *, char **)",
                    unicode_to_fold as *const c_void,
                ),
            ],
        )?;
        install_ffi_preload(
            lua,
            "aegisub.__lfs_impl",
            &["typedef struct DirectoryIterator DirectoryIterator;"],
            &[
                (
                    "chdir",
                    "bool (*)(const char *, char **)",
                    lfs_chdir as *const c_void,
                ),
                (
                    "currentdir",
                    "char * (*)(char **)",
                    lfs_currentdir as *const c_void,
                ),
                (
                    "mkdir",
                    "bool (*)(const char *, char **)",
                    lfs_mkdir as *const c_void,
                ),
                (
                    "rmdir",
                    "bool (*)(const char *, char **)",
                    lfs_rmdir as *const c_void,
                ),
                (
                    "touch",
                    "bool (*)(const char *, char **)",
                    lfs_touch as *const c_void,
                ),
                (
                    "get_mtime",
                    "long long (*)(const char *, char **)",
                    lfs_get_mtime as *const c_void,
                ),
                (
                    "get_mode",
                    "char * (*)(const char *, char **)",
                    lfs_get_mode as *const c_void,
                ),
                (
                    "get_size",
                    "unsigned long long (*)(const char *, char **)",
                    lfs_get_size as *const c_void,
                ),
                (
                    "dir_new",
                    "DirectoryIterator * (*)(const char *, char **)",
                    lfs_dir_new as *const c_void,
                ),
                (
                    "dir_free",
                    "void (*)(DirectoryIterator *)",
                    lfs_dir_free as *const c_void,
                ),
                (
                    "dir_next",
                    "char * (*)(DirectoryIterator *, char **)",
                    lfs_dir_next as *const c_void,
                ),
                (
                    "dir_close",
                    "void (*)(DirectoryIterator *)",
                    lfs_dir_close as *const c_void,
                ),
            ],
        )?;
        install_ffi_preload(
            lua,
            "aegisub.__re_impl",
            &[
                "typedef struct agi_re_match agi_re_match;",
                "typedef struct u32regex u32regex;",
            ],
            &[
                (
                    "search",
                    "int * (*)(u32regex *, const char *, size_t, size_t)",
                    re_search as *const c_void,
                ),
                (
                    "match",
                    "agi_re_match * (*)(u32regex *, const char *, size_t, int)",
                    re_match as *const c_void,
                ),
                (
                    "get_match",
                    "int * (*)(agi_re_match *, size_t)",
                    re_get_match as *const c_void,
                ),
                (
                    "replace",
                    "char * (*)(u32regex *, const char *, const char *, size_t, int)",
                    re_replace as *const c_void,
                ),
                (
                    "compile",
                    "u32regex * (*)(const char *, int, char **)",
                    re_compile as *const c_void,
                ),
                (
                    "get_flags",
                    "const agi_re_flag * (*)(void)",
                    re_flags as *const c_void,
                ),
                (
                    "match_free",
                    "void (*)(agi_re_match *)",
                    re_match_free as *const c_void,
                ),
                (
                    "regex_free",
                    "void (*)(u32regex *)",
                    re_free as *const c_void,
                ),
            ],
        )?;
    }

    #[cfg(has_lua_cmodules)]
    crate::preload_c_modules(lua)?;

    Ok(())
}
