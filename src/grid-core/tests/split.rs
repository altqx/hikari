#![forbid(unsafe_code)]

mod common;

use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    BakeFrame, FrameAnimations, LegacyTimebase, SplitText, StyleValues, TextExtents,
    TextMeasurePort, append_float_text, bake_animations, float_text, move_to_pos,
    split_at_video_time, split_by_text, split_into_frames,
};
use hikari_subtitle::{DocumentTime, LineId};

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
    split_script_texts(&format!("{TEXT_SCRIPT}{dialogue}"), kind)
}

fn split_script_texts(script: &str, kind: SplitText) -> Vec<String> {
    let mut session = DocumentSession::new(load(script), false);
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

#[test]
fn a_baked_fade_reaches_text_after_a_style_reset() {
    let style = StyleValues::default();
    let alt = StyleValues {
        name: b"Alt".to_vec(),
        ..StyleValues::default()
    };
    let baked = bake_animations(
        b"{\\fad(500,0)}Hello {\\rAlt}world",
        &style,
        &[style.clone(), alt],
        BakeFrame {
            now: 0.0,
            duration: 1000.0,
            play_res_x: 640,
            play_res_y: 480,
        },
    );
    assert_eq!(
        String::from_utf8(baked).unwrap(),
        "{\\alpha&HFF&}Hello {\\rAlt\\alpha&HFF&}world"
    );
}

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
    let jump = b"{\\move(10,20,110,220,120,120)}x";
    assert_eq!(move_to_pos(jump, 0, 1000, 120), b"{\\pos(10,20)}x");
    assert_eq!(move_to_pos(jump, 0, 1000, 121), b"{\\pos(110,220)}x");
    assert_eq!(move_to_pos(b"no tags", 0, 100, 50), b"no tags");
    assert_eq!(float_text(2.5), b"2.5");
    assert_eq!(float_text(3.0), b"3");
}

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

#[test]
fn ssa_styles_place_pieces_by_their_own_field_order() {
    let script = "\
[Script Info]
ScriptType: v4.00
PlayResX: 640
PlayResY: 480

[V4 Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, TertiaryColour, BackColour, Bold, Italic, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, AlphaLevel, Encoding
Style: Default,Arial,20,16777215,255,0,0,0,0,1,2,3,6,40,20,30,0,1

[Events]
Format: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: Marked=0,0:00:00.00,0:00:01.00,Default,,0000,0000,0000,,ab
";
    assert_eq!(
        split_script_texts(script, SplitText::Characters),
        vec!["{\\pos(325,30)\\an8}a", "{\\pos(335,30)\\an8}b"]
    );
}

#[test]
fn a_split_writes_the_size_players_use_and_keeps_a_written_one() {
    let lines = "\
Dialogue: 0,0:00:00.05,0:00:00.17,Default,,0,0,0,,{\\pos(192,144)}ab cd
Dialogue: 0,0:00:01.00,0:00:01.17,Default,,0,0,0,,{\\pos(10,20)}other
";
    let by_frames = |session: &mut DocumentSession| {
        split_into_frames(session, &timebase(), FrameAnimations::Keep, None).unwrap();
    };
    let by_words = |session: &mut DocumentSession| {
        split_by_text(
            session,
            SplitText::Words,
            &mut FakeMeasure::new(),
            &fake_words,
            None,
        )
        .unwrap();
    };
    let splits: [&dyn Fn(&mut DocumentSession); 2] = [&by_frames, &by_words];
    for (info, expected) in [
        ("", ("384", "288")),
        ("PlayResY: 480\n", ("640", "480")),
        ("PlayResX: 1280\n", ("1280", "1024")),
        ("PlayResX: 1920.0\nPlayResY: 1080.0\n", ("1920.0", "1080.0")),
    ] {
        let script = TEXT_SCRIPT.replace("PlayResX: 640\nPlayResY: 480\n", info);
        for split in splits {
            let mut session = DocumentSession::new(load(&format!("{script}{lines}")), false);
            let a = common::line_at(session.document(), 0).id;
            select(&mut session, &[a], a);
            split(&mut session);
            assert!(common::line_count(session.document()) > 2);
            let read = |key: &[u8]| {
                String::from_utf8_lossy(session.document().script_info(key).unwrap_or_default())
                    .into_owned()
            };
            assert_eq!(
                (read(b"PlayResX").as_str(), read(b"PlayResY").as_str()),
                expected,
                "{info:?}"
            );
        }
    }
}

#[test]
fn text_pieces_keep_comments_and_the_tags_in_effect() {
    let cases: [(SplitText, &str, &[&str]); 8] = [
        (
            SplitText::Words,
            r"Hello {\i1}world",
            &[r"{\pos(290,470)\an2}Hello", r"{\pos(350,470)\an2\i1}world"],
        ),
        (
            SplitText::Characters,
            r"A{\i1}bc",
            &[
                r"{\pos(310,470)\an2}A",
                r"{\pos(320,470)\an2\i1}b",
                r"{\pos(330,470)\an2\i1}c",
            ],
        ),
        (
            SplitText::Words,
            r"A{\i1}b c",
            &[r"{\pos(310,470)\an2}A{\i1}b", r"{\pos(335,470)\an2\i1}c"],
        ),
        (
            SplitText::Wraps,
            r"a{\i1}b\Nc",
            &[r"{\pos(320,450)\an2}a{\i1}b", r"{\pos(320,470)\an2\i1}c"],
        ),
        (
            SplitText::Characters,
            r"{\k10}a{\k20}bc",
            &[
                r"{\pos(310,470)\an2\k10}a",
                r"{\pos(320,470)\an2\k10\k20}b",
                r"{\pos(330,470)\an2\k10\k20}c",
            ],
        ),
        (
            SplitText::Words,
            r"{old line\Nsecond}new text",
            &[
                r"{\pos(295,470)\an2old line\Nsecond}new",
                r"{\pos(340,470)\an2old line\Nsecond}text",
            ],
        ),
        (
            SplitText::Characters,
            "{注}ab",
            &["{\\pos(315,470)\\an2注}a", "{\\pos(325,470)\\an2注}b"],
        ),
        (
            SplitText::Characters,
            "{注\\an8}ab",
            &["{\\pos(315,10)注\\an8}a", "{\\pos(325,10)注\\an8}b"],
        ),
    ];
    for (kind, text, expected) in cases {
        let dialogue = format!("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n");
        assert_eq!(split_texts(&dialogue, kind), expected, "{text}");
    }
}
