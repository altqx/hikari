mod common;

use std::collections::BTreeSet;

use common::TestRegexEngine;
use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{DocumentTime, Line, LineId, SharedLine, SubtitleFormat, TimeField};
use hikari_tools::{
    SelectAction, SelectField, SelectLinesSettings, SelectMatch, SelectMode, add_recent_selection,
    select_lines, select_lines_from_options, select_lines_options, styles_pattern,
};

const K_HEADER: &str =
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

const K_LINES: &str = "\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,Anna,0,0,0,,Hello World\n\
Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,hello sign\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,Bob,0,0,0,fx,third\n\
Dialogue: 0,0:00:07.00,0:00:08.00,Sign,,0,0,0,,\n";

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn make_session() -> DocumentSession {
    DocumentSession::new(load_doc(&format!("{K_HEADER}{K_LINES}")), false)
}

fn row_id(session: &DocumentSession, i: usize) -> LineId {
    session.document().lines().nth(i).unwrap().id
}

fn selected_rows(session: &DocumentSession) -> BTreeSet<usize> {
    session
        .document()
        .lines()
        .enumerate()
        .filter(|(_, l)| session.selection().selected.contains(&l.id))
        .map(|(i, _)| i)
        .collect()
}

fn active_row(session: &DocumentSession) -> usize {
    session
        .document()
        .lines()
        .position(|l| session.selection().active == Some(l.id))
        .unwrap_or(99)
}

fn select_rows(session: &mut DocumentSession, rows: &[usize], active: usize) {
    let ids: BTreeSet<LineId> = rows.iter().map(|&r| row_id(session, r)).collect();
    let act = row_id(session, active);
    session.set_selection(Selection {
        active: Some(act),
        selected: ids,
        anchor: Some(act),
        extent: None,
    });
}

fn texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn find_settings(text: &str, field: SelectField) -> SelectLinesSettings {
    SelectLinesSettings {
        find: text.as_bytes().to_vec(),
        field,
        ..SelectLinesSettings::default()
    }
}

fn run_select(
    session: &mut DocumentSession,
    s: &SelectLinesSettings,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> usize {
    select_lines(session, s, &TestRegexEngine, visible, None)
        .unwrap()
        .count
}

// parity: Select.TextIgnoresCaseUnlessAskedAndCountsDialoguesOnly
#[test]
fn text_ignores_case_unless_asked_and_counts_dialogues_only() {
    let mut session = make_session();
    select_rows(&mut session, &[3], 3);
    assert_eq!(
        run_select(
            &mut session,
            &find_settings("HELLO", SelectField::Text),
            None
        ),
        1
    );
    assert_eq!(selected_rows(&session), BTreeSet::from([0]));
    assert_eq!(active_row(&session), 0);

    let mut s = find_settings("hello", SelectField::Text);
    s.comments = true;
    assert_eq!(run_select(&mut session, &s, None), 2);
    s.match_case = true;
    s.find = b"Hello".to_vec();
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(session.history_size(), 1);
}

// parity: Select.EmptySearchFindsOnlyEmptyFieldsAndWithoutInverts
#[test]
fn empty_search_finds_only_empty_fields_and_without_inverts() {
    let mut session = make_session();
    let mut s = find_settings("", SelectField::Text);
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(selected_rows(&session), BTreeSet::from([3]));
    s.field = SelectField::Actor;
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(selected_rows(&session), BTreeSet::from([3]));
    s = find_settings("o", SelectField::Actor);
    s.with = false;
    assert_eq!(run_select(&mut session, &s, None), 2);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 3]));
}

// parity: Select.FieldsStyleEffectAndTimes
#[test]
fn fields_style_effect_and_times() {
    let mut session = make_session();
    assert_eq!(
        run_select(
            &mut session,
            &find_settings("Sign", SelectField::Style),
            None
        ),
        1
    );
    assert_eq!(selected_rows(&session), BTreeSet::from([3]));
    assert_eq!(
        run_select(
            &mut session,
            &find_settings("fx", SelectField::Effect),
            None
        ),
        1
    );
    assert_eq!(selected_rows(&session), BTreeSet::from([2]));
    assert_eq!(
        run_select(
            &mut session,
            &find_settings("0:00:05.00", SelectField::Start),
            None
        ),
        1
    );
    assert_eq!(selected_rows(&session), BTreeSet::from([2]));
    assert_eq!(
        run_select(&mut session, &find_settings("08.", SelectField::End), None),
        1
    );
    assert_eq!(selected_rows(&session), BTreeSet::from([3]));
}

