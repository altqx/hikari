//! L1 Japanese morphological analyzer wrapping vcpkg MeCab and UniDic.

use hikari_seams::{MorphAnalyzer, MorphToken};
use std::fmt;
use std::path::PathBuf;
use std::sync::OnceLock;

// UniDic 2.1.2 CSV columns: 0 POS, 7 lemma, 10 written base form (orthBase), 17 written kana reading.
#[cfg(any(feature = "vcpkg", test))]
const UNIDIC_KANA_FIELD: usize = 17;
#[cfg(any(feature = "vcpkg", test))]
const UNIDIC_LEMMA_FIELD: usize = 7;
#[cfg(any(feature = "vcpkg", test))]
const UNIDIC_ORTH_BASE_FIELD: usize = 10;
#[cfg(feature = "vcpkg")]
const UNIDIC_POS_FIELD: usize = 0;

/// Error opening a MeCab dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MecabError {
    Disabled,
    InvalidPath,
    OpenFailed(String),
}

impl fmt::Display for MecabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => f.write_str("hikari-mecab built without the vcpkg feature"),
            Self::InvalidPath => {
                f.write_str("dictionary path contains interior NUL or invalid UTF-8")
            }
            Self::OpenFailed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for MecabError {}

#[cfg(any(feature = "vcpkg", test))]
fn feature_field(feature: &str, index: usize) -> &str {
    let bytes = feature.as_bytes();
    let mut field = 0usize;
    let mut i = 0usize;
    while i <= bytes.len() {
        let quoted = i < bytes.len() && bytes[i] == b'"';
        let start = if quoted { i + 1 } else { i };
        let stop = if quoted {
            feature[start..]
                .find('"')
                .map_or(bytes.len(), |rel| start + rel)
        } else {
            feature[start..]
                .find(',')
                .map_or(bytes.len(), |rel| start + rel)
        };
        if field == index {
            return &feature[start..stop];
        }
        i = if quoted && stop < bytes.len() {
            stop + 2
        } else {
            stop + 1
        };
        field += 1;
    }
    ""
}

#[cfg(any(feature = "vcpkg", test))]
fn extract_lemma(feature: &str, surface: &str, is_unknown: bool) -> String {
    if is_unknown {
        return surface.to_owned();
    }
    let orth_base = feature_field(feature, UNIDIC_ORTH_BASE_FIELD);
    if !orth_base.is_empty() && orth_base != "*" {
        return orth_base.to_owned();
    }
    let raw_lemma = feature_field(feature, UNIDIC_LEMMA_FIELD);
    if !raw_lemma.is_empty() && raw_lemma != "*" {
        return raw_lemma.split('-').next().unwrap_or(raw_lemma).to_owned();
    }
    surface.to_owned()
}

#[cfg(feature = "vcpkg")]
mod imp {
    use super::{MecabError, UNIDIC_KANA_FIELD, UNIDIC_POS_FIELD, extract_lemma, feature_field};
    use hikari_seams::{MorphAnalyzer, MorphToken};
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::path::Path;
    use std::slice;
    use std::sync::{Mutex, PoisonError};

    #[repr(C)]
    struct HikariMecab {
        _private: [u8; 0],
    }

    type NodeCallback = unsafe extern "C" fn(
        ctx: *mut c_void,
        surface: *const c_char,
        surface_len: usize,
        feature: *const c_char,
        is_unknown: c_int,
    );

    unsafe extern "C" {
        fn hikari_mecab_open(
            dicdir: *const c_char,
            rcfile: *const c_char,
            err_buf: *mut c_char,
            err_cap: usize,
        ) -> *mut HikariMecab;
        fn hikari_mecab_close(handle: *mut HikariMecab);
        fn hikari_mecab_parse(
            handle: *mut HikariMecab,
            text: *const c_char,
            len: usize,
            cb: NodeCallback,
            ctx: *mut c_void,
        ) -> c_int;
    }

    struct RawHandle(*mut HikariMecab);

    // SAFETY: Access to the underlying MeCab tagger is serialized by `Mutex<RawHandle>`.
    unsafe impl Send for RawHandle {}

