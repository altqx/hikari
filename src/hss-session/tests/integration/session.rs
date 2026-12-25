use crate::{MemoryIncludes, encode, fixtures, line_of, open, replace};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{
    Command, CommandRefusal, DocumentSession, Selection, SessionEvent, SubtitleDocument,
};
use hikari_grid_core::filtering::{hide_selected_lines, toggle_hidden_block, turn_off_filtering};
use hikari_hss::{AttachmentKind, EffectKind, ExtraItem, HssBlock, attachment_file, parse_hss};
use hikari_hss_session::{
    EffectRefusal, HssBinding, HssEditError, HssSaveRefusal, LockReason, NameOnDisk,
    UnsupportedEdit, apply_effect, edit_hss, is_new_hss, new_hss, open_hss, open_hss_file,
    set_effect,
};
use hikari_subtitle::{Line, LineId, LineVisibility, LockedLine, SavePlace, SharedLine};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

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
                let name = path.file_name().unwrap().to_string_lossy();
                assert!(name.starts_with("invalid-"), "{name}");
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
    hana.set_translation(b"{\\an8}To the temple.".to_vec());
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
fn an_edit_of_a_locked_line_is_refused_when_it_is_made() {
    let op = format!("{OP}\n@c2b3c4d5 1 2\nstyle: Default\n> Do re\n");
    let includes = MemoryIncludes(HashMap::from([("op.hss", op.leak() as &str)]));
    let source = LOCKED.to_owned() + "\n@m2m2m2m2 9 10\nstyle: Default\n> Own\n";
    let mut session = DocumentSession::new(open(&source, &includes), false);
    let id_of = |session: &DocumentSession, id, nth| line_of(session.document(), id, nth).id;
    let own = id_of(&session, "m2m2m2m2", 0);
    let song = id_of(&session, "b2b3c4d5", 0);
    let karaoke = id_of(&session, "r6m2q4za", 0);
    let opened = encode(session.document()).unwrap().bytes;

    fn run(
        session: &mut DocumentSession,
        edit: impl FnOnce(&mut SubtitleDocument) -> bool,
    ) -> Result<(), CommandRefusal> {
        let revision = session.revision();
        session.run(Command::new("Edit", revision, BTreeSet::new(), false, edit))
    }
    fn retyped(doc: &mut SubtitleDocument, id: LineId) -> bool {
        let mut line = Line::clone(doc.line(id).unwrap());
        line.text.push(b'!');
        doc.replace_line(SharedLine::new(line))
    }
    let locked = |line, lock| [LockedLine { line, lock }];
    let refused = Err(CommandRefusal::LockedLines);

    let both = run(&mut session, |doc| retyped(doc, own) && retyped(doc, song));
    assert_eq!(both, refused);
    assert_eq!(
        session.last_locked_lines(),
        locked(song, LockReason::Included)
    );
    let bookmarked = |doc: &mut SubtitleDocument| {
        let mut line = Line::clone(doc.line(karaoke).unwrap());
        line.bookmark = true;
        doc.replace_line(SharedLine::new(line))
    };
    assert_eq!(run(&mut session, bookmarked), refused);
    assert_eq!(
        session.last_locked_lines(),
        locked(karaoke, LockReason::Karaoke)
    );
    assert_eq!(run(&mut session, |doc| doc.move_line(song, None)), refused);
    assert!(!session.edit_draft_text(song, b"Typed".to_vec()));
    assert_eq!(encode(session.document()).unwrap().bytes, opened);

    assert!(run(&mut session, |doc| retyped(doc, own)).is_ok());
    session.set_selection(Selection {
        active: Some(own),
        selected: BTreeSet::from([own, song]),
        ..Selection::single(own)
    });
    session.drain_events();
    assert!(session.edit_draft_text(own, b"Typed".to_vec()));
    assert!(session.commit_draft_to_selected("Edit", true, None, None));
    let text = |id| session.document().line(id).unwrap().text.clone();
    assert_eq!(
        (text(own), text(song)),
        (b"Typed".to_vec(), b"La la".to_vec())
    );
    let told = session.drain_events().into_iter().any(|event| {
        matches!(event, SessionEvent::LinesLocked { lines } if lines == locked(song, LockReason::Included))
    });
    assert!(told);
    encode(session.document()).unwrap();

    let whole = |session: &mut DocumentSession, only: Option<LineId>| {
        let revision = session.revision();
        session.run_on_unlocked(Command::new(
            "All",
            revision,
            BTreeSet::new(),
            false,
            |doc| {
                let rows: Vec<LineId> = doc.lines().map(|line| line.id).collect();
                let mut chosen = rows.into_iter().filter(|&id| only.is_none_or(|o| o == id));
                chosen.all(|id| retyped(doc, id))
            },
        ))
    };
    assert_eq!(whole(&mut session, Some(song)), refused);
    assert!(whole(&mut session, None).is_ok());
    let text = |id| session.document().line(id).unwrap().text.clone();
    assert_eq!(
        (text(own), text(song)),
        (b"Typed!".to_vec(), b"La la".to_vec())
    );
    let left: BTreeSet<LineId> = session.last_locked_lines().iter().map(|l| l.line).collect();
    assert!(left.contains(&song) && !left.contains(&karaoke) && !left.contains(&own));
    encode(session.document()).unwrap();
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
    assert!(session.last_locked_lines().is_empty());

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
fn a_save_into_another_folder_still_reaches_every_file() {
    let project = std::env::temp_dir().join(format!("hikari-hss-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&project);
    for folder in ["shared", "ep01/fonts", "ep02/fonts"] {
        std::fs::create_dir_all(project.join(folder)).unwrap();
    }
    let sha256 = |bytes: &[u8]| attachment_file(AttachmentKind::Font, "", bytes).sha256;
    let (own, shared) = (sha256(b"own"), sha256(b"shared"));
    std::fs::write(project.join("shared/op.hss"), OP).unwrap();
    std::fs::write(project.join("shared/All.ttf"), b"shared").unwrap();
    std::fs::write(project.join("ep01/fonts/Own.ttf"), b"own").unwrap();
    std::fs::write(project.join("ep02/fonts/Own.ttf"), b"someone else's").unwrap();
    let source = format!(
        "HikariSub Source 1
video: raw/ep.mkv
audio: ep.mka
honya: ../honya
automation: fx.lua
automation: $kara.lua
font-file: fonts/Own.ttf {own}
font-file: ../shared/All.ttf {shared}
font-file: fonts/Gone.ttf {own}
include: ../shared/op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

[mux]
source: raw/ep.mkv
append: raw/b.mkv

[mux-track extra/commentary.mka#1]
name: Commentary
"
    );
    let opened = project.join("ep01/ep.hss");
    let document =
        SubtitleDocument::new(open_hss_file(source.as_bytes(), &opened, Some(&project)).document);
    let binding = HssBinding::of(&document).unwrap();
    let save_to = |file: &Path, placed_media: &[Vec<u8>]| {
        let folder = file.parent().unwrap();
        let place = SavePlace { file, placed_media };
        let on_disk = |path: &str, bytes: &[u8]| NameOnDisk::find(&folder.join(path), bytes);
        binding.encode_at(&document, place, &on_disk).unwrap()
    };
    assert_eq!(save_to(&opened, &[]).bytes, source.as_bytes());

    let target = project.join("ep02/ep.hss");
    let save = save_to(&target, &[b"Audio File".to_vec()]);
    let renamed = format!("fonts/Own-{}.ttf", &own[..8]);
    let added: Vec<&str> = save.added_files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(added, [renamed.as_str()]);
    let moved = save.moved.unwrap();
    assert_eq!(moved.includes, ["../shared/op.hss"]);
    assert!(moved.unreachable.is_empty());
    let read = parse_hss(&save.bytes).document;
    let header = &read.header;
    assert_eq!(header.video.as_deref(), Some("../ep01/raw/ep.mkv"));
    assert_eq!(header.audio.as_deref(), Some("ep.mka"));
    assert_eq!(header.honya.as_deref(), Some("../honya"));
    assert_eq!(header.automation, ["../ep01/fx.lua", "$kara.lua"]);
    let mut fonts: Vec<&str> = header.font_files.iter().map(|f| f.path.as_str()).collect();
    fonts.sort_unstable();
    let gone = "../ep01/fonts/Gone.ttf";
    assert_eq!(fonts, [gone, "../shared/All.ttf", renamed.as_str()]);
    let mux: Vec<&str> = read
        .blocks
        .iter()
        .filter_map(|block| match block {
            HssBlock::Mux(mux) => Some([mux.source.as_deref()?, mux.append.first()?].to_vec()),
            HssBlock::MuxTrack(track) => Some(vec![track.key.as_str()]),
            _ => None,
        })
        .flatten()
        .collect();
    let moved_files = [
        "../ep01/raw/ep.mkv",
        "../ep01/raw/b.mkv",
        "../ep01/extra/commentary.mka#1",
    ];
    assert_eq!(mux, moved_files);

    let reopened =
        SubtitleDocument::new(open_hss_file(&save.bytes, &target, Some(&project)).document);
    let place = SavePlace {
        file: &opened,
        placed_media: &[],
    };
    let back = HssBinding::of(&reopened)
        .unwrap()
        .encode_at(&reopened, place, &|_, _| NameOnDisk::Free)
        .unwrap();
    let back = parse_hss(&back.bytes).document;
    assert_eq!(back.header.video.as_deref(), Some("raw/ep.mkv"));
    assert_eq!(back.header.audio.as_deref(), Some("../ep02/ep.mka"));
    assert_eq!(back.header.automation, ["fx.lua", "$kara.lua"]);
    assert_eq!(back.header.includes[0].path, "../shared/op.hss");
    let _ = std::fs::remove_dir_all(&project);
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

#[test]
fn a_tool_gives_lines_its_effect_and_changes_the_one_they_have() {
    let source = "HikariSub Source 1\nseed: q4m7d2xa\n\n[style Default]\nfont: 72 Arial\n\n\
        @aaaaaaaa 1 2\nstyle: Default\n> One\n\n@bbbbbbbb 2 3\nstyle: Default\n> Two\n\n\
        [effect cccccccc] frames\nsource: aaaaaaaa\n# why\nanimations: keep\n\n\
        [effect dddddddd] gradient\nsource: bbbbbbbb\nmode: rect\n";
    let none = MemoryIncludes(HashMap::new());
    let mut session = DocumentSession::new(open(source, &none), false);
    let bake = [ExtraItem::Field {
        key: "animations".to_owned(),
        value: Some("bake".to_owned()),
        body: Vec::new(),
        comments: Vec::new(),
    }];
    let lines: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
    let mut added = None;
    let revision = session.revision();
    let command = Command::new("Edit", revision, BTreeSet::new(), true, |doc: &mut _| {
        let line = Line {
            text: b"Three".to_vec(),
            ..line_of(doc, "bbbbbbbb", 0)
        };
        added = SubtitleDocument::append_line(doc, &SharedLine::new(line));
        let wanted = [lines[0], added.unwrap()];
        set_effect(doc, &wanted, &EffectKind::Frames, &bake) == Ok(true)
            && set_effect(doc, &wanted, &EffectKind::Frames, &bake) == Ok(false)
    });
    session.run(command).unwrap();

    let binding = HssBinding::of(session.document()).unwrap();
    let id = binding.hss_id(added.unwrap()).unwrap();
    let new = binding.hss().blocks.last().unwrap().id().unwrap();
    let saved = String::from_utf8(encode(session.document()).unwrap().bytes).unwrap();
    let edited = source.replace("keep", "bake").replace(
        "> Two\n",
        &format!("> Two\n\n@{id} 2 3\nstyle: Default\n> Three\n"),
    );
    let effect = format!("\n[effect {new}] frames\nsource: {id}\nanimations: bake\n");
    assert_eq!(saved, edited + &effect);

    let mut doc = session.document().clone();
    assert_eq!(
        set_effect(&mut doc, &lines, &EffectKind::Frames, &[]),
        Err(HssEditError::Edit(EffectRefusal::OtherGenerator(lines[1])))
    );
    assert_eq!(encode(&doc).unwrap().bytes, saved.as_bytes());
    let steps = session.revision();
    apply_effect(
        &mut session,
        "Same",
        &lines[..1],
        &EffectKind::Frames,
        &bake,
    )
    .unwrap();
    assert_eq!(session.revision(), steps);
    assert!(session.undo());
    assert_eq!(encode(session.document()).unwrap().bytes, source.as_bytes());
}

#[test]
fn a_new_document_saves_as_hss_with_everything_it_holds() {
    let none = MemoryIncludes(HashMap::new());
    let mut session = DocumentSession::new_empty_ass();
    session.set_native(new_hss().unwrap().as_ref());
    assert!(is_new_hss(session.document()));
    let revision = session.revision();
    let edit = Command::new(
        "Edit",
        revision,
        BTreeSet::new(),
        true,
        |doc: &mut SubtitleDocument| {
            let mut line = Line::clone(doc.lines().next().unwrap());
            line.text = b"{\\pos(1,2)}One\\NTwo".to_vec();
            line.actor = b"Ann".to_vec();
            let mut template = line.clone();
            template.comment = true;
            template.effect = b"template line".to_vec();
            template.text = b"!retime(\"line\")!".to_vec();
            doc.replace_line(SharedLine::new(line))
                && doc.append_line(&SharedLine::new(template)).is_some()
        },
    );
    session.run(edit).unwrap();

    let saved = encode(session.document()).unwrap().bytes;
    let reopened = open(std::str::from_utf8(&saved).unwrap(), &none);
    let ass = |doc: &SubtitleDocument| {
        let text = String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).unwrap();
        let left_out = |line: &&str| {
            let dropped = ["Format:", "Last Style Storage:"];
            !line.is_empty() && !dropped.iter().any(|key| line.starts_with(key))
        };
        let mut lines: Vec<String> = text.lines().filter(left_out).map(str::to_owned).collect();
        let events = lines.iter().position(|line| line == "[Events]").unwrap();
        lines[..events].sort();
        lines
    };
    assert_eq!(ass(&reopened), ass(session.document()));

    assert!(session.undo());
    assert!(session.redo());
    assert_eq!(encode(session.document()).unwrap().bytes, saved);
}
