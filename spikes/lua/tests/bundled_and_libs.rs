use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_lua_spike::host::{DialogAnswer, DialogValue, LuaHost, RunOutcome};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-lua-spike-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn include_dir() -> PathBuf {
    repo_root().join("Automation/automation/Include")
}

fn autoload_dir() -> PathBuf {
    repo_root().join("Automation/automation/Autoload")
}

fn macro_corpus(name: &str) -> PathBuf {
    repo_root().join("tests/backends/macro-corpus").join(name)
}

fn lua_fixture(name: &str) -> PathBuf {
    repo_root().join("tests/backends/lua-fixtures").join(name)
}

fn read_text(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
        .replace("\r\n", "\n")
}

#[test]
fn bundled_scripts_load_unchanged() {
    let tmp = TempDir::new("autoload");
    let first_party = [
        "macro-1-edgeblur.lua",
        "macro-2-mkfullwitdh.lua",
        "strip-tags.lua",
        "cleantags-autoload.lua",
        "karaoke-auto-leadin.lua",
        "select-overlaps.moon",
        "BezierToText.lua",
        "gradient-factory.lua",
        "skew gradient.lua",
        "fsp-to-pos.lua",
        "a-mo.Aegisub-Motion.moon",
        "l0.DependencyControl.Toolbox.moon",
    ];
    for script in first_party {
        let path = autoload_dir().join(script);
        let host = LuaHost::load_script(&path, &include_dir(), tmp.path())
            .unwrap_or_else(|e| panic!("failed to load {script}: {e}"));
        assert!(!host.macros().is_empty(), "{script} registered no macros");
    }
}

#[test]
fn bundled_macro_bezier_latin_and_thai_match_goldens() {
    let tmp = TempDir::new("bezier");
    let script = autoload_dir().join("BezierToText.lua");

    let mut host =
        LuaHost::load_script(&script, &include_dir(), tmp.path()).expect("load BezierToText.lua");
    let (outcome, out, logs, _) = host.run_macro(
        "Bezier",
        &read_text(&macro_corpus("bezier-latin.ass")),
        true,
    );
    assert_eq!(outcome, RunOutcome::Ok, "logs={logs:?}");
    assert_eq!(out, read_text(&macro_corpus("bezier-latin.out.ass")));

    let (outcome, out, logs, _) =
        host.run_macro("Bezier", &read_text(&macro_corpus("bezier-thai.ass")), true);
    assert_eq!(outcome, RunOutcome::Ok, "logs={logs:?}");
    assert_eq!(out, read_text(&macro_corpus("bezier-thai.out.ass")));
}

#[test]
fn bundled_macro_fsp_matches_goldens_and_cancel() {
    let tmp = TempDir::new("fsp");
    let script = autoload_dir().join("fsp-to-pos.lua");
    let doc = read_text(&macro_corpus("fsp.ass"));
    let macro_name = "Letter spacing to positioned clusters…";

    let mut host =
        LuaHost::load_script(&script, &include_dir(), tmp.path()).expect("load fsp-to-pos.lua");
    host.set_dialog_handler(Box::new(|controls, _, _| {
        let mut values = HashMap::new();
        for c in controls {
            if !c.name.is_empty() {
                values.insert(c.name.clone(), c.value.clone());
            }
        }
        DialogAnswer { pressed: 0, values }
    }));
    let (outcome, out, logs, _) = host.run_macro(macro_name, &doc, true);
    assert_eq!(outcome, RunOutcome::Ok, "logs={logs:?}");
    assert_eq!(out, read_text(&macro_corpus("fsp.out.ass")));
    assert_eq!(
        logs,
        vec!["Lines with \\move or a drawing were left as they are.\n".to_owned()]
    );

    host.set_dialog_handler(Box::new(|controls, _, _| {
        let mut values = HashMap::new();
        for c in controls {
            if c.class == "floatedit" {
                values.insert(c.name.clone(), DialogValue::Float(12.5));
            } else if !c.name.is_empty() {
                values.insert(c.name.clone(), c.value.clone());
            }
        }
        DialogAnswer { pressed: 1, values }
    }));
    let (outcome, out, logs, _) = host.run_macro(macro_name, &doc, true);
    assert_eq!(outcome, RunOutcome::Ok, "logs={logs:?}");
    assert_eq!(out, read_text(&macro_corpus("fsp-value.out.ass")));

    host.set_dialog_handler(Box::new(|_, _, _| DialogAnswer {
        pressed: 2,
        values: HashMap::new(),
    }));
    let (outcome, _, _, _) = host.run_macro(macro_name, &doc, false);
    assert_eq!(outcome, RunOutcome::Cancelled);
}

