use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use hikari_ass::load_ass;
use hikari_document::{
    Command, DocumentSession, DraftChange, DraftProblem, LineId, Selection, SubtitleDocument,
};
use hikari_editor_core::{
    EditorProblem, EditorTextRole, LineEditorState, MapRefusal, MarginSlot, StyleColour,
    TYPING_BURST_GAP_MS, TagButtonType, TagColour, TimeFieldRole, parse_style_colour, to_utf8,
    to_utf16,
};
use hikari_subtitle::LineVisibility;

fn sample_session() -> DocumentSession {
    let script = concat!(
        "[Script Info]\n",
        "ScriptType: v4.00+\n",
        "\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
        "Style: Top,Times,36,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n",
        "\n",
        "[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,Alice,0,0,0,,{\\i1}hello{\\i0} world\n",
        "Dialogue: 1,0:00:02.00,0:00:04.00,Top,Bob,5,5,5,karaoke,second line\n",
    );
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    );
    let first = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(first));
    session
}

#[test]
fn keystroke_updates_draft_syntax_and_measures_without_committing() {
    let mut session = sample_session();
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    assert!(editor.has_line());
    assert_eq!(editor.text(), "{\\i1}hello{\\i0} world");
    assert_eq!(editor.style(), "Default");
    assert_eq!(editor.actor(), "Alice");
    assert_eq!(editor.actors(), &["Alice", "Bob"]);
    assert_eq!(editor.effects(), &["karaoke"]);
    assert!(!editor.syntax_runs(EditorTextRole::Original).is_empty());

    let rev_before = session.revision();
    assert!(editor.text_edited(&mut session, "{\\i1}hello{\\i0} world!", 22));
    assert_eq!(session.revision(), rev_before);
    assert_eq!(editor.text(), "{\\i1}hello{\\i0} world!");
    assert_eq!(
        session.draft_text(),
        Some(b"{\\i1}hello{\\i0} world!".as_slice())
    );
    assert!(editor.changed_since_active());
    assert!(!editor.as_it_was_diffs(EditorTextRole::Original).is_empty());

    assert!(editor.commit(&mut session));
    assert_eq!(session.revision(), rev_before + 1);
    assert_eq!(editor.text(), "{\\i1}hello{\\i0} world!");
}

#[test]
fn typing_burst_folds_commits_within_one_second() {
    let mut session = sample_session();
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);
    let steps_before = session.history_size();

    let start = Instant::now();
    let gap = TYPING_BURST_GAP_MS;
    for (text, typed_ms, steps) in [("a", 0, 1), ("ab", gap, 1), ("abc", 2 * gap + 1, 2)] {
        editor.note_typed(start + Duration::from_millis(typed_ms));
        assert!(editor.text_edited(&mut session, text, text.len()));
        assert!(editor.commit_typing(&mut session));
        assert_eq!(session.history_size(), steps_before + steps, "{text}");
    }
}

#[test]
fn hidden_tags_mode_preserves_overrides_during_edits() {
    let mut session = sample_session();
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);
    editor.set_show_tags(false, &session);

    assert_eq!(editor.text(), "hello world");
    assert!(editor.text_edited(&mut session, "hello there", 11));
    assert_eq!(
        editor.raw_text(EditorTextRole::Original),
        "{\\i1}hello{\\i0} there"
    );
    assert_eq!(editor.text(), "hello there");

    assert!(!editor.text_edited(&mut session, "hello {there", 7));
    assert_eq!(editor.text(), "hello there");
    assert_eq!(editor.attempted(), "hello {there");
    assert_eq!(
        editor.problem(),
        EditorProblem::ProtectedSpanEdit(MapRefusal::AssSyntax)
    );

    let role = EditorTextRole::Original;
    assert!(editor.apply_tag_button_in(&mut session, role, "!", TagButtonType::PlainText, 5, 5));
    assert_eq!(editor.raw_text(role), "{\\i1}hello{\\i0}! there");
    assert!(editor.insert_hard_space(&mut session, role, 5, 5));
    assert_eq!(editor.raw_text(role), "{\\i1}hello{\\i0}\\h! there");
}

