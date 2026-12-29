use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use hikari_ass::{ass_line_text, load_ass};
use hikari_document::SubtitleDocument;
use hikari_node_effects::{
    NodeEffectOptions, NodeEffectProblem, NodeEffectRun, NodeValueTrace, document_graphs,
    graph_text, node_graph_presets, parse_graph, run_document_graph, validate_graph,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::LineFields;

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let chars = text.chars().count() as f64;
        Some(TextExtents {
            width: chars * style.font_size * 0.55 * style.scale_x / 100.0,
            height: style.font_size * style.scale_y / 100.0,
            descent: style.font_size * 0.21,
            ext_lead: 0.0,
        })
    }
}

static MEASURE: FixedMeasure = FixedMeasure;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn document_with(graph_json: &str) -> SubtitleDocument {
    let graph = parse_graph(graph_json).unwrap_or_else(|e| panic!("{}: {}", e.node, e.message));
    let mut text =
        fs::read_to_string(repo().join("tests/backends/karaoke-presets/fixture.ass")).unwrap();
    let at = text.find("Dialogue: ").unwrap();
    text.insert_str(
        at,
        &format!(
            "Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,graph g,{}\n",
            graph_text(&graph)
        ),
    );
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn run(graph_json: &str, threads: usize) -> NodeEffectRun {
    let doc = document_with(graph_json);
    let line = document_graphs(&doc)
        .into_iter()
        .find(|g| g.name == "g")
        .unwrap()
        .line;
    run_document_graph(
        &doc,
        line,
        NodeEffectOptions {
            measure: Some(&MEASURE),
            threads,
            ..NodeEffectOptions::default()
        },
    )
    .unwrap()
}

fn lines_of(run: &NodeEffectRun) -> Vec<String> {
    run.lines
        .iter()
        .map(|line| {
            let mut out = Vec::new();
            ass_line_text(line, &line.view(), b"", &mut out);
            String::from_utf8(out).unwrap()
        })
        .collect()
}

fn texture_graph(source: &str, levels_fields: &str) -> String {
    texture_graph_wired(source, "", levels_fields)
}

fn texture_graph_wired(source: &str, source_wires: &str, levels_fields: &str) -> String {
    format!(
        r##"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each", "fields": {{"unit": "syl"}}}},
    {{"id": "tex", {source}}},
    {{"id": "lv", "type": "units.texture_levels", "fields": {levels_fields}}},
    {{"id": "an", "type": "tags.tag", "fields": {{"tag": "raw", "text": "\\an7\\pos(0,0)"}}}},
    {{"id": "c", "type": "tags.tag", "fields": {{"tag": "1c"}}}},
    {{"id": "clipped", "type": "tags.tag", "fields": {{"tag": "1c"}}}},
    {{"id": "fill", "type": "output.emit", "fields": {{"order": 1}}}},
    {{"id": "text", "type": "output.emit", "fields": {{"order": 2}}}}],
  "wires": [
    {{"from": "syl.units", "to": "lv.units"}}, {{"from": "tex.texture", "to": "lv.texture"}},
    {{"from": "an.tags", "to": "c.before"}}, {{"from": "lv.colour", "to": "c.colour"}},
    {{"from": "lv.units", "to": "fill.units"}}, {{"from": "c.tags", "to": "fill.tags"}},
    {{"from": "lv.drawing", "to": "fill.drawing"}},
    {{"from": "lv.clip", "to": "clipped.before"}}, {{"from": "lv.colour", "to": "clipped.colour"}},
    {{"from": "lv.units", "to": "text.units"}}, {{"from": "clipped.tags", "to": "text.tags"}}{source_wires}]}}"##
    )
}

fn trace_graph(source: &str, source_wires: &str, trace_fields: &str) -> String {
    format!(
        r##"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each", "fields": {{"unit": "syl"}}}},
    {{"id": "tex", {source}}},
    {{"id": "tr", "type": "drawings.trace", "fields": {trace_fields}}},
    {{"id": "an", "type": "tags.tag", "fields": {{"tag": "raw", "text": "\\an7\\pos(0,0)"}}}},
    {{"id": "clip", "type": "tags.tag", "fields": {{"tag": "clip"}}}},
    {{"id": "fill", "type": "output.emit", "fields": {{"order": 1}}}},
    {{"id": "text", "type": "output.emit", "fields": {{"order": 2}}}}],
  "wires": [
    {{"from": "syl.units", "to": "tr.units"}}, {{"from": "tex.texture", "to": "tr.texture"}},
    {{"from": "syl.units", "to": "fill.units"}}, {{"from": "an.tags", "to": "fill.tags"}},
    {{"from": "tr.drawing", "to": "fill.drawing"}}, {{"from": "tr.drawing", "to": "clip.drawing"}},
    {{"from": "syl.units", "to": "text.units"}}, {{"from": "clip.tags", "to": "text.tags"}}{source_wires}]}}"##
    )
}

