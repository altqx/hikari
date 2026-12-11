#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    CursorSplit, FrameAnimations, LegacyTimebase, SplitText, SplitTimes, SplitUnit, TextExtents,
    TextMeasurePort, append_float_text, float_text, legacy_split_by_char, legacy_split_by_word,
    legacy_split_by_wrap, line_pieces, move_to_pos, split_at_cursor, split_at_video_time,
    split_by_karaoke, split_by_text, split_every, split_into_frames, split_text_at,
};
use hikari_subtitle::{DocumentTime, Extradata, Line, LineId};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

fn timebase() -> LegacyTimebase {
    let t: Vec<i32> = (0..50).map(|i| i * 40).collect();
    LegacyTimebase::new(t, 25.0)
}

const TEXT_SCRIPT: &str = "\
[Script Info]
PlayResX: 640
PlayResY: 480

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

fn ms(t: DocumentTime) -> i64 {
    t.microseconds() / 1000
}

fn select(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    session.set_selection(Selection {
        active: Some(active),
        selected: lines.iter().copied().collect(),
        anchor: Some(active),
        extent: None,
    });
}

fn u16s(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn from_u16_vec(items: Vec<Vec<u16>>) -> Vec<String> {
    items
        .into_iter()
        .map(|v| String::from_utf16(&v).expect("valid utf16"))
        .collect()
}

struct FakeMeasure {
    measured: Vec<String>,
}

impl FakeMeasure {
    fn new() -> Self {
        Self {
            measured: Vec::new(),
        }
    }
}

impl TextMeasurePort for FakeMeasure {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents> {
        self.measured.push(text.to_owned());
        let height: f64 = style.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0);
        Some(TextExtents {
            width: 10.0 * (text.len() as f64),
            height,
        })
    }
}

fn fake_words(text: &[u16]) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let is_alnum = |c: u16| {
        (u16::from(b'a')..=u16::from(b'z')).contains(&c)
            || (u16::from(b'A')..=u16::from(b'Z')).contains(&c)
            || (u16::from(b'0')..=u16::from(b'9')).contains(&c)
    };
    let mut i = 0;
    while i < text.len() {
        if is_alnum(text[i]) {
            while i < text.len() && is_alnum(text[i]) {
                i += 1;
            }
            out.push((i, true));
        } else {
            i += 1;
            out.push((i, false));
        }
    }
    out
}

fn split_texts(dialogue: &str, kind: SplitText) -> Vec<String> {
    let mut session = DocumentSession::new(load(&format!("{TEXT_SCRIPT}{dialogue}")), false);
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    let mut measure = FakeMeasure::new();
    let steps = session.history_size();
    split_by_text(&mut session, kind, &mut measure, &fake_words, None).expect("split_by_text");
    let out: Vec<String> = session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect();
    assert_eq!(session.history_size(), steps + usize::from(out.len() > 1));
    out
}

fn line_of(dialogue: &str) -> Line {
    let doc = load(&format!("{TEXT_SCRIPT}{dialogue}"));
    common::line_at(&doc, 0).clone()
}

fn pieces(
    dialogue: &str,
    tb: &LegacyTimebase,
    count: i32,
    unit: SplitUnit,
) -> Vec<(i64, i64, String)> {
    line_pieces(&line_of(dialogue), tb, count, unit)
        .into_iter()
        .map(|p| {
            (
                ms(p.start.value),
                ms(p.end.value),
                String::from_utf8_lossy(&p.text).into_owned(),
            )
        })
        .collect()
}

fn at(text: &str, cursor: usize) -> Option<CursorSplit> {
    split_text_at(&u16s(text), cursor)
}

fn halves(text: &str, cursor: usize) -> (String, String) {
    match at(text, cursor) {
        Some(s) => (
            String::from_utf8_lossy(&s.first).into_owned(),
            String::from_utf8_lossy(&s.second).into_owned(),
        ),
        None => (String::new(), String::new()),
    }
}

fn karaoke_pieces(dialogue: &str, keep_layout: bool) -> Vec<(String, i64, i64)> {
    let mut session = DocumentSession::new(load(&format!("{TEXT_SCRIPT}{dialogue}")), false);
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    let mut measure = FakeMeasure::new();
    let port: Option<&mut dyn TextMeasurePort> = if keep_layout {
        Some(&mut measure)
    } else {
        None
    };
    split_by_karaoke(&mut session, port, None).expect("split_by_karaoke");
    session
        .document()
        .lines()
        .map(|l| {
            (
                String::from_utf8_lossy(&l.text).into_owned(),
                ms(l.start.value),
                ms(l.end.value),
            )
        })
        .collect()
}

