#![forbid(unsafe_code)]

mod common;

use common::{open_ass_in_workspace, open_srt_in_workspace, setup_env, temp_dir};
use gpui::{AppContext as _, TestAppContext};
use hikari_document::DocumentSession;
use hikari_seams::ProblemSeverity as SeamProblemSeverity;
use hikari_shell::active_theme;
use hikari_subtitle::SubtitleFormat;
use hikari_tools::problems::{
    Problem, ProblemEdit, ProblemField, ProblemFix, ProblemSeverity, Problems, problem_field_text,
};
use hikari_tools::qc_notes::{QcNote, document_qc_notes};
use hikari_tools_ui::{
    EFFECTS_SOURCE, EffectsProblemsSource, ProblemEntryKind, ProblemsPanelView,
    QC_UNSUPPORTED_REASON, READING_SOURCE, SquiggleStrokeStyle, apply_problem_fix,
    line_editor_squiggles, quick_fixes_at_caret, squiggle_at_utf16, strip_ass_tag_blocks,
};

fn build_ass(texts: &[&str]) -> String {
    let mut out = String::from(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for (idx, &text) in texts.iter().enumerate() {
        if text.starts_with("Comment: ") {
            out.push_str(text);
            out.push('\n');
        } else {
            let s = 2 * idx + 1;
            let e = s + 1;
            out.push_str(&format!(
                "Dialogue: 0,0:00:{s:02}.00,0:00:{e:02}.00,Default,,0,0,0,,{text}\n"
            ));
        }
    }
    out
}

fn make_problem(
    session: &DocumentSession,
    row: usize,
    severity: ProblemSeverity,
    message: &str,
    range: Option<(usize, usize)>,
    fixes: Vec<ProblemFix>,
) -> Problem {
    let line = session.document().lines().nth(row).expect("line");
    Problem {
        line: line.id,
        field: ProblemField::Text,
        from: range.map(|r| r.0),
        to: range.map(|r| r.1),
        severity,
        message: message.to_owned(),
        code: String::new(),
        fixes,
        against: problem_field_text(line, ProblemField::Text).to_vec(),
    }
}

// parity: ProblemsUiTests::theListGroupsByLineAndFilters
#[gpui::test]
fn the_list_groups_by_line_and_filters(cx: &mut TestAppContext) {
    let dir = temp_dir("problems-group");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc_id, _) = open_ass_in_workspace(
            &env.workspace,
            &dir,
            "problems.ass",
            &build_ass(&["I has a apple", "second", "third one"]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();

        let panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });

        let p_grammar = {
            let sess = session_entity.read(cx).session();
            vec![
                make_problem(
                    sess,
                    2,
                    ProblemSeverity::Warning,
                    "Odd word",
                    Some((6, 9)),
                    vec![],
                ),
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Error,
                    "Wrong verb",
                    Some((2, 5)),
                    vec![],
                ),
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Error,
                    "Wrong article",
                    Some((6, 7)),
                    vec![],
                ),
            ]
        };
        let p_style = {
            let sess = session_entity.read(cx).session();
            vec![make_problem(
                sess,
                0,
                ProblemSeverity::Hint,
                "Lower case",
                None,
                vec![],
            )]
        };

        panel.update(cx, |p, cx| {
            assert!(p.add_qc_note(3500, "TLC", "too fast", cx));
            assert!(p.add_qc_note(60000, "TLC", "nowhere", cx));
            assert!(p.set_problems(
                "plugin:grammar",
                "grammar",
                "Grammar check",
                doc_id,
                "default",
                p_grammar,
                cx
            ));
            assert!(p.set_problems(
                "plugin:style",
                "style",
                "Style check",
                doc_id,
                "default",
                p_style,
                cx
            ));

            assert_eq!(p.problem_count(cx), 4);
            let entries = p.entries(cx);
            let shown: Vec<String> = entries
                .iter()
                .map(|e| {
                    format!(
                        "{} | {}",
                        e.group,
                        if e.kind == ProblemEntryKind::Note {
                            &e.text
                        } else {
                            &e.message
                        }
                    )
                })
                .collect();
            assert_eq!(
                shown,
                vec![
                    "Line 1 · I has a apple | Lower case",
                    "Line 1 · I has a apple | Wrong verb",
                    "Line 1 · I has a apple | Wrong article",
                    "Line 2 · second | too fast",
                    "Line 3 · third one | Odd word",
                    "No line | nowhere",
                ]
            );
            assert_eq!(entries[0].source_name, "Style check");
            assert_eq!(entries[3].section, "TLC");

            let sources: Vec<String> = p
                .sources(cx)
                .into_iter()
                .map(|s| format!("{} {}", s.name, s.count))
                .collect();
            assert_eq!(
                sources,
                vec!["QC notes 2", "Grammar check 3", "Style check 1"]
            );

            let severities: Vec<String> = p
                .severities(cx)
                .into_iter()
                .map(|s| format!("{} {}", s.id, s.count))
                .collect();
            assert_eq!(severities, vec!["error 2", "warning 1", "info 2", "hint 1"]);

            p.set_severity_filter(Some("error"), cx);
            assert_eq!(p.entries(cx).len(), 2);
            p.set_severity_filter(Some("info"), cx);
            assert_eq!(p.entries(cx).len(), 2);
            assert_eq!(p.entries(cx)[0].kind, ProblemEntryKind::Note);
            p.set_severity_filter(None, cx);

            p.set_source_filter(Some("style"), cx);
            assert_eq!(p.source_filter(), Some("style"));
            assert_eq!(p.entries(cx).len(), 1);
            assert!(!p.qc_sections_visible());

            p.set_source_filter(Some("qc"), cx);
            assert_eq!(p.entries(cx).len(), 2);
            assert!(p.qc_sections_visible());
            p.set_source_filter(None, cx);

            let target_id = p.entries(cx)[4].id.clone();
            assert!(p.go_to(&target_id, cx));
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[2]));
    });
}

