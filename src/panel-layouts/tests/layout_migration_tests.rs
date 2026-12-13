use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_i18n::I18n;
use hikari_panel_layouts::arrangement::{ENGINE_VERSION, MAX_LAYOUT_BYTES, parse_envelope_payload};
use hikari_panel_layouts::presets::{PRESET_EDITING, PRESET_TIMING};
use hikari_panel_layouts::workspace_layout::{FileLayoutCoordinator, WorkspaceLayoutController};
use hikari_settings::tiers::Tier;
use hikari_workspace::side_bars::{SideBar, SideBars};
use serde_json::{Value, json};

const MINIMAL_ASS: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-layout-migration-{tag}-{}-{id}",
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

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/layout-migrations/kddw-2.4.1")
}

fn read_fixture(name: &str) -> Vec<u8> {
    let path = fixtures_root().join(name);
    let file = File::open(&path).unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    let mut buf = Vec::new();
    file.take((MAX_LAYOUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .unwrap();
    assert!(buf.len() <= MAX_LAYOUT_BYTES);
    buf
}

fn load_expectations() -> Value {
    serde_json::from_slice(&read_fixture("expected-offscreen.json")).unwrap()
}

fn en_i18n() -> I18n {
    I18n::bundled()
}

fn start_controller(tmp: &TempDir) -> WorkspaceLayoutController {
    let mut ctrl = WorkspaceLayoutController::new(
        Some(tmp.file("layout.json")),
        Some(tmp.file("layouts.json")),
        en_i18n(),
    );
    ctrl.capture_default();
    ctrl.restore_saved();
    ctrl
}

fn assert_matches_expected(ctrl: &WorkspaceLayoutController, expected: &Value, what: &str) {
    assert!(
        ctrl.notice().is_empty(),
        "{what}: unexpected notice: {}",
        ctrl.notice()
    );
    let actual = ctrl.host().describe_docking(ctrl.preset());
    assert_eq!(actual["preset"], expected["preset"], "{what}: preset");

    let norm_groups = |v: &Value| -> Vec<(Vec<String>, String, bool)> {
        let mut out: Vec<_> = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                let panels = g["panels"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p.as_str().unwrap().to_owned())
                    .collect();
                let current = g["current"].as_str().unwrap().to_owned();
                let floating = g["floating"].as_bool().unwrap();
                (panels, current, floating)
            })
            .collect();
        out.sort();
        out
    };
    assert_eq!(
        norm_groups(&actual),
        norm_groups(expected),
        "{what}: groups mismatch"
    );

    let exp_floats = expected["floatingWindows"].as_array().unwrap().len();
    let act_floats = actual["floatingWindows"].as_array().unwrap().len();
    assert_eq!(act_floats, exp_floats, "{what}: floating window count");

    for closed in expected["closed"].as_array().unwrap() {
        let name = closed.as_str().unwrap();
        assert!(
            !ctrl.host().is_open(name),
            "{what}: {name} should be closed"
        );
    }
}

fn tools_side_bar(panels: &[&str]) -> SideBars {
    SideBars {
        first: SideBar {
            panels: Vec::new(),
            shown: String::new(),
            width: 320,
            hidden: true,
        },
        second: SideBar {
            panels: panels.iter().map(|s| (*s).to_owned()).collect(),
            shown: panels.first().copied().unwrap_or_default().to_owned(),
            width: 320,
            hidden: false,
        },
    }
}

