#![forbid(unsafe_code)]

mod common;

use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_grid_core::{
    AegisubFold, FOLD_KEY, JumpTarget, JumpTargetKind, aegisub_folds, convert_folds_to_groups,
    fold_conversion, jump_frame, parse_jump_target,
};
use hikari_subtitle::{GroupMarker, Line, LineId, LineVisibility};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

fn fixture(name: &str) -> SubtitleDocument {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/aegisub-extradata")
        .join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    SubtitleDocument::new(load_ass(&bytes).document)
}

fn shape(doc: &SubtitleDocument) -> String {
    let marker = |g: GroupMarker| match g {
        GroupMarker::Description => "[D]",
        GroupMarker::Opened => "[o]",
        GroupMarker::Closed => "[c]",
        GroupMarker::None => "",
    };
    let mut out = String::new();
    for line in doc.lines() {
        out.push_str(&String::from_utf8_lossy(&line.text));
        for &g in &line.outer_groups {
            out.push_str(marker(g));
        }
        out.push_str(marker(line.group));
        out.push_str(if line.visibility == LineVisibility::Hidden {
            "h|"
        } else {
            "|"
        });
    }
    out
}

fn has_fold_entry(line: &Line) -> bool {
    line.extra.iter().any(|e| e.key == FOLD_KEY)
}

const CONVERTED: &str = "Outer fold opens[D]|Outer fold opens[o]|Inner fold opens, collapsed[o][D]|\
Inner fold opens, collapsed[o][c]h|{\\i1}Inside both{\\i0}[o][c]h|Inner fold closes[o][c]h|\
Outer fold closes[o]|First adjacent fold[D]|First adjacent fold[o]|\
First adjacent fold ends[o]|Second adjacent fold[D]|Second adjacent fold[o]|\
Second adjacent fold ends, with a script value[o]|Shares the script value|\
Names an id with no entry|";

// parity: FoldGroups.NestedAndAdjacentFoldsBecomeLineGroupsInOneStep
#[test]
fn nested_and_adjacent_folds_become_line_groups_in_one_step() {
    let mut session = DocumentSession::new(fixture("folds.aegisub.ass"), false);
    let before = shape(session.document());
    assert_eq!(fold_conversion(session.document()).converted, 4);
    let steps = session.history_size();
    let result = convert_folds_to_groups(&mut session).expect("convert folds");
    assert_eq!(result.converted, 4);
    assert_eq!(result.skipped, 0);
    assert_eq!(shape(session.document()), CONVERTED);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Converting folds to line groups"
    );
    assert!(common::line_at(session.document(), 0).comment);
    assert!(session.last_group_break().is_empty());
    assert_eq!(fold_conversion(session.document()).converted, 0);
    assert!(session.undo());
    assert_eq!(shape(session.document()), before);
    assert_eq!(aegisub_folds(session.document()).folds.len(), 4);
}

// parity: FoldGroups.ConvertedDelimitersLoseOnlyTheirFoldEntry
#[test]
fn converted_delimiters_lose_only_their_fold_entry() {
    let mut session = DocumentSession::new(fixture("folds.aegisub.ass"), false);
    convert_folds_to_groups(&mut session).expect("convert folds");
    for line in session.document().lines() {
        assert!(
            !has_fold_entry(line),
            "still had fold entry: {}",
            String::from_utf8_lossy(&line.text)
        );
    }
    let bytes = common::encode(session.document());
    let reopened = SubtitleDocument::new(load_ass(&bytes).document);
    assert_eq!(shape(&reopened), CONVERTED);
    let folds = aegisub_folds(&reopened);
    assert!(folds.folds.is_empty());
    assert!(folds.dropped.is_empty());
    let script_value = common::line_at(&reopened, 12);
    assert_eq!(script_value.extra.len(), 1);
    assert_eq!(script_value.extra[0].key, b"hikari.fixture");
}

// parity: FoldGroups.TheDescriptionIsTheOpenersTextWithoutTags
#[test]
fn the_description_is_the_openers_text_without_tags() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{=0}{\\an8}Station {\\i1}sign{\\i0}\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{=1}end\n\
         \n[Aegisub Extradata]\n\
         Data: 0,_aegi_folddata,e0;0;1\n\
         Data: 1,_aegi_folddata,e1;0;1\n",
        ),
        false,
    );
    convert_folds_to_groups(&mut session).expect("convert folds");
    let description = common::line_at(session.document(), 0);
    assert_eq!(description.text, b"Station sign");
    assert_eq!(description.style, b"Sign");
    assert_eq!(description.group, GroupMarker::Description);
}

