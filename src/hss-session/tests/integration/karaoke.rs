use crate::{MemoryIncludes, encode, line_of, open};
use hikari_ass::{SaveOptions, load_ass};
use hikari_document::{
    Command, CommandRefusal, DocumentSession, DraftChange, Selection, SubtitleDocument,
};
use hikari_editor_core::{
    EditorProblem, EditorTextRole, LineEditorState, SplitTimeMode, TimeFieldRole,
};
use hikari_grid_core::duplicate_lines;
use hikari_hss::{
    CompileOptions, GeneratedAssLine, HssId, MadePlace, NoopGeneratorProvider, compile_to_ass,
    parse_hss,
};
use hikari_hss_session::{GeneratedView, ShownScript, edit_karaoke, with_generated_lines};
use hikari_subtitle::{DocumentTime, Line, LineId, SharedLine};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Romaji]
font: 48 Arial

[style Kanji]
font: 48 Arial

# sung twice
[karaoke r6m2q4za] 5 7
style: Romaji
tag: kf
~ 20 a|あ
  + 50 |し
~ 80 ta
  x-mark: 1
/
~ 100 no
kanji-style: Kanji
kanji:
  2 明日
  1 の
translation: Tomorrow

@k3m5x2qa 8 9.5
style: Romaji
> {\\k50}ha{\\k100}na

@m2m2m2m2 8 9.5
style: Kanji
> {\\k150}花
";

fn session(file: &str) -> DocumentSession {
    DocumentSession::new(open(file, &MemoryIncludes(HashMap::new())), false)
}

fn saved(session: &DocumentSession) -> String {
    String::from_utf8(encode(session.document()).unwrap().bytes).unwrap()
}

fn run(
    session: &mut DocumentSession,
    edit: impl FnOnce(&mut SubtitleDocument) -> bool,
) -> Result<(), CommandRefusal> {
    let revision = session.revision();
    session.run(Command::new("Edit", revision, BTreeSet::new(), false, edit))
}

fn ids(session: &DocumentSession) -> [LineId; 3] {
    [0, 1, 2].map(|nth| line_of(session.document(), "r6m2q4za", nth).id)
}

fn changed(doc: &mut SubtitleDocument, id: LineId, change: impl FnOnce(&mut Line)) -> bool {
    let mut line = Line::clone(doc.line(id).unwrap());
    change(&mut line);
    doc.replace_line(SharedLine::new(line))
}

#[test]
fn an_edit_of_a_karaoke_line_goes_into_its_block_and_undo_brings_it_back() {
    let mut session = session(FILE);
    assert_eq!(saved(&session), FILE);
    let [main, kanji, translation] = ids(&session);
    let text = |session: &DocumentSession, id| {
        String::from_utf8(session.document().line(id).unwrap().text.clone()).unwrap()
    };
    assert_eq!(
        text(&session, main),
        "{\\kf20}{\\kf30}a|あ{\\kf30}#|し{\\kf20}ta {\\kf100}no"
    );
    assert_eq!(text(&session, kanji), "{\\kf20}{\\kf80}明日{\\kf100}の");

    let shifted = DraftChange {
        start: Some(DocumentTime::from_microseconds(5_500_000)),
        text: Some(b"{\\kf40}a|\xe3\x81\x82{\\kf60}ta {\\kf20}n{\\kf30}o".to_vec()),
        ..DraftChange::default()
    };
    assert!(session.edit_draft(main, &shifted));
    assert!(session.commit_draft());
    let expected = FILE
        .replace("[karaoke r6m2q4za] 5 7", "[karaoke r6m2q4za] 5.5 7")
        .replace("~ 20 a|あ\n  + 50 |し\n~ 80 ta", "~ 0 a|あ\n~ 40 ta")
        .replace("~ 100 no", "~ 100 n\n~ 120 o")
        .replace("  1 の", "  2 の");
    assert_eq!(saved(&session), expected);
    assert_eq!(text(&session, kanji), "{\\kf100}明日{\\kf50}の");
    let parts = [kanji, translation].map(|id| session.document().line(id).unwrap().start.value);
    assert_eq!(parts, [DocumentTime::from_microseconds(5_500_000); 2]);

    let alone = run(&mut session, |doc| {
        changed(doc, kanji, |line| line.layer.value = 3)
    });
    assert_eq!(alone, Err(CommandRefusal::LockedLines));
    let all = run(&mut session, |doc| {
        [main, kanji, translation]
            .iter()
            .all(|&id| changed(doc, id, |line| line.layer.value = 3))
    });
    assert!(all.is_ok());
    assert!(saved(&session).contains("style: Romaji\nlayer: 3\ntag: kf"));
    assert!(run(&mut session, |doc| doc.remove_line(kanji)).is_ok());
    assert!(!saved(&session).contains("kanji"));
    assert!(run(&mut session, |doc| doc.remove_line(main)).is_ok());
    assert!(session.document().line(translation).is_none());
    assert!(!saved(&session).contains("karaoke"));

    while session.undo() {}
    assert_eq!(saved(&session), FILE);
}

