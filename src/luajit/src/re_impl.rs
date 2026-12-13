#[cfg(feature = "vcpkg")]
use crate::c_alloc::{alloc_int_pair, dup_bytes, dup_str, write_err};
#[cfg(feature = "vcpkg")]
use std::ffi::{CStr, c_char, c_int};
#[cfg(feature = "vcpkg")]
use std::ptr;
use std::sync::{Arc, RwLock};

pub mod re_flags {
    pub const ICASE: i32 = 1 << 0;
    pub const NOSUB: i32 = 1 << 1;
    pub const COLLATE: i32 = 1 << 2;
    pub const NEWLINE_ALT: i32 = 1 << 3;
    pub const NO_MOD_M: i32 = 1 << 4;
    pub const NO_MOD_S: i32 = 1 << 5;
    pub const MOD_S: i32 = 1 << 6;
    pub const MOD_X: i32 = 1 << 7;
    pub const NO_EMPTY_SUBEXPRESSIONS: i32 = 1 << 8;
}

/// Compiled regular expression handle used by `aegisub.__re_impl`.
///
/// `search` finds the first match at or after byte offset `start`, returning capture byte ranges
/// where index 0 is the full match.
pub trait RegexCompiled: Send + Sync {
    fn search(&self, subject: &[u8], start: usize) -> Option<Vec<Option<(usize, usize)>>>;

    fn search_into(
        &self,
        subject: &[u8],
        start: usize,
        out: &mut Vec<Option<(usize, usize)>>,
    ) -> bool {
        out.clear();
        if let Some(groups) = self.search(subject, start) {
            out.extend(groups);
            true
        } else {
            false
        }
    }
}

/// Factory compiling Aegisub `re` patterns with `re_flags::*` bitmasks.
pub trait RegexBackend: Send + Sync + 'static {
    fn compile(&self, pattern: &str, flags: i32) -> Result<Box<dyn RegexCompiled>, String>;
}

static REGEX_BACKEND: RwLock<Option<Arc<dyn RegexBackend>>> = RwLock::new(None);

/// Installs the process-wide regex backend used by `aegisub.__re_impl`.
pub fn install_regex_backend(backend: Arc<dyn RegexBackend>) {
    if let Ok(mut guard) = REGEX_BACKEND.write() {
        *guard = Some(backend);
    }
}

#[cfg(feature = "vcpkg")]
mod ffi_impl {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static RE_GROUPS: RefCell<Vec<Option<(usize, usize)>>> = const { RefCell::new(Vec::new()) };
        static RE_OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    pub(crate) struct AgiRegex {
        compiled: Box<dyn RegexCompiled>,
    }

    pub(crate) struct AgiReMatch {
        groups: Vec<Option<(usize, usize)>>,
        start: usize,
        range: [c_int; 2],
    }

    #[repr(C)]
    pub(crate) struct AgiReFlag {
        name: *const c_char,
        value: c_int,
    }

    // SAFETY: `AgiReFlag` holds only static C string literal pointers and plain integers.
    unsafe impl Sync for AgiReFlag {}

    static FLAGS: [AgiReFlag; 10] = [
        AgiReFlag {
            name: c"ICASE".as_ptr(),
            value: re_flags::ICASE,
        },
        AgiReFlag {
            name: c"NOSUB".as_ptr(),
            value: re_flags::NOSUB,
        },
        AgiReFlag {
            name: c"COLLATE".as_ptr(),
            value: re_flags::COLLATE,
        },
        AgiReFlag {
            name: c"NEWLINE_ALT".as_ptr(),
            value: re_flags::NEWLINE_ALT,
        },
        AgiReFlag {
            name: c"NO_MOD_M".as_ptr(),
            value: re_flags::NO_MOD_M,
        },
        AgiReFlag {
            name: c"NO_MOD_S".as_ptr(),
            value: re_flags::NO_MOD_S,
        },
        AgiReFlag {
            name: c"MOD_S".as_ptr(),
            value: re_flags::MOD_S,
        },
        AgiReFlag {
            name: c"MOD_X".as_ptr(),
            value: re_flags::MOD_X,
        },
        AgiReFlag {
            name: c"NO_EMPTY_SUBEXPRESSIONS".as_ptr(),
            value: re_flags::NO_EMPTY_SUBEXPRESSIONS,
        },
        AgiReFlag {
            name: ptr::null(),
            value: 0,
        },
    ];

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum CaseMode {
        None,
        UpperAll,
        LowerAll,
    }

