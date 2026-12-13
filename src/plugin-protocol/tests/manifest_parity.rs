#![forbid(unsafe_code)]

use hikari_plugin_protocol::*;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::fs;

const MINIMAL: &str = r#"{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "main": "main.lua", "authors": ["Ana"]}"#;

fn minimal() -> Value {
    serde_json::from_str(MINIMAL).unwrap()
}

fn data_only(contributes: &str) -> Value {
    let mut v = json!({
        "id": "com.example.data",
        "name": "Data",
        "version": "1.0.0",
        "api": 1,
        "authors": ["Ana"]
    });
    v["contributes"] = serde_json::from_str(contributes).unwrap();
    v
}

fn parse(json: &Value, api: i64) -> Result<Manifest, ManifestProblem> {
    parse_manifest(&json.to_string(), api)
}

fn problem(json: &Value, api: i64) -> ManifestProblem {
    parse(json, api).expect_err("expected manifest parse failure")
}

// parity: PluginManifest.ThePublishedSchemaStaysInTheValidatorsSubset
#[test]
fn the_published_schema_stays_in_the_validators_subset() {
    let mut root: Value = serde_json::from_str(manifest_schema()).unwrap();
    let defs = root["$defs"].clone();
    root.as_object_mut()
        .unwrap()
        .retain(|k, _| !k.starts_with('$'));
    assert_eq!(check_schema(&root, &defs), None);
    for (name, def) in defs.as_object().unwrap() {
        assert_eq!(check_schema(def, &defs), None, "{name}");
    }
}

// parity: PluginManifest.AMinimalManifestReadsWithDefaults
#[test]
fn a_minimal_manifest_reads_with_defaults() {
    let m = parse(&minimal(), 1).unwrap();
    assert_eq!(m.id, "com.example.hello");
    assert_eq!(m.version, "1.0.0");
    assert_eq!(m.tier, TrustTier::Restricted);
    assert_eq!(m.authors, vec!["Ana"]);
    assert!(m.public_key.is_none());
    assert!(m.permissions.all_documents.is_none());
}

// parity: PluginManifest.EveryFieldReads
#[test]
fn every_field_reads() {
    let mut v = minimal();
    v["tier"] = json!("unrestricted");
    v["description"] = json!("Says hello");
    v["license"] = json!("MIT");
    v["homepage"] = json!("https://example.com");
    v["publicKey"] = json!("RWQBI0VniavN7wOhB7/zzhC+HXDdGOdLwJln5NYwm6UNXx3chmQSVTG4");
    v["permissions"] = json!({
        "documents.all": "Compares scripts",
        "network": {"hosts": ["api.example.com"], "reason": "Looks words up"},
        "files": [{"id": "fonts", "title": "Fonts", "writable": true, "reason": "Reads fonts"}],
        "vcs.read": "Marks Lines changed since a tag",
        "background": "Checks the feed",
        "presence": "Shows the episode the tracker knows"
    });
    v["contributes"] = json!({
        "commands": [{"id": "greet", "title": "Greet"}],
        "panels": [{"id": "board", "title": "Board"}, {"id": "notes", "title": "Notes", "area": "bottom"}],
        "settings": [
            {"id": "loud", "title": "Loud", "type": "boolean", "default": false},
            {"id": "mode", "title": "Mode", "type": "choice",
             "options": [{"value": "a", "title": "A"}, {"value": "b", "title": "B"}], "default": "b"},
            {"id": "count", "title": "Count", "type": "integer", "default": 3, "minimum": 1}
        ]
    });
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.tier, TrustTier::Unrestricted);
    assert_eq!(m.public_key.as_ref().unwrap().id_text(), "EFCDAB8967452301");
    assert_eq!(
        m.permissions.all_documents.as_deref(),
        Some("Compares scripts")
    );
    assert_eq!(m.permissions.network_hosts, vec!["api.example.com"]);
    assert!(m.permissions.files[0].writable);
    assert_eq!(
        m.permissions.vcs_read.as_deref(),
        Some("Marks Lines changed since a tag")
    );
    assert_eq!(m.permissions.background.as_deref(), Some("Checks the feed"));
    assert_eq!(
        m.permissions.presence.as_deref(),
        Some("Shows the episode the tracker knows")
    );
    assert_eq!(m.commands[0].title, "Greet");
    assert_eq!(m.panels[0].area, PanelArea::Right);
    assert_eq!(m.panels[1].area, PanelArea::Bottom);
    assert_eq!(m.settings.len(), 3);
}

// parity: PluginManifest.ACommandsPaletteFieldsRead
#[test]
fn a_commands_palette_fields_read() {
    let mut v = minimal();
    v["contributes"] = json!({"commands": [
        {"id": "greet", "title": "Greet", "description": "Says hello to the selected Lines"},
        {"id": "status", "title": "Status", "palette": false}
    ]});
    let m = parse(&v, 1).unwrap();
    assert_eq!(
        m.commands[0].description,
        "Says hello to the selected Lines"
    );
    assert!(m.commands[0].palette);
    assert_eq!(m.commands[1].description, "");
    assert!(!m.commands[1].palette);
}

// parity: PluginManifest.APanelDocksInTheAreaItNames
#[test]
fn a_panel_docks_in_the_area_it_names() {
    let mut v = minimal();
    v["contributes"] = json!({"panels": [
        {"id": "a", "title": "A", "area": "left"},
        {"id": "b", "title": "B", "area": "right"},
        {"id": "c", "title": "C", "area": "bottom"},
        {"id": "d", "title": "D"}
    ]});
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.panels[0].area, PanelArea::Left);
    assert_eq!(m.panels[1].area, PanelArea::Right);
    assert_eq!(m.panels[2].area, PanelArea::Bottom);
    assert_eq!(m.panels[3].area, PanelArea::Right);
}