// parity: Select.RegularExpressionsAndAnInvalidOne
#[test]
fn regular_expressions_and_an_invalid_one() {
    let mut session = make_session();
    let mut s = find_settings("^h.*d$", SelectField::Text);
    s.match_kind = SelectMatch::Regex;
    assert_eq!(run_select(&mut session, &s, None), 1);
    s.match_case = true;
    assert_eq!(run_select(&mut session, &s, None), 0);

    select_rows(&mut session, &[0, 2], 2);
    s.find = b"(".to_vec();
    let invalid = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    let (expr, msg) = invalid.invalid_expression.unwrap();
    assert_eq!(invalid.count, 0);
    assert_eq!(expr, "(");
    assert!(!msg.is_empty());
    assert!(selected_rows(&session).is_empty());
    assert_eq!(active_row(&session), 2);

    select_rows(&mut session, &[0, 2], 2);
    s.mode = SelectMode::AddToSelection;
    assert_eq!(run_select(&mut session, &s, None), 0);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));
}

// parity: Select.RegexMatchErrorsCountAsNoMatchAndAreReported
#[test]
fn regex_match_errors_count_as_no_match_and_are_reported() {
    let line = format!(
        "{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{}b\n",
        "a".repeat(40)
    );
    let mut long_line = DocumentSession::new(load_doc(&line), false);
    let mut s = find_settings("(a+)+$", SelectField::Text);
    s.match_kind = SelectMatch::Regex;
    let r = select_lines(&mut long_line, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.count, 0);
    assert_eq!(r.match_errors.len(), 1);
    assert!(!r.match_errors[0].is_empty());
    assert!(r.invalid_expression.is_none());
}

// parity: Select.AddAndDeselectCount
#[test]
fn add_and_deselect_count() {
    let mut session = make_session();
    select_rows(&mut session, &[2], 2);
    let mut s = find_settings("Default", SelectField::Style);
    s.mode = SelectMode::AddToSelection;
    assert_eq!(run_select(&mut session, &s, None), 2);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));

    select_rows(&mut session, &[0, 3], 3);
    s.mode = SelectMode::Deselect;
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(selected_rows(&session), BTreeSet::from([3]));
    assert_eq!(active_row(&session), 3);
}

// parity: Select.IntersectKeepsSelectedMatchesAndCountsTheRest
#[test]
fn intersect_keeps_selected_matches_and_counts_the_rest() {
    let mut session = make_session();
    select_rows(&mut session, &[0, 1, 2, 3], 3);
    let mut s = find_settings("Default", SelectField::Style);
    s.mode = SelectMode::Intersect;
    assert_eq!(run_select(&mut session, &s, None), 2);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));
    assert_eq!(active_row(&session), 0);

    s = find_settings("hello", SelectField::Text);
    s.mode = SelectMode::Intersect;
    s.comments = true;
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(selected_rows(&session), BTreeSet::from([0]));

    select_rows(&mut session, &[0, 1], 0);
    s.comments = false;
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(selected_rows(&session), BTreeSet::from([0]));

    select_rows(&mut session, &[0, 2], 2);
    s.find = b"(".to_vec();
    s.match_kind = SelectMatch::Regex;
    let invalid = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    assert!(invalid.invalid_expression.is_some());
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));
}

// parity: Select.ExactComparesTheWholeField
#[test]
fn exact_compares_the_whole_field() {
    let mut session = make_session();
    let mut s = find_settings("hello world", SelectField::Text);
    s.match_kind = SelectMatch::Exact;
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(selected_rows(&session), BTreeSet::from([0]));
    s.find = b"hello".to_vec();
    s.comments = true;
    assert_eq!(run_select(&mut session, &s, None), 0);
    s.find = b"Hello World".to_vec();
    s.match_case = true;
    assert_eq!(run_select(&mut session, &s, None), 1);
    s.find = b"hello world".to_vec();
    assert_eq!(run_select(&mut session, &s, None), 0);
    s = find_settings("sign", SelectField::Style);
    s.match_kind = SelectMatch::Exact;
    s.with = false;
    assert_eq!(run_select(&mut session, &s, None), 2);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));
}

