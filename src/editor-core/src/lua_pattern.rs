// Ported from Lua 5.1's lstrlib.c.
// Copyright (C) 1994-2012 Lua.org, PUC-Rio. MIT licence:
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software
// and associated documentation files (the "Software"), to deal in the Software without
// restriction, including without limitation the rights to use, copy, modify, merge, publish,
// distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
// Software is furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in all copies or
// substantial portions of the Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
// BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
// DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

use std::fmt;

const ESC: u8 = b'%';
const MAX_CAPTURES: usize = 32;
const MAX_RECURSION_DEPTH: usize = 200;
const UNFINISHED: isize = -1;
const POSITION: isize = -2;

/// Error returned when a Lua 5.1 string pattern is malformed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LuaPatternError {
    MalformedEscape,
    MissingBracket,
    UnbalancedPattern,
    TooManyCaptures,
    InvalidCaptureIndex,
    InvalidPatternCapture,
    UnfinishedCapture,
    MissingFrontierSet,
    PatternTooComplex,
}

impl fmt::Display for LuaPatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MalformedEscape => "malformed pattern (ends with '%')",
            Self::MissingBracket => "malformed pattern (missing ']')",
            Self::UnbalancedPattern => "unbalanced pattern",
            Self::TooManyCaptures => "too many captures",
            Self::InvalidCaptureIndex => "invalid capture index",
            Self::InvalidPatternCapture => "invalid pattern capture",
            Self::UnfinishedCapture => "unfinished capture",
            Self::MissingFrontierSet => "missing '[' after '%f' in pattern",
            Self::PatternTooComplex => "pattern too complex",
        })
    }
}

impl std::error::Error for LuaPatternError {}

/// Match range `[start, end)` (0-based byte offsets) and captured strings (position captures are 1-based decimal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuaMatch {
    pub start: usize,
    pub end: usize,
    pub captures: Vec<String>,
}

/// Output of [`gsub`] or [`gsub_fn`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuaReplaced {
    pub text: String,
    pub count: usize,
}

fn is_alpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}

fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

fn is_lower(c: u8) -> bool {
    c.is_ascii_lowercase()
}

fn is_upper(c: u8) -> bool {
    c.is_ascii_uppercase()
}

fn is_space(c: u8) -> bool {
    c == b' ' || (b'\t'..=b'\r').contains(&c)
}

fn is_cntrl(c: u8) -> bool {
    c < 32 || c == 127
}

fn is_punct(c: u8) -> bool {
    c > 32 && c < 127 && !is_alpha(c) && !is_digit(c)
}

fn is_xdigit(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

fn match_class(c: u8, cl: u8) -> bool {
    let res = match cl.to_ascii_lowercase() {
        b'a' => is_alpha(c),
        b'c' => is_cntrl(c),
        b'd' => is_digit(c),
        b'l' => is_lower(c),
        b'p' => is_punct(c),
        b's' => is_space(c),
        b'u' => is_upper(c),
        b'w' => is_alpha(c) || is_digit(c),
        b'x' => is_xdigit(c),
        b'z' => c == 0,
        _ => return cl == c,
    };
    if is_lower(cl) { res } else { !res }
}

#[derive(Clone, Copy, Default)]
struct Capture {
    init: usize,
    len: isize,
}

struct Matcher<'a> {
    src: &'a [u8],
    pat: &'a [u8],
    level: usize,
    match_depth: usize,
    capture: [Capture; MAX_CAPTURES],
}

impl<'a> Matcher<'a> {
    fn new(src: &'a [u8], pat: &'a [u8]) -> Self {
        Self {
            src,
            pat,
            level: 0,
            match_depth: MAX_RECURSION_DEPTH,
            capture: [Capture::default(); MAX_CAPTURES],
        }
    }

    fn reset(&mut self) {
        self.level = 0;
        self.match_depth = MAX_RECURSION_DEPTH;
    }

    fn at(&self, p: usize) -> u8 {
        self.pat.get(p).copied().unwrap_or(0)
    }

    fn check_capture(&self, l: u8) -> Result<usize, LuaPatternError> {
        let Some(idx) = l.checked_sub(b'1').map(usize::from) else {
            return Err(LuaPatternError::InvalidCaptureIndex);
        };
        if idx >= self.level || self.capture[idx].len == UNFINISHED {
            return Err(LuaPatternError::InvalidCaptureIndex);
        }
        Ok(idx)
    }

