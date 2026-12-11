use crate::encoding::{decode_bytes, encode_cstr_into, lookup_encoding};
use crate::path::hunspell_path_cstr;
use encoding_rs::Encoding;
use hikari_spelling::{SpellingBackend, SpellingBackendLoader};
use std::ffi::{CStr, c_char, c_int};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[repr(C)]
struct Hunhandle {
    _private: [u8; 0],
}

// Direct C API from <hunspell/hunspell.h>; no C/C++ wrapper code of our own (#1898).
unsafe extern "C" {
    fn Hunspell_create(affpath: *const c_char, dpath: *const c_char) -> *mut Hunhandle;
    fn Hunspell_destroy(handle: *mut Hunhandle);
    fn Hunspell_spell(handle: *mut Hunhandle, word: *const c_char) -> c_int;
    fn Hunspell_get_dic_encoding(handle: *mut Hunhandle) -> *mut c_char;
    fn Hunspell_suggest(
        handle: *mut Hunhandle,
        slst: *mut *mut *mut c_char,
        word: *const c_char,
    ) -> c_int;
    fn Hunspell_add(handle: *mut Hunhandle, word: *const c_char) -> c_int;
    fn Hunspell_remove(handle: *mut Hunhandle, word: *const c_char) -> c_int;
    fn Hunspell_free_list(handle: *mut Hunhandle, slst: *mut *mut *mut c_char, n: c_int);
}

/// [`SpellingBackend`] backed directly by Hunspell's C API with a reusable scratch buffer.
pub struct HunspellBackend {
    handle: *mut Hunhandle,
    encoding: &'static Encoding,
    scratch: Vec<u8>,
}

// SAFETY: A Hunspell `Hunhandle` has no thread-local affinity and is only accessed through `&mut self`.
unsafe impl Send for HunspellBackend {}

impl HunspellBackend {
    /// Opens an `.aff`/`.dic` dictionary pair via `Hunspell_create`.
    pub fn open(aff: &Path, dic: &Path) -> Option<Self> {
        Self::open_timed(aff, dic).map(|(backend, _)| backend)
    }

    /// Opens an `.aff`/`.dic` dictionary pair and returns the time spent inside `Hunspell_create`.
    pub fn open_timed(aff: &Path, dic: &Path) -> Option<(Self, Duration)> {
        let aff_c = hunspell_path_cstr(aff)?;
        let dic_c = hunspell_path_cstr(dic)?;
        let c_start = Instant::now();
        // SAFETY: `aff_c` and `dic_c` are valid NUL-terminated C strings.
        let handle = unsafe { Hunspell_create(aff_c.as_ptr(), dic_c.as_ptr()) };
        let c_elapsed = c_start.elapsed();
        if handle.is_null() {
            return None;
        }
        // SAFETY: `handle` is non-null; Hunspell returns a NUL-terminated encoding name owned by `handle`.
        let enc_ptr = unsafe { Hunspell_get_dic_encoding(handle) };
        let encoding = if enc_ptr.is_null() {
            lookup_encoding("ISO8859-1")
        } else {
            // SAFETY: `enc_ptr` is valid and NUL-terminated while `handle` is alive.
            let enc_name = unsafe { CStr::from_ptr(enc_ptr) }.to_string_lossy();
            lookup_encoding(&enc_name)
        };
        Some((
            Self {
                handle,
                encoding,
                scratch: Vec::with_capacity(128),
            },
            c_elapsed,
        ))
    }
}

impl SpellingBackend for HunspellBackend {
    fn spell(&mut self, word: &str) -> bool {
        let Some(ptr) = encode_cstr_into(word, self.encoding, &mut self.scratch) else {
            return false;
        };
        // SAFETY: `self.handle` is live and `ptr` points into `self.scratch` with a NUL terminator.
        unsafe { Hunspell_spell(self.handle, ptr) != 0 }
    }

    fn suggest(&mut self, word: &str) -> Vec<String> {
        let Some(ptr) = encode_cstr_into(word, self.encoding, &mut self.scratch) else {
            return Vec::new();
        };
        let mut slst: *mut *mut c_char = std::ptr::null_mut();
        // SAFETY: `self.handle`, `&mut slst`, and NUL-terminated `ptr` are valid.
        let count = unsafe { Hunspell_suggest(self.handle, &mut slst, ptr) };
        let mut out = Vec::with_capacity(count.max(0) as usize);
        if count > 0 && !slst.is_null() {
            for i in 0..(count as usize) {
                // SAFETY: `slst` contains `count` pointers allocated by Hunspell.
                let item = unsafe { *slst.add(i) };
                if !item.is_null() {
                    // SAFETY: `item` is a NUL-terminated C string valid until `Hunspell_free_list`.
                    let raw = unsafe { CStr::from_ptr(item) }.to_bytes();
                    out.push(decode_bytes(raw, self.encoding));
                }
            }
            // SAFETY: `slst` and `count` were returned by `Hunspell_suggest` on `self.handle`.
            unsafe { Hunspell_free_list(self.handle, &mut slst, count) };
        }
        out
    }

    fn add(&mut self, word: &str) {
        let Some(ptr) = encode_cstr_into(word, self.encoding, &mut self.scratch) else {
            return;
        };
        // SAFETY: `self.handle` is live and `ptr` is NUL-terminated.
        unsafe {
            Hunspell_add(self.handle, ptr);
        }
    }

    fn remove(&mut self, word: &str) -> bool {
        let Some(ptr) = encode_cstr_into(word, self.encoding, &mut self.scratch) else {
            return false;
        };
        // SAFETY: `self.handle` is live and `ptr` is NUL-terminated.
        unsafe { Hunspell_remove(self.handle, ptr) == 0 }
    }
}

impl Drop for HunspellBackend {
    fn drop(&mut self) {
        // SAFETY: `self.handle` was created by `Hunspell_create` and is destroyed once here.
        unsafe { Hunspell_destroy(self.handle) };
    }
}

/// Returns a [`SpellingBackendLoader`] backed by [`HunspellBackend`].
pub fn hunspell_spelling_loader() -> SpellingBackendLoader {
    Arc::new(|aff: &Path, dic: &Path| {
        HunspellBackend::open(aff, dic).map(|backend| Box::new(backend) as Box<dyn SpellingBackend>)
    })
}