const SOURCES: &[(&str, &str, &str)] = &[
    (
        "noise",
        r#""type": "textures.noise", "fields": {"size": 60, "seed": 3}"#,
        "",
    ),
    (
        "value",
        r#""type": "textures.noise", "fields": {"kind": "value", "octaves": 1, "size": 40, "space": "unit", "scope": "unit"}"#,
        "",
    ),
    (
        "stripes",
        r#""type": "textures.pattern", "fields": {"shape": "stripes", "size": 24, "angle": 30}"#,
        "",
    ),
    (
        "checkers",
        r#""type": "textures.pattern", "fields": {"shape": "checkers", "size": 40, "space": "unit"}"#,
        "",
    ),
    (
        "rings",
        r#""type": "textures.pattern", "fields": {"shape": "rings", "size": 30, "from": [640, 80]}"#,
        "",
    ),
    (
        "radial",
        r#""type": "textures.pattern", "fields": {"shape": "radial", "from": [640, 60], "to": [900, 60]}"#,
        "",
    ),
    (
        "linear",
        r#""type": "textures.pattern", "fields": {"shape": "linear", "from": [300, 0], "to": [1000, 0]}"#,
        "",
    ),
    (
        "cells-distance",
        r#""type": "textures.cells", "fields": {"size": 50, "seed": 2}"#,
        "",
    ),
    (
        "cells-edge",
        r#""type": "textures.cells", "fields": {"output": "edge", "size": 40, "jitter": 0.7, "space": "unit", "scope": "unit"}"#,
        "",
    ),
    (
        "cells-cell",
        r#""type": "textures.cells", "fields": {"output": "cell", "size": 30, "offset": [7, 3]}"#,
        "",
    ),
    (
        "mix",
        r#""type": "textures.mix", "fields": {"op": "multiply"}}, {"id": "ta", "type": "textures.noise", "fields": {"size": 60, "seed": 3}}, {"id": "tb", "type": "textures.pattern", "fields": {"shape": "stripes", "size": 24, "angle": 30}"#,
        r#",
    {"from": "ta.texture", "to": "tex.a"}, {"from": "tb.texture", "to": "tex.b"}"#,
    ),
    (
        "adjust",
        r#""type": "textures.adjust", "fields": {"low": 0.3, "high": 0.7, "invert": true}}, {"id": "ta", "type": "textures.cells", "fields": {"output": "edge", "size": 45}"#,
        r#",
    {"from": "ta.texture", "to": "tex.texture"}"#,
    ),
];

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn golden_cases() -> Vec<(String, String)> {
    let mut cases = Vec::new();
    for (name, source, wires) in SOURCES {
        for region in ["line", "unit", "frame"] {
            for layers in ["stacked", "banded"] {
                for mode in ["smooth", "blocky"] {
                    let fields = format!(
                        r##"{{"levels": 3, "region": "{region}", "layers": "{layers}", "mode": "{mode}", "padding": 4, "cell": 6, "colours": ["#FF0000", "#00FF00", "#0000FF"]}}"##
                    );
                    cases.push((
                        format!("{name}-{region}-{layers}-{mode}"),
                        texture_graph_wired(source, wires, &fields),
                    ));
                }
            }
        }
    }
    for (name, source, wires) in [&SOURCES[2], &SOURCES[10]] {
        for region in ["line", "unit", "frame"] {
            for mode in ["smooth", "blocky"] {
                let fields = format!(
                    r#"{{"threshold": 0.4, "region": "{region}", "mode": "{mode}", "padding": 4, "cell": 6}}"#
                );
                cases.push((
                    format!("trace-{name}-{region}-{mode}"),
                    trace_graph(source, wires, &fields),
                ));
            }
        }
    }
    cases
}

