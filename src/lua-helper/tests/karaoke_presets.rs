mod karaoke_support;

use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreset, KaraokePresetLine, LuaScriptHost, RunOutcome,
    ScriptHostEvent, ScriptHostState, apply_macro_result, read_karaoke_preset, snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection};
use hikari_node_effects::{
    NodeEffectOptions, TemplateFormat, document_graphs, export_template_lines, graph_text,
    parse_graph, run_document_graph,
};
use karaoke_support::{
    FakeMeasure, corpus_dir, encode_ass_text, fake_measure_reply, helper_path, include_dir,
    line_text, load_ass_text, preset_fixtures_dir, presets_dir, without_karaoke_marks,
};
use serde_json::Value as JsonValue;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ALL: &str = "Apply karaoke template";
const SELECTED: &str = "Apply karaoke template to selected lines";

fn pristine_script() -> String {
    corpus_dir()
        .join("kara-templater-aegisub-3.2.2.lua")
        .to_string_lossy()
        .into_owned()
}

fn karaok_dir() -> PathBuf {
    corpus_dir().join("karaok")
}

fn upstream_karaok() -> String {
    karaok_dir()
        .join("kara-templater-karaok.lua")
        .to_string_lossy()
        .into_owned()
}

struct PresetEntry {
    file: String,
    preset: KaraokePreset,
}

fn all_presets() -> Vec<PresetEntry> {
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
        .map(|file| {
            let bytes = std::fs::read(presets_dir().join(&file)).expect("read preset");
            let preset = read_karaoke_preset(&bytes)
                .unwrap_or_else(|| panic!("preset {file} failed to parse"));
            PresetEntry { file, preset }
        })
        .collect()
}

fn filtered_presets(kara_ok: bool) -> Vec<PresetEntry> {
    all_presets()
        .into_iter()
        .filter(|p| p.preset.kara_ok == kara_ok)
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

fn fixture_for(preset: &KaraokePreset) -> &'static str {
    if preset.kara_ok {
        "fixture-karaok.ass"
    } else {
        "fixture.ass"
    }
}