    fn push_with_case(
        out: &mut Vec<u8>,
        bytes: &[u8],
        next_case: &mut Option<bool>,
        mode: CaseMode,
    ) {
        if next_case.is_none() && mode == CaseMode::None {
            out.extend_from_slice(bytes);
            return;
        }
        let text = String::from_utf8_lossy(bytes);
        for ch in text.chars() {
            let upper = if let Some(one) = next_case.take() {
                Some(one)
            } else {
                match mode {
                    CaseMode::None => None,
                    CaseMode::UpperAll => Some(true),
                    CaseMode::LowerAll => Some(false),
                }
            };
            match upper {
                Some(true) => {
                    for u in ch.to_uppercase() {
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(u.encode_utf8(&mut buf).as_bytes());
                    }
                }
                Some(false) => {
                    for l in ch.to_lowercase() {
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(l.encode_utf8(&mut buf).as_bytes());
                    }
                }
                None => {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
    }

    pub(crate) fn format_replacement(
        template: &[u8],
        subject: &[u8],
        groups: &[Option<(usize, usize)>],
        out: &mut Vec<u8>,
    ) {
        let mut i = 0;
        let mut next_case: Option<bool> = None;
        let mut mode = CaseMode::None;

        while i < template.len() {
            let b = template[i];
            if b == b'\\' && i + 1 < template.len() {
                let next = template[i + 1];
                i += 2;
                match next {
                    b'n' => push_with_case(out, b"\n", &mut next_case, mode),
                    b'r' => push_with_case(out, b"\r", &mut next_case, mode),
                    b't' => push_with_case(out, b"\t", &mut next_case, mode),
                    b'f' => push_with_case(out, b"\x0C", &mut next_case, mode),
                    b'v' => push_with_case(out, b"\x0B", &mut next_case, mode),
                    b'a' => push_with_case(out, b"\x07", &mut next_case, mode),
                    b'e' => push_with_case(out, b"\x1B", &mut next_case, mode),
                    b'u' => next_case = Some(true),
                    b'l' => next_case = Some(false),
                    b'U' => mode = CaseMode::UpperAll,
                    b'L' => mode = CaseMode::LowerAll,
                    b'E' => {
                        next_case = None;
                        mode = CaseMode::None;
                    }
                    b'&' => {
                        if let Some(Some((s, e))) = groups.first() {
                            push_with_case(out, &subject[*s..*e], &mut next_case, mode);
                        }
                    }
                    b'0'..=b'9' => {
                        let idx = (next - b'0') as usize;
                        if let Some(Some((s, e))) = groups.get(idx) {
                            push_with_case(out, &subject[*s..*e], &mut next_case, mode);
                        }
                    }
                    other => push_with_case(out, &[other], &mut next_case, mode),
                }
                continue;
            }
            if b == b'$' && i + 1 < template.len() {
                let next = template[i + 1];
                match next {
                    b'$' => {
                        i += 2;
                        push_with_case(out, b"$", &mut next_case, mode);
                        continue;
                    }
                    b'&' => {
                        i += 2;
                        if let Some(Some((s, e))) = groups.first() {
                            push_with_case(out, &subject[*s..*e], &mut next_case, mode);
                        }
                        continue;
                    }
                    b'`' => {
                        i += 2;
                        if let Some(Some((s, _))) = groups.first() {
                            push_with_case(out, &subject[..*s], &mut next_case, mode);
                        }
                        continue;
                    }
                    b'\'' => {
                        i += 2;
                        if let Some(Some((_, e))) = groups.first() {
                            push_with_case(out, &subject[*e..], &mut next_case, mode);
                        }
                        continue;
                    }
                    b'+' => {
                        i += 2;
                        if let Some((s, e)) = groups.iter().skip(1).rev().flatten().next() {
                            push_with_case(out, &subject[*s..*e], &mut next_case, mode);
                        }
                        continue;
                    }
                    b'0'..=b'9' => {
                        i += 1;
                        let mut idx = 0usize;
                        while i < template.len() && template[i].is_ascii_digit() {
                            idx = idx
                                .saturating_mul(10)
                                .saturating_add((template[i] - b'0') as usize);
                            i += 1;
                        }
                        if let Some(Some((s, e))) = groups.get(idx) {
                            push_with_case(out, &subject[*s..*e], &mut next_case, mode);
                        }
                        continue;
                    }
                    b'{' => {
                        if let Some(close) = template[i + 2..].iter().position(|&c| c == b'}') {
                            let inner = &template[i + 2..i + 2 + close];
                            if !inner.is_empty() && inner.iter().all(u8::is_ascii_digit) {
                                let idx = std::str::from_utf8(inner)
                                    .ok()
                                    .and_then(|s| s.parse::<usize>().ok());
                                i += 3 + close;
                                if let Some(idx) = idx
                                    && let Some(Some((s, e))) = groups.get(idx)
                                {
                                    push_with_case(out, &subject[*s..*e], &mut next_case, mode);
                                }
                                continue;
                            }
                        }
                    }
                    _ => {}
                }
            }
            let start = i;
            i += 1;
            while i < template.len() && (template[i] & 0xC0) == 0x80 {
                i += 1;
            }
            push_with_case(out, &template[start..i], &mut next_case, mode);
        }
    }

    fn next_char_boundary(bytes: &[u8], pos: usize) -> usize {
        if pos >= bytes.len() {
            return bytes.len() + 1;
        }
        let mut next = pos + 1;
        while next < bytes.len() && (bytes[next] & 0xC0) == 0x80 {
            next += 1;
        }
        next
    }

    pub(crate) unsafe extern "C" fn regex_compile(
        pattern: *const c_char,
        flags: c_int,
        err_out: *mut *mut c_char,
    ) -> *mut AgiRegex {
        if pattern.is_null() {
            // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
            unsafe { write_err(err_out, "null pattern") };
            return ptr::null_mut();
        }
        // SAFETY: `pattern` is a NUL-terminated UTF-8 string from Lua FFI.
        let pat = unsafe { CStr::from_ptr(pattern) }.to_string_lossy();
        let backend = REGEX_BACKEND.read().ok().and_then(|g| g.clone());
        let Some(backend) = backend else {
            // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
            unsafe { write_err(err_out, "regex backend not installed") };
            return ptr::null_mut();
        };
        match backend.compile(&pat, flags) {
            Ok(compiled) => Box::into_raw(Box::new(AgiRegex { compiled })),
            Err(msg) => {
                // SAFETY: `err_out` is a Lua FFI `char *[1]` output slot.
                unsafe { write_err(err_out, &msg) };
                ptr::null_mut()
            }
        }
    }

    pub(crate) unsafe extern "C" fn regex_search(
        re: *mut AgiRegex,
        str_ptr: *const c_char,
        len: usize,
        start: usize,
    ) -> *mut c_int {
        if re.is_null() || (str_ptr.is_null() && len > 0) || start > len {
            return ptr::null_mut();
        }
        // SAFETY: `re` is live and `str_ptr` points to `len` readable bytes.
        let (re_ref, subject) = unsafe {
            (
                &*re,
                if len == 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(str_ptr.cast::<u8>(), len)
                },
            )
        };
        let Some(groups) = re_ref.compiled.search(subject, start) else {
            return ptr::null_mut();
        };
        let Some(Some((first, last))) = groups.first() else {
            return ptr::null_mut();
        };
        alloc_int_pair((*first + 1) as c_int, *last as c_int)
    }

    pub(crate) unsafe extern "C" fn regex_search_buf(
        re: *mut AgiRegex,
        str_ptr: *const c_char,
        len: usize,
        start: usize,
        out_pair: *mut c_int,
    ) -> c_int {
        if re.is_null() || out_pair.is_null() || (str_ptr.is_null() && len > 0) || start > len {
            return 0;
        }
        // SAFETY: `re` is live and `str_ptr` points to `len` readable bytes.
        let (re_ref, subject) = unsafe {
            (
                &*re,
                if len == 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(str_ptr.cast::<u8>(), len)
                },
            )
        };
        RE_GROUPS.with(|g_cell| {
            let mut groups = g_cell.borrow_mut();
            if !re_ref.compiled.search_into(subject, start, &mut groups) {
                return 0;
            }
            let Some(Some((first, last))) = groups.first().copied() else {
                return 0;
            };
            // SAFETY: `out_pair` is a Lua FFI `int[2]` output buffer.
            unsafe {
                *out_pair = (first + 1) as c_int;
                *out_pair.add(1) = last as c_int;
            }
            1
        })
    }

    pub(crate) unsafe extern "C" fn regex_match(
        re: *mut AgiRegex,
        str_ptr: *const c_char,
        len: usize,
        start: c_int,
    ) -> *mut AgiReMatch {
        if re.is_null() || (str_ptr.is_null() && len > 0) || start < 0 || (start as usize) > len {
            return ptr::null_mut();
        }
        // SAFETY: `re` is live and `str_ptr` points to `len` readable bytes.
        let (re_ref, subject) = unsafe {
            (
                &*re,
                if len == 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(str_ptr.cast::<u8>(), len)
                },
            )
        };
        let start_usize = start as usize;
        let Some(groups) = re_ref.compiled.search(subject, start_usize) else {
            return ptr::null_mut();
        };
        Box::into_raw(Box::new(AgiReMatch {
            groups,
            start: start_usize,
            range: [0, 0],
        }))
    }