    impl Drop for RawHandle {
        fn drop(&mut self) {
            // SAFETY: `self.0` was returned by `hikari_mecab_open` and is freed exactly once.
            unsafe { hikari_mecab_close(self.0) };
        }
    }

    struct ParseCtx<'a> {
        text: &'a str,
        cursor: usize,
        out: &'a mut Vec<MorphToken>,
    }

    unsafe extern "C" fn on_node(
        ctx: *mut c_void,
        surface: *const c_char,
        surface_len: usize,
        feature: *const c_char,
        is_unknown: c_int,
    ) {
        // SAFETY: `ctx` is a valid `&mut ParseCtx` passed synchronously by `tokenize`.
        let state = unsafe { &mut *(ctx as *mut ParseCtx<'_>) };
        let surface_str = if surface.is_null() || surface_len == 0 {
            ""
        } else {
            // SAFETY: MeCab guarantees `surface` points to `surface_len` valid bytes during parse.
            let bytes = unsafe { slice::from_raw_parts(surface as *const u8, surface_len) };
            std::str::from_utf8(bytes).unwrap_or("")
        };
        let feature_str = if feature.is_null() {
            ""
        } else {
            // SAFETY: MeCab guarantees `feature` is a valid NUL-terminated string during parse.
            unsafe { CStr::from_ptr(feature) }.to_str().unwrap_or("")
        };

        let range = if let Some(rel) = state.text[state.cursor..].find(surface_str) {
            let start = state.cursor + rel;
            let end = start + surface_str.len();
            state.cursor = end;
            start..end
        } else {
            state.cursor..state.cursor
        };

        let reading = if is_unknown == 0 {
            let kana = feature_field(feature_str, UNIDIC_KANA_FIELD);
            if kana == "*" {
                String::new()
            } else {
                kana.to_owned()
            }
        } else {
            String::new()
        };
        let lemma = extract_lemma(feature_str, surface_str, is_unknown != 0);
        let pos_raw = feature_field(feature_str, UNIDIC_POS_FIELD);
        let pos = if pos_raw == "*" {
            String::new()
        } else {
            pos_raw.to_owned()
        };

        state.out.push(MorphToken {
            surface: surface_str.to_owned(),
            reading,
            lemma,
            pos,
            range,
        });
    }

    /// Thread-safe Japanese morphological analyzer backed by MeCab and UniDic.
    pub struct MecabAnalyzer {
        handle: Mutex<RawHandle>,
    }

    impl MecabAnalyzer {
        /// Opens a UniDic MeCab dictionary directory (UTF-8 paths with spaces and non-ASCII are supported).
        pub fn open(folder: &Path) -> Result<Self, MecabError> {
            let dir_str = folder.to_str().ok_or(MecabError::InvalidPath)?;
            let rc_path = folder.join("mecabrc");
            let rc_str = rc_path.to_str().ok_or(MecabError::InvalidPath)?;
            let dir_c = CString::new(dir_str).map_err(|_| MecabError::InvalidPath)?;
            let rc_c = CString::new(rc_str).map_err(|_| MecabError::InvalidPath)?;

            let mut err_buf = [0 as c_char; 512];
            // SAFETY: `dir_c` and `rc_c` are valid NUL-terminated strings; `err_buf` is writable for `err_buf.len()`.
            let raw = unsafe {
                hikari_mecab_open(
                    dir_c.as_ptr(),
                    rc_c.as_ptr(),
                    err_buf.as_mut_ptr(),
                    err_buf.len(),
                )
            };
            if raw.is_null() {
                // SAFETY: `hikari_mecab_open` NUL-terminates `err_buf` on failure.
                let message = unsafe { CStr::from_ptr(err_buf.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                return Err(MecabError::OpenFailed(message));
            }
            Ok(Self {
                handle: Mutex::new(RawHandle(raw)),
            })
        }
    }

    impl MorphAnalyzer for MecabAnalyzer {
        fn is_available(&self) -> bool {
            true
        }

        fn tokenize(&self, text: &str, out: &mut Vec<MorphToken>) {
            if text.is_empty() {
                return;
            }
            let guard = self.handle.lock().unwrap_or_else(PoisonError::into_inner);
            let mut ctx = ParseCtx {
                text,
                cursor: 0,
                out,
            };
            // SAFETY: `guard.0` is a live handle locked exclusively; `text` and `ctx` remain valid for the call.
            let _ = unsafe {
                hikari_mecab_parse(
                    guard.0,
                    text.as_ptr() as *const c_char,
                    text.len(),
                    on_node,
                    (&mut ctx as *mut ParseCtx<'_>).cast::<c_void>(),
                )
            };
        }
    }
}

#[cfg(not(feature = "vcpkg"))]
mod imp {
    use super::MecabError;
    use hikari_seams::{MorphAnalyzer, MorphToken};
    use std::path::Path;

    /// Stub analyzer compiled when the `vcpkg` feature is disabled.
    pub struct MecabAnalyzer;

    impl MecabAnalyzer {
        pub fn open(_folder: &Path) -> Result<Self, MecabError> {
            Err(MecabError::Disabled)
        }
    }

    impl MorphAnalyzer for MecabAnalyzer {
        fn is_noop(&self) -> bool {
            true
        }

        fn is_available(&self) -> bool {
            false
        }

        fn tokenize(&self, _text: &str, _out: &mut Vec<MorphToken>) {}
    }
}

pub use imp::MecabAnalyzer;

/// Lazily opens the first usable UniDic dictionary from `candidate_dirs` on first analysis call.
pub struct LazyMecabAnalyzer {
    candidate_dirs: Vec<PathBuf>,
    analyzer: OnceLock<Option<MecabAnalyzer>>,
}

impl LazyMecabAnalyzer {
    pub fn new(candidate_dirs: Vec<PathBuf>) -> Self {
        Self {
            candidate_dirs,
            analyzer: OnceLock::new(),
        }
    }

    fn get(&self) -> Option<&MecabAnalyzer> {
        self.analyzer
            .get_or_init(|| {
                self.candidate_dirs
                    .iter()
                    .find_map(|dir| MecabAnalyzer::open(dir).ok())
            })
            .as_ref()
    }
}

impl MorphAnalyzer for LazyMecabAnalyzer {
    fn is_noop(&self) -> bool {
        !cfg!(feature = "vcpkg")
    }

    fn is_available(&self) -> bool {
        self.get().is_some_and(MorphAnalyzer::is_available)
    }

    fn tokenize(&self, text: &str, out: &mut Vec<MorphToken>) {
        if let Some(analyzer) = self.get() {
            analyzer.tokenize(text, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feature_field_handles_quoted_commas_and_wildcards() {
        let feat = r#"名詞,普通名詞,一般,*,*,"a,b",*,永遠,永遠,エイエン,永遠,エイエン,漢,*,*,*,*,エイエン"#;
        assert_eq!(feature_field(feat, 0), "名詞");
        assert_eq!(feature_field(feat, 5), "a,b");
        assert_eq!(feature_field(feat, UNIDIC_KANA_FIELD), "エイエン");
        assert_eq!(extract_lemma(feat, "永遠", false), "永遠");
        assert_eq!(feature_field(feat, 99), "");

        let verb_feat = "動詞,一般,*,*,五段-カ行,連用形-イ音便,ツヅク,続く-動詞,続い,ツズイ,続く,ツズク,和,*,*,*,*,ツヅイ";
        assert_eq!(extract_lemma(verb_feat, "続い", false), "続く");
        let lemma_only = "動詞,一般,*,*,*,*,スル,為る-動詞,し,シ,*,*";
        assert_eq!(extract_lemma(lemma_only, "し", false), "為る");
        assert_eq!(extract_lemma(verb_feat, "続い", true), "続い");
    }

    #[test]
    fn lazy_mecab_analyzer_reports_honest_noop_and_handles_missing_dirs() {
        let analyzer = LazyMecabAnalyzer::new(vec![PathBuf::from("/nonexistent/hikari/unidic")]);
        assert_eq!(analyzer.is_noop(), !cfg!(feature = "vcpkg"));
        assert!(!analyzer.is_available());
        let mut tokens = Vec::new();
        analyzer.tokenize("永遠", &mut tokens);
        assert!(tokens.is_empty());
    }
}