fn golden_of(preset_file: &str, suffix: &str) -> String {
    let stem = preset_file.strip_suffix(".ass").unwrap_or(preset_file);
    let path = preset_fixtures_dir().join(format!("{stem}{suffix}"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read golden {}: {e}", path.display()))
}

struct RunOutput {
    log: String,
    report: JsonValue,
}

fn apply_script(session: &mut DocumentSession, script: &str, macro_name: &str) -> RunOutput {
    let includes = if script == upstream_karaok() {
        format!(
            "{}\n{}",
            include_dir(),
            karaok_dir().join("include").display()
        )
    } else {
        include_dir()
    };
    let host = LuaScriptHost::new(helper_path(), script, includes, 3);
    host.set_service_handler(Some(Arc::new(|r, reply| {
        reply(fake_measure_reply(&r));
    })));
    let log = Arc::new(Mutex::new(String::new()));
    let log_ref = log.clone();
    host.set_listener(Arc::new(move |ev| {
        if let ScriptHostEvent::Logged { text, .. } = ev {
            log_ref.lock().unwrap().push_str(&text);
        }
    }));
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
        .position(|m| m.name == macro_name)
        .unwrap_or_else(|| panic!("no macro {macro_name} in {script}")) as i32;
    let snapshot = snapshot_for_macro(session).expect("snapshot");
    assert!(host.run(index, &snapshot, false));
    let (outcome, msg) = host
        .wait_finished(Duration::from_secs(50))
        .expect("finished");
    let log_text = log.lock().unwrap().clone();
    assert_eq!(outcome, RunOutcome::Ok, "{script}: {msg}\n{log_text}");
    let res = host.last_result().expect("last result");
    let report = if res.report.is_empty() {
        JsonValue::Null
    } else {
        serde_json::from_str(&res.report).unwrap_or(JsonValue::Null)
    };
    apply_macro_result(session, &snapshot, &res, macro_name, "").expect("apply");
    RunOutput {
        log: log_text,
        report,
    }
}

fn templated(ass_text: &str, script: &str, macro_name: &str) -> String {
    let mut session = DocumentSession::new(load_ass_text(ass_text), false);
    apply_script(&mut session, script, macro_name);
    encode_ass_text(&without_karaoke_marks(session.document()))
}

#[test]
fn karaoke_presets_ten_presets_read_with_titles_and_descriptions() {
    let all = all_presets();
    assert!(all.len() >= 10);
    let mut titles = BTreeSet::new();
    for entry in all {
        assert!(
            titles.insert(entry.preset.title.clone()),
            "duplicate title {} in {}",
            entry.preset.title,
            entry.file
        );
        assert!(!entry.preset.description.is_empty(), "{}", entry.file);
        assert!(!entry.preset.lines.is_empty(), "{}", entry.file);
    }
}

#[test]
fn karaoke_presets_only_template_and_code_comments_make_a_preset() {
    let head = "[Script Info]\nTitle: T\nDescription: D\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    let read = |events: &str| read_karaoke_preset(format!("{head}{events}").as_bytes());
    let ok = read(
        "Comment: 1,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\b1}\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code once,x = 1\n",
    )
    .expect("valid preset");
    assert_eq!(ok.lines.len(), 2);
    assert_eq!(ok.lines[0].layer, 1);
    assert_eq!(ok.lines[0].effect, "template syl");
    assert_eq!(ok.lines[0].text, "{\\b1}");
    assert_eq!(ok.lines[1].effect, "code once");
    assert_eq!(ok.title, "T");
    assert_eq!(ok.description, "D");
    assert!(read("").is_none());
    assert!(
        read("Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\b1}\n").is_none()
    );
    assert!(read("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,karaoke,{\\k10}a\n").is_none());
    assert!(
        read("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,templates syl,{\\b1}\n").is_none()
    );
    assert!(
        read_karaoke_preset(
            b"[Script Info]\nTitle: T\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,x\n"
        )
        .is_none()
    );
}

#[test]
fn karaoke_presets_each_stock_preset_generates_its_golden() {
    let pristine = pristine_script();
    for entry in filtered_presets(false) {
        let input = fixture_with(&entry.preset, "fixture.ass");
        let reference = templated(&input, &pristine, ALL);
        assert!(!reference.is_empty(), "{}", entry.file);
        assert_eq!(
            reference,
            golden_of(&entry.file, ".out.ass"),
            "pristine 3.2.2 mismatch on {}",
            entry.file
        );

        let mut session = DocumentSession::new(load_ass_text(&input), false);
        let out = apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, ALL);
        assert_eq!(
            encode_ass_text(&without_karaoke_marks(session.document())),
            reference,
            "{}",
            entry.file
        );
        assert_eq!(
            out.report.get("problems").and_then(JsonValue::as_i64),
            Some(0),
            "{}: {}",
            entry.file,
            out.log
        );
        let mut generated = 0i64;
        for l in session.document().lines() {
            if l.comment || l.effect != b"fx" {
                continue;
            }
            generated += 1;
            assert_eq!(l.style, b"Romaji");
            assert!(!l.text.contains(&b'$'));
            assert!(!l.text.contains(&b'!'));
        }
        assert!(generated > 0);
        assert_eq!(
            out.report.get("generated").and_then(JsonValue::as_i64),
            Some(generated)
        );
    }
}

#[test]
fn karaoke_presets_regenerating_one_line_changes_nothing() {
    for entry in all_presets() {
        let input = fixture_with(&entry.preset, fixture_for(&entry.preset));
        let mut session = DocumentSession::new(load_ass_text(&input), false);
        apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, ALL);
        let whole = encode_ass_text(&without_karaoke_marks(session.document()));
        let karaoke: Vec<_> = session
            .document()
            .lines()
            .filter(|l| l.effect == b"karaoke" && l.style == b"Romaji")
            .map(|l| l.id)
            .collect();
        assert_eq!(
            karaoke.len(),
            if entry.preset.kara_ok { 4 } else { 3 },
            "{}",
            entry.file
        );
        for id in karaoke {
            session.set_selection(Selection {
                active: Some(id),
                selected: [id].into_iter().collect(),
                ..Selection::default()
            });
            let out = apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED);
            assert_eq!(
                out.report.get("problems").and_then(JsonValue::as_i64),
                Some(0),
                "{}",
                entry.file
            );
            assert_eq!(
                encode_ass_text(&without_karaoke_marks(session.document())),
                whole,
                "{}",
                entry.file
            );
        }
    }
}

fn generated_lines(file: &str) -> Vec<String> {
    file.lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| l.starts_with("Dialogue: ") && l.contains(",fx,"))
        .map(str::to_owned)
        .collect()
}

