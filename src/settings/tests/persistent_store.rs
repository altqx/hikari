use hikari_settings::{
    Defaults, FileStorage, FileStore, HotkeyOverride, QtImportOptions, QtImportOutcome,
    SETTING_DEFINITIONS, SettingDisposition, SettingValue, Settings, SettingsFile, SettingsStorage,
    UserFolder, UserFolderEnv, WindowId, file_of, find_setting, ids, import_qt_profile,
    load_project_toml, migrations,
};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-settings-test-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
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

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/settings/qt-profile")
}

#[test]
fn ids_match_every_definition_one_to_one() {
    assert_eq!(ids::ALL_IDS.len(), SETTING_DEFINITIONS.len());
    let mut seen = BTreeSet::new();
    for (&id, def) in ids::ALL_IDS.iter().zip(SETTING_DEFINITIONS.iter()) {
        assert_eq!(id, def.id);
        assert!(seen.insert(id), "duplicate id {id}");
        assert!(find_setting(id).is_some());
    }
}

// parity: UserFolderTests::linuxFollowsXdgAndTheOverride, UserFolderTests::windowsUsesAppDataAndLocalAppData, UserFolderTests::theOldFoldersAreQtsAppFolders
#[test]
fn user_folder_follows_xdg_windows_portable_and_override() {
    let linux = UserFolder::locate(&UserFolderEnv {
        home: Some(String::from("/home/ada")),
        xdg_config_home: Some(String::from("/xdg/cfg")),
        xdg_cache_home: Some(String::from("/xdg/cache")),
        ..Default::default()
    });
    assert_eq!(linux.root(), Path::new("/xdg/cfg/hikarisub"));
    assert_eq!(linux.cache(), Path::new("/xdg/cache/hikarisub"));

    let rel_xdg = UserFolder::locate(&UserFolderEnv {
        home: Some(String::from("/home/ada")),
        xdg_config_home: Some(String::from("relative/cfg")),
        xdg_cache_home: Some(String::from("relative/cache")),
        ..Default::default()
    });
    assert_eq!(rel_xdg.root(), Path::new("/home/ada/.config/hikarisub"));
    assert_eq!(rel_xdg.cache(), Path::new("/home/ada/.cache/hikarisub"));

    let overridden = UserFolder::locate(&UserFolderEnv {
        user_dir_override: Some(String::from("/custom/user")),
        home: Some(String::from("/home/ada")),
        ..Default::default()
    });
    assert_eq!(overridden.root(), Path::new("/custom/user"));
    assert_eq!(overridden.cache(), Path::new("/custom/user/cache"));

    let portable = UserFolder::locate(&UserFolderEnv {
        portable: true,
        program_folder: Some(PathBuf::from("/opt/hikarisub")),
        home: Some(String::from("/home/ada")),
        ..Default::default()
    });
    assert_eq!(portable.root(), Path::new("/opt/hikarisub/user"));
    assert_eq!(portable.cache(), Path::new("/opt/hikarisub/user/cache"));

    let windows = UserFolder::locate(&UserFolderEnv {
        windows: true,
        app_data: Some(String::from("C:/Users/ada/AppData/Roaming")),
        local_app_data: Some(String::from("C:/Users/ada/AppData/Local")),
        ..Default::default()
    });
    assert_eq!(
        windows.root(),
        Path::new("C:/Users/ada/AppData/Roaming/HikariSub")
    );
    assert_eq!(
        windows.cache(),
        Path::new("C:/Users/ada/AppData/Local/HikariSub/cache")
    );

    let old_linux = UserFolder::old_qt_folders(&UserFolderEnv {
        home: Some(String::from("/home/ada")),
        xdg_config_home: Some(String::from("/xdg/cfg")),
        xdg_data_home: Some(String::from("/xdg/data")),
        ..Default::default()
    });
    assert_eq!(old_linux.config, Path::new("/xdg/cfg/HikariSub"));
    assert_eq!(old_linux.data, Path::new("/xdg/data/HikariSub"));
}