#[test]
fn tag_toggle_tag_button_and_font_colour_dialogs_work() {
    let mut session = sample_session();
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    assert!(editor.text_edited(&mut session, "abc", 3));
    assert!(editor.commit(&mut session));

    assert!(editor.toggle_tag_in(&mut session, EditorTextRole::Original, 'b', 0, 3));
    assert_eq!(editor.text(), "{\\b1}abc{\\b0}");

    assert!(editor.apply_tag_button_in(
        &mut session,
        EditorTextRole::Original,
        "\\blur3",
        TagButtonType::AtCaret,
        5,
        8
    ));
    assert_eq!(editor.text(), "{\\blur3\\b1}abc{\\blur0\\b0}");

    let mut font = editor
        .begin_font(&session, EditorTextRole::Original, 0, 0)
        .unwrap();
    font.size = to_utf16("50");
    assert!(editor.change_font(&mut session, &font));
    assert!(editor.text().contains("\\fs50"));
    editor.end_dialog(&mut session, false);
    assert!(!editor.text().contains("\\fs50"));

    let col = editor
        .begin_colour(&session, 1, EditorTextRole::Original, 0, 0)
        .unwrap();
    assert_eq!(col, TagColour::rgba_ass(255, 255, 255, 0));
    assert!(editor.change_colour(&mut session, TagColour::rgba_ass(255, 0, 0, 0)));
    assert!(editor.text().contains("\\1c&H0000FF&"));
    editor.end_dialog(&mut session, true);
    assert!(editor.text().contains("\\1c&H0000FF&"));
}

#[test]
fn metadata_time_and_revert_updates_round_trip() {
    let mut session = sample_session();
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    assert!(editor.set_time(&mut session, TimeFieldRole::Start, "0:00:01.50"));
    assert_eq!(editor.start_text(), "0:00:01.50");
    assert!(editor.set_margin(&mut session, MarginSlot::Left, "25"));
    assert_eq!(editor.margin_text(MarginSlot::Left), "25");
    assert!(editor.set_layer(&mut session, "3"));
    assert_eq!(editor.layer_text(), "3");
    assert!(editor.choose_alignment(&mut session, 8));
    assert_eq!(editor.alignment(), 8);
    assert!(editor.revert_line(&mut session));
    assert_eq!(editor.text(), "{\\i1}hello{\\i0} world");
    assert_eq!(to_utf8(&to_utf16(editor.text())), "{\\i1}hello{\\i0} world");
}

#[test]
fn a_layer_past_the_limit_shows_the_limit_and_stays_in_the_file() {
    let mut session = sample_session();
    let line = session.selection().active.unwrap();
    let far = DraftChange {
        layer: Some(12_345_678),
        ..Default::default()
    };
    assert!(session.edit_draft(line, &far));
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);
    assert!(editor.commit(&mut session));
    assert_eq!(editor.layer_text(), "10000000");

    assert!(editor.set_margin(&mut session, MarginSlot::Left, "25"));
    assert!(editor.commit(&mut session));
    let kept = session.document().lines().find(|it| it.id == line).unwrap();
    assert_eq!(kept.layer.value, 12_345_678);
}

#[test]
fn hidden_tags_insertion_at_tag_boundary_does_not_underflow() {
    let script = concat!(
        "[Script Info]\n",
        "ScriptType: v4.00+\n",
        "TLMode: Yes\n",
        "TLMode Style: O\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
        "Style: O,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\i1}Wall {\\b1}high\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}a{\\u1}b{\\u0}c\n",
    );
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    );
    let first = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(first));

    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);
    editor.set_show_tags(false, &session);
    assert_eq!(editor.translation_text(), "abc");

    assert!(editor.translation_edited(&mut session, "aXbc", 2));
    assert_eq!(editor.translation_text(), "aXbc");
    assert!(editor.translation_edited(&mut session, "aXbYc", 4));
    assert_eq!(editor.translation_text(), "aXbYc");
}

#[test]
fn time_difference_replaces_the_selection_with_ms_from_start_or_end() {
    let mut session = sample_session();
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    assert!(!editor.insert_time_difference(&mut session, false, 999, 0, 0));
    assert!(!editor.insert_time_difference(&mut session, false, 2001, 0, 0));

    assert!(editor.insert_time_difference(&mut session, false, 1417, 5, 10));
    assert_eq!(editor.text(), "{\\i1}417{\\i0} world");
    assert_eq!(
        editor.take_selection_request().map(|r| (r.start, r.end)),
        Some((8, 8))
    );

    assert!(editor.insert_time_difference(&mut session, true, 1583, 0, 0));
    assert_eq!(editor.text(), "417{\\i1}417{\\i0} world");
}

fn session_with_lines(header: &str, lines: &[&str]) -> (DocumentSession, Vec<LineId>) {
    let mut script = format!(
        "[Script Info]\nScriptType: v4.00+\n{header}\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
    );
    for style in ["Default", "Top", "Original"] {
        script.push_str(&format!("Style: {style},Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n"));
    }
    script.push_str("\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
    for line in lines {
        script.push_str(&format!("Dialogue: {line}\n"));
    }
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    );
    let ids: Vec<_> = session.document().lines().map(|line| line.id).collect();
    session.set_selection(Selection::single(ids[0]));
    (session, ids)
}

fn last_step_name(session: &DocumentSession) -> Vec<u8> {
    let steps = session.history_steps();
    steps.last().expect("a step").name.clone()
}