struct TextureCase {
    label: &'static str,
    unit: &'static str,
    texture: &'static str,
    levels: &'static str,
    fill: &'static str,
    extra_nodes: &'static str,
    extra_wires: &'static str,
}

fn texture_case_graph(c: &TextureCase) -> String {
    let fill = if c.fill.is_empty() {
        String::new()
    } else {
        format!(
            r#",
    {{"id": "fill", "type": "output.emit", "fields": {{"order": 1}}}},
    {{"id": "an", "type": "tags.tag", "fields": {{"tag": "raw", "text": "{}"}}}},
    {{"id": "c", "type": "tags.tag", "fields": {{"tag": "1c"}}}}"#,
            c.fill
        )
    };
    let fill_wires = if c.fill.is_empty() {
        ""
    } else {
        r#",
    {"from": "an.tags", "to": "c.before"}, {"from": "lv.colour", "to": "c.colour"},
    {"from": "lv.units", "to": "fill.units"}, {"from": "c.tags", "to": "fill.tags"},
    {"from": "lv.drawing", "to": "fill.drawing"}"#
    };
    format!(
        r##"{{"format": 1, "seed": 7, "nodes": [
    {{"id": "units", "type": "units.for_each", "fields": {{"unit": "{}", "skip_blank": {}}}}},
    {{"id": "tex", {}}},
    {{"id": "lv", "type": "units.texture_levels", "fields": {}}},
    {{"id": "clipped", "type": "tags.tag", "fields": {{"tag": "1c"}}}},
    {{"id": "text", "type": "output.emit", "fields": {{"order": 2}}}}{fill}{}],
  "wires": [
    {{"from": "units.units", "to": "lv.units"}}, {{"from": "tex.texture", "to": "lv.texture"}},
    {{"from": "lv.clip", "to": "clipped.before"}}, {{"from": "lv.colour", "to": "clipped.colour"}},
    {{"from": "lv.units", "to": "text.units"}}, {{"from": "clipped.tags", "to": "text.tags"}}{fill_wires}{}]}}"##,
        c.unit,
        c.unit != "line",
        c.texture,
        c.levels,
        c.extra_nodes,
        c.extra_wires
    )
}