// parity: LayoutMigrationTest::recordThisEnginesLayouts
#[test]
fn record_this_engines_layouts() {
    let tmp = TempDir::new("record-layouts");
    let out_dir = tmp.file("recorded");
    fs::create_dir_all(&out_dir).unwrap();

    let mut ctrl = start_controller(&tmp);
    let mut files = serde_json::Map::new();
    for preset in ["Editing", "Timing", "Translation", "Typesetting", "Karaoke"] {
        assert!(ctrl.apply_preset(preset));
        ctrl.file_writes().finish_writes();
        let key = preset.to_lowercase();
        files.insert(key.clone(), ctrl.host().describe_docking(ctrl.preset()));
        let bytes = fs::read(tmp.file("layout.json")).unwrap();
        assert!(parse_envelope_payload(&bytes, &en_i18n()).is_ok());
        fs::write(out_dir.join(format!("layout-{key}.json")), bytes).unwrap();
    }

    assert!(ctrl.apply_preset(PRESET_EDITING));
    ctrl.host_mut().tab_panel_with("Search", "Grid", false);
    ctrl.host_mut().tab_panel_with("Styles", "Grid", false);
    ctrl.host_mut().set_open("Audio", false);
    assert!(ctrl.save_layout_as("Tabs", Tier::Mine));
    ctrl.file_writes().finish_writes();
    files.insert(
        "tabs".to_owned(),
        ctrl.host().describe_docking(ctrl.preset()),
    );

    let expected = json!({
        "engine": ENGINE_VERSION,
        "layouts": files,
    });
    let expected_path = out_dir.join("expected-offscreen.json");
    fs::write(
        &expected_path,
        serde_json::to_vec_pretty(&expected).unwrap(),
    )
    .unwrap();
    assert!(expected_path.exists());
    assert!(out_dir.join("layout-editing.json").exists());
    assert!(out_dir.join("layout-timing.json").exists());
    assert!(out_dir.join("layout-karaoke.json").exists());
}

// parity: LayoutMigrationTest::anOlderEnginesLayoutFileRestores
#[test]
fn an_older_engines_layout_file_restores() {
    let expected_all = load_expectations();
    let layouts_map = expected_all["layouts"].as_object().unwrap();
    assert!(!layouts_map.is_empty());

    for (name, expected) in layouts_map {
        let tmp = TempDir::new(&format!("older-layout-{name}"));
        let bytes = read_fixture(&format!("layout-{name}.json"));
        fs::write(tmp.file("layout.json"), &bytes).unwrap();
        let ctrl = start_controller(&tmp);
        assert_matches_expected(&ctrl, expected, name);
    }
}

// parity: LayoutMigrationTest::aLayoutWithTheRemovedFixMinorErrorsPanelRestoresWithoutIt
#[test]
fn a_layout_with_the_removed_fix_minor_errors_panel_restores_without_it() {
    let i18n = en_i18n();
    let floating = read_fixture("layout-floating.json");
    let floating_str = String::from_utf8(floating.clone()).unwrap();
    let swapped = |with: &str| -> Vec<u8> {
        floating_str
            .replace("\"FixMinorErrors\"", "\"@SWAP@\"")
            .replace(&format!("\"{with}\""), "\"FixMinorErrors\"")
            .replace("\"@SWAP@\"", &format!("\"{with}\""))
            .into_bytes()
    };

    let mut tabbed: Value = serde_json::from_slice(&floating).unwrap();
    let docks = tabbed["payload"]["floatingWindows"][1]["multiSplitterLayout"]["frames"]["7790"]
        ["dockWidgets"]
        .as_array_mut()
        .unwrap();
    let removed = if docks[0].is_object() {
        json!({"uniqueName": "FixMinorErrors"})
    } else {
        json!("FixMinorErrors")
    };
    docks.push(removed);
    tabbed["payload"]["floatingWindows"][1]["multiSplitterLayout"]["frames"]["7790"]["currentTabIndex"] =
        json!(2);

    let cases: Vec<(&str, Vec<u8>, usize, &str, &str)> = vec![
        (
            "a tab beside Styles",
            serde_json::to_vec(&tabbed).unwrap(),
            2,
            "",
            "Styles",
        ),
        (
            "alone in a floating window",
            swapped("Audio"),
            1,
            "Audio",
            "Template",
        ),
        (
            "alone in a docked group",
            swapped("Grid"),
            2,
            "Grid",
            "Template",
        ),
    ];

    for (label, file_bytes, expected_floats, closed_panel, current_panel) in cases {
        let validated =
            parse_envelope_payload(&file_bytes, &i18n).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(
            !String::from_utf8_lossy(&validated.payload).contains("FixMinorErrors"),
            "{label}: payload still contains FixMinorErrors"
        );

        let tmp = TempDir::new(&label.replace(' ', "-"));
        fs::write(tmp.file("layout.json"), &file_bytes).unwrap();
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.notice().is_empty(), "{label}: {}", ctrl.notice());
        assert!(!ctrl.host().panels.contains_key("FixMinorErrors"));
        assert_eq!(
            ctrl.host().floating_window_count(),
            expected_floats,
            "{label}"
        );
        for open in ["Editor", "Styles", "Template", "Search"] {
            assert!(ctrl.host().is_open(open), "{label}: {open} should be open");
        }
        assert!(
            ctrl.host().is_current_tab(current_panel),
            "{label}: {current_panel} should be current tab"
        );
        if !closed_panel.is_empty() {
            assert!(
                !ctrl.host().is_open(closed_panel),
                "{label}: {closed_panel} should be closed"
            );
        }
        assert!(ctrl.save_for_quit());
        let rewritten = String::from_utf8(fs::read(tmp.file("layout.json")).unwrap()).unwrap();
        assert!(!rewritten.contains("FixMinorErrors"), "{label}");
    }
}