// parity: FoldGroups.FoldsThatTouchAGroupOrDoNotPairAreSkippedAndKeepTheirEntries
#[test]
fn folds_that_touch_a_group_or_do_not_pair_are_skipped_and_keep_their_entries() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0}a\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,G\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened],0,0,0,,{=1}b\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=2}c\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=3}d\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=4}e\n\
         \n[Aegisub Extradata]\n\
         Data: 0,_aegi_folddata,e0;0;1\n\
         Data: 1,_aegi_folddata,e1;0;1\n\
         Data: 2,_aegi_folddata,e0;0;2\n\
         Data: 3,_aegi_folddata,e1;0;2\n\
         Data: 4,_aegi_folddata,e1;0;9\n",
        ),
        false,
    );
    let planned = fold_conversion(session.document());
    assert_eq!(planned.converted, 1);
    assert_eq!(planned.skipped, 2);
    let result = convert_folds_to_groups(&mut session).expect("convert");
    assert_eq!(result.skipped, 2);
    assert_eq!(shape(session.document()), "a|G[D]|b[o]|c[D]|c[o]|d[o]|e|");
    assert!(has_fold_entry(common::line_at(session.document(), 0)));
    assert!(has_fold_entry(common::line_at(session.document(), 2)));
    assert!(!has_fold_entry(common::line_at(session.document(), 4)));
    assert!(has_fold_entry(common::line_at(session.document(), 6)));
}

// parity: FoldGroups.NothingToConvertIsRefused
#[test]
fn nothing_to_convert_is_refused() {
    let mut session = DocumentSession::new(
        load("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,plain\n"),
        false,
    );
    assert_eq!(fold_conversion(session.document()).converted, 0);
    assert_eq!(
        convert_folds_to_groups(&mut session).unwrap_err(),
        CommandRefusal::Invalid
    );
}

fn parsed(text: &str) -> JumpTarget {
    parse_jump_target(text).unwrap_or_else(|| panic!("expected valid jump target: {text}"))
}

fn jump25(text: &str) -> i64 {
    jump_frame(parsed(text), 1000, 100, |ms| ms / 40, |frame| frame * 40)
}

// parity: JumpTarget.TimesInEveryForm
#[test]
fn times_in_every_form() {
    assert_eq!(parsed("0:03:40.50").value, 220_500);
    assert_eq!(parsed("3:40").value, 220_000);
    assert_eq!(parsed("3:40.5").value, 220_500);
    assert_eq!(parsed("220.5").value, 220_500);
    assert_eq!(parsed("1:00:00").value, 3_600_000);
    assert_eq!(parsed(" 3:40 ").kind, JumpTargetKind::Time);
}

// parity: JumpTarget.ABareNumberIsAFrame
#[test]
fn a_bare_number_is_a_frame() {
    let t = parsed("5200");
    assert_eq!(t.kind, JumpTargetKind::Frame);
    assert_eq!(t.value, 5200);
}

// parity: JumpTarget.StepsInSecondsAndFrames
#[test]
fn steps_in_seconds_and_frames() {
    assert_eq!(parsed("+5s").kind, JumpTargetKind::TimeStep);
    assert_eq!(parsed("+5s").value, 5000);
    assert_eq!(parsed("-1.5s").value, -1500);
    assert_eq!(parsed("+1:00").value, 60_000);
    assert_eq!(parsed("+12f").kind, JumpTargetKind::FrameStep);
    assert_eq!(parsed("-12f").value, -12);
    assert_eq!(parsed("+12F").value, 12);
}

// parity: JumpTarget.InputItCannotReadIsRefused
#[test]
fn input_it_cannot_read_is_refused() {
    for text in [
        "",
        "3:99",
        "1:60:00",
        "abc",
        "3:40:",
        "5.",
        ".5x",
        "+5",
        "+",
        "-f",
        "1:2:3:4",
        "+1.5f",
        "12 34",
        "3:4a",
        "0x10",
        "99999999999999",
    ] {
        assert!(
            parse_jump_target(text).is_none(),
            "expected None for {text}"
        );
    }
}

// parity: JumpTarget.FramesClampToTheVideo
#[test]
fn frames_clamp_to_the_video() {
    assert_eq!(jump25("5200"), 999);
    assert_eq!(jump25("3:40"), 999);
    assert_eq!(jump25("0:02"), 50);
    assert_eq!(jump25("+12f"), 112);
    assert_eq!(jump25("-500f"), 0);
    assert_eq!(jump25("+5s"), 225);
    assert_eq!(jump25("-1:00"), 0);
}

fn with_folds(values: &[&str]) -> SubtitleDocument {
    let mut events = String::new();
    let mut data = String::new();
    for (i, value) in values.iter().enumerate() {
        let prefix = if value.is_empty() {
            String::new()
        } else {
            format!("{{={i}}}")
        };
        events.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{prefix}line {i}\n"
        ));
        if !value.is_empty() {
            data.push_str(&format!("Data: {i},_aegi_folddata,e{value}\n"));
        }
    }
    let text = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         {events}\n[Aegisub Extradata]\n{data}"
    );
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn line_ids(doc: &SubtitleDocument) -> Vec<LineId> {
    doc.lines().map(|line| line.id).collect()
}

