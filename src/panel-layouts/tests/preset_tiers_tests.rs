#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_panel_layouts::preset_tiers::{
    ExportRecipe, ExportRecipeStep, PresetCategory, TieredDialogPresets, TieredExportRecipes,
    TieredShiftPresetStore, project_preset_names,
};
use hikari_settings::tiered_presets::{PresetsFile, presets_of_rows};
use hikari_settings::tiers::{ClashAction, ClashChoice, Tier};
use hikari_settings::{FileStorage, SettingValue, Settings, ids};
use serde_json::{Map as JsonMap, Value as JsonValue, json};

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    root: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-panel-layouts-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("user")).unwrap();
        fs::create_dir_all(root.join("show")).unwrap();
        Self { root }
    }

    fn user_dir(&self) -> PathBuf {
        self.root.join("user")
    }

    fn project_dir(&self) -> PathBuf {
        self.root.join("show")
    }

    fn presets_file(&self) -> PathBuf {
        self.project_dir().join(".hikari").join("presets.toml")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_all(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn preset_json(name: &str, values: JsonValue) -> String {
    json!({ "name": name, "values": values }).to_string()
}

fn store_preset_names(store: &Settings<FileStorage>, key: &str) -> Vec<String> {
    presets_of_rows(&store.list(key))
        .into_iter()
        .map(|p| p.name)
        .collect()
}

// parity: PresetTiersTests::shiftPresetsHideMineByNameAndResolveTheProjectFirst
#[test]
fn shift_presets_hide_mine_by_name_and_resolve_the_project_first() {
    let tmp = TempDir::new("shift");
    {
        let mut store = Settings::new(FileStorage::open(tmp.user_dir()));
        store
            .set(
                ids::SHIFT_TIMES_PRESETS,
                SettingValue::List(vec![
                    preset_json("Late", json!({ "timeMs": 100 })),
                    preset_json("Own", json!({ "timeMs": 200 })),
                ]),
            )
            .unwrap();
        store
            .set(ids::SHIFT_TIMES_PRESET, SettingValue::Text("Late".into()))
            .unwrap();
        store.storage_mut().flush();
    }
    write_all(
        &tmp.presets_file(),
        "version = 1\n[shiftTimes]\npresets = ['{\"name\":\"Late\",\"values\":{\"timeMs\":900}}']\n",
    );

    let mut store = Settings::new(FileStorage::open(tmp.user_dir()));
    let mut shift = TieredShiftPresetStore::new(&mut store);
    assert!(!shift.has_project());
    let keys = |s: &TieredShiftPresetStore<'_>| -> Vec<String> {
        s.rows(PresetCategory::Shift)
            .into_iter()
            .map(|r| r.key())
            .collect()
    };
    assert_eq!(keys(&shift), vec!["mine:Late", "mine:Own"]);

    shift.set_project_root(Some(tmp.project_dir()));
    assert!(shift.has_project());
    assert_eq!(
        keys(&shift),
        vec!["project:Late", "mine:Late (hidden)", "mine:Own"]
    );
    assert_eq!(
        shift.visible_names(PresetCategory::Shift),
        vec!["Late", "Own"]
    );
    assert_eq!(
        shift.active_tier(PresetCategory::Shift),
        Some(Tier::Project)
    );

    assert!(shift.apply(PresetCategory::Shift, "Late", None));
    assert_eq!(shift.settings().time_ms, 900);
    assert!(shift.apply(PresetCategory::Shift, "Late", Some(Tier::Mine)));
    assert_eq!(shift.settings().time_ms, 100);
    assert_eq!(shift.active_tier(PresetCategory::Shift), Some(Tier::Mine));
    assert!(!shift.rename(PresetCategory::Shift, "Late", "Early", Tier::Mine));
    assert!(!shift.delete(PresetCategory::Shift, "Late", Tier::Mine));

    assert!(shift.rename(PresetCategory::Shift, "Late", "Early", Tier::Project));
    assert_eq!(
        project_preset_names(&tmp.project_dir(), ids::SHIFT_TIMES_PRESETS),
        vec!["Early"]
    );
    assert_eq!(keys(&shift), vec!["project:Early", "mine:Late", "mine:Own"]);

    shift.set_project_root(None);
    assert_eq!(keys(&shift), vec!["mine:Late", "mine:Own"]);
}

// parity: PresetTiersTests::postprocessorPresetsCopyAndMoveThroughTheClashReview
#[test]
fn postprocessor_presets_copy_and_move_through_the_clash_review() {
    let tmp = TempDir::new("pp");
    let mut store = Settings::new(FileStorage::open(tmp.user_dir()));
    store
        .set(
            ids::POSTPROCESSOR_PRESETS,
            SettingValue::List(vec![
                preset_json("Snap", json!({ "leadIn": 50 })),
                preset_json("Gaps", json!({ "leadIn": 70 })),
            ]),
        )
        .unwrap();
    store.storage_mut().flush();
    write_all(
        &tmp.presets_file(),
        "version = 1\n[postprocessor]\npresets = ['{\"name\":\"Snap\",\"values\":{\"leadIn\":300}}']\n",
    );

    let mut shift = TieredShiftPresetStore::new(&mut store);
    shift.set_project_root(Some(tmp.project_dir()));
    let pp = PresetCategory::Postprocessor;

    assert_eq!(
        shift.clash(pp, "Snap", Tier::Mine).as_deref(),
        Some("Snap (2)")
    );
    assert!(shift.clash(pp, "Gaps", Tier::Mine).is_none());

    let skip = ClashChoice {
        action: ClashAction::Skip,
        new_name: String::new(),
    };
    assert_eq!(
        shift.copy_to_other_tier(pp, "Snap", Tier::Mine, &skip),
        None
    );

    let rename = ClashChoice {
        action: ClashAction::Rename,
        new_name: String::new(),
    };
    assert_eq!(
        shift
            .copy_to_other_tier(pp, "Snap", Tier::Mine, &rename)
            .as_deref(),
        Some("Snap (2)")
    );
    assert_eq!(
        project_preset_names(&tmp.project_dir(), ids::POSTPROCESSOR_PRESETS),
        vec!["Snap", "Snap (2)"]
    );

    assert_eq!(
        shift
            .move_to_other_tier(pp, "Gaps", Tier::Mine, &rename)
            .as_deref(),
        Some("Gaps")
    );
    assert_eq!(
        project_preset_names(&tmp.project_dir(), ids::POSTPROCESSOR_PRESETS),
        vec!["Snap", "Snap (2)", "Gaps"]
    );

    let replace = ClashChoice {
        action: ClashAction::Replace,
        new_name: String::new(),
    };
    assert_eq!(
        shift
            .copy_to_other_tier(pp, "Snap", Tier::Project, &replace)
            .as_deref(),
        Some("Snap")
    );
    assert!(shift.apply(pp, "Snap", Some(Tier::Mine)));
    assert_eq!(shift.settings().lead_in, 300);

    shift.set_timing_preset("Gaps");
    assert_eq!(shift.timing_preset(), "Gaps");
    let timing = shift.timing_preset();
    assert!(shift.apply(pp, &timing, None));
    assert_eq!(shift.settings().lead_in, 70);
    assert_eq!(shift.active_tier(pp), Some(Tier::Project));
}

// parity: PresetTiersTests::savingGoesToTheChosenTierAndOpeningWritesNothing
#[test]
fn saving_goes_to_the_chosen_tier_and_opening_writes_nothing() {
    let tmp = TempDir::new("save-tier");
    let mut store = Settings::new(FileStorage::open(tmp.user_dir()));
    {
        let mut shift = TieredShiftPresetStore::new(&mut store);
        shift.set_project_root(Some(tmp.project_dir()));
        shift.set_time_ms(1500);
        assert!(!tmp.presets_file().exists());

        assert!(shift.save(PresetCategory::Shift, "House", Tier::Project));
        assert_eq!(
            project_preset_names(&tmp.project_dir(), ids::SHIFT_TIMES_PRESETS),
            vec!["House"]
        );
        assert_eq!(
            shift.active_tier(PresetCategory::Shift),
            Some(Tier::Project)
        );
        assert!(shift.save(PresetCategory::Shift, "House", Tier::Mine));
        assert_eq!(
            project_preset_names(&tmp.project_dir(), ids::SHIFT_TIMES_PRESETS),
            vec!["House"]
        );

        shift.set_project_root(None);
        assert!(shift.save(PresetCategory::Shift, "Alone", Tier::Project));
    }
    assert_eq!(
        store_preset_names(&store, ids::SHIFT_TIMES_PRESETS),
        vec!["House", "Alone"]
    );
}

// parity: PresetTiersTests::exportRecipesKeepTheirStepsInBothTiers
#[test]
fn export_recipes_keep_their_steps_in_both_tiers() {
    let tmp = TempDir::new("export-recipes");
    let fansub = ExportRecipe {
        steps: vec![
            ExportRecipeStep {
                id: "fix-styles".into(),
                enabled: true,
                options: BTreeMap::new(),
            },
            ExportRecipeStep {
                id: "transform-frame-rate".into(),
                enabled: false,
                options: BTreeMap::from([
                    ("input".into(), json!(23.976)),
                    ("output".into(), json!("constant")),
                    ("reverse".into(), json!(false)),
                ]),
            },
            ExportRecipeStep {
                id: "lua:sign-fx.lua/Sign blur pass".into(),
                enabled: true,
                options: BTreeMap::from([("strength".into(), json!(3))]),
            },
        ],
    };

    let mut store = Settings::new(FileStorage::open(tmp.user_dir()));
    {
        let mut recipes = TieredExportRecipes::new(&mut store);
        recipes.set_project_root(Some(tmp.project_dir()));
        assert!(recipes.save("Fansub release", Tier::Project, &fansub));
        assert!(recipes.save("Fansub release", Tier::Mine, &ExportRecipe::default()));
        assert_eq!(
            project_preset_names(&tmp.project_dir(), ids::EXPORT_RECIPES),
            vec!["Fansub release"]
        );
        let keys: Vec<String> = recipes.rows().into_iter().map(|r| r.key()).collect();
        assert_eq!(
            keys,
            vec!["project:Fansub release", "mine:Fansub release (hidden)"]
        );
    }

    let mut reopened = TieredExportRecipes::new(&mut store);
    reopened.set_project_root(Some(tmp.project_dir()));
    assert_eq!(
        reopened.recipe("Fansub release", None),
        Some(fansub.clone())
    );
    assert_eq!(
        reopened.recipe("Fansub release", Some(Tier::Mine)),
        Some(ExportRecipe::default())
    );
    assert_eq!(
        ExportRecipe::from_json_value(&fansub.to_json_value()),
        fansub
    );

    assert!(reopened.rename(Tier::Project, "Fansub release", "TV"));
    assert!(reopened.remove("Fansub release", Tier::Mine));
    assert!(!reopened.save("  ", Tier::Mine, &fansub));
    let keys: Vec<String> = reopened.rows().into_iter().map(|r| r.key()).collect();
    assert_eq!(keys, vec!["project:TV"]);

    reopened.set_project_root(None);
    assert!(reopened.save("Alone", Tier::Project, &fansub));
    assert_eq!(
        store_preset_names(&store, ids::EXPORT_RECIPES),
        vec!["Alone"]
    );
}

// parity: PresetTiersTests::dialogPresetsHideByDialogKeyAndName
#[test]
fn dialog_presets_hide_by_dialog_key_and_name() {
    let tmp = TempDir::new("dialog-presets");
    let mut store = Settings::new(FileStorage::open(tmp.user_dir()));
    let mut memory = TieredDialogPresets::new(&mut store);
    let blur = |v: f64| -> JsonMap<String, JsonValue> {
        let mut m = JsonMap::new();
        m.insert("blur".into(), json!(v));
        m
    };

    assert!(memory.save_preset("k1", "Soft", blur(1.0), Tier::Mine));
    assert!(memory.save_preset("k2", "Soft", blur(2.0), Tier::Mine));
    assert!(!memory.save_preset("k1", "Lost", blur(3.0), Tier::Project));
    assert!(!tmp.presets_file().exists());
    assert_eq!(memory.visible_names("k1"), vec!["Soft"]);
    assert!(memory.save_preset("k1", "Own", blur(3.0), Tier::Mine));

    memory.set_project_root(Some(tmp.project_dir()));
    assert!(memory.save_preset("k1", "Soft", blur(9.0), Tier::Project));
    let text = fs::read_to_string(tmp.presets_file()).unwrap();
    assert!(text.contains("dialogPresets") && !text.contains("\\t["));

    let row_keys = |m: &TieredDialogPresets<'_>, k: &str| -> Vec<String> {
        m.preset_rows(k).into_iter().map(|r| r.key()).collect()
    };
    assert_eq!(
        row_keys(&memory, "k1"),
        vec!["project:Soft", "mine:Soft (hidden)", "mine:Own"]
    );
    assert_eq!(row_keys(&memory, "k2"), vec!["mine:Soft"]);
    assert_eq!(memory.visible_names("k1"), vec!["Soft", "Own"]);
    assert_eq!(
        memory
            .preset("k1", "Soft", None)
            .unwrap()
            .get("blur")
            .and_then(JsonValue::as_f64),
        Some(9.0)
    );
    assert_eq!(
        memory
            .preset("k1", "Soft", Some(Tier::Mine))
            .unwrap()
            .get("blur")
            .and_then(JsonValue::as_f64),
        Some(1.0)
    );
    assert_eq!(
        memory
            .preset("k2", "Soft", None)
            .unwrap()
            .get("blur")
            .and_then(JsonValue::as_f64),
        Some(2.0)
    );

    assert!(!memory.delete_preset("k1", "Soft", Tier::Mine));
    assert_eq!(memory.preset_rows("k1").len(), 3);

    assert_eq!(
        memory.preset_clash("k1", "Soft", Tier::Mine).as_deref(),
        Some("Soft (2)")
    );
    assert!(memory.preset_clash("k1", "Own", Tier::Mine).is_none());

    let rename = ClashChoice {
        action: ClashAction::Rename,
        new_name: "Gentle".into(),
    };
    assert_eq!(
        memory
            .send_preset("k1", "Soft", Tier::Mine, &rename, true)
            .as_deref(),
        Some("Gentle")
    );
    assert_eq!(
        row_keys(&memory, "k1"),
        vec!["project:Soft", "project:Gentle", "mine:Own"]
    );

    let default_choice = ClashChoice {
        action: ClashAction::Skip,
        new_name: String::new(),
    };
    assert_eq!(
        memory
            .send_preset("k1", "Own", Tier::Mine, &default_choice, false)
            .as_deref(),
        Some("Own")
    );
    assert_eq!(
        row_keys(&memory, "k1"),
        vec![
            "project:Soft",
            "project:Gentle",
            "project:Own",
            "mine:Own (hidden)"
        ]
    );
    assert!(
        memory
            .send_preset("k1", "Own", Tier::Project, &default_choice, false)
            .is_none()
    );
    assert_eq!(memory.preset_rows("k1").len(), 4);

    let file = PresetsFile::open(tmp.project_dir());
    assert!(!file.list(ids::AUTOMATION_DIALOG_PRESETS).is_empty());

    memory.set_project_root(None);
    assert_eq!(row_keys(&memory, "k1"), vec!["mine:Own"]);
}
