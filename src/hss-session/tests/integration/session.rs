use crate::{MemoryIncludes, encode, fixtures, line_of, open, replace};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{
    Command, CommandRefusal, DocumentSession, Selection, SessionEvent, SubtitleDocument,
};
use hikari_grid_core::filtering::{hide_selected_lines, toggle_hidden_block, turn_off_filtering};
use hikari_grid_core::{remove_group, rename_group, toggle_group};
use hikari_hss::{AttachmentKind, EffectKind, ExtraItem, HssBlock, attachment_file, parse_hss};
use hikari_hss_session::{
    ChangedIncludes, EffectRefusal, HssBinding, HssEditError, HssRowKind, HssSaveRefusal,
    IncludeEntry, IncludeSource, LockReason, NameOnDisk, UnsupportedEdit, apply_effect, edit_hss,
    include_from, is_new_hss, new_hss, open_hss, open_hss_file, set_effect, split_groups,
};
use hikari_subtitle::{
    GroupMarker, Line, LineId, LineVisibility, LockedLine, SavePlace, SharedLine,
};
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

#[test]
fn included_groups_project_collapsible_headers_and_open_blocks() {
    let op = "HikariSub Source 1

[style Song]
font: 40 Arial

[group g2p4m6qa] OP

[group g3p5n7ra] Chorus
parent: g2p4m6qa

[karaoke k2m4p6qa] 0 3
style: Song
group: g3p5n7ra
~ 0 hi
~ 100 ka
kanji-style: Song
kanji:
  2 光
translation: Light

@b2b3c4d5 3 4
style: Song
group: g2p4m6qa
> Outro
";
    let ed = "HikariSub Source 1

[style Song]
font: 40 Arial

[group g4p6q7sa] ED

@d2b3c4d5 10 12
style: Song
group: g4p6q7sa
> Ending
";
    let episode = "HikariSub Source 1
include: songs/op.hss
include: songs/ed.hss

[style Default]
font: 48 Arial

@k3m5x2qa 5 6
style: Default
> Dialogue
";
    let includes = MemoryIncludes(HashMap::from([("songs/op.hss", op), ("songs/ed.hss", ed)]));
    let doc = open(episode, &includes);
    let binding = HssBinding::of(&doc).unwrap();

    let markers: Vec<(String, GroupMarker, usize)> = doc
        .lines()
        .map(|l| {
            (
                String::from_utf8_lossy(&l.text).into_owned(),
                l.group,
                l.group_depth(),
            )
        })
        .collect();
    assert_eq!(
        markers,
        [
            ("OP".to_owned(), GroupMarker::Description, 0),
            ("Chorus".to_owned(), GroupMarker::Description, 1),
            ("{\\k100}hi{\\k200}ka".to_owned(), GroupMarker::Opened, 2),
            ("{\\k300}光".to_owned(), GroupMarker::Opened, 2),
            ("Light".to_owned(), GroupMarker::Opened, 2),
            ("Outro".to_owned(), GroupMarker::Opened, 1),
            ("ED".to_owned(), GroupMarker::Description, 0),
            ("Ending".to_owned(), GroupMarker::Opened, 1),
            ("Dialogue".to_owned(), GroupMarker::None, 0),
        ]
    );

    use HssRowKind as K;
    use LockReason as L;
    let rows: Vec<_> = binding
        .rows(&doc, None)
        .into_iter()
        .map(|r| (r.kind, r.lock, r.include, r.depth))
        .collect();
    let op_path = Some("songs/op.hss".to_owned());
    let ed_path = Some("songs/ed.hss".to_owned());
    assert_eq!(
        rows,
        [
            (K::GroupHeader, Some(L::Included), op_path.clone(), 0),
            (K::GroupHeader, Some(L::Included), op_path.clone(), 1),
            (K::IncludedLine, Some(L::Included), op_path.clone(), 2),
            (K::IncludedLine, Some(L::Included), op_path.clone(), 2),
            (K::IncludedLine, Some(L::Included), op_path.clone(), 2),
            (K::IncludedLine, Some(L::Included), op_path.clone(), 1),
            (K::GroupHeader, Some(L::Included), ed_path.clone(), 0),
            (K::IncludedLine, Some(L::Included), ed_path.clone(), 1),
            (K::Line, None, None, 0),
        ]
    );

    let op_header = line_of(&doc, "g2p4m6qa", 0).id;
    let chorus_header = line_of(&doc, "g3p5n7ra", 0).id;
    let ed_header = line_of(&doc, "g4p6q7sa", 0).id;
    assert_eq!(binding.included_file(op_header), Some("songs/op.hss"));
    assert_eq!(binding.included_file(ed_header), Some("songs/ed.hss"));

    let open_groups: Vec<_> = binding
        .open_blocks(&doc)
        .unwrap()
        .into_iter()
        .filter(|b| b.block.kind_name() == Some("group"))
        .map(|b| {
            (
                b.block.id().unwrap().as_str().to_owned(),
                b.included_from,
                b.line,
            )
        })
        .collect();
    assert_eq!(
        open_groups,
        [
            ("g2p4m6qa".to_owned(), op_path, Some(op_header)),
            (
                "g3p5n7ra".to_owned(),
                Some("songs/op.hss".to_owned()),
                Some(chorus_header),
            ),
            ("g4p6q7sa".to_owned(), ed_path, Some(ed_header)),
        ]
    );

    let mut session = DocumentSession::new(doc, false);
    toggle_group(&mut session, op_header).unwrap();
    assert_eq!(
        session.document().line(chorus_header).unwrap().visibility,
        LineVisibility::Hidden
    );
    assert_eq!(
        encode(session.document()).unwrap().bytes,
        episode.as_bytes()
    );
    toggle_group(&mut session, op_header).unwrap();
    assert_eq!(
        session.document().line(chorus_header).unwrap().visibility,
        LineVisibility::Visible
    );

    assert_eq!(
        rename_group(&mut session, op_header, b"Renamed".to_vec()),
        Err(CommandRefusal::LockedLines)
    );
    assert_eq!(
        session.last_locked_lines(),
        [LockedLine {
            line: op_header,
            lock: LockReason::Included,
        }]
    );
    assert_eq!(
        remove_group(&mut session, ed_header),
        Err(CommandRefusal::LockedLines)
    );
    assert!(split_groups(session.document()).is_empty());
    assert_eq!(
        encode(session.document()).unwrap().bytes,
        episode.as_bytes()
    );
}