// parity: SettingsStoreTests::everySettingRoundTripsThroughTheFiles
#[test]
fn every_setting_round_trips_through_the_three_files() {
    let tmp = TempDir::new("roundtrip");
    let defaults = Defaults::default();
    let mut storage = FileStorage::open(tmp.path());
    let mut expected = Vec::new();
    for def in SETTING_DEFINITIONS {
        if def.disposition == SettingDisposition::Excluded || file_of(def) == SettingsFile::Hotkeys
        {
            continue;
        }
        let val = defaults.next_value(def);
        storage.write(def, val.clone());
        expected.push((def, val));
    }
    assert!(storage.flush());
    assert!(tmp.path().join("settings.toml").exists());
    assert!(tmp.path().join("state.json").exists());

    let reopened = FileStorage::open(tmp.path());
    assert!(reopened.problems().is_empty());
    for (def, val) in expected {
        assert_eq!(reopened.read(def), Some(val), "setting {}", def.id);
    }
}

// parity: SettingsStoreTests::onlyValuesThatDifferFromTheDefaultAreWritten, SettingsStoreTests::unknownKeysStay
#[test]
fn only_values_differing_from_default_are_kept_and_unknown_keys_stay() {
    let tmp = TempDir::new("defaults-unknown");
    fs::write(
        tmp.path().join("settings.toml"),
        "version = 1\n\n[custom]\nkeep = \"yes\"\n",
    )
    .unwrap();
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    let w = WindowId(1);
    store.set(ids::VIDEO_FIT_PANEL_TO_VIDEO, true).unwrap();
    assert!(store.boolean(ids::VIDEO_FIT_PANEL_TO_VIDEO, w));
    assert!(store.flush());

    let text = fs::read_to_string(tmp.path().join("settings.toml")).unwrap();
    assert!(text.contains("fitPanelToVideo = true"));
    assert!(text.contains("keep = \"yes\""));

    store.set(ids::VIDEO_FIT_PANEL_TO_VIDEO, false).unwrap();
    assert!(store.flush());
    let text = fs::read_to_string(tmp.path().join("settings.toml")).unwrap();
    assert!(!text.contains("fitPanelToVideo"));
    assert!(text.contains("keep = \"yes\""));
}

// parity: SettingsStoreTests::listsAreArraysAndTables
#[test]
fn structured_tag_buttons_presets_state_and_hotkeys_round_trip() {
    let tmp = TempDir::new("structured");
    let mut storage = FileStorage::open(tmp.path());
    let btn1 = find_setting(ids::EDITOR_TAG_BUTTON1).unwrap();
    let btn_val = SettingValue::Text(String::from("{\n\t\\bord2\n\t1\n\tBorder 2\n\tborder\n}"));
    storage.write(btn1, btn_val.clone());

    let presets = find_setting(ids::AUTOMATION_DIALOG_PRESETS).unwrap();
    let preset_val = SettingValue::List(vec![String::from(
        "kara.fx\t[{\"name\":\"Glow\",\"strength\":3}]",
    )]);
    storage.write(presets, preset_val.clone());

    let geom = find_setting(ids::WORKSPACE_DIALOG_GEOMETRY).unwrap();
    let geom_val = SettingValue::List(vec![String::from("styles\t10,20,800,600")]);
    storage.write(geom, geom_val.clone());

    let answers = find_setting(ids::AUTOMATION_DIALOG_ANSWERS).unwrap();
    let answers_val = SettingValue::List(vec![String::from("macro.1\t{\"count\":4}")]);
    storage.write(answers, answers_val.clone());

    storage.set_hotkey_override("global", "file.save", "Ctrl+Shift+S");
    let auto_hk = find_setting(ids::SHORTCUTS_AUTOMATION_MACROS).unwrap();
    let auto_val = SettingValue::List(vec![String::from("m1\tCtrl+1\tgrid\tMy Macro")]);
    storage.write(auto_hk, auto_val.clone());

    assert!(storage.flush());

    let settings_toml = fs::read_to_string(tmp.path().join("settings.toml")).unwrap();
    assert!(settings_toml.contains("[[editor.tagButton]]"));
    assert!(settings_toml.contains("automation.dialogPresets"));
    let state_json = fs::read_to_string(tmp.path().join("state.json")).unwrap();
    assert!(state_json.contains("\"version\": 1"));
    assert!(state_json.contains("800"));

    let reopened = FileStorage::open(tmp.path());
    assert_eq!(reopened.read(btn1), Some(btn_val));
    assert_eq!(reopened.read(presets), Some(preset_val));
    assert_eq!(reopened.read(geom), Some(geom_val));
    assert_eq!(reopened.read(answers), Some(answers_val));
    assert_eq!(reopened.read(auto_hk), Some(auto_val));
    assert_eq!(
        reopened.hotkey_overrides(),
        vec![HotkeyOverride {
            window: String::from("global"),
            action: String::from("file.save"),
            shortcut: String::from("Ctrl+Shift+S"),
        }]
    );
}

