mod karaoke_support;

use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreset, KaraokePresetLine, LuaNodeHelper,
    LuaNodeHelperOptions, LuaScriptHost, RunOutcome, ScriptHostState, apply_macro_result,
    read_karaoke_preset, snapshot_for_macro,
};
use hikari_document::DocumentSession;
use hikari_node_effects::{
    NodeEffectOptions, TemplateFormat, document_graphs, export_template_lines, graph_text,
    node_graph_presets, parse_graph, run_document_graph,
};
use hikari_seams::LuaNodeExecutor;
use karaoke_support::{
    FakeMeasure, corpus_dir, encode_ass_text, fake_measure_reply, helper_path, include_dir,
    line_text, load_ass_text, preset_fixtures_dir, presets_dir, without_karaoke_marks,
};
use std::sync::Arc;
use std::time::Duration;

const ALL: &str = "Apply karaoke template";

fn pristine_script() -> String {
    corpus_dir()
        .join("kara-templater-aegisub-3.2.2.lua")
        .to_string_lossy()
        .into_owned()
}

struct PresetEntry {
    file: String,
    preset: KaraokePreset,
}

fn stock_presets() -> Vec<PresetEntry> {
    let mut names: Vec<String> = std::fs::read_dir(presets_dir())
        .expect("read presets dir")
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.ends_with(".ass").then_some(name)
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|file| {
            let bytes = std::fs::read(presets_dir().join(&file)).expect("read preset");
            let preset = read_karaoke_preset(&bytes)
                .unwrap_or_else(|| panic!("preset {file} failed to parse"));
            (!preset.kara_ok).then_some(PresetEntry { file, preset })
        })
        .collect()
}

fn fixture_with(preset: &KaraokePreset, fixture: &str) -> String {
    let mut text = std::fs::read_to_string(preset_fixtures_dir().join(fixture))
        .unwrap_or_else(|e| panic!("read fixture {fixture}: {e}"));
    let mut lines = String::new();
    for l in &preset.lines {
        lines.push_str(&format!(
            "Comment: {},0:00:00.00,0:00:00.00,Romaji,,0,0,0,{},{}\n",
            l.layer, l.effect, l.text
        ));
    }
    let at = text.find("Dialogue: ").expect("fixture has Dialogue:");
    text.insert_str(at, &lines);
    text
}

fn golden_of(preset_file: &str) -> String {
    let stem = preset_file.strip_suffix(".ass").unwrap_or(preset_file);
    let path = preset_fixtures_dir().join(format!("{stem}.out.ass"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read golden {}: {e}", path.display()))
}

fn generated_lines(ass_text: &str) -> Vec<String> {
    ass_text
        .lines()
        .filter(|l| l.starts_with("Dialogue: ") && l.contains(",fx,"))
        .map(str::to_owned)
        .collect()
}

fn in_karaok_mode(mut text: String) -> String {
    let at = text.find("[Script Info]").expect("[Script Info] section");
    let nl = text[at..].find('\n').expect("newline after [Script Info]");
    text.insert_str(at + nl + 1, "Karaoke Templater: karaOK\n");
    text
}

fn templated(ass_text: &str, script: &str) -> String {
    let mut session = DocumentSession::new(load_ass_text(ass_text), false);
    let host = LuaScriptHost::new(helper_path(), script, include_dir(), 3);
    host.set_service_handler(Some(Arc::new(|r, reply| {
        reply(fake_measure_reply(&r));
    })));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(10)),
        ScriptHostState::Ready,
        "{script}: {}",
        host.last_error()
    );
    let index = host
        .info()
        .macros
        .iter()
        .position(|m| m.name == ALL)
        .unwrap_or_else(|| panic!("no macro {ALL} in {script}")) as i32;
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(host.run(index, &snapshot, false));
    let (outcome, msg) = host
        .wait_finished(Duration::from_secs(50))
        .expect("finished");
    assert_eq!(outcome, RunOutcome::Ok, "{script}: {msg}");
    let res = host.last_result().expect("last result");
    apply_macro_result(&mut session, &snapshot, &res, ALL, "").expect("apply");
    encode_ass_text(&without_karaoke_marks(session.document()))
}

// parity: KaraokePresets.ExportedPresetGraphsGiveTheGoldensThroughTheStockTemplater
#[test]
fn exported_preset_graphs_give_the_goldens_through_the_stock_templater() {
    let graphs = node_graph_presets();
    let pristine = pristine_script();
    for entry in stock_presets() {
        let preset = graphs
            .iter()
            .find(|p| p.template_file == entry.file)
            .unwrap_or_else(|| panic!("no graph for KE3 preset {}", entry.file));
        let graph = parse_graph(preset.graph).expect("parse preset graph");
        let lines = export_template_lines(&graph, "preset", TemplateFormat::Stock, false)
            .unwrap_or_else(|e| panic!("{}: {} {}", entry.file, e[0].node, e[0].message));
        let mut exported = KaraokePreset::default();
        for l in lines {
            exported.lines.push(KaraokePresetLine {
                layer: i64::from(l.layer),
                effect: l.effect,
                text: l.text,
            });
        }
        let target_len = exported.lines.len().max(entry.preset.lines.len());
        exported
            .lines
            .resize(target_len, KaraokePresetLine::default());

        let golden = generated_lines(&golden_of(&entry.file));
        assert!(!golden.is_empty(), "{}", entry.file);
        let input = fixture_with(&exported, "fixture.ass");
        assert_eq!(
            generated_lines(&templated(&input, &pristine)),
            golden,
            "{} (pristine)",
            entry.file
        );
        assert_eq!(
            generated_lines(&templated(&input, BUILTIN_KARAOKE_TEMPLATER)),
            golden,
            "{} (built-in)",
            entry.file
        );
    }
}