#[test]
fn every_texture_region_layering_and_mode_matches_its_golden() {
    let mut actual = String::new();
    for (case, graph) in golden_cases() {
        let ran = run(&graph, 1);
        assert!(ran.problems.is_empty(), "{case}: {:?}", ran.problems);
        let lines = lines_of(&ran);
        assert!(!lines.is_empty(), "{case} wrote nothing");
        let all = lines.join("\n");
        writeln!(
            actual,
            "{case}\t{}\t{}\t{:016x}",
            lines.len(),
            all.len(),
            fnv64(all.as_bytes())
        )
        .unwrap();
    }
    let path = repo().join("tests/fixtures/node-textures/goldens.tsv");
    if std::env::var_os("HIKARI_BLESS").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &actual).unwrap();
    }
    let expected = fs::read_to_string(&path).unwrap_or_default();
    for (want, got) in expected.lines().zip(actual.lines()) {
        assert_eq!(got, want);
    }
    assert_eq!(expected.lines().count(), actual.lines().count());
}

#[test]
fn the_same_graph_gives_the_same_bytes_on_every_run_and_thread_count() {
    let graph = texture_graph(
        SOURCES[0].1,
        r#"{"levels": 4, "region": "frame", "cell": 8}"#,
    );
    let one = lines_of(&run(&graph, 1));
    assert!(one.len() > 8);
    assert_eq!(one, lines_of(&run(&graph, 1)));
    assert_eq!(one, lines_of(&run(&graph, 4)));
}

#[test]
fn a_traced_level_fills_with_a_drawing_and_clips_text_with_the_same_outline() {
    let lines = lines_of(&run(
        &texture_graph(
            SOURCES[2].1,
            r##"{"levels": 2, "layers": "banded", "colours": ["#000000", "#FFFFFF"]}"##,
        ),
        1,
    ));
    let fill = lines.iter().find(|l| l.contains("\\p1}m ")).unwrap();
    assert!(fill.contains("\\an7\\pos(0,0)"));
    let drawing = &fill[fill.find("}m ").unwrap() + 1..];
    assert!(
        drawing
            .split_whitespace()
            .all(|t| t == "m" || t == "l" || t.parse::<i64>().is_ok())
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains(&format!("\\clip({drawing})")))
    );
}

#[test]
fn texture_levels_reports_each_levels_place_and_colour() {
    let graph = texture_graph(
        r#""type": "textures.pattern", "fields": {"shape": "linear", "from": [0, 0], "to": [1280, 0]}"#,
        r##"{"levels": 3, "region": "frame", "colours": ["#FF0000", "#0000FF"]}"##,
    );
    let lines = lines_of(&run(&graph, 1));
    let colours: Vec<&str> = lines
        .iter()
        .filter(|l| l.contains("\\p1"))
        .take(3)
        .map(|l| {
            let at = l.find("\\1c").unwrap() + 3;
            &l[at..at + 10]
        })
        .collect();
    assert_eq!(colours, ["&H0000FF&\\", "&H800080&\\", "&HFF0000&\\"]);
}

#[test]
fn a_generated_line_over_256_kb_is_a_problem_at_the_texture_node_and_nothing_is_written() {
    let graph = texture_graph(
        r#""type": "textures.noise", "fields": {"size": 6, "octaves": 4}"#,
        r#"{"levels": 4, "region": "frame", "cell": 1, "tolerance": 0}"#,
    );
    let ran = run(&graph, 1);
    assert!(
        ran.problems
            .iter()
            .any(|p| p.node == "lv" && p.message.contains("256 KB")),
        "{:?}",
        ran.problems
    );
    assert!(ran.lines.iter().all(|l| l.text.len() <= 256 * 1024));

    let traced = trace_graph(
        r#""type": "textures.noise", "fields": {"size": 6, "octaves": 4}"#,
        "",
        r#"{"region": "frame", "cell": 1, "tolerance": 0}"#,
    );
    let too_large = |p: &NodeEffectProblem| p.message.contains("256 KB").then(|| p.node.clone());
    let blamed: BTreeSet<String> = run(&traced, 1)
        .problems
        .iter()
        .filter_map(too_large)
        .collect();
    assert_eq!(blamed, BTreeSet::from(["tr".to_owned()]));
}