// parity: SettingsStoreTests::aBrokenFileIsKeptAndItsSettingsAreDefaults, SettingsStoreTests::aNewerVersionIsBroken
#[test]
fn broken_and_newer_version_files_are_kept_aside() {
    let tmp = TempDir::new("broken");
    fs::write(tmp.path().join("settings.toml"), "version = 2\n").unwrap();
    fs::write(tmp.path().join("state.json"), "{ not json").unwrap();

    let storage = FileStorage::open(tmp.path());
    assert_eq!(storage.problems().len(), 2);
    assert!(tmp.path().join("settings.toml.broken").exists());
    assert!(tmp.path().join("state.json.broken").exists());
    assert!(!tmp.path().join("settings.toml").exists());
    assert!(!tmp.path().join("state.json").exists());
}

// parity: SettingsStoreTests::anotherProcessesChangesStay, SettingsStoreTests::handEditsShowWhileItRuns
#[test]
fn reload_keeps_uncommitted_changes_and_merges_concurrent_edits() {
    let tmp = TempDir::new("reload-merge");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    let w = WindowId(1);
    store.set(ids::APPEARANCE_THEME, "light").unwrap();
    assert!(store.flush());

    store.set(ids::VIDEO_FIT_PANEL_TO_VIDEO, true).unwrap();
    fs::write(
        tmp.path().join("settings.toml"),
        "version = 1\n\n[appearance]\ntheme = \"highContrastBlack\"\n",
    )
    .unwrap();

    let reloaded = store.reload_settings();
    assert!(reloaded.failure.is_none());
    assert_eq!(reloaded.changed, vec![ids::APPEARANCE_THEME]);
    assert_eq!(store.text(ids::APPEARANCE_THEME, w), "highContrastBlack");
    assert!(store.boolean(ids::VIDEO_FIT_PANEL_TO_VIDEO, w));

    fs::write(tmp.path().join("settings.toml"), "version = [broken").unwrap();
    let broken = store.reload_settings();
    assert!(broken.failure.is_some());
    assert!(!store.flush());
    assert_eq!(store.text(ids::APPEARANCE_THEME, w), "highContrastBlack");

    fs::write(
        tmp.path().join("settings.toml"),
        "version = 1\n\n[appearance]\ntheme = \"dark\"\n\n[editor]\ndictionaryLanguage = \"en_GB\"\n",
    )
    .unwrap();
    let recovered = store.reload_settings();
    assert!(recovered.failure.is_none());
    assert!(store.flush());
    let reopened = FileStore::open(tmp.path(), Defaults::default());
    assert_eq!(reopened.text(ids::EDITOR_DICTIONARY_LANGUAGE, w), "en_GB");
    assert!(reopened.boolean(ids::VIDEO_FIT_PANEL_TO_VIDEO, w));
}

