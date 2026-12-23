use crate::{MemoryIncludes, encode, fixtures, line_of, open, replace};
use hikari_document::{Command, DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::filtering::{hide_selected_lines, toggle_hidden_block, turn_off_filtering};
use hikari_hss::{HssBlock, parse_hss};
use hikari_hss_session::{
    HssBinding, HssEditError, HssSaveRefusal, LockReason, UnsupportedEdit, edit_hss, open_hss,
};
use hikari_subtitle::{Line, LineVisibility, SharedLine};
use std::collections::{BTreeSet, HashMap};

fn lf_without_bom(bytes: &[u8]) -> Vec<u8> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut out = Vec::with_capacity(bytes.len());
    for (i, &b) in bytes.iter().enumerate() {
        if !(b == b'\r' && bytes.get(i + 1) == Some(&b'\n')) {
            out.push(b);
        }
    }
    out
}

#[test]
fn conformance_fixtures_open_as_documents_and_save_back_byte_for_byte() {
    let mut checked = 0;
    for entry in std::fs::read_dir(fixtures()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "hss") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let doc = SubtitleDocument::new(open_hss(&bytes, None).document);
        match encode(&doc) {
            Ok(save) => {
                assert_eq!(save.bytes, lf_without_bom(&bytes), "{}", path.display());
                checked += 1;
            }
            Err(HssSaveRefusal::ReadOnly(reasons)) => {
                assert!(!reasons.is_empty());
                assert!(path.ends_with("invalid-syntax.hss"), "{}", path.display());
            }
            Err(other) => panic!("{}: {other:?}", path.display()),
        }
    }
    assert!(checked >= 5, "only {checked} fixtures round-tripped");
}

fn blocks_of(bytes: &[u8]) -> Vec<String> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .split("\n\n")
        .map(str::to_owned)
        .collect()
}

#[test]
fn edits_lay_out_only_the_changed_blocks_and_keep_ids() {
    let source = std::fs::read(fixtures().join("valid-all-blocks.hss")).unwrap();
    let mut doc = SubtitleDocument::new(open_hss(&source, None).document);

    let mut hana = line_of(&doc, "p7d4n2ce", 0);
    hana.translation = b"{\\an8}To the temple.".to_vec();
    replace(&mut doc, hana);
    let saved = encode(&doc).unwrap();

    let before = blocks_of(&source);
    let after = blocks_of(&saved.bytes);
    assert_eq!(before.len(), after.len());
    let changed: Vec<&String> = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a != b)
        .map(|(_, b)| b)
        .collect();
    assert_eq!(changed.len(), 1);
    assert!(changed[0].contains("> {\\an8}To the temple."));
    assert!(changed[0].contains("x-review-tag: check-kanji"));
    assert!(changed[0].contains("speaker: Hana Sato"));
    assert!(!changed[0].contains("origin:"), "a hand edit drops origin");

    let first = line_of(&doc, "k3m5x2qa", 0);
    let comment = line_of(&doc, "x2b6t7mq", 0);
    let mut added = first.clone();
    added.text = b"Wait!".to_vec();
    doc.insert_line_after(first.id, &SharedLine::new(added))
        .unwrap();
    assert!(doc.remove_line(comment.id));
    assert!(doc.set_script_info(b"Title", b"Episode 5".to_vec()));

    let saved = encode(&doc).unwrap();
    let reparsed = parse_hss(&saved.bytes).document;
    assert!(reparsed.read_only.is_empty());
    assert_eq!(reparsed.header.title.as_deref(), Some("Episode 5"));
    assert_eq!(reparsed.header.episode.as_deref(), Some("04"));
    assert_eq!(reparsed.header.includes.len(), 2);
    let order: Vec<String> = reparsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Line(l) => Some(format!("{}:{}", l.id, l.text)),
            HssBlock::Karaoke(k) => Some(format!("{}:karaoke", k.id)),
            _ => None,
        })
        .collect();
    assert_eq!(order.len(), 4);
    assert_eq!(order[0], "k3m5x2qa:Where are you going?");
    assert!(order[1].ends_with(":Wait!"));
    assert!(order[2].starts_with("p7d4n2ce:"));
    assert_eq!(order[3], "r6m2q4za:karaoke");

    assert_eq!(encode(&doc).unwrap().bytes, saved.bytes);
}