#[test]
fn a_block_edit_shows_in_its_lines_and_takes_a_kanji_line_in() {
    let file = FILE.replace(
        "@k3m5x2qa 8 9.5\nstyle: Romaji\n> {\\k50}ha{\\k100}na",
        "[karaoke k3m5x2qa] 8 9.5\nstyle: Romaji\n~ 0 ha\n~ 50 na",
    );
    let mut session = session(&file);
    assert_eq!(saved(&session), file);
    let hana = line_of(session.document(), "k3m5x2qa", 0).id;
    let kanji = line_of(session.document(), "m2m2m2m2", 0).id;
    let joined = run(&mut session, |doc| {
        let native = doc.parts().native.clone().unwrap();
        native.format().join_kanji(doc, hana, kanji)
    });
    assert!(joined.is_ok());
    let expected = file
        .replace("~ 50 na\n", "~ 50 na\nkanji-style: Kanji\nkanji:\n  2 花\n")
        .replace("\n@m2m2m2m2 8 9.5\nstyle: Kanji\n> {\\k150}花\n", "");
    assert_eq!(saved(&session), expected);

    assert_eq!(line_of(session.document(), "k3m5x2qa", 1).id, kanji);

    let edited = run(&mut session, |doc| {
        edit_karaoke(doc, hana, |block| {
            block.set_inline_fx(1, 1, Some("paint"));
            block.syllables[0].set_reading(Some("は"));
        })
        .is_ok()
    });
    assert!(edited.is_ok());
    let line = session.document().line(hana).unwrap();
    assert_eq!(line.text, "{\\k50}ha|は{\\k100\\-paint}na".as_bytes());
    assert_eq!(
        saved(&session),
        expected.replace("~ 0 ha\n~ 50 na\n", "~ 0 ha|は\n~ 50 na\n  fx: paint\n")
    );
    while session.undo() {}
    assert_eq!(saved(&session), file);
}

#[test]
fn a_block_stays_together_when_lines_come_between_or_it_moves() {
    let mut session = session(FILE);
    let [main, kanji, translation] = ids(&session);
    let order = |session: &DocumentSession| -> Vec<LineId> {
        session.document().lines().map(|line| line.id).collect()
    };
    let opened = order(&session);
    let mut selection = Selection::single(main);
    selection.selected = [main].into();
    session.set_selection(selection);
    duplicate_lines(&mut session, None, false).unwrap();
    let now = order(&session);
    assert_eq!(now[..3], [main, kanji, translation]);
    assert_eq!(now[4..], opened[3..]);
    let file = saved(&session);
    let block = &FILE[FILE.find("[karaoke").unwrap()..FILE.find("\n@k3m5x2qa").unwrap()];
    assert!(
        file.contains(block) && file.matches("[karaoke ").count() == 2,
        "{file}"
    );
    assert!(session.undo());
    assert_eq!(saved(&session), FILE);

    assert!(run(&mut session, |doc| doc.move_line(main, None)).is_ok());
    let moved = [&opened[3..], &[main, kanji, translation]].concat();
    assert_eq!(order(&session), moved);
    let file = saved(&session);
    assert!(file.find("[karaoke").unwrap() > file.find("@m2m2m2m2").unwrap());
    assert!(session.undo());
    assert_eq!(saved(&session), FILE);
}

