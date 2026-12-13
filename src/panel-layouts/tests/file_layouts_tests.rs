use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_ass::load_ass;
use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_document::{Command, Document};
use hikari_i18n::I18n;
use hikari_panel_layouts::arrangement::{LayoutPoint, WorkspaceArrangement};
use hikari_panel_layouts::presets::{PRESET_EDITING, PRESET_TIMING};
use hikari_panel_layouts::workspace_layout::{
    DockHostModel, FileLayoutCoordinator, read_document_file_layout,
};
use hikari_settings::tiers::Tier;
use hikari_workspace::{Session, SessionTab};
use serde_json::{Value, json};

const K_ASS: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-file-layouts-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn en_i18n() -> I18n {
    I18n::bundled()
}

fn start_coord(tmp: &TempDir, recovery: Option<PathBuf>) -> FileLayoutCoordinator {
    let mut coord = FileLayoutCoordinator::new(
        Some(tmp.file("layout.json")),
        Some(tmp.file("layouts.json")),
        recovery,
        en_i18n(),
    );
    coord.layouts.capture_default();
    coord.layouts.restore_saved();
    coord
}

fn file_layout_no_video_floating_audio() -> Vec<u8> {
    let mut host = DockHostModel::new(0);
    host.set_open("Video", false);
    host.set_floating("Audio", true);
    WorkspaceArrangement::new(PRESET_TIMING, host.serialize_payload()).serialise_for_file()
}

fn refusal_base() -> Vec<u8> {
    file_layout_no_video_floating_audio()
}

fn ass_with_layout(encoded: &[u8]) -> Vec<u8> {
    let mut out = K_ASS.as_bytes().to_vec();
    out.extend_from_slice(b"\n[Hikari]\nLayout=");
    out.extend_from_slice(encoded);
    out.push(b'\n');
    out
}

fn layout_line_of(bytes: &[u8]) -> Option<Vec<u8>> {
    let loaded = load_ass(bytes);
    let doc = Document::new(loaded.document);
    read_document_file_layout(&doc)
}

fn open_bad_and_verify_copy(tmp: &TempDir, name: &str, bad_layout: &[u8]) {
    let mut coord = start_coord(tmp, None);
    let seed = tmp.file("seed.ass");
    fs::write(&seed, K_ASS).unwrap();
    coord.open_file(&seed, false).unwrap();
    coord.layouts.host_mut().set_open("Audio", false);

    let bad = tmp.file(name);
    fs::write(&bad, ass_with_layout(bad_layout)).unwrap();
    coord.open_file(&bad, false).unwrap();
    // Unusable file arrangement falls back to the new-tab rule (copying current tab).
    assert!(!coord.layouts.host().is_open("Audio"));
    assert!(coord.last_file_notice().is_some());
}

fn top_left(obj: &Value) -> LayoutPoint {
    LayoutPoint::new(
        obj["geometry"]["x"].as_i64().unwrap() as i32,
        obj["geometry"]["y"].as_i64().unwrap() as i32,
    )
}