// parity: LegacyTimebase.FramesAndMidpointTimes
#[test]
fn frames_and_midpoint_times() {
    let tb = timebase();
    assert_eq!(tb.frame_at(0), 0);
    assert_eq!(tb.frame_at(50), 2);
    assert_eq!(tb.frame_at(80), 2);
    assert_eq!(tb.frame_shown_at(79), 1);
    assert_eq!(tb.start_time_for(2), 65);
    assert_eq!(tb.end_time_for(2), 105);
    assert_eq!(tb.start_time_for(0), 0);
    assert_eq!(tb.ms_at(52), 2080);
    assert_eq!(tb.clamp_frame(70), 49);
}

// parity: SplitLines.AtVideoTimeEndsAtTheFramesEndTime
#[test]
fn at_video_time_ends_at_the_frames_end_time() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\n",
        ),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    split_at_video_time(&mut session, &timebase(), 410, None).expect("split at video");
    assert_eq!(common::line_count(session.document()), 3);
    assert_eq!(ms(common::line_at(session.document(), 0).end.value), 460);
    assert_eq!(ms(common::line_at(session.document(), 1).start.value), 460);
    assert_eq!(ms(common::line_at(session.document(), 1).end.value), 1000);
    assert_eq!(common::line_at(session.document(), 1).text, b"a");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Splitting lines"
    );
    let id2 = common::line_at(session.document(), 2).id;
    select(&mut session, &[a, id2], a);
    assert!(split_at_video_time(&mut session, &timebase(), 410, None).is_err());
}

// parity: SplitLines.IntoFramesWithTheMoveAsAPositionPerFrame
#[test]
fn into_frames_with_the_move_as_a_position_per_frame() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:00.05,0:00:00.17,Default,,0,0,0,,{\\move(0,0,100,100)\\bord2}x\n",
        ),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    split_into_frames(&mut session, &timebase(), FrameAnimations::Keep, None)
        .expect("split frames");
    assert_eq!(common::line_count(session.document()), 3);
    assert_eq!(common::line_at(session.document(), 0).id, a);
    assert_eq!(ms(common::line_at(session.document(), 0).start.value), 60);
    assert_eq!(ms(common::line_at(session.document(), 0).end.value), 100);
    assert_eq!(ms(common::line_at(session.document(), 1).start.value), 100);
    assert_eq!(ms(common::line_at(session.document(), 2).end.value), 180);
    assert_eq!(
        common::line_at(session.document(), 0).text,
        b"{\\pos(25,25)\\bord2}x"
    );
    assert_eq!(
        common::line_at(session.document(), 1).text,
        b"{\\pos(58.333,58.333)\\bord2}x"
    );
    assert_eq!(
        common::line_at(session.document(), 2).text,
        b"{\\pos(91.667,91.667)\\bord2}x"
    );
    assert!(session.undo());
    assert_eq!(common::line_count(session.document()), 1);
    assert!(
        split_into_frames(
            &mut session,
            &LegacyTimebase::new(Vec::new(), 25.0),
            FrameAnimations::Bake,
            None,
        )
        .is_err()
    );
}

