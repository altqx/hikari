use hikari_ass::load_ass;
use hikari_automation::{
    CompletionItem, DiagnosticSeverity, HeldLanguageProblem, HoverText, LanguageField,
    LanguageProblemFix, LanguageProblemsStore, LanguageRequest, LanguageServerConfig,
    LanguageServerLimits, LanguageServerState, LanguageServers, LanguageServersWiring,
    LspProcessSpec, OpenDocument, ProblemEdit, RegisteredLanguageServer, ServerScope,
    StoppedLanguageServer, TagHandling, blank_tags, diagnostic_problems, quick_fix,
    server_completions, server_hover, server_text,
};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_seams::ProblemMarkersStore;
use hikari_subtitle::LineId;
use serde_json::{Value as JsonValue, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const THREE: &str = "[Events]\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a {\\i1}bad\\Nend\n\
Comment: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,bad note\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,\u{00E9}\u{1F600} bad\n";

fn test_lsp_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-test-lsp"))
}

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn at(line: i64, character: i64) -> JsonValue {
    json!({ "line": line, "character": character })
}

fn diag(
    start: JsonValue,
    end: JsonValue,
    severity: JsonValue,
    code: JsonValue,
    message: &str,
) -> JsonValue {
    json!({
        "range": { "start": start, "end": end },
        "severity": severity,
        "code": code,
        "message": message,
    })
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

struct TestEnv {
    problems: Arc<LanguageProblemsStore>,
    log: Arc<Mutex<Vec<String>>>,
    servers: Arc<Mutex<Vec<RegisteredLanguageServer>>>,
    args: Arc<Mutex<Vec<String>>>,
    program: Arc<Mutex<PathBuf>>,
    session: Arc<Mutex<DocumentSession>>,
    open: Arc<Mutex<bool>>,
    editing: Arc<Mutex<Option<LineId>>>,
    state_changes: Arc<AtomicUsize>,
}

impl TestEnv {
    fn new() -> Self {
        let config = LanguageServerConfig {
            id: "prose".to_owned(),
            title: "Prose".to_owned(),
            scope: ServerScope::Document,
            tags: TagHandling::Blank,
            fields: vec!["text".to_owned()],
            language_id: "plaintext".to_owned(),
            initialization_options: json!({ "mode": "strict" }),
        };
        let entry = RegisteredLanguageServer {
            owner: "tester".to_owned(),
            owner_title: "Tester".to_owned(),
            config,
            revision: 1,
        };
        Self {
            problems: Arc::new(LanguageProblemsStore::new()),
            log: Arc::new(Mutex::new(Vec::new())),
            servers: Arc::new(Mutex::new(vec![entry])),
            args: Arc::new(Mutex::new(Vec::new())),
            program: Arc::new(Mutex::new(test_lsp_exe())),
            session: Arc::new(Mutex::new(DocumentSession::new(load_doc(THREE), false))),
            open: Arc::new(Mutex::new(true)),
            editing: Arc::new(Mutex::new(None)),
            state_changes: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn build(&self) -> LanguageServers {
        let limits = LanguageServerLimits {
            sync_ms: 10,
            ..Default::default()
        };

        let servers = self.servers.clone();
        let program = self.program.clone();
        let args = self.args.clone();
        let log = self.log.clone();
        let session = self.session.clone();
        let open = self.open.clone();
        let editing = self.editing.clone();
        let state_changes = self.state_changes.clone();

        LanguageServers::with_limits(
            LanguageServersWiring {
                servers: Some(Arc::new(move || servers.lock().unwrap().clone())),
                start: Some(Arc::new(move |_owner, _server| {
                    Ok(LspProcessSpec {
                        program: program.lock().unwrap().clone(),
                        args: args.lock().unwrap().clone(),
                        env: Vec::new(),
                        cwd: None,
                    })
                })),
                settings: Some(Arc::new(|_| json!({ "style": { "level": "high" } }))),
                log: Some(Arc::new(move |_, line| {
                    log.lock().unwrap().push(line.to_owned());
                })),
                open: Some(Arc::new(move || {
                    if !*open.lock().unwrap() {
                        return Vec::new();
                    }
                    let s = session.lock().unwrap();
                    vec![OpenDocument {
                        id: 1,
                        revision: s.revision(),
                        document: s.document().clone(),
                    }]
                })),
                editing: Some(Arc::new(move || {
                    editing.lock().unwrap().map(|line_id| (1, line_id))
                })),
                problems: Some(self.problems.clone()),
                on_states_changed: Some(Arc::new(move || {
                    state_changes.fetch_add(1, Ordering::SeqCst);
                })),
            },
            limits,
        )
    }

    fn held(&self) -> Vec<HeldLanguageProblem> {
        self.problems.of(1)
    }

    fn logged(&self, prefix: &str) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with(prefix))
            .count()
    }

    fn first_logged(&self, prefix: &str) -> String {
        self.log
            .lock()
            .unwrap()
            .iter()
            .find(|l| l.starts_with(prefix))
            .cloned()
            .unwrap_or_default()
    }
}

// parity: LanguageServersTests::tagsAreBlankedToSpacesAndCommentsAreEmptyLines
#[test]
fn tags_are_blanked_to_spaces_and_comments_are_empty_lines() {
    assert_eq!(blank_tags("a {\\i1}b\\Nc\\hd\\ne{x"), "a      b  c  d  e{x");
    let doc = load_doc(THREE);
    let blank = server_text(&doc, LanguageField::Text, TagHandling::Blank);
    assert_eq!(blank.text, "a      bad  end\n\n\u{00E9}\u{1F600} bad");
    assert_eq!(blank.lengths, vec![15, 0, 7]);
    assert_eq!(blank.comments, vec![false, true, false]);
    let kept = server_text(&doc, LanguageField::Text, TagHandling::Keep);
    assert!(kept.text.starts_with("a {\\i1}bad\\Nend\n\n"));
}

// parity: LanguageServersTests::diagnosticsLandOnTheirLineAndRunningPastItEndWithIt
#[test]
fn diagnostics_land_on_their_line_and_running_past_it_end_with_it() {
    let doc = load_doc(THREE);
    let text = server_text(&doc, LanguageField::Text, TagHandling::Blank);
    let diagnostics = vec![
        diag(at(0, 7), at(0, 10), json!(2), json!("Bad"), "Avoid bad"),
        diag(
            at(1, 0),
            at(1, 3),
            json!(1),
            JsonValue::Null,
            "on a Comment",
        ),
        diag(at(2, 4), at(3, 1), json!(3), json!(7), "runs on"),
        diag(
            at(2, 99),
            at(2, 120),
            json!(4),
            JsonValue::Null,
            "past the end",
        ),
        diag(
            at(5, 0),
            at(5, 1),
            json!(1),
            JsonValue::Null,
            "no such Line",
        ),
        diag(at(0, 0), at(0, 1), json!(1), JsonValue::Null, ""),
    ];
    let problems = diagnostic_problems(&diagnostics, &text, LanguageField::Text);
    assert_eq!(problems.len(), 3);
    assert_eq!(problems[0].line, text.lines[0]);
    assert_eq!(problems[0].from, Some(7));
    assert_eq!(problems[0].to, Some(10));
    assert_eq!(problems[0].severity, DiagnosticSeverity::Warning);
    assert_eq!(problems[0].code, "Bad");
    assert_eq!(problems[0].message, "Avoid bad");
    assert_eq!(problems[0].against, text.fields[0]);
    assert_eq!(problems[1].line, text.lines[2]);
    assert_eq!(problems[1].from, Some(4));
    assert_eq!(problems[1].to, Some(7));
    assert_eq!(problems[1].severity, DiagnosticSeverity::Info);
    assert_eq!(problems[1].code, "7");
    assert_eq!(problems[2].from, Some(7));
    assert_eq!(problems[2].to, Some(7));
    assert_eq!(problems[2].severity, DiagnosticSeverity::Hint);
}

// parity: LanguageServersTests::aServerSeesTheDocumentAndItsDiagnosticsBecomeProblems
#[test]
fn a_server_sees_the_document_and_its_diagnostics_become_problems() {
    let env = TestEnv::new();
    let ls = env.build();
    ls.servers_changed();
    assert!(wait_until(Duration::from_secs(10), || env.held().len() == 2));
    assert_eq!(ls.state("tester", "prose"), LanguageServerState::Running);

    let (first_id, third_id, rev) = {
        let s = env.session.lock().unwrap();
        let lines: Vec<_> = s.document().lines().collect();
        (lines[0].id, lines[2].id, s.revision())
    };
    let problems = env.held();
    assert_eq!(problems[0].source, "plugin:tester/prose");
    assert_eq!(env.problems.name("plugin:tester/prose"), "Prose");
    assert_eq!(problems[0].problem.line, first_id);
    assert_eq!(problems[0].problem.from, Some(7));
    assert_eq!(problems[1].problem.line, third_id);
    assert_eq!(problems[1].problem.from, Some(4));

    let mut seam_store = ProblemMarkersStore::new();
    env.problems.sync_into_seam_store(1, rev, &mut seam_store);
    assert_eq!(seam_store.snapshot().total_count(), 2);

    assert!(wait_until(Duration::from_secs(10), || env.logged("init ") == 1));
    let init = env.first_logged("init ");
    assert!(
        init.contains("\"positionEncodings\":[\"utf-16\"]"),
        "{init}"
    );
    assert!(
        init.contains("\"initializationOptions\":{\"mode\":\"strict\"}"),
        "{init}"
    );
    assert!(wait_until(Duration::from_secs(10), || env
        .logged("answer ")
        == 1));
    let answer = env.first_logged("answer ");
    assert!(
        answer.contains("\"result\":[{\"level\":\"high\"},{\"style\":{\"level\":\"high\"}}]"),
        "{answer}"
    );
    assert!(wait_until(Duration::from_secs(5), || env.logged("ready")
        == 1
        && env.logged("look") == 1
        && env.logged("open ") == 1));
    let opened = env.first_logged("open ");
    assert!(
        opened.starts_with(&format!(
            "open hikari://document/1/text {rev} a      bad  end"
        )),
        "{opened}"
    );

    {
        let mut s = env.session.lock().unwrap();
        assert!(s.edit_draft_text(first_id, b"all good".to_vec()));
        assert!(s.commit_draft());
    }
    ls.sync();
    assert!(wait_until(Duration::from_secs(10), || env.held().len()
        == 1
        && env.logged("change hikari://document/1/text ") == 1));

    *env.open.lock().unwrap() = false;
    ls.sync();
    assert!(env.held().is_empty());
    assert!(wait_until(Duration::from_secs(10), || {
        env.logged("close hikari://document/1/text") == 1
    }));

    *env.open.lock().unwrap() = true;
    ls.sync();
    assert!(wait_until(Duration::from_secs(10), || env.held().len() == 1));
    env.servers.lock().unwrap().clear();
    ls.servers_changed();
    assert!(env.held().is_empty());
    assert!(wait_until(Duration::from_secs(10), || env
        .logged("shutdown")
        == 1));
    assert_eq!(env.logged("init "), 1);
}

// parity: LanguageServersTests::aRenewedServerStartsAfresh
#[test]
fn a_renewed_server_starts_afresh() {
    let env = TestEnv::new();
    let ls = env.build();
    ls.servers_changed();
    assert!(wait_until(Duration::from_secs(10), || env.held().len() == 2));
    env.servers.lock().unwrap()[0].revision = 2;
    ls.servers_changed();
    assert!(wait_until(Duration::from_secs(10), || env.logged("init ") == 2));
    assert!(wait_until(Duration::from_secs(10), || env.held().len() == 2));
    assert!(wait_until(Duration::from_secs(10), || env
        .logged("shutdown")
        == 1));
}

// parity: LanguageServersTests::aCrashingServerStartsAgainThreeTimesThenStops
#[test]
fn a_crashing_server_starts_again_three_times_then_stops() {
    let env = TestEnv::new();
    *env.args.lock().unwrap() = vec!["crash".to_owned()];
    let ls = env.build();
    ls.servers_changed();
    assert!(wait_until(Duration::from_secs(15), || {
        ls.state("tester", "prose") == LanguageServerState::Stopped
    }));
    assert_eq!(env.logged("init "), 4);
    assert_eq!(env.logged("Prose stopped: "), 4);
    assert!(!ls.stopped_reason("tester", "prose").is_empty());
    assert!(env.held().is_empty());

    ls.sync();
    assert_eq!(env.logged("init "), 4);
    ls.start_again("tester", "prose");
    assert_ne!(ls.state("tester", "prose"), LanguageServerState::Stopped);
    assert!(wait_until(Duration::from_secs(15), || {
        ls.state("tester", "prose") == LanguageServerState::Stopped
    }));
    assert_eq!(env.logged("init "), 8);
    assert!(env.state_changes.load(Ordering::SeqCst) > 0);
    let stopped = ls.stopped("tester");
    assert_eq!(stopped.len(), 1);
    assert_eq!(
        stopped[0],
        StoppedLanguageServer {
            server: "prose".to_owned(),
            title: "Prose".to_owned(),
            reason: ls.stopped_reason("tester", "prose"),
        }
    );
    assert!(ls.stopped("other").is_empty());
}

// parity: LanguageServersTests::aQuickFixStaysInItsLineAndOutOfBlankedTags
#[test]
fn a_quick_fix_stays_in_its_line_and_out_of_blanked_tags() {
    let doc = load_doc(THREE);
    let text = server_text(&doc, LanguageField::Text, TagHandling::Blank);
    let uri = "u";
    let change = |line: i64, from: i64, to_line: i64, to: i64, insert: &str| {
        json!({
            "range": { "start": at(line, from), "end": at(to_line, to) },
            "newText": insert,
        })
    };
    let action = |edits: Vec<JsonValue>, target_uri: &str| {
        json!({
            "title": "Fix",
            "kind": "quickfix",
            "edit": { "changes": { target_uri: edits } },
        })
    };
    let fix = |a: &JsonValue, line: usize, tags: TagHandling| quick_fix(a, uri, &text, line, tags);

    let good = fix(
        &action(vec![change(0, 7, 0, 10, "good")], uri),
        0,
        TagHandling::Blank,
    )
    .expect("valid fix");
    assert_eq!(good.title, "Fix");
    assert_eq!(
        good.edits,
        vec![ProblemEdit {
            from: 7,
            to: 10,
            text: "good".to_owned()
        }]
    );
    assert!(
        fix(
            &action(vec![change(0, 3, 0, 4, "x")], uri),
            0,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(0, 3, 0, 4, "x")], uri),
            0,
            TagHandling::Keep
        )
        .is_some()
    );
    assert!(
        fix(
            &action(vec![change(0, 10, 0, 10, "!")], uri),
            0,
            TagHandling::Blank
        )
        .is_some()
    );
    assert!(
        fix(
            &action(vec![change(0, 11, 0, 11, "!")], uri),
            0,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(0, 7, 1, 0, "")], uri),
            0,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(2, 4, 2, 7, "good")], uri),
            0,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(0, 7, 0, 10, "a\nb")], uri),
            0,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(0, 7, 0, 16, "good")], uri),
            0,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(0, 7, 0, 10, "good")], "other"),
            0,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(1, 0, 1, 0, "x")], uri),
            1,
            TagHandling::Blank
        )
        .is_none()
    );
    assert!(
        fix(
            &action(vec![change(0, 7, 0, 9, "x"), change(0, 8, 0, 10, "y")], uri),
            0,
            TagHandling::Blank
        )
        .is_none()
    );

    let mut with_cmd = action(vec![change(0, 7, 0, 10, "good")], uri);
    with_cmd
        .as_object_mut()
        .unwrap()
        .insert("command".to_owned(), json!({ "command": "x" }));
    assert!(fix(&with_cmd, 0, TagHandling::Blank).is_none());

    let mut refactor = action(vec![change(0, 7, 0, 10, "good")], uri);
    refactor
        .as_object_mut()
        .unwrap()
        .insert("kind".to_owned(), json!("refactor"));
    assert!(fix(&refactor, 0, TagHandling::Blank).is_none());

    let doc_changes = json!({
        "title": "Both",
        "kind": "quickfix.style",
        "edit": {
            "documentChanges": [{
                "textDocument": { "uri": uri, "version": 1 },
                "edits": [change(0, 13, 0, 15, "ND"), change(0, 0, 0, 1, "A")],
            }]
        }
    });
    let both = fix(&doc_changes, 0, TagHandling::Blank).expect("doc changes fix");
    assert_eq!(
        both,
        LanguageProblemFix {
            title: "Both".to_owned(),
            edits: vec![
                ProblemEdit {
                    from: 0,
                    to: 1,
                    text: "A".to_owned()
                },
                ProblemEdit {
                    from: 13,
                    to: 15,
                    text: "ND".to_owned()
                },
            ],
        }
    );
}