// parity: ProblemsUiTests::aQuickFixFromTheListIsOneUndoStep
#[gpui::test]
fn a_quick_fix_from_the_list_is_one_undo_step(cx: &mut TestAppContext) {
    let dir = temp_dir("problems-quickfix");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc_id, _) = open_ass_in_workspace(
            &env.workspace,
            &dir,
            "problems.ass",
            &build_ass(&["I has a apple", "second"]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });

        let probs = {
            let sess = session_entity.read(cx).session();
            vec![
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Error,
                    "Use an",
                    Some((6, 7)),
                    vec![ProblemFix {
                        title: "Use “an”".to_owned(),
                        edits: vec![ProblemEdit {
                            from: 6,
                            to: 7,
                            insert: "an".to_owned(),
                        }],
                    }],
                ),
                make_problem(
                    sess,
                    1,
                    ProblemSeverity::Warning,
                    "Shout",
                    None,
                    vec![
                        ProblemFix {
                            title: "Upper case".to_owned(),
                            edits: vec![ProblemEdit {
                                from: 0,
                                to: 6,
                                insert: "SECOND".to_owned(),
                            }],
                        },
                        ProblemFix {
                            title: "Title case".to_owned(),
                            edits: vec![ProblemEdit {
                                from: 0,
                                to: 1,
                                insert: "S".to_owned(),
                            }],
                        },
                    ],
                ),
            ]
        };
        let steps_before = session_entity.read(cx).history_steps().len();
        let line_text = |cx: &gpui::App, row: usize| -> String {
            String::from_utf8_lossy(
                &session_entity
                    .read(cx)
                    .document()
                    .lines()
                    .nth(row)
                    .expect("line")
                    .text,
            )
            .into_owned()
        };

        panel.update(cx, |p, cx| {
            assert!(p.set_problems(
                "plugin:grammar",
                "grammar",
                "Grammar check",
                doc_id,
                "default",
                probs,
                cx
            ));
            let entries = p.entries(cx);
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[1].fixes, vec!["Upper case", "Title case"]);
            assert!(p.apply_quick_fix(&entries[1].id, 1, cx));
        });

        assert_eq!(line_text(cx, 1), "Second");
        let hist = session_entity.read(cx).history_steps();
        assert_eq!(hist.len(), steps_before + 1);
        assert_eq!(
            hist.last().expect("step").name,
            b"Grammar check: Title case"
        );
        assert_eq!(panel.read(cx).problem_count(cx), 1);

        panel.update(cx, |p, cx| {
            let key = p.entries(cx)[0].key.clone();
            p.set_chosen_key(Some(key), cx);
            assert!(p.apply_alt_enter_on_chosen(cx));
        });
        assert_eq!(line_text(cx, 0), "I has an apple");
        let hist = session_entity.read(cx).history_steps();
        assert_eq!(hist.len(), steps_before + 2);
        assert_eq!(
            hist.last().expect("step").name,
            "Grammar check: Use “an”".as_bytes()
        );
        assert_eq!(panel.read(cx).problem_count(cx), 0);

        assert!(session_entity.update(cx, |doc, cx| doc.undo(cx)));
        assert_eq!(line_text(cx, 0), "I has a apple");
        assert_eq!(line_text(cx, 1), "Second");
    });
}