// parity: LayoutMigrationTest::aLayoutFromBeforeHistoryRestoresAndTimingPutsHistoryBesideThePostprocessor
#[test]
fn a_layout_from_before_history_restores_and_timing_puts_history_beside_the_postprocessor() {
    let raw = read_fixture("layout-editing.json");
    let env: Value = serde_json::from_slice(&raw).unwrap();
    assert!(env["panelRegistry"].as_i64().unwrap() < 19);

    for side_bars in [false, true] {
        let tmp = TempDir::new(if side_bars {
            "before-history-sidebars"
        } else {
            "before-history-docked"
        });
        fs::write(tmp.file("layout.json"), &raw).unwrap();
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.notice().is_empty(), "{}", ctrl.notice());

        if side_bars {
            ctrl.set_side_bars(tools_side_bar(&[
                "Search",
                "Timing",
                "Postprocessor",
                "Styles",
            ]));
        }
        assert!(!ctrl.host().is_open("History"));
        assert!(!ctrl.in_side_bar("History"));

        assert!(ctrl.apply_preset(PRESET_TIMING));
        assert!(ctrl.panel_shown("Postprocessor"));
        if side_bars {
            assert!(!ctrl.panel_shown("History"));
            assert!(ctrl.in_side_bar("History"));
            let panels = &ctrl.side_bars().second.panels;
            let pos = panels
                .iter()
                .position(|p| p == "Postprocessor")
                .expect("Postprocessor in tools side bar");
            assert_eq!(panels.get(pos + 1).map(String::as_str), Some("History"));
        } else {
            assert!(ctrl.host().is_open("History"));
            assert!(ctrl.host().are_tabbed_together("Postprocessor", "History"));
            assert!(ctrl.host().is_current_tab("Postprocessor"));
        }
    }
}