// parity: SplitLines.KeepingAnimationsLeavesEveryTagButTheMove
#[test]
fn keeping_animations_leaves_every_tag_but_the_move() {
    let text = b"{\\move(0,0,100,100)\\fad(60,0)\\t(\\fscx200)}x";
    let mut session = DocumentSession::new(
        load(&format!(
            "{TEXT_SCRIPT}Dialogue: 0,0:00:00.05,0:00:00.17,Default,,0,0,0,,{{\\move(0,0,100,100)\\fad(60,0)\\t(\\fscx200)}}x\n"
        )),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    split_into_frames(&mut session, &timebase(), FrameAnimations::Keep, None).expect("split keep");
    assert_eq!(common::line_count(session.document()), 3);
    for i in 0..3 {
        assert_eq!(
            common::line_at(session.document(), i).text,
            move_to_pos(text, 50, 170, 80 + 40 * (i as i32)),
            "i={i}"
        );
    }
    assert_eq!(
        common::line_at(session.document(), 0).text,
        b"{\\pos(25,25)\\fad(60,0)\\t(\\fscx200)}x"
    );
}

// parity: SplitLines.BakingGivesEachFrameItsAnimatedTags
#[test]
fn baking_gives_each_frame_its_animated_tags() {
    let mut session = DocumentSession::new(
        load(&format!(
            "{TEXT_SCRIPT}Dialogue: 0,0:00:00.05,0:00:00.17,Default,,0,0,0,,{{\\move(0,0,100,100)\\fad(60,0)\\t(\\fscx200)}}x\n"
        )),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    split_into_frames(&mut session, &timebase(), FrameAnimations::Bake, None).expect("split bake");
    assert_eq!(common::line_count(session.document()), 3);
    assert_eq!(
        common::line_at(session.document(), 0).text,
        b"{\\alpha&H80&\\pos(25,25)\\fscx125}x"
    );
    assert_eq!(
        common::line_at(session.document(), 1).text,
        b"{\\pos(58.333,58.333)\\fscx158.333}x"
    );
    assert_eq!(
        common::line_at(session.document(), 2).text,
        b"{\\pos(91.667,91.667)\\fscx191.667}x"
    );
    assert_eq!(ms(common::line_at(session.document(), 2).end.value), 180);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Splitting lines"
    );
    assert!(session.undo());
    assert_eq!(common::line_count(session.document()), 1);
    assert_eq!(
        common::line_at(session.document(), 0).text,
        b"{\\move(0,0,100,100)\\fad(60,0)\\t(\\fscx200)}x"
    );
}

// parity: SplitLines.MoveTimesAreRelativeToTheLine
#[test]
fn move_times_are_relative_to_the_line() {
    assert_eq!(
        move_to_pos(b"{\\move(10,20,110,220,100,300)}x", 1000, 2000, 1050),
        b"{\\pos(10,20)}x"
    );
    assert_eq!(
        move_to_pos(b"{\\move(10,20,110,220,100,300)}x", 1000, 2000, 1200),
        b"{\\pos(60,120)}x"
    );
    assert_eq!(
        move_to_pos(b"{\\move(10,20,110,220,100,300)}x", 1000, 2000, 1400),
        b"{\\pos(110,220)}x"
    );
    assert_eq!(move_to_pos(b"no tags", 0, 100, 50), b"no tags");
    assert_eq!(float_text(2.5), b"2.5");
    assert_eq!(float_text(3.0), b"3");
}

// parity: SplitLines.AppendFloatTextMatchesFloatTextOnEdgeValues
#[test]
fn append_float_text_matches_float_text_on_edge_values() {
    let cases = [
        (0.0_f32, "0"),
        (-0.0_f32, "-0"),
        (1.5_f32, "1.5"),
        (1234.5678_f32, "1234.568"),
        (0.0005_f32, "0.001"),
        (-12.25_f32, "-12.25"),
    ];
    for (value, expected) in cases {
        assert_eq!(float_text(value), expected.as_bytes());
        let mut appended = b"v=".to_vec();
        append_float_text(&mut appended, value);
        assert_eq!(appended, format!("v={expected}").into_bytes());
    }
}

// parity: SplitLines.CharactersArePlacedAcrossTheLinesWidth
#[test]
fn characters_are_placed_across_the_lines_width() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\n",
            SplitText::Characters
        ),
        vec!["{\\pos(315,470)\\an2}a", "{\\pos(325,470)\\an2}b"]
    );
}

// parity: SplitLines.WordsKeepTheirTagsAndSkipSpaces
#[test]
fn words_keep_their_tags_and_skip_spaces() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(100,50)}ab cd\n",
            SplitText::Words
        ),
        vec!["{\\an7\\pos(100,50)}ab", "{\\an7\\pos(130,50)}cd"]
    );
}

// parity: SplitLines.WrapsStackFromTheBottom
#[test]
fn wraps_stack_from_the_bottom() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\\Ncdef\n",
            SplitText::Wraps
        ),
        vec!["{\\pos(320,450)\\an2}ab", "{\\pos(320,470)\\an2}cdef"]
    );
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\n",
            SplitText::Wraps
        ),
        vec!["ab"]
    );
}

// parity: SplitLines.LaterWrapsMergeTheirTagsIntoTheFirstBlock
#[test]
fn later_wraps_merge_their_tags_into_the_first_block() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}ab\\N{\\i1}cd\n",
            SplitText::Wraps
        ),
        vec![
            "{\\pos(320,450)\\an2\\b1}ab",
            "{\\pos(320,470)\\an2\\b1\\i1}cd",
        ]
    );
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\bord2}ab\\N{\\b1}cd\n",
            SplitText::Wraps
        ),
        vec![
            "{\\pos(320,450)\\an2\\bord2}ab",
            "{\\pos(320,470)\\an2\\bord2}cd",
        ]
    );
}

// parity: SplitLines.MoveKeepsItsDistanceAndEndsWithAComma
#[test]
fn move_keeps_its_distance_and_ends_with_a_comma() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\move(10,20,110,20)}ab\n",
            SplitText::Characters
        ),
        vec![
            "{\\an2\\move(5,20,105,20,)}a",
            "{\\an2\\move(15,20,115,20,)}b",
        ]
    );
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\move(10,20,110,20,0,500)}ab\n",
            SplitText::Characters
        )[0],
        "{\\an2\\move(5,20,105,20,0,500)}a"
    );
}