// parity: FileLayoutsTest::theFileFormHasNoScreenPositions
#[test]
fn the_file_form_has_no_screen_positions() {
    let i18n = en_i18n();
    let payload = json!({
        "serializationVersion": 3,
        "mainWindows": [{
            "uniqueName": "Classic",
            "geometry": {"x": 300, "y": 200, "width": 1200, "height": 800},
            "normalGeometry": {"x": 300, "y": 200, "width": 1200, "height": 800},
            "screenIndex": 1,
            "screenSize": {"width": 2560, "height": 1440},
            "multiSplitterLayout": {
                "frames": {},
                "layout": {"isContainer": true, "isVisible": true, "orientation": 1, "children": []}
            }
        }],
        "floatingWindows": [{
            "parentIndex": 0,
            "parentMainWindowName": "Classic",
            "geometry": {"x": 500, "y": 260, "width": 400, "height": 300},
            "normalGeometry": {"x": 500, "y": 260, "width": 400, "height": 300},
            "screenIndex": 1,
            "screenSize": {"width": 2560, "height": 1440},
            "multiSplitterLayout": {
                "frames": {},
                "layout": {"isContainer": true, "isVisible": true, "orientation": 1, "children": []}
            }
        }],
        "allDockWidgets": [
            {"uniqueName": "Audio", "lastPosition": {"lastFloatingGeometry": {"x": 320, "y": 210, "width": 10, "height": 10}, "placeholders": []}},
            {"uniqueName": "Video", "lastPosition": {"lastFloatingGeometry": {"x": 0, "y": 0, "width": 0, "height": 0}, "placeholders": []}}
        ],
        "screenInfo": [{"index": 1, "name": "DP-1", "geometry": {"x": 1920, "y": 0, "width": 2560, "height": 1440}}]
    });
    let arrangement =
        WorkspaceArrangement::new(PRESET_TIMING, serde_json::to_vec(&payload).unwrap());
    let text = arrangement.serialise_for_file();
    assert!(!text.contains(&b':') && !text.contains(&b'\n'));

    let env: Value = serde_json::from_slice(&b64_decode(&text).unwrap()).unwrap();
    assert_eq!(env["preset"], PRESET_TIMING);
    let written = &env["payload"];
    assert!(written.get("screenInfo").is_none());
    let main = &written["mainWindows"][0];
    assert!(main.get("screenIndex").is_none() && main.get("screenSize").is_none());
    assert_eq!(
        main["geometry"],
        json!({"x": 0, "y": 0, "width": 1200, "height": 800})
    );
    assert_eq!(main["normalGeometry"]["x"], 0);
    let floating = &written["floatingWindows"][0];
    assert!(floating.get("screenIndex").is_none() && floating.get("screenSize").is_none());
    assert_eq!(top_left(floating), LayoutPoint::new(200, 60));
    assert_eq!(
        written["allDockWidgets"][0]["lastPosition"]["lastFloatingGeometry"]["x"],
        20
    );
    assert_eq!(
        written["allDockWidgets"][0]["lastPosition"]["lastFloatingGeometry"]["y"],
        10
    );
    assert_eq!(
        written["allDockWidgets"][1]["lastPosition"]["lastFloatingGeometry"]["x"],
        0
    );

    let read = WorkspaceArrangement::parse_from_file(&text, LayoutPoint::new(10, 20), &i18n)
        .expect("parse_from_file");
    assert_eq!(read.preset, PRESET_TIMING);
    let placed: Value = serde_json::from_slice(&read.payload).unwrap();
    assert_eq!(
        top_left(&placed["mainWindows"][0]),
        LayoutPoint::new(10, 20)
    );
    assert_eq!(
        top_left(&placed["floatingWindows"][0]),
        LayoutPoint::new(210, 80)
    );
    assert_eq!(
        placed["allDockWidgets"][0]["lastPosition"]["lastFloatingGeometry"]["x"],
        30
    );

    let mut maximized = payload;
    maximized["mainWindows"][0]["geometry"] =
        json!({"x": 0, "y": 0, "width": 2560, "height": 1440});
    let max_text =
        WorkspaceArrangement::new(PRESET_TIMING, serde_json::to_vec(&maximized).unwrap())
            .serialise_for_file();
    let max_env: Value = serde_json::from_slice(&b64_decode(&max_text).unwrap()).unwrap();
    assert_eq!(
        max_env["payload"]["mainWindows"][0]["normalGeometry"]["x"],
        0
    );
    assert_eq!(
        max_env["payload"]["mainWindows"][0]["normalGeometry"]["y"],
        0
    );
}

// parity: FileLayoutsTest::aSavedFileKeepsItsTabsArrangement
#[test]
fn a_saved_file_keeps_its_tabs_arrangement() {
    let tmp = TempDir::new("saved-file-keeps");
    let path = tmp.file("a.ass");
    fs::write(&path, K_ASS).unwrap();

    let mut coord = start_coord(&tmp, None);
    let tab = coord.open_file(&path, false).unwrap();
    coord.layouts.host_mut().set_open("Video", false);
    coord.layouts.host_mut().set_floating("Audio", true);
    coord.save_tab(tab, &path).unwrap();

    let raw = fs::read(&path).unwrap();
    let encoded = layout_line_of(&raw).expect("layout written in [Hikari]");
    let parsed =
        WorkspaceArrangement::parse_from_file(&encoded, LayoutPoint::default(), &en_i18n())
            .unwrap();
    assert_eq!(parsed.preset, PRESET_EDITING);
    let p: Value = serde_json::from_slice(&parsed.payload).unwrap();
    assert_eq!(p["floatingWindows"].as_array().unwrap().len(), 1);
}