    pub(crate) unsafe extern "C" fn regex_get_match(m: *mut AgiReMatch, idx: usize) -> *mut c_int {
        if m.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `m` is a live `AgiReMatch` created by `regex_match`.
        let m_ref = unsafe { &mut *m };
        let Some(Some((first, last))) = m_ref.groups.get(idx).copied() else {
            return ptr::null_mut();
        };
        m_ref.range = [
            (first.saturating_sub(m_ref.start) + 1) as c_int,
            last.saturating_sub(m_ref.start) as c_int,
        ];
        m_ref.range.as_mut_ptr()
    }

    fn run_replace(
        re_ref: &AgiRegex,
        repl: &[u8],
        subject: &[u8],
        max_count: c_int,
        groups: &mut Vec<Option<(usize, usize)>>,
        out: &mut Vec<u8>,
    ) -> bool {
        if max_count <= 0 {
            return false;
        }
        if !re_ref.compiled.search_into(subject, 0, groups) {
            return false;
        }
        out.clear();
        let literal_repl = !repl.contains(&b'\\') && !repl.contains(&b'$');
        let mut copied_until = 0usize;
        let mut remaining = max_count;
        while let Some(Some((start, end))) = groups.first().copied() {
            out.extend_from_slice(&subject[copied_until..start]);
            if literal_repl {
                out.extend_from_slice(repl);
            } else {
                format_replacement(repl, subject, groups, out);
            }
            copied_until = end;
            remaining -= 1;
            if remaining <= 0 {
                break;
            }
            let search_from = if end == start {
                if end >= subject.len() {
                    break;
                }
                next_char_boundary(subject, end)
            } else {
                end
            };
            if search_from > subject.len()
                || !re_ref.compiled.search_into(subject, search_from, groups)
            {
                break;
            }
        }
        out.extend_from_slice(&subject[copied_until..]);
        true
    }