// parity: SplitLines.TextSplitsAreOneUndoStepAndSkipTagOnlyLines
#[test]
fn text_splits_are_one_undo_step_and_skip_tag_only_lines() {
    let mut session = DocumentSession::new(
        load(&format!(
            "{TEXT_SCRIPT}\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{{\\b1}}\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,cd\n"
        )),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    let b = common::line_at(session.document(), 1).id;
    let c = common::line_at(session.document(), 2).id;
    select(&mut session, &[a, b, c], a);
    let mut measure = FakeMeasure::new();
    let steps = session.history_size();
    split_by_text(
        &mut session,
        SplitText::Characters,
        &mut measure,
        &fake_words,
        None,
    )
    .expect("split chars");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Splitting lines"
    );
    assert_eq!(common::line_count(session.document()), 5);
    assert_eq!(common::line_at(session.document(), 0).id, a);
    assert_eq!(common::line_at(session.document(), 2).text, b"{\\b1}");
    assert_eq!(common::line_at(session.document(), 3).id, c);
    assert_eq!(
        common::line_at(session.document(), 4)
            .start
            .value
            .microseconds(),
        4_000_000
    );
    assert!(session.undo());
    assert_eq!(common::line_count(session.document()), 3);
}

// parity: SplitLines.LegacyPieces
#[test]
fn legacy_pieces() {
    assert_eq!(
        from_u16_vec(legacy_split_by_char(&u16s("a{\\b1}b\\Nc"), true)),
        vec!["a", "{\\b1}b", "\\N", "c"]
    );
    assert_eq!(
        from_u16_vec(legacy_split_by_wrap(&u16s("a\\Nb{\\N}c"))),
        vec!["a", "b{\\N}c"]
    );
    assert_eq!(
        from_u16_vec(legacy_split_by_word(&u16s("{\\i1}ab, cd"), &fake_words)),
        vec!["{\\i1}ab,", " ", "cd"]
    );
}

// parity: SplitLines.CharactersAreWholeGraphemeClusters
#[test]
fn characters_are_whole_grapheme_clusters() {
    assert_eq!(
        from_u16_vec(legacy_split_by_char(&u16s("กินน้ำ"), true)),
        vec!["กิ", "น", "น้ำ"]
    );
    assert_eq!(
        from_u16_vec(legacy_split_by_char(
            &u16s("e\u{0301}x\u{1F600}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"),
            true
        )),
        vec![
            "e\u{0301}",
            "x",
            "\u{1F600}",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        ]
    );
    assert_eq!(
        from_u16_vec(legacy_split_by_char(&u16s("ก{\\b1}ิน"), true)),
        vec!["ก{\\b1}ิ", "น"]
    );
    assert_eq!(
        from_u16_vec(legacy_split_by_char(&u16s("a\\N\u{0301}"), true)),
        vec!["a", "\\N", "\u{0301}"]
    );
    assert_eq!(
        from_u16_vec(legacy_split_by_char(&u16s("กิ น"), false)),
        vec!["กิ", "น"]
    );
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,กิน\n",
            SplitText::Characters
        ),
        vec!["{\\pos(305,470)\\an2}กิ", "{\\pos(350,470)\\an2}น"]
    );
}

// parity: SplitLines.CharactersWithoutMarksSplitAsBefore
#[test]
fn characters_without_marks_split_as_before() {
    assert_eq!(
        from_u16_vec(legacy_split_by_char(&u16s("漢字 a\\h{\\i1}b\\nc"), true)),
        vec!["漢", "字", " ", "a", "\\", "h", "{\\i1}b", "\\N", "c"]
    );
}

// parity: SplitLines.BothPiecesKeepTheLinesExtradata
#[test]
fn both_pieces_keep_the_lines_extradata() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{=0}a\n\
         \n[Aegisub Extradata]\nData: 0,k,ev\n",
        ),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    split_at_video_time(&mut session, &timebase(), 410, None).expect("split");
    assert_eq!(common::line_count(session.document()), 2);
    for line in session.document().lines() {
        assert_eq!(
            line.extra,
            vec![Extradata {
                key: b"k".to_vec(),
                value: b"v".to_vec(),
            }]
        );
    }
}

// parity: SplitLines.TagBlocksCarryTheTagsInEffect
#[test]
fn tag_blocks_carry_the_tags_in_effect() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}ab{\\i1}cd\n",
            SplitText::TagBlocks
        ),
        vec![
            "{\\pos(310,470)\\an2\\b1}ab",
            "{\\pos(330,470)\\an2\\b1\\i1}cd"
        ]
    );
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}ab{\\r\\i1}cd{\\u1}ef\n",
            SplitText::TagBlocks
        ),
        vec![
            "{\\pos(300,470)\\an2\\b1}ab",
            "{\\pos(320,470)\\an2\\b1\\r\\i1}cd",
            "{\\pos(340,470)\\an2\\b1\\r\\i1\\u1}ef",
        ]
    );
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,abcd\n",
            SplitText::TagBlocks
        ),
        vec!["abcd"]
    );
}

