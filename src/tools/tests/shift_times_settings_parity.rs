use hikari_settings::{
    FileStorage, MemoryStorage, SettingValue, SettingsStorage, find_setting, ids,
};
use hikari_tools::{ShiftTimesSettings, ShiftTimesSettingsStore, shift_profile_text};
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

fn contains_key(storage: &impl SettingsStorage, id: &str) -> bool {
    find_setting(id).is_some_and(|def| storage.read(def).is_some())
}

// parity: SettingsStoreTests::shiftTimesPanelStartsFromTheLegacyOptions
#[test]
fn shift_times_panel_starts_from_the_legacy_options() {
    let mut shift = ShiftTimesSettingsStore::new(MemoryStorage::default());
    assert_eq!(shift.settings().time_ms, 2000);
    assert!(!shift.settings().forward);
    assert!(!contains_key(shift.storage(), ids::SHIFT_TIMES_TIME));
    assert!(!contains_key(shift.storage(), ids::SHIFT_TIMES_OPTIONS));
    assert!(!contains_key(shift.storage(), ids::POSTPROCESSOR_ON));
    assert!(!contains_key(shift.storage(), ids::SHIFT_TIMES_PROFILES));

    shift.update_settings(|s, _, _| {
        s.forward = true;
    });
    assert_eq!(shift.store().integer(ids::SHIFT_TIMES_OPTIONS), 1);
    assert_eq!(shift.store().integer(ids::SHIFT_TIMES_TIME), 2000);
}

// parity: SettingsStoreTests::shiftTimesKeepsBitsLegacyDoesNotKnow
#[test]
fn shift_times_keeps_bits_legacy_does_not_know() {
    let tmp = TempDir::new("keeps-unknown-bits");
    {
        let mut storage = FileStorage::open(tmp.path());
        let def = find_setting(ids::SHIFT_TIMES_OPTIONS).unwrap();
        storage.write(def, SettingValue::Int(128 | 1));
        assert!(storage.flush());
    }
    let mut shift = ShiftTimesSettingsStore::new(FileStorage::open(tmp.path()));
    assert!(shift.settings().forward);
    shift.update_settings(|s, _, _| {
        s.forward = false;
        s.move_to_video_time = true;
    });
    assert!(shift.storage_mut().flush());

    let reopened = FileStorage::open(tmp.path());
    let def = find_setting(ids::SHIFT_TIMES_OPTIONS).unwrap();
    assert_eq!(reopened.read(def), Some(SettingValue::Int(128 | 4)));
}

// parity: SettingsStoreTests::shiftProfilesBecomePresetsOnce
#[test]
fn shift_profiles_become_presets_once() {
    let tmp = TempDir::new("profiles-to-presets");
    {
        let mut storage = FileStorage::open(tmp.path());
        let start_only = ShiftTimesSettings {
            time_ms: 1500,
            which_times: 1,
            ..ShiftTimesSettings::default()
        };
        storage.write(
            find_setting(ids::SHIFT_TIMES_PROFILES).unwrap(),
            SettingValue::List(vec![shift_profile_text("Start only", &start_only)]),
        );
        storage.write(
            find_setting(ids::SHIFT_TIMES_WHICH_LINES).unwrap(),
            SettingValue::Int(2),
        );
        let mut shift = ShiftTimesSettingsStore::new(storage);
        assert_eq!(shift.shift_preset_names(), vec!["Start only"]);
        assert!(!contains_key(shift.storage(), ids::SHIFT_TIMES_PROFILES));
        assert_eq!(shift.store().list(ids::SHIFT_TIMES_PRESETS).len(), 1);
        assert_eq!(shift.pp_which_lines(), 2);

        assert!(shift.apply_preset("shift", "Start only"));
        assert_eq!(shift.settings().time_ms, 1500);
        assert_eq!(shift.settings().which_times, 1);
        assert_eq!(shift.shift_preset(), "Start only");

        shift.update_settings(|s, _, _| {
            s.postprocessor = 1;
            s.lead_in = 150;
        });
        assert_eq!(shift.shift_preset(), "Start only");
        assert!(shift.save_preset("postprocessor", "TV"));
        shift.set_timing_preset("TV");
        assert!(!shift.save_preset("other", "TV"));
        assert!(shift.storage_mut().flush());
    }

    let mut storage = FileStorage::open(tmp.path());
    storage.write(
        find_setting(ids::SHIFT_TIMES_PROFILES).unwrap(),
        SettingValue::List(vec![String::from("Late: Time: 9000")]),
    );
    let mut shift = ShiftTimesSettingsStore::new(storage);
    assert_eq!(shift.shift_preset_names(), vec!["Start only"]);
    assert_eq!(shift.postprocessor_preset_names(), vec!["TV"]);
    assert_eq!(shift.shift_preset(), "Start only");
    assert_eq!(shift.postprocessor_preset(), "TV");
    assert_eq!(shift.timing_preset(), "TV");

    assert!(shift.rename_preset("postprocessor", "TV", "Fansub TV"));
    assert_eq!(shift.timing_preset(), "Fansub TV");
    assert!(shift.delete_preset("postprocessor", "Fansub TV"));
    assert!(shift.timing_preset().is_empty());
    assert!(shift.postprocessor_preset().is_empty());
}