// parity: LanguageServersTests::completionsAndHoversReadWhatServersAnswer
#[test]
fn completions_and_hovers_read_what_servers_answer() {
    let text = "say \\fa hello";
    let list = json!({
        "isIncomplete": false,
        "items": [
            { "label": "hello", "sortText": "b" },
            {
                "label": "fad",
                "sortText": "a",
                "insertTextFormat": 2,
                "detail": "Fade",
                "textEdit": {
                    "newText": "\\fad(${1:200})",
                    "range": { "start": at(3, 4), "end": at(3, 7) }
                }
            },
            {
                "label": "elsewhere",
                "textEdit": {
                    "newText": "x",
                    "range": { "start": at(4, 0), "end": at(4, 0) }
                }
            },
            { "label": "" }
        ]
    });
    let items = server_completions(&list, 3, text, 10, "Prose");
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0],
        CompletionItem {
            label: "fad".to_owned(),
            insert: "\\fad(${1:200})".to_owned(),
            detail: "Fade".to_owned(),
            source: "Prose".to_owned(),
            from: 4,
            to: 7,
            snippet: true,
        }
    );
    assert_eq!(
        items[1],
        CompletionItem {
            label: "hello".to_owned(),
            insert: "hello".to_owned(),
            detail: String::new(),
            source: "Prose".to_owned(),
            from: 8,
            to: 10,
            snippet: false,
        }
    );
    assert_eq!(
        server_completions(&json!([{ "label": "x" }]), 0, text, 0, "").len(),
        1
    );

    let hover = server_hover(
        &json!({
            "contents": { "kind": "markdown", "value": "Fade" },
            "range": { "start": at(3, 4), "end": at(3, 7) }
        }),
        3,
        text,
        5,
        "Prose",
    )
    .expect("hover");
    assert_eq!(
        hover,
        HoverText {
            contents: "Fade".to_owned(),
            source: "Prose".to_owned(),
            from: 4,
            to: 7,
        }
    );
    let word = server_hover(
        &json!({ "contents": ["one", { "value": "two" }] }),
        3,
        text,
        10,
        "",
    )
    .expect("word hover");
    assert_eq!(
        word,
        HoverText {
            contents: "one\n\ntwo".to_owned(),
            source: String::new(),
            from: 8,
            to: 13,
        }
    );
    assert!(server_hover(&json!({ "contents": "" }), 3, text, 0, "").is_none());
}