// parity: SplitLines.TagBlocksDelayKaraokeByTheSyllablesBefore
#[test]
fn tag_blocks_delay_karaoke_by_the_syllables_before() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k20}ab{\\kf30}cd{\\k5}ef\n",
            SplitText::TagBlocks
        ),
        vec![
            "{\\pos(300,470)\\an2\\k20}ab",
            "{\\pos(320,470)\\an2\\k20\\kf30}cd",
            "{\\pos(340,470)\\an2\\k50\\k5}ef",
        ]
    );
}

// parity: SplitLines.TagBlockPiecesFollowTheirWrap
#[test]
fn tag_block_pieces_follow_their_wrap() {
    assert_eq!(
        split_texts(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(100,50)}ab{\\i1}cd\\Nef\n",
            SplitText::TagBlocks
        ),
        vec![
            "{\\an7\\pos(100,50)}ab",
            "{\\an7\\pos(120,50)\\i1}cd",
            "{\\an7\\pos(100,70)\\i1}ef",
        ]
    );
}

// parity: SplitLines.RotatedPiecesTurnAboutTheLinesOrigin
#[test]
fn rotated_pieces_turn_about_the_lines_origin() {
    let pieces = split_texts(
        "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\frz10}ab\n",
        SplitText::Characters,
    );
    assert_eq!(pieces.len(), 2);
    for p in &pieces {
        assert!(p.contains("\\org(320,470)"), "{p}");
    }
    let with_org = split_texts(
        "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\frz10\\org(1,2)}ab\n",
        SplitText::Characters,
    );
    assert!(!with_org[1].contains("\\org(320"));
    let zero_rot = split_texts(
        "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\frz0}ab\n",
        SplitText::Characters,
    );
    assert!(!zero_rot[0].contains("\\org"));
}

// parity: SplitEvery.SecondsRetimeMovesTransformsAndFades
#[test]
fn seconds_retime_moves_transforms_and_fades() {
    let empty_tb = LegacyTimebase::default();
    assert_eq!(
        pieces(
            "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\move(0,0,100,0)\\t(\\frz90)}a\n",
            &empty_tb,
            2,
            SplitUnit::Seconds,
        ),
        vec![
            (
                0,
                2000,
                "{\\move(0,0,100,0,0,5000)\\t(0,5000,\\frz90)}a".to_owned()
            ),
            (
                2000,
                4000,
                "{\\move(0,0,100,0,-2000,3000)\\t(-2000,3000,\\frz90)}a".to_owned()
            ),
            (
                4000,
                5000,
                "{\\move(0,0,100,0,-4000,1000)\\t(-4000,1000,\\frz90)}a".to_owned()
            ),
        ]
    );
    assert_eq!(
        pieces(
            "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\t(0,1000,2,\\frz90)\\t(3000,4000,\\bord5)}a\n",
            &empty_tb,
            2,
            SplitUnit::Seconds,
        ),
        vec![
            (0, 2000, "{\\t(0,1000,2,\\frz90)}a".to_owned()),
            (2000, 4000, "{\\frz90\\t(1000,2000,\\bord5)}a".to_owned()),
            (4000, 5000, "{\\frz90\\bord5}a".to_owned()),
        ]
    );
    assert_eq!(
        pieces(
            "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\fad(500,500)}a\n",
            &empty_tb,
            2,
            SplitUnit::Seconds,
        ),
        vec![
            (0, 2000, "{\\fade(255,0,255,0,500,4500,5000)}a".to_owned()),
            (2000, 4000, "a".to_owned()),
            (
                4000,
                5000,
                "{\\fade(255,0,255,-4000,-3500,500,1000)}a".to_owned()
            ),
        ]
    );
    assert_eq!(
        pieces(
            "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\move(0,0,100,0,500,1000)}a\n",
            &empty_tb,
            2,
            SplitUnit::Seconds,
        )[1],
        (2000, 4000, "{\\pos(100,0)}a".to_owned())
    );
}

