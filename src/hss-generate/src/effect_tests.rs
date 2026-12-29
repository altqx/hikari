use crate::{Generators, Inputs, frames_items, generated_line, layer_items, layer_options};
use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection};
use hikari_grid_core::{FrameAnimations, LegacyTimebase, split_into_frames};
use hikari_hss::{
    BlockMeta, CompileError, CompileOptions, CompileRun, EffectBlock, EffectKind, ExtraItem,
    GeneratedAssLine, GeneratorContext, GeneratorFailure, GeneratorProvider, HssBlock, HssId,
    NoopGeneratorProvider, SourceTimes, change_place, compile_to_ass, encode_block, parse_hss,
};
use hikari_motion_data::FrameTimes;
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::DocumentTime;
use hikari_visual_tools::{Colour, GlowLayer, LayerOptions, UnderBorder, build_layer_stacks};

const HEAD: &str = "HikariSub Source 1\nseed: q4m7d2xa\nplayres: 1280 720\n\n\
    [style Sign]\nfont: 60 Arial\nborder: 1 3 4\n\n\
    @aaaaaaaa 1.03 1.4\nlayer: 2\nstyle: Sign\nactor: Ann\n\
    > {\\move(10,20,300,40)\\fad(100,120)\\t(0,200,\\bord6\\1c&H00FF00&)}One {\\shad2}two\n";
const TAIL: &str = "\n[ass]\ndata: aaaaaaaa key e61\n";

pub(crate) struct HalfEm;

impl TextMeasurePort for HalfEm {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let narrow = text.matches('i').count() as f64 * 0.3;
        Some(TextExtents {
            width: (text.chars().count() as f64 * 0.5 - narrow) * style.font_size,
            height: style.font_size,
            descent: style.font_size * 0.2,
            ext_lead: 0.0,
        })
    }
}

fn made_by_block(kind: EffectKind, items: Vec<ExtraItem>, starts: &[i64]) -> Vec<GeneratedAssLine> {
    let effect = HssBlock::Effect(EffectBlock {
        id: HssId::parse("eeeeeeee").unwrap(),
        kind,
        sources: vec![HssId::parse("aaaaaaaa").unwrap()],
        seed: None,
        items,
        meta: BlockMeta::edited_default(),
    });
    let effect = String::from_utf8(encode_block(&effect)).unwrap();
    let read = parse_hss(format!("{HEAD}\n{effect}{TAIL}").as_bytes());
    assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
    let doc = read.document;
    let styles = doc.blocks.iter().filter_map(|block| match block {
        HssBlock::Style(style) => Some(style.clone()),
        _ => None,
    });
    let styles: Vec<_> = styles.collect();
    let find = |id: &str| doc.block_by_id(&HssId::parse(id).unwrap()).unwrap();
    let HssBlock::Effect(effect) = find("eeeeeeee") else {
        panic!("not an effect");
    };
    let ctx = GeneratorContext {
        doc: &doc,
        blocks: &doc.blocks,
        styles: &styles,
        run: &CompileRun::default(),
        derived_seed: 0,
        lua_seed_53: 0,
        include_sources_for_aegisub: false,
        forced_only: false,
        no_sdh: false,
    };
    let generators = Generators {
        inputs: Inputs {
            frame_times: FrameTimes::from_frame_starts(starts.to_vec()),
            ..Inputs::default()
        },
    };
    let made = generators.run_effect(effect, find("aaaaaaaa"), &ctx);
    let made = made.unwrap().unwrap();
    let compiled = compile_to_ass(&doc, None, &generators, &CompileOptions::default()).unwrap();
    let compiled = compiled.document.lines().map(GeneratedAssLine::from);
    let shown = |line: &GeneratedAssLine| (line.comment, line.layer, line.text.clone());
    let compiled: Vec<_> = compiled.map(|line| shown(&line)).collect();
    assert_eq!(compiled, made.iter().map(shown).collect::<Vec<_>>());
    made
}

fn made_by_tool(tool: impl FnOnce(&mut DocumentSession)) -> Vec<GeneratedAssLine> {
    let doc = parse_hss(format!("{HEAD}{TAIL}").as_bytes()).document;
    let options = CompileOptions::default();
    let ass = compile_to_ass(&doc, None, &NoopGeneratorProvider, &options).unwrap();
    let mut session = DocumentSession::from_loaded(load_ass(&ass.ass_bytes));
    let line = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(line));
    tool(&mut session);
    let made = session.document().lines();
    made.map(|line| generated_line(line)).collect()
}

fn without_places(made: Vec<GeneratedAssLine>) -> (Vec<String>, Vec<GeneratedAssLine>) {
    let times = SourceTimes {
        start: DocumentTime::from_microseconds(1_030_000),
        end: DocumentTime::from_microseconds(1_400_000),
    };
    let place = |at| {
        let (_, place) = change_place(&made, at, times).expect("a place");
        let parts = place.parts.iter().map(ToString::to_string);
        parts.collect::<Vec<_>>().join(" ")
    };
    let places = (0..made.len()).map(place).collect();
    let lines = made.into_iter().map(|line| GeneratedAssLine {
        place: None,
        ..line
    });
    (places, lines.collect())
}