const TEXTURE_CASES: &[TextureCase] = &[
    TextureCase {
        label: "gradient noise, line region, smooth, stacked",
        unit: "syl",
        texture: r#""type": "textures.noise", "fields": {"size": 60, "seed": 3}"#,
        levels: r##"{"levels": 3, "padding": 4, "cell": 6, "colours": ["#FF0000", "#00FF00", "#0000FF"]}"##,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "value noise in unit space, unit region, blocky, banded",
        unit: "syl",
        texture: r#""type": "textures.noise", "fields": {"kind": "value", "octaves": 1, "size": 40, "space": "unit", "scope": "unit"}"#,
        levels: r#"{"levels": 3, "region": "unit", "layers": "banded", "mode": "blocky", "cell": 6}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "stripes at an angle, line region, banded",
        unit: "syl",
        texture: r#""type": "textures.pattern", "fields": {"shape": "stripes", "size": 24, "angle": 30}"#,
        levels: r#"{"levels": 2, "layers": "banded", "padding": 2}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "rings, unit region, stacked, scale 3",
        unit: "syl",
        texture: r#""type": "textures.pattern", "fields": {"shape": "rings", "size": 30, "from": [640, 80]}"#,
        levels: r#"{"levels": 3, "region": "unit", "padding": 2, "scale": 3}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "noise inside each syllable's shrunk box, leaving out the narrow ones",
        unit: "syl",
        texture: r#""type": "textures.noise", "fields": {"size": 30, "scope": "unit"}"#,
        levels: r#"{"levels": 3, "region": "unit", "padding": -20, "cell": 4}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "radial, line region, banded",
        unit: "syl",
        texture: r#""type": "textures.pattern", "fields": {"shape": "radial", "from": [640, 60], "to": [900, 60]}"#,
        levels: r#"{"levels": 4, "layers": "banded", "padding": 4}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "checkers over the frame, blocky",
        unit: "line",
        texture: r#""type": "textures.pattern", "fields": {"shape": "checkers", "size": 90, "angle": 10}"#,
        levels: r#"{"levels": 2, "region": "frame", "mode": "blocky", "cell": 24}"#,
        fill: "",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "linear gradient behind each character",
        unit: "char",
        texture: r#""type": "textures.pattern", "fields": {"shape": "linear", "from": [300, 0], "to": [1000, 0]}"#,
        levels: r#"{"levels": 3, "cell": 8, "tolerance": 0.5}"#,
        fill: "",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "a scrolling drawing with a constant offset",
        unit: "syl",
        texture: r#""type": "textures.noise", "fields": {"size": 50, "octaves": 2, "offset": [13, -7]}"#,
        levels: r#"{"levels": 2, "region": "unit", "padding": 6, "cell": 5}"#,
        fill: r"\\an7\\move(0,0,40,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "evolving noise with each unit's start",
        unit: "syl",
        texture: r#""type": "textures.noise", "fields": {"size": 45, "period": 400, "scope": "line"}"#,
        levels: r#"{"levels": 3, "region": "unit", "padding": 3, "cell": 5}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: r#",
    {"id": "info", "type": "units.info"}"#,
        extra_wires: r#",
    {"from": "info.start", "to": "tex.time"}"#,
    },
    TextureCase {
        label: "stripes sized by a sampled noise",
        unit: "syl",
        texture: r#""type": "textures.pattern", "fields": {"shape": "stripes", "size": 16, "angle": -45, "ratio": 0.3}"#,
        levels: r#"{"levels": 2, "region": "unit"}"#,
        fill: "",
        extra_nodes: r#",
    {"id": "info", "type": "units.info"},
    {"id": "noise", "type": "textures.noise", "fields": {"size": 200, "scope": "unit"}},
    {"id": "at", "type": "values.point"},
    {"id": "s", "type": "textures.sample"},
    {"id": "wide", "type": "tags.tag", "fields": {"tag": "fscx"}},
    {"id": "sampled", "type": "output.emit", "fields": {"order": 3}}"#,
        extra_wires: r#",
    {"from": "info.left", "to": "at.x"}, {"from": "info.top", "to": "at.y"},
    {"from": "noise.texture", "to": "s.texture"}, {"from": "at.point", "to": "s.point"},
    {"from": "s.value", "to": "wide.value"}, {"from": "lv.clip", "to": "wide.before"},
    {"from": "lv.units", "to": "sampled.units"}, {"from": "wide.tags", "to": "sampled.tags"}"#,
    },
    TextureCase {
        label: "a whole Line clipped by noise",
        unit: "line",
        texture: r#""type": "textures.noise", "fields": {"size": 80}"#,
        levels: r#"{"levels": 2, "cell": 6}"#,
        fill: "",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "furigana in their own boxes",
        unit: "furi",
        texture: r#""type": "textures.noise", "fields": {"size": 20, "scope": "unit"}"#,
        levels: r#"{"levels": 2, "region": "unit", "cell": 3}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "cell distance, line region, smooth, stacked",
        unit: "syl",
        texture: r#""type": "textures.cells", "fields": {"size": 50, "seed": 2}"#,
        levels: r##"{"levels": 3, "padding": 4, "cell": 6, "colours": ["#FF0000", "#00FF00", "#0000FF"]}"##,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "cell edges in unit space, unit region, blocky, banded",
        unit: "syl",
        texture: r#""type": "textures.cells", "fields": {"output": "edge", "size": 40, "jitter": 0.7, "space": "unit", "scope": "unit"}"#,
        levels: r#"{"levels": 3, "region": "unit", "layers": "banded", "mode": "blocky", "cell": 6}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "a cell mosaic over the frame",
        unit: "line",
        texture: r#""type": "textures.cells", "fields": {"output": "cell", "size": 120, "offset": [7, 3]}"#,
        levels: r#"{"levels": 4, "region": "frame", "cell": 16}"#,
        fill: "",
        extra_nodes: "",
        extra_wires: "",
    },
    TextureCase {
        label: "noise mixed into stripes by an amount, line region, banded",
        unit: "syl",
        texture: r#""type": "textures.mix", "fields": {"amount": 0.3}"#,
        levels: r#"{"levels": 3, "layers": "banded", "padding": 2, "cell": 5}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: r#",
    {"id": "ta", "type": "textures.noise", "fields": {"size": 60, "seed": 3}},
    {"id": "tb", "type": "textures.pattern", "fields": {"shape": "stripes", "size": 24, "angle": 30}}"#,
        extra_wires: r#",
    {"from": "ta.texture", "to": "tex.a"}, {"from": "tb.texture", "to": "tex.b"}"#,
    },
    TextureCase {
        label: "the larger of noise and rings, each unit's own box",
        unit: "syl",
        texture: r#""type": "textures.mix", "fields": {"op": "maximum"}"#,
        levels: r#"{"levels": 2, "region": "unit", "padding": 3, "cell": 4}"#,
        fill: "",
        extra_nodes: r#",
    {"id": "ta", "type": "textures.noise", "fields": {"size": 30, "scope": "unit"}},
    {"id": "tb", "type": "textures.pattern", "fields": {"shape": "rings", "size": 30, "from": [640, 80]}}"#,
        extra_wires: r#",
    {"from": "ta.texture", "to": "tex.a"}, {"from": "tb.texture", "to": "tex.b"}"#,
    },
    TextureCase {
        label: "inverted cell edges, adjusted",
        unit: "syl",
        texture: r#""type": "textures.adjust", "fields": {"low": 0.1, "high": 0.6, "invert": true}"#,
        levels: r#"{"levels": 3, "padding": 4, "cell": 6}"#,
        fill: r"\\an7\\pos(0,0)",
        extra_nodes: r#",
    {"id": "ta", "type": "textures.cells", "fields": {"output": "edge", "size": 45}}"#,
        extra_wires: r#",
    {"from": "ta.texture", "to": "tex.texture"}"#,
    },
];

