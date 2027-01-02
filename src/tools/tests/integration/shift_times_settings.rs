use hikari_settings::{
    ClashAction, ClashChoice, Defaults, FileStorage, MemoryStorage, SettingValue, Settings,
    SettingsStorage, Tier, find_setting, ids,
};
use hikari_tools::{ShiftTimesState, ShiftTool};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-shift-settings-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn settings_on<S: SettingsStorage>(storage: S) -> Settings<S> {
    Settings::with_defaults(storage, Defaults::default())
}

fn save<S: SettingsStorage>(state: &mut ShiftTimesState, store: &mut Settings<S>) {
    let updates = state.setting_updates(store.integer(ids::SHIFT_TIMES_OPTIONS));
    for (id, value) in updates.into_iter().chain(state.preset_updates()) {
        store.set(id, value).expect("a known setting");
    }
    assert!(state.save_project());
}

fn names(state: &ShiftTimesState, tool: ShiftTool) -> Vec<(String, Tier, bool)> {
    let rows = state.preset_rows(tool).into_iter();
    rows.map(|row| (row.name, row.tier, row.hidden)).collect()
}

#[test]
fn shift_times_panel_starts_from_the_legacy_options() {
    let mut store = settings_on(MemoryStorage::default());
    let mut state = ShiftTimesState::load(&store);
    assert_eq!(state.settings().time_ms, 2000);
    assert!(!state.settings().forward);

    state.update_settings(|s, _, _| s.forward = true);
    save(&mut state, &mut store);
    assert_eq!(store.integer(ids::SHIFT_TIMES_OPTIONS), 1);
    assert_eq!(store.integer(ids::SHIFT_TIMES_TIME), 2000);
}

#[test]
fn shift_times_keeps_bits_legacy_does_not_know() {
    let tmp = TempDir::new("keeps-unknown-bits");
    let def = find_setting(ids::SHIFT_TIMES_OPTIONS).unwrap();
    {
        let mut storage = FileStorage::open(tmp.path());
        storage.write(def, SettingValue::Int(128 | 1));
        assert!(storage.flush());
    }
    let mut store = settings_on(FileStorage::open(tmp.path()));
    let mut state = ShiftTimesState::load(&store);
    assert!(state.settings().forward);
    state.update_settings(|s, _, _| {
        s.forward = false;
        s.move_to_video_time = true;
    });
    save(&mut state, &mut store);
    assert!(store.storage_mut().flush());

    let reopened = FileStorage::open(tmp.path());
    assert_eq!(reopened.read(def), Some(SettingValue::Int(128 | 4)));
}

#[test]
fn shift_profiles_become_presets_once() {
    let mut store = settings_on(MemoryStorage::default());
    let profile = "Start only: Time: 1500 Forward: 1 Frames: 0 MoveTagTimes: 0 MoveToStartTimes: 0 MoveToVideoTime: 0 MoveToVideoTime: 0 WhichLines: 0 StylesText:  WhichTimes: 1 EndTimeCorrection: 0";
    let signs_profile = "日本:字幕: Time: 1500 Forward: 1 Frames: 0 MoveTagTimes: 0 MoveToStartTimes: 0 MoveToVideoTime: 0 MoveToVideoTime: 0 WhichLines: 0 StylesText: Default,Top Sign WhichTimes: 1 EndTimeCorrection: 2";
    store
        .set(
            ids::SHIFT_TIMES_PROFILES,
            vec![profile.to_owned(), signs_profile.to_owned()],
        )
        .unwrap();
    store.set(ids::SHIFT_TIMES_WHICH_LINES, 2_i64).unwrap();

    let mut state = ShiftTimesState::load(&store);
    assert!(state.converted_profiles());
    assert_eq!(state.pp_which_lines(), 2);
    assert!(state.apply_preset(ShiftTool::Shift, "日本:字幕", None));
    assert_eq!(state.settings().styles, b"Default,Top Sign");
    assert_eq!(state.settings().which_times, 1);
    assert_eq!(state.settings().correct_end_times, 2);
    assert!(state.apply_preset(ShiftTool::Shift, "Start only", None));
    assert_eq!(state.settings().time_ms, 1500);
    assert_eq!(state.settings().which_times, 1);

    state.update_settings(|s, _, _| {
        s.postprocessor = 1;
        s.lead_in = 150;
    });
    assert_eq!(state.preset(ShiftTool::Shift), "Start only");
    assert!(state.save_preset(ShiftTool::Postprocessor, "TV", Tier::Mine));
    state.set_timing_preset("TV");
    save(&mut state, &mut store);

    let mut state = ShiftTimesState::load(&store);
    assert!(!state.converted_profiles());
    assert_eq!(state.preset(ShiftTool::Shift), "Start only");
    assert_eq!(state.preset(ShiftTool::Postprocessor), "TV");
    assert!(state.rename_preset(ShiftTool::Postprocessor, "TV", "Fansub TV", None));
    assert_eq!(state.timing_preset(), "Fansub TV");
    state
        .delete_preset(ShiftTool::Postprocessor, "Fansub TV", None)
        .expect("the preset is there");
    assert!(state.timing_preset().is_empty());
    assert!(state.preset(ShiftTool::Postprocessor).is_empty());
}

