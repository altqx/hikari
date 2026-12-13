use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use hikari_dock::geometry::ScreenRect;
use hikari_i18n::I18n;
use hikari_panel_layouts::arrangement::{
    ENGINE_VERSION, LAYOUT_SCHEMA, LayoutRect, MAX_LAYOUT_BYTES, PANEL_REGISTRY, ShellWindowNames,
    WorkspaceArrangement, build_envelope, clear_plugin_panel_info, is_plugin_panel,
    parse_envelope_payload, plugin_panel_id, plugin_panel_info, remember_plugin_panel,
};
use hikari_panel_layouts::presets::{PRESET_EDITING, PRESET_TIMING, PRESET_TRANSLATION};
use hikari_panel_layouts::workspace_layout::{
    DockHostModel, SETTLED_SAVE_DELAY_MS, WorkspaceLayoutController,
};
use hikari_settings::tiers::Tier;
use serde_json::{Value, json};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-workspace-layout-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn layout_file(&self) -> PathBuf {
        self.path.join("layout.json")
    }

    fn layouts_file(&self) -> PathBuf {
        self.path.join("layouts.json")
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

fn start_controller(tmp: &TempDir) -> WorkspaceLayoutController {
    let mut ctrl = WorkspaceLayoutController::new(
        Some(tmp.layout_file()),
        Some(tmp.layouts_file()),
        en_i18n(),
    );
    ctrl.capture_default();
    ctrl.restore_saved();
    ctrl
}

fn valid_payload() -> Vec<u8> {
    DockHostModel::new(0).serialize_payload()
}

// parity: WorkspaceLayoutTest::envelopeValidation
#[test]
fn envelope_validation() {
    let i18n = en_i18n();
    let payload = valid_payload();
    let ok_bytes = build_envelope(&payload, PRESET_EDITING, "", false);
    let parsed = parse_envelope_payload(&ok_bytes, &i18n).expect("valid envelope");
    assert_eq!(parsed.preset, PRESET_EDITING);
    assert!(!parsed.locked);

    assert!(parse_envelope_payload(b"{not json", &i18n).is_err());

    let too_big = vec![b' '; MAX_LAYOUT_BYTES + 1];
    let err = parse_envelope_payload(&too_big, &i18n).unwrap_err();
    assert!(err.contains("larger than"));

    let mut newer_schema: Value = serde_json::from_slice(&ok_bytes).unwrap();
    newer_schema["schema"] = json!(LAYOUT_SCHEMA + 1);
    let err =
        parse_envelope_payload(&serde_json::to_vec(&newer_schema).unwrap(), &i18n).unwrap_err();
    assert!(err.contains("newer version"));

    let mut old_schema: Value = serde_json::from_slice(&ok_bytes).unwrap();
    old_schema["schema"] = json!(0);
    let err = parse_envelope_payload(&serde_json::to_vec(&old_schema).unwrap(), &i18n).unwrap_err();
    assert!(err.contains("not known"));

    let mut newer_reg: Value = serde_json::from_slice(&ok_bytes).unwrap();
    newer_reg["panelRegistry"] = json!(PANEL_REGISTRY + 1);
    let err = parse_envelope_payload(&serde_json::to_vec(&newer_reg).unwrap(), &i18n).unwrap_err();
    assert!(err.contains("panels from a newer version"));

    let mut wrong_engine: Value = serde_json::from_slice(&ok_bytes).unwrap();
    wrong_engine["engine"] = json!("KDDockWidgets 9.9");
    let err =
        parse_envelope_payload(&serde_json::to_vec(&wrong_engine).unwrap(), &i18n).unwrap_err();
    assert!(err.contains("KDDockWidgets 9.9"));

    let mut unknown_panel: Value = serde_json::from_slice(&ok_bytes).unwrap();
    unknown_panel["panels"] = json!(["Video", "FuturePanel"]);
    let err =
        parse_envelope_payload(&serde_json::to_vec(&unknown_panel).unwrap(), &i18n).unwrap_err();
    assert!(err.contains("FuturePanel"));

    let mut no_classic: Value = serde_json::from_slice(&ok_bytes).unwrap();
    no_classic["payload"]["mainWindows"][0]["uniqueName"] = json!("Other");
    let err = parse_envelope_payload(&serde_json::to_vec(&no_classic).unwrap(), &i18n).unwrap_err();
    assert!(err.contains("Classic"));
}

// parity: WorkspaceLayoutTest::pluginPanelsPassValidationAndKeepTheirTitles
#[test]
fn plugin_panels_pass_validation_and_keep_their_titles() {
    let i18n = en_i18n();
    let dock = plugin_panel_id("org.example.kit", "inspector");
    assert!(is_plugin_panel(&dock));
    assert!(!is_plugin_panel("Video"));
    assert!(!is_plugin_panel("plugin:missing-slash"));

    remember_plugin_panel(&dock, "Kit Inspector", "Kit");
    let mut host = DockHostModel::new(0);
    host.set_open(&dock, true);
    let env = build_envelope(&host.serialize_payload(), PRESET_EDITING, "", false);

    clear_plugin_panel_info(&dock);
    assert!(plugin_panel_info(&dock).is_none());

    let parsed = parse_envelope_payload(&env, &i18n).expect("plugin panel validates");
    assert!(parsed.plugin_docks.contains(&dock));
    let info = plugin_panel_info(&dock).expect("plugin panel info restored");
    assert_eq!(info.title, "Kit Inspector");
    assert_eq!(info.plugin_name, "Kit");
    clear_plugin_panel_info(&dock);
}

// parity: WorkspaceLayoutTest::anArrangementHasOneMainWindowInAnyShellWindow
#[test]
fn an_arrangement_has_one_main_window_in_any_shell_window() {
    let names = ShellWindowNames::new(2);
    assert_eq!(names.affinity(), "w2");
    assert_eq!(names.engine_name("Classic"), "Classic~2");
    assert_eq!(names.engine_name("Grid"), "Grid~2");

    let stored = valid_payload();
    let engine = names.to_engine(&stored);
    let engine_json: Value = serde_json::from_slice(&engine).unwrap();
    assert_eq!(engine_json["mainWindows"].as_array().unwrap().len(), 1);
    assert_eq!(engine_json["mainWindows"][0]["uniqueName"], "Classic~2");
    assert_eq!(engine_json["mainWindows"][0]["affinities"], json!(["w2"]));

    let roundtrip = names.to_stored(&engine);
    let rt_json: Value = serde_json::from_slice(&roundtrip).unwrap();
    assert_eq!(rt_json["mainWindows"][0]["uniqueName"], "Classic");
    assert_eq!(rt_json["mainWindows"][0]["affinities"], json!([]));
    assert!(
        parse_envelope_payload(
            &build_envelope(&roundtrip, PRESET_EDITING, "", false),
            &en_i18n()
        )
        .is_ok()
    );
}

// parity: WorkspaceLayoutTest::theArrangementTheWindowClosedWithIsTheLastSaved
#[test]
fn the_arrangement_the_window_closed_with_is_the_last_saved() {
    let tmp = TempDir::new("last-saved");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.host().is_open("Audio"));
        ctrl.host_mut().set_open("Audio", false);
        assert!(ctrl.save_for_quit());
    }
    let ctrl = start_controller(&tmp);
    assert!(!ctrl.host().is_open("Audio"));
    assert!(ctrl.host().is_open("Video"));
    assert!(ctrl.host().is_open("Editor"));
    assert!(ctrl.host().is_open("Grid"));
}

