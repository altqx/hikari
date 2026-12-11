use std::f64::consts::PI;

use hikari_visual_tools::text_on_path::{
    Align, Options, Path, Placed, Point, Unit, glyph_text, place, slide_steps, units,
};

fn fixed_width(mut raw: &str) -> f64 {
    if let Some(close) = raw.rfind('}') {
        raw = &raw[close + 1..];
    }
    let mut width = 0.0;
    for &c in raw.as_bytes() {
        width += if c == b' ' {
            10.0
        } else if c >= 0x80 {
            if c >= 0xC0 { 12.0 } else { 0.0 }
        } else {
            10.0 + f64::from(c % 7) * 2.0
        };
    }
    width
}

fn example_path() -> Path {
    Path::from_drawing("m 100 600 b 100 200 1100 200 1100 600", 1.0)
}

// parity: TextOnPath.LeftPlacementMatchesBezierToTextOnItsExampleCurve
#[test]
fn text_on_path_left_placement_matches_bezier_to_text_on_its_example_curve() {
    let golden: [(&str, f64, f64, f64); 14] = [
        ("I", 100.14217, 591.77713, 88.010),
        ("t", 101.35428, 574.86955, 83.757),
        ("r", 105.68822, 549.30437, 76.954),
        ("e", 109.60367, 534.75515, 72.917),
        ("a", 115.98965, 516.85201, 67.829),
        ("l", 123.88477, 499.65889, 62.865),
        ("l", 131.72513, 485.62187, 58.790),
        ("y", 139.87081, 473.09765, 55.158),
        ("w", 153.23978, 455.60641, 50.125),
        ("o", 163.84347, 443.65920, 46.730),
        ("r", 176.62020, 430.91771, 43.158),
        ("k", 187.04706, 421.57787, 40.574),
        ("s", 198.68080, 412.06963, 37.974),
        ("!", 213.08207, 401.40779, 35.093),
    ];
    let one_sample_step = 0.25;
    let us = units("It really works!", fixed_width, true);
    let layout = place(&example_path(), &us, &Options::default(), None);
    assert_eq!(layout.glyphs.len(), golden.len());
    for (i, &(text, x, y, frz)) in golden.iter().enumerate() {
        let p = layout.glyphs[i];
        assert_eq!(us[p.unit].text, text);
        assert!((p.at.x - x).abs() < one_sample_step, "x mismatch at {i}");
        assert!((p.at.y - y).abs() < one_sample_step, "y mismatch at {i}");
        assert!((p.rotation - frz).abs() < 0.1, "rot mismatch at {i}");
    }
    assert_eq!(layout.overflow, 0.0);
}

// parity: TextOnPath.ArcLengthIsExact
#[test]
fn text_on_path_arc_length_is_exact() {
    assert!((Path::from_drawing("m 0 0 l 30 40 l 30 100", 1.0).length() - 110.0).abs() < 1e-9);
    let k = 55.228_474_98_f64;
    let arc = format!("m 100 0 b 100 {k} {k} 100 0 100");
    assert!((Path::from_drawing(&arc, 1.0).length() - 50.0 * PI).abs() < 0.05);
    assert!((Path::from_drawing("m 0.5 -2.5 l 3.5 1.5", 1.0).length() - 5.0).abs() < 1e-9);
    assert!((Path::from_drawing("m 0 0 l 20 0", 2.0).length() - 10.0).abs() < 1e-9);
}

// parity: TextOnPath.EverySegmentIsUsedAndTheTextTurnsWithIt
#[test]
fn text_on_path_every_segment_is_used_and_the_text_turns_with_it() {
    let corner = Path::from_drawing("m 0 100 l 100 100 l 100 0", 1.0);
    let layout = place(
        &corner,
        &units("abcdefghijkl", fixed_width, true),
        &Options::default(),
        None,
    );
    assert!(!layout.glyphs.is_empty());
    assert!((layout.glyphs.first().unwrap().at.y - 100.0).abs() < 1e-9);
    assert!((layout.glyphs.first().unwrap().rotation - 0.0).abs() < 1e-9);
    assert!((layout.glyphs.last().unwrap().at.x - 100.0).abs() < 1e-9);
    assert!((layout.glyphs.last().unwrap().rotation - 90.0).abs() < 1e-9);
}

// parity: TextOnPath.AlignmentOffsetAndSpread
#[test]
fn text_on_path_alignment_offset_and_spread() {
    let line = Path::from_drawing("m 0 0 l 200 0", 1.0);
    let us = units("abc", fixed_width, true);
    let width: f64 = us.iter().map(|u| u.width).sum();
    let left = place(
        &line,
        &us,
        &Options {
            align: Align::Left,
            offset: 5.0,
            ..Options::default()
        },
        None,
    );
    assert!((left.glyphs[0].at.x - (5.0 + us[0].width / 2.0)).abs() < 1e-9);
    let centre = place(
        &line,
        &us,
        &Options {
            align: Align::Centre,
            offset: 0.0,
            ..Options::default()
        },
        None,
    );
    assert!((centre.glyphs[0].at.x - ((200.0 - width) / 2.0 + us[0].width / 2.0)).abs() < 1e-9);
    let right = place(
        &line,
        &us,
        &Options {
            align: Align::Right,
            offset: 5.0,
            ..Options::default()
        },
        None,
    );
    assert!((right.glyphs[2].at.x - (195.0 - us[2].width / 2.0)).abs() < 1e-9);
    let spread = place(
        &line,
        &us,
        &Options {
            align: Align::Spread,
            offset: 0.0,
            ..Options::default()
        },
        None,
    );
    assert!((spread.glyphs[0].at.x - us[0].width / 2.0).abs() < 1e-9);
    assert!((spread.glyphs[2].at.x - (200.0 - us[2].width / 2.0)).abs() < 1e-9);
}