#[test]
fn project_toml_layers_with_trust_in_file_store() {
    let tmp = TempDir::new("project-toml");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    let w = WindowId(1);
    store.set(ids::EDITOR_DICTIONARY_LANGUAGE, "pl_PL").unwrap();
    let project = load_project_toml(
        "version = 1\n\n[editor]\ndictionaryLanguage = \"en_GB\"\n\n[privacy]\ndiscordDetails = \"Secret Show\"\nusageData = false\n",
    )
    .unwrap();
    store.open_window(w, Some(project), false);
    assert_eq!(store.text(ids::EDITOR_DICTIONARY_LANGUAGE, w), "en_GB");
    assert_eq!(store.text(ids::PRIVACY_DISCORD_DETAILS, w), "");
    assert!(store.boolean(ids::PRIVACY_USAGE_DATA, w));

    store.set_trusted(w, true);
    assert_eq!(store.text(ids::PRIVACY_DISCORD_DETAILS, w), "Secret Show");
}

// parity: SettingsStoreTests::trustedScriptFoldersBecomeTrustedFoldersOnce, SettingsStoreTests::theOldHideTagsFlagBecomesTheTagsMode, SettingsStoreTests::oldAccentAndColourSettingsFoldIntoTheThemeLists
#[test]
fn golden_modern_qt_profile_imports_once_with_migrations() {
    let tmp = TempDir::new("golden-modern");
    let target = UserFolder::new(tmp.path().join("user"), tmp.path().join("cache"));
    let source = fixtures_dir().join("modern");
    let opts = QtImportOptions::new(source.clone(), target.clone());

    let report = import_qt_profile(&opts);
    assert_eq!(report.outcome, QtImportOutcome::Imported);
    assert!(report.problems.is_empty());
    assert!(!report.converted_ini);
    assert!(target.qt_import_marker().exists());

    let store = FileStore::open(target.root(), Defaults::default());
    let w = WindowId(1);
    assert_eq!(store.text(ids::APPEARANCE_THEME, w), "light");
    assert_eq!(store.list(ids::APPEARANCE_ACCENTS, w), vec!["dark=purple"]);
    assert_eq!(
        store.list(ids::APPEARANCE_COLOURS, w),
        vec!["highContrastBlack/line=#FFFFFF"]
    );
    assert_eq!(store.list(ids::TRUST_FOLDERS, w), vec!["/trusted/scripts"]);
    assert_eq!(store.integer(ids::GRID_TAGS_MODE, w), 1);
    assert!(store.boolean(ids::VIDEO_FIT_PANEL_TO_VIDEO, w));
    assert_eq!(store.integer(ids::VIDEO_SCROLL_ACTION, w), 5);
    assert!(store.boolean(ids::STAR_PROMPT_STARRED, w));
    assert_eq!(
        store.list(ids::RECENT_SUBTITLES, w),
        vec!["/tmp/ep01.ass", "/tmp/ep02.ass"]
    );
    assert_eq!(
        store.files().hotkey_overrides(),
        vec![
            HotkeyOverride {
                window: String::from("global"),
                action: String::from("file.open"),
                shortcut: String::from("Ctrl+O"),
            },
            HotkeyOverride {
                window: String::from("global"),
                action: String::from("file.save"),
                shortcut: String::from("Ctrl+S"),
            },
            HotkeyOverride {
                window: String::from("audio"),
                action: String::from("audio.play"),
                shortcut: String::from("Space"),
            },
        ]
    );
    assert_eq!(store.files().automation_hotkeys().len(), 1);
    assert!(target.presets().join("layouts.json").exists());
    assert!(target.dictionaries().join("en_GB.dic").exists());

    assert!(source.join("settings.toml").exists());

    let second = import_qt_profile(&opts);
    assert_eq!(second.outcome, QtImportOutcome::AlreadyImported);
}