const TEXTURE_GRAPHS: &[(&str, &str)] = &[
    (
        "each highlight clipped by the line's noise",
        r##"{"format": 1, "seed": 7, "nodes": [
    {"id": "units", "type": "units.for_each", "fields": {"unit": "syl"}},
    {"id": "hl", "type": "units.highlights"},
    {"id": "tex", "type": "textures.noise", "fields": {"size": 70, "scope": "element"}},
    {"id": "lv", "type": "units.texture_levels", "fields": {"levels": 2, "cell": 6, "colours": ["#102030", "#F0E0D0"]}},
    {"id": "clipped", "type": "tags.tag", "fields": {"tag": "1c"}},
    {"id": "text", "type": "output.emit"}],
  "wires": [
    {"from": "units.units", "to": "hl.units"}, {"from": "hl.units", "to": "lv.units"},
    {"from": "tex.texture", "to": "lv.texture"}, {"from": "lv.clip", "to": "clipped.before"},
    {"from": "lv.colour", "to": "clipped.colour"}, {"from": "lv.units", "to": "text.units"},
    {"from": "clipped.tags", "to": "text.tags"}]}"##,
    ),
    (
        "a Build of each unit's level drawings",
        r##"{"format": 1, "seed": 7, "nodes": [
    {"id": "units", "type": "units.for_each", "fields": {"unit": "syl"}},
    {"id": "tex", "type": "textures.noise", "fields": {"size": 40, "scope": "element"}},
    {"id": "lv", "type": "units.texture_levels", "fields": {"levels": 3, "region": "unit", "padding": 2, "cell": 5}},
    {"id": "c", "type": "tags.tag", "fields": {"tag": "1c"}},
    {"id": "b", "type": "output.build", "fields": {"per": "unit"}},
    {"id": "e", "type": "output.emit"}],
  "wires": [
    {"from": "units.units", "to": "lv.units"}, {"from": "tex.texture", "to": "lv.texture"},
    {"from": "lv.units", "to": "b.units"}, {"from": "lv.drawing", "to": "b.drawing"},
    {"from": "lv.colour", "to": "c.colour"}, {"from": "c.tags", "to": "b.tags"},
    {"from": "b.units", "to": "e.units"}]}"##,
    ),
    (
        "a Build of each Line's text clipped by level",
        r##"{"format": 1, "seed": 7, "nodes": [
    {"id": "units", "type": "units.for_each", "fields": {"unit": "syl"}},
    {"id": "tex", "type": "textures.pattern", "fields": {"shape": "stripes", "size": 20, "angle": 60}},
    {"id": "lv", "type": "units.texture_levels", "fields": {"levels": 2, "layers": "banded"}},
    {"id": "clipped", "type": "tags.tag", "fields": {"tag": "1c"}},
    {"id": "b", "type": "output.build", "fields": {"per": "line"}},
    {"id": "e", "type": "output.emit"}],
  "wires": [
    {"from": "units.units", "to": "lv.units"}, {"from": "tex.texture", "to": "lv.texture"},
    {"from": "lv.units", "to": "b.units"}, {"from": "lv.clip", "to": "clipped.before"},
    {"from": "lv.colour", "to": "clipped.colour"}, {"from": "clipped.tags", "to": "b.tags"},
    {"from": "b.units", "to": "e.units"}]}"##,
    ),
    (
        "a traced mix filling and clipping each syllable",
        r##"{"format": 1, "seed": 7, "nodes": [
    {"id": "units", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
    {"id": "ta", "type": "textures.noise", "fields": {"size": 40, "scope": "unit"}},
    {"id": "tb", "type": "textures.cells", "fields": {"output": "edge", "size": 35}},
    {"id": "tex", "type": "textures.mix", "fields": {"op": "add"}},
    {"id": "tr", "type": "drawings.trace", "fields": {"threshold": 0.6, "region": "unit", "padding": 3, "cell": 5}},
    {"id": "an", "type": "tags.tag", "fields": {"tag": "raw", "text": "\\an7\\pos(0,0)"}},
    {"id": "clip", "type": "tags.tag", "fields": {"tag": "clip"}},
    {"id": "fill", "type": "output.emit", "fields": {"order": 1}},
    {"id": "text", "type": "output.emit", "fields": {"order": 2}}],
  "wires": [
    {"from": "ta.texture", "to": "tex.a"}, {"from": "tb.texture", "to": "tex.b"},
    {"from": "units.units", "to": "tr.units"}, {"from": "tex.texture", "to": "tr.texture"},
    {"from": "units.units", "to": "fill.units"}, {"from": "an.tags", "to": "fill.tags"},
    {"from": "tr.drawing", "to": "fill.drawing"}, {"from": "tr.drawing", "to": "clip.drawing"},
    {"from": "units.units", "to": "text.units"}, {"from": "clip.tags", "to": "text.tags"}]}"##,
    ),
    (
        "stripes traced over each Line's box, blocky, at a sampled threshold",
        r##"{"format": 1, "seed": 7, "nodes": [
    {"id": "units", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
    {"id": "info", "type": "units.info"},
    {"id": "noise", "type": "textures.noise", "fields": {"size": 200, "scope": "unit"}},
    {"id": "at", "type": "values.point"},
    {"id": "s", "type": "textures.sample"},
    {"id": "tex", "type": "textures.pattern", "fields": {"shape": "stripes", "size": 18, "angle": 20}},
    {"id": "tr", "type": "drawings.trace", "fields": {"mode": "blocky", "padding": 2, "cell": 6, "scale": 2}},
    {"id": "clip", "type": "tags.tag", "fields": {"tag": "iclip"}},
    {"id": "text", "type": "output.emit"}],
  "wires": [
    {"from": "info.left", "to": "at.x"}, {"from": "info.top", "to": "at.y"},
    {"from": "noise.texture", "to": "s.texture"}, {"from": "at.point", "to": "s.point"},
    {"from": "s.value", "to": "tr.threshold"},
    {"from": "units.units", "to": "tr.units"}, {"from": "tex.texture", "to": "tr.texture"},
    {"from": "tr.drawing", "to": "clip.drawing"},
    {"from": "units.units", "to": "text.units"}, {"from": "clip.tags", "to": "text.tags"}]}"##,
    ),
    (
        "a Build of each unit's traced cells",
        r##"{"format": 1, "seed": 7, "nodes": [
    {"id": "units", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
    {"id": "tex", "type": "textures.cells", "fields": {"size": 25, "scope": "element"}},
    {"id": "tr", "type": "drawings.trace", "fields": {"threshold": 0.3, "region": "unit", "padding": 2, "cell": 4}},
    {"id": "b", "type": "output.build", "fields": {"per": "unit"}},
    {"id": "e", "type": "output.emit"}],
  "wires": [
    {"from": "units.units", "to": "tr.units"}, {"from": "tex.texture", "to": "tr.texture"},
    {"from": "units.units", "to": "b.units"}, {"from": "tr.drawing", "to": "b.drawing"},
    {"from": "b.units", "to": "e.units"}]}"##,
    ),
];

