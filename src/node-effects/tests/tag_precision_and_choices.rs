use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_lua_protocol::NodeColour;
use hikari_node_effects::{
    FieldKind, NodeEffectOptions, ProblemSeverity, TagPrecision, format_tag_alpha,
    format_tag_colour, format_tag_int, format_tag_number, format_tag_value, graph_json,
    node_catalogue, parse_graph, resolve_tag_decimals, run_node_effect, tag_default_decimals,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use serde_json::json;

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        Some(TextExtents {
            width: 10.0 * text.chars().count() as f64,
            height: style.font_size,
            descent: 0.0,
            ext_lead: 0.0,
        })
    }
}

fn load_en_nodes_ftl_keys() -> BTreeSet<String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ftl_path = manifest_dir.join("../../i18n/locales/en/nodes.ftl");
    let content = fs::read_to_string(&ftl_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", ftl_path.display()));
    let mut keys = BTreeSet::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((lhs, _)) = trimmed.split_once('=') {
            let key = lhs.trim();
            if !key.is_empty() {
                keys.insert(key.to_owned());
            }
        }
    }
    keys
}

#[test]
fn tag_precision_rounding_rules_and_edge_cases() {
    assert_eq!(tag_default_decimals("pos"), Some(3));
    assert_eq!(tag_default_decimals("org"), Some(3));
    assert_eq!(tag_default_decimals("move"), Some(3));
    assert_eq!(tag_default_decimals("clip"), Some(3));
    assert_eq!(tag_default_decimals("fs"), Some(3));
    assert_eq!(tag_default_decimals("fax"), Some(3));
    assert_eq!(tag_default_decimals("fay"), Some(3));

    assert_eq!(tag_default_decimals("shad"), Some(2));
    assert_eq!(tag_default_decimals("bord"), Some(2));
    assert_eq!(tag_default_decimals("blur"), Some(2));
    assert_eq!(tag_default_decimals("fscx"), Some(2));
    assert_eq!(tag_default_decimals("frz"), Some(2));
    assert_eq!(tag_default_decimals("t"), Some(2));

    assert_eq!(tag_default_decimals("alpha"), Some(0));
    assert_eq!(tag_default_decimals("1c"), Some(0));
    assert_eq!(tag_default_decimals("an"), Some(0));
    assert_eq!(tag_default_decimals("k"), Some(0));
    assert_eq!(tag_default_decimals("fad"), Some(0));
    assert_eq!(tag_default_decimals("raw"), None);

    assert_eq!(format_tag_number(0.60369873046875, 2), "0.6");
    assert_eq!(format_tag_number(1.2345, 3), "1.235");
    assert_eq!(format_tag_number(1.500, 3), "1.5");
    assert_eq!(format_tag_number(2.00, 2), "2");
    assert_eq!(format_tag_number(0.005, 2), "0.01");
    assert_eq!(format_tag_number(-0.005, 2), "-0.01");
    assert_eq!(format_tag_number(-0.004, 2), "0");
    assert_eq!(format_tag_number(-0.0, 2), "0");
    assert_eq!(format_tag_number(f64::NAN, 3), "0");
    assert_eq!(format_tag_number(f64::INFINITY, 3), "0");
    assert_eq!(format_tag_number(f64::NEG_INFINITY, 3), "0");
    assert_eq!(format_tag_number(1e20, 3), "100000000000000000000");
    assert_eq!(format_tag_int(-2.5), "-3");
    assert_eq!(format_tag_int(2.5), "3");

    assert_eq!(format_tag_alpha(-10.0), "&H00&");
    assert_eq!(format_tag_alpha(300.0), "&HFF&");
    assert_eq!(format_tag_alpha(f64::NAN), "&H00&");
    assert_eq!(format_tag_alpha(127.5), "&H80&");
    assert_eq!(
        format_tag_colour(NodeColour {
            r: 300,
            g: -5,
            b: 16
        }),
        "&H1000FF&"
    );

    assert_eq!(resolve_tag_decimals("shad", TagPrecision::Auto), 2);
    assert_eq!(resolve_tag_decimals("shad", TagPrecision::fixed(4)), 4);
    assert_eq!(resolve_tag_decimals("shad", TagPrecision::fixed(9)), 6);
    assert_eq!(resolve_tag_decimals("an", TagPrecision::fixed(4)), 0);
    assert_eq!(
        format_tag_value("shad", 0.60369873046875, TagPrecision::Auto),
        "0.6"
    );
    assert_eq!(
        format_tag_value("shad", 0.60369873046875, TagPrecision::fixed(4)),
        "0.6037"
    );
}

