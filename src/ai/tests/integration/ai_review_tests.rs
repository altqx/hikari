use hikari_ai::ai_review::{AiReview, ItemKind, ReviewSessions, ReviewTarget};
use hikari_api::{AiReviewHost, Api, ApiHost, Caller, DocumentHost, StagedFile, WorkspaceDocument};
use hikari_ass::load_ass;
use hikari_document::{
    Command, ContentId, DocumentId, DocumentSession, DocumentTime, Line, LineId, Selection,
    SharedLine, SubtitleDocument, same_line_fields,
};
use hikari_subtitle::{
    AttachmentKind, attachment_name, attachments, decode_styles, style_raw_fields,
};
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

const SCRIPT: &[u8] = concat!(
    "[Script Info]\n",
    "Title: Ep01\n",
    "\n",
    "[V4+ Styles]\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, ",
    "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, ",
    "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,",
    "100,0,0,1,2,2,2,10,10,10,1\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,Mio,0,0,0,,one\n",
    "Dialogue: 0,0:00:03.00,0:00:04.00,Default,Haru,0,0,0,,two\n",
    "Dialogue: 0,0:00:05.00,0:00:06.00,Default,Mio,0,0,0,,three\n",
    "Dialogue: 0,0:00:07.00,0:00:08.00,Default,Haru,0,0,0,,four\n",
)
.as_bytes();

const DOC: DocumentId = DocumentId(1);
const OTHER: DocumentId = DocumentId(2);

fn load_session() -> DocumentSession {
    DocumentSession::from_loaded(load_ass(SCRIPT))
}

fn line(session: &DocumentSession, id: LineId) -> &Line {
    session
        .document()
        .line(id)
        .map(|l| &**l)
        .expect("line exists")
}

fn texts(session: &DocumentSession) -> Vec<Vec<u8>> {
    session.document().lines().map(|l| l.text.clone()).collect()
}

fn edit_line(doc: &mut SubtitleDocument, id: LineId, f: impl FnOnce(&mut Line)) -> bool {
    let Some(existing) = doc.line(id) else {
        return false;
    };
    let mut updated = (**existing).clone();
    f(&mut updated);
    updated.edited = true;
    updated.change_version += 1;
    doc.replace_line(SharedLine::new(updated))
}

fn set_line_text(doc: &mut SubtitleDocument, id: LineId, text: &[u8]) -> bool {
    edit_line(doc, id, |line| line.text = text.to_vec())
}

struct SessionPair {
    session: DocumentSession,
    other: DocumentSession,
}

impl ReviewSessions for SessionPair {
    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        if id == DOC {
            Some(&self.session)
        } else if id == OTHER {
            Some(&self.other)
        } else {
            None
        }
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        if id == DOC {
            Some(&mut self.session)
        } else if id == OTHER {
            Some(&mut self.other)
        } else {
            None
        }
    }
}

struct Fixture {
    sessions: SessionPair,
    review: AiReview,
    l1: LineId,
    l2: LineId,
    l3: LineId,
    l4: LineId,
}

impl Fixture {
    fn new() -> Self {
        Self {
            sessions: SessionPair {
                session: load_session(),
                other: load_session(),
            },
            review: AiReview::new(),
            l1: LineId(1),
            l2: LineId(2),
            l3: LineId(3),
            l4: LineId(4),
        }
    }

    fn ai_on(
        &mut self,
        doc: DocumentId,
        name: &str,
        caller: &str,
        apply: impl FnOnce(&mut SubtitleDocument) -> bool,
    ) {
        let session = self.sessions.session_mut(doc).unwrap();
        let before = session.document().clone();
        let previous = session.content_id();
        let command = Command::new(
            name.as_bytes().to_vec(),
            session.revision(),
            BTreeSet::new(),
            false,
            apply,
        );
        assert!(session.run(command).is_ok());
        let label = if caller == "ai" { "AI" } else { "Claude Code" };
        self.review
            .record(doc, caller, label, name, &before, previous, session);
    }