#[test]
fn a_carried_translation_stays_with_its_own_line() {
    let (mut session, ids) = session_with_lines(
        "TLMode: Yes\nTLMode Style: Original\n",
        &[
            "0,0:00:00.00,0:00:01.00,Original,,0,0,0,,{\\i1}One{\\i0}",
            "0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\i1}Un{\\i0}",
            "0,0:00:01.00,0:00:02.00,Original,,0,0,0,,{\\i1}Two{\\i0}",
            "0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Deux{\\i0}",
        ],
    );
    let translations = |session: &DocumentSession| -> Vec<String> {
        let lines = session.document().lines();
        lines
            .map(|line| String::from_utf8_lossy(line.translation()).into_owned())
            .collect()
    };
    assert_eq!(
        translations(&session),
        ["{\\i1}Un{\\i0}", "{\\i1}Deux{\\i0}"]
    );
    session.set_selection(Selection {
        active: Some(ids[1]),
        selected: ids.iter().copied().collect(),
        ..Selection::default()
    });
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    assert!(editor.text_edited(&mut session, "{\\b1}Zwei{\\b0}", 0));
    assert!(editor.commit(&mut session));
    let updated = ["{\\b1}Un{\\b0}", "{\\b1}Deux{\\b0}"];
    assert_eq!(translations(&session), updated);
    assert_eq!(last_step_name(&session), b"Edit Line");

    assert!(editor.choose_style(&mut session, "Top"));
    assert_eq!(translations(&session), updated);

    assert!(editor.toggle_tag_in(&mut session, EditorTextRole::Original, 'u', 0, 0));
    assert!(editor.commit(&mut session));
    let kept = translations(&session);
    assert!(
        kept[0].contains("Un") && kept[1].contains("Deux"),
        "{kept:?}"
    );
}

#[test]
fn leaving_a_line_writes_its_edit_or_stays_on_it() {
    let (mut session, ids) = session_with_lines(
        "",
        &[
            "0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one",
            "0,0:00:02.00,0:00:03.00,Default,,0,0,0,,two",
            "0,0:00:03.00,0:00:04.00,Default,,0,0,0,,three",
        ],
    );
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);
    let steps = session.history_steps().len();
    let too_early = EditorProblem::InvalidDraft(DraftProblem::EndBeforeStart);

    assert!(editor.set_time(&mut session, TimeFieldRole::End, "0:00:00.50"));
    assert!(!session.move_selection(Selection::single(ids[2])));
    assert!(!editor.next_line(&mut session, true));
    assert_eq!(session.selection(), &Selection::single(ids[0]));
    assert_eq!(session.draft_line(), Some(ids[0]));
    assert_eq!(editor.problem(), too_early);

    let other_tab = session_with_lines("", &["0,0:00:01.00,0:00:02.00,Default,,0,0,0,,other"]).0;
    editor.reload_from_session(&other_tab);
    assert_eq!(editor.problem(), EditorProblem::None);
    editor.reload_from_session(&session);
    assert_eq!(editor.problem(), too_early);

    assert!(editor.set_time(&mut session, TimeFieldRole::End, "0:00:01.50"));
    assert!(session.move_selection(Selection::single(ids[2])));
    assert_eq!(session.selection(), &Selection::single(ids[2]));
    assert_eq!(session.draft_line(), None);
    assert_eq!(session.history_steps().len(), steps + 1);

    session.set_selection(Selection {
        active: Some(ids[1]),
        selected: BTreeSet::from([ids[0], ids[1]]),
        ..Selection::default()
    });
    editor.reload_from_session(&session);
    assert!(editor.text_edited(&mut session, "both", 4));
    assert!(editor.next_line(&mut session, true));
    let texts: Vec<_> = session
        .document()
        .lines()
        .map(|line| line.text.clone())
        .collect();
    assert_eq!(
        texts,
        [b"both".to_vec(), b"both".to_vec(), b"three".to_vec()]
    );
    assert_eq!(session.selection(), &Selection::single(ids[2]));
}