// parity: WorkspaceLayoutTest::aFloatedPanelComesBackNextSession
#[test]
fn a_floated_panel_comes_back_next_session() {
    let tmp = TempDir::new("floated-next");
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.host_mut().set_floating("Editor", true);
        ctrl.host_mut()
            .set_floating_rect("Editor", LayoutRect::new(240, 180, 500, 360));
        assert!(ctrl.save_for_quit());
    }
    let ctrl = start_controller(&tmp);
    assert!(ctrl.host().is_open("Editor"));
    assert!(ctrl.host().is_floating("Editor"));
    assert_eq!(ctrl.host().floating_window_count(), 1);
}

// parity: WorkspaceLayoutTest::aFloatingPanelComesBackFillingItsWindow
#[test]
fn a_floating_panel_comes_back_filling_its_window() {
    let tmp = TempDir::new("floating-fills");
    let expected = LayoutRect::new(260, 190, 540, 380);
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.host_mut().set_floating("Editor", true);
        ctrl.host_mut().set_floating_rect("Editor", expected);
        assert!(ctrl.save_for_quit());
    }
    let ctrl = start_controller(&tmp);
    assert!(ctrl.host().is_floating("Editor"));
    let restored = ctrl.host().floating_rect("Editor").unwrap();
    assert_eq!(restored, expected);

    let saved: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    let item_geom = &saved["payload"]["floatingWindows"][0]["multiSplitterLayout"]["layout"]["children"]
        [0]["sizingInfo"]["geometry"];
    assert_eq!(item_geom["width"], json!(expected.width));
    assert_eq!(item_geom["height"], json!(expected.height));
}

