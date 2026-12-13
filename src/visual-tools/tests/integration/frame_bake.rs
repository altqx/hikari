use hikari_visual_tools::{BakeFrame, Colour, StyleValues, bake_animations};

fn style(name: &[u8]) -> StyleValues {
    StyleValues {
        name: name.to_vec(),
        fontsize: b"20".to_vec(),
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        spacing: b"0".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"2".to_vec(),
        shadow: b"2".to_vec(),
        primary: Colour {
            r: 255,
            g: 255,
            b: 255,
            a: 0,
        },
        secondary: Colour {
            r: 255,
            g: 0,
            b: 0,
            a: 0,
        },
        ..StyleValues::default()
    }
}

fn bake(text: &str, now: f64, duration: f64) -> String {
    let s = style(b"Default");
    let styles = [s.clone(), style(b"Alt")];
    let out = bake_animations(
        text.as_bytes(),
        &s,
        &styles,
        BakeFrame {
            now,
            duration,
            play_res_x: 640,
            play_res_y: 480,
        },
    );
    String::from_utf8(out).unwrap()
}

// parity: FrameBake.TextWithoutAnimationsComesBackUnchanged
#[test]
fn text_without_animations_comes_back_unchanged() {
    assert_eq!(
        bake("{\\bord2 }x{comment}", 50.0, 100.0),
        "{\\bord2 }x{comment}"
    );
    assert_eq!(
        bake("{\\move(5,5,5,5)\\fs30}x", 50.0, 100.0),
        "{\\move(5,5,5,5)\\fs30}x"
    );
    assert_eq!(bake("plain", 50.0, 100.0), "plain");
}

// parity: FrameBake.TransformsReachTheirValueWithAcceleration
#[test]
fn transforms_reach_their_value_with_acceleration() {
    assert_eq!(bake("{\\t(0,100,2,\\bord4)}x", 50.0, 200.0), "{\\bord2.5}x");
    assert_eq!(bake("{\\t(100,200,\\bord4)}x", 50.0, 300.0), "{\\bord2}x");
    assert_eq!(bake("{\\t(100,200,\\bord4)}x", 200.0, 300.0), "{\\bord4}x");
    assert_eq!(
        bake("{\\t(\\fscx200)\\b1}x", 25.0, 100.0),
        "{\\b1\\fscx125}x"
    );
    assert_eq!(
        bake("{\\t(0,50,\\bord4)\\t(50,100,\\bord6)}x", 75.0, 100.0),
        "{\\bord5}x"
    );
    assert_eq!(
        bake("{\\fs10\\t(\\fs30)}a{\\t(\\fs40)}b", 50.0, 100.0),
        "{\\fs20}a{\\fs30}b"
    );
    assert_eq!(bake("{\\t(\\an5)}x", 50.0, 100.0), "x");
    assert_eq!(bake("{\\t(\\an5)}x", 100.0, 100.0), "{\\an5}x");
}

// parity: FrameBake.ColoursAlphasAndClipsMoveChannelByChannel
#[test]
fn colours_alphas_and_clips_move_channel_by_channel() {
    assert_eq!(
        bake("{\\1c&H0000FF&\\t(\\1c&HFF0000&)}x", 50.0, 100.0),
        "{\\1c&H800080&}x"
    );
    assert_eq!(bake("{\\t(\\c&H000000&)}x", 50.0, 100.0), "{\\c&H808080&}x");
    assert_eq!(bake("{\\t(\\alpha&HFF&)}x", 50.0, 100.0), "{\\alpha&H80&}x");
    assert_eq!(
        bake(
            "{\\clip(0,0,100,100)\\t(\\clip(100,100,200,200))}x",
            50.0,
            100.0
        ),
        "{\\clip(50,50,150,150)}x"
    );
    assert_eq!(
        bake("{\\t(\\clip(0,0,10,10))}x", 50.0, 100.0),
        "{\\clip(0,0,325,245)}x"
    );
}

// parity: FrameBake.ResetsStartFromTheirStyle
#[test]
fn resets_start_from_their_style() {
    assert_eq!(
        bake("{\\bord5\\r\\t(\\bord4)}x", 50.0, 100.0),
        "{\\bord5\\r\\bord3}x"
    );
    assert_eq!(bake("{\\bord8\\t(\\bord4)}x", 50.0, 100.0), "{\\bord6}x");
}

// parity: FrameBake.MovesFollowTheirTimesOrTheWholeLine
#[test]
fn moves_follow_their_times_or_the_whole_line() {
    assert_eq!(
        bake("{\\move(0,0,100,0,300,100)}x", 200.0, 400.0),
        "{\\pos(50,0)}x"
    );
    assert_eq!(
        bake("{\\move(0,0,100,0,0,0)}x", 25.0, 100.0),
        "{\\pos(25,0)}x"
    );
    assert_eq!(
        bake("{\\move(0,0,100,0)\\bord2\\move(9,9,1,1)}x", 100.0, 100.0),
        "{\\pos(100,0)\\bord2}x"
    );
}

// parity: FrameBake.FadesScaleEveryAlpha
#[test]
fn fades_scale_every_alpha() {
    assert_eq!(
        bake("{\\fade(255,0,255,0,100,200,300)}x", 50.0, 400.0),
        "{\\alpha&H80&}x"
    );
    assert_eq!(
        bake("{\\fade(255,0,255,0,100,200,300)}x", 150.0, 400.0),
        "x"
    );
    assert_eq!(
        bake("{\\fad(100,0)\\1a&H40&}x", 50.0, 1000.0),
        "{\\alpha&H80&\\1a&HA0&}x"
    );
    assert_eq!(bake("x{\\fad(0,100)}y", 950.0, 1000.0), "{\\alpha&H80&}xy");
    assert_eq!(
        bake("{\\fad(100,0)\\fade(0,0,0,0,0,0,0)}x", 0.0, 1000.0),
        "{\\alpha&HFF&}x"
    );
}

// parity: FrameBake.AFadeWritesEachStyleAlphaWhenTheyDiffer
#[test]
fn a_fade_writes_each_style_alpha_when_they_differ() {
    let mut faded = style(b"Default");
    faded.back.a = 0x40;
    let out = bake_animations(
        b"{\\fad(100,0)}x",
        &faded,
        std::slice::from_ref(&faded),
        BakeFrame {
            now: 50.0,
            duration: 1000.0,
            play_res_x: 640,
            play_res_y: 480,
        },
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "{\\1a&H80&\\2a&H80&\\3a&H80&\\4a&HA0&}x"
    );
}
