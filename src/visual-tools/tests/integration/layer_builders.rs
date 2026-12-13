use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_subtitle::{Document, LineId, SharedLine};
use hikari_visual_tools::{
    BuiltLayers, Colour, GlowLayer, LayerOptions, LayerProblem, MAX_GLOWS, MAX_SHADOW_STEPS,
    StyleValues, apply_layer_plan, build_layers, plan_layers,
};

fn style(name: &[u8], border: &[u8], shadow: &[u8]) -> StyleValues {
    StyleValues {
        name: name.to_vec(),
        fontsize: b"20".to_vec(),
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        spacing: b"0".to_vec(),
        angle: b"0".to_vec(),
        outline_width: border.to_vec(),
        shadow: shadow.to_vec(),
        primary: Colour {
            r: 255,
            g: 255,
            b: 255,
            a: 0,
        },
        outline: Colour {
            r: 0,
            g: 0,
            b: 255,
            a: 0,
        },
        back: Colour {
            r: 0,
            g: 0,
            b: 0,
            a: 0x40,
        },
        ..StyleValues::default()
    }
}

fn default_style() -> StyleValues {
    style(b"Default", b"2", b"0")
}

fn only(glow: bool, border: bool, shadow: bool) -> LayerOptions {
    LayerOptions {
        glow,
        border,
        shadow,
        ..LayerOptions::default()
    }
}

fn build(text: &str, o: &LayerOptions) -> BuiltLayers {
    build_with_style(text, o, &default_style())
}

fn build_with_style(text: &str, o: &LayerOptions, s: &StyleValues) -> BuiltLayers {
    let styles = [s.clone(), style(b"Alt", b"5", b"0")];
    build_layers(text.as_bytes(), s, &styles, 2000, o)
}

fn s(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

const SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, ",
    "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, ",
    "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00FF0000,&H40000000,0,0,0,0,100,",
    "100,0,0,1,2,3,2,10,10,10,1\n\n[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\pos(10,10)}One\n",
    "Dialogue: 1,0:00:02.00,0:00:04.00,Default,,0,0,0,,Over\n",
    "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Two\n",
);

fn load(text: &str) -> Document<SharedLine> {
    Document::new(load_ass(text.as_bytes()).document)
}

fn rows(doc: &Document<SharedLine>) -> Vec<(i64, String)> {
    doc.lines()
        .map(|l| (l.layer.value, String::from_utf8(l.text.clone()).unwrap()))
        .collect()
}

fn ids(doc: &Document<SharedLine>, rows_wanted: &[usize]) -> BTreeSet<LineId> {
    let lines: Vec<_> = doc.lines().collect();
    rows_wanted.iter().map(|&r| lines[r - 1].id).collect()
}

// parity: LayerBuilders.BorderSplitsTheBorderOntoItsOwnLayer
#[test]
fn border_splits_the_border_onto_its_own_layer() {
    let built = build("{\\pos(10,10)}Sign", &only(false, true, false));
    assert_eq!(built.below.len(), 1);
    assert_eq!(
        s(&built.below[0]),
        "{\\c&HFF0000&\\1a&H00&\\blur0.6\\pos(10,10)}Sign"
    );
    assert_eq!(s(&built.top), "{\\shad0\\bord0\\blur0.6\\pos(10,10)}Sign");
}

// parity: LayerBuilders.ResetTakesItsStylesBorderColour
#[test]
fn reset_takes_its_styles_border_colour() {
    let mut alt = style(b"Alt", b"5", b"0");
    alt.outline = Colour {
        r: 0,
        g: 255,
        b: 0,
        a: 0,
    };
    let def = default_style();
    let built = build_layers(
        b"A{\\rAlt}B",
        &def,
        &[def.clone(), alt],
        2000,
        &only(false, true, false),
    );
    assert_eq!(
        s(&built.below[0]),
        "{\\c&HFF0000&\\1a&H00&\\blur0.6}A{\\rAlt\\c&H00FF00&\\1a&H00&\\blur0.6}B"
    );
    assert_eq!(
        s(&built.top),
        "{\\shad0\\bord0\\blur0.6}A{\\rAlt\\shad0\\bord0\\blur0.6}B"
    );
}

// parity: LayerBuilders.GlowRaisesBorderAlphaAndTakesItsColourAndWidth
#[test]
fn glow_raises_border_alpha_and_takes_its_colour_and_width() {
    let mut o = only(true, false, false);
    o.glows = vec![GlowLayer {
        blur: 5.0,
        border: 2.0,
        colour: Some(Colour {
            r: 0,
            g: 128,
            b: 255,
            a: 0,
        }),
        alpha: 0x60,
    }];
    let built = build("{\\bord3\\3a&HA0&\\blur1}Sign", &o);
    assert_eq!(
        s(&built.below[0]),
        "{\\3c&HFF8000&\\alpha&H60&\\bord5\\3a&HA0&\\blur5}Sign"
    );
}