#[test]
fn a_line_that_a_block_cannot_take_in_stays_a_line() {
    let effect = "\n[effect e2c5m7qa] gradient\nsource: m2m2m2m2\nmode: by-line\n";
    let file = FILE.replace(
        "@k3m5x2qa 8 9.5\nstyle: Romaji\n> {\\k50}ha{\\k100}na",
        "[karaoke k3m5x2qa] 8 9.5\nstyle: Romaji\n~ 0 ha\n~ 50 na",
    ) + effect;
    let mut session = session(&file);
    assert_eq!(saved(&session), file);
    let hana = line_of(session.document(), "k3m5x2qa", 0).id;
    let kanji = line_of(session.document(), "m2m2m2m2", 0).id;
    let joined = run(&mut session, |doc| {
        let native = doc.parts().native.clone().unwrap();
        native.format().join_kanji(doc, hana, kanji)
    });
    assert_eq!(joined, Err(CommandRefusal::Invalid));
    assert!(session.edit_draft_text(kanji, b"{\\k50}ha{\\k100}na".to_vec()));
    assert!(session.commit_draft());
    assert!(saved(&session).contains("@m2m2m2m2 8 9.5\nstyle: Kanji\n> {\\k50}ha{\\k100}na\n"));

    let mut session = self::session(FILE);
    let line = line_of(session.document(), "k3m5x2qa", 0).id;
    assert!(session.edit_draft_text(line, b"{\\k50}ha{\\kf40}na".to_vec()));
    assert!(session.commit_draft());
    assert!(saved(&session).contains("@k3m5x2qa 8 9.5\nstyle: Romaji\n> {\\k50}ha{\\kf40}na\n"));
}

#[test]
fn a_line_that_gets_karaoke_tags_becomes_a_block() {
    let mut session = session(FILE);
    let line = line_of(session.document(), "k3m5x2qa", 0);
    assert!(session.edit_draft_text(line.id, b"{\\k50}ha{\\k40}na".to_vec()));
    assert!(session.commit_draft());
    let mut copy = line_of(session.document(), "m2m2m2m2", 0);
    copy.text = b"{\\k150}sa".to_vec();
    let copied = run(&mut session, |doc| {
        doc.insert_line_after(copy.id, &SharedLine::new(copy.clone()))
            .is_some()
    });
    assert!(copied.is_ok());
    let expected = FILE.replace(
        "@k3m5x2qa 8 9.5\nstyle: Romaji\n> {\\k50}ha{\\k100}na",
        "[karaoke k3m5x2qa] 8 9.5\nstyle: Romaji\n~ 0 ha\n~ 50 na\n~ 90",
    );
    let now = saved(&session);
    let added = now.strip_prefix(expected.as_str()).expect(&now);
    assert!(added.starts_with("\n[karaoke ") && added.ends_with("] 8 9.5\nstyle: Kanji\n~ 0 sa\n"));
    assert_eq!(saved(&session), now);
    let marked = run(&mut session, |doc| {
        changed(doc, line.id, |line| line.bookmark = true)
    });
    assert_eq!(marked, Err(CommandRefusal::LockedLines));
    while session.undo() {}
    assert_eq!(saved(&session), FILE);
}

#[test]
fn the_line_editor_types_into_a_karaoke_block_and_splits_it_before_a_syllable() {
    let block = |id: &str, times: &str, syllables: &str| {
        format!("\n[karaoke {id}] {times}\nstyle: Romaji\n{syllables}")
    };
    let head = "HikariSub Source 1\nseed: q4m7d2xa\n\n[style Romaji]\nfont: 48 Arial\n";
    let file = format!(
        "{head}{}",
        block("r6m2q4za", "5 7", "~ 0 ki\n~ 50 ra\n~ 90 ra\n")
    );
    let mut session = session(&file);
    let line = line_of(session.document(), "r6m2q4za", 0).id;
    session.set_selection(Selection::single(line));
    let mut editor = LineEditorState::new();
    editor.set_show_tags(true, &session);
    editor.reload_from_session(&session);
    assert_eq!(editor.problem(), EditorProblem::None);

    assert!(editor.text_edited(&mut session, "{\\k50}ka{\\k40}ra{\\k110}ra", 7));
    assert!(editor.commit(&mut session));
    assert_eq!(saved(&session), file.replace("~ 0 ki", "~ 0 ka"));
    assert!(session.undo());
    editor.reload_from_session(&session);
    assert_eq!(saved(&session), file);

    for caret in ["ki", "ki|"] {
        let role = EditorTextRole::Original;
        assert!(editor.split_line_here(&mut session, role, caret.len(), SplitTimeMode::Keep));
        let first = block("r6m2q4za", "5 7", "~ 0 ki\n~ 50\n");
        let now = saved(&session);
        let second = now.strip_prefix(&format!("{head}{first}")).expect(&now);
        assert!(
            second.ends_with("] 5 7\nstyle: Romaji\n~ 0 ra\n~ 40 ra\n~ 150\n"),
            "{now}"
        );
        assert!(session.undo());
        editor.reload_from_session(&session);
        assert_eq!(saved(&session), file);
    }
}