    fn capture_to_close(&self) -> Result<usize, LuaPatternError> {
        for lvl in (0..self.level).rev() {
            if self.capture[lvl].len == UNFINISHED {
                return Ok(lvl);
            }
        }
        Err(LuaPatternError::InvalidPatternCapture)
    }

    fn class_end(&self, mut p: usize) -> Result<usize, LuaPatternError> {
        let ch = self.at(p);
        p += 1;
        match ch {
            ESC => {
                if p >= self.pat.len() {
                    return Err(LuaPatternError::MalformedEscape);
                }
                Ok(p + 1)
            }
            b'[' => {
                if self.at(p) == b'^' {
                    p += 1;
                }
                loop {
                    if p >= self.pat.len() {
                        return Err(LuaPatternError::MissingBracket);
                    }
                    let c = self.at(p);
                    p += 1;
                    if c == ESC && p < self.pat.len() {
                        p += 1;
                    }
                    if self.at(p) == b']' {
                        break;
                    }
                }
                Ok(p + 1)
            }
            _ => Ok(p),
        }
    }

    fn match_bracket_class(&self, c: u8, mut p: usize, ec: usize) -> bool {
        let mut sig = true;
        if self.at(p + 1) == b'^' {
            sig = false;
            p += 1;
        }
        loop {
            p += 1;
            if p >= ec {
                break;
            }
            if self.at(p) == ESC {
                p += 1;
                if match_class(c, self.at(p)) {
                    return sig;
                }
            } else if self.at(p + 1) == b'-' && p + 2 < ec {
                p += 2;
                if self.at(p - 2) <= c && c <= self.at(p) {
                    return sig;
                }
            } else if self.at(p) == c {
                return sig;
            }
        }
        !sig
    }

    fn single_match(&self, c: u8, p: usize, ep: usize) -> bool {
        match self.at(p) {
            b'.' => true,
            ESC => match_class(c, self.at(p + 1)),
            b'[' => self.match_bracket_class(c, p, ep - 1),
            other => other == c,
        }
    }

    fn match_balance(&self, mut s: usize, p: usize) -> Result<Option<usize>, LuaPatternError> {
        if p + 1 >= self.pat.len() {
            return Err(LuaPatternError::UnbalancedPattern);
        }
        if s >= self.src.len() || self.src[s] != self.pat[p] {
            return Ok(None);
        }
        let b = self.pat[p];
        let e = self.pat[p + 1];
        let mut cont = 1usize;
        s += 1;
        while s < self.src.len() {
            if self.src[s] == e {
                cont -= 1;
                if cont == 0 {
                    return Ok(Some(s + 1));
                }
            } else if self.src[s] == b {
                cont += 1;
            }
            s += 1;
        }
        Ok(None)
    }