// parity: PluginManifest.FormatsReadWithTheirExtensionsAndDirections
#[test]
fn formats_read_with_their_extensions_and_directions() {
    let mut v = minimal();
    v["contributes"] = json!({"formats": [
        {"id": "stl", "title": "EBU-STL", "extensions": ["stl"], "import": true, "export": true},
        {"id": "cue", "title": "Cue", "extensions": ["cue"], "export": true}
    ]});
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.formats[0].extensions, vec!["stl"]);
    assert!(m.formats[0].imports && m.formats[0].exports);
    assert!(!m.formats[1].imports && m.formats[1].exports);
}

// parity: PluginManifest.AFormatNeedsADirectionAPlainExtensionAndAnIdOfItsOwn
#[test]
fn a_format_needs_a_direction_a_plain_extension_and_an_id_of_its_own() {
    let at = |formats: Value| {
        let mut v = minimal();
        v["contributes"] = json!({"formats": formats});
        problem(&v, 1)
    };
    assert_eq!(
        at(json!([{"id": "a", "title": "A", "extensions": ["a"]}])).at,
        "/contributes/formats/0"
    );
    assert_eq!(
        at(json!([{"id": "a", "title": "A", "extensions": ["a"], "import": false, "export": false}])).at,
        "/contributes/formats/0"
    );
    assert_eq!(
        at(json!([{"id": "a", "title": "A", "extensions": [".stl"], "export": true}])).at,
        "/contributes/formats/0/extensions/0"
    );
    assert_eq!(
        at(json!([{"id": "a", "title": "A", "extensions": [], "export": true}])).at,
        "/contributes/formats/0/extensions"
    );
    let dup = at(json!([
        {"id": "a", "title": "A", "extensions": ["a"], "export": true},
        {"id": "a", "title": "B", "extensions": ["b"], "import": true}
    ]));
    assert_eq!(dup.kind, ManifestProblemKind::DuplicateId);
    assert_eq!(dup.at, "/contributes/formats/1/id");
}

// parity: PluginManifest.OnlyAFullTrustManifestShipsAQmlPanel
#[test]
fn only_a_full_trust_manifest_ships_a_qml_or_webview_panel() {
    let mut v = minimal();
    v["tier"] = json!("unrestricted");
    v["contributes"] = json!({"panels": [
        {"id": "board", "title": "Board"},
        {"id": "notes", "title": "Notes", "qml": "qml/Notes.qml"},
        {"id": "web", "title": "Web", "entry": "ui/index.html"}
    ]});
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.panels[0].qml, "");
    assert_eq!(m.panels[1].qml, "qml/Notes.qml");
    assert_eq!(m.panels[2].entry, "ui/index.html");
    assert!(m.has_qml_panels());
    let specs = m.web_view_panels(std::path::Path::new("/tmp/p"));
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[1].dock_id, "plugin:com.example.hello/web");
    assert_eq!(specs[1].minimum_size, (220, 100));
    assert!(specs[1].trust.is_full_trust());

    for tier in ["", "restricted"] {
        let mut restricted = v.clone();
        if tier.is_empty() {
            restricted.as_object_mut().unwrap().remove("tier");
        } else {
            restricted["tier"] = json!(tier);
        }
        let p = problem(&restricted, 1);
        assert_eq!(p.kind, ManifestProblemKind::QmlNeedsFullTrust);
        assert_eq!(p.at, "/contributes/panels/1/qml");
    }

    for path in ["qml/Notes.js", "/qml/Notes.qml", "../Notes.qml", "qml/"] {
        let mut bad = v.clone();
        bad["contributes"]["panels"][1]["qml"] = json!(path);
        let p = problem(&bad, 1);
        assert_eq!(p.kind, ManifestProblemKind::Schema);
        assert_eq!(p.at, "/contributes/panels/1/qml");
    }
    assert!(!parse(&minimal(), 1).unwrap().has_qml_panels());
}

// parity: PluginManifest.SchemaFailuresNameTheField
#[test]
fn schema_failures_name_the_field() {
    let mut missing = minimal();
    missing.as_object_mut().unwrap().remove("name");
    assert_eq!(problem(&missing, 1).detail, "missing \"name\"");

    for id in [
        "hello",
        "Com.Example",
        "com..example",
        "com.example-",
        "com.exa_mple",
    ] {
        let mut v = minimal();
        v["id"] = json!(id);
        let p = problem(&v, 1);
        assert_eq!(p.kind, ManifestProblemKind::Schema);
        assert_eq!(p.at, "/id");
    }
    for ver in ["1.0", "01.0.0", "1.0.0-", "v1.0.0"] {
        let mut v = minimal();
        v["version"] = json!(ver);
        assert_eq!(problem(&v, 1).at, "/version");
    }
    for main in ["../main.lua", "/main.lua", "main.py", "a\\main.lua"] {
        let mut v = minimal();
        v["main"] = json!(main);
        assert_eq!(problem(&v, 1).at, "/main");
    }
    let mut host = minimal();
    host["permissions"] = json!({"network": {"hosts": ["https://example.com"], "reason": "r"}});
    assert_eq!(problem(&host, 1).at, "/permissions/network/hosts/0");
    let mut extra = minimal();
    extra["colour"] = json!("red");
    assert_eq!(problem(&extra, 1).at, "/colour");
    let mut key = minimal();
    key["publicKey"] = json!(format!("RW{}", "A".repeat(54)));
    assert_eq!(problem(&key, 1).at, "/publicKey");
}

