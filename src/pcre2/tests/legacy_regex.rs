use std::cell::RefCell;

use hikari_pcre2::{Pcre2ExtraOptions, Pcre2MatchOptions, Pcre2Pattern};
use hikari_tools::wx_regex::{
    WxFlavor, convert_from_basic, convert_wx_pattern_with_flags, utf8_to_utf16_units,
    wx_regex_replace_slices,
};

mod flag {
    pub const EXTENDED: u32 = 0;
    pub const ADVANCED: u32 = 1;
    pub const BASIC: u32 = 2;
    pub const IGNORE_CASE: u32 = 4;
    pub const NO_SUB: u32 = 8;
    pub const NEWLINE: u32 = 16;
}

struct LegacyRegex {
    compiled: Option<Pcre2Pattern>,
    error: String,
    converted: String,
    no_sub: bool,
    last_groups: RefCell<Vec<Option<(usize, usize)>>>,
    matched: RefCell<bool>,
    match_error: RefCell<String>,
}

impl LegacyRegex {
    fn new(pattern: &str, flags: u32) -> Self {
        let flavor = if flags & flag::BASIC != 0 {
            WxFlavor::Basic
        } else if flags & flag::ADVANCED != 0 {
            WxFlavor::Advanced
        } else {
            WxFlavor::Extended
        };
        let ignore_case = flags & flag::IGNORE_CASE != 0;
        let newline = flags & flag::NEWLINE != 0;
        let no_sub = flags & flag::NO_SUB != 0;
        let (converted, regex_flags) =
            convert_wx_pattern_with_flags(pattern, flavor, ignore_case, newline);
        let extra = Pcre2ExtraOptions {
            extended: false,
            no_auto_capture: false,
        };
        match Pcre2Pattern::compile_with_alt_bsux(&converted, regex_flags, extra) {
            Ok(compiled) => Self {
                compiled: Some(compiled),
                error: String::new(),
                converted,
                no_sub,
                last_groups: RefCell::new(Vec::new()),
                matched: RefCell::new(false),
                match_error: RefCell::new(String::new()),
            },
            Err(err) => Self {
                compiled: None,
                error: err.message,
                converted,
                no_sub,
                last_groups: RefCell::new(Vec::new()),
                matched: RefCell::new(false),
                match_error: RefCell::new(String::new()),
            },
        }
    }

    fn is_valid(&self) -> bool {
        self.compiled.is_some()
    }

    fn error_message(&self) -> &str {
        &self.error
    }

    fn converted(&self) -> &str {
        &self.converted
    }

    fn match_error(&self) -> String {
        self.match_error.borrow().clone()
    }

    fn match_count(&self) -> usize {
        if self.no_sub {
            return 0;
        }
        self.compiled.as_ref().map_or(0, Pcre2Pattern::group_count)
    }

    fn matches(&self, text: &str) -> bool {
        let Some(compiled) = self.compiled.as_ref() else {
            return false;
        };
        *self.matched.borrow_mut() = false;
        self.match_error.borrow_mut().clear();
        self.last_groups.borrow_mut().clear();
        match compiled.search_str(text, 0) {
            Ok(Some(m)) => {
                *self.matched.borrow_mut() = true;
                if !self.no_sub {
                    let groups = m
                        .groups
                        .into_iter()
                        .map(|g| {
                            g.map(|range| {
                                let start = utf8_to_utf16_units(text, range.start);
                                let end = utf8_to_utf16_units(text, range.end);
                                (start, end - start)
                            })
                        })
                        .collect();
                    *self.last_groups.borrow_mut() = groups;
                }
                true
            }
            Ok(None) => false,
            Err(err) => {
                *self.match_error.borrow_mut() = err.to_string();
                false
            }
        }
    }

    fn group_match(&self, index: usize) -> Option<(usize, usize)> {
        if !*self.matched.borrow() || index >= self.match_count() {
            return None;
        }
        let groups = self.last_groups.borrow();
        let entry = groups.get(index)?;
        Some(entry.unwrap_or((usize::MAX, 0)))
    }

    fn replace(&self, text: &mut String, replacement: &str, max_matches: usize) -> isize {
        let Some(compiled) = self.compiled.as_ref() else {
            return -1;
        };
        self.match_error.borrow_mut().clear();
        let (out, count, err) =
            wx_regex_replace_slices(text, replacement, max_matches, |slice, not_bol| {
                compiled.search_str_with_options(
                    slice,
                    0,
                    Pcre2MatchOptions {
                        not_bol,
                        ..Pcre2MatchOptions::default()
                    },
                )
            });
        if let Some(err) = err {
            *self.match_error.borrow_mut() = err.to_string();
        }
        *text = out;
        count as isize
    }
}

fn replaced(pattern: &str, flags: u32, text: &str, with: &str, max: usize) -> (String, isize) {
    let re = LegacyRegex::new(pattern, flags);
    let mut owned = text.to_owned();
    let n = re.replace(&mut owned, with, max);
    (owned, n)
}