// parity: WorkspaceLayoutTest::aFloatingPanelSavedOffScreenComesBackOnScreen
#[test]
fn a_floating_panel_saved_off_screen_comes_back_on_screen() {
    let tmp = TempDir::new("floating-offscreen");
    let screen = ScreenRect::new(0, 0, 1920, 1080);
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.host_mut().screens = vec![screen];
        ctrl.host_mut().set_floating("Editor", true);
        ctrl.host_mut()
            .set_floating_rect("Editor", LayoutRect::new(1900, 100, 420, 300));
        assert!(ctrl.save_for_quit());
    }
    let mut ctrl = WorkspaceLayoutController::new(
        Some(tmp.layout_file()),
        Some(tmp.layouts_file()),
        en_i18n(),
    );
    ctrl.host_mut().screens = vec![screen];
    ctrl.capture_default();
    ctrl.restore_saved();
    assert!(ctrl.host().is_floating("Editor"));
    let frame = ctrl.host().floating_rect("Editor").unwrap();
    let strip = ScreenRect::new(frame.x, frame.y, frame.width, 30);
    assert!(screen.intersected(strip).width >= 80);
}

// parity: WorkspaceLayoutTest::presetsAreStartingArrangementsAndPersist
#[test]
fn presets_are_starting_arrangements_and_persist() {
    let tmp = TempDir::new("presets-persist");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.apply_preset(PRESET_TIMING));
        assert_eq!(ctrl.preset(), PRESET_TIMING);
        assert!(!ctrl.host().is_open("Video"));
        for open in ["Audio", "Editor", "Grid"] {
            assert!(ctrl.host().is_open(open), "{open}");
        }
        ctrl.host_mut().set_open("Video", true);
        assert!(ctrl.apply_preset(PRESET_TIMING));
        assert!(!ctrl.host().is_open("Video"));
        assert!(ctrl.save_for_quit());
    }
    let mut ctrl = start_controller(&tmp);
    assert_eq!(ctrl.preset(), PRESET_TIMING);
    assert!(!ctrl.host().is_open("Video"));
    assert!(ctrl.apply_preset(PRESET_TRANSLATION));
    assert!(!ctrl.host().is_open("Audio"));
    assert!(ctrl.host().is_open("Video"));
}

// parity: WorkspaceLayoutTest::aSaveBeforeTheSavedLayoutIsRestoredKeepsIt
#[test]
fn a_save_before_the_saved_layout_is_restored_keeps_it() {
    let tmp = TempDir::new("save-before-restore");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.apply_preset(PRESET_TIMING));
        assert!(ctrl.save_for_quit());
    }
    let saved = fs::read(tmp.layout_file()).unwrap();

    let mut ctrl = WorkspaceLayoutController::new(
        Some(tmp.layout_file()),
        Some(tmp.layouts_file()),
        en_i18n(),
    );
    ctrl.capture_default();
    assert!(!ctrl.arranged());
    assert!(!ctrl.save());
    assert_eq!(fs::read(tmp.layout_file()).unwrap(), saved);

    assert!(ctrl.restore_saved());
    assert!(ctrl.arranged());
    assert_eq!(ctrl.preset(), PRESET_TIMING);
    assert!(!ctrl.host().is_open("Video"));
}

// parity: WorkspaceLayoutTest::aSlowDiskLeavesTheWindowResponsive
#[test]
fn a_slow_disk_leaves_the_window_responsive() {
    let tmp = TempDir::new("slow-disk");
    let mut ctrl = start_controller(&tmp);
    let written = Arc::new(AtomicUsize::new(0));
    let written_hook = Arc::clone(&written);
    ctrl.file_writes().set_before_each_write(move || {
        thread::sleep(Duration::from_millis(120));
        written_hook.fetch_add(1, Ordering::Relaxed);
    });
    ctrl.host_mut().set_open("Audio", false);
    let start = Instant::now();
    assert!(ctrl.save());
    assert!(start.elapsed() < Duration::from_millis(80));

    let mut ticks = 0usize;
    while written.load(Ordering::Relaxed) == 0 {
        ticks += 1;
        thread::sleep(Duration::from_millis(5));
    }
    ctrl.file_writes().finish_writes();
    assert!(ticks >= 5);
    let saved: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    let closed = saved["payload"]["closedDockWidgets"].as_array().unwrap();
    assert!(closed.iter().any(|v| v.as_str() == Some("Audio")));
}

