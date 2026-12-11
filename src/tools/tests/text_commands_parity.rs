use hikari_ass::load_ass;
use hikari_document::{ChangeState, Command, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{LineId, SharedLine};
use hikari_tools::perspective::{TextExtents, TextMeasurePort};
use hikari_tools::text_commands::{
    Case, Direction, SortKey, TextCommand, TextServices, Width, balanced_break, change_case,
    change_width, delete_text, delete_text_keep_tags, has_wrap_style2, move_break, remove_breaks,
    run, selection_wraps_at_breaks_only, set_wrap_style2, sort_lines, swap_alternatives,
    swap_lines,
};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn ascii_upper(t: &[u16]) -> Vec<u16> {
    t.iter()
        .map(|&c| {
            if c >= b'a' as u16 && c <= b'z' as u16 {
                c - 32
            } else {
                c
            }
        })
        .collect()
}

fn ascii_lower(t: &[u16]) -> Vec<u16> {
    t.iter()
        .map(|&c| {
            if c >= b'A' as u16 && c <= b'Z' as u16 {
                c + 32
            } else {
                c
            }
        })
        .collect()
}

fn ascii_breaks(t: &[u16]) -> Vec<usize> {
    let mut out = Vec::new();
    for i in 1..t.len() {
        if t[i - 1] == b' ' as u16 && t[i] != b' ' as u16 {
            out.push(i);
        }
    }
    out
}

fn ascii_services() -> TextServices<'static> {
    TextServices {
        upper: &ascii_upper,
        lower: &ascii_lower,
        line_breaks: &ascii_breaks,
    }
}

fn changed(text: &str, kind: Case) -> String {
    String::from_utf8(change_case(text.as_bytes(), kind, &ascii_services())).unwrap()
}

fn shown_length(prefix: &[u8]) -> f64 {
    let mut len = 0usize;
    let s = std::str::from_utf8(prefix).unwrap();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(rel) = s[i + 1..].find('}') {
                i += rel + 2;
                continue;
            }
            len += 1;
            break;
        }
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'N' | b'n' | b'h') {
            len += 1;
            i += 2;
            continue;
        }
        let ch = s[i..].chars().next().unwrap();
        len += ch.len_utf16();
        i += ch.len_utf8();
    }
    len as f64
}

const K_SCRIPT: &str = "\
[Script Info]\nPlayResX: 640\nPlayResY: 480\n\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,hello world\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,***,Tanaka{*}-san{*}\n\
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,untouched\n";

struct CharacterWidths;

impl TextMeasurePort for CharacterWidths {
    fn measure(&mut self, _: &[String], text: &str) -> Option<TextExtents> {
        Some(TextExtents {
            width: text.encode_utf16().count() as f64,
            height: 20.0,
            descent: 4.0,
            extlead: 0.0,
        })
    }
}

fn load_session(script: &str) -> DocumentSession {
    let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
    DocumentSession::new(doc, false)
}