// parity: ProblemsUiTests::altEnterInTheLineEditorOffersTheFixesAtTheCaret
#[gpui::test]
fn alt_enter_in_the_line_editor_offers_the_fixes_at_the_caret(cx: &mut TestAppContext) {
    let dir = temp_dir("problems-alt-enter");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc_id, _) = open_ass_in_workspace(
            &env.workspace,
            &dir,
            "problems.ass",
            &build_ass(&["I has a apple"]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let line_id = session_entity
            .read(cx)
            .document()
            .lines()
            .next()
            .expect("line 0")
            .id;

        let mut store = Problems::new();
        let initial_probs = {
            let sess = session_entity.read(cx).session();
            vec![
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Error,
                    "Wrong verb",
                    Some((2, 5)),
                    vec![
                        ProblemFix {
                            title: "Use “have”".to_owned(),
                            edits: vec![ProblemEdit {
                                from: 2,
                                to: 5,
                                insert: "have".to_owned(),
                            }],
                        },
                        ProblemFix {
                            title: "Use “had”".to_owned(),
                            edits: vec![ProblemEdit {
                                from: 2,
                                to: 5,
                                insert: "had".to_owned(),
                            }],
                        },
                    ],
                ),
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Error,
                    "Use an",
                    Some((6, 7)),
                    vec![ProblemFix {
                        title: "Use “an”".to_owned(),
                        edits: vec![ProblemEdit {
                            from: 6,
                            to: 7,
                            insert: "an".to_owned(),
                        }],
                    }],
                ),
            ]
        };
        assert!(store.set(
            "plugin:grammar",
            "grammar",
            "Grammar check",
            doc_id.0,
            "default",
            initial_probs
        ));
        let steps_before = session_entity.read(cx).history_steps().len();

        let text0 = session_entity
            .read(cx)
            .document()
            .line(line_id)
            .expect("line")
            .text
            .clone();
        assert!(
            quick_fixes_at_caret(&store, doc_id, line_id, ProblemField::Text, &text0, 0).is_empty()
        );

        let at_3 = quick_fixes_at_caret(&store, doc_id, line_id, ProblemField::Text, &text0, 3);
        assert_eq!(at_3.len(), 2);
        assert_eq!(at_3[1].fix.title, "Use “had”");
        assert!(apply_problem_fix(
            &session_entity,
            &mut store,
            doc_id,
            &at_3[1].problem_id,
            at_3[1].fix_index,
            cx
        ));
        assert_eq!(
            session_entity
                .read(cx)
                .document()
                .line(line_id)
                .unwrap()
                .text,
            b"I had a apple"
        );
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            "Grammar check: Use “had”".as_bytes()
        );

        let second_probs = {
            let sess = session_entity.read(cx).session();
            vec![make_problem(
                sess,
                0,
                ProblemSeverity::Error,
                "Use an",
                Some((6, 7)),
                vec![ProblemFix {
                    title: "Use “an”".to_owned(),
                    edits: vec![ProblemEdit {
                        from: 6,
                        to: 7,
                        insert: "an".to_owned(),
                    }],
                }],
            )]
        };
        assert!(store.set(
            "plugin:grammar",
            "grammar",
            "Grammar check",
            doc_id.0,
            "default",
            second_probs
        ));
        let text1 = session_entity
            .read(cx)
            .document()
            .line(line_id)
            .unwrap()
            .text
            .clone();
        let at_7 = quick_fixes_at_caret(&store, doc_id, line_id, ProblemField::Text, &text1, 7);
        assert_eq!(at_7.len(), 1);
        assert!(apply_problem_fix(
            &session_entity,
            &mut store,
            doc_id,
            &at_7[0].problem_id,
            at_7[0].fix_index,
            cx
        ));
        assert_eq!(
            session_entity
                .read(cx)
                .document()
                .line(line_id)
                .unwrap()
                .text,
            b"I had an apple"
        );
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 2
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            "Grammar check: Use “an”".as_bytes()
        );
    });
}