// parity: WorkspaceLayoutTest::anIdleWindowDoesNotSerialiseItsLayout
#[test]
fn an_idle_window_does_not_serialise_its_layout() {
    let tmp = TempDir::new("idle-window");
    let mut ctrl = start_controller(&tmp);
    let before = ctrl.serialisations();
    for step in 1..=10 {
        assert!(!ctrl.tick(step * 1000));
    }
    assert_eq!(ctrl.serialisations(), before);
}

// parity: WorkspaceLayoutTest::aBurstOfWindowResizesIsSavedOnceAfterItSettles
#[test]
fn a_burst_of_window_resizes_is_saved_once_after_it_settles() {
    let tmp = TempDir::new("burst-resizes");
    let mut ctrl = start_controller(&tmp);
    ctrl.file_writes().finish_writes();

    let writes = Arc::new(AtomicUsize::new(0));
    let writes_hook = Arc::clone(&writes);
    ctrl.file_writes().set_before_each_write(move || {
        writes_hook.fetch_add(1, Ordering::Relaxed);
    });

    let base = ctrl.host().main_rect;
    let mut now = 1000u64;
    for step in 1..=7 {
        ctrl.host_mut().main_rect =
            LayoutRect::new(base.x, base.y, base.width + 10 * step, base.height);
        ctrl.notify_layout_changed(now);
        assert!(!ctrl.tick(now + 1000));
        now += 1000;
    }
    assert_eq!(writes.load(Ordering::Relaxed), 0);
    assert!(ctrl.tick(now + SETTLED_SAVE_DELAY_MS));
    ctrl.file_writes().finish_writes();
    assert_eq!(writes.load(Ordering::Relaxed), 1);
}

// parity: WorkspaceLayoutTest::aPanelClosedByTheAppIsSavedWithoutInput
#[test]
fn a_panel_closed_by_the_app_is_saved_without_input() {
    let tmp = TempDir::new("closed-by-app");
    let mut ctrl = start_controller(&tmp);
    ctrl.file_writes().finish_writes();

    let writes = Arc::new(AtomicUsize::new(0));
    let writes_hook = Arc::clone(&writes);
    ctrl.file_writes().set_before_each_write(move || {
        writes_hook.fetch_add(1, Ordering::Relaxed);
    });

    ctrl.host_mut().set_open("Audio", false);
    ctrl.notify_layout_changed(100);
    assert!(ctrl.tick(100 + SETTLED_SAVE_DELAY_MS));
    ctrl.file_writes().finish_writes();
    assert_eq!(writes.load(Ordering::Relaxed), 1);

    let saved: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    let closed = saved["payload"]["closedDockWidgets"].as_array().unwrap();
    assert!(closed.iter().any(|v| v.as_str() == Some("Audio")));
    assert!(!ctrl.tick(100 + SETTLED_SAVE_DELAY_MS + 3000));
    assert_eq!(writes.load(Ordering::Relaxed), 1);
}

// parity: WorkspaceLayoutTest::aWindowTheAppFloatsIsSavedAndSoIsItsMove
#[test]
fn a_window_the_app_floats_is_saved_and_so_is_its_move() {
    let tmp = TempDir::new("floats-and-moves");
    let mut ctrl = start_controller(&tmp);
    ctrl.file_writes().finish_writes();

    let writes = Arc::new(AtomicUsize::new(0));
    let writes_hook = Arc::clone(&writes);
    ctrl.file_writes().set_before_each_write(move || {
        writes_hook.fetch_add(1, Ordering::Relaxed);
    });

    ctrl.host_mut().set_floating("Editor", true);
    ctrl.notify_layout_changed(100);
    assert!(ctrl.tick(100 + SETTLED_SAVE_DELAY_MS));
    ctrl.file_writes().finish_writes();
    assert_eq!(writes.load(Ordering::Relaxed), 1);

    let r = ctrl.host().floating_rect("Editor").unwrap();
    ctrl.host_mut().set_floating_rect(
        "Editor",
        LayoutRect::new(r.x + 40, r.y + 40, r.width, r.height),
    );
    ctrl.notify_layout_changed(5000);
    assert!(ctrl.tick(5000 + SETTLED_SAVE_DELAY_MS));
    ctrl.file_writes().finish_writes();
    assert_eq!(writes.load(Ordering::Relaxed), 2);
}