    pub(crate) unsafe extern "C" fn regex_replace(
        re: *mut AgiRegex,
        replacement: *const c_char,
        str_ptr: *const c_char,
        len: usize,
        max_count: c_int,
    ) -> *mut c_char {
        if re.is_null() || replacement.is_null() || (str_ptr.is_null() && len > 0) {
            return dup_str("");
        }
        // SAFETY: `re` is live, `replacement` is NUL-terminated, and `str_ptr` has `len` bytes.
        let (re_ref, repl, subject) = unsafe {
            (
                &*re,
                CStr::from_ptr(replacement).to_bytes(),
                if len == 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(str_ptr.cast::<u8>(), len)
                },
            )
        };
        RE_GROUPS.with(|g_cell| {
            RE_OUT.with(|o_cell| {
                let mut groups = g_cell.borrow_mut();
                let mut out = o_cell.borrow_mut();
                if !run_replace(re_ref, repl, subject, max_count, &mut groups, &mut out) {
                    return dup_bytes(subject);
                }
                dup_bytes(&out)
            })
        })
    }

    pub(crate) unsafe extern "C" fn regex_replace_buf(
        re: *mut AgiRegex,
        replacement: *const c_char,
        str_ptr: *const c_char,
        len: usize,
        max_count: c_int,
        out_len: *mut usize,
    ) -> *const c_char {
        if re.is_null()
            || replacement.is_null()
            || out_len.is_null()
            || (str_ptr.is_null() && len > 0)
        {
            if !out_len.is_null() {
                // SAFETY: `out_len` is a valid non-null Lua FFI `size_t[1]` slot.
                unsafe { *out_len = 0 };
            }
            return ptr::null();
        }
        // SAFETY: `re` is live, `replacement` is NUL-terminated, and `str_ptr` has `len` bytes.
        let (re_ref, repl, subject) = unsafe {
            (
                &*re,
                CStr::from_ptr(replacement).to_bytes(),
                if len == 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(str_ptr.cast::<u8>(), len)
                },
            )
        };
        RE_GROUPS.with(|g_cell| {
            RE_OUT.with(|o_cell| {
                let mut groups = g_cell.borrow_mut();
                let mut out = o_cell.borrow_mut();
                if !run_replace(re_ref, repl, subject, max_count, &mut groups, &mut out) {
                    // SAFETY: `out_len` is a valid non-null Lua FFI `size_t[1]` slot.
                    unsafe { *out_len = 0 };
                    return ptr::null();
                }
                // SAFETY: `out_len` is a valid non-null Lua FFI `size_t[1]` slot.
                unsafe { *out_len = out.len() };
                if out.is_empty() {
                    c"".as_ptr()
                } else {
                    out.as_ptr().cast::<c_char>()
                }
            })
        })
    }

    pub(crate) unsafe extern "C" fn regex_free(re: *mut AgiRegex) {
        if re.is_null() {
            return;
        }
        // SAFETY: `re` was created by `Box::into_raw` in `regex_compile` and freed once by Lua FFI GC.
        unsafe {
            drop(Box::from_raw(re));
        }
    }

    pub(crate) unsafe extern "C" fn match_free(m: *mut AgiReMatch) {
        if m.is_null() {
            return;
        }
        // SAFETY: `m` was created by `Box::into_raw` in `regex_match` and freed once by Lua FFI GC.
        unsafe {
            drop(Box::from_raw(m));
        }
    }

    pub(crate) unsafe extern "C" fn regex_flags() -> *const AgiReFlag {
        FLAGS.as_ptr()
    }
}

#[cfg(feature = "vcpkg")]
pub(crate) use ffi_impl::*;