// parity: LayoutMigrationTest::leavingTimingTreatsHistoryAsThePostprocessor
#[test]
fn leaving_timing_treats_history_as_the_postprocessor() {
    for side_bars in [false, true] {
        let tmp = TempDir::new(if side_bars {
            "leaving-timing-sidebars"
        } else {
            "leaving-timing-docked"
        });
        let mut ctrl = start_controller(&tmp);
        for old_side_bars in [false, true] {
            assert!(ctrl.apply_preset(PRESET_EDITING));
            if side_bars {
                let panels: &[&str] = if old_side_bars {
                    &["Search", "Timing", "Postprocessor", "Styles"]
                } else {
                    &["Search", "Timing", "Postprocessor", "History", "Styles"]
                };
                ctrl.set_side_bars(tools_side_bar(panels));
            } else {
                ctrl.set_side_bars(SideBars::default());
            }
            assert!(ctrl.apply_preset(PRESET_TIMING));
            assert!(ctrl.panel_shown("Postprocessor"));
            assert_eq!(ctrl.in_side_bar("History"), side_bars);

            assert!(ctrl.apply_preset(PRESET_EDITING));
            assert_eq!(
                (ctrl.in_side_bar("History"), ctrl.host().is_open("History")),
                (
                    ctrl.in_side_bar("Postprocessor"),
                    ctrl.host().is_open("Postprocessor")
                )
            );
        }
    }
}

// parity: LayoutMigrationTest::anOlderEnginesSavedLayoutsApply
#[test]
fn an_older_engines_saved_layouts_apply() {
    let tmp = TempDir::new("older-saved-layouts");
    fs::write(tmp.file("layouts.json"), read_fixture("layouts.json")).unwrap();
    let mut ctrl = start_controller(&tmp);

    let expected_all = load_expectations();
    let saved_map = expected_all["saved"].as_object().unwrap();
    assert_eq!(ctrl.saved_layouts().len(), saved_map.len());
    for entry in ctrl.saved_layouts() {
        assert!(entry.usable, "{}: {}", entry.name, entry.problem);
        assert!(
            entry.problem.is_empty(),
            "{}: {}",
            entry.name,
            entry.problem
        );
    }
    for (name, expected) in saved_map {
        assert!(ctrl.apply_saved_layout(name), "apply {name}");
        assert_eq!(ctrl.layout(), name);
        assert_matches_expected(&ctrl, expected, name);
    }
}

// parity: LayoutMigrationTest::anOlderEnginesSessionRestoresEachTab
#[test]
fn an_older_engines_session_restores_each_tab() {
    let tmp = TempDir::new("older-session");
    fs::write(tmp.file("first.ass"), MINIMAL_ASS).unwrap();
    fs::write(tmp.file("second.ass"), MINIMAL_ASS).unwrap();

    let dir_json = tmp.path.to_string_lossy().replace('\\', "/");
    let session_text = String::from_utf8(read_fixture("session.json"))
        .unwrap()
        .replace("@DIR@", &dir_json);

    let mut coord = FileLayoutCoordinator::new(
        Some(tmp.file("layout.json")),
        Some(tmp.file("layouts.json")),
        None,
        en_i18n(),
    );
    coord.layouts.capture_default();
    coord.layouts.restore_saved();

    let opened = coord.open_json_session(session_text.as_bytes()).unwrap();
    let expected_all = load_expectations();
    let expected_tabs = expected_all["session"].as_array().unwrap();
    assert_eq!(opened.len(), expected_tabs.len());
    for i in (0..expected_tabs.len()).rev() {
        assert!(coord.select_tab(i));
        assert_matches_expected(&coord.layouts, &expected_tabs[i], &format!("tab {i}"));
    }
}

// parity: LayoutMigrationTest::anOlderEnginesFileSectionRestores
#[test]
fn an_older_engines_file_section_restores() {
    let tmp = TempDir::new("older-file-section");
    let section_path = tmp.file("section.ass");
    fs::write(&section_path, read_fixture("section.ass")).unwrap();

    let mut coord = FileLayoutCoordinator::new(
        Some(tmp.file("layout.json")),
        Some(tmp.file("layouts.json")),
        None,
        en_i18n(),
    );
    coord.layouts.capture_default();
    coord.layouts.restore_saved();

    coord.open_file(&section_path, false).unwrap();
    let expected_all = load_expectations();
    assert_matches_expected(&coord.layouts, &expected_all["section"], "[Hikari]");
    let _ = Path::new(&section_path);
}