// parity: WorkspaceLayoutTest::typingDoesNotSerialiseTheLayout
#[test]
fn typing_does_not_serialise_the_layout() {
    let tmp = TempDir::new("typing-no-serialise");
    let mut ctrl = start_controller(&tmp);
    let before = ctrl.serialisations();
    // Typing in the line editor does not mark the dock layout dirty.
    for t in (500..=5000).step_by(500) {
        assert!(!ctrl.tick(t));
    }
    assert_eq!(ctrl.serialisations(), before);
}

// parity: WorkspaceLayoutTest::theQuitSaveIsWrittenBeforeItReturns
#[test]
fn the_quit_save_is_written_before_it_returns() {
    let tmp = TempDir::new("quit-save");
    let mut ctrl = start_controller(&tmp);
    ctrl.host_mut().set_open("Audio", false);
    assert!(ctrl.save_for_quit());
    // File is immediately on disk when save_for_quit returns.
    let saved: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    let closed = saved["payload"]["closedDockWidgets"].as_array().unwrap();
    assert!(closed.iter().any(|v| v.as_str() == Some("Audio")));
}

// parity: WorkspaceLayoutTest::anUnusableLayoutIsKeptAndNamed
#[test]
fn an_unusable_layout_is_kept_and_named() {
    let cases: &[(&str, Vec<u8>, &str)] = &[
        ("corrupt json", b"{not json".to_vec(), "not a layout file"),
        (
            "newer schema",
            serde_json::to_vec(&json!({"schema": LAYOUT_SCHEMA + 1, "engine": ENGINE_VERSION}))
                .unwrap(),
            "newer version",
        ),
        (
            "wrong engine",
            serde_json::to_vec(&json!({
                "schema": LAYOUT_SCHEMA,
                "panelRegistry": PANEL_REGISTRY,
                "engine": "KDDockWidgets 9.0",
                "panels": ["Video"],
                "payload": {}
            }))
            .unwrap(),
            "KDDockWidgets 9.0",
        ),
        (
            "empty payload",
            serde_json::to_vec(&json!({
                "schema": LAYOUT_SCHEMA,
                "panelRegistry": PANEL_REGISTRY,
                "engine": ENGINE_VERSION,
                "panels": ["Video"],
                "payload": {}
            }))
            .unwrap(),
            "holds no layout",
        ),
    ];

    for (label, bytes, expected) in cases {
        let tmp = TempDir::new(&label.replace(' ', "-"));
        fs::write(tmp.layout_file(), bytes).unwrap();
        let ctrl = start_controller(&tmp);
        assert!(
            ctrl.notice().contains(expected),
            "{label}: notice = {}",
            ctrl.notice()
        );
        let kept = tmp.path.join("layout.json.unrestored");
        assert!(kept.exists(), "{label}: .unrestored missing");
        assert_eq!(fs::read(&kept).unwrap(), *bytes);
        assert_eq!(ctrl.preset(), PRESET_EDITING);
    }
}

// parity: WorkspaceLayoutTest::aLockedLayoutComesBackLockedNextSession
#[test]
fn a_locked_layout_comes_back_locked_next_session() {
    let tmp = TempDir::new("locked-next-session");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.set_locked(true));
        assert!(ctrl.locked());
        assert!(ctrl.save_for_quit());
    }
    let mut ctrl = start_controller(&tmp);
    assert!(ctrl.locked());
    assert!(ctrl.set_locked(false));
    assert!(ctrl.save_for_quit());

    let saved: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    assert!(saved.get("locked").is_none());
}