const LOCKED: &str = "HikariSub Source 1
seed: q4m7d2xa
include: op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

[karaoke r6m2q4za] 5 8
style: Default
~ 0 hi
~ 100 ka
kanji-style: Default
kanji:
  2 光
translation: Light
";

const OP: &str = "HikariSub Source 1

@b2b3c4d5 0 1
style: Default
> La la
";

#[test]
fn locked_lines_refuse_to_save_instead_of_dropping_edits() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let cases: [(&str, usize, bool, LockReason); 4] = [
        ("r6m2q4za", 0, false, LockReason::Karaoke),
        ("r6m2q4za", 1, true, LockReason::KaraokePart),
        ("b2b3c4d5", 0, false, LockReason::Included),
        ("b2b3c4d5", 0, true, LockReason::Included),
    ];
    for (id, nth, remove, lock) in cases {
        let mut doc = open(LOCKED, &includes);
        assert_eq!(encode(&doc).unwrap().bytes, LOCKED.as_bytes());
        let mut line = line_of(&doc, id, nth);
        let target = line.id;
        let expected = if remove {
            assert!(doc.remove_line(target));
            UnsupportedEdit::LockedLineRemoved { line: target, lock }
        } else {
            line.text.extend_from_slice(b" edited");
            replace(&mut doc, line);
            UnsupportedEdit::LockedLineEdited { line: target, lock }
        };
        assert_eq!(
            encode(&doc).unwrap_err(),
            HssSaveRefusal::Unsupported(vec![expected]),
            "{id} #{nth}"
        );
    }
}

#[test]
fn filtering_hides_locked_lines_and_a_save_leaves_that_out() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let mut session = DocumentSession::new(open(LOCKED, &includes), false);
    let ids = ["b2b3c4d5", "r6m2q4za"].map(|id| line_of(session.document(), id, 0).id);
    session.set_selection(Selection {
        selected: BTreeSet::from(ids),
        ..Selection::single(ids[0])
    });
    let shown = |session: &DocumentSession| {
        ids.map(|id| session.document().line(id).unwrap().visibility == LineVisibility::Visible)
    };

    hide_selected_lines(&mut session, None).unwrap();
    assert_eq!(shown(&session), [false, false]);
    assert_eq!(encode(session.document()).unwrap().bytes, LOCKED.as_bytes());
    turn_off_filtering(&mut session).unwrap();
    assert_eq!(shown(&session), [true, true]);
    assert_eq!(encode(session.document()).unwrap().bytes, LOCKED.as_bytes());

    session.set_selection(Selection::single(
        line_of(session.document(), "k3m5x2qa", 0).id,
    ));
    hide_selected_lines(&mut session, None).unwrap();
    let hidden = encode(session.document()).unwrap().bytes;
    assert!(String::from_utf8_lossy(&hidden).contains("hidden\n"));
    toggle_hidden_block(&mut session, 0).unwrap();
    assert_eq!(encode(session.document()).unwrap().bytes, hidden);
}

#[test]
fn undo_after_a_save_brings_back_what_the_document_cant_show() {
    let source = std::fs::read(fixtures().join("valid-all-blocks.hss")).unwrap();
    let mut session = DocumentSession::from_loaded(open_hss(&source, None));
    let opened = encode(session.document()).unwrap().bytes;
    let hana = line_of(session.document(), "p7d4n2ce", 0);

    let mut run = |edit: &dyn Fn(&mut SubtitleDocument) -> bool| {
        let revision = session.revision();
        let command = Command::new("Edit", revision, BTreeSet::new(), true, edit);
        session.run(command).unwrap();
        String::from_utf8(encode(session.document()).unwrap().bytes).unwrap()
    };
    let without_hana = run(&|doc| doc.remove_line(hana.id));
    assert!(!without_hana.contains("\n@p7d4n2ce"));
    assert!(
        without_hana.contains("line: p7d4n2ce"),
        "the format keeps a note that names a missing Line, and lists it in Problems"
    );
    let mut ungrouped = hana.clone();
    ungrouped.set_group_markers(Vec::new(), false);
    let added = run(&|doc| {
        let last = doc.lines().last().unwrap().id;
        doc.insert_line_after(last, &SharedLine::new(ungrouped.clone()))
            .is_some()
    });
    let new_line = session.document().lines().last().unwrap().id;
    let new_id = HssBinding::of(session.document()).unwrap().hss_id(new_line);

    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(encode(session.document()).unwrap().bytes, opened);
    assert!(session.redo());
    assert!(session.redo());
    assert_eq!(encode(session.document()).unwrap().bytes, added.as_bytes());
    assert!(new_id.is_some_and(|id| added.contains(id.as_str())));
}

