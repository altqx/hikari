use hikari_pcre2::{Pcre2Engine, Pcre2ExtraOptions, Pcre2Pattern};
use hikari_seams::{RegexEngine, RegexFlags, RegexSyntax};

fn compiled(pattern: &str, syntax: RegexSyntax) -> Pcre2Pattern {
    Pcre2Pattern::compile(
        pattern,
        RegexFlags {
            syntax,
            ..RegexFlags::default()
        },
    )
    .unwrap_or_else(|err| panic!("failed to compile {pattern:?}: {err}"))
}

// parity: Regex.GroupsAreViewsIntoTheSubject
#[test]
fn groups_are_views_into_the_subject() {
    let subject = "at 12:34 and 56:07";
    let m = compiled("([0-9]+):([0-9]+)(x)?", RegexSyntax::Pcre)
        .search_str(subject, 0)
        .unwrap()
        .expect("expected match");
    assert_eq!(m.groups.len(), 4);
    assert_eq!(&subject[m.range.clone()], "12:34");
    assert_eq!(&subject[m.groups[0].clone().unwrap()], "12:34");
    assert_eq!(&subject[m.groups[1].clone().unwrap()], "12");
    assert_eq!(&subject[m.groups[2].clone().unwrap()], "34");
    assert_eq!(m.groups[1].as_ref().unwrap().start, 3);
    assert_eq!(m.range.start, 3);
    assert_eq!(m.range.end, 8);
    assert!(m.groups[3].is_none());
}

// parity: Regex.SearchResumesFromAnOffset
#[test]
fn search_resumes_from_an_offset() {
    let p = compiled("[0-9]+", RegexSyntax::Pcre);
    let subject = "a1b22c333";
    let mut seen = String::new();
    let mut at = 0;
    while let Some(m) = p.search_str(subject, at).unwrap() {
        seen.push_str(&subject[m.range.clone()]);
        seen.push(',');
        at = m.range.end;
    }
    assert_eq!(seen, "1,22,333,");
    assert!(p.search_str(subject, subject.len() + 1).unwrap().is_none());
    assert!(
        compiled("^b", RegexSyntax::Pcre)
            .search_str("ab", 1)
            .unwrap()
            .is_none()
    );
}

// parity: Regex.NoMatch
#[test]
fn no_match() {
    assert!(
        compiled("z", RegexSyntax::Pcre)
            .search_str("abc", 0)
            .unwrap()
            .is_none()
    );
    assert!(
        compiled("b", RegexSyntax::Pcre)
            .match_str("abc")
            .unwrap()
            .is_none()
    );
    assert!(
        compiled("", RegexSyntax::Pcre)
            .search_str("abc", 4)
            .unwrap()
            .is_none()
    );
}

// parity: Regex.MatchCoversTheWholeSubject
#[test]
fn match_covers_the_whole_subject() {
    let p = compiled("[a-z]+(\\.[a-z]+)+", RegexSyntax::Pcre);
    assert!(p.match_str("file.open").unwrap().is_some());
    assert!(p.match_str("file.open!").unwrap().is_none());
    assert!(p.match_str(" file.open").unwrap().is_none());
    assert!(p.search_str(" file.open!", 0).unwrap().is_some());
    assert!(
        compiled("a|ab", RegexSyntax::Pcre)
            .match_str("ab")
            .unwrap()
            .is_some()
    );
}

// parity: Regex.Utf8IsCodePoints
#[test]
fn utf8_is_code_points() {
    let subject = "xあいy";
    let m = compiled("^x(.)(.)y$", RegexSyntax::Pcre)
        .match_str(subject)
        .unwrap()
        .expect("utf8 codepoint match");
    assert_eq!(&subject[m.groups[1].clone().unwrap()], "あ");
    assert_eq!(&subject[m.groups[2].clone().unwrap()], "い");
    assert!(
        compiled("い", RegexSyntax::Pcre)
            .search_str(subject, 0)
            .unwrap()
            .is_some()
    );
    assert!(
        compiled("^x.y$", RegexSyntax::Pcre)
            .match_bytes(b"x\xE3\x81y")
            .unwrap()
            .is_none()
    );
    assert!(
        compiled("y", RegexSyntax::Pcre)
            .search_bytes(b"\xFFy", 0)
            .unwrap()
            .is_some()
    );
}

