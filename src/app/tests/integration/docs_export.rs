#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_api::{
    API_VERSION, Api, OrderedJson, api_reference, lua_annotations, node_catalogue,
    reference_markdown, typescript_types,
};
use hikari_hotkeys::{
    default_hotkeys, hotkey_actions, hotkey_id_of, hotkey_name, hotkey_window_name,
    hotkey_window_of, is_retired_hotkey, qt_keys_of_accel,
};
use hikari_settings::{
    Defaults, Hub, SETTING_DEFINITIONS, SettingValue, WindowId, find_setting,
    options_binding_shown, options_bindings,
};
use hikari_shell::{guide_links, guide_surface_name};
use serde_json::{Value, json};

const ALL_FILES: [&str; 8] = [
    "meta.json",
    "commands.json",
    "settings.json",
    "guide-links.json",
    "api.json",
    "api.md",
    "hikari.lua",
    "hikari.d.ts",
];

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hikari-docs-export-{label}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn hikarisub_bin() -> &'static str {
    env!("CARGO_BIN_EXE_hikarisub")
}

fn run_export_docs(out_dir: &Path) {
    let output = Command::new(hikarisub_bin())
        .arg("--export-docs")
        .arg(out_dir)
        .output()
        .expect("run hikarisub --export-docs");
    assert!(
        output.status.success(),
        "hikarisub --export-docs failed (status {:?}):\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn read_bytes(dir: &Path, name: &str) -> Vec<u8> {
    fs::read(dir.join(name)).unwrap_or_else(|e| panic!("read {name}: {e}"))
}

fn read_json(dir: &Path, name: &str) -> Value {
    let bytes = read_bytes(dir, name);
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn setting_value_to_json(val: &SettingValue) -> Value {
    match val {
        SettingValue::Bool(b) => Value::Bool(*b),
        SettingValue::Int(n) => Value::Number((*n).into()),
        SettingValue::Text(s) => Value::String(s.clone()),
        SettingValue::List(items) => {
            Value::Array(items.iter().cloned().map(Value::String).collect())
        }
    }
}

fn pretty_ordered(value: &OrderedJson) -> String {
    fn write_val(value: &OrderedJson, indent: usize, out: &mut String) {
        use std::fmt::Write as _;
        match value {
            OrderedJson::Null => out.push_str("null"),
            OrderedJson::Bool(true) => out.push_str("true"),
            OrderedJson::Bool(false) => out.push_str("false"),
            OrderedJson::Int(n) => {
                let _ = write!(out, "{n}");
            }
            OrderedJson::Float(f) => {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    let _ = write!(out, "{f:.1}");
                } else {
                    let _ = write!(out, "{f}");
                }
            }
            OrderedJson::String(s) => {
                out.push_str(&serde_json::to_string(s).expect("escape"));
            }
            OrderedJson::Array(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push_str("[\n");
                let next = indent + 2;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    for _ in 0..next {
                        out.push(' ');
                    }
                    write_val(item, next, out);
                }
                out.push('\n');
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push(']');
            }
            OrderedJson::Object(members) => {
                if members.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{\n");
                let next = indent + 2;
                for (i, (k, v)) in members.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    for _ in 0..next {
                        out.push(' ');
                    }
                    out.push_str(&serde_json::to_string(k).expect("escape"));
                    out.push_str(": ");
                    write_val(v, next, out);
                }
                out.push('\n');
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    write_val(value, 0, &mut out);
    out.push('\n');
    out
}

#[test]
fn export_docs_cli_writes_deterministic_artifacts_headlessly() {
    let out = temp_dir("switch");
    let home = out.join("home");
    let ran_agent = out.join("ran-claude");

    #[cfg(unix)]
    let extra_path = {
        use std::os::unix::fs::PermissionsExt as _;
        let bin_dir = out.join("bin");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        let claude = bin_dir.join("claude");
        fs::write(
            &claude,
            format!("#!/bin/sh\n: > '{}'\necho 2.1.0\n", ran_agent.display()),
        )
        .expect("write claude stub");
        let mut perms = fs::metadata(&claude).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&claude, perms).expect("chmod");
        let existing = std::env::var("PATH").unwrap_or_default();
        format!("{}:{existing}", bin_dir.display())
    };

    for folder in ["docs", "again"] {
        let mut cmd = Command::new(hikarisub_bin());
        cmd.arg("--export-docs")
            .arg(out.join(folder))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("QT_QPA_PLATFORM")
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"));
        #[cfg(unix)]
        cmd.env("PATH", &extra_path);
        let status = cmd.output().expect("run hikarisub --export-docs");
        assert!(
            status.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&status.stderr)
        );
    }

    let dir = out.join("docs");
    for name in ALL_FILES {
        let a = read_bytes(&dir, name);
        assert!(!a.is_empty(), "{name} should not be empty");
        let again = read_bytes(&out.join("again"), name);
        assert_eq!(a, again, "{name} differed between two exports");
        if name.ends_with(".json") {
            let parsed: Value = serde_json::from_slice(&a).expect("valid json");
            assert!(parsed.is_object(), "{name} must be a JSON object");
        }
    }
    assert!(!home.join("config/HikariSub/settings.toml").exists());
    assert!(!ran_agent.exists(), "--export-docs ran the Claude Code CLI");

    let missing_arg = Command::new(hikarisub_bin())
        .arg("--export-docs")
        .output()
        .expect("run missing arg");
    assert_eq!(missing_arg.status.code(), Some(2));

    let meta = read_json(&dir, "meta.json");
    assert_eq!(meta["schema"].as_u64(), Some(1));
    assert_eq!(meta["application"].as_str(), Some("HikariSub"));
    assert_eq!(meta["site"].as_str(), Some("https://hikarisub.org"));
    let version = meta["version"].as_str().expect("version");
    assert!(version.starts_with(env!("CARGO_PKG_VERSION")));
    let commit = meta["commit"].as_str().expect("commit");
    assert_eq!(commit.len(), 40);
    assert!(
        commit
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );
    assert_ne!(
        commit, "0000000000000000000000000000000000000000",
        "meta.json commit must embed the real git SHA"
    );
    assert_eq!(meta["files"].as_array().map(Vec::len), Some(7));
    assert_eq!(meta["api"].as_i64(), Some(API_VERSION));

    let reference = read_json(&dir, "api.json");
    assert_eq!(reference["version"].as_i64(), Some(API_VERSION));
    assert_eq!(
        reference["operations"].as_array().map(Vec::len),
        Some(Api::registry().operations().len())
    );
    let exported_nodes = reference["nodes"].as_array().expect("api.json nodes array");
    let live_nodes = node_catalogue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .to_json(None);
    assert_eq!(exported_nodes.len(), live_nodes.len());
    let exported_ids: Vec<&str> = exported_nodes
        .iter()
        .map(|n| n["id"].as_str().expect("node id"))
        .collect();
    let live_ids: Vec<&str> = live_nodes
        .iter()
        .map(|n| n["id"].as_str().expect("live node id"))
        .collect();
    assert_eq!(exported_ids, live_ids);
    assert!(
        exported_ids.contains(&"textures.image"),
        "exported api.json must include textures.image"
    );
    assert_eq!(
        read_bytes(&dir, "api.json"),
        pretty_ordered(&api_reference()).into_bytes()
    );
    assert_eq!(
        read_bytes(&dir, "api.md"),
        reference_markdown(&api_reference()).into_bytes()
    );
    assert_eq!(
        read_bytes(&dir, "hikari.lua"),
        lua_annotations(&api_reference()).into_bytes()
    );
    assert_eq!(
        read_bytes(&dir, "hikari.d.ts"),
        typescript_types(&api_reference()).into_bytes()
    );

    let guide = read_json(&dir, "guide-links.json");
    assert_eq!(guide["home"].as_str(), Some("/en/docs"));
    let links = guide["links"].as_array().expect("links");
    assert_eq!(links.len(), guide_links().len());
    for (o, link) in links.iter().zip(guide_links().iter()) {
        assert_eq!(o["kind"].as_str(), Some(guide_surface_name(link.kind)));
        assert_eq!(o["id"].as_str(), Some(link.id));
        assert_eq!(o["path"].as_str(), Some(link.path));
    }

    let _ = fs::remove_dir_all(&out);
}

#[test]
fn export_docs_commands_and_menus_match_live_registries() {
    let dir = temp_dir("commands");
    run_export_docs(&dir);
    let commands = read_json(&dir, "commands.json")["commands"]
        .as_array()
        .expect("commands array")
        .clone();

    let mut by_id: BTreeMap<i32, Value> = BTreeMap::new();
    let mut previous = -1;
    for c in commands {
        let id = c["id"].as_i64().expect("id") as i32;
        assert!(!by_id.contains_key(&id), "duplicate command id {id}");
        assert!(id > previous, "commands must be sorted by id");
        previous = id;
        by_id.insert(id, c);
    }

    let mut listed = 0usize;
    for action in hotkey_actions() {
        let name = hotkey_name(action.id).unwrap_or("");
        if name.is_empty() || is_retired_hotkey(action.id) {
            assert!(
                !by_id.contains_key(&action.id),
                "retired/unnamed {}",
                action.symbol
            );
            continue;
        }
        listed += 1;
        let c = by_id
            .get(&action.id)
            .unwrap_or_else(|| panic!("missing command {}", action.symbol));
        assert_eq!(c["symbol"].as_str(), Some(action.symbol));
        assert_eq!(c["name"].as_str(), Some(name));
        assert_eq!(
            c["context"].as_str(),
            Some(hotkey_window_name(hotkey_window_of(action.id)))
        );
    }
    assert_eq!(by_id.len(), listed);

    let mut bound = 0usize;
    for (key, hotkey) in default_hotkeys() {
        if hotkey.accel.is_empty() || !by_id.contains_key(&key.id) {
            continue;
        }
        bound += 1;
        let expected = json!({
            "context": hotkey_window_name(key.window),
            "keys": qt_keys_of_accel(&hotkey.accel),
        });
        let keys = by_id[&key.id]["defaultKeys"]
            .as_array()
            .expect("defaultKeys");
        assert!(
            keys.contains(&expected),
            "missing default key for {}",
            key.id
        );
    }
    let exported: usize = by_id
        .values()
        .map(|c| c["defaultKeys"].as_array().map_or(0, Vec::len))
        .sum();
    assert_eq!(exported, bound);

    let help_id = hotkey_id_of("GLOBAL_HELP").expect("GLOBAL_HELP id");
    let help = &by_id[&help_id];
    assert_eq!(help["id"].as_i64(), Some(5112));
    assert_eq!(help["name"].as_str(), Some("User guide"));
    assert_eq!(
        help["defaultKeys"],
        json!([{ "context": "Global", "keys": "F1" }])
    );
    assert_eq!(help["menus"], json!(["Help > User guide"]));

    let mut menus: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in by_id.values() {
        let sym = c["symbol"].as_str().expect("symbol").to_owned();
        for m in c["menus"].as_array().expect("menus") {
            menus
                .entry(sym.clone())
                .or_default()
                .push(m.as_str().expect("menu path").to_owned());
        }
    }

    assert_eq!(
        menus.get("GLOBAL_SAVE_SUBS"),
        Some(&vec!["File > Save".to_owned()])
    );
    assert!(
        menus
            .get("GLOBAL_OPEN_ASS_PROPERTIES")
            .is_some_and(|v| v.iter().any(|s| s == "Subtitles > Script properties"))
    );
    assert!(!menus.contains_key("GLOBAL_CONVERT_TO_SRT"));
    assert!(
        menus
            .get("GRID_INSERT_BEFORE")
            .is_some_and(|v| v.iter().any(|s| s == "Grid menu > Insert > Before"))
    );
    assert!(
        menus
            .get("GRID_DUPLICATE_LINES")
            .is_some_and(|v| v.iter().any(|s| s == "Grid menu > Duplicate lines"))
    );
    assert_eq!(
        menus.get("GRID_SET_NEW_FPS"),
        Some(&vec!["Subtitles > Set FPS > Set new FPS…".to_owned()])
    );
    assert_eq!(
        menus.get("GRID_SUBS_FROM_MKV"),
        Some(&vec!["File > Import subtitles from MKV…".to_owned()])
    );
    assert!(
        menus
            .get("GRID_FILTER")
            .is_some_and(|v| v.iter().any(|s| s == "Grid options > Filtering > Filter"))
    );
    assert!(
        menus
            .get("GRID_HIDE_LAYER")
            .is_some_and(|v| v.iter().any(|s| s == "Grid header menu > Layer"))
    );
    assert_eq!(
        menus.get("GRID_FILTER_IGNORE_IN_ACTIONS"),
        Some(&vec![
            "Grid options > Ignore filtering in some actions".to_owned()
        ])
    );

    for places in menus.values() {
        for place in places {
            assert!(!place.contains('\t') && !place.contains('&'), "{place}");
            assert!(place.contains(" > "), "{place}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_docs_settings_schema_matches_definitions_and_options() {
    let dir = temp_dir("settings");
    run_export_docs(&dir);
    let doc = read_json(&dir, "settings.json");

    let pages: BTreeSet<String> = doc["pages"]
        .as_array()
        .expect("pages")
        .iter()
        .map(|p| p["id"].as_str().expect("page id").to_owned())
        .collect();
    assert!(pages.contains("general") && pages.contains("appearance"));

    let hub = Hub::new(Defaults::default());
    let mut by_key: BTreeMap<String, Value> = BTreeMap::new();
    for s in doc["settings"].as_array().expect("settings") {
        let key = s["key"].as_str().expect("key").to_owned();
        assert!(!by_key.contains_key(&key), "duplicate setting {key}");
        let def = find_setting(&key).unwrap_or_else(|| panic!("unknown setting {key}"));
        assert!(
            pages.contains(s["page"].as_str().expect("page")),
            "unknown page for {key}"
        );
        assert!(!s["label"].as_str().unwrap_or_default().is_empty(), "{key}");
        assert!(
            !s["section"].as_str().unwrap_or_default().is_empty(),
            "{key}"
        );
        if key != "program.tabTextMaxChars" {
            assert_eq!(
                s["default"],
                setting_value_to_json(&hub.value(def, WindowId(0))),
                "default mismatch for {key}"
            );
        }
        by_key.insert(key, s.clone());
    }

    for binding in options_bindings() {
        let shown = options_binding_shown(binding.setting);
        assert_eq!(
            by_key.contains_key(binding.setting),
            shown,
            "binding {}",
            binding.setting
        );
        if !binding.size_setting.is_empty() {
            assert_eq!(
                by_key.contains_key(binding.size_setting),
                shown,
                "size_setting {}",
                binding.size_setting
            );
        }
    }

    for key in [
        "appearance.theme",
        "appearance.followSystem",
        "appearance.titleBar",
        "program.font",
        "program.fontSize",
    ] {
        assert!(by_key.contains_key(key), "missing {key}");
    }

    let usage = &by_key["privacy.usageData"];
    assert_eq!(usage["label"].as_str(), Some("Send anonymous usage data"));
    assert_eq!(usage["page"].as_str(), Some("updates"));
    assert_eq!(usage["section"].as_str(), Some("Privacy"));
    assert_eq!(usage["default"], Value::Bool(true));
    assert!(
        usage["hint"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Which features are used")
    );

    for def in SETTING_DEFINITIONS {
        if def.id.starts_with("appearance.") {
            assert!(by_key.contains_key(def.id), "missing {}", def.id);
        }
    }

    assert_eq!(
        by_key["appearance.accents"]["label"].as_str(),
        Some("Accent")
    );
    assert!(
        !by_key["appearance.accents"]["values"]
            .as_array()
            .expect("accent values")
            .is_empty()
    );
    assert_eq!(
        by_key["appearance.colours"]["section"].as_str(),
        Some("UI colours")
    );
    let dark_pair = by_key["appearance.darkTheme"]["values"]
        .as_array()
        .expect("darkTheme values");
    assert_eq!(dark_pair.len(), 1);
    assert_eq!(dark_pair[0]["value"].as_str(), Some("dark"));

    assert!(!by_key.contains_key("video.playbackPlayer"));
    let provider = &by_key["video.subtitleProvider"];
    assert_eq!(provider["label"].as_str(), Some("Subtitle display filter"));
    assert_eq!(
        provider["values"][1]["label"].as_str(),
        Some("vsfiltermod_textsub (slow; only for VSFilterMod tags)")
    );
    assert!(!by_key.contains_key("audio.outputHostApi"));

    let tabs = &by_key["program.tabTextMaxChars"];
    assert_eq!(tabs["page"].as_str(), Some("general"));
    assert_eq!(tabs["section"].as_str(), Some("Tabs"));
    assert_eq!(tabs["label"].as_str(), Some("Tab name length"));
    assert_eq!(tabs["control"].as_str(), Some("number"));
    assert_eq!(tabs["min"].as_i64(), Some(20));
    assert_eq!(tabs["max"].as_i64(), Some(150));
    assert_eq!(tabs["default"].as_i64(), Some(40));
    assert_eq!(
        tabs["hint"].as_str(),
        Some("Number of tab name characters. Range from 20 to 150")
    );

    let language = &by_key["program.language"];
    assert_eq!(language["control"].as_str(), Some("choice"));
    assert_eq!(
        language["values"][0],
        json!({ "value": "en", "label": "English" })
    );
    assert_eq!(
        by_key["subtitles.openInNewTab"]["control"].as_str(),
        Some("check")
    );
    let _ = fs::remove_dir_all(&dir);
}