#[test]
fn a_run_shows_how_each_texture_node_looks_and_how_large_its_drawings_are() {
    let graph = texture_graph(
        r#""type": "textures.pattern", "fields": {"shape": "linear", "from": [0, 0], "to": [1280, 0]}"#,
        r##"{"levels": 2, "colours": ["#FF0000", "#0000FF"], "region": "frame"}"##,
    );
    let doc = document_with(&graph);
    let line = document_graphs(&doc).remove(0).line;
    let mut trace = NodeValueTrace::default();
    let options = NodeEffectOptions {
        measure: Some(&MEASURE),
        trace: Some(&mut trace),
        ..NodeEffectOptions::default()
    };
    let ran = run_document_graph(&doc, line, options).unwrap();
    assert!(ran.problems.is_empty(), "{:?}", ran.problems);

    let levels = &trace.textures["lv"];
    assert_eq!((levels.width, levels.height), (114, 64));
    let row = &levels.rgb[..levels.width];
    assert_eq!((row[56], row[57]), ([255, 0, 0], [0, 0, 255]));
    let longest = lines_of(&ran)
        .iter()
        .filter_map(|text| Some(text.split_once("\\p1}")?.1.len()))
        .max();
    assert_eq!(levels.drawing_bytes, longest);

    let source = &trace.textures["tex"];
    assert_eq!(source.rgb.len(), source.width * source.height);
    let row = &source.rgb[..source.width];
    assert!(row.is_sorted() && row[0] < row[source.width - 1]);
    assert_eq!(source.drawing_bytes, None);
}

#[test]
fn the_texture_presets_fill_each_line_once_per_level() {
    for (example, levels) in [("noise-fill", 4), ("striped-text", 2)] {
        let mut presets = node_graph_presets().iter();
        let preset = presets.find(|p| p.example == example).unwrap();
        let ran = run(preset.graph, 1);
        assert!(ran.problems.is_empty(), "{example}: {:?}", ran.problems);
        assert_eq!(ran.lines.len(), levels * ran.sources.len(), "{example}");
        assert!(lines_of(&ran).iter().all(|line| line.contains("\\clip(")));
    }
}

#[test]
fn sample_reads_the_texture_at_a_point() {
    let graph = r##"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl"}},
    {"id": "info", "type": "units.info"},
    {"id": "tex", "type": "textures.pattern", "fields": {"shape": "linear", "from": [0, 0], "to": [1280, 0]}},
    {"id": "at", "type": "values.point"},
    {"id": "s", "type": "textures.sample"},
    {"id": "a", "type": "tags.tag", "fields": {"tag": "fscx"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "info.left", "to": "at.x"}, {"from": "info.top", "to": "at.y"},
    {"from": "tex.texture", "to": "s.texture"}, {"from": "at.point", "to": "s.point"},
    {"from": "s.value", "to": "a.value"}, {"from": "syl.units", "to": "emit.units"},
    {"from": "a.tags", "to": "emit.tags"}]}"##;
    let lines = lines_of(&run(graph, 1));
    let values: Vec<f64> = lines
        .iter()
        .map(|l| {
            let at = l.find("\\fscx").unwrap() + 5;
            let rest = &l[at..];
            rest[..rest.find(['\\', '}']).unwrap()].parse().unwrap()
        })
        .collect();
    assert!(values.iter().all(|v| (0.0..=1.0).contains(v)));
    assert!(values.windows(2).any(|w| w[0] < w[1]));
}

#[test]
fn texture_ports_take_only_textures_and_must_be_wired() {
    let unwired = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "lv", "type": "units.texture_levels"},
    {"id": "emit", "type": "output.emit"}],
  "wires": [{"from": "syl.units", "to": "lv.units"}, {"from": "lv.units", "to": "emit.units"}]}"#;
    let problems = validate_graph(&parse_graph(unwired).unwrap());
    assert!(
        problems.iter().any(|p| p.node == "lv"
            && p.port == "texture"
            && p.message == "needs a texture wired in"),
        "{problems:?}"
    );
    let mismatched = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "tex", "type": "textures.noise"},
    {"id": "a", "type": "tags.tag", "fields": {"tag": "fscx"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [{"from": "tex.texture", "to": "a.value"}, {"from": "syl.units", "to": "emit.units"},
    {"from": "a.tags", "to": "emit.tags"}]}"#;
    let problems = validate_graph(&parse_graph(mismatched).unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.node == "a" && p.message == "takes Number, not Texture"),
        "{problems:?}"
    );
}

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hikari-img-trace-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn encode_png(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            img.put_pixel(x, y, image::Rgba(pixel(x, y)));
        }
    }
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .unwrap();
    bytes
}