    fn ai(&mut self, name: &str, apply: impl FnOnce(&mut SubtitleDocument) -> bool) {
        self.ai_on(DOC, name, "ai", apply);
    }

    fn user(&mut self, id: LineId, text: &[u8]) {
        let mut touches = BTreeSet::new();
        touches.insert(id);
        let text = text.to_vec();
        let command = Command::new(
            b"Edit Line".to_vec(),
            self.sessions.session.revision(),
            touches,
            false,
            move |d: &mut SubtitleDocument| set_line_text(d, id, &text),
        );
        assert!(self.sessions.session.run(command).is_ok());
    }
}

#[test]
fn an_applied_change_waits_per_line_and_undo_restores_the_exact_line() {
    let mut f = Fixture::new();
    let original = line(&f.sessions.session, f.l2).clone();
    let (l2, l3) = (f.l2, f.l3);
    f.ai("Shortened 2 Lines", |d| {
        edit_line(d, l2, |l| {
            l.text = b"2".to_vec();
            l.end.value = DocumentTime::from_microseconds(2_500_000);
        }) && set_line_text(d, l3, b"3")
    });
    assert_eq!(f.review.changes(DOC).len(), 1);
    assert_eq!(f.review.changes(DOC)[0].name, "Shortened 2 Lines");
    assert_eq!(f.review.pending_lines(DOC, &f.sessions.session), 2);

    let pending = f.review.pending(DOC, &f.sessions.session);
    assert_eq!(pending.len(), 2);
    assert_eq!(
        f.review.undo(
            DOC,
            &mut f.sessions.session,
            ReviewTarget {
                change: Some(pending[0].change),
                item: Some(pending[0].item),
                line: None,
            },
            false,
        ),
        Ok(true)
    );
    let restored = line(&f.sessions.session, f.l2);
    assert!(same_line_fields(restored, &original));
    assert_eq!(restored.change_version, original.change_version);
    assert_eq!(restored.edited, original.edited);
    assert_eq!(
        f.sessions.session.history_steps().last().unwrap().name,
        b"Undo AI change to Line 2"
    );
    assert_eq!(line(&f.sessions.session, f.l3).text, b"3");
    assert_eq!(f.review.pending_lines(DOC, &f.sessions.session), 1);
}

#[test]
fn keep_clears_the_marks_without_a_step() {
    let mut f = Fixture::new();
    let l1 = f.l1;
    f.ai("Edit", |d| set_line_text(d, l1, b"1"));
    let steps = f.sessions.session.history_size();
    f.review
        .keep(DOC, &f.sessions.session, ReviewTarget::default());
    assert!(f.review.pending(DOC, &f.sessions.session).is_empty());
    assert_eq!(f.sessions.session.history_size(), steps);
    assert_eq!(line(&f.sessions.session, f.l1).text, b"1");
}

#[test]
fn inserted_deleted_and_moved_lines_come_back_in_place() {
    let mut f = Fixture::new();
    let (l1, l2, l3, l4) = (f.l1, f.l2, f.l3, f.l4);
    let mut added = line(&f.sessions.session, l1).clone();
    added.text = b"new".to_vec();
    let added = SharedLine::new(added);
    f.ai("Rearranged", |d| {
        d.insert_line_after(l1, &added).is_some() && d.remove_line(l3) && d.move_line(l4, Some(l2))
    });
    assert_eq!(
        texts(&f.sessions.session),
        vec![
            b"one".to_vec(),
            b"new".to_vec(),
            b"four".to_vec(),
            b"two".to_vec()
        ]
    );
    let change_id = f.review.changes(DOC)[0].id;
    assert_eq!(
        f.review.undo(
            DOC,
            &mut f.sessions.session,
            ReviewTarget {
                change: Some(change_id),
                item: None,
                line: None,
            },
            false,
        ),
        Ok(true)
    );
    assert_eq!(
        texts(&f.sessions.session),
        vec![
            b"one".to_vec(),
            b"two".to_vec(),
            b"three".to_vec(),
            b"four".to_vec()
        ]
    );
    assert_eq!(
        f.sessions.session.history_steps().last().unwrap().name,
        b"Undo AI: Rearranged"
    );
    assert!(f.review.pending(DOC, &f.sessions.session).is_empty());
}