// parity: FileLayoutsTest::aFileOpenedInANewTabTakesItsArrangement
#[test]
fn a_file_opened_in_a_new_tab_takes_its_arrangement() {
    let tmp = TempDir::new("new-tab-takes");
    let first = tmp.file("first.ass");
    let second = tmp.file("second.ass");
    fs::write(&first, K_ASS).unwrap();
    fs::write(
        &second,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    let mut coord = start_coord(&tmp, None);
    coord.open_file(&first, false).unwrap();
    assert!(coord.layouts.host().is_open("Video"));
    assert!(!coord.layouts.host().is_floating("Audio"));

    coord.open_file(&second, false).unwrap();
    assert!(!coord.layouts.host().is_open("Video"));
    assert!(coord.layouts.host().is_floating("Audio"));
    assert_eq!(coord.layouts.preset(), PRESET_TIMING);
}

// parity: FileLayoutsTest::theSessionsArrangementTakesPrecedence
#[test]
fn the_sessions_arrangement_takes_precedence() {
    let tmp = TempDir::new("session-precedence");
    let file = tmp.file("s.ass");
    fs::write(
        &file,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    let mut session_host = DockHostModel::new(0);
    session_host.set_open("Video", true);
    session_host.set_open("Audio", false);
    let session_arr = WorkspaceArrangement::new(PRESET_EDITING, session_host.serialize_payload());

    let session = Session {
        header: "HikariSub v1".to_owned(),
        closed: true,
        tabs: vec![SessionTab {
            subtitles: file.display().to_string(),
            layout: String::from_utf8(session_arr.serialise()).unwrap(),
            ..SessionTab::default()
        }],
    };
    let mut coord = start_coord(&tmp, None);
    coord.restore_session(&session).unwrap();
    assert!(coord.layouts.host().is_open("Video"));
    assert!(!coord.layouts.host().is_open("Audio"));
    assert_eq!(coord.layouts.preset(), PRESET_EDITING);
}

// parity: FileLayoutsTest::aRetriedSessionFileTakesItsArrangement
#[test]
fn a_retried_session_file_takes_its_arrangement() {
    let tmp = TempDir::new("retried-session");
    let file = tmp.file("retried.ass");
    fs::write(
        &file,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    // A retried session tab has no stored session layout, so the file's [Hikari] arrangement applies.
    let session = Session {
        header: "HikariSub v1".to_owned(),
        closed: true,
        tabs: vec![SessionTab {
            subtitles: file.display().to_string(),
            layout: String::new(),
            ..SessionTab::default()
        }],
    };
    let mut coord = start_coord(&tmp, None);
    coord.restore_session(&session).unwrap();
    assert!(!coord.layouts.host().is_open("Video"));
    assert!(coord.layouts.host().is_floating("Audio"));
}

// parity: FileLayoutsTest::aFileOpenedIntoTheCurrentTabTakesItsArrangement
#[test]
fn a_file_opened_into_the_current_tab_takes_its_arrangement() {
    let tmp = TempDir::new("into-current-tab");
    let first = tmp.file("empty.ass");
    let second = tmp.file("with-layout.ass");
    fs::write(&first, K_ASS).unwrap();
    fs::write(
        &second,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    let mut coord = start_coord(&tmp, None);
    coord.open_file(&first, false).unwrap();
    assert_eq!(coord.tab_count(), 1);
    assert!(coord.layouts.host().is_open("Video"));

    coord.open_file(&second, true).unwrap();
    assert_eq!(coord.tab_count(), 1);
    assert!(!coord.layouts.host().is_open("Video"));
    assert!(coord.layouts.host().is_floating("Audio"));
}

// parity: FileLayoutsTest::aFileOpenedBeforeTheWindowPlacesItsPanelsFromIt
#[test]
fn a_file_opened_before_the_window_places_its_panels_from_it() {
    let tmp = TempDir::new("before-window");
    let file = tmp.file("cli.ass");
    fs::write(
        &file,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    let mut coord = FileLayoutCoordinator::new(
        Some(tmp.file("layout.json")),
        Some(tmp.file("layouts.json")),
        None,
        en_i18n(),
    );
    coord.layouts.capture_default();
    // Opened before restore_saved() (before window is shown).
    coord.open_file(&file, false).unwrap();
    coord.layouts.restore_saved();
    assert!(!coord.layouts.host().is_open("Video"));
    assert!(coord.layouts.host().is_floating("Audio"));
}

// parity: FileLayoutsTest::aFileOpenedAsTheReferenceKeepsItsArrangement
#[test]
fn a_file_opened_as_the_reference_keeps_its_arrangement() {
    let tmp = TempDir::new("reference-keeps");
    let main_file = tmp.file("main.ass");
    let ref_file = tmp.file("ref.ass");
    fs::write(&main_file, K_ASS).unwrap();
    fs::write(
        &ref_file,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    let mut coord = start_coord(&tmp, None);
    coord.open_file(&main_file, false).unwrap();
    assert!(coord.layouts.host().is_open("Video"));
    assert!(!coord.layouts.host().is_floating("Audio"));

    coord.open_reference(&ref_file).unwrap();
    assert!(coord.layouts.host().is_open("Video"));
    assert!(!coord.layouts.host().is_floating("Audio"));
    assert!(coord.layouts.host().is_open("Reference"));
}

// parity: FileLayoutsTest::theSettingOffNeitherReadsNorWrites
#[test]
fn the_setting_off_neither_reads_nor_writes() {
    let tmp = TempDir::new("setting-off");
    let with_layout = tmp.file("with.ass");
    fs::write(
        &with_layout,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    let mut coord = start_coord(&tmp, None);
    coord.save_layout_in_file = false;
    coord.open_file(&with_layout, false).unwrap();
    assert!(coord.layouts.host().is_open("Video"));
    assert!(!coord.layouts.host().is_floating("Audio"));

    let plain = tmp.file("plain.ass");
    fs::write(&plain, K_ASS).unwrap();
    let tab = coord.open_file(&plain, false).unwrap();
    coord.layouts.host_mut().set_floating("Audio", true);
    coord.save_tab(tab, &plain).unwrap();
    assert!(!String::from_utf8_lossy(&fs::read(&plain).unwrap()).contains("[Hikari]"));
}

// parity: FileLayoutsTest::anUnusableFileArrangementFollowsTheNewTabRule
#[test]
fn an_unusable_file_arrangement_follows_the_new_tab_rule() {
    let i18n = en_i18n();
    let bad_cases: &[(&str, Vec<u8>)] = &[
        ("not base64", b"%%%not-base64%%%".to_vec()),
        ("not json", b64_encode(b"{not json").into_bytes()),
        (
            "wrong engine",
            b64_encode(
                &serde_json::to_vec(&json!({
                    "schema": 1,
                    "panelRegistry": 19,
                    "engine": "KDDockWidgets 9.0",
                    "panels": ["Video"],
                    "payload": {}
                }))
                .unwrap(),
            )
            .into_bytes(),
        ),
    ];
    for (label, bad) in bad_cases {
        assert!(
            WorkspaceArrangement::parse_from_file(bad, LayoutPoint::default(), &i18n).is_err(),
            "{label}"
        );
        let tmp = TempDir::new(&format!("unusable-{}", label.replace(' ', "-")));
        open_bad_and_verify_copy(&tmp, "bad.ass", bad);
    }
}

// parity: FileLayoutsTest::aFloatingPanelInAMissingWindowIsRefused
#[test]
fn a_floating_panel_in_a_missing_window_is_refused() {
    let i18n = en_i18n();
    let cases: &[(&str, Value)] = &[
        ("parentIndex", json!(1)),
        ("parentIndex", json!(-2)),
        ("parentIndex", json!("0")),
        ("parentMainWindowName", json!("Other")),
        ("parentMainWindowName", json!(0)),
    ];
    for (idx, (key, parent)) in cases.iter().enumerate() {
        let mut env: Value = serde_json::from_slice(&b64_decode(&refusal_base()).unwrap()).unwrap();
        env["payload"]["floatingWindows"][0][*key] = parent.clone();
        let layout = b64_encode(&serde_json::to_vec(&env).unwrap()).into_bytes();
        let err = WorkspaceArrangement::parse_from_file(&layout, LayoutPoint::default(), &i18n)
            .unwrap_err();
        assert!(err.contains("window that does not exist"), "{idx}: {err}");
        let tmp = TempDir::new(&format!("missing-float-parent-{idx}"));
        open_bad_and_verify_copy(&tmp, "parent.ass", &layout);
    }
}

// parity: FileLayoutsTest::aPanelPlacedInAMissingMainWindowIsRefused
#[test]
fn a_panel_placed_in_a_missing_main_window_is_refused() {
    let i18n = en_i18n();
    let cases = [
        json!({"isFloatingWindow": false, "itemIndex": 0, "mainWindowUniqueName": "Other"}),
        json!({"itemIndex": 0}),
        json!({"isFloatingWindow": "true", "indexOfFloatingWindow": 0, "itemIndex": 0}),
        json!("Classic"),
    ];
    for (idx, placeholder) in cases.into_iter().enumerate() {
        let mut env: Value = serde_json::from_slice(&b64_decode(&refusal_base()).unwrap()).unwrap();
        let docks = env["payload"]["allDockWidgets"].as_array_mut().unwrap();
        let mut replaced = false;
        for dock in docks.iter_mut() {
            let places = dock["lastPosition"]["placeholders"].as_array_mut().unwrap();
            for place in places.iter_mut() {
                if place["isFloatingWindow"] == json!(false) {
                    *place = placeholder.clone();
                    replaced = true;
                    break;
                }
            }
            if replaced {
                break;
            }
        }
        assert!(replaced);
        let layout = b64_encode(&serde_json::to_vec(&env).unwrap()).into_bytes();
        let err = WorkspaceArrangement::parse_from_file(&layout, LayoutPoint::default(), &i18n)
            .unwrap_err();
        assert!(err.contains("window that does not exist"), "{idx}: {err}");
        let tmp = TempDir::new(&format!("missing-main-place-{idx}"));
        open_bad_and_verify_copy(&tmp, "place.ass", &layout);
    }
}

// parity: FileLayoutsTest::aLayoutLargerThanThePanelsIsRefused
#[test]
fn a_layout_larger_than_the_panels_is_refused() {
    let i18n = en_i18n();
    for change in [
        "floating",
        "main",
        "group",
        "items",
        "dock",
        "placeholders",
        "closed",
    ] {
        let mut env: Value = serde_json::from_slice(&b64_decode(&refusal_base()).unwrap()).unwrap();
        match change {
            "floating" => {
                let first = env["payload"]["floatingWindows"][0].clone();
                env["payload"]["floatingWindows"] = Value::Array(vec![first; 2000]);
            }
            "main" => {
                let first = env["payload"]["mainWindows"][0].clone();
                env["payload"]["mainWindows"] = Value::Array(vec![first; 2]);
            }
            "group" => {
                let frames = env["payload"]["mainWindows"][0]["multiSplitterLayout"]["frames"]
                    .as_object_mut()
                    .unwrap();
                let first_val = frames.values().next().unwrap().clone();
                frames.insert("copy".to_owned(), first_val);
            }
            "items" => {
                env["payload"]["mainWindows"][0]["multiSplitterLayout"]["layout"]["children"] =
                    Value::Array(vec![json!({"isContainer": false}); 2000]);
            }
            "dock" => {
                let first = env["payload"]["allDockWidgets"][0].clone();
                env["payload"]["allDockWidgets"]
                    .as_array_mut()
                    .unwrap()
                    .push(first);
            }
            "placeholders" => {
                let first =
                    env["payload"]["allDockWidgets"][0]["lastPosition"]["placeholders"][0].clone();
                env["payload"]["allDockWidgets"][0]["lastPosition"]["placeholders"] =
                    Value::Array(vec![first; 2000]);
            }
            _ => {
                env["payload"]["closedDockWidgets"] = json!(["Video", "Video"]);
            }
        }
        let layout = b64_encode(&serde_json::to_vec(&env).unwrap()).into_bytes();
        let err = WorkspaceArrangement::parse_from_file(&layout, LayoutPoint::default(), &i18n)
            .unwrap_err();
        assert!(err.contains("more windows or panels"), "{change}: {err}");
        let tmp = TempDir::new(&format!("too-large-{change}"));
        open_bad_and_verify_copy(&tmp, "large.ass", &layout);
    }
}

// parity: FileLayoutsTest::aLayoutTheEngineCannotReadIsRefused
#[test]
fn a_layout_the_engine_cannot_read_is_refused() {
    let i18n = en_i18n();
    for change in [
        "child",
        "visible",
        "size",
        "orientation",
        "id",
        "twice",
        "central",
        "affinity",
    ] {
        let mut env: Value = serde_json::from_slice(&b64_decode(&refusal_base()).unwrap()).unwrap();
        match change {
            "child" => {
                env["payload"]["mainWindows"][0]["multiSplitterLayout"]["layout"]["children"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("not-an-object"));
            }
            "visible" => {
                env["payload"]["mainWindows"][0]["multiSplitterLayout"]["layout"]["isVisible"] =
                    json!("true");
            }
            "size" => {
                env["payload"]["mainWindows"][0]["multiSplitterLayout"]["layout"]["children"][0]
                    ["sizingInfo"]["geometry"]["width"] = json!("400");
            }
            "orientation" => {
                env["payload"]["mainWindows"][0]["multiSplitterLayout"]["layout"]["orientation"] =
                    json!(99);
            }
            "id" => {
                let frames = env["payload"]["mainWindows"][0]["multiSplitterLayout"]["frames"]
                    .as_object_mut()
                    .unwrap();
                let first = frames.values_mut().next().unwrap();
                first["id"] = json!("wrong-id");
            }
            "twice" => {
                let first =
                    env["payload"]["mainWindows"][0]["multiSplitterLayout"]["layout"]["children"]
                        [0]
                    .clone();
                env["payload"]["mainWindows"][0]["multiSplitterLayout"]["layout"]["children"]
                    .as_array_mut()
                    .unwrap()
                    .push(first);
            }
            "central" => {
                let frames = env["payload"]["mainWindows"][0]["multiSplitterLayout"]["frames"]
                    .as_object_mut()
                    .unwrap();
                let first = frames.values_mut().next().unwrap();
                first["options"] = json!(2);
            }
            _ => {
                env["payload"]["mainWindows"][0]["affinities"] = json!(["w1"]);
            }
        }
        let layout = b64_encode(&serde_json::to_vec(&env).unwrap()).into_bytes();
        let err = WorkspaceArrangement::parse_from_file(&layout, LayoutPoint::default(), &i18n)
            .unwrap_err();
        assert!(err.contains("not a layout file"), "{change}: {err}");
        let tmp = TempDir::new(&format!("unreadable-engine-{change}"));
        open_bad_and_verify_copy(&tmp, "engine.ass", &layout);
    }
}

// parity: FileLayoutsTest::aPanelPositionTheEngineCannotReadIsRefused
#[test]
fn a_panel_position_the_engine_cannot_read_is_refused() {
    let i18n = en_i18n();
    let cases: &[(&str, Option<Value>, &str)] = &[
        ("tabIndex", Some(json!(-2)), "not a layout file"),
        ("tabIndex", Some(json!("0")), "not a layout file"),
        ("itemIndex", Some(json!(-2)), "not a layout file"),
        (
            "indexOfFloatingWindow",
            Some(json!(5)),
            "window that does not exist",
        ),
        ("indexOfFloatingWindow", None, "window that does not exist"),
    ];
    for (idx, (key, value, reason)) in cases.iter().enumerate() {
        let mut env: Value = serde_json::from_slice(&b64_decode(&refusal_base()).unwrap()).unwrap();
        let docks = env["payload"]["allDockWidgets"].as_array_mut().unwrap();
        let mut changed = false;
        for dock in docks.iter_mut() {
            let pos = dock["lastPosition"].as_object_mut().unwrap();
            let places = pos["placeholders"].as_array_mut().unwrap();
            let has_float = places.iter().any(|p| p["isFloatingWindow"] == json!(true));
            if !has_float {
                continue;
            }
            if *key == "tabIndex" {
                pos.insert((*key).to_owned(), value.clone().unwrap());
            } else {
                for p in places.iter_mut() {
                    if p["isFloatingWindow"] == json!(true) {
                        if let Some(v) = value {
                            p[*key] = v.clone();
                        } else {
                            p.as_object_mut().unwrap().remove(*key);
                        }
                    }
                }
            }
            changed = true;
            break;
        }
        assert!(changed);
        let layout = b64_encode(&serde_json::to_vec(&env).unwrap()).into_bytes();
        let err = WorkspaceArrangement::parse_from_file(&layout, LayoutPoint::default(), &i18n)
            .unwrap_err();
        assert!(err.contains(reason), "{idx}: {err}");
        let tmp = TempDir::new(&format!("bad-position-{idx}"));
        open_bad_and_verify_copy(&tmp, "position.ass", &layout);
    }
}

// parity: FileLayoutsTest::aWindowPlaceNoWindowCanHaveIsRefused
#[test]
fn a_window_place_no_window_can_have_is_refused() {
    let i18n = en_i18n();
    let cases: &[(&str, &str, &str, Value)] = &[
        ("mainWindows", "geometry", "x", json!(2_147_483_000)),
        ("mainWindows", "normalGeometry", "y", json!(2_147_483_000)),
        ("floatingWindows", "geometry", "y", json!(2_147_483_000)),
        ("floatingWindows", "geometry", "x", json!(-2_147_483_000)),
        ("allDockWidgets", "lastFloatingGeometry", "x", json!(1.0e20)),
        ("floatingWindows", "geometry", "width", json!("200")),
    ];
    for (idx, (windows, rect, field, value)) in cases.iter().enumerate() {
        let mut env: Value = serde_json::from_slice(&b64_decode(&refusal_base()).unwrap()).unwrap();
        if *windows == "allDockWidgets" {
            let r = &mut env["payload"]["allDockWidgets"][0]["lastPosition"][*rect];
            r["width"] = json!(200);
            r["height"] = json!(100);
            r[*field] = value.clone();
        } else {
            let r = &mut env["payload"][*windows][0][*rect];
            r["width"] = json!(200);
            r["height"] = json!(100);
            r[*field] = value.clone();
        }
        let layout = b64_encode(&serde_json::to_vec(&env).unwrap()).into_bytes();
        let err =
            WorkspaceArrangement::parse_from_file(&layout, LayoutPoint::new(1000, 1000), &i18n)
                .unwrap_err();
        assert!(err.contains("not a layout file"), "{idx}: {err}");
        let tmp = TempDir::new(&format!("bad-window-place-{idx}"));
        open_bad_and_verify_copy(&tmp, "place.ass", &layout);
    }
}

// parity: FileLayoutsTest::aRecoveredCopyKeepsItsArrangement
#[test]
fn a_recovered_copy_keeps_its_arrangement() {
    let tmp = TempDir::new("recovered-copy");
    let file = tmp.file("r.ass");
    fs::write(&file, K_ASS).unwrap();
    let recovery_dir = tmp.file("Recovery");

    {
        let mut coord = start_coord(&tmp, Some(recovery_dir.clone()));
        let tab = coord.open_file(&file, false).unwrap();
        coord.layouts.host_mut().set_open("Video", false);
        coord.layouts.host_mut().set_floating("Audio", true);
        assert!(coord.autosave_now(tab).unwrap());
    }

    let mut coord = start_coord(&tmp, Some(recovery_dir));
    assert!(coord.layouts.host().is_open("Video"));
    let bundles = coord.recovery.as_ref().unwrap().list();
    assert_eq!(bundles.len(), 1);
    let generation = bundles[0].generations[0];
    coord.recover_bundle(&bundles[0].key, generation).unwrap();
    assert!(!coord.layouts.host().is_open("Video"));
    assert!(coord.layouts.host().is_floating("Audio"));
    assert_eq!(coord.layouts.host().floating_window_count(), 1);
}

// parity: FileLayoutsTest::anAutosaveLeavesNoSectionForASaveWithTheSettingOff
#[test]
fn an_autosave_leaves_no_section_for_a_save_with_the_setting_off() {
    let tmp = TempDir::new("autosave-setting-off");
    let file = tmp.file("off.ass");
    fs::write(&file, K_ASS).unwrap();
    let mut coord = start_coord(&tmp, Some(tmp.file("Recovery-off")));
    let tab = coord.open_file(&file, false).unwrap();
    coord.layouts.host_mut().set_floating("Audio", true);

    let session = coord.session_mut(tab).unwrap();
    let line_id = session.document().lines().next().unwrap().id;
    let rev = session.revision();
    session
        .run(Command::new(
            "Set text",
            rev,
            BTreeSet::from([line_id]),
            false,
            move |doc| {
                let mut next = (**doc.line(line_id).unwrap()).clone();
                next.text = b"changed".to_vec();
                next.edited = true;
                doc.replace_line(next.into())
            },
        ))
        .unwrap();

    assert!(coord.autosave_now(tab).unwrap());
    coord.save_layout_in_file = false;
    coord.save_tab(tab, &file).unwrap();
    let bytes = String::from_utf8_lossy(&fs::read(&file).unwrap()).into_owned();
    assert!(bytes.contains("changed"));
    assert!(!bytes.contains("[Hikari]"));
}

// parity: FileLayoutsTest::aLegacyAutosaveOpensWithItsArrangement
#[test]
fn a_legacy_autosave_opens_with_its_arrangement() {
    let tmp = TempDir::new("legacy-autosave");
    let file = tmp.file("legacy.ass");
    fs::write(
        &file,
        ass_with_layout(&file_layout_no_video_floating_audio()),
    )
    .unwrap();

    let mut coord = start_coord(&tmp, None);
    assert!(coord.layouts.host().is_open("Video"));
    coord.open_legacy_autosave(&file).unwrap();
    assert!(!coord.layouts.host().is_open("Video"));
    assert!(coord.layouts.host().is_floating("Audio"));
}

// parity: FileLayoutsTest::otherFormatsKeepItOnlyInTheSession
#[test]
fn other_formats_keep_it_only_in_the_session() {
    let tmp = TempDir::new("other-formats");
    let srt = b"1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n";
    let file = tmp.file("a.srt");
    fs::write(&file, srt).unwrap();

    let mut coord = start_coord(&tmp, None);
    let tab = coord.open_file(&file, false).unwrap();
    coord.layouts.host_mut().set_floating("Audio", true);
    coord.save_tab(tab, &file).unwrap();
    assert_eq!(fs::read(&file).unwrap(), srt);

    let session = coord.to_session();
    assert_eq!(session.tabs.len(), 1);
    assert!(!session.tabs[0].layout.is_empty());
}

// parity: FileLayoutsTest::aFileKeepsTheSavedLayoutItStartedFrom
#[test]
fn a_file_keeps_the_saved_layout_it_started_from() {
    let tmp = TempDir::new("keeps-saved-origin");
    let file = tmp.file("saved.ass");
    fs::write(&file, K_ASS).unwrap();

    let mut coord = start_coord(&tmp, None);
    let tab0 = coord.open_file(&file, false).unwrap();
    assert!(coord.layouts.apply_preset(PRESET_TIMING));
    coord.layouts.host_mut().set_floating("Audio", true);
    assert!(coord.layouts.save_layout_as("Review", Tier::Mine));
    assert_eq!(coord.layouts.layout(), "Review");
    coord.save_tab(tab0, &file).unwrap();

    let saved_bytes = fs::read(&file).unwrap();
    let encoded = layout_line_of(&saved_bytes).unwrap();
    let env: Value = serde_json::from_slice(&b64_decode(&encoded).unwrap()).unwrap();
    assert_eq!(env["layout"], "Review");
    assert_eq!(env["preset"], PRESET_TIMING);

    let copy = tmp.file("copy.ass");
    fs::write(&copy, &saved_bytes).unwrap();
    coord.open_file(&copy, false).unwrap();
    assert_eq!(coord.tab_count(), 2);
    assert!(coord.select_tab(1));
    assert!(coord.layouts.host().is_floating("Audio"));
    assert_eq!(coord.layouts.layout(), "Review");
    assert_eq!(coord.layouts.preset(), PRESET_TIMING);

    assert!(coord.layouts.delete_saved_layout("Review"));
    let elsewhere = tmp.file("elsewhere.ass");
    fs::write(&elsewhere, &saved_bytes).unwrap();
    coord.open_file(&elsewhere, false).unwrap();
    assert_eq!(coord.tab_count(), 3);
    assert!(coord.select_tab(2));
    assert!(coord.layouts.host().is_floating("Audio"));
    assert!(coord.layouts.layout().is_empty());
    assert_eq!(coord.layouts.preset(), PRESET_TIMING);

    assert!(coord.layouts.save_layout_as("Review", Tier::Mine));
    assert!(coord.select_tab(1));
    assert!(coord.layouts.layout().is_empty());
}
