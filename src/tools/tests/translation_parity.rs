use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{SubtitleFormat, decode_styles};
use hikari_tools::translation_mode::{
    OriginalColumns, move_tags_from_original, paste_translation, toggle_unconfirmed,
    turn_off_translation_mode, turn_on_translation_mode_step,
};
use hikari_tools::translation_project::honya_folder;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const K_STYLES: &str = "\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
Style: O,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n\n";

fn pairs_script() -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n{K_STYLES}\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\x0cD,Gate\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,Tower\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,,Wall\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,\n"
    )
}

fn plain_script() -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\n\n{K_STYLES}\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,B\n"
    )
}

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn saved(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).unwrap()
}

fn events_from(file: &str) -> &str {
    &file[file.find("Format: Layer").unwrap()..]
}

fn select_rows(session: &mut DocumentSession, rows: &[usize]) {
    let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
    let selected: BTreeSet<_> = rows.iter().map(|&r| ids[r]).collect();
    let active = Some(ids[rows[0]]);
    session.set_selection(Selection {
        active,
        selected,
        anchor: active,
        extent: None,
    });
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

// parity: TranslatorMode.TurningOnIsOneStepAndUndoTakesItBack
#[test]
fn turning_on_is_one_step_and_undo_takes_it_back() {
    let plain = plain_script();
    let mut session = DocumentSession::new(load(&plain), false);
    let steps = session.history_size();
    turn_on_translation_mode_step(&mut session).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Turning on translator mode"
    );
    let d = session.document();
    assert_eq!(d.script_info(b"TLMode"), Some(&b"Yes"[..]));
    assert_eq!(d.script_info(b"TLMode Style"), Some(&b"TLmode"[..]));
    let styles = decode_styles(d);
    assert_eq!(styles.len(), 3);
    assert_eq!(styles.last().unwrap().name, b"TLmode");
    assert_eq!(styles.last().unwrap().alignment, b"8");
    assert_eq!(styles.last().unwrap().fontname, b"Arial");
    assert_eq!(
        turn_on_translation_mode_step(&mut session).unwrap_err(),
        CommandRefusal::Invalid
    );
    assert!(session.undo());
    assert!(session.document().script_info(b"TLMode").is_none());
    assert!(session.document().script_info(b"TLMode Style").is_none());
    assert_eq!(decode_styles(session.document()).len(), 2);
    assert_eq!(saved(session.document()), plain);
}

// parity: TranslatorMode.OnlyForAss
#[test]
fn only_for_ass() {
    let mut srt = load("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A\n");
    srt.set_format(SubtitleFormat::Srt);
    let mut session = DocumentSession::new(srt, false);
    assert_eq!(
        turn_on_translation_mode_step(&mut session).unwrap_err(),
        CommandRefusal::Invalid
    );
}

// parity: TranslatorMode.AnAssFileWithoutScriptInfoGetsTheSection
#[test]
fn an_ass_file_without_script_info_gets_the_section() {
    let plain = plain_script();
    let sectionless = format!("{K_STYLES}{}", &plain[plain.find("[Events]").unwrap()..]);
    let mut session = DocumentSession::new(load(&sectionless), false);
    turn_on_translation_mode_step(&mut session).unwrap();
    assert_eq!(session.document().script_info(b"TLMode"), Some(&b"Yes"[..]));
    let file = saved(session.document());
    assert_eq!(
        &file[..file.find("[V4+ Styles]").unwrap()],
        "[Script Info]\nTLMode Style: TLmode\nTLMode: Yes\n\n"
    );
    assert!(session.undo());
    assert_eq!(saved(session.document()), sectionless);

    let mut pasted = DocumentSession::new(load(&sectionless), false);
    paste_translation(&mut pasted, b"a\nb\n", b"txt", None).unwrap();
    assert_eq!(
        pasted.document().script_info(b"TLMode Showtl"),
        Some(&b"Yes"[..])
    );
    assert_eq!(pasted.document().lines().next().unwrap().translation, b"a");
    assert!(
        saved(pasted.document()).starts_with(
            "[Script Info]\nTLMode Style: TLmode\nTLMode: Yes\nTLMode Showtl: Yes\n\n"
        )
    );
}