// parity: ProblemsUiTests::squigglesFollowSeverityAndHover
#[gpui::test]
fn squiggles_follow_severity_and_hover(cx: &mut TestAppContext) {
    let dir = temp_dir("problems-squiggles");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let raw = r"{\i1}Their{\i0} going to the store";
        let (doc_id, _) = open_ass_in_workspace(
            &env.workspace,
            &dir,
            "squiggles.ass",
            &build_ass(&[raw]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let line_id = session_entity
            .read(cx)
            .document()
            .lines()
            .next()
            .unwrap()
            .id;
        let mut store = Problems::new();
        let probs = {
            let sess = session_entity.read(cx).session();
            vec![
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Error,
                    "Wrong word",
                    Some((5, 10)),
                    vec![],
                ),
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Warning,
                    "Slang",
                    Some((16, 21)),
                    vec![],
                ),
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Info,
                    "Place",
                    Some((29, 34)),
                    vec![],
                ),
                make_problem(
                    sess,
                    0,
                    ProblemSeverity::Hint,
                    "Article",
                    Some((25, 28)),
                    vec![],
                ),
                make_problem(sess, 0, ProblemSeverity::Error, "Whole line", None, vec![]),
            ]
        };
        assert!(store.set(
            "plugin:check",
            "check",
            "Checker",
            doc_id.0,
            "default",
            probs
        ));

        let roles = active_theme(cx).roles;
        let marks = line_editor_squiggles(
            &store,
            doc_id,
            line_id,
            ProblemField::Text,
            raw.as_bytes(),
            true,
            &roles,
        );
        let summary: Vec<String> = marks
            .iter()
            .map(|m| format!("{}-{} {}", m.from_utf16, m.to_utf16, m.severity_id()))
            .collect();
        assert_eq!(
            summary,
            vec!["5-10 error", "16-21 warning", "29-34 info", "25-28 hint"]
        );
        assert_eq!(marks[0].stroke_colour, roles.danger());
        assert_eq!(marks[1].stroke_colour, roles.warning());
        assert_eq!(marks[2].stroke_colour, roles.accent());
        assert_eq!(marks[3].stroke_colour, roles.muted());
        assert_eq!(marks[3].stroke_style, SquiggleStrokeStyle::Dotted);

        let hovered = squiggle_at_utf16(&marks, 18).expect("hover at 18");
        assert_eq!(hovered.message, "Slang");
        assert_eq!(hovered.source_name, "Checker");
        assert_eq!(hovered.hover_tooltip(), "Slang · Checker");

        assert_eq!(strip_ass_tag_blocks(raw), "Their going to the store");
        let hidden_marks = line_editor_squiggles(
            &store,
            doc_id,
            line_id,
            ProblemField::Text,
            raw.as_bytes(),
            false,
            &roles,
        );
        assert_eq!(hidden_marks[0].from_utf16, 0);
        assert_eq!(hidden_marks[1].from_utf16, 6);

        let edited = format!("So {raw}");
        let stale_marks = line_editor_squiggles(
            &store,
            doc_id,
            line_id,
            ProblemField::Text,
            edited.as_bytes(),
            true,
            &roles,
        );
        assert!(stale_marks.is_empty());
    });
}

// parity: ProblemsUiTests::readingProblemsFollowTheLimitsAndTheSetting
#[gpui::test]
fn reading_problems_follow_the_limits_and_the_setting(cx: &mut TestAppContext) {
    let dir = temp_dir("problems-reading");
    let a40 = "a".repeat(40);
    let b50 = "b".repeat(50);
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc_id, _) = open_ass_in_workspace(
            &env.workspace,
            &dir,
            "reading.ass",
            &build_ass(&["short", &a40, &b50, "one\\Ntwo\\Nthree"]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();

        let panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| p.sync_sources(cx));

        let reading_list = |cx: &gpui::App| -> Vec<String> {
            panel
                .read(cx)
                .problems()
                .of(doc_id.0)
                .into_iter()
                .filter(|h| h.source == READING_SOURCE)
                .map(|h| {
                    let row = lines
                        .iter()
                        .position(|&id| id == h.problem.line)
                        .expect("row");
                    format!(
                        "{} {} {}",
                        row, h.problem.severity as usize, h.problem.message
                    )
                })
                .collect()
        };

        assert_eq!(
            reading_list(cx),
            vec![
                "1 0 Reads at 40 CPS; the limit is 30.",
                "2 0 Reads at 50 CPS; the limit is 30.",
                "2 1 Line 1 has 50 characters; the limit is 43.",
                "3 1 3 line(s); the limit is 2.",
            ]
        );
        assert_eq!(panel.read(cx).problems().name(READING_SOURCE), "Reading");
        for &lid in &lines {
            assert!(env.problems.read(cx).worst_severity(lid).is_none());
        }

        let _ = env
            .settings
            .update(cx, |s, cx| s.set("grid.cpsError", 45i64, cx));
        panel.update(cx, |p, cx| p.sync_sources(cx));
        assert_eq!(reading_list(cx)[0], "1 1 Reads at 40 CPS; the limit is 15.");

        let _ = env
            .settings
            .update(cx, |s, cx| s.set("problems.reading", false, cx));
        panel.update(cx, |p, cx| p.sync_sources(cx));
        assert!(reading_list(cx).is_empty());

        let _ = env
            .settings
            .update(cx, |s, cx| s.set("problems.reading", true, cx));
        panel.update(cx, |p, cx| p.sync_sources(cx));
        assert_eq!(reading_list(cx).len(), 4);
    });
}

