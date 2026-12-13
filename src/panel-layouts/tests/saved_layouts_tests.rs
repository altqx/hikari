use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_hotkeys::{
    HotkeyKey, HotkeyMap, hotkey_id_of, hotkey_name, is_retired_hotkey, load_default_hotkeys,
};
use hikari_i18n::I18n;
use hikari_panel_layouts::arrangement::{
    MAX_LAYOUT_BYTES, WorkspaceArrangement, parse_envelope_payload,
};
use hikari_panel_layouts::presets::{
    PRESET_EDITING, PRESET_KARAOKE, PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING,
};
use hikari_panel_layouts::workspace_layout::{
    FileLayoutCoordinator, PluginLayoutSource, RETIRED_LAYOUT_COMMANDS, SavedLayoutTier, TabStart,
    WorkspaceLayoutController, can_run_global_hotkey, prune_retired_hotkey_lines,
    retired_hotkey_window,
};
use hikari_settings::tiers::Tier;
use hikari_workspace::{SessionTab, write_legacy_session};
use serde_json::{Value, json};

const MINIMAL_ASS: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line one\n";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-saved-layouts-{tag}-{}-{id}",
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

fn names_in_file(path: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    val["layouts"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

// parity: SavedLayoutsTest::theMenusListTheLayouts
#[test]
fn the_menus_list_the_layouts() {
    let tmp = TempDir::new("menus-list");
    let mut ctrl = start_controller(&tmp);
    assert_eq!(ctrl.layout_label(), PRESET_EDITING);
    for prefix in ["viewLayout", "switcher"] {
        for preset in [
            PRESET_EDITING,
            PRESET_TIMING,
            PRESET_TRANSLATION,
            PRESET_TYPESETTING,
            PRESET_KARAOKE,
        ] {
            let item = ctrl.menu_item_state(&format!("{prefix}Preset{preset}"));
            assert!(item.enabled);
            assert_eq!(item.checked, preset == PRESET_EDITING);
        }
        assert!(!ctrl.menu_item_state(&format!("{prefix}Manage")).enabled);
        assert!(ctrl.menu_item_state(&format!("{prefix}SaveAs")).enabled);
    }
    assert!(ctrl.apply_preset(PRESET_TIMING));
    assert!(!ctrl.host().is_open("Video"));
    assert_eq!(ctrl.layout_label(), PRESET_TIMING);
    assert!(ctrl.menu_item_state("viewLayoutPresetTiming").checked);
    assert!(!ctrl.menu_item_state("viewLayoutPresetEditing").checked);
}

// parity: SavedLayoutsTest::saveAndApplyALayout
#[test]
fn save_and_apply_a_layout() {
    let tmp = TempDir::new("save-and-apply");
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.host_mut().set_open("Audio", false);
        assert!(ctrl.save_layout_as("Subs only", Tier::Mine));
        assert_eq!(ctrl.layout(), "Subs only");
        assert_eq!(ctrl.layout_label(), "Subs only");
        assert_eq!(names_in_file(&tmp.layouts_file()), vec!["Subs only"]);
        assert!(!ctrl.menu_item_state("viewLayoutPresetEditing").checked);
        assert!(ctrl.menu_item_state("viewLayoutManage").enabled);

        assert!(ctrl.apply_preset(PRESET_EDITING));
        assert!(ctrl.host().is_open("Audio"));
        assert_eq!(ctrl.layout_label(), PRESET_EDITING);

        assert!(ctrl.apply_saved_layout("Subs only"));
        assert!(!ctrl.host().is_open("Audio"));
        for shown in ["Video", "Editor", "Grid"] {
            assert!(ctrl.host().is_open(shown));
        }
        assert_eq!(ctrl.layout_label(), "Subs only");
        assert!(ctrl.save_for_quit());
    }
    let validated =
        parse_envelope_payload(&fs::read(tmp.layout_file()).unwrap(), &en_i18n()).unwrap();
    assert_eq!(validated.layout, "Subs only");
}

// parity: SavedLayoutsTest::savedLayoutsAreGlobalAndPersist
#[test]
fn saved_layouts_are_global_and_persist() {
    let tmp = TempDir::new("global-and-persist");
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.add_tab(0, TabStart::Copy);
        ctrl.host_mut().set_open("Video", false);
        assert!(ctrl.save_layout_as("No video", Tier::Mine));

        ctrl.show_tab(1, TabStart::Copy);
        assert!(ctrl.apply_preset(PRESET_EDITING));
        assert!(ctrl.host().is_open("Video"));
        assert!(ctrl.apply_saved_layout("No video"));
        assert!(!ctrl.host().is_open("Video"));
        assert!(ctrl.apply_preset(PRESET_TYPESETTING));

        ctrl.show_tab(0, TabStart::Copy);
        assert!(!ctrl.host().is_open("Video"));
        assert_eq!(ctrl.layout_label(), "No video");
        assert!(ctrl.save_for_quit());
    }
    let mut ctrl = start_controller(&tmp);
    assert_eq!(ctrl.saved_layouts().len(), 1);
    assert_eq!(ctrl.saved_layouts()[0].name, "No video");
    assert!(ctrl.apply_preset(PRESET_EDITING));
    assert!(ctrl.host().is_open("Video"));
    assert!(ctrl.apply_saved_layout("No video"));
    assert!(!ctrl.host().is_open("Video"));
}