#[test]
fn texture_exports_give_the_engine_lines_through_every_templater() {
    let stock_extra = "Dialogue: 0,0:00:13.00,0:00:16.00,Romaji,,0,0,0,,{\\k40}夜|よ{\\k40}空|ぞら{\\k30}に{\\k0} {\\k50}星|ほし{\\k40}を\n\
                       Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\\k33}ha{\\k17}#{\\k29}na\n\
                       Dialogue: 0,0:00:20.00,0:00:22.00,Romaji,,0,0,0,,{\\k25}a{\\k25}ri{\\k40}ga{\\k30}to\n";
    let karaok_extra = "Dialogue: 0,0:00:17.00,0:00:19.00,Romaji,,0,0,0,,{\\k33}ha{\\k17}#{\\k29}na\n\
                        Dialogue: 0,0:00:20.00,0:00:22.00,Romaji,,0,0,0,,{\\k25}a{\\k25}ri{\\k40}ga{\\k30}to\n";
    let graphs = TEXTURE_CASES
        .iter()
        .map(|c| (c.label, texture_case_graph(c)))
        .chain(TEXTURE_GRAPHS.iter().map(|&(l, g)| (l, g.to_owned())));
    exports_give_the_engine_lines(graphs, stock_extra, karaok_extra);
}

