use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{
    CompiledRegex, RegexCompileError, RegexEngine, RegexFlags, RegexMatch, RegexMatchError,
};
use hikari_subtitle::LineId;
use regex::{Regex, RegexBuilder};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo")
        .to_path_buf()
}

pub fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

pub fn saved(document: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(document.parts(), SaveOptions::default())).expect("utf8")
}

pub fn row_id(session: &DocumentSession, row: usize) -> LineId {
    session.document().lines().nth(row).expect("row").id
}

pub fn select_rows(session: &mut DocumentSession, rows: &[usize], active: usize) {
    let active = Some(row_id(session, active));
    let selected = rows.iter().map(|&r| row_id(session, r)).collect();
    session.set_selection(Selection {
        active,
        selected,
        anchor: active,
        extent: None,
    });
}

pub fn texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

pub struct TestRegexEngine;

impl TestRegexEngine {
    pub fn arc() -> Arc<dyn RegexEngine> {
        Arc::new(Self)
    }
}

enum CompiledKind {
    Standard(Regex),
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
}