// parity: LayerBuilders.ShadowIsStackedCopiesFarthestFirstWithARamp
#[test]
fn shadow_is_stacked_copies_farthest_first_with_a_ramp() {
    let mut o = only(false, false, true);
    o.near_colour = Some(Colour {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    });
    o.far_colour = Some(Colour {
        r: 200,
        g: 100,
        b: 0,
        a: 0,
    });
    o.near_alpha = 0x00;
    o.far_alpha = 0xA0;
    let built = build("{\\xshad3\\yshad1.5}Sign", &o);
    assert_eq!(built.below.len(), 3);
    assert_eq!(
        s(&built.below[0]),
        "{\\xshad3\\yshad1.5\\1a&HFE&\\3a&HFF&\\4c&H0064C8&\\4a&HA0&\\blur0.6}Sign"
    );
    assert_eq!(
        s(&built.below[1]),
        "{\\xshad2\\yshad1\\1a&HFE&\\3a&HFF&\\4c&H003264&\\4a&H50&\\blur0.6}Sign"
    );
    assert_eq!(
        s(&built.below[2]),
        "{\\xshad1\\yshad0.5\\1a&HFE&\\3a&HFF&\\4c&H000000&\\4a&H00&\\blur0.6}Sign"
    );
    assert_eq!(s(&built.top), "{\\shad0}Sign");
}

// parity: LayerBuilders.ShadowStepsDefaultToOneAPixelOfTheStylesOffset
#[test]
fn shadow_steps_default_to_one_a_pixel_of_the_styles_offset() {
    let built = build_with_style(
        "Sign",
        &only(false, false, true),
        &style(b"Default", b"2", b"4.7"),
    );
    assert_eq!(built.below.len(), 4);
    assert!(s(&built.below[0]).contains("\\xshad4.7\\yshad4.7"));
    assert!(s(&built.below[3]).contains("\\xshad1.17\\yshad1.17"));
}

// parity: LayerBuilders.SecondBorderGoesUnderTheBorderAndKeepsTheShadow
#[test]
fn second_border_goes_under_the_border_and_keeps_the_shadow() {
    let mut o = only(false, true, false);
    o.second_border = true;
    o.second_width = 3.0;
    let built = build("{\\shad2}Sign", &o);
    assert_eq!(built.below.len(), 2);
    assert_eq!(
        s(&built.below[0]),
        "{\\3c&HFFFFFF&\\c&HFFFFFF&\\bord5\\1a&H00&\\blur0.6\\shad2}Sign"
    );
    assert_eq!(
        s(&built.below[1]),
        "{\\shad0\\c&HFF0000&\\1a&H00&\\blur0.6}Sign"
    );
}

// parity: LayerBuilders.PlanMovesSourcesUpAndLeavesOtherLinesAlone
#[test]
fn plan_moves_sources_up_and_leaves_other_lines_alone() {
    let mut doc = load(SCRIPT);
    let plan = plan_layers(&doc, &ids(&doc, &[1, 3]), &only(true, true, false), None).unwrap();
    assert_eq!(plan.sources.len(), 2);
    assert_eq!(plan.built, 4);
    assert_eq!(plan.sources[0].new_layer, 2);
    assert_eq!(plan.covered.len(), 1);
    assert_eq!(plan.covered[0].row, 2);
    assert_eq!(plan.covered[0].source_row, 1);
    assert!(apply_layer_plan(&mut doc, &plan));
    let after = rows(&doc);
    assert_eq!(after.len(), 7);
    assert_eq!(after[0].0, 0);
    assert_eq!(after[1].0, 1);
    assert_eq!(after[2].0, 2);
    assert_eq!(after[2].1, "{\\shad0\\bord0\\blur0.6\\pos(10,10)}One");
    assert_eq!(after[3], (1, "Over".to_owned()));
    assert_eq!(after[6].0, 2);
}

// parity: LayerBuilders.PlanRefusesWhenNothingIsOnOrOverTheLimits
#[test]
fn plan_refuses_when_nothing_is_on_or_over_the_limits() {
    let doc = load(SCRIPT);
    assert_eq!(
        plan_layers(&doc, &ids(&doc, &[1]), &only(false, false, false), None).unwrap_err(),
        LayerProblem::NothingOn
    );
    assert_eq!(
        plan_layers(&doc, &BTreeSet::new(), &only(true, false, false), None).unwrap_err(),
        LayerProblem::NoLines
    );
    let mut glows = only(true, false, false);
    glows.glows = vec![GlowLayer::default(); MAX_GLOWS + 1];
    assert_eq!(
        plan_layers(&doc, &ids(&doc, &[1]), &glows, None).unwrap_err(),
        LayerProblem::TooManyGlows
    );
    let mut steps = only(false, false, true);
    steps.steps = Some(MAX_SHADOW_STEPS + 1);
    assert_eq!(
        plan_layers(&doc, &ids(&doc, &[1]), &steps, None).unwrap_err(),
        LayerProblem::TooManySteps
    );
}