#[test]
fn a_line_back_from_an_undone_deletion_keeps_its_earlier_changes_in_review() {
    let mut f = Fixture::new();
    let (l2, l4) = (f.l2, f.l4);
    let first = f.review.begin_turn("ai", "Reword", 0);
    f.ai("Reword", |d| {
        set_line_text(d, l2, b"2") && set_line_text(d, l4, b"4")
    });
    f.review.begin_turn("ai", "Cut", 0);
    f.ai("Cut", |d| d.remove_line(l2) && d.remove_line(l4));
    let cut = ReviewTarget {
        change: Some(f.review.changes(DOC)[1].id),
        ..ReviewTarget::default()
    };
    assert_eq!(
        f.review.undo(DOC, &mut f.sessions.session, cut, false),
        Ok(true)
    );
    assert_eq!(
        texts(&f.sessions.session),
        [&b"one"[..], b"2", b"three", b"4"]
    );
    assert_eq!(f.review.pending_lines(DOC, &f.sessions.session), 2);

    assert_eq!(f.review.restore(first, &mut f.sessions, false), Ok(1));
    assert_eq!(
        texts(&f.sessions.session),
        [&b"one"[..], b"two", b"three", b"four"]
    );
}

#[test]
fn style_and_script_info_changes_are_items_too() {
    let mut f = Fixture::new();
    f.ai("Signs", |d| {
        let mut styles = decode_styles(d);
        styles[0].fontsize = b"54".to_vec();
        d.edit_style(0, style_raw_fields(&styles[0]))
            && d.set_script_info(b"Title", b"Episode 1".to_vec())
    });
    let pending = f.review.pending(DOC, &f.sessions.session);
    assert_eq!(pending.len(), 2);
    assert_eq!(f.review.pending_lines(DOC, &f.sessions.session), 0);
    assert_eq!(
        f.review
            .undo(DOC, &mut f.sessions.session, ReviewTarget::default(), false),
        Ok(true)
    );
    assert_eq!(
        decode_styles(f.sessions.session.document())[0].fontsize,
        b"48"
    );
    assert_eq!(
        f.sessions.session.document().script_info(b"Title"),
        Some(&b"Ep01"[..])
    );
    assert_eq!(
        f.sessions.session.history_steps().last().unwrap().name,
        b"Undo all AI changes"
    );
}

#[test]
fn a_user_edit_between_writes_starts_a_new_turn_and_marks_its_step() {
    let mut f = Fixture::new();
    let (l1, l2, l3, l4) = (f.l1, f.l2, f.l3, f.l4);
    f.ai("A", |d| set_line_text(d, l1, b"1"));
    f.ai("B", |d| set_line_text(d, l2, b"2"));
    f.user(l3, b"3");
    f.ai("C", |d| set_line_text(d, l4, b"4"));
    let changes = f.review.changes(DOC);
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0].turn, changes[1].turn);
    assert_ne!(changes[1].turn, changes[2].turn);
    assert_eq!(f.review.turn(changes[2].turn).unwrap().number, 2);
    let steps = [
        (changes[0].step, Some(1)),
        (changes[1].step, None),
        (changes[2].step, Some(2)),
    ];
    assert_eq!(f.review.ai_steps(DOC), HashMap::from(steps));
}

