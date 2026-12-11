use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection};
use hikari_subtitle::{Document, Extradata, LineId, SharedLine};
use hikari_visual_tools::{
    BuiltLayers, Colour, GlowLayer, LayerOptions, LayerProblem, MAX_GLOWS, MAX_SHADOW_STEPS,
    StyleValues, UnderBorder, apply_layer_plan, build_layer_stacks, build_layers, plan_layers,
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

// parity: LayerBuilders.BorderLayerTakesTheBorderBlur
#[test]
fn border_layer_takes_the_border_blur() {
    let mut o = only(false, true, false);
    o.border_blur = Some(1.2);
    let built = build("{\\blur3}Sign", &o);
    assert_eq!(s(&built.below[0]), "{\\c&HFF0000&\\1a&H00&\\blur1.2}Sign");
    assert_eq!(s(&built.top), "{\\shad0\\bord0\\blur3}Sign");
}

// parity: LayerBuilders.TransparentBorderLeavesAThinFillColouredBorderOnTop
#[test]
fn transparent_border_leaves_a_thin_fill_coloured_border_on_top() {
    let mut o = only(false, true, false);
    o.under = UnderBorder::Transparent;
    let built = build("{\\bord3\\alpha&H20&}Sign", &o);
    assert_eq!(
        s(&built.below[0]),
        "{\\1a&HFF&\\blur0.6\\bord3.6\\3a&H20&}Sign"
    );
    assert_eq!(
        s(&built.top),
        "{\\shad0\\3c&HFFFFFF&\\3a&H20&\\blur0.6\\bord0.6\\alpha&H20&}Sign"
    );
}

// parity: LayerBuilders.InlineBorderColourIsFollowedByTheFillOnTheBorderLayer
#[test]
fn inline_border_colour_is_followed_by_the_fill_on_the_border_layer() {
    let built = build(
        "{\\3c&H00FF00&}A{\\3c&H0000FF&\\bord4}B",
        &only(false, true, false),
    );
    assert_eq!(
        s(&built.below[0]),
        "{\\1a&H00&\\blur0.6\\3c&H00FF00&\\c&H00FF00&}A{\\3c&H0000FF&\\c&H0000FF&\\bord4}B"
    );
    assert_eq!(s(&built.top), "{\\shad0\\bord0\\blur0.6}A{\\bord0}B");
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

// parity: LayerBuilders.TransformsKeepWhatTheLayerDoesNotChange
#[test]
fn transforms_keep_what_the_layer_does_not_change() {
    let built = build(
        "{\\t(0,500,\\3c&H00FF00&\\bord5\\fscx120)}Sign",
        &only(false, true, false),
    );
    assert_eq!(
        s(&built.below[0]),
        "{\\c&HFF0000&\\1a&H00&\\blur0.6\\t(0,500,\\3c&H00FF00&\\c&H00FF00&\\bord5\\fscx120)}Sign"
    );
    assert_eq!(
        s(&built.top),
        "{\\shad0\\bord0\\blur0.6\\t(0,500,\\fscx120)}Sign"
    );
}

// parity: LayerBuilders.EmptiedTransformIsRemoved
#[test]
fn emptied_transform_is_removed() {
    let built = build("{\\t(\\bord5)}Sign", &only(false, true, false));
    assert_eq!(s(&built.top), "{\\shad0\\bord0\\blur0.6}Sign");
}

// parity: LayerBuilders.ClipMoveAndDrawingsStayOnEveryLayer
#[test]
fn clip_move_and_drawings_stay_on_every_layer() {
    let mut o = only(true, true, true);
    o.steps = Some(2);
    let text = "{\\clip(0,0,10,10)\\move(1,2,3,4)\\shad2\\p1}m 0 0 l 10 0 10 10";
    let built = build(text, &o);
    assert_eq!(built.below.len(), 4);
    for layer in &built.below {
        assert!(s(layer).contains("\\clip(0,0,10,10)\\move(1,2,3,4)"));
        assert!(s(layer).contains("\\p1}m 0 0 l 10 0 10 10"));
    }
    assert!(s(&built.top).contains("\\clip(0,0,10,10)\\move(1,2,3,4)"));
}

// parity: LayerBuilders.GlowIsABlurredCopyUnderTheLineAndKeepsTheShadow
#[test]
fn glow_is_a_blurred_copy_under_the_line_and_keeps_the_shadow() {
    let built = build("{\\shad2}Sign", &only(true, false, false));
    assert_eq!(built.below.len(), 1);
    assert_eq!(s(&built.below[0]), "{\\alpha&H80&\\blur3\\shad2}Sign");
    assert_eq!(s(&built.top), "{\\shad2}Sign");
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

// parity: LayerBuilders.GlowOnALineWithoutBorderUsesTheFill
#[test]
fn glow_on_a_line_without_border_uses_the_fill() {
    let mut o = only(true, true, false);
    o.glows = vec![GlowLayer {
        blur: 4.0,
        border: 0.0,
        colour: Some(Colour {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        }),
        alpha: 0x80,
    }];
    let built = build("{\\bord0\\1a&H10&}Sign", &o);
    assert_eq!(built.below.len(), 1);
    assert!(built.skipped_border);
    assert_eq!(
        s(&built.below[0]),
        "{\\c&H000000&\\alpha&H80&\\blur4\\bord0\\1a&H80&}Sign"
    );
    assert_eq!(s(&built.top), "{\\bord0\\1a&H10&}Sign");
}

// parity: LayerBuilders.SeveralGlowsStackInListOrder
#[test]
fn several_glows_stack_in_list_order() {
    let mut o = only(true, false, false);
    o.glows = vec![
        GlowLayer {
            blur: 8.0,
            border: 3.0,
            colour: None,
            alpha: 0xC0,
        },
        GlowLayer {
            blur: 2.0,
            border: 0.0,
            colour: None,
            alpha: 0x40,
        },
    ];
    let built = build("Sign", &o);
    assert_eq!(built.below.len(), 2);
    assert_eq!(s(&built.below[0]), "{\\alpha&HC0&\\bord5\\blur8}Sign");
    assert_eq!(s(&built.below[1]), "{\\alpha&H40&\\blur2}Sign");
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

// parity: LayerBuilders.ShadowUnderAPixelIsSkipped
#[test]
fn shadow_under_a_pixel_is_skipped() {
    let built = build("{\\shad0.5}Sign", &only(false, false, true));
    assert!(built.below.is_empty());
    assert!(built.skipped_shadow);
    assert_eq!(s(&built.top), "{\\shad0.5}Sign");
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

// parity: LayerBuilders.AllThreeStackGlowShadowSecondBorderBorderThenTop
#[test]
fn all_three_stack_glow_shadow_second_border_border_then_top() {
    let mut o = only(true, true, true);
    o.second_border = true;
    o.steps = Some(2);
    let built = build("{\\shad2}Sign", &o);
    assert_eq!(built.below.len(), 5);
    assert!(s(&built.below[0]).contains("\\blur3"));
    assert!(s(&built.below[0]).contains("\\shad0"));
    assert!(s(&built.below[1]).contains("\\xshad2\\yshad2"));
    assert!(s(&built.below[2]).contains("\\xshad1\\yshad1"));
    assert!(s(&built.below[3]).contains("\\bord4"));
    assert!(s(&built.below[4]).contains("\\c&HFF0000&"));
    for i in [0usize, 3, 4] {
        assert!(s(&built.below[i]).contains("\\shad0"), "index {i}");
    }
    assert!(s(&built.top).contains("\\bord0"));
}

// parity: LayerBuilders.FadeHidesTheFillUnderTheBorder
#[test]
fn fade_hides_the_fill_under_the_border() {
    let built = build("{\\fad(300,200)}Sign", &only(false, true, false));
    assert_eq!(
        s(&built.below[0]),
        "{\\c&HFF0000&\\blur0.6\\fad(300,200)\\1a&HFF&\\t(255,300,\\1a&H00&)\\t(1800,1845,\\1a&HFF&)}Sign"
    );
}

// parity: LayerBuilders.FadeFixCanBeTurnedOff
#[test]
fn fade_fix_can_be_turned_off() {
    let mut o = only(false, true, false);
    o.fade_fix = false;
    let built = build("{\\fad(300,200)}Sign", &o);
    assert_eq!(
        s(&built.below[0]),
        "{\\c&HFF0000&\\1a&H00&\\blur0.6\\fad(300,200)}Sign"
    );
}

// parity: LayerBuilders.LineWithoutBlurOnlyGetsTheDefaultOnBuiltLayers
#[test]
fn line_without_blur_only_gets_the_default_on_built_layers() {
    let mut o = only(true, false, false);
    o.default_blur = 0.8;
    let built = build("Sign", &o);
    assert_eq!(s(&built.top), "Sign");
}

// parity: LayerBuilders.BorderedXAndYBordAreDroppedFromTheTop
#[test]
fn bordered_x_and_y_bord_are_dropped_from_the_top() {
    let built = build("{\\xbord3\\ybord1}Sign", &only(false, true, false));
    assert_eq!(s(&built.top), "{\\shad0\\bord0\\blur0.6}Sign");
    assert_eq!(
        s(&built.below[0]),
        "{\\c&HFF0000&\\1a&H00&\\blur0.6\\xbord3\\ybord1}Sign"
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

// parity: LayerBuilders.PlanCountsSkippedLines
#[test]
fn plan_counts_skipped_lines() {
    let doc = load(SCRIPT);
    let o = only(false, false, true);
    let plan = plan_layers(&doc, &ids(&doc, &[1, 2]), &o, None).unwrap();
    assert_eq!(plan.skipped_shadow, 0);
    assert_eq!(plan.built, 6);
}

// parity: LayerBuilders.BuildIsOneHistoryStepAndKeepsTheSelectionOnTheSources
#[test]
fn build_is_one_history_step_and_keeps_the_selection_on_the_sources() {
    let mut session = DocumentSession::new(load(SCRIPT), false);
    let source = ids(session.document(), &[1]);
    let first = *source.iter().next().unwrap();
    session.set_selection(Selection {
        active: Some(first),
        selected: source.clone(),
        anchor: Some(first),
        ..Selection::default()
    });
    build_layer_stacks(&mut session, &only(true, true, false), None).unwrap();
    assert_eq!(session.document().lines().count(), 5);
    assert_eq!(session.selection().selected, source);
    assert_eq!(session.document().lines().nth(2).unwrap().id, first);
    assert!(session.undo());
    assert_eq!(session.document().lines().count(), 3);
}

// parity: LayerBuilders.BuiltLinesDoNotCarryTheSourcesExtradata
#[test]
fn built_lines_do_not_carry_the_sources_extradata() {
    let mut doc = load(SCRIPT);
    let id = *ids(&doc, &[1]).iter().next().unwrap();
    let mut line = (**doc.line(id).unwrap()).clone();
    line.extra = vec![Extradata {
        key: b"qc".to_vec(),
        value: b"note".to_vec(),
    }];
    assert!(doc.replace_line(SharedLine::new(line)));
    let mut sel = BTreeSet::new();
    sel.insert(id);
    let plan = plan_layers(&doc, &sel, &only(true, false, false), None).unwrap();
    assert!(apply_layer_plan(&mut doc, &plan));
    let lines: Vec<_> = doc.lines().collect();
    assert!(lines[0].extra.is_empty());
    assert_eq!(lines[1].extra.len(), 1);
}