    fn max_expand(
        &mut self,
        s: usize,
        p: usize,
        ep: usize,
    ) -> Result<Option<usize>, LuaPatternError> {
        let mut i = 0usize;
        while s + i < self.src.len() && self.single_match(self.src[s + i], p, ep) {
            i += 1;
        }
        loop {
            if let Some(res) = self.match_at(s + i, ep + 1)? {
                return Ok(Some(res));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    fn min_expand(
        &mut self,
        mut s: usize,
        p: usize,
        ep: usize,
    ) -> Result<Option<usize>, LuaPatternError> {
        loop {
            if let Some(res) = self.match_at(s, ep + 1)? {
                return Ok(Some(res));
            }
            if s < self.src.len() && self.single_match(self.src[s], p, ep) {
                s += 1;
            } else {
                return Ok(None);
            }
        }
    }

    fn start_capture(
        &mut self,
        s: usize,
        p: usize,
        what: isize,
    ) -> Result<Option<usize>, LuaPatternError> {
        if self.level >= MAX_CAPTURES {
            return Err(LuaPatternError::TooManyCaptures);
        }
        self.capture[self.level] = Capture { init: s, len: what };
        self.level += 1;
        let res = self.match_at(s, p)?;
        if res.is_none() {
            self.level -= 1;
        }
        Ok(res)
    }

    fn end_capture(&mut self, s: usize, p: usize) -> Result<Option<usize>, LuaPatternError> {
        let l = self.capture_to_close()?;
        self.capture[l].len = (s - self.capture[l].init) as isize;
        let res = self.match_at(s, p)?;
        if res.is_none() {
            self.capture[l].len = UNFINISHED;
        }
        Ok(res)
    }

    fn match_capture(&self, s: usize, l: u8) -> Result<Option<usize>, LuaPatternError> {
        let idx = self.check_capture(l)?;
        let cap = self.capture[idx];
        let len = cap.len as usize;
        if self.src.len() - s >= len && self.src[cap.init..cap.init + len] == self.src[s..s + len] {
            Ok(Some(s + len))
        } else {
            Ok(None)
        }
    }

    fn match_at(&mut self, s: usize, p: usize) -> Result<Option<usize>, LuaPatternError> {
        if self.match_depth == 0 {
            return Err(LuaPatternError::PatternTooComplex);
        }
        self.match_depth -= 1;
        let result = self.match_at_inner(s, p);
        self.match_depth += 1;
        result
    }

    fn match_at_inner(
        &mut self,
        mut s: usize,
        mut p: usize,
    ) -> Result<Option<usize>, LuaPatternError> {
        while p < self.pat.len() {
            match self.pat[p] {
                b'(' => {
                    if self.at(p + 1) == b')' {
                        return self.start_capture(s, p + 2, POSITION);
                    }
                    return self.start_capture(s, p + 1, UNFINISHED);
                }
                b')' => return self.end_capture(s, p + 1),
                ESC => match self.at(p + 1) {
                    b'b' => {
                        let Some(next_s) = self.match_balance(s, p + 2)? else {
                            return Ok(None);
                        };
                        s = next_s;
                        p += 4;
                        continue;
                    }
                    b'f' => {
                        p += 2;
                        if self.at(p) != b'[' {
                            return Err(LuaPatternError::MissingFrontierSet);
                        }
                        let ep = self.class_end(p)?;
                        let previous = if s == 0 { 0 } else { self.src[s - 1] };
                        let current = if s < self.src.len() { self.src[s] } else { 0 };
                        if self.match_bracket_class(previous, p, ep - 1)
                            || !self.match_bracket_class(current, p, ep - 1)
                        {
                            return Ok(None);
                        }
                        p = ep;
                        continue;
                    }
                    next if is_digit(next) => {
                        let Some(next_s) = self.match_capture(s, next)? else {
                            return Ok(None);
                        };
                        s = next_s;
                        p += 2;
                        continue;
                    }
                    _ => {}
                },
                b'$' if p + 1 == self.pat.len() => {
                    return Ok((s == self.src.len()).then_some(s));
                }
                _ => {}
            }

            let ep = self.class_end(p)?;
            let m = s < self.src.len() && self.single_match(self.src[s], p, ep);
            match self.at(ep) {
                b'?' => {
                    if m && let Some(res) = self.match_at(s + 1, ep + 1)? {
                        return Ok(Some(res));
                    }
                    p = ep + 1;
                }
                b'*' => return self.max_expand(s, p, ep),
                b'+' => {
                    return if m {
                        self.max_expand(s + 1, p, ep)
                    } else {
                        Ok(None)
                    };
                }
                b'-' => return self.min_expand(s, p, ep),
                _ => {
                    if !m {
                        return Ok(None);
                    }
                    s += 1;
                    p = ep;
                }
            }
        }
        Ok(Some(s))
    }

    fn capture_bytes(&self, i: usize, s: usize, e: usize) -> Result<Vec<u8>, LuaPatternError> {
        if i >= self.level {
            if i == 0 {
                return Ok(self.src[s..e].to_vec());
            }
            return Err(LuaPatternError::InvalidCaptureIndex);
        }
        let c = self.capture[i];
        if c.len == UNFINISHED {
            return Err(LuaPatternError::UnfinishedCapture);
        }
        if c.len == POSITION {
            return Ok((c.init + 1).to_string().into_bytes());
        }
        Ok(self.src[c.init..c.init + c.len as usize].to_vec())
    }

    fn captures(
        &self,
        s: usize,
        e: usize,
        whole_when_none: bool,
    ) -> Result<Vec<String>, LuaPatternError> {
        let n = if self.level == 0 && whole_when_none {
            1
        } else {
            self.level
        };
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let bytes = self.capture_bytes(i, s, e)?;
            out.push(String::from_utf8_lossy(&bytes).into_owned());
        }
        Ok(out)
    }
}

/// Finds the first match of Lua 5.1 `pattern` in `subject` starting at byte offset `from`.
pub fn find(
    subject: &str,
    pattern: &str,
    from: usize,
) -> Result<Option<LuaMatch>, LuaPatternError> {
    let src = subject.as_bytes();
    if from > src.len() {
        return Ok(None);
    }
    let (anchor, pat) = match pattern.as_bytes().strip_prefix(b"^") {
        Some(rest) => (true, rest),
        None => (false, pattern.as_bytes()),
    };
    let mut ms = Matcher::new(src, pat);
    let mut s1 = from;
    loop {
        ms.reset();
        if let Some(e) = ms.match_at(s1, 0)? {
            return Ok(Some(LuaMatch {
                start: s1,
                end: e,
                captures: ms.captures(s1, e, false)?,
            }));
        }
        if anchor || s1 >= src.len() {
            return Ok(None);
        }
        s1 += 1;
    }
}

fn substitute(
    subject: &str,
    pattern: &str,
    mut add: impl FnMut(&Matcher<'_>, &mut Vec<u8>, usize, usize) -> Result<(), LuaPatternError>,
) -> Result<LuaReplaced, LuaPatternError> {
    let src = subject.as_bytes();
    let (anchor, pat) = match pattern.as_bytes().strip_prefix(b"^") {
        Some(rest) => (true, rest),
        None => (false, pattern.as_bytes()),
    };
    let mut ms = Matcher::new(src, pat);
    let mut out = Vec::with_capacity(src.len());
    let mut count = 0usize;
    let mut pos = 0usize;
    loop {
        ms.reset();
        let e = ms.match_at(pos, 0)?;
        if let Some(end) = e {
            count += 1;
            add(&ms, &mut out, pos, end)?;
        }
        if let Some(end) = e
            && end > pos
        {
            pos = end;
        } else if pos < src.len() {
            out.push(src[pos]);
            pos += 1;
        } else {
            break;
        }
        if anchor {
            break;
        }
    }
    out.extend_from_slice(&src[pos..]);
    Ok(LuaReplaced {
        text: String::from_utf8_lossy(&out).into_owned(),
        count,
    })
}

/// Replaces every match of Lua 5.1 `pattern` in `subject` using `%0`..`%9` and `%%` in `replacement`.
pub fn gsub(
    subject: &str,
    pattern: &str,
    replacement: &str,
) -> Result<LuaReplaced, LuaPatternError> {
    let rep = replacement.as_bytes();
    substitute(subject, pattern, |ms, out, s, e| {
        let mut i = 0;
        while i < rep.len() {
            let c = rep[i];
            if c != ESC {
                out.push(c);
                i += 1;
                continue;
            }
            i += 1;
            let next = rep.get(i).copied().unwrap_or(0);
            if !is_digit(next) {
                if i < rep.len() {
                    out.push(rep[i]);
                }
            } else if next == b'0' {
                out.extend_from_slice(&ms.src[s..e]);
            } else {
                let cap = ms.capture_bytes(usize::from(next - b'1'), s, e)?;
                out.extend_from_slice(&cap);
            }
            i += 1;
        }
        Ok(())
    })
}

/// Replaces every match of Lua 5.1 `pattern` in `subject` using a callback (`None` keeps the match).
pub fn gsub_fn(
    subject: &str,
    pattern: &str,
    mut replacement: impl FnMut(&[String]) -> Option<String>,
) -> Result<LuaReplaced, LuaPatternError> {
    substitute(subject, pattern, |ms, out, s, e| {
        let caps = ms.captures(s, e, true)?;
        if let Some(value) = replacement(&caps) {
            out.extend_from_slice(value.as_bytes());
        } else {
            out.extend_from_slice(&ms.src[s..e]);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::{LuaPatternError, find};

    #[test]
    fn recursion_depth_limit_rejects_pathological_patterns() {
        let deep_pattern = "a?".repeat(250);
        let subject = "a".repeat(250);
        assert_eq!(
            find(&subject, &deep_pattern, 0),
            Err(LuaPatternError::PatternTooComplex)
        );

        let shallow_pattern = "a?".repeat(20);
        let found = find(&"a".repeat(20), &shallow_pattern, 0)
            .expect("shallow pattern succeeds")
            .expect("match found");
        assert_eq!((found.start, found.end), (0, 20));
    }
}