// parity: SplitEvery.FramesCutOnFrameStartsOnConstantAndVariableTimebases
#[test]
fn frames_cut_on_frame_starts_on_constant_and_variable_timebases() {
    let cfr = LegacyTimebase::new(Vec::new(), 25.0);
    assert_eq!(
        pieces(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,a\n",
            &cfr,
            10,
            SplitUnit::Frames,
        ),
        vec![
            (0, 380, "a".to_owned()),
            (380, 780, "a".to_owned()),
            (780, 1000, "a".to_owned()),
        ]
    );
    let vfr = LegacyTimebase::new(vec![0, 40, 90, 100, 150, 200, 260, 300, 340], 25.0);
    let split = pieces(
        "Dialogue: 0,0:00:00.00,0:00:00.30,Default,,0,0,0,,a\n",
        &vfr,
        3,
        SplitUnit::Frames,
    );
    assert_eq!(
        split,
        vec![
            (0, 100, "a".to_owned()),
            (100, 230, "a".to_owned()),
            (230, 300, "a".to_owned()),
        ]
    );
    for (k, &(start, end, _)) in split.iter().enumerate() {
        let first = vfr.frame_at(start as i32);
        let end_frame = vfr.frame_at(end as i32);
        assert_eq!(first, (3 * k) as i32);
        assert_eq!(end_frame - first, if k + 1 < split.len() { 3 } else { 1 });
    }
    assert_eq!(
        pieces(
            "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,a\n",
            &cfr,
            2,
            SplitUnit::Seconds,
        ),
        vec![
            (0, 1980, "a".to_owned()),
            (1980, 3980, "a".to_owned()),
            (3980, 5000, "a".to_owned()),
        ]
    );
}

// parity: SplitEvery.OneUndoStepAndFramesNeedATimebase
#[test]
fn one_undo_step_and_frames_need_a_timebase() {
    let mut session = DocumentSession::new(
        load(&format!(
            "{TEXT_SCRIPT}\
         Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,ab\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,cd\n"
        )),
        false,
    );
    let l0 = common::line_at(session.document(), 0).id;
    let l1 = common::line_at(session.document(), 1).id;
    select(&mut session, &[l0, l1], l0);
    let empty_tb = LegacyTimebase::default();
    assert!(split_every(&mut session, &empty_tb, 10, SplitUnit::Frames, None).is_err());
    assert!(split_every(&mut session, &empty_tb, 0, SplitUnit::Seconds, None).is_err());
    let steps = session.history_size();
    split_every(&mut session, &empty_tb, 2, SplitUnit::Seconds, None).expect("split every");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Splitting lines"
    );
    assert_eq!(common::line_count(session.document()), 4);
    assert_eq!(common::line_at(session.document(), 0).id, l0);
    assert_eq!(ms(common::line_at(session.document(), 2).end.value), 5000);
    assert_eq!(common::line_at(session.document(), 3).text, b"cd");
    assert!(session.undo());
    assert_eq!(common::line_count(session.document()), 2);
}

// parity: SplitAtCursor.TheSecondHalfStartsWithTheTagsInEffect
#[test]
fn the_second_half_starts_with_the_tags_in_effect() {
    assert_eq!(
        halves("{\\b1\\c&H0000FF&}Hello {\\i1}world", 30),
        (
            "{\\b1\\c&H0000FF&}Hello {\\i1}wor".to_owned(),
            "{\\b1\\c&H0000FF&\\i1}ld".to_owned(),
        )
    );
    assert_eq!(halves("one two", 4), ("one".to_owned(), "two".to_owned()));
    assert_eq!(
        halves("{\\b1}one {\\i1} two", 8),
        ("{\\b1}one".to_owned(), "{\\b1\\i1}two".to_owned())
    );
    assert_eq!(
        halves("{\\b1}ab{note}cd", 14),
        ("{\\b1}ab{note}c".to_owned(), "{\\b1}d".to_owned())
    );
    assert_eq!(
        halves("{\\b1}ab{\\r\\i1}cd", 15),
        ("{\\b1}ab{\\r\\i1}c".to_owned(), "{\\b1\\r\\i1}d".to_owned())
    );
    assert_eq!(
        halves("{\\pos(10,20)\\k10}ab{\\k20}cd", 19),
        (
            "{\\pos(10,20)\\k10}ab".to_owned(),
            "{\\pos(10,20)\\k20}cd".to_owned(),
        )
    );
}

// parity: SplitAtCursor.ACursorInABlockOrABreakMovesPastIt
#[test]
fn a_cursor_in_a_block_or_a_break_moves_past_it() {
    assert_eq!(
        halves("ab{\\i1}cd", 4),
        ("ab{\\i1}".to_owned(), "{\\i1}cd".to_owned())
    );
    assert_eq!(halves("ab{\\i1}cd", 3), halves("ab{\\i1}cd", 7));
    assert_eq!(halves("ab\\Ncd", 3), ("ab".to_owned(), "cd".to_owned()));
    assert_eq!(halves("ab \\N cd", 2), ("ab".to_owned(), "cd".to_owned()));
}