#[test]
fn root_lines_in_included_groups_roundtrip_without_duplicating_group_blocks() {
    let op = "HikariSub Source 1

[style Song]
font: 40 Arial

[group g2p4m6qa] OP

[group g5q7r2ta] SharedSigns

@b2b3c4d5 0 1
style: Song
group: g2p4m6qa
> Op line
";
    let episode = "HikariSub Source 1
include: op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
group: g2p4m6qa
> Continues OP

@p7d4n2ce 2 3
style: Default
> Standalone

@x2b6t7mq 3 4
style: Default
group: g2p4m6qa
> Reenters OP

@m2a3b4c5 4 5
style: Default
group: g5q7r2ta
> Uses shared group
";
    let includes = MemoryIncludes(HashMap::from([("op.hss", op)]));
    let mut doc = open(episode, &includes);
    assert_eq!(encode(&doc).unwrap().bytes, episode.as_bytes());
    assert!(split_groups(&doc).is_empty());

    let outline = |d: &SubtitleDocument| -> Vec<String> {
        d.lines()
            .map(|l| {
                let mark = if l.group == GroupMarker::Description {
                    "+"
                } else {
                    ""
                };
                format!(
                    "{}{mark}{}",
                    "-".repeat(l.group_depth()),
                    String::from_utf8_lossy(&l.text)
                )
            })
            .collect()
    };
    assert_eq!(
        outline(&doc),
        [
            "+OP",
            "-Op line",
            "-Continues OP",
            "Standalone",
            "+OP",
            "-Reenters OP",
            "+SharedSigns",
            "-Uses shared group",
        ]
    );

    let mut reentered = line_of(&doc, "x2b6t7mq", 0);
    reentered.text = b"Reenters OP edited".to_vec();
    replace(&mut doc, reentered);
    let mut shared_line = line_of(&doc, "m2a3b4c5", 0);
    shared_line.text = b"Shared edited".to_vec();
    replace(&mut doc, shared_line);

    let saved = String::from_utf8(encode(&doc).unwrap().bytes).unwrap();
    assert!(!saved.contains("[group "), "{saved}");
    assert!(
        saved.contains("@x2b6t7mq 3 4\nstyle: Default\ngroup: g2p4m6qa\n> Reenters OP edited\n")
    );
    assert!(saved.contains("@m2a3b4c5 4 5\nstyle: Default\ngroup: g5q7r2ta\n> Shared edited\n"));

    let reopened = open(&saved, &includes);
    assert_eq!(outline(&reopened), outline(&doc));

    let mut edited_header = line_of(&reopened, "g5q7r2ta", 0);
    let header_id = edited_header.id;
    edited_header.text = b"Tampered".to_vec();
    let mut bad = reopened.clone();
    replace(&mut bad, edited_header);
    assert_eq!(
        encode(&bad).unwrap_err(),
        HssSaveRefusal::Unsupported(vec![UnsupportedEdit::LockedLineEdited {
            line: header_id,
            lock: LockReason::Included,
        }])
    );
    let mut removed = reopened.clone();
    assert!(removed.remove_line(header_id));
    assert!(matches!(
        encode(&removed).unwrap_err(),
        HssSaveRefusal::Unsupported(ref problems)
            if problems.contains(&UnsupportedEdit::LockedLineRemoved {
                line: header_id,
                lock: LockReason::Included,
            })
    ));
}