// parity: SavedLayoutsTest::resetGoesBackToTheTabsLayout
#[test]
fn reset_goes_back_to_the_tabs_layout() {
    let tmp = TempDir::new("reset-tabs-layout");
    let mut ctrl = start_controller(&tmp);
    ctrl.host_mut().set_open("Audio", false);
    assert!(ctrl.save_layout_as("Quiet", Tier::Mine));
    ctrl.host_mut().set_open("Audio", true);
    assert!(ctrl.reset_current_layout());
    assert!(!ctrl.host().is_open("Audio"));
    assert_eq!(ctrl.layout_label(), "Quiet");

    assert!(ctrl.apply_preset(PRESET_TIMING));
    assert!(!ctrl.host().is_open("Video"));
    ctrl.host_mut().set_open("Video", true);
    assert!(ctrl.reset_current_layout());
    assert!(!ctrl.host().is_open("Video"));
    assert_eq!(ctrl.layout_label(), PRESET_TIMING);
}

// parity: SavedLayoutsTest::renameAndDelete
#[test]
fn rename_and_delete() {
    let tmp = TempDir::new("rename-and-delete");
    let mut ctrl = start_controller(&tmp);
    ctrl.host_mut().set_open("Audio", false);
    assert!(ctrl.save_layout_as("First", Tier::Mine));
    assert!(ctrl.apply_preset(PRESET_TYPESETTING));
    assert!(ctrl.save_layout_as("Second", Tier::Mine));
    assert_eq!(names_in_file(&tmp.layouts_file()), vec!["First", "Second"]);

    assert!(ctrl.apply_saved_layout("First"));
    assert_eq!(ctrl.layout_label(), "First");
    assert!(
        ctrl.layout_name_problem("second", "First")
            .contains("Second")
    );
    assert!(!ctrl.rename_saved_layout("First", "second"));
    assert!(!ctrl.rename_saved_layout("First", PRESET_TIMING));
    assert_eq!(names_in_file(&tmp.layouts_file()), vec!["First", "Second"]);

    assert!(ctrl.rename_saved_layout("First", "  Main  "));
    assert_eq!(ctrl.layout_label(), "Main");
    assert_eq!(names_in_file(&tmp.layouts_file()), vec!["Main", "Second"]);

    assert!(ctrl.delete_saved_layout("Main"));
    assert_eq!(names_in_file(&tmp.layouts_file()), vec!["Second"]);
    assert!(ctrl.layout().is_empty());
    assert_eq!(ctrl.layout_label(), PRESET_EDITING);
    assert!(!ctrl.host().is_open("Audio"));
}