// parity: TranslatorMode.PlainTextIsRefused
#[test]
fn plain_text_is_refused() {
    let mut doc = load("[Events]\nDialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,first line\n");
    doc.set_format(SubtitleFormat::PlainText);
    assert_eq!(doc.parts().format, SubtitleFormat::PlainText);
    let mut session = DocumentSession::new(doc.clone(), false);
    let steps = session.history_size();
    assert_eq!(
        turn_on_translation_mode_step(&mut session).unwrap_err(),
        CommandRefusal::Invalid
    );
    assert_eq!(
        paste_translation(&mut session, b"a\nb\n", b"txt", None).unwrap_err(),
        CommandRefusal::Invalid
    );
    assert_eq!(session.history_size(), steps);
    assert!(session.document().script_info(b"TLMode").is_none());
    assert!(!doc.set_script_info(b"TLMode", b"Yes".to_vec()));
}

// parity: TranslatorMode.TurningOffAndOnRoundTripsTheTLModeFile
#[test]
fn turning_off_and_on_round_trips_the_tl_mode_file() {
    let pairs = pairs_script();
    let mut session = DocumentSession::new(load(&pairs), false);
    {
        let lines: Vec<_> = session.document().lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].unconfirmed);
        assert_eq!(lines[1].translation, b"Wieza");
        assert!(lines[2].translation.is_empty());
        assert_eq!(saved(session.document()), pairs);
    }

    let steps = session.history_size();
    turn_off_translation_mode(&mut session).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Turning off translator mode"
    );
    let off = saved(session.document());
    assert_eq!(
        events_from(&off),
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Wall\n"
    );
    assert!(!off.contains("TLMode"));
    assert!(!off.contains("Style: O,"));
    {
        let reloaded = load(&off);
        assert_eq!(reloaded.lines().count(), 3);
        for l in reloaded.lines() {
            assert!(!l.unconfirmed);
            assert!(l.translation.is_empty());
        }
    }

    assert!(session.undo());
    assert_eq!(saved(session.document()), pairs);
    assert!(session.document().lines().next().unwrap().unconfirmed);

    select_rows(&mut session, &[1]);
    toggle_unconfirmed(&mut session).unwrap();
    let marked = saved(session.document());
    assert!(
        marked.contains(
            "Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,\\fD,Tower\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n"
        ),
        "{marked}"
    );
    let reloaded = load(&marked);
    let lines: Vec<_> = reloaded.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].unconfirmed);
    assert!(lines[1].unconfirmed);
    assert!(!lines[2].unconfirmed);
}

// parity: TranslatorMode.TurnedOffThenOnAgainMakesANewTLModeStyle
#[test]
fn turned_off_then_on_again_makes_a_new_tl_mode_style() {
    let mut session = DocumentSession::new(load(&pairs_script()), false);
    turn_off_translation_mode(&mut session).unwrap();
    turn_on_translation_mode_step(&mut session).unwrap();
    assert_eq!(
        session.document().script_info(b"TLMode Style"),
        Some(&b"TLmode"[..])
    );
    assert_eq!(session.document().script_info(b"TLMode"), Some(&b"Yes"[..]));
    assert_eq!(
        events_from(&saved(session.document())),
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Wall\n"
    );
}

// parity: NotConfirmed.FlipsEverySelectedLineAsOneStep
#[test]
fn flips_every_selected_line_as_one_step() {
    let mut session = DocumentSession::new(load(&pairs_script()), false);
    select_rows(&mut session, &[0, 2]);
    let steps = session.history_size();
    toggle_unconfirmed(&mut session).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Mark unconfirmed"
    );
    {
        let lines: Vec<_> = session.document().lines().collect();
        assert!(!lines[0].unconfirmed);
        assert!(!lines[1].unconfirmed);
        assert!(lines[2].unconfirmed);
    }
    assert!(saved(session.document()).contains(
        "Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,\\fD,Wall\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,\n"
    ));
    assert!(session.undo());
    let lines: Vec<_> = session.document().lines().collect();
    assert!(lines[0].unconfirmed);
    assert!(!lines[2].unconfirmed);
}