#[test]
fn project_presets_hide_and_trade_places_with_the_users() {
    const PP: ShiftTool = ShiftTool::Postprocessor;
    let project = TempDir::new("project-tier");
    let mut store = settings_on(MemoryStorage::default());
    let mut state = ShiftTimesState::load(&store);
    let lead_in = |state: &mut ShiftTimesState, ms| state.update_settings(|s, _, _| s.lead_in = ms);

    lead_in(&mut state, 100);
    assert!(state.save_preset(PP, "TV", Tier::Project));
    assert_eq!(state.preset_tier(PP), Tier::Mine);

    assert!(state.set_project_root(project.path()));
    lead_in(&mut state, 250);
    assert!(state.preset(PP).is_empty());
    assert!(state.save_preset(PP, "TV", Tier::Project));
    save(&mut state, &mut store);

    let mut state = ShiftTimesState::load(&store);
    assert!(state.set_project_root(project.path()));
    assert_eq!(
        names(&state, PP),
        [
            ("TV".to_owned(), Tier::Project, false),
            ("TV".to_owned(), Tier::Mine, true),
        ]
    );
    assert!(!state.rename_preset(PP, "TV", "Mine", Some(Tier::Mine)));
    assert!(state.delete_preset(PP, "TV", Some(Tier::Mine)).is_none());
    assert!(state.apply_preset(PP, "TV", Some(Tier::Mine)));
    assert_eq!(state.settings().lead_in, 100);

    let suggestion = state.preset_clash(PP, "TV", Tier::Mine).expect("a clash");
    let rename = ClashChoice {
        action: ClashAction::Rename,
        new_name: suggestion.clone(),
    };
    let landed = state.send_preset(PP, "TV", Tier::Mine, &rename, true);
    assert_eq!(landed.as_deref(), Some(suggestion.as_str()));
    assert_eq!(state.preset(PP), suggestion);
    assert_eq!(state.preset_tier(PP), Tier::Project);
    save(&mut state, &mut store);
    assert!(store.list(ids::POSTPROCESSOR_PRESETS).is_empty());

    let run = state.run_settings(PP);
    assert_eq!((run.lead_in, run.by_frames), (100, false));
    assert!(state.set_project_root(Path::new("")));
    assert!(names(&state, PP).is_empty());
}

#[test]
fn a_deleted_preset_comes_back_in_its_place_without_undoing_later_choices() {
    const PP: ShiftTool = ShiftTool::Postprocessor;
    let (project, other) = (TempDir::new("undo-delete"), TempDir::new("undo-other"));
    let mut state = ShiftTimesState::load(&settings_on(MemoryStorage::default()));
    assert!(state.set_project_root(project.path()));
    let save = |state: &mut ShiftTimesState, name, ms| {
        state.update_settings(|s, _, _| s.lead_in = ms);
        assert!(state.save_preset(PP, name, Tier::Project));
    };
    for (name, ms) in [("First", 100), ("TV", 250), ("Last", 300)] {
        save(&mut state, name, ms);
    }
    assert!(state.apply_preset(PP, "TV", None));
    state.set_timing_preset("TV");
    let before = (names(&state, PP), state.preset_updates());

    let deleted = state.delete_preset(PP, "TV", None).expect("deleted");
    assert!(state.restore_preset(&deleted));
    assert_eq!((names(&state, PP), state.preset_updates()), before);
    assert_eq!(state.preset_tier(PP), Tier::Project);

    let deleted = state.delete_preset(PP, "TV", None).expect("deleted");
    state.update_settings(|s, _, _| s.lead_in = 999);
    state.set_timing_preset("Last");
    assert!(state.restore_preset(&deleted));
    assert!(state.preset(PP).is_empty(), "the values are no longer TV's");
    assert_eq!(state.timing_preset(), "Last");
    assert!(state.apply_preset(PP, "TV", None));
    assert_eq!(state.settings().lead_in, 250);

    let deleted = state.delete_preset(PP, "TV", None).expect("deleted");
    save(&mut state, "TV", 500);
    assert!(!state.restore_preset(&deleted), "the newer TV stays");
    assert!(state.set_project_root(other.path()));
    assert!(!state.restore_preset(&deleted));
    assert!(names(&state, PP).is_empty());
}

#[test]
fn saving_a_project_preset_keeps_those_the_file_got_from_elsewhere() {
    const PP: ShiftTool = ShiftTool::Postprocessor;
    const SHIFT: ShiftTool = ShiftTool::Shift;
    let project = TempDir::new("project-outside");
    let store = settings_on(MemoryStorage::default());
    let open = || {
        let mut state = ShiftTimesState::load(&store);
        assert!(state.set_project_root(project.path()));
        state
    };
    let has = |tool, name: &str| names(&open(), tool).iter().any(|(known, ..)| known == name);

    let mut here = open();
    let mut elsewhere = open();
    assert!(elsewhere.save_preset(PP, "Pulled", Tier::Project) && elsewhere.save_project());
    assert!(here.save_preset(SHIFT, "Late", Tier::Project) && here.save_project());
    assert!(here.save_project());
    assert!(has(PP, "Pulled") && has(SHIFT, "Late"));

    let file = project.path().join(".hikari/presets.toml");
    let whole = fs::read(&file).expect("the presets file");
    fs::write(&file, "<<<<<<< ours").expect("break the file");
    let mut here = open();
    assert!(here.save_project());
    assert!(here.save_preset(SHIFT, "Early", Tier::Project) && !here.save_project());
    fs::write(&file, whole).expect("repair the file");
    assert!(here.save_project());
    assert!(has(PP, "Pulled") && has(SHIFT, "Late") && has(SHIFT, "Early"));
}