// parity: WorkspaceLayoutTest::theLockTravelsWithTheArrangement
#[test]
fn the_lock_travels_with_the_arrangement() {
    let i18n = en_i18n();
    let locked = WorkspaceArrangement::new(PRESET_TIMING, Vec::new())
        .with_layout("Mine")
        .with_locked(true);
    assert_eq!(
        WorkspaceArrangement::parse(&locked.serialise(), &i18n).unwrap(),
        locked
    );
    let open = WorkspaceArrangement::new(PRESET_TIMING, Vec::new())
        .with_layout("Mine")
        .with_locked(false);
    let open_bytes = open.serialise();
    assert_eq!(
        WorkspaceArrangement::parse(&open_bytes, &i18n).unwrap(),
        open
    );
    assert!(!String::from_utf8_lossy(&open_bytes).contains("locked"));

    let tmp = TempDir::new("lock-travels");
    let mut ctrl = start_controller(&tmp);
    assert!(ctrl.set_locked(true));
    assert!(ctrl.save_layout_as("Locked one", Tier::Mine));
    assert!(ctrl.set_locked(false));
    assert!(ctrl.apply_preset(PRESET_TIMING));
    assert!(!ctrl.locked());
    assert!(ctrl.apply_saved_layout("Locked one"));
    assert!(ctrl.locked());
    assert!(ctrl.set_locked(false));
}

// parity: WorkspaceLayoutTest::aFloatingPanelBlocksTheLock
#[test]
fn a_floating_panel_blocks_the_lock() {
    let tmp = TempDir::new("floating-blocks-lock");
    let mut ctrl = start_controller(&tmp);
    ctrl.host_mut().set_floating("Editor", true);
    assert_eq!(
        ctrl.lock_reason(),
        "Dock floating panels to lock the layout"
    );
    assert!(!ctrl.set_locked(true));
    assert!(!ctrl.locked());
    let lock_row = ctrl.menu_item_state("viewLayoutLock");
    assert!(!lock_row.enabled);
    assert_eq!(lock_row.reason, "Dock floating panels to lock the layout");

    ctrl.host_mut().set_floating("Editor", false);
    let lock_row = ctrl.menu_item_state("viewLayoutLock");
    assert!(lock_row.enabled);
    assert!(ctrl.lock_reason().is_empty());
    assert!(ctrl.set_locked(true));
    assert!(ctrl.menu_item_state("viewLayoutLock").checked);
    assert!(ctrl.set_locked(false));
}

// parity: WorkspaceLayoutTest::whileLockedTheRowsThatMovePanelsAreGreyed
#[test]
fn while_locked_the_rows_that_move_panels_are_greyed() {
    let tmp = TempDir::new("locked-rows-greyed");
    let mut ctrl = start_controller(&tmp);
    let held = [
        "viewLayoutPresetTiming",
        "viewLayoutReset",
        "panelShowGrid",
        "panelCloseGrid",
        "panelFloatGrid",
        "movePanel",
        "switcherPresetTiming",
        "switcherReset",
    ];
    for id in held {
        assert!(ctrl.menu_item_state(id).enabled, "{id} should be enabled");
    }
    assert!(ctrl.set_locked(true));
    for id in held {
        assert!(!ctrl.menu_item_state(id).enabled, "{id} should be disabled");
    }
    assert!(ctrl.menu_item_state("viewLayoutSaveAs").enabled);
    assert!(ctrl.menu_item_state("viewLayoutLock").enabled);
    assert!(ctrl.menu_item_state("gridTagsHideMenuItem").enabled);
    for id in [
        "panelCloseGrid",
        "panelFloatGrid",
        "movePanel",
        "viewResetSideBars",
        "showExplorer",
    ] {
        assert_eq!(ctrl.menu_item_state(id).reason, "Layout is locked", "{id}");
    }
    assert!(!ctrl.apply_preset(PRESET_TIMING));
    assert_eq!(ctrl.preset(), PRESET_EDITING);
    assert!(ctrl.set_locked(false));
}

// parity: WorkspaceLayoutTest::aCommandStillShowsItsPanelWhileLocked
#[test]
fn a_command_still_shows_its_panel_while_locked() {
    let tmp = TempDir::new("command-shows-locked");
    let mut ctrl = start_controller(&tmp);
    ctrl.host_mut().set_open("Search", false);
    assert!(!ctrl.host().is_open("Search"));
    assert!(ctrl.set_locked(true));
    ctrl.show_panel_for_command("Search");
    assert!(ctrl.host().is_open("Search"));
    assert!(!ctrl.host().is_floating("Search"));
    assert!(ctrl.locked());
    assert!(ctrl.set_locked(false));
}