// parity: LanguageServersTests::aServerFixesCompletesAndHovers
#[test]
fn a_server_fixes_completes_and_hovers() {
    let env = TestEnv::new();
    let ls = env.build();
    ls.servers_changed();
    assert!(wait_until(Duration::from_secs(10), || {
        let h = env.held();
        h.len() == 2 && !h[0].problem.fixes.is_empty() && !h[1].problem.fixes.is_empty()
    }));
    let problems = env.held();
    assert_eq!(problems[0].problem.fixes.len(), 2);
    assert_eq!(problems[0].problem.fixes[0].title, "Use good");
    assert_eq!(
        problems[0].problem.fixes[0].edits,
        vec![ProblemEdit {
            from: 7,
            to: 10,
            text: "good".to_owned()
        }]
    );
    assert_eq!(problems[0].problem.fixes[1].title, "Into the start");
    assert_eq!(
        problems[1].problem.fixes[0].edits,
        vec![ProblemEdit {
            from: 4,
            to: 7,
            text: "good".to_owned()
        }]
    );
    assert!(wait_until(Duration::from_secs(5), || {
        env.logged("actions hikari://document/1/text ") == 2
    }));

    assert_eq!(ls.triggers("text"), vec!["\\"]);
    assert!(ls.triggers("translation").is_empty());
    assert!(ls.hovers("text"));
    assert!(!ls.hovers("translation"));

    let (second_id, third_id, third_field) = {
        let s = env.session.lock().unwrap();
        let lines: Vec<_> = s.document().lines().collect();
        (
            lines[1].id,
            lines[2].id,
            String::from_utf8_lossy(&lines[2].text).into_owned(),
        )
    };

    let (tx, rx) = mpsc::channel();
    ls.complete(
        &LanguageRequest {
            document: 1,
            line: third_id.0,
            field: "text".to_owned(),
            text: third_field.clone(),
            offset: 4,
            trigger: "\\".to_owned(),
        },
        Box::new(move |items| {
            let _ = tx.send(items);
        }),
    );
    let items = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("completions");
    assert!(wait_until(Duration::from_secs(5), || {
        env.logged("complete hikari://document/1/text 2 4 '\\'") == 1
    }));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].label, "\\fad");
    assert_eq!(items[0].from, 3);
    assert_eq!(items[0].to, 4);
    assert!(items[0].snippet);
    assert_eq!(items[1].label, "zebra");
    assert_eq!(items[1].source, "Prose");

    let (tx, rx) = mpsc::channel();
    ls.complete(
        &LanguageRequest {
            document: 1,
            line: third_id.0,
            field: "text".to_owned(),
            text: third_field.clone(),
            offset: 4,
            trigger: "x".to_owned(),
        },
        Box::new(move |items| {
            let _ = tx.send(items);
        }),
    );
    assert!(rx.recv_timeout(Duration::from_secs(1)).unwrap().is_empty());

    let (tx, rx) = mpsc::channel();
    ls.hover(
        &LanguageRequest {
            document: 1,
            line: third_id.0,
            field: "text".to_owned(),
            text: third_field,
            offset: 5,
            trigger: String::new(),
        },
        Box::new(move |hover| {
            let _ = tx.send(hover);
        }),
    );
    let hover = rx.recv_timeout(Duration::from_secs(5)).expect("hover");
    assert_eq!(
        hover,
        Some(HoverText {
            contents: "hover at 5".to_owned(),
            source: "Prose".to_owned(),
            from: 0,
            to: 3,
        })
    );

    let (tx, rx) = mpsc::channel();
    ls.hover(
        &LanguageRequest {
            document: 1,
            line: second_id.0,
            field: "text".to_owned(),
            text: "bad note".to_owned(),
            offset: 1,
            trigger: String::new(),
        },
        Box::new(move |hover| {
            let _ = tx.send(hover);
        }),
    );
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), None);
}