// parity: NotConfirmed.IsItsOwnStepNotJoinedToTheNextEdit
#[test]
fn is_its_own_step_not_joined_to_the_next_edit() {
    let mut session = DocumentSession::new(load(&pairs_script()), false);
    select_rows(&mut session, &[1]);
    let id = session.document().lines().nth(1).unwrap().id;
    let steps = session.history_size();
    toggle_unconfirmed(&mut session).unwrap();
    assert!(session.edit_draft_text(id, b"Turret".to_vec()));
    assert!(session.commit_draft());
    assert_eq!(session.history_size(), steps + 2);
    assert_eq!(session.history_steps()[steps].name, b"Mark unconfirmed");
    assert!(session.undo());
    assert_eq!(session.document().lines().nth(1).unwrap().text, b"Tower");
    assert!(session.document().lines().nth(1).unwrap().unconfirmed);
    assert!(session.undo());
    assert!(!session.document().lines().nth(1).unwrap().unconfirmed);

    let mut drafted = DocumentSession::new(load(&pairs_script()), false);
    select_rows(&mut drafted, &[1]);
    let drafted_id = drafted.document().lines().nth(1).unwrap().id;
    let before = drafted.history_size();
    assert!(drafted.edit_draft_text(drafted_id, b"Turret".to_vec()));
    toggle_unconfirmed(&mut drafted).unwrap();
    assert_eq!(drafted.history_size(), before + 2);
    assert_ne!(drafted.history_steps()[before].name, b"Mark unconfirmed");
    assert_eq!(
        drafted.history_steps()[before + 1].name,
        b"Mark unconfirmed"
    );
    assert!(drafted.draft_line().is_none());
    assert!(drafted.undo());
    assert!(!drafted.document().lines().nth(1).unwrap().unconfirmed);
    assert_eq!(drafted.document().lines().nth(1).unwrap().text, b"Turret");
}

// parity: NotConfirmed.OnlyInTranslationMode
#[test]
fn only_in_translation_mode() {
    let mut plain = DocumentSession::new(load(&plain_script()), false);
    select_rows(&mut plain, &[0]);
    assert_eq!(
        toggle_unconfirmed(&mut plain).unwrap_err(),
        CommandRefusal::Invalid
    );
    let mut pairs = DocumentSession::new(load(&pairs_script()), false);
    pairs.set_selection(Selection::default());
    assert_eq!(
        toggle_unconfirmed(&mut pairs).unwrap_err(),
        CommandRefusal::Invalid
    );
}

// parity: MovingTags.SplitsTheOverrideBlocksFromTheText
#[test]
fn splits_the_override_blocks_from_the_text() {
    let cases = [
        ("{\\i1}Gate keeper", "Gate keeper", "{\\i1}", 5usize),
        ("Gate {\\i1}keeper{\\i0}", "Gate keeper", "{\\i1}{\\i0}", 0),
        ("{\\b1}{\\i1}A}{B", "AB", "{\\b1\\i1}", 8),
        ("a}b", "a}b", "", 0),
        ("a}b{c}", "a}bb", "{c}{c}", 0),
        ("{\\an8}top {open", "top {open", "{\\an8}", 6),
        ("{\\fn\u{1D400}}x", "x", "{\\fn\u{1D400}}", 7),
    ];
    for (text, orig, tl, caret) in cases {
        let moved = move_tags_from_original(text.as_bytes()).expect(text);
        assert_eq!(String::from_utf8(moved.original).unwrap(), orig, "{text}");
        assert_eq!(String::from_utf8(moved.translation).unwrap(), tl, "{text}");
        assert_eq!(moved.caret, caret, "{text}");
    }
    assert!(move_tags_from_original(b"Gate keeper").is_none());
    assert!(move_tags_from_original(b"{\\i1 never closed").is_none());
    assert!(move_tags_from_original(b"").is_none());
}