// parity: Select.HiddenLinesAreSkippedUnlessFilteringIsIgnored
#[test]
fn hidden_lines_are_skipped_unless_filtering_is_ignored() {
    let mut session = make_session();
    let hidden = row_id(&session, 0);
    let vis = move |id: LineId| id != hidden;
    assert_eq!(
        run_select(
            &mut session,
            &find_settings("Default", SelectField::Style),
            Some(&vis)
        ),
        1
    );
    assert_eq!(selected_rows(&session), BTreeSet::from([2]));
    assert_eq!(
        run_select(
            &mut session,
            &find_settings("Default", SelectField::Style),
            None
        ),
        2
    );
}

// parity: Select.CopyAndCutWriteTheRawLines
#[test]
fn copy_and_cut_write_the_raw_lines() {
    let mut session = make_session();
    let mut s = find_settings("Default", SelectField::Style);
    s.action = SelectAction::Copy;
    let r = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.count, 2);
    let expected = b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,Anna,0,0,0,,Hello World\r\n\
                     Dialogue: 0,0:00:05.00,0:00:06.00,Default,Bob,0,0,0,fx,third\r\n"
        .to_vec();
    assert_eq!(r.clipboard.as_deref(), Some(expected.as_slice()));
    assert_eq!(session.history_size(), 1);

    s.action = SelectAction::Cut;
    let r = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.clipboard.as_deref(), Some(expected.as_slice()));
    assert_eq!(texts(&session), vec!["hello sign", ""]);
    assert!(selected_rows(&session).is_empty());
    assert_eq!(active_row(&session), 0);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Selecting lines"
    );
    assert!(session.undo());
    assert_eq!(texts(&session).len(), 4);
}

// parity: Select.CopyWithNothingSelectedClearsTheClipboard
#[test]
fn copy_with_nothing_selected_clears_the_clipboard() {
    let mut session = make_session();
    let mut s = find_settings("nothing", SelectField::Text);
    s.action = SelectAction::Copy;
    let r = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.count, 0);
    assert_eq!(r.clipboard, Some(Vec::new()));
}

// parity: Select.MoveToBeginningAndEndKeepLineIds
#[test]
fn move_to_beginning_and_end_keep_line_ids() {
    let mut session = make_session();
    let third = row_id(&session, 2);
    let first = row_id(&session, 0);
    let mut s = find_settings("Default", SelectField::Style);
    s.action = SelectAction::MoveToEnd;
    assert_eq!(run_select(&mut session, &s, None), 2);
    assert_eq!(
        texts(&session),
        vec!["hello sign", "", "Hello World", "third"]
    );
    assert_eq!(row_id(&session, 2), first);
    assert_eq!(row_id(&session, 3), third);
    assert_eq!(selected_rows(&session), BTreeSet::from([2, 3]));
    assert_eq!(active_row(&session), 2);

    s.action = SelectAction::MoveToBeginning;
    s.find = b"Sign".to_vec();
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(
        texts(&session),
        vec!["", "hello sign", "Hello World", "third"]
    );
    assert_eq!(session.history_size(), 3);
}

// parity: Select.MoveTakesHiddenSelectedLinesToo
#[test]
fn move_takes_hidden_selected_lines_too() {
    let mut session = make_session();
    let hidden = row_id(&session, 3);
    let vis = move |id: LineId| id != hidden;
    select_rows(&mut session, &[3], 0);
    let mut s = find_settings("third", SelectField::Text);
    s.mode = SelectMode::AddToSelection;
    s.action = SelectAction::MoveToBeginning;
    assert_eq!(run_select(&mut session, &s, Some(&vis)), 1);
    assert_eq!(
        texts(&session),
        vec!["third", "", "Hello World", "hello sign"]
    );
    assert_eq!(row_id(&session, 1), hidden);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 1]));
}

// parity: Select.SetAsCommentAndDelete
#[test]
fn set_as_comment_and_delete() {
    let mut session = make_session();
    let mut s = find_settings("Default", SelectField::Style);
    s.action = SelectAction::SetAsComment;
    assert_eq!(run_select(&mut session, &s, None), 2);
    assert!(session.document().lines().next().unwrap().comment);
    assert!(session.document().lines().nth(2).unwrap().comment);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));

    s = find_settings("", SelectField::Text);
    s.with = false;
    s.dialogues = true;
    s.comments = true;
    s.action = SelectAction::Delete;
    assert_eq!(run_select(&mut session, &s, None), 3);
    assert_eq!(texts(&session), vec![""]);

    s = find_settings("", SelectField::Text);
    s.action = SelectAction::Delete;
    assert_eq!(run_select(&mut session, &s, None), 1);
    assert_eq!(session.document().lines().count(), 1);
    assert_eq!(
        session
            .document()
            .lines()
            .next()
            .unwrap()
            .end
            .value
            .microseconds(),
        5_000_000
    );
}