// parity: TextOnPath.ReverseRunsThePathTheOtherWay
#[test]
fn text_on_path_reverse_runs_the_path_the_other_way() {
    let line = Path::from_drawing("m 0 0 l 200 0", 1.0);
    let us = units("ab", fixed_width, true);
    let layout = place(
        &line,
        &us,
        &Options {
            align: Align::Left,
            offset: 0.0,
            reverse: true,
            rotate: true,
        },
        None,
    );
    assert!((layout.glyphs[0].at.x - (200.0 - us[0].width / 2.0)).abs() < 1e-9);
    assert!((((layout.glyphs[0].rotation + 360.0) % 360.0) - 180.0).abs() < 1e-9);
}

// parity: TextOnPath.TextLongerThanThePathGoesStraightOnFromItsEnd
#[test]
fn text_on_path_text_longer_than_the_path_goes_straight_on_from_its_end() {
    let line = Path::from_drawing("m 0 0 l 30 0", 1.0);
    let us = units("abcd", fixed_width, true);
    let layout = place(&line, &us, &Options::default(), None);
    assert!((layout.overflow - (layout.width - 30.0)).abs() < 1e-9);
    assert!(layout.glyphs.last().unwrap().at.x > 30.0);
    assert!((layout.glyphs.last().unwrap().at.y - 0.0).abs() < 1e-9);
}

// parity: TextOnPath.UnitsAreGraphemeClustersWithTheTagsBeforeThem
#[test]
fn text_on_path_units_are_grapheme_clusters_with_the_tags_before_them() {
    let us = units(
        "{\\pos(1,2)\\an5\\frz30\\c&H0000FF&}ก\u{0e34} {\\b1}x\\Ny",
        fixed_width,
        true,
    );
    assert_eq!(us.len(), 5);
    assert_eq!(us[0].text, "ก\u{0e34}");
    assert_eq!(us[0].tags, "\\c&H0000FF&");
    assert!(us[1].space);
    assert_eq!(us[2].tags, "\\c&H0000FF&\\b1");
    assert!(us[3].space);
    assert_eq!(units("{\\frz30}x", fixed_width, false)[0].tags, "\\frz30");
}

// parity: TextOnPath.GlyphTextPutsTheBottomCentreOnThePath
#[test]
fn text_on_path_glyph_text_puts_the_bottom_centre_on_the_path() {
    let u = Unit {
        tags: "\\c&H0000FF&".to_owned(),
        text: "x".to_owned(),
        width: 10.0,
        space: false,
    };
    assert_eq!(
        glyph_text(
            &u,
            &Placed {
                unit: 0,
                at: Point { x: 10.25, y: 20.0 },
                rotation: -12.5,
            },
            true
        ),
        "{\\c&H0000FF&\\an2\\pos(10.25,20)\\frz-12.5}x"
    );
    assert_eq!(
        glyph_text(
            &u,
            &Placed {
                unit: 0,
                at: Point { x: 10.25, y: 20.0 },
                rotation: 0.0,
            },
            false
        ),
        "{\\c&H0000FF&\\an2\\pos(10.25,20)}x"
    );
}

// parity: TextOnPath.SlideMovesTheTextAcrossTheRoomThePathLeaves
#[test]
fn text_on_path_slide_moves_the_text_across_the_room_the_path_leaves() {
    let line = Path::from_drawing("m 0 0 l 200 0", 1.0);
    let us = units("ab", fixed_width, true);
    let room = 200.0 - us[0].width - us[1].width;
    assert!(
        (place(&line, &us, &Options::default(), Some(0.0)).glyphs[0]
            .at
            .x
            - us[0].width / 2.0)
            .abs()
            < 1e-9
    );
    assert!(
        (place(&line, &us, &Options::default(), Some(1.0)).glyphs[0]
            .at
            .x
            - (room + us[0].width / 2.0))
            .abs()
            < 1e-9
    );
    assert!(
        (place(
            &line,
            &us,
            &Options {
                align: Align::Left,
                offset: 0.0,
                reverse: true,
                rotate: true,
            },
            Some(0.0)
        )
        .glyphs[0]
            .at
            .x
            - (room + us[0].width / 2.0))
            .abs()
            < 1e-9
    );
    assert_eq!(slide_steps(48, 2), 24);
    assert_eq!(slide_steps(5, 2), 3);
    assert_eq!(slide_steps(0, 2), 0);
}