#[test]
fn the_picture_shows_karaoke_as_a_compile_writes_it() {
    let texts = |script: &[u8]| -> Vec<String> {
        let document = load_ass(script).document;
        let lines = document.lines().filter(|line| !line.comment);
        lines
            .map(|line| String::from_utf8(line.text.clone()).unwrap())
            .collect()
    };
    let file = FILE.replace("  2 明日\n", "  1 明日|あした\n  1 #|た\n");
    let mut session = session(&file);
    let picture = |document: &SubtitleDocument| {
        let options = SaveOptions::default();
        texts(&ShownScript::default().write(document, None, &BTreeSet::new(), options))
    };
    let compiled = |file: &str| {
        let hss = parse_hss(file.as_bytes()).document;
        let options = CompileOptions::default();
        let compiled = compile_to_ass(&hss, None, &NoopGeneratorProvider, &options);
        texts(&compiled.unwrap().ass_bytes)
    };
    let shown = picture(session.document());
    assert_eq!(shown[0], "{\\kf20}{\\kf60}a{\\kf20}ta {\\kf100}no");
    assert_eq!(shown, compiled(&file));
    let view = GeneratedView::default();
    let on_video = with_generated_lines(session.document(), &view, &BTreeSet::new());
    assert_eq!(on_video.lines().next().unwrap().text, shown[0].as_bytes());

    let [main, ..] = ids(&session);
    let typed = "{\\kf80\\-paint}ka|か{\\kf20}ta {\\kf100}no";
    let mut draft = session.document().clone();
    changed(&mut draft, main, |line| {
        line.text = typed.as_bytes().to_vec()
    });
    let shown = picture(&draft);
    assert_eq!(shown[0], "{\\kf80}ka{\\kf20}ta {\\kf100}no");
    assert!(session.edit_draft_text(main, typed.as_bytes().to_vec()));
    assert!(session.commit_draft());
    assert_eq!(picture(session.document())[0], shown[0]);
    assert_eq!(picture(session.document()), compiled(&saved(&session)));
}

#[test]
fn a_generated_line_names_the_line_of_its_own_part() {
    let session = session(FILE);
    let id = |id| HssId::parse(id).unwrap();
    let place = MadePlace::new(id("t5k2m7qa"));
    let places = [
        place.clone().number("syl", 1),
        place.clone().word("kanji").number("syl", 1),
        place.word("translation"),
    ];
    let made = places.map(|place| GeneratedAssLine {
        comment: false,
        layer: 0,
        start: DocumentTime::from_microseconds(5_000_000),
        end: DocumentTime::from_microseconds(7_000_000),
        style: "Romaji".to_owned(),
        actor: String::new(),
        margin_left: 0,
        margin_right: 0,
        margin_vertical: 0,
        effect: "fx".to_owned(),
        text: "ta".to_owned(),
        extradata: Vec::new(),
        place: Some(place),
    });
    let view = GeneratedView {
        lines: Arc::new([(id("r6m2q4za"), made.to_vec())].into()),
        ..GeneratedView::default()
    };
    let shown = with_generated_lines(session.document(), &view, &BTreeSet::new());
    let sources: Vec<LineId> = shown.lines().map(|line| line.generated_from()).collect();
    assert_eq!(sources[..3], ids(&session));
}

fn edit(file: &str, nth: usize) -> (DocumentSession, LineEditorState) {
    let mut session = session(file);
    let line = ids(&session)[nth];
    session.set_selection(Selection::single(line));
    let mut editor = LineEditorState::new();
    editor.set_editable(true);
    editor.reload_from_session(&session);
    (session, editor)
}

fn retype(session: &mut DocumentSession, editor: &mut LineEditorState, text: &str) {
    assert!(editor.text_edited(session, text, 0), "{text}");
    assert_eq!(editor.text(), text, "the field keeps what is typed");
}