// parity: Select.AnActionOnAnEarlierSelectionIsOneStepEvenWithoutMatches
#[test]
fn an_action_on_an_earlier_selection_is_one_step_even_without_matches() {
    let mut session = make_session();
    select_rows(&mut session, &[2], 2);
    let mut s = find_settings("nothing", SelectField::Text);
    s.mode = SelectMode::AddToSelection;
    s.action = SelectAction::Delete;
    assert_eq!(run_select(&mut session, &s, None), 0);
    assert_eq!(texts(&session).len(), 3);
    assert_eq!(session.history_size(), 2);
}

// parity: Select.TranslationModeSearchesTheTranslation
#[test]
fn translation_mode_searches_the_translation() {
    let script = format!(
        "[Script Info]\nTLMode: Yes\nTLMode Style: TLmode\n\n{K_HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,original\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated\n"
    );
    let mut tl = DocumentSession::new(load_doc(&script), false);
    assert_eq!(tl.document().lines().count(), 1);
    let r = select_lines(
        &mut tl,
        &find_settings("translated", SelectField::Text),
        &TestRegexEngine,
        None,
        None,
    )
    .unwrap();
    assert_eq!(r.count, 1);
    let r = select_lines(
        &mut tl,
        &find_settings("original", SelectField::Text),
        &TestRegexEngine,
        None,
        None,
    )
    .unwrap();
    assert_eq!(r.count, 0);
}

// parity: Select.SrtTimesAndCopyWithoutCueNumbers
#[test]
fn srt_times_and_copy_without_cue_numbers() {
    let mut doc = load_doc(K_HEADER);
    doc.set_format(SubtitleFormat::Srt);
    for (start, end, text) in [(1500_i64, 2000_i64, "first"), (3000, 4000, "second")] {
        let line = Line {
            start: TimeField {
                lexeme: Vec::new(),
                value: DocumentTime::from_milliseconds(start).unwrap(),
            },
            end: TimeField {
                lexeme: Vec::new(),
                value: DocumentTime::from_milliseconds(end).unwrap(),
            },
            text: text.as_bytes().to_vec(),
            ..Line::default()
        };
        doc.append_line(&SharedLine::new(line)).unwrap();
    }
    let mut srt = DocumentSession::new(doc, false);
    let mut s = find_settings("01,5", SelectField::Start);
    s.action = SelectAction::Copy;
    let r = select_lines(&mut srt, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.count, 1);
    assert_eq!(
        r.clipboard.as_deref(),
        Some(&b"00:00:01,500 --> 00:00:02,000\r\nfirst\r\n\r\n"[..])
    );
}

// parity: SelectLinesOptions.LegacyBits
#[test]
fn select_lines_options_legacy_bits() {
    assert_eq!(
        select_lines_options(&SelectLinesSettings::default()),
        1 | 16 | 1024 | 4096 | 32768
    );
    let s = SelectLinesSettings {
        with: false,
        match_case: true,
        match_kind: SelectMatch::Regex,
        field: SelectField::End,
        dialogues: false,
        comments: true,
        mode: SelectMode::Deselect,
        action: SelectAction::Delete,
        ..SelectLinesSettings::default()
    };
    let bits = select_lines_options(&s);
    assert_eq!(bits, 2 | 4 | 8 | 512 | 2048 | (1 << 14) | (1 << 21));
    let back = select_lines_from_options(bits);
    assert_eq!(select_lines_options(&back), bits);
    assert_eq!(
        select_lines_options(&select_lines_from_options(0)),
        select_lines_options(&SelectLinesSettings::default())
    );
    assert_eq!(select_lines_from_options(32 | 64).field, SelectField::Style);
    assert_eq!(select_lines_from_options(8).match_kind, SelectMatch::Regex);
    assert_eq!(
        select_lines_from_options(1 | 16).match_kind,
        SelectMatch::Contains
    );
}