// parity: SavedLayoutsTest::aReferenceFollowsTheGrid
#[test]
fn a_reference_follows_the_grid() {
    let tmp = TempDir::new("reference-follows-grid");
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.host_mut().set_open("Grid", false);
        assert!(ctrl.save_layout_as("No grid", Tier::Mine));
        ctrl.host_mut().set_has_reference(true);
        assert!(!ctrl.host().is_open("Reference"));
        assert!(!ctrl.host().is_open("Grid"));
        assert_eq!(ctrl.layout_label(), "No grid");
    }
    let _ = fs::remove_file(tmp.layout_file());
    let mut ctrl = start_controller(&tmp);
    assert!(ctrl.host().is_open("Grid"));
    ctrl.host_mut().set_has_reference(true);
    assert!(ctrl.host().is_open("Reference"));

    assert!(ctrl.apply_preset(PRESET_TIMING));
    ctrl.file_writes().finish_writes();
    assert!(ctrl.host().is_open("Grid"));
    assert!(ctrl.host().is_open("Reference"));

    assert!(ctrl.reset_current_layout());
    assert!(ctrl.host().is_open("Grid"));
    assert!(ctrl.host().is_open("Reference"));

    ctrl.file_writes().finish_writes();
    assert!(ctrl.restore_backup());
    assert!(ctrl.host().is_open("Grid"));
    assert!(ctrl.host().is_open("Reference"));
}

// parity: SavedLayoutsTest::aHiddenVideoPausesAndTheFocusStaysShown
#[test]
fn a_hidden_video_pauses_and_the_focus_stays_shown() {
    let tmp = TempDir::new("hidden-video-focus");
    let mut ctrl = start_controller(&tmp);
    ctrl.host_mut().set_open("Video", false);
    assert!(ctrl.save_layout_as("No video", Tier::Mine));

    assert!(ctrl.apply_preset(PRESET_EDITING));
    assert!(ctrl.host().is_open("Video"));
    ctrl.host_mut().video_playing = true;
    assert!(ctrl.apply_saved_layout("No video"));
    assert!(!ctrl.host().is_open("Video"));
    assert!(!ctrl.host().video_playing);

    assert!(ctrl.apply_preset(PRESET_EDITING));
    ctrl.host_mut().video_playing = true;
    assert!(ctrl.apply_preset(PRESET_TIMING));
    assert!(!ctrl.host().is_open("Video"));
    assert!(!ctrl.host().video_playing);

    assert!(ctrl.apply_preset(PRESET_EDITING));
    ctrl.host_mut().video_playing = true;
    assert!(ctrl.apply_preset(PRESET_TRANSLATION));
    assert!(!ctrl.host().is_open("Audio"));
    assert!(ctrl.host().video_playing);

    assert!(ctrl.apply_preset(PRESET_EDITING));
    ctrl.host_mut().set_focus("Audio");
    assert_eq!(ctrl.host().focused_panel, "Audio");
    assert!(ctrl.apply_preset(PRESET_TYPESETTING));
    assert!(!ctrl.host().is_open("Audio"));
    assert_eq!(ctrl.host().focused_panel, "Grid");
}

// parity: SavedLayoutsTest::theBackupNamesItsLayout
#[test]
fn the_backup_names_its_layout() {
    let tmp = TempDir::new("backup-names-layout");
    let mut ctrl = start_controller(&tmp);
    ctrl.host_mut().set_open("Audio", false);
    assert!(ctrl.save_layout_as("Foo", Tier::Mine));
    ctrl.file_writes().finish_writes();

    assert!(ctrl.apply_preset(PRESET_EDITING));
    ctrl.file_writes().finish_writes();
    assert!(ctrl.host().is_open("Audio"));

    assert!(ctrl.apply_saved_layout("Foo"));
    ctrl.file_writes().finish_writes();
    assert_eq!(ctrl.layout_label(), "Foo");
    assert!(!ctrl.host().is_open("Audio"));

    assert!(ctrl.restore_backup());
    ctrl.file_writes().finish_writes();
    assert!(ctrl.host().is_open("Audio"));
    assert_eq!(ctrl.layout_label(), PRESET_EDITING);
    assert!(ctrl.layout().is_empty());

    assert!(ctrl.restore_backup());
    ctrl.file_writes().finish_writes();
    assert!(!ctrl.host().is_open("Audio"));
    assert_eq!(ctrl.layout_label(), "Foo");

    assert!(ctrl.restore_backup());
    ctrl.file_writes().finish_writes();
    assert_eq!(ctrl.layout_label(), PRESET_EDITING);

    assert!(ctrl.save_layout_as("Bar", Tier::Mine));
    ctrl.file_writes().finish_writes();
    let mut backup: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    assert_eq!(
        backup.as_object_mut().unwrap().remove("layout"),
        Some(json!("Bar"))
    );
    fs::write(
        tmp.path.join("layout.json.bak"),
        serde_json::to_vec(&backup).unwrap(),
    )
    .unwrap();

    assert!(ctrl.restore_backup());
    ctrl.file_writes().finish_writes();
    assert_eq!(ctrl.layout_label(), PRESET_EDITING);
    let saved: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    assert!(saved.get("layout").is_none());
}

