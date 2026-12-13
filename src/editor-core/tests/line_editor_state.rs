use std::time::{Duration, Instant};

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_editor_core::{
    EditorTextRole, LineEditorState, MarginSlot, SplitTimeMode, TYPING_BURST_GAP_MS, TagButtonType,
    TagColour, TimeFieldRole, to_utf8, to_utf16,
};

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

    let t0 = Instant::now();
    assert!(editor.text_edited(&mut session, "a", 1));
    assert!(editor.commit_typing(&mut session, t0));
    assert_eq!(session.history_size(), steps_before + 1);

    assert!(editor.text_edited(&mut session, "ab", 2));
    assert!(editor.commit_typing(&mut session, t0 + Duration::from_millis(200)));
    assert_eq!(session.history_size(), steps_before + 1);

    assert!(editor.text_edited(&mut session, "abc", 3));
    assert!(editor.commit_typing(
        &mut session,
        t0 + Duration::from_millis(TYPING_BURST_GAP_MS + 500)
    ));
    assert_eq!(session.history_size(), steps_before + 2);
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
fn split_line_here_handles_inverted_timestamps_without_panicking() {
    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:05.00,0:00:02.00,Default,,0,0,0,,left right\n",
    );
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    );
    let first = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(first));

    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);
    assert!(editor.split_line_here(
        &mut session,
        EditorTextRole::Original,
        5,
        SplitTimeMode::AtVideoMs(3500),
    ));
    assert_eq!(session.document().lines().count(), 2);
}

#[test]
fn as_it_was_html_escapes_html_special_characters() {
    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a & <b>old</b>\n",
    );
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    );
    let first = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(first));

    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);
    editor.set_show_as_it_was(true);
    assert_eq!(
        editor.as_it_was_html(EditorTextRole::Original),
        "a &amp; &lt;b&gt;old&lt;/b&gt;"
    );

    assert!(editor.text_edited(&mut session, "a < <i>new</i>", 14));
    let diff = editor.as_it_was_html(EditorTextRole::Original);
    assert!(diff.contains("<s>&amp;</s>"), "{diff}");
    assert!(diff.contains("<span>&lt;</span>"), "{diff}");
    assert!(diff.contains("&lt;"), "{diff}");
    assert!(diff.contains("&gt;"), "{diff}");
    assert!(!diff.contains("<b>") && !diff.contains("<i>"), "{diff}");
}