#[test]
fn precision_field_omits_auto_on_serialize_and_overrides_in_eval() {
    let raw_auto = json!({
        "format": 1,
        "nodes": [
            {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
            {"id": "t", "type": "tags.tag", "fields": {"tag": "shad", "value": 0.60369873046875, "precision": "auto"}},
            {"id": "e", "type": "output.emit", "fields": {}}
        ],
        "wires": [
            {"from": "u.units", "to": "e.units"},
            {"from": "t.tags", "to": "e.tags"}
        ]
    });
    let graph_auto = parse_graph(&raw_auto.to_string()).unwrap();
    let serialized = graph_json(&graph_auto);
    assert!(
        serialized["nodes"][1]["fields"].get("precision").is_none(),
        "default precision=auto must be omitted on serialization"
    );

    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 480\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
        "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, ",
        "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n",
    );
    let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
    let measure = FixedMeasure;

    let run_auto = run_node_effect(
        &doc,
        "test",
        "Default",
        &graph_auto,
        NodeEffectOptions {
            measure: Some(&measure),
            ..NodeEffectOptions::default()
        },
    );
    assert!(run_auto.ran);
    assert_eq!(
        String::from_utf8_lossy(&run_auto.lines[0].text),
        "{\\shad0.6}Hello"
    );

    let mut graph_prec4 = graph_auto.clone();
    graph_prec4.nodes[1].fields["precision"] = json!("4");
    let serialized4 = graph_json(&graph_prec4);
    assert_eq!(serialized4["nodes"][1]["fields"]["precision"], json!("4"));

    let run_prec4 = run_node_effect(
        &doc,
        "test",
        "Default",
        &graph_prec4,
        NodeEffectOptions {
            measure: Some(&measure),
            ..NodeEffectOptions::default()
        },
    );
    assert!(run_prec4.ran);
    assert_eq!(
        String::from_utf8_lossy(&run_prec4.lines[0].text),
        "{\\shad0.6037}Hello"
    );
}

#[test]
fn every_choice_field_has_complete_ftl_metadata_and_grouping() {
    let ftl_keys = load_en_nodes_ftl_keys();
    let catalogue = node_catalogue();
    let mut choice_field_count = 0usize;

    for spec in catalogue {
        for field in &spec.fields {
            if field.kind != FieldKind::Choice {
                assert!(field.choices_meta.is_empty());
                continue;
            }
            choice_field_count += 1;
            assert_eq!(
                field.choices_meta.len(),
                field.choices.len(),
                "{}.{} choices_meta length mismatch",
                spec.id,
                field.name
            );
            for (id, meta) in field.choices.iter().zip(field.choices_meta.iter()) {
                assert_eq!(&meta.id, id);
                assert!(
                    !meta.label_key.is_empty(),
                    "{}.{} choice `{id}` missing label_key",
                    spec.id,
                    field.name
                );
                assert!(
                    ftl_keys.contains(&meta.label_key),
                    "{}.{} choice `{id}` label_key `{}` missing from i18n/locales/en/nodes.ftl",
                    spec.id,
                    field.name,
                    meta.label_key
                );
                if let Some(group) = &meta.group_key {
                    assert!(
                        ftl_keys.contains(group),
                        "{}.{} choice `{id}` group_key `{group}` missing from i18n/locales/en/nodes.ftl",
                        spec.id,
                        field.name
                    );
                }
            }
        }
    }

    assert!(choice_field_count >= 20);
    let calc = catalogue.iter().find(|n| n.id == "math.calculate").unwrap();
    let op_field = calc.fields.iter().find(|f| f.name == "op").unwrap();
    let groups: BTreeSet<&str> = op_field
        .choices_meta
        .iter()
        .filter_map(|m| m.group_key.as_deref())
        .collect();
    assert_eq!(groups.len(), 6);
    assert!(op_field.choices_meta.iter().all(|m| m.group_key.is_some()));
}

#[test]
fn utf8_tag_and_colour_inputs_never_panic() {
    let ass = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
        [V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}hi\n";
    let doc = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
    let measure = FixedMeasure;

    let raw_utf8_move = parse_graph(
        r#"{"format": 1, "nodes": [
            {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
            {"id": "raw", "type": "tags.tag", "fields": {"tag": "raw", "text": "\\日本語"}},
            {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
            {"id": "build", "type": "output.build"},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "line.units", "to": "build.units"},
            {"from": "raw.tags", "to": "mv.before"},
            {"from": "mv.tags", "to": "build.tags"},
            {"from": "build.units", "to": "emit.units"}]}"#,
    )
    .unwrap();
    let run_utf8_tag = run_node_effect(
        &doc,
        "utf8_tag",
        "Default",
        &raw_utf8_move,
        NodeEffectOptions {
            measure: Some(&measure),
            ..Default::default()
        },
    );
    assert!(run_utf8_tag.ran);
    assert_eq!(run_utf8_tag.lines.len(), 1);

    let mut bad_colour_graph = parse_graph(
        r##"{"format": 1, "nodes": [
            {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
            {"id": "col", "type": "values.colour", "fields": {"value": "#FFFFFF"}},
            {"id": "t", "type": "tags.tag", "fields": {"tag": "1c"}},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "line.units", "to": "emit.units"},
            {"from": "col.value", "to": "t.colour"},
            {"from": "t.tags", "to": "emit.tags"}]}"##,
    )
    .unwrap();
    bad_colour_graph.nodes[1]
        .fields
        .as_object_mut()
        .unwrap()
        .insert("value".to_owned(), json!("#日本語"));
    let run_bad_colour = run_node_effect(
        &doc,
        "utf8_col",
        "Default",
        &bad_colour_graph,
        NodeEffectOptions {
            measure: Some(&measure),
            ..Default::default()
        },
    );
    assert!(!run_bad_colour.ran);
    assert!(!run_bad_colour.problems.is_empty());
}