#[test]
fn bundled_macros_edgeblur_strip_cleantags_overlaps_and_skew() {
    let tmp = TempDir::new("misc-macros");
    let doc = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
        "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, ",
        "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,,{\\b1}{\\b0}Hello\n",
        "Dialogue: 0,0:00:02.00,0:00:05.00,Default,,0,0,0,,World\n",
    );

    let mut edge = LuaHost::load_script(
        &autoload_dir().join("macro-1-edgeblur.lua"),
        &include_dir(),
        tmp.path(),
    )
    .expect("load edgeblur");
    let edge_name = edge.macros()[0].name.clone();
    let (outcome, out, _, _) = edge.run_macro(&edge_name, doc, true);
    assert_eq!(outcome, RunOutcome::Ok);
    assert!(out.contains("{\\be1}"), "edgeblur output:\n{out}");

    let mut strip = LuaHost::load_script(
        &autoload_dir().join("strip-tags.lua"),
        &include_dir(),
        tmp.path(),
    )
    .expect("load strip-tags");
    let strip_name = strip.macros()[0].name.clone();
    let (outcome, out, _, _) = strip.run_macro(&strip_name, doc, true);
    assert_eq!(outcome, RunOutcome::Ok);
    assert!(out.contains(",,Hello\n"), "strip-tags output:\n{out}");

    let mut clean = LuaHost::load_script(
        &autoload_dir().join("cleantags-autoload.lua"),
        &include_dir(),
        tmp.path(),
    )
    .expect("load cleantags");
    let clean_name = clean.macros()[0].name.clone();
    let (outcome, out, _, _) = clean.run_macro(&clean_name, doc, true);
    assert_eq!(outcome, RunOutcome::Ok);
    assert!(out.contains("{\\b1\\b0}Hello"), "cleantags output:\n{out}");

    let mut overlaps = LuaHost::load_script(
        &autoload_dir().join("select-overlaps.moon"),
        &include_dir(),
        tmp.path(),
    )
    .expect("load select-overlaps.moon");
    let ov_name = overlaps.macros()[0].name.clone();
    let (outcome, _, _, sel) = overlaps.run_macro(&ov_name, doc, true);
    assert_eq!(outcome, RunOutcome::Ok);
    assert!(
        !sel.is_empty(),
        "select-overlaps must select overlapping line"
    );

    let skew_doc = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n",
        "[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
        "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, ",
        "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 854 284 l 860 284 1168 447 1160 447)\\1c&H130EE2&}Skew {\\1c&H20FFFF&}gradient {\\1c&HDAFDFF&}test\n",
    );
    let mut skew = LuaHost::load_script(
        &autoload_dir().join("skew gradient.lua"),
        &include_dir(),
        tmp.path(),
    )
    .expect("load skew gradient.lua");
    let skew_name = skew.macros()[0].name.clone();
    let (outcome, out, logs, _) = skew.run_macro(&skew_name, skew_doc, true);
    assert_eq!(outcome, RunOutcome::Ok, "logs={logs:?}");
    let dialogue_count = out.lines().filter(|l| l.starts_with("Dialogue:")).count();
    assert!(
        dialogue_count > 2,
        "skew gradient should emit gradient strips, got {dialogue_count} dialogues"
    );
}

#[test]
fn lua_library_natives_fixture() {
    let tmp = TempDir::new("natives");
    let mut host = LuaHost::load_script(&lua_fixture("natives.lua"), &include_dir(), tmp.path())
        .expect("load natives.lua");
    let minimal_doc = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,hi\n";

    let mut run_logs = |name: &str| {
        let (outcome, _, logs, _) = host.run_macro(name, minimal_doc, true);
        assert_eq!(outcome, RunOutcome::Ok, "{name}: logs={logs:?}");
        logs
    };

    assert_eq!(
        run_logs("Regex"),
        vec![
            "Hello World,Hello,World,1,5",
            "a#b#c#",
            "a#b#c333",
            "true",
            "4",
            "false,true",
        ]
    );
    assert_eq!(run_logs("RegexTraced"), vec!["0"]);
    assert_eq!(run_logs("Unicode"), vec!["STRASSE,àéî,strasse", "3,26085"]);
    assert_eq!(
        run_logs("Graphemes"),
        vec!["กิ|น|น้ำ,e\u{0301}|a,", "👨‍👩‍👧|!,🇹🇭|🇯🇵|🇹", "1 2 1,1 1,3 2", "1",]
    );
    assert_eq!(
        run_logs("GraphemesFallback"),
        vec!["true,กิ|น|น้ำ,e\u{0301}|a", "👨‍👩‍👧|!,3 2"]
    );
    #[cfg(has_lua_cmodules)]
    {
        assert_eq!(run_logs("Lpeg"), vec!["4,0.10"]);
        assert_eq!(run_logs("Luabins"), vec!["true,1,two,3"]);
    }
    assert_eq!(
        run_logs("Lfs"),
        vec![
            "true",
            "directory,nil",
            "true",
            "file,0,nil",
            "a.txt",
            "nil,nil",
            "2,nil,string",
            "true,function",
            "true",
        ]
    );
    assert_eq!(run_logs("Util"), vec!["true,true,true,true,1"]);
}

