use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_editor_core::{
    EditorProblem, EditorTextRole, LegacyTimebase, LineEditorState, SplitTimeMode,
};

fn ass_session(dialogue: &str, translation_mode: bool) -> DocumentSession {
    let mut script = String::from("[Script Info]\nScriptType: v4.00+\n");
    if translation_mode {
        script.push_str("TLMode: Yes\nTLMode Style: O\n");
    }
    script.push_str(concat!(
        "\n[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
        "Style: O,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
        "\n[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    ));
    script.push_str(dialogue);
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    );
    let first = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(first));
    session
}

#[test]
fn split_at_cursor_matches_grid_core_and_refuses_translation() {
    struct ExpectedSplit {
        first_text: &'static str,
        second_text: &'static str,
        first_start_ms: i64,
        first_end_ms: i64,
        second_start_ms: i64,
        second_end_ms: i64,
    }

    struct Case {
        name: &'static str,
        dialogue: &'static str,
        translation_mode: bool,
        role: EditorTextRole,
        caret: usize,
        mode: SplitTimeMode,
        with_timebase: bool,
        expected: Option<ExpectedSplit>,
        expected_problem: EditorProblem,
    }

    let line =
        "Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,{\\an8}Top line\\Nsecond \\h\\Nrow\n";
    let caret_before_row = "{\\an8}Top line\\Nsecond \\h\\N".encode_utf16().count();
    let tl_lines = concat!(
        "Dialogue: 0,0:00:04.00,0:00:06.00,O,,0,0,0,,{\\an8}Top line\\Nsecond \\h\\Nrow\n",
        "Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,hello world\n",
    );

    let cases = [
        Case {
            name: "estimate trims breaks and rounds truncated share",
            dialogue: line,
            translation_mode: false,
            role: EditorTextRole::Original,
            caret: caret_before_row,
            mode: SplitTimeMode::Estimate,
            with_timebase: false,
            expected: Some(ExpectedSplit {
                first_text: "{\\an8}Top line\\Nsecond",
                second_text: "{\\an8}row",
                first_start_ms: 4000,
                first_end_ms: 5650,
                second_start_ms: 5650,
                second_end_ms: 6000,
            }),
            expected_problem: EditorProblem::None,
        },
        Case {
            name: "keep preserves original start and end on both halves",
            dialogue: line,
            translation_mode: false,
            role: EditorTextRole::Original,
            caret: caret_before_row,
            mode: SplitTimeMode::Keep,
            with_timebase: false,
            expected: Some(ExpectedSplit {
                first_text: "{\\an8}Top line\\Nsecond",
                second_text: "{\\an8}row",
                first_start_ms: 4000,
                first_end_ms: 6000,
                second_start_ms: 4000,
                second_end_ms: 6000,
            }),
            expected_problem: EditorProblem::None,
        },
        Case {
            name: "video snaps cut to frame end time",
            dialogue: line,
            translation_mode: false,
            role: EditorTextRole::Original,
            caret: caret_before_row,
            mode: SplitTimeMode::AtVideoMs(5000),
            with_timebase: true,
            expected: Some(ExpectedSplit {
                first_text: "{\\an8}Top line\\Nsecond",
                second_text: "{\\an8}row",
                first_start_ms: 4000,
                first_end_ms: 5020,
                second_start_ms: 5020,
                second_end_ms: 6000,
            }),
            expected_problem: EditorProblem::None,
        },
        Case {
            name: "video without timebase refuses",
            dialogue: line,
            translation_mode: false,
            role: EditorTextRole::Original,
            caret: caret_before_row,
            mode: SplitTimeMode::AtVideoMs(5000),
            with_timebase: false,
            expected: None,
            expected_problem: EditorProblem::None,
        },
        Case {
            name: "empty left half reports nothing to split",
            dialogue: line,
            translation_mode: false,
            role: EditorTextRole::Original,
            caret: 0,
            mode: SplitTimeMode::Estimate,
            with_timebase: false,
            expected: None,
            expected_problem: EditorProblem::NothingToSplit,
        },
        Case {
            name: "translation role is refused",
            dialogue: tl_lines,
            translation_mode: true,
            role: EditorTextRole::Translation,
            caret: 6,
            mode: SplitTimeMode::Estimate,
            with_timebase: false,
            expected: None,
            expected_problem: EditorProblem::None,
        },
    ];

    let tb_25fps = LegacyTimebase::new((0..300).map(|i| i * 40).collect(), 25.0);

    for case in cases {
        let mut session = ass_session(case.dialogue, case.translation_mode);
        let mut editor = LineEditorState::new();
        if case.with_timebase {
            editor.set_video_timebase(Some(tb_25fps.clone()), None);
        }
        editor.reload_from_session(&session);

        if case.role == EditorTextRole::Translation {
            assert!(!editor.can_split_here(case.role, case.caret));
        }

        let ok = editor.split_line_here(&mut session, case.role, case.caret, case.mode);
        assert_eq!(
            editor.problem(),
            case.expected_problem,
            "case: {}",
            case.name
        );

        let lines: Vec<_> = session.document().lines().collect();
        match case.expected {
            Some(exp) => {
                assert!(ok, "case: {}", case.name);
                assert_eq!(lines.len(), 2, "case: {}", case.name);
                assert_eq!(
                    lines[0].text,
                    exp.first_text.as_bytes(),
                    "case: {}",
                    case.name
                );
                assert_eq!(
                    lines[1].text,
                    exp.second_text.as_bytes(),
                    "case: {}",
                    case.name
                );
                assert_eq!(
                    lines[0].start.value.microseconds() / 1000,
                    exp.first_start_ms,
                    "case: {}",
                    case.name
                );
                assert_eq!(
                    lines[0].end.value.microseconds() / 1000,
                    exp.first_end_ms,
                    "case: {}",
                    case.name
                );
                assert_eq!(
                    lines[1].start.value.microseconds() / 1000,
                    exp.second_start_ms,
                    "case: {}",
                    case.name
                );
                assert_eq!(
                    lines[1].end.value.microseconds() / 1000,
                    exp.second_end_ms,
                    "case: {}",
                    case.name
                );
                if matches!(
                    case.mode,
                    SplitTimeMode::Estimate | SplitTimeMode::AtVideoMs(_)
                ) {
                    assert_eq!(
                        lines[0].end.value, lines[1].start.value,
                        "case: {}",
                        case.name
                    );
                }
            }
            None => {
                assert!(!ok, "case: {}", case.name);
                assert_eq!(lines.len(), 1, "case: {}", case.name);
            }
        }
    }
}