// parity: SettingsStoreTests::hikariIniConvertsIntoTheThreeFiles, SettingsStoreTests::interimKeysConvertOntoTheirSettings, SettingsStoreTests::anInisHideTagsFlagBecomesTheTagsMode, SettingsStoreTests::anInisTrustedScriptFoldersBecomeTrustedFolders, UserFolderTests::aPopulatedOldFolderMovesIn, UserFolderTests::theOldDependencyControlStaysBehind
#[test]
fn golden_legacy_ini_profile_imports_with_interim_migrations_and_stay_list() {
    let tmp = TempDir::new("golden-legacy-ini");
    let target = UserFolder::new(tmp.path().join("user"), tmp.path().join("cache"));
    let legacy = fixtures_dir().join("legacy-ini");
    let mut opts = QtImportOptions::new(legacy.join("config"), target.clone());
    opts.source_data = Some(legacy.join("data"));

    let report = import_qt_profile(&opts);
    assert_eq!(report.outcome, QtImportOutcome::Imported);
    assert!(report.converted_ini);
    assert!(report.problems.is_empty());

    let settings = Settings::new(FileStorage::open(target.root()));
    assert_eq!(settings.text(ids::APPEARANCE_THEME), "dark");
    assert_eq!(settings.list(ids::APPEARANCE_ACCENTS), vec!["light=blue"]);
    assert_eq!(
        settings.list(ids::TRUST_FOLDERS),
        vec!["/work/scripts", "/shared/scripts"]
    );
    assert_eq!(settings.text(ids::EDITOR_DICTIONARY_LANGUAGE), "pl_PL");
    assert_eq!(settings.integer(ids::GRID_TAGS_MODE), 2);
    assert_eq!(settings.integer(ids::PROGRAM_TAB_TEXT_MAX_CHARS), 64);
    assert_eq!(settings.integer(ids::SHIFT_TIMES_TIME), 3500);
    assert_eq!(settings.integer(ids::SHIFT_TIMES_OPTIONS), 17);
    assert_eq!(settings.integer(ids::AUTOSAVE_MAX_FILES), 12);
    assert_eq!(
        settings.list(ids::RECENT_SUBTITLES),
        vec!["/shows/01.srt", "/shows/02, part 1.srt"]
    );
    assert_eq!(
        settings.text(ids::STYLES_PREVIEW_TEXT),
        find_setting(ids::STYLES_PREVIEW_TEXT)
            .unwrap()
            .default
            .to_value()
            .as_text()
    );
    assert_eq!(
        settings.list(ids::SHORTCUTS_AUTOMATION_MACROS),
        vec!["user.shift\tCtrl+Shift+T\tgrid\tShift Helper"]
    );

    assert!(target.dictionaries().join("pl_PL.dic").exists());
    assert!(target.catalogs().join("FontCatalogs.txt").exists());
    assert!(target.presets().join("layouts.json").exists());
    assert!(target.recovery().join("autosave.txt").exists());
    assert!(target.automation().join("autoload/my-macro.lua").exists());
    assert!(target.automation().join("include/custom-lib.lua").exists());
    assert!(
        !target
            .automation()
            .join("autoload/l0.DependencyControl.Toolbox.moon")
            .exists()
    );
    assert!(
        !target
            .automation()
            .join("include/l0/DependencyControl.moon")
            .exists()
    );
    assert_eq!(report.kept_back.len(), 2);

    let inplace_dir = tmp.path().join("inplace");
    fs::create_dir_all(&inplace_dir).unwrap();
    fs::copy(
        legacy.join("config/hikari.ini"),
        inplace_dir.join("hikari.ini"),
    )
    .unwrap();
    let inplace_folder = UserFolder::new(inplace_dir.clone(), tmp.path().join("inplace-cache"));
    let inplace_report = import_qt_profile(&QtImportOptions::new(
        inplace_dir.clone(),
        inplace_folder.clone(),
    ));
    assert_eq!(inplace_report.outcome, QtImportOutcome::Imported);
    assert!(inplace_report.converted_ini);
    assert!(inplace_dir.join("settings.toml").exists());
    assert!(inplace_dir.join("hikari.ini.old").exists());
    assert!(!inplace_dir.join("hikari.ini").exists());
}