fn fold(opener: LineId, ender: LineId, collapsed: bool) -> AegisubFold {
    AegisubFold {
        opener,
        ender,
        collapsed,
    }
}

// parity: AegisubFolds.SingleNestedAndAdjacentFoldsFromAegisub
#[test]
fn single_nested_and_adjacent_folds_from_aegisub() {
    let doc = fixture("folds.aegisub.ass");
    let l = line_ids(&doc);
    let found = aegisub_folds(&doc);
    assert_eq!(
        found.folds,
        vec![
            fold(l[0], l[4], false),
            fold(l[1], l[3], true),
            fold(l[5], l[6], false),
            fold(l[7], l[8], false),
        ]
    );
    assert!(found.dropped.is_empty());
}

// parity: AegisubFolds.ASingleFoldTakesItsOpenersCollapsedState
#[test]
fn a_single_fold_takes_its_openers_collapsed_state() {
    let doc = with_folds(&["", "0;1;7", "", "1;0;7", ""]);
    let l = line_ids(&doc);
    assert_eq!(aegisub_folds(&doc).folds, vec![fold(l[1], l[3], true)]);
}

// parity: AegisubFolds.UnpairedDelimitersAreDropped
#[test]
fn unpaired_delimiters_are_dropped() {
    let doc = with_folds(&["1;0;1", "0;0;2", "", "0;0;3"]);
    let l = line_ids(&doc);
    let found = aegisub_folds(&doc);
    assert!(found.folds.is_empty());
    assert_eq!(found.dropped, vec![l[0], l[1], l[3]]);
}

// parity: AegisubFolds.AnEnderPastAnInnerOpenerDropsTheInnerFold
#[test]
fn an_ender_past_an_inner_opener_drops_the_inner_fold() {
    let doc = with_folds(&["0;0;1", "0;0;2", "1;0;1", "1;0;2"]);
    let l = line_ids(&doc);
    let found = aegisub_folds(&doc);
    assert_eq!(found.folds, vec![fold(l[0], l[2], false)]);
    assert_eq!(found.dropped, vec![l[1], l[3]]);
}

// parity: AegisubFolds.AnIdUsedAgainAfterItsFoldStartsANewFold
#[test]
fn an_id_used_again_after_its_fold_starts_a_new_fold() {
    let doc = with_folds(&["0;0;1", "1;0;1", "0;1;1", "1;1;1"]);
    let l = line_ids(&doc);
    assert_eq!(
        aegisub_folds(&doc).folds,
        vec![fold(l[0], l[1], false), fold(l[2], l[3], true)]
    );
}

// parity: AegisubFolds.MalformedValuesAreNotDelimiters
#[test]
fn malformed_values_are_not_delimiters() {
    let doc = with_folds(&["0;0;1", "0;x;2", "0;0", "1;0;1;", "1;0;1"]);
    let l = line_ids(&doc);
    let found = aegisub_folds(&doc);
    assert_eq!(found.folds, vec![fold(l[0], l[4], false)]);
    assert!(found.dropped.is_empty());
}

// parity: ShellTest::aegisubFoldsAreOfferedAndConvertedFromTheNotice
#[test]
fn aegisub_folds_are_offered_and_converted_from_the_notice() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0}{\\i1}Signs{\\i0}\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,inside\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{=1}end\n\
             \n[Aegisub Extradata]\n\
             Data: 0,_aegi_folddata,e0;1;1\n\
             Data: 1,_aegi_folddata,e1;1;1\n",
        ),
        false,
    );

    assert_eq!(aegisub_folds(session.document()).folds.len(), 1);
    assert!(fold_conversion(session.document()).converted > 0);

    let converted = convert_folds_to_groups(&mut session).expect("convert folds");
    assert_eq!(converted.converted, 1);
    assert_eq!(converted.skipped, 0);
    assert_eq!(session.document().lines().count(), 4);
    assert_eq!(
        common::line_at(session.document(), 0).group,
        GroupMarker::Description
    );
    assert_eq!(common::line_at(session.document(), 0).text, b"Signs");
    assert_eq!(
        common::line_at(session.document(), 1).group,
        GroupMarker::Closed
    );
    assert_eq!(fold_conversion(session.document()).converted, 0);
    let visible_rows = session
        .document()
        .lines()
        .filter(|line| line.visibility == LineVisibility::Visible)
        .count();
    assert_eq!(visible_rows, 1);

    assert!(session.undo());
    assert_eq!(session.document().lines().count(), 3);
    assert!(fold_conversion(session.document()).converted > 0);

    let reconverted = convert_folds_to_groups(&mut session).expect("reconvert folds");
    assert_eq!(reconverted.converted, 1);
    assert_eq!(session.document().lines().count(), 4);
}