// parity: KaraokePresets.NodeExamplesGiveTheLinesOfTheirStockTemplates
#[test]
fn node_examples_give_the_lines_of_their_stock_templates() {
    let karaoke = concat!(
        r"Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\k40}ha{\k20}#{\k0}#{\k30}na{\k25\-paint}bi{\k15}#{\k35}ga{\k0} {\k30\-cloud}ru{\k20}#{\k10}yo",
        "\n",
        r"Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\-cloud\k30}ku{\k30}mo {\k20\-paint}no{\k10}#{\k40}i",
        "\n"
    );
    let examples: &[(&str, &[(&str, &str)])] = &[
        (
            "highlight-flashes",
            &[(
                "template syl noblank multi",
                r"{\an5\pos($center,$middle)\1a&HFF&\t($start,$end,\bord5\3a&HFF&)}",
            )],
        ),
        (
            "paint-and-cloud",
            &[
                (
                    "template syl noblank fx paint",
                    r"{\an5\pos($x,$y)\1c&H0000FF&\t($start,$end,\1c&HFFFFFF&)}",
                ),
                (
                    "template syl noblank fx cloud",
                    r"{\an5\move($x,$y,$x,!$y-20!,$start,$end)\blur2}",
                ),
                ("code syl", r#"fxgroup.plain = (syl.inline_fx == "")"#),
                ("template syl noblank fxgroup plain", r"{\an5\pos($x,$y)}"),
            ],
        ),
    ];

    let graphs = node_graph_presets();
    let pristine = pristine_script();
    for &(example, templates) in examples {
        let preset = graphs
            .iter()
            .find(|p| p.example == example)
            .unwrap_or_else(|| panic!("no graph example {example}"));
        let graph = parse_graph(preset.graph).expect("parse example graph");

        let mut stock = KaraokePreset::default();
        for &(effect, text) in templates {
            stock.lines.push(KaraokePresetLine {
                layer: 0,
                effect: effect.to_owned(),
                text: text.to_owned(),
            });
        }
        let input = format!("{}{}", fixture_with(&stock, "fixture.ass"), karaoke);
        let expected = generated_lines(&templated(&input, &pristine));
        assert!(expected.len() > 10, "{example}");
        assert_eq!(
            generated_lines(&templated(&input, BUILTIN_KARAOKE_TEMPLATER)),
            expected,
            "{example}: built-in templater"
        );

        let mut graph_line = KaraokePreset::default();
        graph_line.lines.push(KaraokePresetLine {
            layer: 0,
            effect: "graph example".to_owned(),
            text: graph_text(&graph),
        });
        let doc = load_ass_text(&format!(
            "{}{}",
            fixture_with(&graph_line, "fixture.ass"),
            karaoke
        ));
        let measure = FakeMeasure;
        let run = run_document_graph(
            &doc,
            document_graphs(&doc)[0].line,
            NodeEffectOptions {
                measure: Some(&measure),
                ..NodeEffectOptions::default()
            },
        )
        .expect("run example graph");
        assert!(run.problems.is_empty(), "{example}: {:?}", run.problems);
        let lines: Vec<String> = run
            .lines
            .iter()
            .map(|l| line_text(l).replacen(",fx example,", ",fx,", 1))
            .collect();
        assert_eq!(lines, expected, "{example}: node engine");

        let exported = export_template_lines(&graph, "example", TemplateFormat::Stock, false)
            .unwrap_or_else(|e| panic!("{example}: {} {}", e[0].node, e[0].message));
        let mut round = KaraokePreset::default();
        for l in exported {
            round.lines.push(KaraokePresetLine {
                layer: i64::from(l.layer),
                effect: l.effect,
                text: l.text,
            });
        }
        let exported_input = format!("{}{}", fixture_with(&round, "fixture.ass"), karaoke);
        assert_eq!(
            generated_lines(&templated(&exported_input, &pristine)),
            expected,
            "{example}: exported pristine"
        );
        assert_eq!(
            generated_lines(&templated(&exported_input, BUILTIN_KARAOKE_TEMPLATER)),
            expected,
            "{example}: exported built-in"
        );
    }
}

// parity: KaraokePresets.KaraOKExportsGiveTheNodeEngineLinesOfAKaraOKFile
#[test]
fn karaok_exports_give_the_node_engine_lines_of_a_karaok_file() {
    let karaoke = concat!(
        r"Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\k40}ha{\k20}#{\k0}#{\k30}na{\k25\-paint}bi{\k15}#{\k35}ga{\k0} {\k30\-cloud}ru{\k20}#{\k10}yo",
        "\n"
    );
    let mut compared = 0usize;
    for preset in node_graph_presets() {
        let label = if preset.template_file.is_empty() {
            preset.example
        } else {
            preset.template_file
        };
        let graph = parse_graph(preset.graph).expect("parse preset graph");
        let Ok(exported) = export_template_lines(&graph, "preset", TemplateFormat::KaraOK, false)
        else {
            continue;
        };
        let mut graph_line = KaraokePreset::default();
        graph_line.lines.push(KaraokePresetLine {
            layer: 0,
            effect: "graph preset".to_owned(),
            text: graph_text(&graph),
        });
        let target_len = graph_line.lines.len().max(exported.len());
        graph_line
            .lines
            .resize(target_len, KaraokePresetLine::default());

        let doc = load_ass_text(&format!(
            "{}{}",
            in_karaok_mode(fixture_with(&graph_line, "fixture.ass")),
            karaoke
        ));
        let measure = FakeMeasure;
        let run = run_document_graph(
            &doc,
            document_graphs(&doc)[0].line,
            NodeEffectOptions {
                measure: Some(&measure),
                ..NodeEffectOptions::default()
            },
        )
        .expect("run preset graph");
        assert!(run.problems.is_empty(), "{label}: {:?}", run.problems);
        let lines: Vec<String> = run
            .lines
            .iter()
            .map(|l| line_text(l).replacen(",fx preset,", ",fx,", 1))
            .collect();
        assert!(!lines.is_empty(), "{label}");

        let mut round = KaraokePreset::default();
        for l in exported {
            round.lines.push(KaraokePresetLine {
                layer: i64::from(l.layer),
                effect: l.effect,
                text: l.text,
            });
        }
        let input = format!(
            "{}{}",
            in_karaok_mode(fixture_with(&round, "fixture.ass")),
            karaoke
        );
        assert_eq!(
            generated_lines(&templated(&input, BUILTIN_KARAOKE_TEMPLATER)),
            lines,
            "{label}"
        );
        compared += 1;
    }
    assert!(compared >= 10);
}

fn check_export_matches_engine(
    label: &str,
    graph_json: &str,
    tag: &str,
    trust_lua: bool,
    assert_no_problems: bool,
    lua_port: Option<&dyn LuaNodeExecutor>,
) {
    let extra_karaoke = concat!(
        r"Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\k40}夜|よ{\k40}空|ぞら{\k30}に{\k0} {\k50}星|ほし{\k40}を",
        "\n",
        r"Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\k33}ha{\k17}#{\k29}na",
        "\n"
    );
    let extra_karaok_only = concat!(
        r"Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\k33}ha{\k17}#{\k29}na",
        "\n"
    );
    let graph = parse_graph(graph_json).unwrap_or_else(|e| panic!("{label}: {}", e.message));
    let pristine = pristine_script();
    let fx_marker = format!(",fx {tag},");

    for kara_ok in [false, true] {
        let mode = if kara_ok { "karaOK" } else { "stock" };
        let format = if kara_ok {
            TemplateFormat::KaraOK
        } else {
            TemplateFormat::Stock
        };
        let exported = export_template_lines(&graph, tag, format, trust_lua)
            .unwrap_or_else(|e| panic!("{label} ({mode}): {}: {}", e[0].node, e[0].message));

        let base_fixture = if kara_ok {
            "fixture-karaok.ass"
        } else {
            "fixture.ass"
        };
        let extra = if kara_ok {
            extra_karaok_only
        } else {
            extra_karaoke
        };

        let mut graph_line = KaraokePreset::default();
        graph_line.lines.push(KaraokePresetLine {
            layer: 0,
            effect: format!("graph {tag}"),
            text: graph_text(&graph),
        });
        let doc_text = format!("{}{}", fixture_with(&graph_line, base_fixture), extra);
        let doc = load_ass_text(&doc_text);
        let measure = FakeMeasure;
        let run = run_document_graph(
            &doc,
            document_graphs(&doc)[0].line,
            NodeEffectOptions {
                measure: Some(&measure),
                lua: if trust_lua { lua_port } else { None },
                trust_lua,
                ..NodeEffectOptions::default()
            },
        )
        .expect("run graph");
        if assert_no_problems {
            assert!(
                run.problems.is_empty(),
                "{label} ({mode}): {:?}",
                run.problems
            );
        }
        let engine_lines: Vec<String> = run
            .lines
            .iter()
            .map(|l| {
                let text = line_text(l);
                assert!(text.contains(&fx_marker), "{label} ({mode}): {text}");
                text.replacen(&fx_marker, ",fx,", 1)
            })
            .collect();
        assert!(!engine_lines.is_empty(), "{label} ({mode})");

        let mut round = KaraokePreset::default();
        for l in exported {
            round.lines.push(KaraokePresetLine {
                layer: i64::from(l.layer),
                effect: l.effect,
                text: l.text,
            });
        }
        let exp_input = format!("{}{}", fixture_with(&round, base_fixture), extra);
        if !kara_ok {
            assert_eq!(
                generated_lines(&templated(&exp_input, &pristine)),
                engine_lines,
                "{label} ({mode}): pristine 3.2.2"
            );
        }
        assert_eq!(
            generated_lines(&templated(&exp_input, BUILTIN_KARAOKE_TEMPLATER)),
            engine_lines,
            "{label} ({mode}): built-in"
        );
    }
}

// parity: KaraokePresets.Part6c1ExportsGiveTheEngineLines
#[test]
fn part6c1_exports_give_the_engine_lines() {
    let check = |label: &str, json: &str| {
        check_export_matches_engine(label, json, "p6c1", false, false, None);
    };

    check(
        "random-scopes-syl-repeat",
        r#"{"format": 1, "seed": 42, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 3}},
        {"id": "rg", "type": "math.random", "fields": {"min": 10, "max": 90, "step": 5, "scope": "graph", "seed": 3}},
        {"id": "rl", "type": "math.random", "fields": {"min": -30, "max": 30, "step": 1, "scope": "line", "seed": -7}},
        {"id": "ru", "type": "math.random", "fields": {"min": 80, "max": 120, "step": 0, "scope": "unit", "seed": 19}},
        {"id": "re", "type": "math.random", "fields": {"min": 0, "max": 255, "step": 1, "scope": "element", "seed": 101}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "fs", "value": 40, "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "fscx", "value": 100, "input": true},
            {"tag": "alpha", "value": 0, "input": true}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "rep.units"}, {"from": "rep.units", "to": "emit.units"},
        {"from": "rg.value", "to": "many.fs"}, {"from": "rl.value", "to": "many.frz"},
        {"from": "ru.value", "to": "many.fscx"}, {"from": "re.value", "to": "many.alpha"},
        {"from": "many.tags", "to": "emit.tags"}]}"#,
    );

    check(
        "random-char-line",
        r#"{"format": 1, "seed": 1234567, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "skip_blank": true}},
        {"id": "rch", "type": "math.random", "fields": {"min": -45, "max": 45, "step": 1, "scope": "element", "seed": 5}},
        {"id": "tch", "type": "tags.tag", "fields": {"tag": "frz"}},
        {"id": "ech", "type": "output.emit", "fields": {"order": 0}},
        {"id": "ln", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "rln", "type": "math.random", "fields": {"min": 10, "max": 50, "step": 2, "scope": "line", "seed": -2}},
        {"id": "tln", "type": "tags.tag", "fields": {"tag": "bord"}},
        {"id": "eln", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "ch.units", "to": "ech.units"}, {"from": "rch.value", "to": "tch.value"}, {"from": "tch.tags", "to": "ech.tags"},
        {"from": "ln.units", "to": "eln.units"}, {"from": "rln.value", "to": "tln.value"}, {"from": "tln.tags", "to": "eln.tags"}]}"#,
    );

    check(
        "random-furi",
        r#"{"format": 1, "seed": 1234567, "nodes": [
        {"id": "fu", "type": "units.for_each", "fields": {"unit": "furi", "skip_blank": true}},
        {"id": "rfu", "type": "math.random", "fields": {"min": 1, "max": 8, "step": 1, "scope": "element", "seed": 9}},
        {"id": "tfu", "type": "tags.tag", "fields": {"tag": "blur"}},
        {"id": "efu", "type": "output.emit", "fields": {"order": 0}}],
      "wires": [
        {"from": "fu.units", "to": "efu.units"}, {"from": "rfu.value", "to": "tfu.value"}, {"from": "tfu.tags", "to": "efu.tags"}]}"#,
    );

    check(
        "random-syl-highlights",
        r#"{"format": 1, "seed": 1234567, "nodes": [
        {"id": "ms", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "hl", "type": "units.highlights", "fields": {"skip_blank": true}},
        {"id": "rhl", "type": "math.random", "fields": {"min": 1, "max": 20, "step": 1, "scope": "element", "seed": 13}},
        {"id": "thl", "type": "tags.tag", "fields": {"tag": "shad"}},
        {"id": "ehl", "type": "output.emit", "fields": {"order": 0}}],
      "wires": [
        {"from": "ms.units", "to": "hl.units"}, {"from": "hl.units", "to": "ehl.units"},
        {"from": "rhl.value", "to": "thl.value"}, {"from": "thl.tags", "to": "ehl.tags"}]}"#,
    );

    check(
        "particles-rect-ellipse-and-nested-random",
        r#"{"format": 1, "seed": 77, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "rect", "type": "units.particles", "fields": {"count": 3, "area": "rectangle", "scope": "element", "seed": 7}},
        {"id": "rn", "type": "math.random", "fields": {"min": 1, "max": 10, "step": 1, "scope": "element", "seed": 2}},
        {"id": "trect", "type": "tags.tags", "fields": {"tags": [
            {"tag": "pos", "value": [0, 0], "input": true},
            {"tag": "org", "value": [0, 0], "input": true},
            {"tag": "blur", "value": 0, "input": true},
            {"tag": "fscx", "value": 100, "input": true},
            {"tag": "bord", "value": 0, "input": true},
            {"tag": "shad", "value": 0, "input": true}]}},
        {"id": "scale", "type": "math.calculate", "fields": {"op": "lerp", "a": 50, "b": 150}},
        {"id": "erect", "type": "output.emit", "fields": {"order": 0}},
        {"id": "ell", "type": "units.particles", "fields": {"count": 3, "area": "ellipse", "width": 80, "height": 40, "scope": "unit", "seed": -3}},
        {"id": "tell", "type": "tags.tags", "fields": {"tags": [
            {"tag": "pos", "value": [0, 0], "input": true},
            {"tag": "frz", "value": 0, "input": true}]}},
        {"id": "ang", "type": "math.calculate", "fields": {"op": "multiply", "b": 360}},
        {"id": "eell", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "rect.units"},
        {"from": "info.width", "to": "rect.width"}, {"from": "info.height", "to": "rect.height"},
        {"from": "rect.units", "to": "erect.units"},
        {"from": "rect.position", "to": "trect.pos"}, {"from": "rect.offset", "to": "trect.org"},
        {"from": "rn.value", "to": "trect.blur"},
        {"from": "rect.random", "to": "scale.c"}, {"from": "scale.result", "to": "trect.fscx"},
        {"from": "rect.index", "to": "trect.bord"}, {"from": "rect.count", "to": "trect.shad"},
        {"from": "trect.tags", "to": "erect.tags"},
        {"from": "syl.units", "to": "ell.units"}, {"from": "ell.units", "to": "eell.units"},
        {"from": "ell.position", "to": "tell.pos"},
        {"from": "ell.random", "to": "ang.a"}, {"from": "ang.result", "to": "tell.frz"},
        {"from": "tell.tags", "to": "eell.tags"}]}"#,
    );

    check(
        "particles-scopes-and-units",
        r#"{"format": 1, "seed": 999, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "skip_blank": true}},
        {"id": "pc", "type": "units.particles", "fields": {"count": 2, "area": "ellipse", "width": 40, "height": 20, "scope": "graph", "seed": 4}},
        {"id": "tc", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "ec", "type": "output.emit", "fields": {"order": 0}},
        {"id": "ln", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "pl", "type": "units.particles", "fields": {"count": 2, "area": "rectangle", "width": 200, "height": 50, "scope": "line", "seed": -8}},
        {"id": "tl", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "el", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "ch.units", "to": "pc.units"}, {"from": "pc.units", "to": "ec.units"},
        {"from": "pc.position", "to": "tc.point"}, {"from": "tc.tags", "to": "ec.tags"},
        {"from": "ln.units", "to": "pl.units"}, {"from": "pl.units", "to": "el.units"},
        {"from": "pl.position", "to": "tl.point"}, {"from": "tl.tags", "to": "el.tags"}]}"#,
    );

    check(
        "math-all-18-new-ops",
        r#"{"format": 1, "seed": 0, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "p0", "type": "values.point", "fields": {"x": 100, "y": 200}},
        {"id": "phase", "type": "math.calculate", "fields": {"op": "divide", "b": 5}},
        {"id": "neg", "type": "math.calculate", "fields": {"op": "subtract", "b": 4}},
        {"id": "op_clamp", "type": "math.calculate", "fields": {"op": "clamp", "b": 2, "c": 5}},
        {"id": "op_lerp", "type": "math.calculate", "fields": {"op": "lerp", "a": 10, "b": 50}},
        {"id": "op_map", "type": "math.calculate", "fields": {"op": "map_range", "b": 1, "c": 8, "d": -20, "e": 20}},
        {"id": "op_snap", "type": "math.calculate", "fields": {"op": "snap", "b": 15}},
        {"id": "op_sign", "type": "math.calculate", "fields": {"op": "sign"}},
        {"id": "op_frac", "type": "math.calculate", "fields": {"op": "fraction"}},
        {"id": "op_sqrt", "type": "math.calculate", "fields": {"op": "square_root"}},
        {"id": "op_sqrt_neg", "type": "math.calculate", "fields": {"op": "square_root"}},
        {"id": "op_log", "type": "math.calculate", "fields": {"op": "log"}},
        {"id": "op_log_neg", "type": "math.calculate", "fields": {"op": "log"}},
        {"id": "op_exp", "type": "math.calculate", "fields": {"op": "exp"}},
        {"id": "op_tan", "type": "math.calculate", "fields": {"op": "tangent"}},
        {"id": "op_atan2", "type": "math.calculate", "fields": {"op": "atan2", "b": 3}},
        {"id": "op_dist", "type": "math.calculate", "fields": {"op": "distance"}},
        {"id": "op_ang", "type": "math.calculate", "fields": {"op": "angle"}},
        {"id": "op_wsine", "type": "math.calculate", "fields": {"op": "wave_sine", "b": 0, "c": 100}},
        {"id": "op_wtri", "type": "math.calculate", "fields": {"op": "wave_triangle", "b": -10, "c": 10}},
        {"id": "op_wsq", "type": "math.calculate", "fields": {"op": "wave_square", "b": 1, "c": 9}},
        {"id": "op_wsaw", "type": "math.calculate", "fields": {"op": "wave_saw", "b": 0, "c": 50}},
        {"id": "op_ease", "type": "math.calculate", "fields": {"op": "ease", "ease": "in_out"}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "blur", "value": 0, "input": true},
            {"tag": "fs", "value": 0, "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "fscx", "value": 0, "input": true},
            {"tag": "fscy", "value": 0, "input": true},
            {"tag": "fsp", "value": 0, "input": true},
            {"tag": "bord", "value": 0, "input": true},
            {"tag": "xbord", "value": 0, "input": true},
            {"tag": "ybord", "value": 0, "input": true},
            {"tag": "shad", "value": 0, "input": true},
            {"tag": "xshad", "value": 0, "input": true},
            {"tag": "yshad", "value": 0, "input": true},
            {"tag": "frx", "value": 0, "input": true},
            {"tag": "fry", "value": 0, "input": true},
            {"tag": "fax", "value": 0, "input": true},
            {"tag": "fay", "value": 0, "input": true},
            {"tag": "pbo", "value": 0, "input": true},
            {"tag": "be", "value": 0, "input": true},
            {"tag": "k", "value": 0, "input": true},
            {"tag": "kf", "value": 0, "input": true}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "info.i", "to": "phase.a"}, {"from": "info.i", "to": "neg.a"},
        {"from": "info.i", "to": "op_clamp.a"}, {"from": "phase.result", "to": "op_lerp.c"},
        {"from": "info.i", "to": "op_map.a"}, {"from": "info.width", "to": "op_snap.a"},
        {"from": "neg.result", "to": "op_sign.a"}, {"from": "phase.result", "to": "op_frac.a"},
        {"from": "info.width", "to": "op_sqrt.a"}, {"from": "neg.result", "to": "op_sqrt_neg.a"},
        {"from": "info.i", "to": "op_log.a"}, {"from": "neg.result", "to": "op_log_neg.a"},
        {"from": "phase.result", "to": "op_exp.a"}, {"from": "info.i", "to": "op_tan.a"},
        {"from": "neg.result", "to": "op_atan2.a"},
        {"from": "p0.point", "to": "op_dist.p"}, {"from": "info.position", "to": "op_dist.q"},
        {"from": "p0.point", "to": "op_ang.p"}, {"from": "info.position", "to": "op_ang.q"},
        {"from": "phase.result", "to": "op_wsine.a"}, {"from": "phase.result", "to": "op_wtri.a"},
        {"from": "phase.result", "to": "op_wsq.a"}, {"from": "phase.result", "to": "op_wsaw.a"},
        {"from": "phase.result", "to": "op_ease.a"},
        {"from": "op_clamp.result", "to": "many.blur"}, {"from": "op_lerp.result", "to": "many.fs"},
        {"from": "op_map.result", "to": "many.frz"}, {"from": "op_snap.result", "to": "many.fscx"},
        {"from": "op_sign.result", "to": "many.fscy"}, {"from": "op_frac.result", "to": "many.fsp"},
        {"from": "op_sqrt.result", "to": "many.bord"}, {"from": "op_sqrt_neg.result", "to": "many.xbord"},
        {"from": "op_log.result", "to": "many.ybord"}, {"from": "op_log_neg.result", "to": "many.shad"},
        {"from": "op_exp.result", "to": "many.xshad"}, {"from": "op_tan.result", "to": "many.yshad"},
        {"from": "op_atan2.result", "to": "many.frx"}, {"from": "op_dist.result", "to": "many.fry"},
        {"from": "op_ang.result", "to": "many.fax"}, {"from": "op_wsine.result", "to": "many.fay"},
        {"from": "op_wtri.result", "to": "many.pbo"}, {"from": "op_wsq.result", "to": "many.be"},
        {"from": "op_wsaw.result", "to": "many.k"}, {"from": "op_ease.result", "to": "many.kf"},
        {"from": "many.tags", "to": "emit.tags"}]}"#,
    );

    check(
        "new-tags-several-tags-rect-clips-retime",
        r##"{"format": 1, "seed": 5, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "ret", "type": "time.retime", "fields": {"mode": "syl", "start_offset": 19.9, "end_offset": -14.9}},
        {"id": "rect", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 200 0 200 100 0 100", "scale": 2}},
        {"id": "t_fade", "type": "tags.tag", "fields": {"tag": "fade", "fade": [255, 0, 255, 0, 120, 240, 360]}},
        {"id": "t_clip", "type": "tags.tag", "fields": {"tag": "clip", "drawing": "m 10 20 l 90 20 90 60 10 60"}},
        {"id": "t_iclip", "type": "tags.tag", "fields": {"tag": "iclip"}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "kt", "value": 15, "input": false},
            {"tag": "fe", "value": 1, "input": false},
            {"tag": "pbo", "value": -4, "input": false},
            {"tag": "a", "value": 2, "input": false},
            {"tag": "fr", "value": 0, "input": true},
            {"tag": "c", "value": "#3366FF", "input": false},
            {"tag": "fn", "value": "Arial", "input": false},
            {"tag": "clip", "value": "m 5 6 l 75 6 75 46 5 46", "input": false},
            {"tag": "pos", "value": [0, 0], "input": true}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "ret.start", "to": "emit.start"}, {"from": "ret.end", "to": "emit.end"},
        {"from": "t_fade.tags", "to": "t_clip.before"},
        {"from": "t_clip.tags", "to": "t_iclip.before"},
        {"from": "rect.drawing", "to": "t_iclip.drawing"},
        {"from": "t_iclip.tags", "to": "many.before"},
        {"from": "info.i", "to": "many.fr"}, {"from": "info.position", "to": "many.pos"},
        {"from": "many.tags", "to": "emit.tags"}]}"##,
    );

    let burst = node_graph_presets()
        .iter()
        .find(|p| p.example == "particle-burst")
        .expect("particle-burst preset");
    check("particle-burst", burst.graph);
}

