use std::collections::BTreeSet;

use crate::common::{TestRegexEngine, load, select_rows, texts};
use hikari_document::DocumentSession;
use hikari_subtitle::LineId;
use hikari_tools::{
    SelectAction, SelectField, SelectLinesSettings, SelectMatch, SelectMode, preview_select_lines,
    select_lines, styles_pattern,
};

const K_HEADER: &str =
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

const K_LINES: &str = "\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,Anna,0,0,0,,Hello World\n\
Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,hello sign\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,Bob,0,0,0,fx,third\n\
Dialogue: 0,0:00:07.00,0:00:08.00,Sign,,0,0,0,,\n";

fn make_session() -> DocumentSession {
    DocumentSession::new(load(&format!("{K_HEADER}{K_LINES}")), false)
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
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));
    assert_eq!(active_row(&session), 2);

    select_rows(&mut session, &[0, 2], 2);
    s.mode = SelectMode::AddToSelection;
    assert_eq!(run_select(&mut session, &s, None), 0);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 2]));
}

#[test]
fn chosen_styles_match_only_their_whole_names() {
    let lines: String = ["Default", "Default-alt", "TopSign", "Sign", "What?", "Wha"]
        .iter()
        .map(|style| format!("Dialogue: 0,0:00:01.00,0:00:02.00,{style},,0,0,0,,x\n"))
        .collect();
    let mut session = DocumentSession::new(load(&format!("{K_HEADER}{lines}")), false);
    let chosen = ["Default", "Sign", "What?"].map(|name| name.as_bytes().to_vec());
    let mut s = find_settings("", SelectField::Style);
    s.find = styles_pattern(&chosen);
    s.match_kind = SelectMatch::Regex;
    run_select(&mut session, &s, None);
    assert_eq!(selected_rows(&session), BTreeSet::from([0, 3, 4]));
}

#[test]
fn regex_match_errors_count_as_no_match_and_are_reported() {
    let line = format!(
        "{K_HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{}b\n",
        "a".repeat(40)
    );
    let mut long_line = DocumentSession::new(load(&line), false);
    let mut s = find_settings("(a+)+$", SelectField::Text);
    s.match_kind = SelectMatch::Regex;
    let r = select_lines(&mut long_line, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.count, 0);
    assert_eq!(r.match_errors.len(), 1);
    assert!(!r.match_errors[0].is_empty());
    assert!(r.invalid_expression.is_none());
}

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

#[test]
fn copy_with_nothing_selected_clears_the_clipboard() {
    let mut session = make_session();
    let mut s = find_settings("nothing", SelectField::Text);
    s.action = SelectAction::Copy;
    let r = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
    assert_eq!(r.count, 0);
    assert_eq!(r.clipboard, Some(Vec::new()));
}

#[test]
fn the_preview_counts_what_the_action_then_takes() {
    for (mode, action, lines_left) in [
        (SelectMode::Select, SelectAction::Delete, 2),
        (SelectMode::AddToSelection, SelectAction::Delete, 1),
        (SelectMode::Deselect, SelectAction::Cut, 3),
        (SelectMode::Intersect, SelectAction::Delete, 3),
    ] {
        let mut session = make_session();
        select_rows(&mut session, &[0, 3], 0);
        let mut s = find_settings("Default", SelectField::Style);
        (s.mode, s.action) = (mode, action);
        let preview = preview_select_lines(&session, &s, &TestRegexEngine, None, None);
        assert_eq!(preview.found, 2);
        assert_eq!(session.history_size(), 1, "a preview changes nothing");
        assert_eq!(selected_rows(&session), BTreeSet::from([0, 3]));
        let done = select_lines(&mut session, &s, &TestRegexEngine, None, None).unwrap();
        assert_eq!(done.acted, preview.acted);
        assert_eq!(texts(&session).len(), lines_left, "{mode:?}");
        assert_eq!(preview.acted, 4 - lines_left, "{mode:?}");
    }
}