// parity: Regex.CompileErrorsReportTheirOffset
#[test]
fn compile_errors_report_their_offset() {
    let unclosed = Pcre2Pattern::compile("ab(cd", RegexFlags::default())
        .err()
        .unwrap();
    assert_eq!(unclosed.offset, Some(5));
    assert!(!unclosed.message.is_empty());

    let bad_class = Pcre2Pattern::compile("abc[z-a]", RegexFlags::default())
        .err()
        .unwrap();
    assert_eq!(bad_class.offset, Some(7));
    assert!(Pcre2Pattern::compile("\\u0041", RegexFlags::default()).is_err());
}

// parity: Regex.ReplaceFirstReplacesOnlyTheFirstMatchWithLiteralText
#[test]
fn replace_first_replaces_only_the_first_match_with_literal_text() {
    let p = compiled("[0-9]+", RegexSyntax::Pcre);
    assert_eq!(p.replace_first("a1b22c", "<$0>").unwrap(), "a<$0>b22c");
    assert_eq!(p.replace_first("abc", "#").unwrap(), "abc");
    assert_eq!(
        compiled("^\\[string (.*)\\]:[0-9]+: ", RegexSyntax::Pcre)
            .replace_first("[string \"x\"]:3: [string \"y\"]:4: boom", "")
            .unwrap(),
        "boom"
    );
}

// parity: Regex.EcmaScriptSyntax
#[test]
fn ecma_script_syntax() {
    assert!(
        compiled("^\\u0041$", RegexSyntax::EcmaScript)
            .match_str("A")
            .unwrap()
            .is_some()
    );
    assert!(
        compiled("^\\u{3042}$", RegexSyntax::EcmaScript)
            .match_str("あ")
            .unwrap()
            .is_some()
    );
    assert!(
        compiled("^\\x{2}$", RegexSyntax::EcmaScript)
            .match_str("xx")
            .unwrap()
            .is_some()
    );
    assert!(
        compiled("^\\x{2}$", RegexSyntax::Pcre)
            .match_str("\x02")
            .unwrap()
            .is_some()
    );
    assert!(
        compiled("a$", RegexSyntax::EcmaScript)
            .search_str("a\n", 0)
            .unwrap()
            .is_none()
    );
    assert!(
        compiled("a$", RegexSyntax::Pcre)
            .search_str("a\n", 0)
            .unwrap()
            .is_some()
    );
    assert!(
        compiled("^[^]$", RegexSyntax::EcmaScript)
            .match_str("\n")
            .unwrap()
            .is_some()
    );
    assert!(
        compiled("^.$", RegexSyntax::EcmaScript)
            .match_str("\r")
            .unwrap()
            .is_none()
    );
    assert!(
        compiled("^\\w$", RegexSyntax::EcmaScript)
            .match_str("é")
            .unwrap()
            .is_none()
    );
}

#[test]
fn engine_trait_find_all_and_replace_all() {
    let engine = Pcre2Engine::new();
    assert!(!engine.is_noop());
    let re = engine.compile("[0-9]+", RegexFlags::default()).unwrap();
    let mut matches = Vec::new();
    re.find_all("a1b22c333", &mut matches).unwrap();
    assert_eq!(matches.len(), 3);
    assert_eq!(re.replace_all("a1b22c333", "#").unwrap(), "a#b#c#");
}

#[test]
fn extra_options_extended_and_no_auto_capture() {
    let extended = Pcre2Pattern::compile_with_options(
        "  foo  # comment\n  bar  ",
        RegexFlags::default(),
        Pcre2ExtraOptions {
            extended: true,
            no_auto_capture: false,
        },
    )
    .expect("compile extended");
    assert!(extended.match_str("foobar").unwrap().is_some());
    assert!(extended.match_str("foo bar").unwrap().is_none());

    let nosub = Pcre2Pattern::compile_with_options(
        "(foo)(bar)",
        RegexFlags::default(),
        Pcre2ExtraOptions {
            extended: false,
            no_auto_capture: true,
        },
    )
    .expect("compile no_auto_capture");
    assert_eq!(nosub.group_count(), 1);
    let m = nosub.search_str("foobar", 0).unwrap().expect("match");
    assert_eq!(m.groups.len(), 1);
    assert_eq!(m.range, 0..6);
}

#[test]
fn search_into_reuses_buffer_without_stale_captures() {
    let re = compiled("([a-z]+)(?:([0-9]+))?", RegexSyntax::Pcre);
    let mut out = Vec::new();
    assert!(re.search_into(b"ab12", 0, &mut out).unwrap());
    assert_eq!(out, vec![Some((0, 4)), Some((0, 2)), Some((2, 4))]);

    assert!(re.search_into(b"xy", 0, &mut out).unwrap());
    assert_eq!(out, vec![Some((0, 2)), Some((0, 2)), None]);
}