fn texts_of(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn states_of(session: &DocumentSession) -> Vec<ChangeState> {
    session
        .document()
        .lines()
        .map(|l| session.change_state(l))
        .collect()
}

fn select_first_two(session: &mut DocumentSession) {
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    session.set_selection(Selection {
        active: Some(ids[0]),
        selected: BTreeSet::from([ids[0], ids[1]]),
        anchor: Some(ids[0]),
        extent: None,
    });
}

// parity: TextCommands.LowerAndUpperLeaveTagsBreaksAndDrawings
#[test]
fn lower_and_upper_leave_tags_breaks_and_drawings() {
    assert_eq!(
        changed(r"{\b1}HeLLo\NWORLD{\p1}M 0 0 L{\p0} \hX", Case::Lower),
        r"{\b1}hello\Nworld{\p1}M 0 0 L{\p0} \hx"
    );
    assert_eq!(
        changed("say {Note: Keep} hi\\n", Case::Upper),
        "SAY {Note: Keep} HI\\n"
    );
}

// parity: TextCommands.TitleCaseFollowsFluxTitleCase
#[test]
fn title_case_follows_flux_title_case() {
    assert_eq!(
        changed("the lord of the rings", Case::Title),
        "The Lord of the Rings"
    );
    assert_eq!(
        changed("a tale of two cities: the end", Case::Title),
        "A Tale of Two Cities: The End"
    );
    assert_eq!(changed("my iPhone is new", Case::Title), "My iPhone Is New");
    assert_eq!(
        changed("THE KING OF THE HILL", Case::Title),
        "The King of the Hill"
    );
    assert_eq!(
        changed(r"{\i1}war{\i0} and peace", Case::Title),
        r"{\i1}War{\i0} and Peace"
    );
    assert_eq!(changed("'twas the night", Case::Title), "'Twas the Night");
    assert_eq!(changed(r"go up\Nand away", Case::Title), r"Go up\Nand Away");
}

// parity: TextCommands.SentenceCaseCapitalisesSentencesAndKeepsNames
#[test]
fn sentence_case_capitalises_sentences_and_keeps_names() {
    assert_eq!(
        changed(r"hello there. how are you? i'm fine!\Nyes.", Case::Sentence),
        r"Hello there. How are you? I'm fine!\NYes."
    );
    assert_eq!(
        changed("WHAT IS THIS. NOTHING.", Case::Sentence),
        "What is this. Nothing."
    );
    assert_eq!(
        changed("my friend in Tokyo", Case::Sentence),
        "My friend in Tokyo"
    );
    assert_eq!(
        changed("and i said i'd go", Case::Sentence),
        "And I said I'd go"
    );
    assert_eq!(
        changed(r#"{\an8}"wait," he said"#, Case::Sentence),
        r#"{\an8}"Wait," he said"#
    );
}

// parity: TextCommands.FullWidthMatchesTheBundledDemoByteForByte
#[test]
fn full_width_matches_the_bundled_demo_byte_for_byte() {
    let path = repo_root().join("tests/fixtures/au20/fullwidth-golden.tsv");
    let content = fs::read_to_string(&path).unwrap();
    let mut rows = 0;
    for row in content.lines() {
        let (input, expected) = row.split_once('\t').unwrap();
        assert_eq!(
            change_width(input.as_bytes(), Width::Full),
            expected.as_bytes(),
            "{row}"
        );
        rows += 1;
    }
    assert_eq!(rows, 8);
}

// parity: TextCommands.FullWidthKeepsBreaksAndDrawingsUnlikeTheDemo
#[test]
fn full_width_keeps_breaks_and_drawings_unlike_the_demo() {
    assert_eq!(
        String::from_utf8(change_width(br"a\Nb\hc\nd", Width::Full)).unwrap(),
        r"ａ\Nｂ\hｃ\nｄ"
    );
    assert_eq!(
        String::from_utf8(change_width(br"{\p1}m 0 0 l 1 1{\p0}x", Width::Full)).unwrap(),
        r"{\p1}m 0 0 l 1 1{\p0}ｘ"
    );
}

// parity: TextCommands.HalfWidthNeverMakesTagsOrEscapes
#[test]
fn half_width_never_makes_tags_or_escapes() {
    assert_eq!(
        String::from_utf8(change_width(
            "Ｈｅｌｌｏ　ｗｏｒｌｄ！ ｛＼Ｎ｝".as_bytes(),
            Width::Half
        ))
        .unwrap(),
        "Hello world! ｛＼N｝"
    );
    let full = change_width(b"Plain (text) 42!", Width::Full);
    assert_eq!(change_width(&full, Width::Half), b"Plain (text) 42!");
}

// parity: TextCommands.SwapAlternativesIsFluxDialogSwapper
#[test]
fn swap_alternatives_is_flux_dialog_swapper() {
    assert_eq!(swap_alternatives(b"Tanaka{*}-san{*}"), b"Tanaka{**-san}");
    assert_eq!(swap_alternatives(b"Tanaka{**-san}"), b"Tanaka{*}-san{*}");
    assert_eq!(
        swap_alternatives(b"{*}Big brother{*Onii-chan}!"),
        b"{*}Onii-chan{*Big brother}!"
    );
    assert_eq!(
        swap_alternatives(b"{*}Onii-chan{*Big brother}!"),
        b"{*}Big brother{*Onii-chan}!"
    );
    assert_eq!(swap_alternatives(br"{\b1}x{*note}"), br"{\b1}x{*note}");
}

// parity: TextCommands.RemoveBreaksLeavesOneSpace
#[test]
fn remove_breaks_leaves_one_space() {
    let s = ascii_services();
    assert_eq!(remove_breaks(br"one two\Nthree", &s), b"one two three");
    assert_eq!(remove_breaks(br"one \N three\Nfour", &s), b"one three four");
    assert_eq!(
        remove_breaks(br"one {\i1}\N{\i0}two", &s),
        br"one {\i1}{\i0}two"
    );
    assert_eq!(
        remove_breaks(br"one{\i1}\N{\i0}two", &s),
        br"one{\i1} {\i0}two"
    );
}

// parity: TextCommands.MoveBreakStepsOneWordAndTagsGoWithTheWord
#[test]
fn move_break_steps_one_word_and_tags_go_with_the_word() {
    let s = ascii_services();
    assert_eq!(
        move_break(b"one two three four", Direction::Right, &s),
        br"one\Ntwo three four"
    );
    assert_eq!(
        move_break(b"one two three four", Direction::Left, &s),
        br"one two three\Nfour"
    );
    assert_eq!(
        move_break(br"one two\Nthree four", Direction::Right, &s),
        br"one two three\Nfour"
    );
    assert_eq!(
        move_break(br"one two\Nthree four", Direction::Left, &s),
        br"one\Ntwo three four"
    );
    assert_eq!(
        move_break(br"one two three\Nfour", Direction::Right, &s),
        b"one two three four"
    );
    assert_eq!(
        move_break(br"one {\i1}two\Nthree", Direction::Left, &s),
        br"one\N{\i1}two three"
    );
    assert_eq!(move_break(b"single", Direction::Right, &s), b"single");
}

// parity: TextCommands.BalancedBreakEvensTheHalvesAndPrefersPunctuationNearby
#[test]
fn balanced_break_evens_the_halves_and_prefers_punctuation_nearby() {
    let s = ascii_services();
    assert_eq!(
        balanced_break(b"aaa bbb ccc ddd", &s, shown_length),
        br"aaa bbb\Nccc ddd"
    );
    assert_eq!(
        balanced_break(b"it was late, so all went home", &s, shown_length),
        br"it was late,\Nso all went home"
    );
    assert_eq!(
        balanced_break(
            b"we went there, and then we came back home",
            &s,
            shown_length
        ),
        br"we went there, and\Nthen we came back home"
    );
    assert_eq!(
        balanced_break(br"aaa\Nbbb ccc ddd", &s, shown_length),
        br"aaa bbb\Nccc ddd"
    );
    assert_eq!(
        balanced_break(br"{\an8}aaa {\b1}bbb ccc ddd", &s, shown_length),
        br"{\an8}aaa {\b1}bbb\Nccc ddd"
    );
    assert_eq!(balanced_break(b"word", &s, shown_length), b"word");
}

// parity: TextCommands.WrapStyle2GoesInTheStartBlock
#[test]
fn wrap_style_2_goes_in_the_start_block() {
    assert!(!has_wrap_style2(b"text"));
    assert!(has_wrap_style2(br"{\b1\q2}text"));
    assert!(!has_wrap_style2(br"a{\q2}text"));
    assert!(!has_wrap_style2(br"{\q22}text"));
    assert_eq!(set_wrap_style2(b"text", true), br"{\q2}text");
    assert_eq!(set_wrap_style2(br"{\b1}text", true), br"{\q2\b1}text");
    assert_eq!(set_wrap_style2(br"{\q1\b1}text", true), br"{\q2\b1}text");
    assert_eq!(set_wrap_style2(br"{\q2}text", false), b"text");
    assert_eq!(set_wrap_style2(br"{\b1\q2}text", false), br"{\b1}text");
}

// parity: TextCommands.RunEditsTheSelectionAsOneStep
#[test]
fn run_edits_the_selection_as_one_step() {
    let mut s = load_session(K_SCRIPT);
    select_first_two(&mut s);
    let mut widths = CharacterWidths;
    run(
        &mut s,
        TextCommand::Uppercase,
        &ascii_services(),
        &mut widths,
        None,
    )
    .unwrap();
    assert_eq!(
        texts_of(&s),
        vec!["HELLO WORLD", "TANAKA{*}-SAN{*}", "untouched"]
    );
    assert!(s.undo());
    assert_eq!(
        texts_of(&s),
        vec!["hello world", "Tanaka{*}-san{*}", "untouched"]
    );
}

// parity: TextCommands.SwapTogglesTheCommentOfStarredEffects
#[test]
fn swap_toggles_the_comment_of_starred_effects() {
    let mut s = load_session(K_SCRIPT);
    select_first_two(&mut s);
    let mut widths = CharacterWidths;
    run(
        &mut s,
        TextCommand::SwapAlternatives,
        &ascii_services(),
        &mut widths,
        None,
    )
    .unwrap();
    let lines: Vec<_> = s.document().lines().collect();
    assert_eq!(lines[1].text, b"Tanaka{**-san}");
    assert!(lines[1].comment);
    assert!(!lines[0].comment);
}

// parity: TextCommands.WrapToggleSetsAllThenClearsAll
#[test]
fn wrap_toggle_sets_all_then_clears_all() {
    let mut s = load_session(K_SCRIPT);
    select_first_two(&mut s);
    let mut widths = CharacterWidths;
    assert!(!selection_wraps_at_breaks_only(&s, None));
    run(
        &mut s,
        TextCommand::ToggleWrapStyle2,
        &ascii_services(),
        &mut widths,
        None,
    )
    .unwrap();
    assert!(selection_wraps_at_breaks_only(&s, None));
    assert_eq!(texts_of(&s)[0], r"{\q2}hello world");
    run(
        &mut s,
        TextCommand::ToggleWrapStyle2,
        &ascii_services(),
        &mut widths,
        None,
    )
    .unwrap();
    assert_eq!(texts_of(&s)[0], "hello world");
}

// parity: TextCommands.BalancedBreakMeasuresWithTheLineStyle
#[test]
fn balanced_break_measures_with_the_line_style() {
    let mut s = load_session(K_SCRIPT);
    select_first_two(&mut s);
    let mut widths = CharacterWidths;
    run(
        &mut s,
        TextCommand::InsertBalancedBreak,
        &ascii_services(),
        &mut widths,
        None,
    )
    .unwrap();
    assert_eq!(texts_of(&s)[0], r"hello\Nworld");
}

// parity: TextCommands.NothingSelectedIsRefused
#[test]
fn nothing_selected_is_refused() {
    let mut s = load_session(K_SCRIPT);
    s.set_selection(Selection::default());
    let mut widths = CharacterWidths;
    assert!(
        run(
            &mut s,
            TextCommand::Lowercase,
            &ascii_services(),
            &mut widths,
            None
        )
        .is_err()
    );
}

fn changed_lines_session() -> DocumentSession {
    load_session(
        "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,b\n\
         Comment: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,c\n",
    )
}

// parity: ChangedLinesTest.DeleteTextEmptiesTheShownSelectedLinesInOneStep
#[test]
fn delete_text_empties_the_shown_selected_lines_in_one_step() {
    let mut session = changed_lines_session();
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    let rev = session.revision();
    session
        .run(Command {
            name: b"Edit".to_vec(),
            expected_revision: rev,
            touches: BTreeSet::from([b]),
            keep_groups: true,
            apply: move |d: &mut SubtitleDocument| {
                let mut next = (**d.line(b).unwrap()).clone();
                next.translation = b"tb".to_vec();
                next.edited = true;
                d.replace_line(SharedLine::new(next))
            },
        })
        .unwrap();
    session.set_selection(Selection {
        active: Some(a),
        selected: BTreeSet::from([a, b, c]),
        anchor: Some(a),
        extent: None,
    });
    let steps = session.history_size();
    let shown = |id: LineId| id != c;
    delete_text(&mut session, Some(&shown)).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Deleting text"
    );
    assert_eq!(session.document().line(a).unwrap().text, b"");
    assert_eq!(session.document().line(b).unwrap().text, b"");
    assert_eq!(session.document().line(b).unwrap().translation, b"tb");
    assert_eq!(session.document().line(c).unwrap().text, b"c");
    assert_eq!(
        states_of(&session),
        vec![
            ChangeState::Modified,
            ChangeState::Modified,
            ChangeState::Unchanged
        ]
    );
    delete_text(&mut session, Some(&shown)).unwrap();
    assert_eq!(session.history_size(), steps + 2);
    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(session.document().line(a).unwrap().text, b"a");
    assert_eq!(session.document().line(b).unwrap().text, b"b");
    assert_eq!(
        states_of(&session),
        vec![
            ChangeState::Unchanged,
            ChangeState::Unchanged,
            ChangeState::Unchanged
        ]
    );
}

// parity: ChangedLinesTest.DeleteTextNeedsAShownSelectedLine
#[test]
fn delete_text_needs_a_shown_selected_line() {
    let mut session = changed_lines_session();
    let c = LineId(3);
    session.set_selection(Selection {
        active: Some(c),
        selected: BTreeSet::from([c]),
        anchor: Some(c),
        extent: None,
    });
    let steps = session.history_size();
    let shown = |id: LineId| id != c;
    assert!(delete_text(&mut session, Some(&shown)).is_err());
    assert_eq!(session.history_size(), steps);
    assert_eq!(session.document().line(c).unwrap().text, b"c");
}

// parity: DeleteTextKeepTags.KeepsOverrideAndCommentBlocksAndDrawingsInOneStep
#[test]
fn keeps_override_and_comment_blocks_and_drawings_in_one_step() {
    let mut tagged = load_session(
        "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}Bold{\\i1} and{note} more\\Nnext{\\fs20}\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,just text\\h\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\p1}m 0 0 l 10 10{\\p0}gone\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,keep {\\an8}\n",
    );
    let (first, plain, drawing, hidden) = (LineId(1), LineId(2), LineId(3), LineId(4));
    tagged.set_selection(Selection {
        active: Some(first),
        selected: BTreeSet::from([first, plain, drawing, hidden]),
        anchor: Some(first),
        extent: None,
    });
    let steps = tagged.history_size();
    let shown = |id: LineId| id != hidden;
    delete_text_keep_tags(&mut tagged, Some(&shown)).unwrap();
    assert_eq!(tagged.history_size(), steps + 1);
    assert_eq!(
        tagged.history_steps().last().unwrap().name,
        b"Deleting text, keeping tags"
    );
    assert_eq!(
        texts_of(&tagged),
        vec![
            "{\\b1}{\\i1}{note}{\\fs20}",
            "",
            "{\\p1}m 0 0 l 10 10{\\p0}",
            "keep {\\an8}",
        ]
    );
    assert!(tagged.undo());
    assert_eq!(
        texts_of(&tagged)[0],
        "{\\b1}Bold{\\i1} and{note} more\\Nnext{\\fs20}"
    );
    assert_eq!(texts_of(&tagged)[2], "{\\p1}m 0 0 l 10 10{\\p0}gone");
}

// parity: DeleteTextKeepTags.AnUnclosedBraceIsTextAndNeedsAShownSelectedLine
#[test]
fn an_unclosed_brace_is_text_and_needs_a_shown_selected_line() {
    let mut broken =
        load_session("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}a{b\n");
    let only = LineId(1);
    let none_shown = |_: LineId| false;
    assert!(delete_text_keep_tags(&mut broken, Some(&none_shown)).is_err());
    broken.set_selection(Selection {
        active: Some(only),
        selected: BTreeSet::from([only]),
        anchor: Some(only),
        extent: None,
    });
    delete_text_keep_tags(&mut broken, None).unwrap();
    assert_eq!(broken.document().lines().next().unwrap().text, b"{\\b1}");
}

// parity: ChangedLinesTest.SwappingMarksBothLines
#[test]
fn swapping_marks_both_lines() {
    let mut session = changed_lines_session();
    let (a, c) = (LineId(1), LineId(3));
    let rev = session.revision();
    let cv = session.next_change_version();
    session
        .run(Command {
            name: b"Edit".to_vec(),
            expected_revision: rev,
            touches: BTreeSet::from([c]),
            keep_groups: true,
            apply: move |d: &mut SubtitleDocument| {
                let mut next = (**d.line(c).unwrap()).clone();
                next.text = b"C".to_vec();
                next.edited = true;
                next.change_version = cv;
                d.replace_line(SharedLine::new(next))
            },
        })
        .unwrap();
    let content = session.content_id();
    session.mark_saved(content);
    session.set_selection(Selection {
        active: Some(a),
        selected: BTreeSet::from([a, c]),
        anchor: Some(a),
        extent: None,
    });
    swap_lines(&mut session).unwrap();
    assert_eq!(session.document().lines().next().unwrap().id, c);
    assert_eq!(
        states_of(&session),
        vec![
            ChangeState::Modified,
            ChangeState::Unchanged,
            ChangeState::Modified
        ]
    );
    assert!(session.undo());
    assert_eq!(
        states_of(&session),
        vec![
            ChangeState::Unchanged,
            ChangeState::Unchanged,
            ChangeState::Saved
        ]
    );
}

// parity: ChangedLinesSort.SortingMarksOnlyTheLinesThatLandOnAnotherRow
#[test]
fn sorting_marks_only_the_lines_that_land_on_another_row() {
    let session_of = |starts: &[&str]| {
        let mut text = String::from("[Events]\n");
        for (i, start) in starts.iter().enumerate() {
            let name = (b'p' + i as u8) as char;
            text.push_str(&format!(
                "Dialogue: 0,{start},0:00:09.00,Default,,0,0,0,,{name}\n"
            ));
        }
        load_session(&text)
    };
    let order = |s: &DocumentSession| -> String {
        s.document()
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect::<Vec<_>>()
            .join("")
    };
    let mut all = session_of(&["0:00:03.00", "0:00:01.00", "0:00:05.00"]);
    sort_lines(&mut all, SortKey::Start, false, None).unwrap();
    assert_eq!(order(&all), "qpr");
    assert_eq!(
        states_of(&all),
        vec![
            ChangeState::Modified,
            ChangeState::Modified,
            ChangeState::Unchanged
        ]
    );

    let mut some = session_of(&["0:00:04.00", "0:00:03.00", "0:00:02.00", "0:00:01.00"]);
    let ids: Vec<LineId> = some.document().lines().map(|l| l.id).collect();
    some.set_selection(Selection {
        active: Some(ids[0]),
        selected: BTreeSet::from([ids[0], ids[2], ids[3]]),
        anchor: Some(ids[0]),
        extent: None,
    });
    sort_lines(&mut some, SortKey::Start, true, None).unwrap();
    assert_eq!(order(&some), "sqrp");
    assert_eq!(
        states_of(&some),
        vec![
            ChangeState::Modified,
            ChangeState::Unchanged,
            ChangeState::Unchanged,
            ChangeState::Modified
        ]
    );
}