// parity: PluginManifest.MarketplaceFieldsRead
#[test]
fn marketplace_fields_read() {
    let mut v = minimal();
    v["summary"] = json!("Greets every line");
    v["icon"] = json!("media/icon.svg");
    v["screenshots"] = json!([
        {"path": "media/one.png", "caption": "The panel"},
        {"path": "two.jpg", "caption": "Afterwards"}
    ]);
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.summary, "Greets every line");
    assert_eq!(m.icon, "media/icon.svg");
    assert_eq!(m.screenshots[1].caption, "Afterwards");
}

// parity: PluginManifest.MarketplaceFieldsFollowTheSchema
#[test]
fn marketplace_fields_follow_the_schema() {
    let at = |k: &str, val: Value| {
        let mut c = minimal();
        c[k] = val;
        problem(&c, 1).at
    };
    assert_eq!(at("summary", json!("")), "/summary");
    assert_eq!(at("summary", json!("a".repeat(101))), "/summary");
    assert_eq!(at("summary", json!("two\nlines")), "/summary");
    assert_eq!(at("summary", json!("tab\there")), "/summary");
    assert_eq!(at("summary", json!("del\u{007f}")), "/summary");
    for icon in [
        "icon.jpg",
        "icon.PNG",
        "../icon.png",
        "/icon.svg",
        "media/.png",
    ] {
        assert_eq!(at("icon", json!(icon)), "/icon");
    }
    assert_eq!(at("screenshots", json!([])), "/screenshots");
    assert_eq!(
        at("screenshots", json!([{"path": "s.svg", "caption": "c"}])),
        "/screenshots/0/path"
    );
}

// parity: PluginManifest.ANewerApiIsRefusedWithTheNumberItNeeds
#[test]
fn a_newer_api_is_refused_with_the_number_it_needs() {
    let mut v = minimal();
    v["api"] = json!(3);
    let p = problem(&v, 2);
    assert_eq!(p.kind, ManifestProblemKind::NeedsNewerApi);
    assert_eq!(p.needed_api, 3);
    assert!(parse(&v, 3).is_ok());
}

// parity: PluginManifest.RepeatedIdsAndBadDefaultsAreRefused
#[test]
fn repeated_ids_and_bad_defaults_are_refused() {
    let mut v = minimal();
    v["contributes"] = json!({"commands": [{"id": "a", "title": "A"}, {"id": "a", "title": "B"}]});
    let dup = problem(&v, 1);
    assert_eq!(dup.kind, ManifestProblemKind::DuplicateId);
    assert_eq!(dup.at, "/contributes/commands/1/id");

    v["contributes"] = json!({"settings": [{"id": "m", "title": "M", "type": "choice", "options": [{"value": "a", "title": "A"}], "default": "z"}]});
    assert_eq!(problem(&v, 1).kind, ManifestProblemKind::BadDefault);

    v["contributes"] = json!({"settings": [{"id": "n", "title": "N", "type": "number", "default": 0.5, "minimum": 1}]});
    assert_eq!(problem(&v, 1).at, "/contributes/settings/0/default");

    v["contributes"] =
        json!({"settings": [{"id": "n", "title": "N", "type": "integer", "default": 0.5}]});
    assert_eq!(problem(&v, 1).kind, ManifestProblemKind::Schema);
}

// parity: PluginManifest.SecretAndListSettingsRead
#[test]
fn secret_and_list_settings_read() {
    let mut v = minimal();
    v["contributes"] = json!({"settings": [
        {"id": "token", "title": "Token", "type": "secret", "projectable": false},
        {"id": "hosts", "title": "Hosts", "type": "list", "default": ["a", "b"], "maxItems": 3}
    ]});
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.settings[0].setting_type, SettingType::Secret);
    assert!(m.settings[0].secret());
    assert!(m.settings[0].fallback().is_null());
    assert_eq!(m.settings[1].setting_type, SettingType::List);
    assert_eq!(m.settings[1].fallback(), json!(["a", "b"]));

    assert_eq!(
        setting_values(&m, &json!({})),
        json!({"token": null, "hosts": ["a", "b"]})
    );
    assert_eq!(
        setting_values(&m, &json!({"token": "kept", "hosts": ["c"]})),
        json!({"token": null, "hosts": ["c"]})
    );
    assert_eq!(
        setting_values(&m, &json!({"hosts": ["c", "d", "e", "f"]})),
        json!({"token": null, "hosts": ["a", "b"]})
    );
    assert_eq!(
        setting_refusal(&m.settings[0], &json!(4)).as_deref(),
        Some("\u{201C}token\u{201D} takes text")
    );
    assert_eq!(setting_refusal(&m.settings[0], &json!("s3cret")), None);
    assert_eq!(
        setting_refusal(&m.settings[1], &json!("a")).as_deref(),
        Some("\u{201C}hosts\u{201D} takes a list of text")
    );
    assert_eq!(
        setting_refusal(&m.settings[1], &json!(["a", "b", "c", "d"])).as_deref(),
        Some("\u{201C}hosts\u{201D} takes at most 3 items")
    );
}

// parity: PluginManifest.SecretAndListSettingsFollowTheirRules
#[test]
fn secret_and_list_settings_follow_their_rules() {
    let mut rejected_setting = minimal();
    rejected_setting["contributes"] =
        json!({"settings": [{"id": "t", "title": "T", "type": "secret", "default": "x"}]});
    assert_eq!(
        problem(&rejected_setting, 1).kind,
        ManifestProblemKind::Schema
    );
    let mut bad_list = minimal();
    bad_list["contributes"] = json!({"settings": [{"id": "l", "title": "L", "type": "list", "default": ["a", "b"], "maxItems": 1}]});
    assert_eq!(problem(&bad_list, 1).kind, ManifestProblemKind::BadDefault);
}