// parity: SavedLayoutsTest::aPanelLayoutNotWrittenIsSaid
#[test]
fn a_panel_layout_not_written_is_said() {
    let tmp = TempDir::new("panel-not-written");
    let mut ctrl = start_controller(&tmp);
    ctrl.file_writes().finish_writes();
    let _ = fs::remove_file(tmp.layout_file());
    fs::create_dir(tmp.layout_file()).unwrap();

    ctrl.host_mut().set_open("Audio", false);
    assert!(ctrl.save_layout_as("Quiet", Tier::Mine));
    assert!(ctrl.notice().contains("panel layout could not be written"));
    assert_eq!(names_in_file(&tmp.layouts_file()), vec!["Quiet"]);

    fs::remove_dir(tmp.layout_file()).unwrap();
    assert!(ctrl.save());
    ctrl.file_writes().finish_writes();
    assert!(!ctrl.notice().contains("panel layout could not be written"));
    let saved: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    assert_eq!(saved["layout"], json!("Quiet"));
}

// parity: SavedLayoutsTest::bothRecoveryNoticesAreShown
#[test]
fn both_recovery_notices_are_shown() {
    let tmp = TempDir::new("both-notices");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.save_layout_as("Mine", Tier::Mine));
        assert!(ctrl.save_for_quit());
    }
    fs::write(tmp.layouts_file(), b"{not json").unwrap();
    fs::write(tmp.layout_file(), b"{not json").unwrap();

    let mut ctrl = start_controller(&tmp);
    assert!(ctrl.notice().contains("layouts.json.unrestored"));
    assert!(ctrl.notice().contains("layout.json.unrestored"));
    assert!(ctrl.apply_preset(PRESET_TIMING));
    assert!(ctrl.notice().contains("layouts.json.unrestored"));
    assert!(!ctrl.notice().contains("panel layout"));
    ctrl.dismiss_notice();
    assert!(ctrl.notice().is_empty());
}

// parity: SavedLayoutsTest::aMissingLayoutIsNoOrigin
#[test]
fn a_missing_layout_is_no_origin() {
    let tmp = TempDir::new("missing-origin");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.save_for_quit());
    }
    let mut env: Value = serde_json::from_slice(&fs::read(tmp.layout_file()).unwrap()).unwrap();
    env["layout"] = json!("Ghost");
    fs::write(tmp.layout_file(), serde_json::to_vec(&env).unwrap()).unwrap();

    let mut ctrl = start_controller(&tmp);
    assert!(ctrl.layout().is_empty());
    let other = 999_999u64;
    let ghost_arr = WorkspaceArrangement::new(PRESET_TIMING, Vec::new()).with_layout("Ghost");
    assert!(ctrl.set_tab_arrangement(other, &ghost_arr.serialise(), ""));
    assert!(ctrl.tab_arrangement(other).unwrap().layout.is_empty());

    ctrl.add_tab(0, TabStart::Copy);
    ctrl.show_tab(1, TabStart::Copy);
    assert!(ctrl.apply_preset(PRESET_TYPESETTING));
    assert!(ctrl.save_layout_as("Ghost", Tier::Mine));
    assert!(ctrl.tab_arrangement(other).unwrap().layout.is_empty());

    ctrl.show_tab(0, TabStart::Copy);
    assert_eq!(ctrl.layout_label(), PRESET_EDITING);
    assert!(ctrl.layout().is_empty());
}

