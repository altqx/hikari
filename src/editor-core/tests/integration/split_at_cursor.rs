use hikari_editor_core::{
    EditorProblem, EditorTextRole, LegacyTimebase, LineEditorState, SplitTimeMode,
};

use crate::line_editor_state::session_with_lines;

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
        dialogue: &'static [&'static str],
        translation_mode: bool,
        role: EditorTextRole,
        caret: usize,
        mode: SplitTimeMode,
        with_timebase: bool,
        expected: Option<ExpectedSplit>,
        expected_problem: EditorProblem,
    }

    let line = &["0,0:00:04.00,0:00:06.00,Default,,0,0,0,,{\\an8}Top line\\Nsecond \\h\\Nrow"];
    let caret_before_row = "{\\an8}Top line\\Nsecond \\h\\N".encode_utf16().count();
    let tl_lines = &[
        "0,0:00:04.00,0:00:06.00,Original,,0,0,0,,{\\an8}Top line\\Nsecond \\h\\Nrow",
        "0,0:00:04.00,0:00:06.00,Default,,0,0,0,,hello world",
    ];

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
        let header = if case.translation_mode {
            "TLMode: Yes\nTLMode Style: Original\n"
        } else {
            ""
        };
        let (mut session, _) = session_with_lines(header, case.dialogue);
        let mut editor = LineEditorState::new();
        if case.with_timebase {
            editor.set_video_timebase(Some(tb_25fps.clone()), None);
        }
        editor.reload_from_session(&session);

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
                let halves: Vec<_> = lines
                    .iter()
                    .map(|line| {
                        (
                            std::str::from_utf8(&line.text).unwrap(),
                            line.start.value.microseconds() / 1000,
                            line.end.value.microseconds() / 1000,
                        )
                    })
                    .collect();
                let expected = [
                    (exp.first_text, exp.first_start_ms, exp.first_end_ms),
                    (exp.second_text, exp.second_start_ms, exp.second_end_ms),
                ];
                assert_eq!(halves, expected, "case: {}", case.name);
            }
            None => {
                assert!(!ok, "case: {}", case.name);
                assert_eq!(lines.len(), 1, "case: {}", case.name);
            }
        }
    }
}