// parity: PluginManifest.StyleCataloguesAndKaraokePresetsRead
#[test]
fn style_catalogues_and_karaoke_presets_read() {
    let mut v = minimal();
    v["contributes"] = json!({
        "styles": [{"id": "signs", "title": "Signs", "path": "styles/signs.sty"}],
        "karaokePresets": [{"id": "wave", "path": "karaoke/wave.ass"}]
    });
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.styles[0].path, "styles/signs.sty");
    assert_eq!(m.karaoke_presets[0].path, "karaoke/wave.ass");
}

// parity: PluginManifest.DictionariesReadAndALanguageRepeatsNot
#[test]
fn dictionaries_read_and_a_language_repeats_not() {
    let mut v = minimal();
    v["contributes"] = json!({
        "dictionaries": [{"language": "en_GB", "title": "English (UK)", "aff": "dicts/en_GB.aff", "dic": "dicts/en_GB.dic"}]
    });
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.dictionaries[0].language, "en_GB");

    let mut dup_dict = minimal();
    dup_dict["contributes"] = json!({"dictionaries": [
        {"language": "en_GB", "title": "A", "aff": "a.aff", "dic": "a.dic"},
        {"language": "en_GB", "title": "B", "aff": "b.aff", "dic": "b.dic"}
    ]});
    assert_eq!(problem(&dup_dict, 1).kind, ManifestProblemKind::DuplicateId);
}

// parity: PluginManifest.LayoutsRead
#[test]
fn layouts_read() {
    let mut v = minimal();
    v["contributes"] = json!({"layouts": [{"id": "qc", "title": "QC", "path": "layouts/qc.json"}]});
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.layouts[0].path, "layouts/qc.json");
}

// parity: PluginManifest.SnippetsRead
#[test]
fn snippets_read() {
    let mut v = minimal();
    v["contributes"] = json!({
        "snippets": [
            {"id": "fade", "title": "Fade in and out", "prefix": "\\fad", "insert": "\\fad(${1:200},${2:200})$0", "description": "Milliseconds in, then out"},
            {"id": "move", "title": "Move", "prefix": "\\move", "insert": "\\move($1,$2,$3,$4)"},
            {"id": "transform", "title": "Transform", "prefix": "\\t", "insert": "\\t(${1:${2:0},${3:500},}${4:\\blur2})"}
        ]
    });
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.snippets.len(), 3);
    assert_eq!(m.snippets[0].prefix, "\\fad");
    assert_eq!(m.snippets[0].description, "Milliseconds in, then out");
    assert_eq!(m.snippets[1].description, "");

    v["contributes"] = json!({"snippets": [
        {"id": "a", "title": "A", "prefix": "\\a", "insert": "x"},
        {"id": "a", "title": "B", "prefix": "\\b", "insert": "y"}
    ]});
    let dup = problem(&v, 1);
    assert_eq!(dup.kind, ManifestProblemKind::DuplicateId);
    assert_eq!(dup.at, "/contributes/snippets/1/id");
}

// parity: PluginManifest.SnippetsWithBadPrefixesOrStopsAreRefused
#[test]
fn snippets_with_bad_prefixes_or_stops_are_refused() {
    let mut bad_snip = minimal();
    bad_snip["contributes"] = json!({"snippets": [{"id": "s", "title": "S", "prefix": "\\x", "insert": "\\fad(${1:200"}]});
    assert_eq!(problem(&bad_snip, 1).at, "/contributes/snippets/0/insert");

    let mut bad_prefix = minimal();
    bad_prefix["contributes"] =
        json!({"snippets": [{"id": "s", "title": "S", "prefix": "no space", "insert": "x"}]});
    assert_eq!(problem(&bad_prefix, 1).at, "/contributes/snippets/0/prefix");
}

// parity: PluginManifest.ThemesIconThemesAndIconsRead
#[test]
fn themes_icon_themes_and_icons_read() {
    let mut v = minimal();
    v["contributes"] = json!({
        "themes": [{"id": "dusk", "title": "Dusk", "type": "dark", "path": "themes/dusk.json"}],
        "iconThemes": [{"id": "round", "title": "Round", "path": "icons/round"}],
        "icons": [{"id": "spark", "path": "icons/spark.svg"}],
        "commands": [{"id": "glow", "title": "Glow", "icon": "own:spark"}]
    });
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.themes[0].theme_type, "dark");
    assert_eq!(m.icon_themes[0].folder, "icons/round");
    assert_eq!(m.icons[0].path, "icons/spark.svg");
}

// parity: PluginManifest.ThemeAndIconIdsDontRepeat
#[test]
fn theme_and_icon_ids_dont_repeat() {
    let mut dup_theme = minimal();
    dup_theme["contributes"] = json!({"themes": [
        {"id": "a", "title": "A", "type": "dark", "path": "a.json"},
        {"id": "a", "title": "B", "type": "light", "path": "b.json"}
    ]});
    assert_eq!(problem(&dup_theme, 1).at, "/contributes/themes/1/id");
}

// parity: PluginManifest.AnOwnIconMustBeDeclared
#[test]
fn an_own_icon_must_be_declared() {
    let mut unknown_icon = minimal();
    unknown_icon["contributes"] = json!({
        "icons": [{"id": "spark", "path": "spark.svg"}],
        "commands": [{"id": "a", "title": "A", "icon": "own:spark"}, {"id": "b", "title": "B", "icon": "own:gone"}]
    });
    assert_eq!(
        problem(&unknown_icon, 1).detail,
        "names no icon in contributes.icons"
    );
}