// parity: ProblemsUiTests::eachBypassedNodeIsAnInformationOnItsGraphLine
#[gpui::test]
fn each_bypassed_node_is_an_information_on_its_graph_line(cx: &mut TestAppContext) {
    let dir = temp_dir("problems-effects");
    let graph = r#"{"format":1,"nodes":[{"id":"line","type":"units.for_each","fields":{"unit":"line"}},{"id":"k","type":"tags.tag","fields":{"tag":"k","value":30},"bypass":true},{"id":"n","type":"values.number","bypass":true},{"id":"emit","type":"output.emit"}],"wires":[{"from":"line.units","to":"emit.units"},{"from":"k.tags","to":"emit.tags"}]}"#;
    let comment_line = format!("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,graph fx,{graph}");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc_id, _) = open_ass_in_workspace(
            &env.workspace,
            &dir,
            "effects.ass",
            &build_ass(&["first", &comment_line]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();

        let panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| p.sync_sources(cx));

        let effects: Vec<_> = panel
            .read(cx)
            .problems()
            .of(doc_id.0)
            .into_iter()
            .filter(|h| h.source == EFFECTS_SOURCE)
            .map(|h| h.problem)
            .collect();
        assert_eq!(effects.len(), 2);
        for p in &effects {
            assert_eq!(p.line, lines[1]);
            assert_eq!(p.severity, ProblemSeverity::Info);
            assert_eq!(p.code, "bypassed");
        }
        assert_eq!(effects[0].message, "“k” bypassed: passes before through");
        assert_eq!(effects[1].message, "“n” bypassed: passes nothing through");
        let (from, to) = (effects[0].from.unwrap(), effects[0].to.unwrap());
        let units: Vec<u16> = graph.encode_utf16().collect();
        assert_eq!(String::from_utf16_lossy(&units[from..to]), "k");
        assert_eq!(
            panel.read(cx).problems().name(EFFECTS_SOURCE),
            "Node effects"
        );
        assert_eq!(
            env.problems.read(cx).worst_severity(lines[1]),
            Some(SeamProblemSeverity::Info)
        );

        let mut held = Problems::new();
        let mut source = EffectsProblemsSource::new();
        source.sync(&[(doc_id, session_entity.read(cx).session())], &mut held);
        let msgs = |h: &Problems| -> Vec<String> {
            h.of(doc_id.0)
                .into_iter()
                .map(|x| x.problem.message)
                .collect()
        };
        let both = vec![effects[0].message.clone(), effects[1].message.clone()];
        assert_eq!(msgs(&held), both);

        session_entity.update(cx, |doc, cx| {
            assert!(doc.edit_draft_text(lines[0], b"second".to_vec(), cx));
            assert!(doc.commit_draft(cx));
        });
        source.sync(&[(doc_id, session_entity.read(cx).session())], &mut held);
        assert_eq!(msgs(&held), both);

        let kept = graph.replace(
            r#""type":"values.number","bypass":true"#,
            r#""type":"values.number""#,
        );
        session_entity.update(cx, |doc, cx| {
            assert!(doc.edit_draft_text(lines[1], kept.into_bytes(), cx));
            assert!(doc.commit_draft(cx));
        });
        source.sync(&[(doc_id, session_entity.read(cx).session())], &mut held);
        assert_eq!(msgs(&held), vec![both[0].clone()]);
    });
}