fn encode_jpeg(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            img.put_pixel(x, y, image::Rgb(pixel(x, y)));
        }
    }
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    bytes
}

fn run_with_images(
    graph_json: &str,
    images: Option<&dyn hikari_node_effects::ImageSourcePort>,
    cache: Option<&hikari_node_effects::NodeEffectCache>,
    trace: Option<&mut NodeValueTrace>,
) -> NodeEffectRun {
    let doc = document_with(graph_json);
    let line = document_graphs(&doc)
        .into_iter()
        .find(|g| g.name == "g")
        .unwrap()
        .line;
    run_document_graph(
        &doc,
        line,
        NodeEffectOptions {
            measure: Some(&MEASURE),
            images,
            cache,
            trace,
            threads: 1,
            ..NodeEffectOptions::default()
        },
    )
    .unwrap()
}

#[test]
fn image_node_traces_synthetic_png_and_jpeg_into_valid_ass_drawings_and_clips() {
    use hikari_node_effects::FsImageSource;

    let root = temp_dir("formats");
    fs::create_dir_all(root.join("art")).unwrap();
    let logo_png = encode_png(48, 32, |x, y| {
        if (8..40).contains(&x) && (6..26).contains(&y) {
            [0, 0, 0, 255]
        } else {
            [0, 0, 0, 0]
        }
    });
    let photo_jpg = encode_jpeg(64, 32, |x, _| {
        let v = if x < 32 { 20 } else { 240 };
        [v, v, v]
    });
    fs::write(root.join("art/logo.png"), &logo_png).unwrap();
    fs::write(root.join("art/photo.jpg"), &photo_jpg).unwrap();
    let port = FsImageSource::new(&root, Some(&root));

    let alpha_graph = trace_graph(
        r#""type": "textures.image", "fields": {"file": "art/logo.png", "channel": "alpha", "space": "unit"}"#,
        "",
        r#"{"threshold": 0.5, "region": "unit", "cell": 2, "tolerance": 1}"#,
    );
    let ran = run_with_images(&alpha_graph, Some(&port), None, None);
    assert!(ran.problems.is_empty(), "{:?}", ran.problems);
    let ass = lines_of(&ran);
    assert!(!ass.is_empty());
    assert!(
        ass.iter()
            .any(|l| l.contains("\\p1") && l.contains("m ") && l.contains(" l "))
    );
    assert!(ass.iter().any(|l| l.contains("\\clip(")));

    let luma_of_black_logo = trace_graph(
        r#""type": "textures.image", "fields": {"file": "art/logo.png", "channel": "luma", "space": "unit"}"#,
        "",
        r#"{"threshold": 0.5, "region": "unit", "cell": 2, "tolerance": 1}"#,
    );
    let dark = run_with_images(&luma_of_black_logo, Some(&port), None, None);
    assert!(dark.problems.is_empty());
    assert!(lines_of(&dark).iter().all(|l| !l.contains("\\p1}m ")));

    let levels_graph = texture_graph(
        r#""type": "textures.image", "fields": {"file": "art/photo.jpg", "repeat": "tile", "scale": 100}"#,
        r##"{"levels": 3, "colours": ["#112233", "#DDEEFF"], "region": "line", "cell": 4, "mode": "smooth", "layers": "stacked"}"##,
    );
    let mut trace = NodeValueTrace::default();
    let ran = run_with_images(&levels_graph, Some(&port), None, Some(&mut trace));
    assert!(ran.problems.is_empty(), "{:?}", ran.problems);
    assert!(
        lines_of(&ran)
            .iter()
            .any(|l| l.contains("\\p1") && l.contains("m "))
    );
    assert!(lines_of(&ran).iter().any(|l| l.contains("\\clip(")));
    let look = trace.textures.get("tex").expect("image swatch");
    assert!(look.width > 0 && look.height > 0);
    assert_eq!(look.rgb.len(), look.width * look.height);
    let lv_look = trace.textures.get("lv").expect("levels look");
    assert!(lv_look.drawing_bytes.is_some_and(|b| b > 0));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn image_node_enforces_path_confinement_size_and_dimension_bounds() {
    use hikari_node_effects::{
        FsImageSource, ImageLoadError, ImageSourcePort, MAX_IMAGE_DIMENSION, MAX_IMAGE_FILE_BYTES,
        decode_image_bytes,
    };

    let root = temp_dir("confinement");
    let project = root.join("project");
    let episode = project.join("episodes");
    let shared = project.join("shared");
    fs::create_dir_all(&episode).unwrap();
    fs::create_dir_all(&shared).unwrap();
    let png = encode_png(8, 8, |_, _| [255, 255, 255, 255]);
    fs::write(shared.join("ok.png"), &png).unwrap();
    fs::write(root.join("outside.png"), &png).unwrap();

    let confined = FsImageSource::new(&episode, Some(&project));
    assert!(confined.load_image("../shared/ok.png").is_ok());
    assert!(matches!(
        confined.load_image("../../outside.png"),
        Err(ImageLoadError::OutsideProject(_))
    ));
    assert!(matches!(
        confined.load_image("/etc/passwd"),
        Err(ImageLoadError::AbsolutePath(_))
    ));
    assert!(matches!(
        confined.load_image("missing.png"),
        Err(ImageLoadError::NotFound(_))
    ));
    assert!(matches!(
        confined.load_image("../shared"),
        Err(ImageLoadError::InvalidPath(_))
    ));

    let no_project = FsImageSource::new(&episode, None);
    assert!(matches!(
        no_project.load_image("../shared/ok.png"),
        Err(ImageLoadError::OutsideProject(_))
    ));

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("outside.png"), episode.join("escape.png")).unwrap();
        assert!(matches!(
            confined.load_image("escape.png"),
            Err(ImageLoadError::OutsideProject(_))
        ));
    }

    assert!(matches!(
        decode_image_bytes(b"not an image"),
        Err(ImageLoadError::Decode(_))
    ));
    let oversized_png = encode_png(MAX_IMAGE_DIMENSION + 1, 1, |_, _| [0, 0, 0, 255]);
    assert!(matches!(
        decode_image_bytes(&oversized_png),
        Err(ImageLoadError::DimensionsExceeded { width, .. }) if width == MAX_IMAGE_DIMENSION + 1
    ));
    assert_eq!(MAX_IMAGE_FILE_BYTES, 64 * 1024 * 1024);

    let bad_graph = texture_graph(
        r#""type": "textures.image", "fields": {"file": "../../outside.png"}"#,
        r##"{"levels": 2, "colours": ["#000000", "#FFFFFF"]}"##,
    );
    let ran = run_with_images(&bad_graph, Some(&confined), None, None);
    assert!(!ran.problems.is_empty());
    assert!(ran.lines.is_empty());

    let no_source = run_with_images(
        &texture_graph(
            r#""type": "textures.image", "fields": {"file": "../shared/ok.png"}"#,
            r##"{"levels": 2, "colours": ["#000000", "#FFFFFF"]}"##,
        ),
        None,
        None,
        None,
    );
    assert!(!no_source.problems.is_empty());
    assert!(no_source.lines.is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn image_node_cache_invalidates_when_image_bytes_change_on_disk() {
    use hikari_node_effects::{FsImageSource, NodeEffectCache};

    let root = temp_dir("cache");
    let img_path = root.join("tex.png");
    let left_bright = encode_png(64, 32, |x, _| {
        if x < 24 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        }
    });
    let right_bright = encode_png(64, 32, |x, _| {
        if x >= 40 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        }
    });
    fs::write(&img_path, &left_bright).unwrap();
    let port = FsImageSource::new(&root, Some(&root));
    let cache = NodeEffectCache::new();
    let graph = texture_graph(
        r#""type": "textures.image", "fields": {"file": "tex.png", "repeat": "tile"}"#,
        r##"{"levels": 2, "colours": ["#000000", "#FFFFFF"], "region": "line", "cell": 4}"##,
    );

    let first = lines_of(&run_with_images(&graph, Some(&port), Some(&cache), None));
    let cached_entries = cache.len();
    assert!(cached_entries > 0);
    let second = lines_of(&run_with_images(&graph, Some(&port), Some(&cache), None));
    assert_eq!(first, second);
    assert_eq!(cache.len(), cached_entries);

    fs::write(&img_path, &right_bright).unwrap();
    let third = lines_of(&run_with_images(&graph, Some(&port), Some(&cache), None));
    assert_ne!(
        first, third,
        "editing image bytes on disk must invalidate cache"
    );
    assert!(cache.len() > cached_entries);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn image_node_refuses_template_export_with_reason() {
    use hikari_node_effects::{TemplateFormat, export_template_lines};

    let graphs = [
        texture_graph(
            r#""type": "textures.image", "fields": {"file": "art/logo.png"}"#,
            r##"{"levels": 3, "colours": ["#000000", "#FFFFFF"]}"##,
        ),
        trace_graph(
            r#""type": "textures.image", "fields": {"file": "art/logo.png"}"#,
            "",
            r#"{"threshold": 0.5, "region": "line", "cell": 4}"#,
        ),
    ];
    for graph_json in &graphs {
        let graph = parse_graph(graph_json).unwrap();
        for format in [TemplateFormat::Stock, TemplateFormat::KaraOK] {
            let err = export_template_lines(&graph, "g", format, false)
                .expect_err("textures.image must refuse template export");
            assert!(
                err.iter()
                    .any(|p| p.node == "tex" && p.message.contains("image file")),
                "{format:?}: {err:?}"
            );
        }
    }
}