#[test]
fn a_line_added_after_undoing_a_saved_one_gets_an_id_of_its_own() {
    let source = std::fs::read(fixtures().join("compile-basic.hss")).unwrap();
    let mut session = DocumentSession::from_loaded(open_hss(&source, None));
    let add = |session: &mut DocumentSession, text: &str| {
        let mut line = Line::clone(session.document().lines().next().unwrap());
        line.text = text.as_bytes().to_vec();
        line.set_group_markers(Vec::new(), false);
        let mut added = None;
        let revision = session.revision();
        let command = Command::new("Add", revision, BTreeSet::new(), true, |doc| {
            let last = doc.lines().last().unwrap().id;
            added = doc.insert_line_after(last, &SharedLine::new(line));
            added.is_some()
        });
        session.run(command).unwrap();
        added.unwrap()
    };
    let saved_id = |session: &DocumentSession, line| {
        encode(session.document()).unwrap();
        HssBinding::of(session.document()).unwrap().hss_id(line)
    };

    let first = add(&mut session, "First");
    let first_id = saved_id(&session, first);
    assert!(session.undo());
    let second = add(&mut session, "Second");
    assert_ne!(saved_id(&session, second), first_id);
}

#[test]
fn chapter_edits_undo_with_the_line_edits_around_them() {
    let source = "HikariSub Source 1

[style Default]
font: 72 Gandhi Sans

[chapter e4t7k2qa] 0
name: Intro

@k3m5x2qa 1 2
style: Default
> One

[chapter m2k7d4qa] 10
name: Part A
";
    let none = MemoryIncludes(HashMap::new());
    let mut session = DocumentSession::new(open(source, &none), false);
    let edit = |hss: &mut hikari_hss::HssDocument| -> Result<(), ()> {
        hss.blocks
            .retain(|block| block.id().is_none_or(|id| id.as_str() != "e4t7k2qa"));
        for block in &mut hss.blocks {
            if let HssBlock::Chapter(chapter) = block {
                chapter.name = Some("Part B".to_owned());
            }
        }
        Ok(())
    };
    let run = |session: &mut DocumentSession, apply: &dyn Fn(&mut SubtitleDocument) -> bool| {
        let revision = session.revision();
        let command = Command::new("Edit", revision, BTreeSet::new(), true, |doc: &mut _| {
            apply(doc)
        });
        session.run(command).unwrap();
    };
    run(&mut session, &|doc| edit_hss(doc, edit).is_ok());
    run(&mut session, &|doc| {
        let mut line = line_of(doc, "k3m5x2qa", 0);
        line.text = b"Two".to_vec();
        doc.replace_line(SharedLine::new(line))
    });
    let edited = source
        .replace("[chapter e4t7k2qa] 0\nname: Intro\n\n", "")
        .replace("Part A", "Part B")
        .replace("One", "Two");
    let saved = |session: &DocumentSession| {
        String::from_utf8(encode(session.document()).unwrap().bytes).unwrap()
    };
    assert_eq!(saved(&session), edited);
    assert!(session.undo() && session.undo());
    assert_eq!(saved(&session), source);
    assert!(session.redo() && session.redo());
    assert_eq!(saved(&session), edited);

    let mut doc = session.document().clone();
    let refused = edit_hss(&mut doc, |hss| -> Result<(), ()> {
        hss.blocks
            .retain(|block| !matches!(block, HssBlock::Line(_)));
        Ok(())
    });
    assert_eq!(refused, Err(HssEditError::OtherBlocks));
    assert_eq!(
        edit_hss(&mut doc, |hss| {
            hss.blocks.clear();
            Err("no")
        }),
        Err(HssEditError::Edit("no"))
    );
    assert_eq!(encode(&doc).unwrap().bytes, edited.as_bytes());
}