#[test]
fn changed_includes_preserves_root_included_group_headers_and_handles_removal() {
    let op_v1 = "HikariSub Source 1

[style Song]
font: 40 Arial

[group g2p4m6qa] OP

[group g5q7r2ta] SharedSigns

@b2b3c4d5 0 1
style: Song
group: g2p4m6qa
> Op line
";
    let op_v2 = "HikariSub Source 1

[style Song]
font: 40 Arial

[group g2p4m6qa] OP

[group g5q7r2ta] SharedSigns v2

@b2b3c4d5 0 1
style: Song
group: g2p4m6qa
> Op line v2
";
    let ed = "HikariSub Source 1

[style Song]
font: 40 Arial

@d2b3c4d5 10 11
style: Song
> Ed line
";
    let episode = "HikariSub Source 1
include: op.hss

[style Default]
font: 48 Arial

[group g6r2t4wa] OwnChild
parent: g2p4m6qa

@k3m5x2qa 1 2
style: Default
group: g2p4m6qa
> Continues OP

@p7d4n2ce 2 3
style: Default
> Standalone

@x2b6t7mq 3 4
style: Default
group: g2p4m6qa
> Reenters OP

@m2a3b4c5 4 5
style: Default
group: g5q7r2ta
> Uses shared group

@n3b4c5d6 5 6
style: Default
group: g6r2t4wa
> In own child
";
    let outline = |d: &SubtitleDocument| -> Vec<String> {
        d.lines()
            .map(|l| {
                let mark = if l.group == GroupMarker::Description {
                    "+"
                } else {
                    ""
                };
                format!(
                    "{}{mark}{}",
                    "-".repeat(l.group_depth()),
                    String::from_utf8_lossy(&l.text)
                )
            })
            .collect()
    };

    let files_v1 = MemoryIncludes(HashMap::from([("op.hss", op_v1), ("ed.hss", ed)]));
    let files_v2 = MemoryIncludes(HashMap::from([("op.hss", op_v2), ("ed.hss", ed)]));
    let mut session = DocumentSession::new(open(episode, &files_v1), false);

    let source_v2 = IncludeSource {
        root_path: "ep.hss",
        resolver: &files_v2,
        unsaved: false,
        folder: None,
    };
    let reload = ChangedIncludes::read(session.document(), |_| {}, &source_v2).unwrap();
    assert!(reload.differs(session.document()));
    assert!(session.amend_documents(|doc| reload.clone().apply(doc)));
    assert_eq!(
        outline(session.document()),
        [
            "+OP",
            "-Op line v2",
            "-Continues OP",
            "Standalone",
            "+OP",
            "-Reenters OP",
            "+SharedSigns v2",
            "-Uses shared group",
            "+OP",
            "-+OwnChild",
            "--In own child",
        ]
    );
    assert_eq!(
        encode(session.document()).unwrap().bytes,
        episode.as_bytes()
    );

    let add_ed = [
        IncludeEntry {
            spec: hikari_hss::IncludeSpec {
                path: "op.hss".to_owned(),
                offset: hikari_subtitle::DocumentTime::from_microseconds(0),
            },
            was: Some(0),
        },
        IncludeEntry {
            spec: hikari_hss::IncludeSpec {
                path: "ed.hss".to_owned(),
                offset: hikari_subtitle::DocumentTime::from_microseconds(0),
            },
            was: None,
        },
    ];
    let rev = session.revision();
    session
        .run(Command::new(
            b"Add ed".to_vec(),
            rev,
            BTreeSet::new(),
            false,
            |doc| include_from(doc, &add_ed, "ep.hss", &files_v2).is_ok(),
        ))
        .unwrap();
    assert_eq!(
        outline(session.document()),
        [
            "+OP",
            "-Op line v2",
            "Ed line",
            "+OP",
            "-Continues OP",
            "Standalone",
            "+OP",
            "-Reenters OP",
            "+SharedSigns v2",
            "-Uses shared group",
            "+OP",
            "-+OwnChild",
            "--In own child",
        ]
    );
    let saved_with_ed = String::from_utf8(encode(session.document()).unwrap().bytes).unwrap();
    assert_eq!(saved_with_ed.matches("[group ").count(), 1);
    assert!(saved_with_ed.contains("group: g2p4m6qa"));
    assert!(saved_with_ed.contains("group: g5q7r2ta"));

    let rev = session.revision();
    session
        .run(Command::new(
            b"Remove includes".to_vec(),
            rev,
            BTreeSet::new(),
            false,
            |doc| include_from(doc, &[], "ep.hss", &files_v2).is_ok(),
        ))
        .unwrap();
    assert_eq!(
        outline(session.document()),
        [
            "Continues OP",
            "Standalone",
            "Reenters OP",
            "Uses shared group",
            "+OwnChild",
            "-In own child",
        ]
    );
    let saved_no_inc = String::from_utf8(encode(session.document()).unwrap().bytes).unwrap();
    assert!(!saved_no_inc.contains("group: g2p4m6qa"));
    assert!(!saved_no_inc.contains("group: g5q7r2ta"));
    assert!(!saved_no_inc.contains("parent: g2p4m6qa"));
    assert!(saved_no_inc.contains("group: g6r2t4wa"));

    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(
        encode(session.document()).unwrap().bytes,
        episode.as_bytes()
    );
}