// parity: MovingTagsCapture.ReplaysTheLegacyObservations
#[test]
fn replays_the_legacy_observations() {
    struct Call {
        tl: bool,
        mv: bool,
        visual: i32,
    }
    struct Case {
        name: String,
        text: String,
        translation: String,
        calls: Vec<Call>,
    }

    let cases_path = repo_root().join("tests/fixtures/legacy-cases/inputs/tag-move-cases.txt");
    let obs_path = repo_root()
        .join("tests/fixtures/legacy-observations/local-e5-tag-move-20261012/observations.jsonl");
    let raw_cases = fs::read_to_string(&cases_path).unwrap();
    let mut cases: Vec<Case> = Vec::new();
    let mut state = (true, true, 0i32);
    for line in raw_cases.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if let Some(name) = line.strip_prefix("case ") {
            cases.push(Case {
                name: name.to_owned(),
                text: String::new(),
                translation: String::new(),
                calls: Vec::new(),
            });
            state = (true, true, 0);
        } else if fields[0] == "line" {
            let last = cases.last_mut().unwrap();
            last.text = fields[1].to_owned();
            if fields.len() > 2 {
                last.translation = fields[2].to_owned();
            }
        } else if fields[0] == "state" {
            state = (
                fields[1] == "1",
                fields[2] == "1",
                fields[3].parse().unwrap(),
            );
        } else if fields[0] == "call" {
            cases.last_mut().unwrap().calls.push(Call {
                tl: state.0,
                mv: state.1,
                visual: state.2,
            });
        }
    }
    assert!(cases.len() >= 34);

    let obs_raw = fs::read_to_string(&obs_path).unwrap();
    let mut observed: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for line in obs_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let obj: serde_json::Value = serde_json::from_str(trimmed).unwrap();
        let name = obj["case"].as_str().unwrap().to_owned();
        observed.insert(name, obj);
    }
    assert_eq!(observed.len(), cases.len());

    let mut splits = 0usize;
    let mut widths_differ = 0usize;
    for c in &cases {
        let legacy = &observed[&c.name];
        assert_eq!(legacy["text"].as_str().unwrap(), c.text, "{}", c.name);
        assert_eq!(
            legacy["translation"].as_str().unwrap(),
            c.translation,
            "{}",
            c.name
        );
        let on_linux = legacy["linux"].as_array().unwrap();
        let on_windows = if legacy["windows"].is_string() {
            on_linux
        } else {
            widths_differ += 1;
            legacy["windows"].as_array().unwrap()
        };
        assert_eq!(on_linux.len(), c.calls.len());
        assert_eq!(on_windows.len(), c.calls.len());
        for (n, call) in c.calls.iter().enumerate() {
            let eligible = call.tl && call.mv && call.visual <= 0 && c.translation.is_empty();
            let moved = if eligible {
                move_tags_from_original(c.text.as_bytes())
            } else {
                None
            };
            for (utf16_units, build) in [(false, &on_linux[n]), (true, &on_windows[n])] {
                assert_eq!(build["split"].as_bool().unwrap(), moved.is_some());
                let Some(ref m) = moved else {
                    continue;
                };
                splits += 1;
                let edit = build["edit"].as_str().unwrap();
                assert_eq!(String::from_utf8_lossy(&m.translation), edit);
                assert_eq!(
                    String::from_utf8_lossy(&m.original),
                    build["orig"].as_str().unwrap()
                );
                assert!(build["focus"].as_bool().unwrap());
                let sel = build["selection"].as_array().unwrap();
                assert_eq!(sel.len(), 2);
                assert_eq!(sel[0].as_i64(), sel[1].as_i64());
                let edit_u16: Vec<u16> = edit.encode_utf16().collect();
                let before_u16 = &edit_u16[..m.caret.min(edit_u16.len())];
                let before_str = String::from_utf16(before_u16).unwrap();
                let expected_caret = if utf16_units {
                    before_u16.len()
                } else {
                    before_str.chars().count()
                };
                assert_eq!(sel[1].as_u64().unwrap() as usize, expected_caret);
            }
        }
    }
    assert!(splits >= 50);
    assert_eq!(widths_differ, 2);
}

// parity: OriginalColumns.LoadTakesTheDocumentAndTheOption
#[test]
fn load_takes_the_document_and_the_option() {
    let doc = |extra: &str| load(&format!("[Script Info]\n{extra}[Events]\n"));
    assert!(OriginalColumns::new().observe(&doc("TLMode: Yes\nTLMode Showtl: Yes\n"), false));
    assert!(OriginalColumns::new().observe(&doc("TLMode: Yes\n"), true));
    assert!(!OriginalColumns::new().observe(&doc("TLMode: Yes\n"), false));
    assert!(!OriginalColumns::new().observe(&doc("TLMode Showtl: Yes\n"), true));
    let mut columns = OriginalColumns::new();
    let on = doc("TLMode: Yes\n");
    assert!(!columns.observe(&on, false));
    assert!(!columns.observe(&on, true));
}