#[test]
fn next_and_previous_line_stay_on_shown_lines() {
    let (mut session, ids) = session_with_lines(
        "",
        &[
            "0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one",
            "0,0:00:02.00,0:00:03.00,Default,,0,0,0,,hidden",
            "3,0:00:03.00,0:00:04.00,Top,Akari,1,2,3,karaoke,three",
            "0,0:00:08.00,0:00:09.00,Default,,0,0,0,,hidden",
        ],
    );
    let hidden = BTreeSet::from([ids[1], ids[3]]);
    let revision = session.revision();
    let hide = Command::new("Hide", revision, hidden.clone(), false, |document| {
        hidden.iter().all(|&id| {
            let mut line = (**document.line(id).expect("line")).clone();
            line.visibility = LineVisibility::Hidden;
            document.replace_line(line.into())
        })
    });
    session.run(hide).expect("hide lines");
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    assert!(editor.next_line(&mut session, true));
    assert_eq!(session.selection().active, Some(ids[2]));
    assert!(editor.next_line(&mut session, false));
    assert_eq!(session.selection().active, Some(ids[0]));
    assert!(!editor.next_line(&mut session, false));

    assert!(editor.next_line(&mut session, true));
    assert!(editor.next_line(&mut session, true));
    let added = session.document().lines().last().expect("added line");
    assert_eq!(session.selection(), &Selection::single(added.id));
    assert!(added.text.is_empty());
    assert_eq!(added.visibility, LineVisibility::Visible);
    assert_ne!(added.change_version, 0);
    assert_eq!(
        (&added.style[..], &added.actor[..], &added.effect[..]),
        (&b"Top"[..], &b"Akari"[..], &b"karaoke"[..])
    );
    assert_eq!(
        [
            added.layer.value,
            added.margin_left.value,
            added.margin_right.value,
            added.margin_vertical.value,
            added.start.value.microseconds() / 1000,
            added.end.value.microseconds() / 1000,
        ],
        [3, 1, 2, 3, 4000, 9000]
    );
}

#[test]
fn edits_and_marks_in_a_translation_skip_its_carried_tags() {
    let role = EditorTextRole::Translation;
    let (mut session, _) = session_with_lines(
        "TLMode: Yes\nTLMode Style: Original\n",
        &[
            "0,0:00:00.00,0:00:01.00,Original,,0,0,0,,{\\an8}Hello world",
            "0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an8}Hola mundi",
        ],
    );
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    for show_tags in [false, true] {
        editor.set_show_tags(show_tags, &session);
        assert_eq!(editor.translation_text(), "Hola mundi");
        let stored = editor.raw_text(role).as_bytes();
        assert_eq!(editor.shown_range(role, stored, &(11..16)), Some(5..10));
        assert_eq!(editor.shown_span(&session, role, 11..16), 5..10);
        assert_eq!(editor.raw_span(&session, role, 5..10), 11..16);
    }

    assert!(editor.replace_spelling_word(&mut session, role, 5, 10, "mundo"));
    let line = session.document().lines().next().unwrap();
    assert_eq!(line.translation(), b"{\\an8}Hola mundo");
    let caret = editor.take_selection_request().map(|r| (r.start, r.end));
    assert_eq!(caret, Some((10, 10)));

    assert!(editor.split_line(&mut session, role, 4, 4));
    assert_eq!(editor.raw_text(role), "{\\an8}Hola\\Nmundo");
    assert_eq!(editor.translation_text(), "Hola\\Nmundo");
    let caret = editor.take_selection_request().map(|r| (r.start, r.end));
    assert_eq!(caret, Some((6, 6)));
}

#[test]
fn cancelling_a_colour_for_several_lines_keeps_the_typed_draft() {
    for previewed in [false, true] {
        let (mut session, ids) = session_with_lines(
            "",
            &[
                "0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one",
                "0,0:00:02.00,0:00:03.00,Default,,0,0,0,,two",
            ],
        );
        session.set_selection(Selection {
            active: Some(ids[0]),
            selected: ids.iter().copied().collect(),
            ..Selection::default()
        });
        let mut editor = LineEditorState::new();
        editor.reload_from_session(&session);
        assert!(editor.text_edited(&mut session, "typed", 5));
        let step = session.history_cursor();

        let role = EditorTextRole::Original;
        editor.begin_colour(&session, 1, role, 0, 0).unwrap();
        if previewed {
            assert!(editor.change_colour(&mut session, TagColour::rgba_ass(255, 0, 0, 0)));
            assert_ne!(session.history_cursor(), step);
        }
        editor.end_dialog(&mut session, false);

        assert_eq!(editor.text(), "typed");
        assert_eq!(session.draft_text(), Some(b"typed".as_slice()));
        assert_eq!(session.history_cursor(), step);
        let texts: Vec<_> = session
            .document()
            .lines()
            .map(|line| line.text.clone())
            .collect();
        assert_eq!(texts, [b"one".to_vec(), b"two".to_vec()]);
    }
}

#[test]
fn a_damaged_style_colour_decodes_its_readable_channels() {
    let rgba = |r, g, b, a| StyleColour { r, g, b, a };
    for (text, colour) in [
        ("&H0\u{e9}123456", rgba(0x45, 0x23, 0, 0)),
        ("&HF\u{ff26}FFFFFF", rgba(0xFF, 0xFF, 0, 0)),
        ("&H80563412", rgba(0x12, 0x34, 0x56, 0x80)),
    ] {
        assert_eq!(parse_style_colour(text), colour, "{text}");
    }
}