// parity: SplitAtCursor.AnEmptyHalfIsRefused
#[test]
fn an_empty_half_is_refused() {
    assert!(at("{\\b1}abc", 2).is_none());
    assert!(at("{\\b1}abc", 5).is_none());
    assert!(at("abc", 3).is_none());
    assert!(at("abc{\\i1} \\N", 3).is_none());
    assert!(at(" \\habc", 2).is_none());
    assert!(at("ab{\\p1}m 0 0 l 1 1", 7).is_none());
    assert!(at("ab{\\i1", 2).is_none());
    assert!(at("abc", 1).is_some());
}

// parity: SplitAtCursor.CharactersAreTheVisibleOnes
#[test]
fn characters_are_the_visible_ones() {
    let split = at("{\\b1}a\\hb\\Ncd{\\i1}ef", 13).expect("split");
    assert_eq!(split.first_characters, 5);
    assert_eq!(split.second_characters, 2);
    let graphemes = at("e\u{0301}e\u{0301} x", 4).expect("graphemes");
    assert_eq!(graphemes.first_characters, 2);
}

// parity: SplitAtCursor.EstimateKeepAndVideoTimes
#[test]
fn estimate_keep_and_video_times() {
    let split = |line: &str, cursor: usize, times: SplitTimes, video_ms: i64| -> (i64, i64) {
        let mut session = DocumentSession::new(load(&format!("{TEXT_SCRIPT}{line}")), false);
        let a = common::line_at(session.document(), 0).id;
        select(&mut session, &[a], a);
        split_at_cursor(&mut session, a, cursor, times, &timebase(), video_ms)
            .expect("split_at_cursor");
        assert_eq!(common::line_count(session.document()), 2);
        let l0 = common::line_at(session.document(), 0);
        let l1 = common::line_at(session.document(), 1);
        assert_eq!(l0.id, a);
        assert_eq!(l0.end.value, l1.start.value);
        (ms(l0.end.value), ms(l1.end.value))
    };
    assert_eq!(
        split(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1\\i1}abcdefgh{\\u1}ij\n",
            17,
            SplitTimes::Estimate,
            0
        ),
        (800, 1000)
    );
    assert_eq!(
        split(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,abc\n",
            2,
            SplitTimes::Estimate,
            0
        ),
        (670, 1000)
    );
    assert_eq!(
        split(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n",
            3,
            SplitTimes::Video,
            410
        ),
        (460, 1000)
    );
    assert_eq!(
        split(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n",
            3,
            SplitTimes::Video,
            1500
        ),
        (980, 1000)
    );
    assert_eq!(
        split(
            "Dialogue: 0,0:00:00.50,0:00:01.00,Default,,0,0,0,,ab cd\n",
            3,
            SplitTimes::Video,
            0
        ),
        (540, 1000)
    );

    let mut session = DocumentSession::new(
        load(&format!(
            "{TEXT_SCRIPT}Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n"
        )),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    assert!(
        split_at_cursor(
            &mut session,
            a,
            3,
            SplitTimes::Video,
            &LegacyTimebase::default(),
            0
        )
        .is_err()
    );
    split_at_cursor(
        &mut session,
        a,
        3,
        SplitTimes::Keep,
        &LegacyTimebase::default(),
        0,
    )
    .expect("keep");
    for line in session.document().lines() {
        assert_eq!((ms(line.start.value), ms(line.end.value)), (0, 1000));
    }
}

// parity: SplitAtCursor.OneUndoStepAndTheSelectionStays
#[test]
fn one_undo_step_and_the_selection_stays() {
    let mut session = DocumentSession::new(
        load(&format!(
            "{TEXT_SCRIPT}\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,ef\n"
        )),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    select(&mut session, &[a], a);
    let empty_tb = LegacyTimebase::default();
    assert!(split_at_cursor(&mut session, a, 0, SplitTimes::Keep, &empty_tb, 0).is_err());
    let steps = session.history_size();
    split_at_cursor(&mut session, a, 3, SplitTimes::Estimate, &empty_tb, 0).expect("split");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Splitting lines"
    );
    assert_eq!(common::line_count(session.document()), 3);
    assert_eq!(common::line_at(session.document(), 0).text, b"ab");
    assert_eq!(common::line_at(session.document(), 1).text, b"cd");
    assert_eq!(common::line_at(session.document(), 2).text, b"ef");
    assert_eq!(session.selection().active, Some(a));
    assert_eq!(session.selection().selected, BTreeSet::from([a]));
    assert!(session.undo());
    assert_eq!(common::line_count(session.document()), 2);
    assert_eq!(common::line_at(session.document(), 0).text, b"ab cd");
}