// parity: OriginalColumns.FollowsTheSwitchPasteAndUndo
#[test]
fn follows_the_switch_paste_and_undo() {
    let mut session = DocumentSession::new(load(&plain_script()), false);
    let mut columns = OriginalColumns::new();
    assert!(!columns.observe(session.document(), false));
    turn_on_translation_mode_step(&mut session).unwrap();
    columns.turned_on(session.document(), false);
    assert!(!columns.observe(session.document(), false));
    paste_translation(&mut session, b"a\nb\n", b"txt", None).unwrap();
    columns.pasted(session.document());
    assert!(columns.observe(session.document(), false));
    turn_off_translation_mode(&mut session).unwrap();
    columns.turned_off(session.document());
    assert!(!columns.observe(session.document(), false));
    turn_on_translation_mode_step(&mut session).unwrap();
    columns.turned_on(session.document(), false);
    assert!(!columns.observe(session.document(), false));
    assert!(session.undo());
    assert!(session.document().script_info(b"TLMode").is_none());
    assert!(columns.observe(session.document(), false));
    assert!(session.undo());
    assert!(columns.observe(session.document(), false));
    assert!(columns.observe(session.document(), false));
}

// parity: OriginalColumns.UndoWithoutShowtlFollowsTheOption
#[test]
fn undo_without_showtl_follows_the_option() {
    let mut session = DocumentSession::new(load(&plain_script()), false);
    let mut columns = OriginalColumns::new();
    columns.observe(session.document(), true);
    turn_on_translation_mode_step(&mut session).unwrap();
    columns.turned_on(session.document(), true);
    assert!(columns.shown());
    assert!(session.undo());
    assert!(!columns.observe(session.document(), true));
    assert!(session.redo());
    assert!(columns.observe(session.document(), true));
    assert!(session.undo());
    assert!(!columns.observe(session.document(), false));
    assert!(session.redo());
    assert!(!columns.observe(session.document(), false));
}

// parity: OriginalColumns.ASettingChangeAppliesInTranslatorModeAndShowtlStillWins
#[test]
fn a_setting_change_applies_in_translator_mode_and_showtl_still_wins() {
    let doc = |extra: &str| load(&format!("[Script Info]\n{extra}[Events]\n"));
    let on = doc("TLMode: Yes\n");
    let mut plain = OriginalColumns::new();
    assert!(!plain.observe(&on, false));
    plain.setting_changed(&on, true);
    assert!(plain.observe(&on, true));
    plain.setting_changed(&on, false);
    assert!(!plain.observe(&on, false));

    let showtl = doc("TLMode: Yes\nTLMode Showtl: Yes\n");
    let mut forced = OriginalColumns::new();
    assert!(forced.observe(&showtl, true));
    forced.setting_changed(&showtl, false);
    assert!(forced.shown());

    let off = doc("");
    let mut outside = OriginalColumns::new();
    assert!(!outside.observe(&off, false));
    outside.setting_changed(&off, true);
    assert!(!outside.shown());
}

// parity: HonyaFolder.InAProjectItIsTheRootOrTheGlossarySubfolder
#[test]
fn in_a_project_it_is_the_root_or_the_glossary_subfolder() {
    assert_eq!(
        honya_folder(
            Some(Path::new("/show")),
            "",
            Some(Path::new("/show/ep01/a.ass")),
            "elsewhere"
        ),
        Some(PathBuf::from("/show"))
    );
    assert_eq!(
        honya_folder(Some(Path::new("/show")), " honya/ ", None, ""),
        Some(PathBuf::from("/show/honya/"))
    );
    assert_eq!(
        honya_folder(Some(Path::new("/show")), "a/../b", None, ""),
        Some(PathBuf::from("/show/b"))
    );
}

// parity: HonyaFolder.TheGlossarySettingNeverLeavesTheProject
#[test]
fn the_glossary_setting_never_leaves_the_project() {
    assert_eq!(
        honya_folder(Some(Path::new("/show")), "../other", None, ""),
        None
    );
    assert_eq!(
        honya_folder(Some(Path::new("/show")), "/etc", None, ""),
        None
    );
    assert_eq!(
        honya_folder(Some(Path::new("/show")), "a/../../x", None, ""),
        None
    );
}

// parity: HonyaFolder.OutsideAProjectTheScriptInfoPointerNamesItBesideTheFile
#[test]
fn outside_a_project_the_script_info_pointer_names_it_beside_the_file() {
    assert_eq!(
        honya_folder(
            None,
            "ignored",
            Some(Path::new("/subs/ep01.ass")),
            "../honya"
        ),
        Some(PathBuf::from("/honya"))
    );
    assert_eq!(
        honya_folder(None, "", Some(Path::new("/subs/ep01.ass")), "."),
        Some(PathBuf::from("/subs/"))
    );
    assert_eq!(
        honya_folder(None, "", Some(Path::new("/subs/ep01.ass")), ""),
        None
    );
    assert_eq!(honya_folder(None, "", None, "honya"), None);
}