#[test]
fn restoring_a_checkpoint_undoes_kept_changes_in_every_tab() {
    let mut f = Fixture::new();
    let (l1, l2, l3) = (f.l1, f.l2, f.l3);
    let first = f.review.begin_turn("ai", "Fix typos", 0);
    f.ai("Typos", |d| set_line_text(d, l1, b"1"));
    let second = f.review.begin_turn("ai", "Tighten", 0);
    f.ai("Tighten", |d| set_line_text(d, l2, b"2"));
    f.ai_on(OTHER, "Tighten", "ai", |d| set_line_text(d, l3, b"3"));
    f.review
        .keep(DOC, &f.sessions.session, ReviewTarget::default());
    f.user(l2, b"2!");

    let plan = f.review.checkpoint(second, &f.sessions);
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].lines, 1);
    assert_eq!(plan[0].edited_since, vec![l2]);

    assert_eq!(f.review.restore(second, &mut f.sessions, false), Ok(1));
    assert_eq!(line(&f.sessions.session, l2).text, b"2!");
    assert_eq!(line(&f.sessions.other, l3).text, b"three");
    assert_eq!(
        f.sessions.other.history_steps().last().unwrap().name,
        b"Restore checkpoint before turn 2"
    );

    assert_eq!(f.review.restore(first, &mut f.sessions, true), Ok(1));
    assert_eq!(
        texts(&f.sessions.session),
        vec![
            b"one".to_vec(),
            b"two".to_vec(),
            b"three".to_vec(),
            b"four".to_vec()
        ]
    );
}

#[test]
fn another_caller_gets_its_own_turn_and_label() {
    let mut f = Fixture::new();
    let (l1, l2) = (f.l1, f.l2);
    f.ai("A", |d| set_line_text(d, l1, b"1"));
    f.ai_on(DOC, "Fixed overlaps", "mcp:claude", |d| {
        set_line_text(d, l2, b"2")
    });
    let changes = f.review.changes(DOC);
    assert_eq!(changes.len(), 2);
    assert_ne!(changes[0].turn, changes[1].turn);
    assert_eq!(changes[1].caller, "Claude Code");
    let second_id = changes[1].id;
    assert_eq!(
        f.review.undo(
            DOC,
            &mut f.sessions.session,
            ReviewTarget {
                change: Some(second_id),
                item: None,
                line: None,
            },
            false,
        ),
        Ok(true)
    );
    assert_eq!(
        f.sessions.session.history_steps().last().unwrap().name,
        b"Undo Claude Code: Fixed overlaps"
    );
}

#[test]
fn forgetting_a_document_drops_its_changes() {
    let mut f = Fixture::new();
    let l1 = f.l1;
    f.ai("A", |d| set_line_text(d, l1, b"1"));
    f.ai_on(OTHER, "B", "ai", |d| set_line_text(d, l1, b"1"));
    assert_eq!(f.review.documents(), vec![DOC, OTHER]);
    f.review.forget(DOC);
    assert!(f.review.changes(DOC).is_empty());
    assert_eq!(f.review.documents(), vec![OTHER]);
}

#[test]
fn typing_after_an_undone_ai_change_leaves_nothing_to_review() {
    let mut f = Fixture::new();
    let l1 = f.l1;
    let waiting = |f: &Fixture| f.review.pending(DOC, &f.sessions.session).len();
    let opened = f.sessions.session.content_id();
    f.ai("Rewrite", |d| set_line_text(d, l1, b"ai one"));
    f.ai("Rewrite", |d| set_line_text(d, l1, b"ai two"));
    let last = f.sessions.session.content_id();
    assert!(f.sessions.session.fold_steps(opened, last, b"Both"));
    assert_eq!(waiting(&f), 2);

    assert!(f.sessions.session.undo());
    assert_eq!(waiting(&f), 0);
    assert!(f.sessions.session.redo());
    assert_eq!(waiting(&f), 2);

    assert!(f.sessions.session.undo());
    f.user(l1, b"mine");
    assert_eq!(waiting(&f), 0);
    assert!(f.review.checkpoint(1, &f.sessions).is_empty());

    f.ai("Rewrite", |d| set_line_text(d, l1, b"ai three"));
    f.user(l1, b"mine again");
    assert_eq!(waiting(&f), 1);
}