// parity: LanguageServersTests::aRealTyposServerMarksAndFixesAMisspelling
#[test]
fn a_real_typos_server_marks_and_fixes_a_misspelling() {
    let Ok(typos) = std::env::var("HIKARI_TEST_TYPOS_LSP") else {
        return;
    };
    if typos.is_empty() {
        return;
    }
    let env = TestEnv::new();
    *env.program.lock().unwrap() = PathBuf::from(typos);
    *env.session.lock().unwrap() = DocumentSession::new(
        load_doc("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}teh cat\n"),
        false,
    );
    let ls = env.build();
    ls.servers_changed();
    assert!(wait_until(Duration::from_secs(30), || {
        let h = env.held();
        h.len() == 1 && !h[0].problem.fixes.is_empty()
    }));
    let problems = env.held();
    let problem = &problems[0].problem;
    assert_eq!(problem.from, Some(5));
    assert_eq!(problem.to, Some(8));
    assert_eq!(problem.fixes.len(), 1);
    assert_eq!(problem.fixes[0].title, "the");
    assert_eq!(
        problem.fixes[0].edits,
        vec![ProblemEdit {
            from: 5,
            to: 8,
            text: "the".to_owned()
        }]
    );
}

// parity: LanguageServersTests::aLineScopeServerSeesTheEditedLineAlone
#[test]
fn a_line_scope_server_sees_the_edited_line_alone() {
    let env = TestEnv::new();
    env.servers.lock().unwrap()[0].config.scope = ServerScope::Line;
    let (first_id, third_id, rev) = {
        let s = env.session.lock().unwrap();
        let lines: Vec<_> = s.document().lines().collect();
        (lines[0].id, lines[2].id, s.revision())
    };
    let ls = env.build();
    ls.servers_changed();
    assert_eq!(env.logged("init "), 0);

    *env.editing.lock().unwrap() = Some(first_id);
    ls.sync();
    assert!(wait_until(Duration::from_secs(10), || env.held().len() == 1));
    assert_eq!(env.held()[0].problem.line, first_id);
    assert_eq!(env.held()[0].problem.from, Some(7));
    let uri = format!("hikari://document/1/line/{}/text", first_id.0);
    assert!(wait_until(Duration::from_secs(5), || {
        env.logged(&format!("open {uri} {rev} a      bad  end")) == 1
    }));

    *env.editing.lock().unwrap() = Some(third_id);
    ls.sync();
    assert!(wait_until(Duration::from_secs(10), || {
        env.logged(&format!("close {uri}")) == 1
    }));
    assert!(wait_until(Duration::from_secs(10), || {
        let h = env.held();
        h.len() == 1 && h[0].problem.line == third_id
    }));
    assert_eq!(env.held()[0].problem.from, Some(4));

    *env.editing.lock().unwrap() = None;
    ls.sync();
    assert!(env.held().is_empty());
    let third_uri = format!("hikari://document/1/line/{}/text", third_id.0);
    assert!(wait_until(Duration::from_secs(10), || {
        env.logged(&format!("close {third_uri}")) == 1
    }));
    assert_eq!(env.logged("init "), 1);
}