// parity: PluginManifest.ADataOnlyPackageHoldsOnlyData
#[test]
fn a_data_only_package_holds_only_data() {
    let good_data = parse(&data_only(r#"{"themes": [{"id": "dusk", "title": "Dusk", "type": "dark", "path": "dusk.json"}], "commands": []}"#), 1).unwrap();
    assert!(good_data.data_only());
    assert_eq!(
        problem(
            &data_only(r#"{"commands": [{"id": "a", "title": "A"}]}"#),
            1
        )
        .detail,
        "needs code, and a data-only package runs none"
    );
    assert_eq!(
        problem(
            &data_only(
                r#"{"settings": [{"id": "s", "title": "S", "type": "boolean", "default": true}]}"#
            ),
            1
        )
        .detail,
        "a data-only package has no settings"
    );
    let mut bad_perm = data_only("{}");
    bad_perm["permissions"] = json!({"network": {"hosts": ["example.com"], "reason": "Fetches"}});
    assert_eq!(
        problem(&bad_perm, 1).detail,
        "a data-only package asks for no permissions"
    );
    let mut bad_tier = data_only("{}");
    bad_tier["tier"] = json!("unrestricted");
    assert_eq!(
        problem(&bad_tier, 1).detail,
        "only a plugin with a Lua main can be unrestricted"
    );
}

// parity: PluginManifest.ANodeReadsItsPortsAndDefaults
#[test]
fn a_node_reads_its_ports_and_defaults() {
    let mut v = minimal();
    v["contributes"] = json!({"nodes": [{
        "id": "zigzag", "title": "Zigzag", "summary": "Moves", "file": "nodes/zigzag.lua",
        "inputs": [{"name": "index", "type": "Number"}, {"name": "height", "type": "Number", "default": 10}],
        "outputs": [{"name": "offset", "type": "Number"}]
    }]});
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.nodes[0].inputs[1].fallback, json!(10));
}

// parity: PluginManifest.ANodesRepeatedPortsAndBadDefaultsAreRefused
#[test]
fn a_nodes_repeated_ports_and_bad_defaults_are_refused() {
    let mut dup_port = minimal();
    dup_port["contributes"] = json!({"nodes": [{
        "id": "n", "title": "N", "file": "n.lua",
        "inputs": [{"name": "x", "type": "Number"}],
        "outputs": [{"name": "x", "type": "Number"}]
    }]});
    assert_eq!(problem(&dup_port, 1).kind, ManifestProblemKind::DuplicateId);

    let mut bad_port_def = minimal();
    bad_port_def["contributes"] = json!({"nodes": [{
        "id": "n", "title": "N", "file": "n.lua",
        "inputs": [{"name": "x", "type": "Number", "default": "abc"}],
        "outputs": [{"name": "y", "type": "Number"}]
    }]});
    assert_eq!(
        problem(&bad_port_def, 1).kind,
        ManifestProblemKind::BadDefault
    );
}

// parity: PluginManifest.AFolderRequestCantTakeThePlacesEveryPluginHas
#[test]
fn a_folder_request_cant_take_the_places_every_plugin_has() {
    let mut reserved = minimal();
    reserved["permissions"] = json!({"files": [
        {"id": "fonts", "title": "Fonts", "reason": "r"},
        {"id": "cache", "title": "Cache", "reason": "r"}
    ]});
    let p = problem(&reserved, 1);
    assert_eq!(p.at, "/permissions/files/1/id");
    assert_eq!(
        p.detail,
        "\u{201C}cache\u{201D} is a place every plugin has"
    );
}

// parity: PluginManifest.TextThatIsNotJsonIsRefused
#[test]
fn text_that_is_not_json_is_refused() {
    assert_eq!(
        parse_manifest("{not json", 1).unwrap_err().kind,
        ManifestProblemKind::NotJson
    );
}

// parity: PluginManifest.VersionsCompareBySemver
#[test]
fn versions_compare_by_semver() {
    assert_eq!(compare_versions("1.0.0", "1.0.1"), Ordering::Less);
    assert_eq!(compare_versions("1.10.0", "1.9.9"), Ordering::Greater);
    assert_eq!(compare_versions("1.0.0+a", "1.0.0+b"), Ordering::Equal);
    assert_eq!(compare_versions("1.0.0-rc.1", "1.0.0"), Ordering::Less);
    assert_eq!(
        compare_versions("1.0.0-alpha", "1.0.0-alpha.1"),
        Ordering::Less
    );
    assert_eq!(compare_versions("1.0.0-2", "1.0.0-10"), Ordering::Less);
    assert_eq!(compare_versions("1.0.0-9", "1.0.0-a"), Ordering::Less);
    assert_eq!(
        compare_versions("1.0.0-beta", "1.0.0-alpha.9"),
        Ordering::Greater
    );
}

// parity: PluginManifest.ListedPermissionsOfTheWrongShapeAreLeftOut
#[test]
fn listed_permissions_of_the_wrong_shape_are_left_out() {
    let bad_p = read_permissions(&json!({"network": {"hosts": "x"}, "files": {}}));
    assert!(bad_p.network_hosts.is_empty());
    assert!(bad_p.files.is_empty());
}

// parity: PluginManifest.AnUpdateAsksForMoreOnlyWhenItAddsAPermission
#[test]
fn an_update_asks_for_more_only_when_it_adds_a_permission() {
    let cur = parse(&minimal(), 1).unwrap();
    let mut next_v = minimal();
    next_v["tier"] = json!("unrestricted");
    next_v["permissions"] = json!({
        "documents.all": "r",
        "vcs.read": "r",
        "background": "r",
        "presence": "r",
        "network": {"hosts": ["cdn.example.com"], "reason": "r"},
        "files": [{"id": "fonts", "title": "Fonts", "writable": true, "reason": "r"}]
    });
    let next = parse(&next_v, 1).unwrap();
    assert!(!permission_increase(&cur, &cur).any());
    let inc = permission_increase(&cur, &next);
    assert!(
        inc.any()
            && inc.unrestricted
            && inc.all_documents
            && inc.vcs_read
            && inc.background
            && inc.presence
    );
    assert_eq!(inc.network_hosts, vec!["cdn.example.com"]);
    assert_eq!(inc.files, vec!["fonts"]);
}

fn manifest_with_programs() -> Value {
    let mut v = minimal();
    v["permissions"] = json!({"programs": "Runs helper"});
    v["contributes"] = json!({
        "commands": [{"id": "count", "title": "%count.title%", "description": "%count.about%"}],
        "programs": [
            {"id": "srv", "title": "Srv", "network": true, "confinement": "lowIntegrity",
             "platforms": {"linux-x64": {"path": "bin/srv", "args": ["--stdio"], "env": {"HOME": "${data}"}},
                           "windows-x64": {"download": {"url": "https://example.com/a.zip", "sha256": "0".repeat(64), "size": 10, "archive": "zip", "entry": "a/srv.exe"}}}},
            {"id": "core", "title": "Core", "api": true, "platforms": {"linux-x64": {"path": "bin/core"}}}
        ]
    });
    v
}

// parity: PluginManifest.ProgramsReadWithTheirPlatforms
#[test]
fn programs_read_with_their_platforms() {
    let m = parse(&manifest_with_programs(), 1).unwrap();
    let srv = m.program("srv").unwrap();
    assert_eq!(srv.confinement, Confinement::LowIntegrity);
    assert!(srv.network);
    assert_eq!(srv.platforms["linux-x64"].path, "bin/srv");
    assert_eq!(
        srv.platforms["windows-x64"]
            .download
            .as_ref()
            .unwrap()
            .archive,
        "zip"
    );
}

// parity: PluginManifest.ProgramsAreRefusedWithoutThePermissionOrInAShapeTheyCantRun
#[test]
fn programs_are_refused_without_the_permission_or_in_a_shape_they_cant_run() {
    let mut no_perm = manifest_with_programs();
    no_perm.as_object_mut().unwrap().remove("permissions");
    assert_eq!(problem(&no_perm, 1).at, "/permissions/programs");

    let mut both = manifest_with_programs();
    both["contributes"]["programs"][0]["platforms"]["linux-x64"]["download"] = json!({
        "url": "https://example.com/a.zip",
        "sha256": "0".repeat(64),
        "size": 10,
        "archive": "zip",
        "entry": "srv"
    });
    assert_eq!(
        problem(&both, 1).at,
        "/contributes/programs/0/platforms/linux-x64"
    );
}

// parity: PluginManifest.MainIsALuaFileAProgramOrNothing
#[test]
fn main_is_a_lua_file_a_program_or_nothing() {
    let mut v = manifest_with_programs();
    v["main"] = json!({"program": "core"});
    assert_eq!(parse(&v, 1).unwrap().main_program, "core");

    v["main"] = json!({"program": "srv"});
    assert_eq!(
        problem(&v, 1).detail,
        "the main program needs \"api\": true"
    );

    v["main"] = json!({"program": "missing"});
    assert_eq!(problem(&v, 1).at, "/main/program");
}

// parity: PluginManifest.AnUpdateAsksAgainForANewProgramOrOneThatGainsTheNetwork
#[test]
fn an_update_asks_again_for_a_new_program_or_one_that_gains_the_network() {
    let cur = parse(&manifest_with_programs(), 1).unwrap();
    let mut next_v = manifest_with_programs();
    next_v["contributes"]["programs"][1]["network"] = json!(true);
    let next = parse(&next_v, 1).unwrap();
    let inc = permission_increase(&cur, &next);
    assert!(inc.any());
    assert_eq!(inc.program_ids, vec!["core"]);
}

// parity: PluginManifest.AnMcpServerNamesADeclaredProgramWithoutTheApi
#[test]
fn an_mcp_server_names_a_declared_program_without_the_api() {
    let mut v = manifest_with_programs();
    v["contributes"]["mcpServers"] = json!([
        {"id": "m", "title": "M", "description": "D", "program": "srv"}
    ]);
    assert!(parse(&v, 1).is_ok());

    v["contributes"]["mcpServers"][0]["program"] = json!("core");
    assert_eq!(problem(&v, 1).at, "/contributes/mcpServers/0/program");
}

// parity: PluginManifest.AnAiToolNamesADeclaredCommandOnceWithSchemasInTheSubset
#[test]
fn an_ai_tool_names_a_declared_command_once_with_schemas_in_the_subset() {
    let mut v = manifest_with_programs();
    v["contributes"]["aiTools"] = json!([{
        "command": "count",
        "description": "%count.about%",
        "mark": "read",
        "parameters": {"type": "object", "additionalProperties": false}
    }]);
    assert_eq!(parse(&v, 1).unwrap().ai_tools[0].command, "count");

    let mut dup = v.clone();
    dup["contributes"]["aiTools"] = json!([
        {"command": "count", "description": "a", "mark": "read", "parameters": {"type": "object", "additionalProperties": false}},
        {"command": "count", "description": "b", "mark": "read", "parameters": {"type": "object", "additionalProperties": false}}
    ]);
    assert_eq!(problem(&dup, 1).kind, ManifestProblemKind::DuplicateId);

    let mut bad_schema = v;
    bad_schema["contributes"]["aiTools"][0]["parameters"] =
        json!({"type": "object", "additionalProperties": false, "if": {}});
    assert_eq!(
        problem(&bad_schema, 1).at,
        "/contributes/aiTools/0/parameters"
    );
}

// parity: PluginManifest.ALanguageServerNamesADeclaredProgramWithoutTheApiAndKeepsItsDefaults
#[test]
fn a_language_server_names_a_declared_program_without_the_api_and_keeps_its_defaults() {
    let mut v = manifest_with_programs();
    v["contributes"]["languageServers"] = json!([
        {"id": "lsp", "title": "LSP", "program": "srv"}
    ]);
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.language_servers[0].language_id, "plaintext");

    v["contributes"]["languageServers"][0]["program"] = json!("core");
    assert_eq!(problem(&v, 1).at, "/contributes/languageServers/0/program");
}

// parity: PluginManifest.AnUpdateAsksAgainForANewMcpServer
#[test]
fn an_update_asks_again_for_a_new_mcp_server() {
    let mut base_v = manifest_with_programs();
    base_v["contributes"]["mcpServers"] = json!([
        {"id": "m", "title": "M", "description": "D", "program": "srv"}
    ]);
    let cur = parse(&base_v, 1).unwrap();
    let mut next_v = base_v;
    next_v["contributes"]["mcpServers"] = json!([
        {"id": "m", "title": "M", "description": "D", "program": "srv"},
        {"id": "m2", "title": "M2", "description": "D2", "program": "srv"}
    ]);
    let inc = permission_increase(&cur, &parse(&next_v, 1).unwrap());
    assert_eq!(inc.mcp_servers, vec!["m2"]);
}

// parity: PluginManifest.MenusStatusItemsAndKeybindingsRead
#[test]
fn menus_status_items_and_keybindings_read() {
    let mut v = minimal();
    v["contributes"] = json!({
        "commands": [{"id": "count", "title": "Count"}],
        "menus": [{"command": "count", "location": "grid.context", "group": "tools"}],
        "statusItems": [{"id": "st", "title": "St", "text": "0", "command": "count"}],
        "keybindings": [{"command": "count", "key": "Ctrl+Shift+K"}]
    });
    let m = parse(&v, 1).unwrap();
    assert_eq!(m.menus[0].location, MenuLocation::Grid);
    assert_eq!(m.status_items[0].command, "count");
    assert_eq!(m.keybindings[0].key, "Ctrl+Shift+K");
}

// parity: PluginManifest.ACommandThatIsntDeclaredIsRefused
#[test]
fn a_command_that_isnt_declared_is_refused() {
    let mut bad_menu = minimal();
    bad_menu["contributes"] =
        json!({"menus": [{"command": "missing", "location": "grid.context"}]});
    assert_eq!(
        problem(&bad_menu, 1).kind,
        ManifestProblemKind::UnknownCommand
    );
}

// parity: PluginManifest.RepeatsInMenusStatusItemsAndKeysAreRefused
#[test]
fn repeats_in_menus_status_items_and_keys_are_refused() {
    let mut dup_key = minimal();
    dup_key["contributes"] = json!({
        "commands": [{"id": "a", "title": "A"}, {"id": "b", "title": "B"}],
        "keybindings": [{"command": "a", "key": "Ctrl+K"}, {"command": "b", "key": "Ctrl+K"}]
    });
    assert_eq!(problem(&dup_key, 1).kind, ManifestProblemKind::DuplicateKey);
}

// parity: PluginManifest.KeysAndConditionsFollowTheSchema
#[test]
fn keys_and_conditions_follow_the_schema() {
    let mut bad_when = minimal();
    bad_when["contributes"] = json!({
        "commands": [{"id": "a", "title": "A", "when": ["unknownCondition"]}]
    });
    assert_eq!(problem(&bad_when, 1).kind, ManifestProblemKind::Schema);

    let mut bad_key = minimal();
    bad_key["contributes"] = json!({
        "commands": [{"id": "a", "title": "A"}],
        "keybindings": [{"command": "a", "key": "not a key"}]
    });
    assert_eq!(problem(&bad_key, 1).kind, ManifestProblemKind::Schema);
}

// parity: PluginManifest.CatalogInAndLocalizeInRespectSizesAndFallbacks
#[test]
fn catalog_in_and_localize_in_respect_sizes_and_fallbacks() {
    let mut v = manifest_with_programs();
    v["contributes"]["aiTools"] = json!([{
        "command": "count",
        "description": "%count.about%",
        "mark": "read",
        "parameters": {"type": "object", "additionalProperties": false}
    }]);
    let m = parse(&v, 1).unwrap();
    let dir = std::env::temp_dir().join(format!("hikari-manifest-loc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("i18n")).unwrap();
    fs::write(
        dir.join("i18n/en.json"),
        r#"{"count.title": "Count", "count.about": "Counts"}"#,
    )
    .unwrap();
    fs::write(dir.join("i18n/ko.json"), r#"{"count.title": "세기"}"#).unwrap();
    let mut loc = m;
    localize_in(&mut loc, &dir, "ko_KR");
    assert_eq!(loc.commands[0].title, "세기");
    assert_eq!(loc.commands[0].description, "Counts");
    assert_eq!(loc.ai_tools[0].description, "Counts");
    let _ = fs::remove_dir_all(&dir);
}

// parity: PluginText.CatalogsFollowTheLanguageThenTheLocale
#[test]
fn catalogs_follow_the_language_then_the_locale() {
    assert_eq!(catalog_files(""), vec!["i18n/en.json"]);
    assert_eq!(
        catalog_files("pt_BR"),
        vec!["i18n/en.json", "i18n/pt.json", "i18n/pt_BR.json"]
    );
    assert_eq!(catalog_files("pl"), vec!["i18n/en.json", "i18n/pl.json"]);
    assert_eq!(text_key("%count.title%"), Some("count.title"));
    assert_eq!(text_key("100%"), None);
    assert_eq!(text_key("%has space%"), None);
    assert_eq!(text_key("%%"), None);
}

// parity: PluginText.LocalizePutsTheCatalogsTextInPlaceAndKeepsTheAisInEnglish
#[test]
fn localize_puts_the_catalogs_text_in_place_and_keeps_the_ais_in_english() {
    let mut v = manifest_with_programs();
    v["contributes"]["aiTools"] = json!([{
        "command": "count",
        "description": "%count.about%",
        "mark": "read",
        "parameters": {"type": "object", "additionalProperties": false}
    }]);
    let mut loc = parse(&v, 1).unwrap();
    let mut en = Catalog::new();
    merge_catalog(
        &mut en,
        r#"{"count.title": "Count", "count.about": "Counts the lines"}"#,
        "i18n/en.json",
    )
    .unwrap();
    let mut ko = en.clone();
    merge_catalog(
        &mut ko,
        r#"{"count.title": "세기", "count.about": "줄을 셉니다"}"#,
        "i18n/ko.json",
    )
    .unwrap();
    localize(&mut loc, &ko, &en);
    assert_eq!(loc.commands[0].title, "세기");
    assert_eq!(loc.commands[0].description, "줄을 셉니다");
    assert_eq!(loc.ai_tools[0].description, "Counts the lines");
}

#[test]
fn min_hikari_version_accepts_stable_semver_and_rejects_prerelease_or_bad_syntax() {
    let mut v = minimal();
    v["hikari"] = json!(">=0.1.0");
    let m = parse(&v, 1).unwrap();
    let expected = MinHikariVersion {
        major: 0,
        minor: 1,
        patch: 0,
    };
    assert_eq!(m.min_hikari, Some(expected));
    assert_eq!(m.required_hikari_version(), Some(expected));
    assert_eq!(expected.requirement_string(), ">=0.1.0");
    assert_eq!(expected.to_string(), "0.1.0");

    v["hikari"] = json!(">=1.12.3");
    let m2 = parse(&v, 1).unwrap();
    assert_eq!(
        m2.required_hikari_version(),
        Some(MinHikariVersion {
            major: 1,
            minor: 12,
            patch: 3,
        })
    );

    for bad in [
        ">=0.1.0-beta.8",
        ">=0.1.0-rc.1",
        ">=0.1.0+build",
        "0.1.0",
        "^0.1.0",
        "~0.1.0",
        ">0.1.0",
        ">=01.0.0",
        ">=0.1",
        "",
    ] {
        v["hikari"] = json!(bad);
        let err = parse(&v, 1).expect_err("invalid hikari requirement must fail");
        assert_eq!(err.kind, ManifestProblemKind::Schema, "bad={bad}");
        assert_eq!(err.at, "/hikari", "bad={bad}");
    }
}

#[test]
fn parse_manifest_for_app_enforces_minimum_hikari_version() {
    let mut v = minimal();
    v["hikari"] = json!(">=0.2.0");
    let raw = v.to_string();

    let err = parse_manifest_for_app(&raw, 1, "0.1.0").unwrap_err();
    assert_eq!(err.kind, ManifestProblemKind::NeedsNewerHikari);
    assert_eq!(err.at, "/hikari");
    assert_eq!(
        err.needed_hikari,
        Some(MinHikariVersion {
            major: 0,
            minor: 2,
            patch: 0,
        })
    );
    assert!(err.detail.contains("0.2.0"));

    let err_beta = parse_manifest_for_app(&raw, 1, "0.2.0-beta.1").unwrap_err();
    assert_eq!(err_beta.kind, ManifestProblemKind::NeedsNewerHikari);

    assert!(parse_manifest_for_app(&raw, 1, "0.2.0").is_ok());
    assert!(parse_manifest_for_app(&raw, 1, "0.2.1").is_ok());
    assert!(parse_manifest_for_app(&raw, 1, "1.0.0").is_ok());

    let mut floor = minimal();
    floor["hikari"] = json!(">=0.0.9");
    let mf = parse(&floor, 1).unwrap();
    assert_eq!(
        mf.required_hikari_version(),
        minimum_version_for_api(1),
        "API 1 floor 0.1.0 wins when declared min_hikari is lower"
    );
}

#[test]
fn panel_icon_follows_panel_then_plugin_then_default_fallback() {
    let mut v = minimal();
    v["icon"] = json!("assets/plugin.svg");
    v["contributes"] = json!({
        "icons": [{"id": "wand", "path": "assets/wand.svg"}],
        "panels": [
            {"id": "role", "title": "Role", "icon": "palette"},
            {"id": "own", "title": "Own", "icon": "own:wand"},
            {"id": "fallback", "title": "Fallback"}
        ]
    });
    let m = parse(&v, 1).unwrap();
    assert_eq!(
        m.panel_icon(&m.panels[0]),
        PanelIcon::Role("palette".into())
    );
    assert_eq!(m.panel_icon(&m.panels[1]), PanelIcon::Own("wand".into()));
    assert_eq!(
        m.panel_icon(&m.panels[2]),
        PanelIcon::PluginIcon("assets/plugin.svg".into())
    );

    let mut no_icon = minimal();
    no_icon["contributes"] = json!({
        "panels": [{"id": "plain", "title": "Plain"}]
    });
    let m2 = parse(&no_icon, 1).unwrap();
    assert_eq!(
        m2.panel_icon(&m2.panels[0]),
        PanelIcon::Role(DEFAULT_PANEL_ICON.into())
    );
}