// parity: SettingsStoreTests::aHotkeyArrayGivesItsFirstShortcut
#[test]
fn a_hotkey_array_gives_its_first_shortcut_and_preserves_unknown_keys() {
    let tmp = TempDir::new("hotkey-array");
    fs::write(
        tmp.path().join("hotkeys.toml"),
        "version = 1\nfutureOption = \"keep\"\n[global]\n\"file.save\" = [\"Ctrl+Shift+W\", \"F2\"]\n\"edit.undo\" = [\"F3\"]\n\"later.command\" = \"F4\"\n",
    )
    .unwrap();

    let mut storage = FileStorage::open(tmp.path());
    assert_eq!(
        storage.ignored(),
        &[String::from(
            "global.file.save: only the first shortcut is used"
        )]
    );
    assert!(storage.hotkey_overrides().contains(&HotkeyOverride {
        window: String::from("global"),
        action: String::from("file.save"),
        shortcut: String::from("Ctrl+Shift+W"),
    }));
    assert!(storage.hotkey_overrides().contains(&HotkeyOverride {
        window: String::from("global"),
        action: String::from("edit.undo"),
        shortcut: String::from("F3"),
    }));

    for ov in storage.hotkey_overrides() {
        storage.set_hotkey_override(&ov.window, &ov.action, &ov.shortcut);
    }
    storage.set_hotkey_override("global", "edit.redo", "F6");
    assert!(storage.flush());
    let text = fs::read_to_string(tmp.path().join("hotkeys.toml")).unwrap();
    assert!(text.contains("futureOption = \"keep\""));
    assert!(text.contains("\"later.command\" = \"F4\""));
    assert!(text.contains("\"file.save\" = \"Ctrl+Shift+W\""));
    assert!(text.contains("\"edit.redo\" = \"F6\""));
}

// parity: SettingsStoreTests::handEditedValuesConvert
#[test]
fn hand_edited_values_convert_to_setting_types() {
    let tmp = TempDir::new("hand-edited");
    fs::write(
        tmp.path().join("settings.toml"),
        "version = 1\n[audio]\ncacheFilesLimit = \"20\"\nautoCommit = 0\nvolume = { x = 1 }\n[grid]\nfilterStyles = \"Sign\"\n",
    )
    .unwrap();
    let store = FileStore::open(tmp.path(), Defaults::default());
    let w = WindowId(1);
    assert_eq!(store.integer(ids::AUDIO_CACHE_FILES_LIMIT, w), 20);
    assert!(!store.boolean(ids::AUDIO_AUTO_COMMIT, w));
    assert_eq!(store.integer(ids::AUDIO_VOLUME, w), 50);
    assert_eq!(store.list(ids::GRID_FILTER_STYLES, w), vec!["Sign"]);
}

// parity: SettingsStoreTests::aBeta3FileTakesThePrereleaseDefaultForStableOnly
#[test]
fn a_beta3_file_takes_the_prerelease_default_for_stable_only() {
    let tmp = TempDir::new("beta3-stable");
    let settings_path = tmp.path().join("settings.toml");
    fs::write(&settings_path, "version = 1\n[updater]\nautoCheck = true\n").unwrap();
    let w = WindowId(1);

    let mut prerelease = FileStore::open(tmp.path(), Defaults::for_build(true));
    assert!(!prerelease.boolean(ids::UPDATER_CHECK_FOR_STABLE, w));
    prerelease
        .set(ids::UPDATER_CHECK_FOR_STABLE, false)
        .unwrap();
    assert!(prerelease.flush());
    let text = fs::read_to_string(&settings_path).unwrap();
    assert!(!text.contains("checkForStable"));

    prerelease.set(ids::UPDATER_CHECK_FOR_STABLE, true).unwrap();
    assert!(prerelease.flush());
    let text = fs::read_to_string(&settings_path).unwrap();
    assert!(text.contains("checkForStable = true"));

    fs::write(&settings_path, "version = 1\n[updater]\nautoCheck = true\n").unwrap();
    let stable = FileStore::open(tmp.path(), Defaults::for_build(false));
    assert!(stable.boolean(ids::UPDATER_CHECK_FOR_STABLE, w));
}