#[test]
fn the_line_editor_edits_a_block_as_syllable_text() {
    let (mut session, mut editor) = edit(FILE, 0);
    assert_eq!(editor.text(), "a[あ]|ta_|no");
    let drawn = "atano".len();
    assert_eq!(editor.measures().chars, drawn);

    for typing in [
        "a[あ]|ta_|n|o",
        "a[あ]|ta_|n[|o",
        "a[あ]|ta_|n[ん|o",
        "a[あ]|ta_|n[ん]|o",
    ] {
        retype(&mut session, &mut editor, typing);
    }
    assert_eq!(editor.measures().chars, drawn);
    assert!(editor.set_time(&mut session, TimeFieldRole::End, "0:00:07.40"));
    assert!(editor.commit(&mut session));
    let split = FILE
        .replace("] 5 7\n", "] 5 7.4\n")
        .replace("~ 100 no\n", "~ 100 n|ん\n~ 150 o\n")
        .replace("  1 の\n", "  2 の\n");
    assert_eq!(saved(&session), split);

    retype(&mut session, &mut editor, "ata_|n[ん]|o");
    retype(&mut session, &mut editor, "a[あ]|ta_|n[ん]|o");
    editor.commit(&mut session);
    assert_eq!(
        saved(&session),
        split,
        "a separator typed again has its time back"
    );

    assert!(session.undo());
    assert_eq!(saved(&session), FILE);
    editor.reload_from_session(&session);
    assert_eq!(editor.text(), "a[あ]|ta_|no");
}

#[test]
fn a_split_in_the_line_editor_leaves_both_parts_their_syllables_and_times() {
    let role = EditorTextRole::Original;
    let (mut session, mut editor) = edit(FILE, 0);
    assert!(!editor.can_split_here(role, 6), "inside a syllable");
    for beside_the_separator in [8, 9] {
        assert!(editor.can_split_here(role, beside_the_separator));
        let estimate = SplitTimeMode::Estimate;
        assert!(editor.split_line_here(&mut session, role, beside_the_separator, estimate));
        let split = saved(&session);
        let first = "] 5 6\nstyle: Romaji\ntag: kf\n~ 20 a|あ\n  + 50 |し\n~ 80 ta\n";
        assert!(split.contains(first), "{split}");
        let second = "] 6 7\nstyle: Romaji\ntag: kf\n~ 0 no\n";
        assert!(split.contains(second), "{split}");
        for kept in ["  2 明日\n", "の\n", "translation: Tomorrow\n"] {
            assert_eq!(split.matches(kept).count(), 1, "{split}");
        }
        assert!(session.undo());
        assert_eq!(saved(&session), FILE);
        editor.reload_from_session(&session);
    }
}

#[test]
fn an_edit_of_a_block_that_is_selected_whole_stays_in_its_line() {
    let (mut session, mut editor) = edit(FILE, 0);
    let [main, kanji, translation] = ids(&session);
    let next = line_of(session.document(), "k3m5x2qa", 0).id;
    let select = |session: &mut DocumentSession, active| {
        session.set_selection(Selection {
            selected: BTreeSet::from([main, kanji, translation]),
            ..Selection::single(active)
        });
    };
    select(&mut session, main);
    editor.reload_from_session(&session);
    retype(&mut session, &mut editor, "a[あ]|ta_|na");
    assert!(editor.choose_style(&mut session, "Kanji"));
    let sung = FILE.replace("~ 100 no", "~ 100 na");
    let sung = sung.replacen("] 5 7\nstyle: Romaji", "] 5 7\nstyle: Kanji", 1);
    assert_eq!(saved(&session), sung);
    assert!(editor.next_line(&mut session, true));
    assert_eq!(session.selection().active, Some(next));

    select(&mut session, kanji);
    editor.reload_from_session(&session);
    retype(&mut session, &mut editor, "{\\kf20}{\\kf80}今日{\\kf100}の");
    assert!(editor.commit(&mut session));
    assert_eq!(saved(&session), sung.replace("明日", "今日"));
}

#[test]
fn only_the_main_line_of_a_block_is_syllable_text() {
    let (mut session, mut editor) = edit(FILE, 1);
    assert_eq!(editor.text(), "{\\kf20}{\\kf80}明日{\\kf100}の");
    assert!(editor.editable());
    retype(&mut session, &mut editor, "{\\kf20}{\\kf80}今日{\\kf100}の");
    assert!(editor.commit(&mut session));
    assert_eq!(saved(&session), FILE.replace("明日", "今日"));
}