#[test]
fn a_layers_block_makes_what_the_tool_makes_on_an_ass() {
    let red = Some(Colour {
        r: 0xF1,
        g: 0x20,
        b: 3,
        a: 0,
    });
    let everything = LayerOptions {
        glows: vec![
            GlowLayer::default(),
            GlowLayer {
                blur: 7.25,
                border: -1.5,
                colour: red,
                alpha: 0x3C,
            },
        ],
        under: UnderBorder::Transparent,
        border_blur: Some(1.25),
        fade_ms: 60,
        second_border: true,
        second_width: 3.5,
        second_colour: red,
        shadow: true,
        steps: Some(3),
        near_colour: red,
        near_alpha: 0x11,
        far_alpha: 0xE0,
        default_blur: 0.0,
        ..LayerOptions::default()
    };
    let shadow_only = LayerOptions {
        glow: false,
        border: false,
        fade_fix: false,
        shadow: true,
        ..LayerOptions::default()
    };
    let shadows = ["shadow 4", "shadow 3", "shadow 2", "shadow 1", "text"];
    let every_part = [
        &["glow 1", "glow 2", "shadow 3", "shadow 2", "shadow 1"][..],
        &["second-border", "border", "text"],
    ];
    for (options, expected) in [
        (LayerOptions::default(), vec!["glow 1", "border", "text"]),
        (everything, every_part.concat()),
        (shadow_only, shadows.to_vec()),
    ] {
        let items = layer_items(&options);
        assert_eq!(layer_options(&items), Ok(options.clone()));
        let (places, by_block) = without_places(made_by_block(EffectKind::Layers, items, &[]));
        let by_tool = made_by_tool(|session| build_layer_stacks(session, &options, None).unwrap());
        assert_eq!(by_block, by_tool);
        assert_eq!(places, expected, "{options:?}");
    }
}

#[test]
fn a_frames_block_makes_what_the_tool_makes_on_an_ass() {
    let starts: Vec<i64> = (0..60).map(|frame| frame * 1001 / 24).collect();
    let times = starts.iter().map(|ms| *ms as i32).collect();
    let timebase = LegacyTimebase::new(times, 24000.0 / 1001.0);
    for animations in [FrameAnimations::Keep, FrameAnimations::Bake] {
        let made = made_by_block(EffectKind::Frames, frames_items(animations), &starts);
        let (places, by_block) = without_places(made);
        let by_tool = made_by_tool(|session| {
            split_into_frames(session, &timebase, animations, None).unwrap();
        });
        assert_eq!(by_block, by_tool);
        assert_eq!(by_block.len(), 9);
        assert_eq!(places[..3], ["time 0.01", "time 0.06", "time 0.1"]);
        assert!(by_block.iter().all(|line| !line.extradata.is_empty()));
    }
}

fn compiled(
    source: &str,
    effect: &str,
    starts: &[i64],
) -> Result<Vec<(bool, String)>, GeneratorFailure> {
    let text = format!("{source}\n[effect eeeeeeee] {effect}\nsource: aaaaaaaa\n");
    let read = parse_hss(text.as_bytes());
    assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
    let generators = Generators {
        inputs: Inputs {
            frame_times: FrameTimes::from_frame_starts(starts.to_vec()),
            ..Inputs::default()
        },
    };
    match compile_to_ass(
        &read.document,
        None,
        &generators,
        &CompileOptions::default(),
    ) {
        Ok(compiled) => {
            let lines = compiled.document.lines();
            let shown = |line: &hikari_hss::ass::AssEvent| {
                (line.comment, String::from_utf8_lossy(&line.text).into())
            };
            Ok(lines.map(shown).collect())
        }
        Err(CompileError::Generator { failure, .. }) => Err(failure),
        Err(other) => panic!("{other}"),
    }
}

#[test]
fn a_source_is_written_once_and_a_commented_one_makes_nothing() {
    const SIGN: &str = "HikariSub Source 1\n\n[style Sign]\nfont: 60 Arial\n\n\
        @aaaaaaaa 1 2\nstyle: Sign\n> Sign\n";
    let glow = "layers\nglow: 4 2 - &H00\ndefault-blur: 0.6";
    let shown = compiled(SIGN, glow, &[]).unwrap();
    assert_eq!(shown.len(), 2, "{shown:?}");

    let turned_off = SIGN.replace("style: Sign\n>", "style: Sign\ncomment\n>");
    for effect in [glow, "frames\nanimations: keep"] {
        let shown = compiled(&turned_off, effect, &[]).unwrap();
        assert_eq!(shown, [(true, "Sign".to_owned())], "{effect}");
    }

    let endless = SIGN.replace("1 2", "0 9999:00:00");
    let frames: Vec<i64> = (0..60).map(|frame| frame * 42).collect();
    assert_eq!(
        compiled(&endless, "frames\nanimations: keep", &frames),
        Err(GeneratorFailure::Tool("hss-failure-too-many-frames"))
    );
}