// parity: SavedLayoutsTest::presetNamesInOtherLanguagesAreRefused
#[test]
fn preset_names_in_other_languages_are_refused() {
    let tmp = TempDir::new("other-lang-presets");
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.reserve_preset_names(vec!["Edycja".to_owned()]);
        assert!(ctrl.save_layout_as("Mine", Tier::Mine));
        assert_eq!(
            ctrl.layout_name_problem("edycja", ""),
            "Edycja is a built-in layout."
        );
        assert!(!ctrl.save_layout_as("EDYCJA", Tier::Mine));
        assert!(ctrl.save_for_quit());
    }
    let mut file: Value = serde_json::from_slice(&fs::read(tmp.layouts_file()).unwrap()).unwrap();
    let mut polish = file["layouts"][0].clone();
    polish["name"] = json!("Edycja");
    file["layouts"].as_array_mut().unwrap().push(polish);
    let before = serde_json::to_vec_pretty(&file).unwrap();
    fs::write(tmp.layouts_file(), &before).unwrap();

    let mut ctrl = WorkspaceLayoutController::new(
        Some(tmp.layout_file()),
        Some(tmp.layouts_file()),
        en_i18n(),
    );
    ctrl.reserve_preset_names(vec!["Edycja".to_owned()]);
    ctrl.capture_default();
    ctrl.restore_saved();
    assert_eq!(ctrl.saved_layouts().len(), 1);
    assert_eq!(ctrl.saved_layouts()[0].name, "Mine");
    assert!(ctrl.notice().contains("layouts.json.unrestored"));
    assert_eq!(
        fs::read(tmp.path.join("layouts.json.unrestored")).unwrap(),
        before
    );
}

// parity: SavedLayoutsTest::aChangeNotWrittenIsUndone
#[test]
fn a_change_not_written_is_undone() {
    let tmp = TempDir::new("change-undone");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.save_layout_as("First", Tier::Mine));
        assert_eq!(ctrl.layout_label(), "First");
        fs::remove_file(tmp.layouts_file()).unwrap();
        fs::create_dir(tmp.layouts_file()).unwrap();

        assert!(!ctrl.save_layout_as("Second", Tier::Mine));
        assert!(ctrl.notice().contains("could not be written"));
        assert_eq!(ctrl.saved_layouts().len(), 1);
        assert_eq!(ctrl.layout_label(), "First");

        assert!(!ctrl.rename_saved_layout("First", "Other"));
        assert_eq!(ctrl.saved_layout_named("First").as_deref(), Some("First"));
        assert_eq!(ctrl.layout_label(), "First");

        assert!(!ctrl.delete_saved_layout("First"));
        assert_eq!(ctrl.saved_layouts().len(), 1);
        assert_eq!(ctrl.layout_label(), "First");

        fs::remove_dir(tmp.layouts_file()).unwrap();
        assert!(ctrl.delete_saved_layout("First"));
        assert!(names_in_file(&tmp.layouts_file()).is_empty());
        assert_eq!(ctrl.layout_label(), PRESET_EDITING);
        assert!(ctrl.notice().is_empty());
        assert!(ctrl.save_for_quit());
    }

    let pad = "x".repeat(MAX_LAYOUT_BYTES - 2_000);
    let nearly_full = serde_json::to_vec_pretty(&json!({
        "schema": 1,
        "layouts": [{
            "name": "Padding",
            "arrangement": { "pad": pad }
        }]
    }))
    .unwrap();
    fs::write(tmp.layouts_file(), &nearly_full).unwrap();

    let mut ctrl = start_controller(&tmp);
    assert_eq!(ctrl.saved_layouts().len(), 1);
    assert!(!ctrl.save_layout_as("Big", Tier::Mine));
    assert!(ctrl.notice().contains("larger than"));
    assert_eq!(ctrl.saved_layouts().len(), 1);
    assert_eq!(ctrl.layout_label(), PRESET_EDITING);

    assert!(ctrl.delete_saved_layout("Padding"));
    assert!(ctrl.save_layout_as("Big", Tier::Mine));
}