// parity: LegacyRegex.PcreSyntaxWithWxOptions
#[test]
fn pcre_syntax_with_wx_options() {
    assert!(LegacyRegex::new("(?<=a)b", flag::ADVANCED).matches("ab"));
    assert!(!LegacyRegex::new("a++a", flag::ADVANCED).matches("aaa"));
    assert!(LegacyRegex::new("\\h", flag::ADVANCED).matches("a b"));
    assert!(LegacyRegex::new("a.b", flag::ADVANCED).matches("a\nb"));
    assert!(!LegacyRegex::new("a.b", flag::ADVANCED | flag::NEWLINE).matches("a\nb"));
    assert!(LegacyRegex::new("^b", flag::ADVANCED | flag::NEWLINE).matches("a\nb"));
    assert!(LegacyRegex::new("a$", flag::ADVANCED).matches("a\n"));
    assert!(LegacyRegex::new("ż", flag::ADVANCED | flag::IGNORE_CASE).matches("Ż"));
    assert!(LegacyRegex::new("\\u0041", flag::ADVANCED).matches("A"));
    let bad = LegacyRegex::new("(", flag::ADVANCED);
    assert!(!bad.is_valid());
    assert!(!bad.error_message().is_empty());
}

// parity: LegacyRegex.TclMetasyntaxConversions
#[test]
fn tcl_metasyntax_conversions() {
    assert_eq!(
        LegacyRegex::new("\\mab\\M", flag::ADVANCED).converted(),
        "[[:<:]]ab[[:>:]]"
    );
    assert!(LegacyRegex::new("\\yab\\y", flag::ADVANCED).matches("x ab y"));
    assert!(!LegacyRegex::new("\\yab\\y", flag::ADVANCED).matches("xaby"));
    assert!(LegacyRegex::new("***=a.b", flag::EXTENDED).matches("xa.by"));
    assert!(!LegacyRegex::new("***=a.b", flag::EXTENDED).matches("axb"));
    assert!(LegacyRegex::new("(?i)AB", flag::ADVANCED).matches("ab"));
    assert_eq!(
        LegacyRegex::new("(?q)a.b", flag::ADVANCED).converted(),
        "\\Qa.b"
    );
    assert!(!LegacyRegex::new("(?c)ab", flag::ADVANCED | flag::IGNORE_CASE).matches("AB"));
    assert_eq!(
        LegacyRegex::new("(?:ab)", flag::ADVANCED).converted(),
        "(?:ab)"
    );
    assert_eq!(convert_from_basic("\\(a\\)*+?|{}"), "(a)*\\+\\?\\|\\{\\}");
    assert_eq!(convert_from_basic("*a^$"), "\\*a\\^$");
    assert_eq!(convert_from_basic("\\<a\\>"), "[[:<:]]a[[:>:]]");
}

// parity: LegacyRegex.MatchOffsetsAreUtf16
#[test]
fn match_offsets_are_utf16() {
    let re = LegacyRegex::new("(b)(x)?", flag::ADVANCED);
    assert!(re.matches("\u{1F600}ab"));
    assert_eq!(re.group_match(0), Some((3, 1)));
    assert_eq!(re.group_match(1), Some((3, 1)));
    assert_eq!(re.group_match(2), Some((usize::MAX, 0)));
    assert_eq!(re.match_count(), 3);
    assert_eq!(re.group_match(3), None);
}

// parity: LegacyRegex.ReplaceLikeWxRegEx
#[test]
fn replace_like_wx_regex() {
    let (out, n) = replaced("(a)(b)", flag::ADVANCED, "abab", "\\2\\1&", 0);
    assert_eq!(out, "baabbaab");
    assert_eq!(n, 2);

    let (out, n) = replaced("^a", flag::ADVANCED, "aaa", "x", 0);
    assert_eq!(out, "xaa");
    assert_eq!(n, 1);

    assert_eq!(replaced("a", flag::ADVANCED, "aaa", "x", 2).0, "xxa");
    assert_eq!(replaced("a", flag::ADVANCED, "a", "[\\5]", 0).0, "[]");
    assert_eq!(replaced("a", flag::ADVANCED, "a", "x\\", 0).0, "x\\");
    assert_eq!(replaced("a", flag::ADVANCED, "a", "\\n", 0).0, "n");
    assert_eq!(replaced("(?<=a)a", flag::ADVANCED, "aaa", "x", 0).0, "axa");

    let (out, n) = replaced("x*", flag::ADVANCED, "ab", "-", 0);
    assert_eq!(out, "-a-b-");
    assert_eq!(n, 3);

    assert_eq!(
        replaced("x*", flag::ADVANCED, "\u{1F600}", "-", 0).0,
        "-\u{1F600}-"
    );

    let mut text = "abc".to_owned();
    assert_eq!(
        LegacyRegex::new("(", flag::ADVANCED).replace(&mut text, "x", 0),
        -1
    );
    assert_eq!(text, "abc");
}

// parity: LegacyRegex.MatchErrorsAreReportedAndMatchNothing
#[test]
fn match_errors_are_reported_and_match_nothing() {
    let re = LegacyRegex::new("(a+)+$", flag::ADVANCED);
    assert!(re.is_valid());
    let text = format!("{}b", "a".repeat(40));
    assert!(!re.matches(&text));
    assert!(!re.match_error().is_empty());
    let mut copy = text.clone();
    assert_eq!(re.replace(&mut copy, "x", 0), 0);
    assert_eq!(copy, text);
    assert!(!re.match_error().is_empty());
    assert!(!re.matches("b"));
    assert!(re.match_error().is_empty());
}