#[test]
fn expansion_nodes_enforce_element_cap_without_oom() {
    let ass = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
        [V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}hi\n";
    let doc = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
    let measure = FixedMeasure;

    let cases: &[(&str, &str)] = &[
        (
            "repeat",
            r#"{"format": 1, "nodes": [
                {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
                {"id": "exp", "type": "units.repeat", "fields": {"count": 500000}},
                {"id": "emit", "type": "output.emit"}],
              "wires": [{"from": "u.units", "to": "exp.units"}, {"from": "exp.units", "to": "emit.units"}]}"#,
        ),
        (
            "strips",
            r##"{"format": 1, "nodes": [
                {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
                {"id": "exp", "type": "units.clip_gradient", "fields": {"strips": 500000, "colours": ["#FF0000", "#0000FF"]}},
                {"id": "emit", "type": "output.emit"}],
              "wires": [{"from": "u.units", "to": "exp.units"}, {"from": "exp.units", "to": "emit.units"}]}"##,
        ),
        (
            "grid_overflow",
            r#"{"format": 1, "nodes": [
                {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
                {"id": "exp", "type": "units.array", "fields": {"shape": "grid", "columns": 50000, "rows": 50000}},
                {"id": "emit", "type": "output.emit"}],
              "wires": [{"from": "u.units", "to": "exp.units"}, {"from": "exp.units", "to": "emit.units"}]}"#,
        ),
        (
            "path_array",
            r#"{"format": 1, "nodes": [
                {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
                {"id": "path", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 100 0"}},
                {"id": "exp", "type": "units.array", "fields": {"shape": "path", "count": 500000}},
                {"id": "emit", "type": "output.emit"}],
              "wires": [{"from": "u.units", "to": "exp.units"}, {"from": "path.drawing", "to": "exp.path"}, {"from": "exp.units", "to": "emit.units"}]}"#,
        ),
        (
            "particles",
            r#"{"format": 1, "nodes": [
                {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
                {"id": "exp", "type": "units.particles", "fields": {"count": 500000}},
                {"id": "emit", "type": "output.emit"}],
              "wires": [{"from": "u.units", "to": "exp.units"}, {"from": "exp.units", "to": "emit.units"}]}"#,
        ),
        (
            "frames",
            r#"{"format": 1, "nodes": [
                {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
                {"id": "exp", "type": "units.frames", "fields": {"start": 0, "end": 500000, "step": 1}},
                {"id": "emit", "type": "output.emit"}],
              "wires": [{"from": "u.units", "to": "exp.units"}, {"from": "exp.units", "to": "emit.units"}]}"#,
        ),
        (
            "chained_repeat",
            r#"{"format": 1, "nodes": [
                {"id": "u", "type": "units.for_each", "fields": {"unit": "line"}},
                {"id": "r1", "type": "units.repeat", "fields": {"count": 500}},
                {"id": "exp", "type": "units.repeat", "fields": {"count": 500}},
                {"id": "emit", "type": "output.emit"}],
              "wires": [{"from": "u.units", "to": "r1.units"}, {"from": "r1.units", "to": "exp.units"}, {"from": "exp.units", "to": "emit.units"}]}"#,
        ),
    ];

    for (label, json_str) in cases {
        let g = parse_graph(json_str).unwrap_or_else(|e| panic!("{label}: {}", e.message));
        let run = run_node_effect(
            &doc,
            label,
            "Default",
            &g,
            NodeEffectOptions {
                measure: Some(&measure),
                ..Default::default()
            },
        );
        assert!(run.lines.is_empty(), "{label} should emit no lines");
        assert!(
            run.problems.iter().any(|p| p.node == "exp"
                && p.severity == ProblemSeverity::Error
                && p.message.contains("limit")),
            "{label} missing error problem: {:?}",
            run.problems
        );
    }
}