// parity: SavedLayoutsTest::namesAndReplacing
#[test]
fn names_and_replacing() {
    let tmp = TempDir::new("names-replacing");
    let mut ctrl = start_controller(&tmp);
    assert!(!ctrl.layout_name_problem("", "").is_empty());
    assert!(!ctrl.layout_name_problem("   ", "").is_empty());
    assert!(!ctrl.layout_name_problem("editing", "").is_empty());
    assert!(!ctrl.layout_name_problem("TYPESETTING", "").is_empty());
    assert!(!ctrl.layout_name_problem(&"x".repeat(65), "").is_empty());
    assert!(ctrl.layout_name_problem(&"x".repeat(64), "").is_empty());
    assert!(!ctrl.layout_name_problem("two\nlines", "").is_empty());
    assert!(!ctrl.layout_name_problem("a\ttab", "").is_empty());
    assert!(ctrl.layout_name_problem("Mine", "").is_empty());
    assert!(!ctrl.save_layout_as(PRESET_EDITING, Tier::Mine));
    assert!(ctrl.saved_layouts().is_empty());

    ctrl.host_mut().set_open("Audio", false);
    assert!(ctrl.save_layout_as("Mine", Tier::Mine));
    assert_eq!(ctrl.saved_layout_named("mine").as_deref(), Some("Mine"));

    ctrl.host_mut().set_open("Audio", true);
    ctrl.host_mut().set_open("Video", false);
    assert!(ctrl.save_layout_as("MINE", Tier::Mine));
    assert_eq!(names_in_file(&tmp.layouts_file()), vec!["MINE"]);

    assert!(ctrl.apply_preset(PRESET_EDITING));
    assert!(ctrl.host().is_open("Video"));
    assert!(ctrl.apply_saved_layout("MINE"));
    assert!(!ctrl.host().is_open("Video"));
    assert!(ctrl.host().is_open("Audio"));
}

// parity: SavedLayoutsTest::unusableLayoutsAreKept
#[test]
fn unusable_layouts_are_kept() {
    let tmp = TempDir::new("unusable-kept");
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.save_layout_as("Good", Tier::Mine));
        assert!(ctrl.save_for_quit());
    }
    let mut file: Value = serde_json::from_slice(&fs::read(tmp.layouts_file()).unwrap()).unwrap();
    let mut newer = file["layouts"][0].clone();
    newer["name"] = json!("From a newer version");
    newer["arrangement"]["engine"] = json!("KDDockWidgets 9.0");
    file["layouts"].as_array_mut().unwrap().push(newer.clone());
    fs::write(
        tmp.layouts_file(),
        serde_json::to_vec_pretty(&file).unwrap(),
    )
    .unwrap();

    let mut ctrl = start_controller(&tmp);
    let saved = ctrl.saved_layouts();
    assert_eq!(saved.len(), 2);
    assert!(saved[0].usable);
    assert!(!saved[1].usable);
    assert!(!saved[1].problem.is_empty());
    assert!(!ctrl.apply_saved_layout("From a newer version"));

    assert!(ctrl.save_layout_as("Another", Tier::Mine));
    let written: Value = serde_json::from_slice(&fs::read(tmp.layouts_file()).unwrap()).unwrap();
    let arr = written["layouts"].as_array().unwrap();
    assert_eq!(arr.len(), 3);
    assert_eq!(arr[1], newer);

    let usable = arr[0]["arrangement"].clone();
    let odd = json!({
        "schema": 1,
        "layouts": [
            arr[0],
            { "arrangement": usable },
            arr[0],
            42,
            { "name": "timing", "arrangement": usable },
            { "name": "n".repeat(65), "arrangement": usable },
            { "name": "two\nlines", "arrangement": usable },
        ]
    });
    let with_odd = serde_json::to_vec_pretty(&odd).unwrap();
    fs::write(tmp.layouts_file(), &with_odd).unwrap();

    let ctrl2 = start_controller(&tmp);
    assert_eq!(ctrl2.saved_layouts().len(), 1);
    assert_eq!(ctrl2.saved_layouts()[0].name, "Good");
    assert!(ctrl2.notice().contains("layouts.json.unrestored"));
    assert_eq!(
        fs::read(tmp.path.join("layouts.json.unrestored")).unwrap(),
        with_odd
    );
}