// parity: ShellTest::qcNotesPanelSaysWhenTheFileCantKeepNotes
#[gpui::test]
fn qc_notes_panel_says_when_the_file_cant_keep_notes(cx: &mut TestAppContext) {
    let dir = temp_dir("qc-srt");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_srt_in_workspace(&env.workspace, &dir, "qc-notes.srt", &["one"], cx);
        let panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            assert!(!p.open_add_qc_note_editor(1000, cx));
            assert!(!p.qc_add_editor().visible);
            assert!(!p.can_keep_qc_notes(cx));
            assert_eq!(p.qc_empty_reason(cx), Some(QC_UNSUPPORTED_REASON));
            assert!(!p.add_qc_note(1000, "General", "too late", cx));
        });

        open_ass_in_workspace(
            &env.workspace,
            &dir,
            "qc-notes.ass",
            &build_ass(&["one"]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        assert_eq!(
            session_entity.read(cx).document().parts().format,
            SubtitleFormat::Ass
        );
        panel.update(cx, |p, cx| {
            assert!(p.can_keep_qc_notes(cx));
            assert!(p.qc_empty_reason(cx).is_none());
            assert!(p.add_qc_note(1000, "General", "too late", cx));
        });
        assert_eq!(
            document_qc_notes(session_entity.read(cx).document()).len(),
            1
        );
    });
}

// parity: ShellTest::qcNotesMenuDeletesAllNotesInItsOwnGroupAfterAsking
#[gpui::test]
fn qc_notes_menu_deletes_all_notes_in_its_own_group_after_asking(cx: &mut TestAppContext) {
    let dir = temp_dir("qc-delete-all");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(
            &env.workspace,
            &dir,
            "qc-menu.ass",
            &build_ass(&["first"]),
            cx,
        );
        let panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            assert!(p.add_qc_note(1000, "General", "one", cx));
            assert!(p.add_qc_note(1500, "General", "two", cx));
            p.set_clipboard_text("not notes", cx);
            assert!(!p.clipboard_has_notes());
            assert_eq!(
                p.qc_panel_menu_items(cx),
                vec![
                    "Import notes file…",
                    "Import notes from the clipboard… (off)",
                    "Export notes…",
                    "Mark all as not done (off)",
                    "|",
                    "Delete all notes…",
                    "|",
                    "Move panel…",
                ]
            );

            assert!(p.request_delete_all_qc_notes(cx));
            let prompt = p.delete_all_prompt().expect("prompt");
            assert_eq!(prompt.title, "Delete all notes");
            assert_eq!(prompt.message, "Delete all 2 QC note(s) from this file?");
            assert_eq!(prompt.confirm_label, "Delete all");
            assert!(!p.answer_delete_all_prompt("cancel", cx));
            assert_eq!(p.qc_notes_total(cx), 2);

            assert!(p.request_delete_all_qc_notes(cx));
            assert!(p.answer_delete_all_prompt("delete", cx));
            assert_eq!(p.qc_notes_total(cx), 0);
        });
    });
}

// parity: ShellTest::qcNotesPanelKeepsNotesInTheFile
#[gpui::test]
fn qc_notes_panel_keeps_notes_in_the_file(cx: &mut TestAppContext) {
    let dir = temp_dir("qc-keep");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(
            &env.workspace,
            &dir,
            "qc.ass",
            &build_ass(&["first", "second"]),
            cx,
        );
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            assert!(p.open_add_qc_note_editor(3200, cx));
            let ed = p.qc_add_editor();
            assert!(ed.visible);
            assert!(ed.focused);
            assert_eq!(ed.time_text, "0:00:03.20");
            assert_eq!(ed.cancel_tooltip, "Cancel (Esc)");
            assert_eq!(ed.save_tooltip, "Add note (Ctrl+Enter)");
            p.set_add_editor_text("Too late", cx);
            assert!(p.commit_add_qc_note_editor(cx));
            assert!(!p.qc_add_editor().visible);
            assert_eq!(p.qc_notes_total(cx), 1);
        });
        assert_eq!(
            document_qc_notes(session_entity.read(cx).document()),
            vec![QcNote {
                ms: 3200,
                section: b"General".to_vec(),
                done: false,
                text: b"Too late".to_vec(),
            }]
        );
    });
}