// parity: KaraokePresets.BuildExportsGiveTheEngineLines
#[test]
fn build_exports_give_the_engine_lines() {
    let lua_helper = LuaNodeHelper::new(LuaNodeHelperOptions::new(helper_path()));
    let check = |label: &str, json: &str, trust_lua: bool| {
        check_export_matches_engine(label, json, "p6c2", trust_lua, true, Some(&lua_helper));
    };

    check(
        "build-per-line-and-per-unit-text-drawing",
        r##"{"format": 1, "seed": 11, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "c1", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#FF5522"}},
        {"id": "tr", "type": "tags.transform"},
        {"id": "bline", "type": "output.build", "fields": {"per": "line"}},
        {"id": "el", "type": "output.emit", "fields": {"order": 0}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "sh", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 12 0 12 12 0 12", "scale": 1}},
        {"id": "c2", "type": "tags.tag", "fields": {"tag": "3c", "colour": "#22AAFF"}},
        {"id": "et", "type": "tags.tag", "fields": {"tag": "an", "value": 5}},
        {"id": "bunit", "type": "output.build", "fields": {"per": "unit"}},
        {"id": "eu", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "bline.units"},
        {"from": "c1.tags", "to": "tr.tags"},
        {"from": "bline.piece_start", "to": "tr.t1"},
        {"from": "bline.piece_end", "to": "tr.t2"},
        {"from": "tr.tags", "to": "bline.tags"},
        {"from": "bline.units", "to": "el.units"},
        {"from": "syl.units", "to": "rep.units"},
        {"from": "rep.units", "to": "bunit.units"},
        {"from": "sh.drawing", "to": "bunit.drawing"},
        {"from": "c2.tags", "to": "bunit.tags"},
        {"from": "et.tags", "to": "eu.tags"},
        {"from": "bunit.units", "to": "eu.units"}]}"##,
        false,
    );

    check(
        "build-move-pieces-path-and-timing",
        r##"{"format": 1, "seed": 17, "nodes": [
        {"id": "ln", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 7}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [120, 220]}},
        {"id": "col", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#33EE66"}},
        {"id": "a1", "type": "tags.tag", "fields": {"tag": "1a", "alpha": 48}},
        {"id": "mv_len", "type": "tags.move", "fields": {
            "mode": "pieces", "path": "120, 220, 140, 220, 260, 220",
            "timing": "by_length", "timed": true, "t1": 150, "t2": 1150}},
        {"id": "txt", "type": "values.text", "fields": {"value": "AB"}},
        {"id": "b1", "type": "output.build", "fields": {"per": "line"}},
        {"id": "e1", "type": "output.emit", "fields": {"order": 0}},
        {"id": "mv_even", "type": "tags.move", "fields": {
            "mode": "pieces", "path": "0, 0, 20, 0, 120, 40",
            "relative": true, "rotation": 30, "scale": 1.25,
            "timing": "even", "timed": true, "t1": 100, "t2": 900}},
        {"id": "sh", "type": "drawings.shape", "fields": {"shape": "m 4 8 l 24 8 24 28 4 28", "scale": 1}},
        {"id": "b2", "type": "output.build", "fields": {"per": "line"}},
        {"id": "e2", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "ln.units", "to": "rep.units"},
        {"from": "rep.units", "to": "b1.units"},
        {"from": "col.tags", "to": "a1.before"},
        {"from": "a1.tags", "to": "mv_len.before"},
        {"from": "mv_len.tags", "to": "b1.tags"},
        {"from": "txt.value", "to": "b1.text"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "e1.tags"},
        {"from": "b1.units", "to": "e1.units"},
        {"from": "ln.units", "to": "b2.units"},
        {"from": "mv_even.tags", "to": "b2.tags"},
        {"from": "sh.drawing", "to": "b2.drawing"},
        {"from": "pos.tags", "to": "e2.tags"},
        {"from": "b2.units", "to": "e2.units"}]}"##,
        false,
    );

    check(
        "build-move-pieces-lua-path-expression",
        r#"{"format": 1, "seed": 23, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 5}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [300, 180]}},
        {"id": "mv", "type": "tags.move", "fields": {
            "mode": "pieces",
            "path_expression": "u.x + t * (u.width + 20) + index * 3, u.y - math.sin(t * math.pi) * (count * 2)",
            "timing": "by_length",
            "timed": true, "t1": 50, "t2": 450}},
        {"id": "build", "type": "output.build", "fields": {"per": "line"}},
        {"id": "emit", "type": "output.emit", "fields": {"order": 0}}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "emit.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#,
        true,
    );

    check(
        "build-random-scopes-seed-and-particles",
        r#"{"format": 1, "seed": 42, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "cnt", "type": "math.calculate", "fields": {"op": "clamp", "b": 1, "c": 3}},
        {"id": "pt", "type": "units.particles", "fields": {"count": 2, "area": "ellipse", "width": 60, "height": 30, "scope": "element", "seed": 5}},
        {"id": "rg", "type": "math.random", "fields": {"min": 10, "max": 80, "step": 2, "scope": "graph", "seed": 3}},
        {"id": "rl", "type": "math.random", "fields": {"min": -20, "max": 20, "step": 1, "scope": "line", "seed": -4}},
        {"id": "ru", "type": "math.random", "fields": {"min": 50, "max": 150, "step": 5, "scope": "unit", "seed": 9}},
        {"id": "re", "type": "math.random", "fields": {"min": 0, "max": 200, "step": 1, "scope": "element", "seed": 17}},
        {"id": "tags", "type": "tags.tags", "fields": {"tags": [
            {"tag": "fs", "value": 40, "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "fscx", "value": 100, "input": true},
            {"tag": "alpha", "value": 0, "input": true}]}},
        {"id": "bline", "type": "output.build", "fields": {"per": "line", "scope": "line", "seed": 13}},
        {"id": "el", "type": "output.emit", "fields": {"order": 0}},
        {"id": "bunit", "type": "output.build", "fields": {"per": "unit", "scope": "line", "seed": -7}},
        {"id": "eu", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "pt.units"},
        {"from": "info.i", "to": "cnt.a"},
        {"from": "cnt.result", "to": "pt.count"},
        {"from": "pt.units", "to": "bline.units"},
        {"from": "rg.value", "to": "tags.fs"},
        {"from": "rl.value", "to": "tags.frz"},
        {"from": "ru.value", "to": "tags.fscx"},
        {"from": "re.value", "to": "tags.alpha"},
        {"from": "tags.tags", "to": "bline.tags"},
        {"from": "bline.units", "to": "el.units"},
        {"from": "pt.units", "to": "bunit.units"},
        {"from": "tags.tags", "to": "bunit.tags"},
        {"from": "bunit.units", "to": "eu.units"}]}"#,
        false,
    );

    check(
        "build-char-furi-highlights-inline-fx-retime",
        r#"{"format": 1, "seed": 99, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "skip_blank": true}},
        {"id": "bc", "type": "output.build", "fields": {"per": "line"}},
        {"id": "ret", "type": "time.retime", "fields": {"mode": "line", "start_offset": -50, "end_offset": 100}},
        {"id": "ec", "type": "output.emit", "fields": {"order": 0}},
        {"id": "fu", "type": "units.for_each", "fields": {"unit": "furi", "skip_blank": true}},
        {"id": "bf", "type": "output.build", "fields": {"per": "line"}},
        {"id": "ef", "type": "output.emit", "fields": {"order": 1}},
        {"id": "sy", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "hl", "type": "units.highlights", "fields": {"skip_blank": true}},
        {"id": "bh", "type": "output.build", "fields": {"per": "line"}},
        {"id": "eh", "type": "output.emit", "fields": {"order": 2}},
        {"id": "fx", "type": "units.inline_fx", "fields": {"fx": "lead"}},
        {"id": "bfx", "type": "output.build", "fields": {"per": "line"}},
        {"id": "cmp", "type": "math.compare", "fields": {"op": "greater", "b": 0}},
        {"id": "info", "type": "units.info"},
        {"id": "efx", "type": "output.emit", "fields": {"order": 3}}],
      "wires": [
        {"from": "ch.units", "to": "bc.units"},
        {"from": "bc.units", "to": "ec.units"},
        {"from": "ret.start", "to": "ec.start"},
        {"from": "ret.end", "to": "ec.end"},
        {"from": "fu.units", "to": "bf.units"},
        {"from": "bf.units", "to": "ef.units"},
        {"from": "sy.units", "to": "hl.units"},
        {"from": "hl.units", "to": "bh.units"},
        {"from": "bh.units", "to": "eh.units"},
        {"from": "sy.units", "to": "fx.units"},
        {"from": "fx.units", "to": "bfx.units"},
        {"from": "info.duration", "to": "cmp.a"},
        {"from": "cmp.result", "to": "efx.when"},
        {"from": "bfx.units", "to": "efx.units"}]}"#,
        false,
    );

    check(
        "build-multi-emit-per-unit-untimed-move-and-layer",
        r##"{"format": 1, "seed": 31, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 7}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [80, 140]}},
        {"id": "mv", "type": "tags.move", "fields": {
            "mode": "pieces", "path": "80, 140, 180, 140", "timing": "by_length", "timed": false}},
        {"id": "bu0", "type": "output.build", "fields": {"per": "unit"}},
        {"id": "eu0", "type": "output.emit", "fields": {"order": 0, "layer": 0}},
        {"id": "info", "type": "units.info"},
        {"id": "lay", "type": "math.calculate", "fields": {"op": "add", "b": 1}},
        {"id": "c1", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#FFEE33"}},
        {"id": "bu1", "type": "output.build", "fields": {"per": "unit"}},
        {"id": "eu1", "type": "output.emit", "fields": {"order": 1}},
        {"id": "bl", "type": "output.build", "fields": {"per": "line"}},
        {"id": "el", "type": "output.emit", "fields": {"order": 2, "layer": 3}}],
      "wires": [
        {"from": "syl.units", "to": "bu0.units"},
        {"from": "mv.tags", "to": "bu0.tags"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "eu0.tags"},
        {"from": "bu0.units", "to": "eu0.units"},
        {"from": "syl.units", "to": "bu1.units"},
        {"from": "c1.tags", "to": "bu1.tags"},
        {"from": "info.i", "to": "lay.a"},
        {"from": "lay.result", "to": "eu1.layer"},
        {"from": "bu1.units", "to": "eu1.units"},
        {"from": "syl.units", "to": "bl.units"},
        {"from": "bl.units", "to": "el.units"}]}"##,
        false,
    );
}