// parity: SplitByKaraoke.OneLinePerSyllableTimedToIt
#[test]
fn one_line_per_syllable_timed_to_it() {
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}ab{\\kf30}cd{\\K50}ef\n",
            false
        ),
        vec![
            ("ab".to_owned(), 1000, 1200),
            ("cd".to_owned(), 1200, 1500),
            ("ef".to_owned(), 1500, 2000),
        ]
    );
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}ab{\\k30}cd\n",
            false
        ),
        vec![("ab".to_owned(), 1000, 1200), ("cd".to_owned(), 1200, 2000)]
    );
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k60}ab{\\k60}cd{\\k10}ef\n",
            false
        ),
        vec![
            ("ab".to_owned(), 1000, 1600),
            ("cd".to_owned(), 1600, 2000),
            ("ef".to_owned(), 2000, 2000),
        ]
    );
}

// parity: SplitByKaraoke.TextBeforeTheFirstTagIsASyllableAndEmptyOnesBetweenTagsGo
#[test]
fn text_before_the_first_tag_is_a_syllable_and_empty_ones_between_tags_go() {
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,ab{\\k20}cd\n",
            false
        ),
        vec![("ab".to_owned(), 1000, 1000), ("cd".to_owned(), 1000, 2000)]
    );
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}a{\\k0}{\\k30}b{\\k40}\n",
            false
        ),
        vec![
            ("a".to_owned(), 1000, 1200),
            ("b".to_owned(), 1200, 1500),
            ("".to_owned(), 1500, 2000),
        ]
    );
}

// parity: SplitByKaraoke.EachLineCarriesTheTagsInEffect
#[test]
fn each_line_carries_the_tags_in_effect() {
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\pos(10,20)\\b1\\k20}ab{\\i1\\k30}c{\\u1}d{\\k50}ef\n",
            false
        ),
        vec![
            ("{\\pos(10,20)\\b1}ab".to_owned(), 0, 200),
            ("{\\pos(10,20)\\b1\\i1}c{\\u1}d".to_owned(), 200, 500),
            ("{\\pos(10,20)\\b1\\i1\\u1}ef".to_owned(), 500, 1000),
        ]
    );
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}{\\k20}ab{\\r\\k30}cd\n",
            false
        ),
        vec![
            ("{\\b1}ab".to_owned(), 0, 200),
            ("{\\b1\\r}cd".to_owned(), 200, 1000),
        ]
    );
}

// parity: SplitByKaraoke.KeepLayoutPlacesEachWhereItSat
#[test]
fn keep_layout_places_each_where_it_sat() {
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k20}ab{\\k30}cd\n",
            true
        ),
        vec![
            ("{\\pos(310,470)\\an2}ab".to_owned(), 0, 200),
            ("{\\pos(330,470)\\an2}cd".to_owned(), 200, 1000),
        ]
    );
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(100,50)\\k20}ab {\\k30}cd\n",
            true
        ),
        vec![
            ("{\\an7\\pos(100,50)}ab".to_owned(), 0, 200),
            ("{\\an7\\pos(130,50)}cd".to_owned(), 200, 1000),
        ]
    );
    assert_eq!(
        karaoke_pieces(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k20}ab\\N{\\k30}cdef\n",
            true
        ),
        vec![
            ("{\\pos(320,450)\\an2}ab".to_owned(), 0, 200),
            ("{\\pos(320,470)\\an2}cdef".to_owned(), 200, 1000),
        ]
    );
}

// parity: SplitByKaraoke.OneStepSelectsTheNewLinesAndSkipsLinesWithOneSyllable
#[test]
fn one_step_selects_the_new_lines_and_skips_lines_with_one_syllable() {
    let mut session = DocumentSession::new(
        load(&format!(
            "{TEXT_SCRIPT}\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{{\\k20}}ab\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\k20}}a{{\\k20}}b\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,cd\n"
        )),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    let b = common::line_at(session.document(), 1).id;
    let c = common::line_at(session.document(), 2).id;
    select(&mut session, &[a, c], a);
    assert!(split_by_karaoke(&mut session, None, None).is_err());
    select(&mut session, &[a, b, c], b);
    let steps = session.history_size();
    split_by_karaoke(&mut session, None, None).expect("split karaoke");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Splitting lines by karaoke"
    );
    assert_eq!(common::line_count(session.document()), 4);
    assert_eq!(common::line_at(session.document(), 0).id, a);
    assert_eq!(common::line_at(session.document(), 1).id, b);
    assert_eq!(common::line_at(session.document(), 1).text, b"a");
    assert_eq!(common::line_at(session.document(), 2).text, b"b");
    assert_eq!(common::line_at(session.document(), 3).id, c);
    let id2 = common::line_at(session.document(), 2).id;
    assert_eq!(session.selection().active, Some(b));
    assert_eq!(session.selection().selected, BTreeSet::from([b, id2]));
    assert!(session.undo());
    assert_eq!(common::line_count(session.document()), 3);
    assert_eq!(
        common::line_at(session.document(), 1).text,
        b"{\\k20}a{\\k20}b"
    );
}
