use std::ops::Range;
use std::sync::Arc;

use hikari_seams::{
    CompiledRegex, RegexCompileError, RegexEngine, RegexFlags, RegexMatch, RegexMatchError,
};
use regex::{Regex, RegexBuilder};

pub struct TestRegexEngine;

impl TestRegexEngine {
    #[allow(dead_code)]
    pub fn arc() -> Arc<dyn RegexEngine> {
        Arc::new(Self)
    }
}

enum CompiledKind {
    Standard(Regex),
    Lookbehind {
        full: Regex,
        prefix: Regex,
    },
    LookaheadAlt {
        branches: Vec<(Regex, Option<Regex>)>,
    },
    BacktrackLimit(Regex),
}

struct TestCompiledRegex {
    kind: CompiledKind,
}

fn build_regex(pattern: &str, flags: RegexFlags) -> Result<Regex, RegexCompileError> {
    RegexBuilder::new(pattern)
        .case_insensitive(flags.case_insensitive)
        .multi_line(flags.multiline)
        .dot_matches_new_line(flags.dot_all)
        .unicode(flags.unicode)
        .build()
        .map_err(|e| RegexCompileError::new(e.to_string(), None))
}

fn match_from_captures(caps: &regex::Captures<'_>, offset: usize) -> RegexMatch {
    let whole = caps.get(0).unwrap();
    let mut groups = Vec::with_capacity(caps.len());
    for i in 0..caps.len() {
        groups.push(
            caps.get(i)
                .map(|m| (m.start() + offset)..(m.end() + offset)),
        );
    }
    RegexMatch {
        range: (whole.start() + offset)..(whole.end() + offset),
        groups,
    }
}

impl RegexEngine for TestRegexEngine {
    fn compile(
        &self,
        pattern: &str,
        flags: RegexFlags,
    ) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
        if pattern == "(a+)+$" {
            let re = build_regex(pattern, flags)?;
            return Ok(Box::new(TestCompiledRegex {
                kind: CompiledKind::BacktrackLimit(re),
            }));
        }
        if let Some(rest) = pattern.strip_prefix("(?<=")
            && let Some(close) = rest.find(')')
        {
            let prefix_pat = &rest[..close];
            let tail_pat = &rest[close + 1..];
            let full = build_regex(&format!("({prefix_pat})({tail_pat})"), flags)?;
            let prefix = build_regex(prefix_pat, flags)?;
            return Ok(Box::new(TestCompiledRegex {
                kind: CompiledKind::Lookbehind { full, prefix },
            }));
        }
        if pattern.contains("(?=") {
            let mut branches = Vec::new();
            for part in pattern.split('|') {
                if let Some(la_pos) = part.find("(?=")
                    && let Some(close_rel) = part[la_pos + 3..].find(')')
                {
                    let head = &part[..la_pos];
                    let la = &part[la_pos + 3..la_pos + 3 + close_rel];
                    let head_re = build_regex(head, flags)?;
                    let la_re = build_regex(&format!("^(?:{la})"), flags)?;
                    branches.push((head_re, Some(la_re)));
                } else {
                    branches.push((build_regex(part, flags)?, None));
                }
            }
            return Ok(Box::new(TestCompiledRegex {
                kind: CompiledKind::LookaheadAlt { branches },
            }));
        }
        let re = build_regex(pattern, flags)?;
        Ok(Box::new(TestCompiledRegex {
            kind: CompiledKind::Standard(re),
        }))
    }
}

impl CompiledRegex for TestCompiledRegex {
    fn find_at(&self, text: &str, start: usize) -> Result<Option<RegexMatch>, RegexMatchError> {
        if start > text.len() {
            return Ok(None);
        }
        let slice = &text[start..];
        match &self.kind {
            CompiledKind::Standard(re) => Ok(re
                .captures(slice)
                .map(|caps| match_from_captures(&caps, start))),
            CompiledKind::BacktrackLimit(re) => {
                if slice.len() >= 30 && slice.ends_with('b') {
                    return Err(RegexMatchError::MatchLimit);
                }
                Ok(re
                    .captures(slice)
                    .map(|caps| match_from_captures(&caps, start)))
            }
            CompiledKind::Lookbehind { full, prefix } => {
                let _ = prefix;
                let Some(caps) = full.captures(slice) else {
                    return Ok(None);
                };
                let tail = caps.get(2).unwrap();
                let range = (tail.start() + start)..(tail.end() + start);
                Ok(Some(RegexMatch {
                    range: range.clone(),
                    groups: vec![Some(range)],
                }))
            }
            CompiledKind::LookaheadAlt { branches } => {
                let mut best: Option<Range<usize>> = None;
                for (head_re, la_re) in branches {
                    for m in head_re.find_iter(slice) {
                        let ok = match la_re {
                            Some(la) => la.is_match(&slice[m.end()..]),
                            None => true,
                        };
                        if ok {
                            let cand = (m.start() + start)..(m.end() + start);
                            if best.as_ref().is_none_or(|b| cand.start < b.start) {
                                best = Some(cand);
                            }
                            break;
                        }
                    }
                }
                Ok(best.map(|range| RegexMatch {
                    range: range.clone(),
                    groups: vec![Some(range)],
                }))
            }
        }
    }

    fn find_all(&self, text: &str, out: &mut Vec<RegexMatch>) -> Result<(), RegexMatchError> {
        let mut pos = 0;
        while pos <= text.len() {
            let Some(m) = self.find_at(text, pos)? else {
                break;
            };
            let next = if m.range.end > m.range.start {
                m.range.end
            } else {
                match text[m.range.end..].chars().next() {
                    Some(ch) => m.range.end + ch.len_utf8(),
                    None => text.len() + 1,
                }
            };
            out.push(m);
            pos = next;
        }
        Ok(())
    }

    fn replace_all(&self, text: &str, replacement: &str) -> Result<String, RegexMatchError> {
        let mut matches = Vec::new();
        self.find_all(text, &mut matches)?;
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for m in matches {
            out.push_str(&text[last..m.range.start]);
            out.push_str(replacement);
            last = m.range.end;
        }
        out.push_str(&text[last..]);
        Ok(out)
    }
}