#[test]
fn image_node_roundtrips_hss_hash_and_ass_relative_path() {
    use hikari_hss::{
        CompileOptions, NoopGeneratorProvider, compile_to_ass, encode_hss, parse_hss,
    };
    use hikari_hss_session::{HssBinding, convert_to_hss};
    use hikari_node_effects::{
        FsImageSource, GraphLines, hash_image_bytes, parse_image_file_field,
    };

    let root = temp_dir("hss-ass-roundtrip");
    fs::create_dir_all(root.join("art")).unwrap();
    let png = encode_png(16, 16, |_, _| [255, 255, 255, 255]);
    let digest = hash_image_bytes(&png);
    fs::write(root.join("art/logo.png"), &png).unwrap();
    let port = FsImageSource::new(&root, Some(&root));

    let ass_graph = texture_graph(
        r#""type": "textures.image", "fields": {"file": "art/logo.png"}"#,
        r##"{"levels": 2, "colours": ["#000000", "#FFFFFF"]}"##,
    );
    let mut doc = document_with(&ass_graph);
    let graphs = GraphLines::of(&doc);
    let converted = convert_to_hss(&doc, &root.join("ep.ass")).unwrap();
    doc.set_native(Some(converted.native));
    assert_eq!(graphs.into_blocks_with_images(&mut doc, Some(&port)), 1);

    let binding = HssBinding::of(&doc).expect("converted to .hss");
    let hss_bytes = encode_hss(binding.hss());
    let reparsed = parse_hss(&hss_bytes).document;
    let stored_graph = reparsed
        .blocks
        .iter()
        .find_map(|b| match b {
            hikari_hss::HssBlock::Graph(g) => Some(g),
            _ => None,
        })
        .expect("graph block");
    let parsed_hss_graph = parse_graph(&stored_graph.body.join("\n")).unwrap();
    let img_node = parsed_hss_graph
        .nodes
        .iter()
        .find(|n| n.id == "tex")
        .unwrap();
    let hss_file = img_node.fields["file"].as_str().unwrap();
    assert_eq!(
        parse_image_file_field(hss_file),
        ("art/logo.png", Some(digest.as_str()))
    );

    let compiled = compile_to_ass(
        &reparsed,
        None,
        &NoopGeneratorProvider,
        &CompileOptions {
            include_sources_for_aegisub: true,
            ..CompileOptions::default()
        },
    )
    .unwrap();
    let ass_doc = SubtitleDocument::new(load_ass(&compiled.ass_bytes).document);
    let ass_stored = document_graphs(&ass_doc)
        .into_iter()
        .find(|g| g.name == "g")
        .unwrap()
        .graph
        .unwrap();
    let ass_img = ass_stored.nodes.iter().find(|n| n.id == "tex").unwrap();
    assert_eq!(ass_img.fields["file"].as_str(), Some("art/logo.png"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_grouped_image_node_stays_valid_and_gets_its_hash_in_hss() {
    use hikari_hss_session::{HssBinding, convert_to_hss};
    use hikari_node_effects::{FsImageSource, GraphLines, grouped_nodes, hash_image_bytes};

    let root = temp_dir("hss-grouped-image");
    let png = encode_png(16, 16, |_, _| [255, 255, 255, 255]);
    fs::write(root.join("logo.png"), &png).unwrap();
    let port = FsImageSource::new(&root, Some(&root));
    let plain = texture_graph(
        r#""type": "textures.image", "fields": {"file": "logo.png"}"#,
        r##"{"levels": 2, "colours": ["#000000", "#FFFFFF"]}"##,
    );
    let grouped = grouped_nodes(&parse_graph(&plain).unwrap(), &["tex".to_owned()], "grp").unwrap();
    assert!(validate_graph(&grouped).is_empty());

    let mut doc = document_with(&graph_text(&grouped));
    let graphs = GraphLines::of(&doc);
    let converted = convert_to_hss(&doc, &root.join("ep.ass")).unwrap();
    doc.set_native(Some(converted.native));
    assert_eq!(graphs.into_blocks_with_images(&mut doc, Some(&port)), 1);

    let binding = HssBinding::of(&doc).unwrap();
    let body = binding
        .hss()
        .blocks
        .iter()
        .find_map(|b| match b {
            hikari_hss::HssBlock::Graph(g) => Some(g.body.join("\n")),
            _ => None,
        })
        .unwrap();
    let stored = parse_graph(&body).unwrap();
    let problems = validate_graph(&stored);
    assert!(problems.is_empty(), "{problems:?}");
    let group = stored
        .nodes
        .iter()
        .find(|n| n.node_type == "groups.group")
        .unwrap();
    let image = group.fields["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["type"] == "textures.image")
        .unwrap();
    let hashed = format!("logo.png {}", hash_image_bytes(&png));
    assert_eq!(image["fields"]["file"].as_str(), Some(hashed.as_str()));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn image_node_warns_on_sha256_mismatch_while_still_generating_drawings() {
    use hikari_node_effects::{FsImageSource, ProblemSeverity, hash_image_bytes};

    let root = temp_dir("sha-mismatch");
    let png = encode_png(32, 32, |x, _| {
        if x < 16 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        }
    });
    fs::write(root.join("logo.png"), &png).unwrap();
    let real_sha = hash_image_bytes(&png);
    let stale_sha = "0".repeat(64);
    assert_ne!(real_sha, stale_sha);
    let port = FsImageSource::new(&root, Some(&root));

    let graph = format!(
        r##"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each", "fields": {{"unit": "syl"}}}},
    {{"id": "img_ok", "type": "textures.image", "fields": {{"file": "logo.png {real_sha}", "repeat": "tile"}}}},
    {{"id": "img_stale", "type": "textures.image", "fields": {{"file": "logo.png {stale_sha}", "repeat": "tile"}}}},
    {{"id": "mix", "type": "textures.mix", "fields": {{"op": "maximum"}}}},
    {{"id": "lv", "type": "units.texture_levels", "fields": {{"levels": 2, "colours": ["#000000", "#FFFFFF"], "region": "line", "cell": 4}}}},
    {{"id": "an", "type": "tags.tag", "fields": {{"tag": "raw", "text": "\\an7\\pos(0,0)"}}}},
    {{"id": "emit", "type": "output.emit"}}],
  "wires": [
    {{"from": "img_ok.texture", "to": "mix.a"}},
    {{"from": "img_stale.texture", "to": "mix.b"}},
    {{"from": "syl.units", "to": "lv.units"}},
    {{"from": "mix.texture", "to": "lv.texture"}},
    {{"from": "lv.units", "to": "emit.units"}},
    {{"from": "an.tags", "to": "emit.tags"}},
    {{"from": "lv.drawing", "to": "emit.drawing"}}]}}"##
    );

    let ran = run_with_images(&graph, Some(&port), None, None);
    assert!(ran.ran, "warning must not abort generation");
    assert!(
        !ran.lines.is_empty(),
        "mismatched SHA-256 must still generate drawings from current bytes"
    );
    assert!(
        ran.problems
            .iter()
            .all(|p| p.severity == ProblemSeverity::Warning),
        "expected only warnings: {:?}",
        ran.problems
    );
    assert!(
        ran.problems
            .iter()
            .any(|p| p.node == "img_stale" && p.message.contains("SHA-256")),
        "expected warning on cached-hit stale node: {:?}",
        ran.problems
    );
    assert!(
        !ran.problems.iter().any(|p| p.node == "img_ok"),
        "matching SHA-256 must not warn: {:?}",
        ran.problems
    );

    let _ = fs::remove_dir_all(&root);
}