#[test]
fn lua_library_luajit_build_and_moonscript_and_assfoundation() {
    let tmp = TempDir::new("libs");
    let minimal_doc = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";

    let mut lj = LuaHost::load_script(&lua_fixture("luajit-build.lua"), &include_dir(), tmp.path())
        .expect("load luajit-build.lua");
    let (outcome, _, logs, _) = lj.run_macro("Show", minimal_doc, true);
    assert_eq!(outcome, RunOutcome::Ok);
    let expected_has_buffer = if cfg!(feature = "vendored") {
        "true"
    } else {
        "false"
    };
    assert_eq!(
        logs,
        vec![format!("function,true,true,{expected_has_buffer},true")]
    );

    let mut moon =
        LuaHost::load_script(&lua_fixture("moon-macro.moon"), &include_dir(), tmp.path())
            .expect("load moon-macro.moon");
    let (outcome, _, logs, _) = moon.run_macro("Moon", minimal_doc, true);
    assert_eq!(outcome, RunOutcome::Ok);
    assert_eq!(logs, vec!["moon ran 2,4,6"]);
    let (outcome, _, _, _) = moon.run_macro("Moon error", minimal_doc, true);
    match outcome {
        RunOutcome::Failed(msg) => assert!(msg.contains("moon failure"), "msg={msg}"),
        other => panic!("expected Failed, got {other:?}"),
    }

    let mut assf = LuaHost::load_script(
        &lua_fixture("assf-default-tags.lua"),
        &include_dir(),
        tmp.path(),
    )
    .expect("load assf-default-tags.lua");
    let make_doc = |rx: i32, ry: i32| {
        format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: {rx}\nPlayResY: {ry}\n\n\
             [V4+ Styles]\n\
             Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
             Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
             Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
             Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
             [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,100,,two\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{{\\an7}}three\n"
        )
    };
    let (outcome, _, mut logs_hd, _) = assf.run_macro("Defaults", &make_doc(1280, 720), true);
    assert_eq!(outcome, RunOutcome::Ok, "logs={logs_hd:?}");
    logs_hd.sort();
    assert_eq!(
        logs_hd,
        vec![
            "one 640,710 clip 1280,720",
            "three 10,10 clip 1280,720",
            "two 640,620 clip 1280,720",
        ]
    );

    let (outcome, _, mut logs_sd, _) = assf.run_macro("Defaults", &make_doc(640, 360), true);
    assert_eq!(outcome, RunOutcome::Ok, "logs={logs_sd:?}");
    logs_sd.sort();
    assert_eq!(
        logs_sd,
        vec![
            "one 320,350 clip 640,360",
            "three 10,10 clip 640,360",
            "two 320,260 clip 640,360",
        ]
    );

    let lib_ok: bool = assf
        .eval_lua(
            r#"
            local json = require("json")
            require("cleantags")
            local Yutils = require("Yutils")
            local util = require("aegisub.util")
            local decoded = json.decode('{"a":1,"b":[2,3]}')
            local cleaned = cleantags("{\\b1}{\\b0}hi")
            local x0, y0, x1, y1 = Yutils.shape.bounding("m 0 0 l 100 0 100 50 0 50")
            local hr, hg, hb = util.HSL_to_RGB(0, 1, 0.5)
            return decoded.a == 1 and decoded.b[2] == 3
                and cleaned == "{\\b1\\b0}hi"
                and x0 == 0 and y0 == 0 and x1 == 100 and y1 == 50
                and hr == 255 and hg == 0 and hb == 0
            "#,
        )
        .expect("library smoke eval");
    assert!(lib_ok, "bundled library smoke check failed");
}