#[test]
fn changed_includes_updates_regrouped_included_lines_and_cross_file_parents() {
    let op_flat = "HikariSub Source 1

[style Song]
font: 40 Arial

@b2b3c4d5 0 1
style: Song
> La la
";
    let op_grouped = "HikariSub Source 1

[style Song]
font: 40 Arial

[group g2p4m6qa] OP

@b2b3c4d5 0 1
style: Song
group: g2p4m6qa
> La la
";
    let op_nested = "HikariSub Source 1

[style Song]
font: 40 Arial

[group g2p4m6qa] OP

[group g3p5n7ra] Chorus
parent: g2p4m6qa

@b2b3c4d5 0 1
style: Song
group: g3p5n7ra
> La la
";
    let episode = "HikariSub Source 1
include: op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 5 6
style: Default
> Dialogue
";
    let outline = |d: &SubtitleDocument| -> Vec<String> {
        d.lines()
            .map(|l| {
                let mark = if l.group == GroupMarker::Description {
                    "+"
                } else {
                    ""
                };
                format!(
                    "{}{mark}{}",
                    "-".repeat(l.group_depth()),
                    String::from_utf8_lossy(&l.text)
                )
            })
            .collect()
    };

    let mut session = DocumentSession::new(
        open(
            episode,
            &MemoryIncludes(HashMap::from([("op.hss", op_flat)])),
        ),
        false,
    );
    for (op_text, expected) in [
        (op_grouped, vec!["+OP", "-La la", "Dialogue"]),
        (op_nested, vec!["+OP", "-+Chorus", "--La la", "Dialogue"]),
        (op_flat, vec!["La la", "Dialogue"]),
    ] {
        let resolver = MemoryIncludes(HashMap::from([("op.hss", op_text)]));
        let source = IncludeSource {
            root_path: "ep.hss",
            resolver: &resolver,
            unsaved: false,
            folder: None,
        };
        let reload = ChangedIncludes::read(session.document(), |_| {}, &source).unwrap();
        assert!(session.amend_documents(|doc| reload.clone().apply(doc)));
        assert_eq!(outline(session.document()), expected);
        assert_eq!(
            encode(session.document()).unwrap().bytes,
            episode.as_bytes()
        );
    }

    let inc_v1 = "HikariSub Source 1

[group g2p4m6qa] IncChild
parent: g6r2t4wa

@b2b3c4d5 0 1
style: Default
group: g2p4m6qa
> Inc line
";
    let inc_v2 = "HikariSub Source 1

[group g2p4m6qa] IncChild
parent: g6r2t4wa

@b2b3c4d5 0 1
style: Default
group: g2p4m6qa
> Inc line v2

@c2b3c4d5 1 2
style: Default
> Unrelated inc
";
    let root_cross = "HikariSub Source 1
include: inc.hss

[style Default]
font: 48 Arial

[group g6r2t4wa] RootParent

@k3m5x2qa 2 3
style: Default
group: g6r2t4wa
> Root line
";
    let mut cross_session = DocumentSession::new(
        open(
            root_cross,
            &MemoryIncludes(HashMap::from([("inc.hss", inc_v1)])),
        ),
        false,
    );
    assert_eq!(
        outline(cross_session.document()),
        ["+RootParent", "-+IncChild", "--Inc line", "-Root line"]
    );
    assert_eq!(
        encode(cross_session.document()).unwrap().bytes,
        root_cross.as_bytes()
    );

    let resolver_v2 = MemoryIncludes(HashMap::from([("inc.hss", inc_v2)]));
    let source_v2 = IncludeSource {
        root_path: "ep.hss",
        resolver: &resolver_v2,
        unsaved: false,
        folder: None,
    };
    let reload = ChangedIncludes::read(cross_session.document(), |_| {}, &source_v2).unwrap();
    assert!(cross_session.amend_documents(|doc| reload.clone().apply(doc)));
    assert_eq!(
        outline(cross_session.document()),
        [
            "+RootParent",
            "-+IncChild",
            "--Inc line v2",
            "Unrelated inc",
            "+RootParent",
            "-Root line",
        ]
    );
    assert_eq!(
        encode(cross_session.document()).unwrap().bytes,
        root_cross.as_bytes()
    );

    let rev = cross_session.revision();
    cross_session
        .run(Command::new(
            b"Drop inc".to_vec(),
            rev,
            BTreeSet::new(),
            false,
            |doc| include_from(doc, &[], "ep.hss", &resolver_v2).is_ok(),
        ))
        .unwrap();
    assert_eq!(
        outline(cross_session.document()),
        ["+RootParent", "-Root line"]
    );
    let saved = String::from_utf8(encode(cross_session.document()).unwrap().bytes).unwrap();
    assert!(!saved.contains("include: inc.hss"));
    assert!(saved.contains("[group g6r2t4wa] RootParent"));
    assert!(saved.contains("group: g6r2t4wa"));
}