// parity: SavedLayoutsTest::aPluginsLayoutsAreReadOnlyAndYoursWin
#[test]
fn a_plugins_layouts_are_read_only_and_yours_win() {
    let tmp = TempDir::new("plugin-layouts");
    let quiet_path = tmp.file("plugin-quiet.json");
    let broken_path = tmp.file("plugin-broken.json");
    {
        let mut seed = start_controller(&tmp);
        seed.host_mut().set_open("Audio", false);
        let arr = WorkspaceArrangement::new(PRESET_EDITING, seed.host().serialize_payload());
        fs::write(&quiet_path, arr.serialise_indented()).unwrap();
        fs::write(&broken_path, b"{not json").unwrap();
    }
    let _ = fs::remove_file(tmp.layout_file());
    let _ = fs::remove_file(tmp.layouts_file());

    let sources = vec![
        PluginLayoutSource {
            title: "Quiet".to_owned(),
            plugin_name: "Kit".to_owned(),
            path: quiet_path.clone(),
        },
        PluginLayoutSource {
            title: "Broken".to_owned(),
            plugin_name: "Kit".to_owned(),
            path: broken_path,
        },
    ];
    {
        let mut ctrl = start_controller(&tmp);
        ctrl.set_plugin_layouts(sources.clone());
        let rows = ctrl.saved_layouts();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Quiet (Kit)");
        assert!(rows[0].usable);
        assert_eq!(rows[0].tier, SavedLayoutTier::Plugin);
        assert_eq!(rows[0].icon_role, "plugins");
        assert_eq!(rows[1].name, "Broken (Kit)");
        assert!(!rows[1].usable);
        assert!(!rows[1].problem.is_empty());

        assert!(ctrl.host().is_open("Audio"));
        assert!(ctrl.apply_saved_layout("Quiet (Kit)"));
        assert!(!ctrl.host().is_open("Audio"));
        assert_eq!(ctrl.layout_label(), "Quiet (Kit)");

        ctrl.host_mut().set_open("Audio", true);
        assert!(ctrl.reset_current_layout());
        assert!(!ctrl.host().is_open("Audio"));

        assert!(!ctrl.rename_saved_layout("Quiet (Kit)", "Renamed"));
        assert!(!ctrl.delete_saved_layout("Quiet (Kit)"));
        assert!(!tmp.layouts_file().exists());
        assert!(ctrl.save_for_quit());
    }

    let mut ctrl = WorkspaceLayoutController::new(
        Some(tmp.layout_file()),
        Some(tmp.layouts_file()),
        en_i18n(),
    );
    ctrl.wait_for_plugin_layouts();
    ctrl.capture_default();
    ctrl.restore_saved();
    ctrl.set_plugin_layouts(sources);
    assert_eq!(ctrl.layout_label(), "Quiet (Kit)");
    assert_eq!(ctrl.layout(), "Quiet (Kit)");

    assert!(ctrl.save_layout_as("Quiet (Kit)", Tier::Mine));
    assert_eq!(names_in_file(&tmp.layouts_file()), vec!["Quiet (Kit)"]);
    let rows = ctrl.saved_layouts();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].tier, SavedLayoutTier::Mine);

    assert!(ctrl.delete_saved_layout("Quiet (Kit)"));
    let rows = ctrl.saved_layouts();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].tier, SavedLayoutTier::Plugin);

    assert!(ctrl.apply_saved_layout("Quiet (Kit)"));
    ctrl.set_plugin_layouts(Vec::new());
    assert!(ctrl.saved_layouts().is_empty());
    assert!(ctrl.layout().is_empty());

    assert!(ctrl.save_layout_as("Kept", Tier::Mine));
    fs::remove_file(tmp.layouts_file()).unwrap();
    ctrl.set_plugin_layouts(Vec::new());
    assert_eq!(ctrl.saved_layouts().len(), 1);
    assert_eq!(ctrl.saved_layouts()[0].name, "Kept");
    assert!(ctrl.apply_saved_layout("Kept"));
}