// parity: SettingsStoreTests::withdrawnColourSettingsLeaveTheProfile
#[test]
fn withdrawn_colour_settings_leave_the_profile() {
    let tmp = TempDir::new("withdrawn-colours");
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    let mut ini = String::from("[registry]\nschema=1\n\n[profile]\n");
    for &id in migrations::RETIRED_SETTINGS {
        if id != "workspace.editorOn" {
            ini.push_str(&format!("{id}=#112233\n"));
        }
    }
    ini.push_str("appearance.highContrastBlack.accent=#00FF00\n");
    ini.push_str("audio.spectrumOn=true\n");
    ini.push_str("\n[workspace]\nworkspace.editorOn=false\nworkspace.audioBoxHeight=230\n");
    fs::write(src.join("hikari.ini"), ini).unwrap();

    let target = UserFolder::new(tmp.path().join("user"), tmp.path().join("cache"));
    let report = import_qt_profile(&QtImportOptions::new(src, target.clone()));
    assert_eq!(report.outcome, QtImportOutcome::Imported);
    assert!(report.converted_ini);

    let store = FileStore::open(target.root(), Defaults::default());
    let w = WindowId(1);
    assert_eq!(
        store.list(ids::APPEARANCE_COLOURS, w),
        vec!["highContrastBlack/accent=#00FF00"]
    );
    assert!(store.boolean(ids::AUDIO_SPECTRUM_ON, w));
    assert_eq!(store.integer(ids::WORKSPACE_AUDIO_BOX_HEIGHT, w), 230);

    let combined = fs::read_to_string(target.root().join("settings.toml")).unwrap_or_default()
        + &fs::read_to_string(target.root().join("state.json")).unwrap_or_default();
    assert!(!combined.contains("spectrumBackground"));
    assert!(!combined.contains("icons"));
    assert!(!combined.contains("editorOn"));
    assert!(combined.contains("audioBoxHeight"));
}

// parity: SettingsStoreTests::aFolderInAFilesPlaceIsNotRead
#[test]
fn a_folder_in_a_files_place_is_not_read() {
    let tmp = TempDir::new("folder-in-file-place");
    let state_dir = tmp.path().join("state.json");
    fs::create_dir_all(state_dir.join("x")).unwrap();

    let mut storage = FileStorage::open(tmp.path());
    assert_eq!(storage.problems().len(), 1);
    assert!(storage.problems()[0].kept_as.is_none());
    storage.write(
        find_setting(ids::RECENT_VIDEO).unwrap(),
        SettingValue::List(vec![String::from("/v.mkv")]),
    );
    let _ = storage.flush();
    assert!(state_dir.is_dir());
}

// parity: SettingsStoreTests::aFileKeepsItsPermissions
#[cfg(unix)]
#[test]
fn a_file_keeps_its_posix_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new("keep-perms");
    let state = tmp.path().join("state.json");
    fs::write(&state, "{\"version\": 1}\n").unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o600)).unwrap();

    let mut store = FileStore::open(tmp.path(), Defaults::default());
    store
        .set(ids::RECENT_VIDEO, vec![String::from("/v.mkv")])
        .unwrap();
    assert!(store.flush());

    assert!(fs::read_to_string(&state).unwrap().contains("/v.mkv"));
    let mode = fs::metadata(&state).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

// parity: SettingsStoreTests::aConvertedFileIsAsPrivateAsHikariIni
#[cfg(unix)]
#[test]
fn a_converted_file_is_as_private_as_hikari_ini() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new("ini-perms");
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    let ini = src.join("hikari.ini");
    fs::write(&ini, "[profile]\naudio.volume=70\n").unwrap();
    fs::set_permissions(&ini, fs::Permissions::from_mode(0o600)).unwrap();

    let target = UserFolder::new(tmp.path().join("user"), tmp.path().join("cache"));
    let report = import_qt_profile(&QtImportOptions::new(src, target.clone()));
    assert_eq!(report.outcome, QtImportOutcome::Imported);
    assert!(report.converted_ini);

    for name in ["settings.toml", "hotkeys.toml", "state.json"] {
        let path = target.root().join(name);
        if path.exists() {
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{name}");
        }
    }
}

trait SettingValueExt {
    fn as_text(&self) -> String;
}

impl SettingValueExt for SettingValue {
    fn as_text(&self) -> String {
        match self {
            SettingValue::Text(s) => s.clone(),
            _ => panic!("expected text"),
        }
    }
}