#[test]
fn character_build_exports_keep_ass_escapes_whole() {
    let graph = r#"{"format": 1, "nodes": [
    {"id": "units", "type": "units.for_each", "fields": {"unit": "char", "skip_blank": true}},
    {"id": "info", "type": "units.info"},
    {"id": "left", "type": "tags.tag", "fields": {"tag": "fscx"}},
    {"id": "b", "type": "output.build", "fields": {"per": "line"}},
    {"id": "e", "type": "output.emit"}],
  "wires": [
    {"from": "units.units", "to": "b.units"}, {"from": "info.left", "to": "left.value"},
    {"from": "left.tags", "to": "b.tags"}, {"from": "b.units", "to": "e.units"}]}"#;
    let extra =
        "Dialogue: 0,0:00:20.00,0:00:22.00,Romaji,,0,0,0,,{\\k25}a\\Nri{\\k25}ga\\hto{\\k40}\\n\n";
    exports_give_the_engine_lines([("characters", graph.to_owned())], extra, extra);
}

fn exports_give_the_engine_lines(
    graphs: impl IntoIterator<Item = (&'static str, String)>,
    stock_extra: &str,
    karaok_extra: &str,
) {
    let pristine = pristine_script();
    for (case, json) in graphs {
        let graph = parse_graph(&json).unwrap_or_else(|e| panic!("{case}: {}", e.message));
        for kara_ok in [false, true] {
            let label = format!("{case} ({})", if kara_ok { "karaOK" } else { "stock" });
            let (fixture, extra) = if kara_ok {
                ("fixture-karaok.ass", karaok_extra)
            } else {
                ("fixture.ass", stock_extra)
            };
            let format = if kara_ok {
                TemplateFormat::KaraOK
            } else {
                TemplateFormat::Stock
            };
            let exported = export_template_lines(&graph, "tx", format, false)
                .unwrap_or_else(|p| panic!("{label}: {p:?}"));

            let graph_line = KaraokePreset {
                lines: vec![KaraokePresetLine {
                    layer: 0,
                    effect: "graph tx".to_owned(),
                    text: graph_text(&graph),
                }],
                ..KaraokePreset::default()
            };
            let doc = load_ass_text(&(fixture_with(&graph_line, fixture) + extra));
            let run = run_document_graph(
                &doc,
                document_graphs(&doc)[0].line,
                NodeEffectOptions {
                    measure: Some(&FakeMeasure),
                    ..NodeEffectOptions::default()
                },
            )
            .expect("graph line");
            assert!(run.problems.is_empty(), "{label}: {:?}", run.problems);
            let engine: Vec<String> = run
                .lines
                .iter()
                .map(|l| line_text(l).replacen(",fx tx,", ",fx,", 1))
                .collect();
            assert!(!engine.is_empty(), "{label}");

            let round = KaraokePreset {
                lines: exported
                    .iter()
                    .map(|l| KaraokePresetLine {
                        layer: i64::from(l.layer),
                        effect: l.effect.clone(),
                        text: l.text.clone(),
                    })
                    .collect(),
                ..KaraokePreset::default()
            };
            let input = fixture_with(&round, fixture) + extra;
            if !kara_ok {
                assert_eq!(
                    generated_lines(&templated(&input, &pristine, ALL)),
                    engine,
                    "{label}: pristine 3.2.2"
                );
            }
            assert_eq!(
                generated_lines(&templated(&input, BUILTIN_KARAOKE_TEMPLATER, ALL)),
                engine,
                "{label}: built-in"
            );
        }
    }
}