// parity: SavedLayoutsTest::unreadableFilesAreNotWrittenOver
#[test]
fn unreadable_files_are_not_written_over() {
    let tmp = TempDir::new("unreadable-files");
    fs::create_dir(tmp.layouts_file()).unwrap();
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.notice().contains("could not be read or copied"));
        assert!(ctrl.saved_layouts().is_empty());
        assert!(!ctrl.save_layout_as("First", Tier::Mine));
        assert!(ctrl.saved_layouts().is_empty());
        assert_eq!(ctrl.layout_label(), PRESET_EDITING);
    }
    assert!(tmp.layouts_file().is_dir());
    fs::remove_dir(tmp.layouts_file()).unwrap();

    let _ = fs::remove_file(tmp.layout_file());
    fs::create_dir(tmp.layout_file()).unwrap();
    {
        let mut ctrl = start_controller(&tmp);
        assert!(ctrl.notice().contains("could not be read or copied"));
        ctrl.host_mut().set_open("Audio", false);
        assert!(!ctrl.save());
        assert!(!ctrl.save_for_quit());
    }
    assert!(tmp.layout_file().is_dir());
    fs::remove_dir(tmp.layout_file()).unwrap();
}

// parity: SavedLayoutsTest::retiredCommandsAreGone
#[test]
fn retired_commands_are_gone() {
    let i18n = en_i18n();
    let mut defaults = HotkeyMap::new();
    load_default_hotkeys(&mut defaults, false);
    for &symbol in RETIRED_LAYOUT_COMMANDS {
        let id = hotkey_id_of(symbol).expect("retired symbol still has an ID");
        assert!(is_retired_hotkey(id), "{symbol}");
        assert!(hotkey_name(id).is_none(), "{symbol}");
        assert!(
            !defaults.contains_key(&HotkeyKey {
                id,
                window: retired_hotkey_window(),
            }),
            "{symbol}"
        );
        assert!(!can_run_global_hotkey(symbol), "{symbol}");
    }

    let hotkeys_in = vec![
        "GLOBAL_VIEW_ALL G=Ctrl-Alt-1".to_owned(),
        "GLOBAL_EDITOR G=Ctrl-E".to_owned(),
        "GLOBAL_SAVE G=Ctrl-S".to_owned(),
    ];
    let (kept_main, logs_main) = prune_retired_hotkey_lines(&hotkeys_in, &i18n);
    assert_eq!(kept_main, vec!["GLOBAL_SAVE G=Ctrl-S"]);
    let log_text = logs_main.join("\n");
    assert!(log_text.contains("The shortcut Ctrl-Alt-1 of “View all” was removed"));
    assert!(log_text.contains("The shortcut Ctrl-E of “Enable / Disable editor” was removed"));

    let audio_in = vec!["GLOBAL_VIEW_SUBS A=Ctrl-Alt-5".to_owned()];
    let (kept_audio, logs_audio) = prune_retired_hotkey_lines(&audio_in, &i18n);
    assert!(kept_audio.is_empty());
    assert!(logs_audio[0].contains("The shortcut Ctrl-Alt-5 of “View only subtitles” was removed"));

    // Second pass produces no further removal logs.
    let (_, logs_second) = prune_retired_hotkey_lines(&kept_main, &i18n);
    assert!(logs_second.is_empty());
}

// parity: SavedLayoutsTest::aPlayerLayoutSessionTabOpensWithTheEditor
#[test]
fn a_player_layout_session_tab_opens_with_the_editor() {
    let tmp = TempDir::new("player-layout-session");
    let sub_path = tmp.file("p.ass");
    fs::write(&sub_path, MINIMAL_ASS).unwrap();
    let tab = SessionTab {
        subtitles: sub_path.display().to_string(),
        ..SessionTab::default()
    };
    let legacy =
        write_legacy_session("HikariSub v1", false, &[tab]).replace("Editor: 1", "Editor: 0");

    let mut coord = FileLayoutCoordinator::new(
        Some(tmp.layout_file()),
        Some(tmp.layouts_file()),
        None,
        en_i18n(),
    );
    coord.layouts.capture_default();
    coord.layouts.restore_saved();

    let opened = coord.open_legacy_session(&legacy).unwrap();
    assert_eq!(opened.len(), 1);
    for shown in ["Video", "Audio", "Editor", "Grid"] {
        assert!(coord.layouts.host().is_open(shown), "{shown}");
    }

    let session_path = tmp.file("last-session.json");
    let written = coord.save_last_session(&session_path).unwrap();
    assert!(written.starts_with(b"{"));
    let json_val: Value = serde_json::from_slice(&written).unwrap();
    let tab_obj = json_val["tabs"][0].as_object().unwrap();
    assert!(tab_obj.contains_key("subtitles"));
    assert!(!tab_obj.contains_key("editor"));
}