#[test]
fn ai_review_tracks_and_undoes_font_attachment_edits_end_to_end() {
    struct SingleDocHost {
        id: DocumentId,
        session: DocumentSession,
    }

    impl DocumentHost for SingleDocHost {
        fn documents(&self) -> Vec<WorkspaceDocument> {
            vec![WorkspaceDocument {
                id: self.id,
                title: "ep01.ass".to_owned(),
                path: None,
                plugin_format: None,
            }]
        }

        fn editing_target(&self) -> Option<DocumentId> {
            Some(self.id)
        }

        fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
            (document == self.id).then_some(&self.session)
        }

        fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
            (document == self.id).then_some(&mut self.session)
        }

        fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
            if document != self.id {
                return false;
            }
            self.session.set_selection(selection);
            true
        }

        fn committed(&mut self, _document: DocumentId) {}
    }

    struct RealReviewHost<'a>(&'a mut AiReview);

    impl AiReviewHost for RealReviewHost<'_> {
        fn stage_file(&mut self, file: StagedFile<'_>) {
            self.0.stage_file(
                file.caller_id,
                file.caller_label,
                file.path,
                file.name,
                file.before,
                file.after,
            );
        }

        fn staged(&self, path: &str) -> Option<Vec<u8>> {
            self.0.staged(path).map(<[u8]>::to_vec)
        }

        fn record_document_edit(
            &mut self,
            document: DocumentId,
            caller_id: &str,
            caller_label: &str,
            name: &str,
            before: &SubtitleDocument,
            previous: ContentId,
            session: &DocumentSession,
        ) {
            self.0.record(
                document,
                caller_id,
                caller_label,
                name,
                before,
                previous,
                session,
            );
        }
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let workspace =
        std::env::temp_dir().join(format!("hikari-ai-review-fonts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&workspace);
    std::fs::create_dir_all(workspace.join("fonts")).unwrap();
    std::fs::copy(
        root.join("assets/fonts/noto/NotoSans-Regular.ttf"),
        workspace.join("fonts/NotoSans-Regular.ttf"),
    )
    .unwrap();

    let mut session = load_session();
    let unused_bytes =
        std::fs::read(root.join("tests/fixtures/attachments/HikariAttachedTest.ttf")).unwrap();
    let encoded_unused = attachment_name(AttachmentKind::Font, b"HikariAttachedTest.ttf");
    session
        .run(Command::new(
            b"Seed attachment",
            session.revision(),
            BTreeSet::new(),
            false,
            move |doc| doc.add_attachment(AttachmentKind::Font, &encoded_unused, &unused_bytes),
        ))
        .unwrap();

    let mut docs = SingleDocHost { id: DOC, session };
    let mut review = AiReview::new();
    let mut api = Api::new();
    let caller = Caller {
        id: "ai:reviewer".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        project: workspace.to_string_lossy().into_owned(),
        ..Caller::default()
    };

    {
        let mut review_host = RealReviewHost(&mut review);
        let mut host = ApiHost {
            documents: Some(&mut docs),
            review: Some(&mut review_host),
            ..ApiHost::default()
        };
        let res = api
            .call(
                &mut host,
                &caller,
                "fonts.attach",
                &json!({
                    "name": "Update fonts",
                    "files": ["fonts/NotoSans-Regular.ttf"],
                    "pruneUnused": true,
                }),
            )
            .unwrap();
        assert_eq!(res["changed"], json!(true));
    }

    let pending = review.pending(DOC, &docs.session);
    assert_eq!(pending.len(), 2);
    let change = review.change(pending[0].change).unwrap();
    assert!(
        change
            .items
            .iter()
            .all(|item| item.kind == ItemKind::Attachment)
    );
    let names_after: Vec<String> = attachments(docs.session.parts())
        .into_iter()
        .map(|a| String::from_utf8_lossy(&a.name).into_owned())
        .collect();
    assert_eq!(names_after, vec!["NotoSans-Regular_0.ttf"]);

    assert_eq!(
        review.undo(DOC, &mut docs.session, ReviewTarget::default(), false),
        Ok(true)
    );
    assert!(review.pending(DOC, &docs.session).is_empty());
    let names_restored: Vec<String> = attachments(docs.session.parts())
        .into_iter()
        .map(|a| String::from_utf8_lossy(&a.name).into_owned())
        .collect();
    assert_eq!(names_restored, vec!["HikariAttachedTest_0.ttf"]);

    let _ = std::fs::remove_dir_all(&workspace);
}
