//! L1 PCRE2 regular expression engine implementing [`hikari_seams::RegexEngine`].

#[cfg(feature = "vcpkg")]
mod imp {
    use hikari_seams::{
        CompiledRegex, RegexCompileError, RegexEngine, RegexFlags, RegexMatch, RegexMatchError,
        RegexSyntax,
    };
    use std::ffi::{CStr, c_char, c_int};
    use std::ops::Range;
    use std::sync::Arc;

    const SYNTAX_PCRE: c_int = 0;
    const SYNTAX_ECMASCRIPT: c_int = 1;

    const FLAG_CASELESS: u32 = 1 << 0;
    const FLAG_MULTILINE: u32 = 1 << 1;
    const FLAG_DOTALL: u32 = 1 << 2;
    const FLAG_UNICODE: u32 = 1 << 3;

    const NO_MATCH: c_int = 0;
    const ERR_MATCH_LIMIT: c_int = -1;
    const ERR_HEAP_LIMIT: c_int = -2;

    #[repr(C)]
    struct HikariPcre2Code {
        _private: [u8; 0],
    }

    unsafe extern "C" {
        fn hikari_pcre2_compile(
            pattern: *const u8,
            pattern_len: usize,
            syntax: c_int,
            flags: u32,
            err_buf: *mut c_char,
            err_cap: usize,
            err_offset: *mut usize,
        ) -> *mut HikariPcre2Code;
        fn hikari_pcre2_free(code: *mut HikariPcre2Code);
        fn hikari_pcre2_group_count(code: *const HikariPcre2Code) -> usize;
        fn hikari_pcre2_match(
            code: *const HikariPcre2Code,
            subject: *const u8,
            subject_len: usize,
            start_offset: usize,
            anchored_whole: c_int,
            out_pairs: *mut usize,
            out_group_cap: usize,
        ) -> c_int;
    }

    struct RawCode(*mut HikariPcre2Code);

    // SAFETY: Compiled PCRE2 bytecode is immutable after `hikari_pcre2_compile`; each match uses its own match data.
    unsafe impl Send for RawCode {}
    // SAFETY: Compiled PCRE2 bytecode is immutable after `hikari_pcre2_compile`; each match uses its own match data.
    unsafe impl Sync for RawCode {}

    impl Drop for RawCode {
        fn drop(&mut self) {
            // SAFETY: `self.0` was allocated by `hikari_pcre2_compile` and is freed once when the last Arc drops.
            unsafe { hikari_pcre2_free(self.0) };
        }
    }

    /// Compiled PCRE2 pattern. Group 0 in [`RegexMatch::groups`] is the full match; groups `1..` are captures.
    #[derive(Clone)]
    pub struct Pcre2Pattern {
        code: Arc<RawCode>,
        group_count: usize,
    }

    impl Pcre2Pattern {
        pub fn compile(pattern: &str, flags: RegexFlags) -> Result<Self, RegexCompileError> {
            let syntax = match flags.syntax {
                RegexSyntax::Pcre => SYNTAX_PCRE,
                RegexSyntax::EcmaScript => SYNTAX_ECMASCRIPT,
            };
            let mut mask = 0u32;
            if flags.case_insensitive {
                mask |= FLAG_CASELESS;
            }
            if flags.multiline {
                mask |= FLAG_MULTILINE;
            }
            if flags.dot_all {
                mask |= FLAG_DOTALL;
            }
            if flags.unicode {
                mask |= FLAG_UNICODE;
            }

            let mut err_buf = [0 as c_char; 256];
            let mut err_offset = 0usize;
            // SAFETY: `pattern` is valid for `pattern.len()` bytes; `err_buf` and `err_offset` are writable.
            let raw = unsafe {
                hikari_pcre2_compile(
                    pattern.as_ptr(),
                    pattern.len(),
                    syntax,
                    mask,
                    err_buf.as_mut_ptr(),
                    err_buf.len(),
                    &mut err_offset,
                )
            };
            if raw.is_null() {
                // SAFETY: `hikari_pcre2_compile` NUL-terminates `err_buf` on error.
                let message = unsafe { CStr::from_ptr(err_buf.as_ptr()) }
                    .to_string_lossy()
                    .into_owned();
                return Err(RegexCompileError::new(message, Some(err_offset)));
            }
            // SAFETY: `raw` is a non-null handle returned by `hikari_pcre2_compile`.
            let group_count = unsafe { hikari_pcre2_group_count(raw) }.max(1);
            Ok(Self {
                code: Arc::new(RawCode(raw)),
                group_count,
            })
        }