// parity: SelectLinesOptions.ExactAndIntersectBits
#[test]
fn select_lines_options_exact_and_intersect_bits() {
    let s = SelectLinesSettings {
        match_kind: SelectMatch::Exact,
        mode: SelectMode::Intersect,
        ..SelectLinesSettings::default()
    };
    let bits = select_lines_options(&s);
    assert_eq!(bits, 1 | 16 | 1024 | (1 << 23) | (1 << 24) | 32768);
    let back = select_lines_from_options(bits);
    assert_eq!(back.match_kind, SelectMatch::Exact);
    assert_eq!(back.mode, SelectMode::Intersect);
    assert_eq!(select_lines_options(&back), bits);
}

// parity: SelectLinesOptions.RecentListAndStylesPattern
#[test]
fn recent_list_and_styles_pattern() {
    let mut recent: Vec<Vec<u8>> = (0..20_u8).map(|i| vec![b'a' + i]).collect();
    recent = add_recent_selection(recent, b"new");
    assert_eq!(recent.len(), 21);
    assert_eq!(recent[0], b"new");
    recent = add_recent_selection(recent, b"c");
    assert_eq!(recent.len(), 21);
    assert_eq!(recent[0], b"c");
    assert_eq!(recent[1], b"new");
    recent = add_recent_selection(recent, b"other");
    assert_eq!(recent.len(), 20);
    assert_eq!(recent[0], b"other");
    assert_eq!(
        add_recent_selection(vec![b"x".to_vec(), b"x".to_vec()], b"x"),
        vec![b"x".to_vec(), b"x".to_vec()]
    );
    assert_eq!(
        styles_pattern(&[
            b"Default".to_vec(),
            b"Sign (top).1".to_vec(),
            b"a|b?".to_vec(),
        ]),
        b"^Default|Sign \\(top\\)\\.1|a\\|b?$"
    );
}

// parity: SelectOverlaps.LinesStartingWhileAnEarlierDialogueIsOn
#[test]
fn lines_starting_while_an_earlier_dialogue_is_on() {
    let script = format!(
        "{K_HEADER}\
         Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n\
         Comment: 0,0:00:05.50,0:00:07.00,Default,,0,0,0,,d\n\
         Dialogue: 0,0:00:05.50,0:00:06.50,Default,,0,0,0,,e\n\
         Dialogue: 0,0:00:00.50,0:00:00.80,Default,,0,0,0,,f\n"
    );
    let mut session = DocumentSession::new(load_doc(&script), false);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let mut s = SelectLinesSettings {
        field: SelectField::Overlaps,
        find: b"ignored".to_vec(),
        ..SelectLinesSettings::default()
    };
    let r = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.count, 3);
    assert_eq!(
        session.selection().selected,
        BTreeSet::from([ids[1], ids[4], ids[5]])
    );
    s.with = false;
    s.comments = true;
    select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(
        session.selection().selected,
        BTreeSet::from([ids[0], ids[2], ids[3]])
    );
    assert_eq!(
        select_lines_from_options(select_lines_options(&s)).field,
        SelectField::Overlaps
    );
}

// parity: ChangedLinesTest.SelectLinesMovesMarkTheMovedLines
#[test]
fn select_lines_moves_mark_the_moved_lines() {
    let script = format!(
        "{K_HEADER}\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,c\n"
    );
    let mut session = DocumentSession::new(load_doc(&script), false);
    let a = row_id(&session, 0);
    let b = row_id(&session, 1);
    let states = |s: &DocumentSession| -> Vec<u8> {
        s.document()
            .lines()
            .map(|l| if l.change_version > 0 { 1 } else { 0 })
            .collect()
    };
    let mut mv = SelectLinesSettings {
        find: b"b".to_vec(),
        action: SelectAction::MoveToBeginning,
        ..SelectLinesSettings::default()
    };
    select_lines(&mut session, &mv, &TestRegexEngine, None, None).unwrap();
    assert_eq!(row_id(&session, 0), b);
    assert_eq!(states(&session), vec![1, 0, 0]);
    assert!(session.undo());
    mv.find = b"a".to_vec();
    select_lines(&mut session, &mv, &TestRegexEngine, None, None).unwrap();
    assert_eq!(row_id(&session, 0), a);
    assert_eq!(states(&session), vec![1, 0, 0]);
}