        fn run(
            &self,
            subject: &[u8],
            start: usize,
            whole: bool,
        ) -> Result<Option<RegexMatch>, RegexMatchError> {
            if start > subject.len() {
                return Ok(None);
            }
            let mut pairs = vec![usize::MAX; self.group_count * 2];
            // SAFETY: `self.code.0` is live, `subject` is valid for `subject.len()`, and `pairs` holds `2 * group_count`.
            let rc = unsafe {
                hikari_pcre2_match(
                    self.code.0,
                    subject.as_ptr(),
                    subject.len(),
                    start,
                    c_int::from(whole),
                    pairs.as_mut_ptr(),
                    self.group_count,
                )
            };
            if rc == NO_MATCH {
                return Ok(None);
            }
            if rc == ERR_MATCH_LIMIT {
                return Err(RegexMatchError::MatchLimit);
            }
            if rc == ERR_HEAP_LIMIT {
                return Err(RegexMatchError::HeapLimit);
            }
            if rc < 0 {
                return Err(RegexMatchError::Failed("PCRE2 match failed".to_owned()));
            }
            let count = rc as usize;
            let mut groups: Vec<Option<Range<usize>>> = Vec::with_capacity(count);
            for i in 0..count {
                let s = pairs[2 * i];
                let e = pairs[2 * i + 1];
                if s == usize::MAX || e == usize::MAX {
                    groups.push(None);
                } else {
                    groups.push(Some(s..e));
                }
            }
            let range = groups.first().and_then(Clone::clone).unwrap_or(0..0);
            Ok(Some(RegexMatch { range, groups }))
        }

        /// Matches the entire byte slice (anchored at both start and end).
        pub fn match_bytes(&self, subject: &[u8]) -> Result<Option<RegexMatch>, RegexMatchError> {
            self.run(subject, 0, true)
        }

        /// Searches `subject` starting at byte offset `from` (may contain invalid UTF-8 bytes).
        pub fn search_bytes(
            &self,
            subject: &[u8],
            from: usize,
        ) -> Result<Option<RegexMatch>, RegexMatchError> {
            self.run(subject, from, false)
        }

        /// Matches the entire UTF-8 string.
        pub fn match_str(&self, subject: &str) -> Result<Option<RegexMatch>, RegexMatchError> {
            self.match_bytes(subject.as_bytes())
        }

        /// Searches `subject` starting at byte offset `from`.
        pub fn search_str(
            &self,
            subject: &str,
            from: usize,
        ) -> Result<Option<RegexMatch>, RegexMatchError> {
            self.search_bytes(subject.as_bytes(), from)
        }

        /// Replaces only the first match in `subject` with literal `replacement`.
        pub fn replace_first(
            &self,
            subject: &str,
            replacement: &str,
        ) -> Result<String, RegexMatchError> {
            let Some(found) = self.search_str(subject, 0)? else {
                return Ok(subject.to_owned());
            };
            let mut out = String::with_capacity(subject.len() + replacement.len());
            out.push_str(&subject[..found.range.start]);
            out.push_str(replacement);
            out.push_str(&subject[found.range.end..]);
            Ok(out)
        }
    }

    impl CompiledRegex for Pcre2Pattern {
        fn find_at(&self, text: &str, start: usize) -> Result<Option<RegexMatch>, RegexMatchError> {
            self.search_str(text, start)
        }

        fn find_all(&self, text: &str, out: &mut Vec<RegexMatch>) -> Result<(), RegexMatchError> {
            let mut pos = 0usize;
            while pos <= text.len() {
                let Some(found) = self.search_str(text, pos)? else {
                    break;
                };
                let next_pos = if found.range.start == found.range.end {
                    match text[found.range.end..].chars().next() {
                        Some(ch) => found.range.end + ch.len_utf8(),
                        None => text.len() + 1,
                    }
                } else {
                    found.range.end
                };
                out.push(found);
                pos = next_pos;
            }
            Ok(())
        }

        fn replace_all(&self, text: &str, replacement: &str) -> Result<String, RegexMatchError> {
            let mut matches = Vec::new();
            self.find_all(text, &mut matches)?;
            if matches.is_empty() {
                return Ok(text.to_owned());
            }
            let mut out = String::with_capacity(text.len());
            let mut last = 0usize;
            for found in matches {
                out.push_str(&text[last..found.range.start]);
                out.push_str(replacement);
                last = found.range.end;
            }
            out.push_str(&text[last..]);
            Ok(out)
        }
    }

    /// PCRE2 implementation of [`hikari_seams::RegexEngine`].
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Pcre2Engine;

    impl Pcre2Engine {
        pub fn new() -> Self {
            Self
        }
    }

    impl RegexEngine for Pcre2Engine {
        fn compile(
            &self,
            pattern: &str,
            flags: RegexFlags,
        ) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
            Ok(Box::new(Pcre2Pattern::compile(pattern, flags)?))
        }
    }
}

#[cfg(not(feature = "vcpkg"))]
mod imp {
    use hikari_seams::{CompiledRegex, RegexCompileError, RegexEngine, RegexFlags};

    /// Stub engine compiled when the `vcpkg` feature is disabled.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Pcre2Engine;

    impl Pcre2Engine {
        pub fn new() -> Self {
            Self
        }
    }

    impl RegexEngine for Pcre2Engine {
        fn is_noop(&self) -> bool {
            true
        }

        fn compile(
            &self,
            _pattern: &str,
            _flags: RegexFlags,
        ) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
            Err(RegexCompileError::new(
                "hikari-pcre2 built without the vcpkg feature",
                None,
            ))
        }
    }
}

pub use imp::Pcre2Engine;
#[cfg(feature = "vcpkg")]
pub use imp::Pcre2Pattern;
